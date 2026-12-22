import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open, save } from "@tauri-apps/plugin-dialog";
import "./FileTransfers.css";

type TransferDevice = {
  id: string;
  model: string | null;
  authorized: boolean;
  connection_state: string;
};

type RemoteEntry = {
  name: string;
  path: string;
  is_directory: boolean;
  size_bytes: number;
};

type TransferDirection = "push" | "pull";
type TransferStatus = "running" | "completed" | "failed" | "cancelled";

type TransferPreview = {
  direction: TransferDirection;
  source: string;
  destination: string;
  size_bytes: number;
  destination_exists: boolean;
  destination_size_bytes: number | null;
};

type TransferSnapshot = {
  id: string;
  direction: TransferDirection;
  status: TransferStatus;
  source: string;
  destination: string;
  total_bytes: number;
  transferred_bytes: number;
  percentage: number;
  stage: string;
  error: string | null;
};

type TransferRequest = {
  deviceId: string;
  direction: TransferDirection;
  localPath: string | null;
  remotePath: string;
};

type PendingTransfer = TransferRequest & {
  preview: TransferPreview;
};

const SHARED_STORAGE_ROOT = "/sdcard";

export default function FileTransfers({
  devices,
}: {
  devices: TransferDevice[];
}) {
  const [deviceId, setDeviceId] = useState("");
  const [currentPath, setCurrentPath] = useState(SHARED_STORAGE_ROOT);
  const [entries, setEntries] = useState<RemoteEntry[]>([]);
  const [loadingDirectory, setLoadingDirectory] = useState(false);
  const [previewBusy, setPreviewBusy] = useState(false);
  const [pendingTransfer, setPendingTransfer] = useState<PendingTransfer | null>(
    null,
  );
  const [transferId, setTransferId] = useState<string | null>(null);
  const [transfer, setTransfer] = useState<TransferSnapshot | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [dropActive, setDropActive] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const availableDevices = useMemo(
    () =>
      devices.filter(
        (device) =>
          device.authorized && device.connection_state === "device",
      ),
    [devices],
  );
  const transferRunning = transfer?.status === "running" || transferId !== null;

  useEffect(() => {
    if (!availableDevices.some((device) => device.id === deviceId)) {
      setDeviceId(availableDevices[0]?.id ?? "");
    }
  }, [availableDevices, deviceId]);

  const refreshDirectory = useCallback(
    async (path: string) => {
      if (!deviceId) {
        setEntries([]);
        return;
      }
      setLoadingDirectory(true);
      setError(null);
      try {
        const nextEntries = await invoke<RemoteEntry[]>("list_remote_files", {
          deviceId,
          path,
        });
        setEntries(nextEntries);
        setCurrentPath(path);
      } catch (reason) {
        setEntries([]);
        setError(errorMessage(reason));
      } finally {
        setLoadingDirectory(false);
      }
    },
    [deviceId],
  );

  useEffect(() => {
    setCurrentPath(SHARED_STORAGE_ROOT);
    setEntries([]);
    setPendingTransfer(null);
    setTransfer(null);
    setTransferId(null);
    if (deviceId) {
      void refreshDirectory(SHARED_STORAGE_ROOT);
    }
  }, [deviceId, refreshDirectory]);

  const prepareTransfer = useCallback(
    async (request: TransferRequest) => {
      setError(null);
      setPreviewBusy(true);
      setPendingTransfer(null);
      try {
        const preview = await invoke<TransferPreview>(
          "preview_file_transfer",
          {
            deviceId: request.deviceId,
            direction: request.direction,
            localPath: request.localPath,
            remotePath: request.remotePath,
          },
        );
        setPendingTransfer({ ...request, preview });
      } catch (reason) {
        setError(errorMessage(reason));
      } finally {
        setPreviewBusy(false);
      }
    },
    [],
  );

  const handleDrop = useCallback(
    (paths: string[]) => {
      setDropActive(false);
      if (transferRunning || previewBusy) {
        setError("Finish or review the current transfer before selecting another file.");
        return;
      }
      if (paths.length !== 1) {
        setError("Drop one file at a time so each destination can be reviewed.");
        return;
      }
      if (!deviceId) {
        setError("Connect and authorize an Android phone before selecting a destination.");
        return;
      }
      const localPath = paths[0];
      void prepareTransfer({
        deviceId,
        direction: "push",
        localPath,
        remotePath: joinRemotePath(currentPath, fileName(localPath)),
      });
    },
    [currentPath, deviceId, prepareTransfer, previewBusy, transferRunning],
  );

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    const subscribe = async () => {
      const stopListening = await getCurrentWebview().onDragDropEvent(
        (event) => {
          if (event.payload.type === "enter" || event.payload.type === "over") {
            setDropActive(true);
          } else if (event.payload.type === "leave") {
            setDropActive(false);
          } else if (event.payload.type === "drop") {
            handleDrop(event.payload.paths);
          }
        },
      );
      if (active) {
        unlisten = stopListening;
      } else {
        stopListening();
      }
    };
    void subscribe().catch((reason: unknown) => {
      if (active) setError(`Native file drop is unavailable: ${errorMessage(reason)}`);
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [handleDrop]);

  useEffect(() => {
    if (!transferId) return;
    let active = true;
    let completionRefreshed = false;
    const poll = async () => {
      try {
        const snapshot = await invoke<TransferSnapshot | null>(
          "get_file_transfer",
          { transferId },
        );
        if (!active || !snapshot) return;
        setTransfer(snapshot);
        if (snapshot.status !== "running") {
          setTransferId(null);
          setCancelling(false);
          if (snapshot.status === "completed" && !completionRefreshed) {
            completionRefreshed = true;
            void refreshDirectory(currentPath);
          }
        }
      } catch (reason) {
        if (active) {
          setError(errorMessage(reason));
          setTransferId(null);
          setCancelling(false);
        }
      }
    };
    void poll();
    const interval = window.setInterval(() => void poll(), 300);
    return () => {
      active = false;
      window.clearInterval(interval);
    };
  }, [currentPath, refreshDirectory, transferId]);

  const chooseLocalFile = async () => {
    setError(null);
    try {
      const selected = await open({
        title: "Choose a file to send to Android",
        multiple: false,
        directory: false,
      });
      if (typeof selected === "string") {
        handleDrop([selected]);
      }
    } catch (reason) {
      setError(errorMessage(reason));
    }
  };

  const preparePull = async (entry: RemoteEntry) => {
    setError(null);
    try {
      const localPath = await save({
        title: "Choose where to save the Android file",
        defaultPath: entry.name,
      });
      if (!localPath) return;
      await prepareTransfer({
        deviceId,
        direction: "pull",
        localPath,
        remotePath: entry.path,
      });
    } catch (reason) {
      setError(errorMessage(reason));
    }
  };

  const confirmTransfer = async () => {
    if (!pendingTransfer) return;
    const request = pendingTransfer;
    setError(null);
    setTransfer(null);
    setCancelling(false);
    try {
      const nextTransferId = await invoke<string>("start_file_transfer", {
        deviceId: request.deviceId,
        direction: request.direction,
        localPath: request.localPath,
        remotePath: request.remotePath,
        confirmed: true,
        overwriteConfirmed: request.preview.destination_exists,
      });
      setTransferId(nextTransferId);
      setPendingTransfer(null);
    } catch (reason) {
      setError(errorMessage(reason));
    }
  };

  const cancelTransfer = async () => {
    if (!transferId) return;
    setCancelling(true);
    setError(null);
    try {
      await invoke("cancel_file_transfer", { transferId });
    } catch (reason) {
      setCancelling(false);
      setError(errorMessage(reason));
    }
  };

  const goUp = () => {
    if (currentPath === SHARED_STORAGE_ROOT) return;
    const parent = currentPath.slice(0, currentPath.lastIndexOf("/"));
    void refreshDirectory(parent || SHARED_STORAGE_ROOT);
  };

  return (
    <section className="file-transfer-page" aria-label="Android file transfer">
      <div className="file-transfer-toolbar">
        <div>
          <p className="eyebrow">USB · ADB shared storage</p>
          <h2>Files</h2>
        </div>
        <label className="file-device-select">
          <span>Authorized phone</span>
          <select
            value={deviceId}
            onChange={(event) => setDeviceId(event.target.value)}
            disabled={transferRunning || availableDevices.length === 0}
          >
            {availableDevices.length === 0 && (
              <option value="">No authorized phone</option>
            )}
            {availableDevices.map((device) => (
              <option key={device.id} value={device.id}>
                {device.model ?? device.id} · {device.id}
              </option>
            ))}
          </select>
        </label>
      </div>

      <p className="file-transfer-boundary">
        Transfers are limited to regular files in Android shared storage under{" "}
        <code>/sdcard</code>. Private app data, symlinks, root paths, and shell
        access are not available here.
      </p>

      {availableDevices.length === 0 ? (
        <div className="file-transfer-empty" role="status">
          <strong>No authorized Android phone is ready.</strong>
          <span>Connect a phone with USB debugging enabled and approve its ADB prompt.</span>
        </div>
      ) : (
        <div className="file-transfer-grid">
          <section className="file-browser-panel" aria-label="Phone shared storage">
            <div className="file-browser-header">
              <div>
                <p className="eyebrow">Phone storage</p>
                <p className="file-breadcrumb" title={currentPath}>{currentPath}</p>
              </div>
              <div className="file-browser-actions">
                <button
                  type="button"
                  className="file-action-button"
                  onClick={goUp}
                  disabled={currentPath === SHARED_STORAGE_ROOT || loadingDirectory || transferRunning}
                >
                  Up
                </button>
                <button
                  type="button"
                  className="file-action-button"
                  onClick={() => void refreshDirectory(currentPath)}
                  disabled={loadingDirectory || transferRunning}
                >
                  {loadingDirectory ? "Loading…" : "Refresh"}
                </button>
              </div>
            </div>
            {loadingDirectory ? (
              <div className="file-list-message" role="status">Reading shared storage…</div>
            ) : entries.length === 0 ? (
              <div className="file-list-message">This folder is empty or unavailable.</div>
            ) : (
              <div className="file-entry-list">
                {entries.map((entry) => (
                  <div className="file-entry" key={entry.path}>
                    <div className="file-entry-icon" aria-hidden="true">
                      {entry.is_directory ? "DIR" : "FILE"}
                    </div>
                    <div className="file-entry-details">
                      <span className="file-entry-name" title={entry.name}>{entry.name}</span>
                      <span className="file-entry-meta">
                        {entry.is_directory ? "Folder" : formatBytes(entry.size_bytes)}
                      </span>
                    </div>
                    {entry.is_directory ? (
                      <button
                        type="button"
                        className="file-action-button"
                        onClick={() => void refreshDirectory(entry.path)}
                        disabled={transferRunning}
                      >
                        Open
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="file-action-button"
                        onClick={() => void preparePull(entry)}
                        disabled={previewBusy || transferRunning}
                      >
                        Download
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}
          </section>

          <div className="file-transfer-side">
            <section className="file-push-panel" aria-label="Send a file to Android">
              <div>
                <p className="eyebrow">PC to phone</p>
                <h3>Send a file</h3>
                <p className="file-panel-description">
                  The selected file will be placed in the folder currently open on the phone.
                </p>
              </div>
              <button
                type="button"
                className="file-drop-zone"
                onClick={() => void chooseLocalFile()}
                onDragOver={(event) => event.preventDefault()}
                aria-label="Choose a local file or drop one here"
                disabled={previewBusy || transferRunning}
              >
                <span className="file-drop-mark" aria-hidden="true">↑</span>
                <strong>{dropActive ? "Drop file to review" : "Choose or drop one file"}</strong>
                <span>Destination: {currentPath}</span>
              </button>
              <p className="file-panel-footnote">
                A preview and confirmation are required before any file is written.
              </p>
            </section>

            {pendingTransfer && (
              <section className="file-preview-panel" aria-label="Transfer preview">
                <div className="file-panel-title-row">
                  <div>
                    <p className="eyebrow">Review before transfer</p>
                    <h3>{pendingTransfer.preview.direction === "push" ? "Send to phone" : "Save to PC"}</h3>
                  </div>
                  <span className={pendingTransfer.preview.destination_exists ? "file-overwrite-badge" : "file-new-badge"}>
                    {pendingTransfer.preview.destination_exists ? "Replace existing" : "New file"}
                  </span>
                </div>
                <dl className="file-preview-details">
                  <div><dt>Source</dt><dd title={pendingTransfer.preview.source}>{pendingTransfer.preview.source}</dd></div>
                  <div><dt>Destination</dt><dd title={pendingTransfer.preview.destination}>{pendingTransfer.preview.destination}</dd></div>
                  <div><dt>Size</dt><dd>{formatBytes(pendingTransfer.preview.size_bytes)}</dd></div>
                  {pendingTransfer.preview.destination_exists && (
                    <div><dt>Existing file</dt><dd>{formatBytes(pendingTransfer.preview.destination_size_bytes ?? 0)}</dd></div>
                  )}
                </dl>
                {pendingTransfer.preview.destination_exists && (
                  <p className="file-overwrite-warning">
                    The existing regular file will be replaced only after the transferred copy passes SHA-256 verification.
                  </p>
                )}
                <div className="file-preview-actions">
                  <button
                    type="button"
                    className="file-action-button"
                    onClick={() => setPendingTransfer(null)}
                    disabled={previewBusy}
                  >
                    Cancel
                  </button>
                  <button
                    type="button"
                    className="file-confirm-button"
                    onClick={() => void confirmTransfer()}
                    disabled={previewBusy || transferRunning}
                  >
                    Confirm and transfer
                  </button>
                </div>
              </section>
            )}

            {previewBusy && <p className="file-panel-footnote" role="status">Preparing transfer preview…</p>}

            {transfer && (
              <section className="file-progress-panel" aria-label="Transfer progress" aria-live="polite">
                <div className="file-panel-title-row">
                  <div>
                    <p className="eyebrow">{transfer.direction === "push" ? "PC to phone" : "Phone to PC"}</p>
                    <h3>{transfer.stage}</h3>
                  </div>
                  <span className={`file-transfer-status ${transfer.status}`}>{transfer.status}</span>
                </div>
                <progress value={transfer.percentage} max={100} aria-label="Transfer percentage" />
                <div className="file-progress-meta">
                  <span>{formatBytes(transfer.transferred_bytes)} / {formatBytes(transfer.total_bytes)}</span>
                  <strong>{transfer.percentage}%</strong>
                </div>
                <p className="file-transfer-path" title={transfer.destination}>{transfer.destination}</p>
                {transfer.status === "running" && (
                  <button
                    type="button"
                    className="file-action-button file-cancel-button"
                    onClick={() => void cancelTransfer()}
                    disabled={cancelling}
                  >
                    {cancelling ? "Cancelling…" : "Cancel transfer"}
                  </button>
                )}
                {transfer.error && <p className="file-transfer-error" role="alert">{transfer.error}</p>}
              </section>
            )}
          </div>
        </div>
      )}
      {error && <p className="file-transfer-error" role="alert">{error}</p>}
    </section>
  );
}

function joinRemotePath(directory: string, name: string): string {
  return `${directory.replace(/\/+$/, "")}/${name}`;
}

function fileName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "Unknown size";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes;
  let unitIndex = -1;
  do {
    value /= 1024;
    unitIndex += 1;
  } while (value >= 1024 && unitIndex < units.length - 1);
  return `${value.toFixed(value >= 10 ? 1 : 2)} ${units[unitIndex]}`;
}

function errorMessage(reason: unknown): string {
  return reason instanceof Error ? reason.message : String(reason);
}
