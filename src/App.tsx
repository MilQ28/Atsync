import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import "./App.css";
import Companion from "./Companion";

type ControllerStatus = {
  controller_ready: boolean;
  adb_available: boolean;
  connected_devices: number;
  state: "connected" | "disconnected" | "error";
  message: string;
  devices: AndroidDevice[];
};

type AndroidDevice = {
  id: string;
  connection_state: string;
  authorized: boolean;
  model: string | null;
  product: string | null;
  compute_supported: boolean;
  compute_message: string;
  capabilities: {
    protocol_version: string;
    supported_operations: string[];
    architecture: string | null;
  } | null;
};

type StatusState =
  | { kind: "loading" }
  | { kind: "ready"; data: ControllerStatus }
  | { kind: "error"; message: string };

type WorkerSnapshot = {
  worker_id: string;
  device_id: string;
  protocol_version: string;
  status: "online";
  registered_at_ms: number;
  last_seen_at_ms: number;
};

type DeviceResources = {
  device_id: string;
  battery_percent: number | null;
  cpu_load_average_1m: number | null;
  available_memory_mb: number | null;
  thermal_status: string | null;
  status: "available" | "error";
  message: string;
};

type TaskSnapshot = {
  task_id: string;
  operation: string;
  input: number;
  status: "queued" | "running" | "completed" | "failed";
  result: string | null;
  error: string | null;
};

type DeviceDetails = {
  device_id: string;
  model: string | null;
  brand: string | null;
  manufacturer: string | null;
  product: string | null;
  android_version: string | null;
  sdk_level: string | null;
  bootloader_locked: boolean | null;
  verified_boot_state: string | null;
  vbmeta_state: string | null;
  lock_status: "locked" | "unlocked" | "unknown";
  bootloader_search_url: string;
  firmware_search_url: string;
};

type AndroidContribution = {
  device_id: string;
  range: [number, number];
  result: number;
  duration_ms: number;
  measured_items_per_second: number;
};

type DistributedTaskResult = {
  operation: "prime-count" | "sum-squares";
  limit: number;
  controller_result: number;
  android_result: number;
  combined_result: number;
  controller_range: [number, number];
  controller_duration_ms: number;
  android_contributions: AndroidContribution[];
  total_duration_ms: number;
  local_baseline_duration_ms: number;
  measured_controller_items_per_second: number;
  result_valid: boolean;
};

type DistributedTaskProgress = {
  task_id: string;
  stage: string;
  message: string;
};

type CompanionPairingOffer = {
  code: string;
  device_id: string;
  expires_in_seconds: number;
};

type CompanionPairingSnapshot = {
  paired: boolean;
  waiting_for_companion: boolean;
  device_id: string | null;
};

const MAX_ANDROID_WORKERS_PER_TASK = 8;

function App() {
  const [androidRuntime, setAndroidRuntime] = useState<boolean | null>(null);

  useEffect(() => {
    if (!(window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
      setAndroidRuntime(false);
      return;
    }

    let active = true;
    void invoke<boolean>("is_android_runtime")
      .then((isAndroid) => {
        if (active) setAndroidRuntime(isAndroid);
      })
      .catch(() => {
        if (active) setAndroidRuntime(false);
      });
    return () => {
      active = false;
    };
  }, []);

  if (androidRuntime === null) {
    return (
      <main className="companion-shell" aria-live="polite">
        <p className="companion-intro">Starting ATSYNC…</p>
      </main>
    );
  }
  return androidRuntime ? <Companion /> : <DesktopApp />;
}

function DesktopApp() {
  const [status, setStatus] = useState<StatusState>({ kind: "loading" });
  const [activeView, setActiveView] = useState<
    "overview" | "devices" | "tasks" | "companion"
  >("overview");
  const [workers, setWorkers] = useState<WorkerSnapshot[]>([]);
  const [resources, setResources] = useState<DeviceResources | null>(null);
  const [deviceDetails, setDeviceDetails] = useState<DeviceDetails | null>(null);
  const [selectedDeviceId, setSelectedDeviceId] = useState("");
  const [selectedDeviceIds, setSelectedDeviceIds] = useState<string[]>([]);
  const [deviceError, setDeviceError] = useState<string | null>(null);
  const [deviceRefreshRevision, setDeviceRefreshRevision] = useState(0);
  const [tasks, setTasks] = useState<TaskSnapshot[]>([]);
  const [taskOperation, setTaskOperation] = useState<
    "fibonacci" | "prime-count" | "sum-squares"
  >("fibonacci");
  const [taskInput, setTaskInput] = useState("10");
  const [taskMode, setTaskMode] = useState<"local" | "distributed">("local");
  const [distributedResults, setDistributedResults] = useState<DistributedTaskResult[]>([]);
  const [taskError, setTaskError] = useState<string | null>(null);
  const [taskBusy, setTaskBusy] = useState(false);
  const [activeDistributedTaskId, setActiveDistributedTaskId] = useState<string | null>(null);
  const [taskProgress, setTaskProgress] = useState<DistributedTaskProgress | null>(null);
  const [companionDeviceId, setCompanionDeviceId] = useState("");
  const [pairingOffer, setPairingOffer] = useState<CompanionPairingOffer | null>(null);
  const [pairingSnapshot, setPairingSnapshot] =
    useState<CompanionPairingSnapshot | null>(null);
  const [pairingError, setPairingError] = useState<string | null>(null);
  const [pairingBusy, setPairingBusy] = useState(false);

  const refreshStatus = async () => {
    setStatus({ kind: "loading" });
    try {
      if (!(window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
        setStatus({
          kind: "error",
          message: "Desktop-only integration unavailable in a standard browser.",
        });
        setWorkers([]);
        setResources(null);
        setDeviceDetails(null);
        setSelectedDeviceId("");
        setSelectedDeviceIds([]);
        setDeviceError(null);
        setTasks([]);
        return;
      }
      const data = await invoke<ControllerStatus>("get_controller_status");
      const workerSnapshots = await invoke<WorkerSnapshot[]>("list_workers");
      const taskSnapshots = await invoke<TaskSnapshot[]>("list_tasks");
      setStatus({ kind: "ready", data });
      setWorkers(workerSnapshots);
      setTasks(taskSnapshots);
      setDeviceRefreshRevision((revision) => revision + 1);
      setTaskError(null);
      setSelectedDeviceId((current) =>
        data.devices.some((device) => device.id === current && device.compute_supported)
          ? current
          : data.devices.find((device) => device.compute_supported)?.id ?? "",
      );
      setSelectedDeviceIds((current) => {
        const available = data.devices
          .filter((device) => device.compute_supported)
          .map((device) => device.id);
        const availableSet = new Set(available);
        const retained = current.filter((deviceId) => availableSet.has(deviceId));
        return retained.length > 0
          ? retained.slice(0, MAX_ANDROID_WORKERS_PER_TASK)
          : available.slice(0, MAX_ANDROID_WORKERS_PER_TASK);
      });
      setCompanionDeviceId((current) =>
        data.devices.some((device) => device.id === current && device.authorized)
          ? current
          : data.devices.find((device) => device.authorized)?.id ?? "",
      );
    } catch (error) {
      setStatus({
        kind: "error",
        message: error instanceof Error ? error.message : String(error),
      });
      setSelectedDeviceId("");
      setSelectedDeviceIds([]);
    }
  };

  useEffect(() => {
    void refreshStatus();
  }, []);

  useEffect(() => {
    if (
      !selectedDeviceId ||
      !(window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__
    ) {
      setResources(null);
      setDeviceDetails(null);
      setDeviceError(null);
      return;
    }

    let active = true;
    setDeviceError(null);
    void Promise.all([
      invoke<DeviceResources>("get_device_resources", { deviceId: selectedDeviceId }),
      invoke<DeviceDetails>("get_device_details", { deviceId: selectedDeviceId }),
    ])
      .then(([resourceSnapshot, details]) => {
        if (!active) return;
        setResources(resourceSnapshot);
        setDeviceDetails(details);
      })
      .catch((error: unknown) => {
        if (!active) return;
        setResources(null);
        setDeviceDetails(null);
        setDeviceError(error instanceof Error ? error.message : String(error));
      });

    return () => {
      active = false;
    };
  }, [selectedDeviceId, deviceRefreshRevision]);

  const submitTask = async () => {
    if (taskBusy) return;
    if (!(window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
      setTaskError("Run tasks from the ATSYNC desktop app to use native workers.");
      return;
    }

    const input = Number(taskInput);
    if (!Number.isSafeInteger(input) || input < 0) {
      setTaskError("Enter a whole number within the operation's supported range.");
      return;
    }

    setTaskError(null);
    setTaskProgress(null);
    setTaskBusy(true);
    try {
      if (taskMode === "distributed") {
        const compatibleWorkerIds = new Set(
          data?.devices
            .filter(
              (device) =>
                device.compute_supported &&
                device.capabilities?.supported_operations.includes(taskOperation),
            )
            .map((device) => device.id) ?? [],
        );
        if (
          selectedDeviceIds.length === 0 ||
          selectedDeviceIds.length > MAX_ANDROID_WORKERS_PER_TASK ||
          selectedDeviceIds.some((deviceId) => !compatibleWorkerIds.has(deviceId))
        ) {
          setTaskError(`Select 1–${MAX_ANDROID_WORKERS_PER_TASK} authorized, compatible Android workers.`);
          return;
        }
        const taskId = crypto.randomUUID();
        const unlisten = await listen<DistributedTaskProgress>(
          "distributed-task-progress",
          ({ payload }) => {
            if (payload.task_id === taskId) {
              setTaskProgress(payload);
            }
          },
        );
        let result: DistributedTaskResult;
        try {
          await invoke("prepare_distributed_task", {
            taskId,
            operation: taskOperation,
          });
          setActiveDistributedTaskId(taskId);
          setTaskProgress({
            task_id: taskId,
            stage: "starting",
            message: "Preparing distributed task.",
          });
          result = await invoke<DistributedTaskResult>("execute_distributed_task", {
            taskId,
            deviceIds: selectedDeviceIds,
            limit: input,
            operation: taskOperation,
          });
        } finally {
          unlisten();
        }
        setDistributedResults((current) => [result, ...current]);
        if (!result.result_valid) {
          setTaskError("Worker results did not match the controller's validation result.");
        }
        return;
      }

      const task = await invoke<TaskSnapshot>("submit_task", {
        submission: {
          operation: taskOperation,
          input,
        },
      });
      const completed = await invoke<TaskSnapshot>("execute_task", {
        taskId: task.task_id,
      });
      setTasks((current) => [completed, ...current.filter((item) => item.task_id !== completed.task_id)]);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setTaskError(
        message.includes("cancelled by user")
          ? "Distributed task cancelled."
          : message,
      );
    } finally {
      setTaskBusy(false);
      setActiveDistributedTaskId(null);
    }
  };

  const cancelDistributedTask = async () => {
    if (!activeDistributedTaskId) return;
    setTaskError("Stopping distributed task…");
    try {
      await invoke("cancel_distributed_task", {
        taskId: activeDistributedTaskId,
      });
    } catch (error) {
      setTaskError(error instanceof Error ? error.message : String(error));
    }
  };

  const startCompanionPairing = async () => {
    if (!companionDeviceId || pairingBusy) return;
    setPairingBusy(true);
    setPairingError(null);
    try {
      const offer = await invoke<CompanionPairingOffer>("begin_companion_pairing", {
        deviceId: companionDeviceId,
      });
      setPairingOffer(offer);
      setPairingSnapshot({
        paired: false,
        waiting_for_companion: true,
        device_id: offer.device_id,
      });
    } catch (error) {
      setPairingError(error instanceof Error ? error.message : String(error));
    } finally {
      setPairingBusy(false);
    }
  };

  const stopCompanionPairing = async () => {
    if (pairingBusy) return;
    setPairingBusy(true);
    setPairingError(null);
    try {
      await invoke("revoke_companion_pairing");
      setPairingOffer(null);
      setPairingSnapshot(null);
    } catch (error) {
      setPairingError(error instanceof Error ? error.message : String(error));
    } finally {
      setPairingBusy(false);
    }
  };

  useEffect(() => {
    if (activeView !== "companion" || !pairingOffer) {
      return;
    }

    let active = true;
    const refreshPairingState = async () => {
      try {
        const snapshot = await invoke<CompanionPairingSnapshot>(
          "get_companion_pairing_state",
        );
        if (active) setPairingSnapshot(snapshot);
      } catch (error) {
        if (active) {
          setPairingError(error instanceof Error ? error.message : String(error));
        }
      }
    };

    void refreshPairingState();
    const timer = window.setInterval(() => void refreshPairingState(), 1500);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [activeView, pairingOffer]);

  const data = status.kind === "ready" ? status.data : null;
  const computeDevices = data?.devices.filter((device) => device.compute_supported) ?? [];
  const authorizedDevices = data?.devices.filter((device) => device.authorized) ?? [];
  const operationDevices = computeDevices.filter((device) =>
    device.capabilities?.supported_operations.includes(taskOperation),
  );
  const taskCount = taskMode === "distributed" ? distributedResults.length : tasks.length;

  return (
    <div className="app-shell">
      <aside className="sidebar" aria-label="Primary navigation">
        <div className="brand">
          <div className="brand-mark" aria-hidden="true">A</div>
          <span>ATSYNC</span>
        </div>

        <nav className="nav-list">
          <button
            className={`nav-item ${activeView === "overview" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "overview" ? "page" : undefined}
            onClick={() => setActiveView("overview")}
          >
            <span className="nav-icon">01</span>
            Overview
          </button>
          <button
            className={`nav-item ${activeView === "devices" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "devices" ? "page" : undefined}
            onClick={() => setActiveView("devices")}
          >
            <span className="nav-icon">02</span>
            Devices
          </button>
          <button
            className={`nav-item ${activeView === "tasks" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "tasks" ? "page" : undefined}
            onClick={() => setActiveView("tasks")}
          >
            <span className="nav-icon">03</span>
            Tasks
          </button>
          <button
            className={`nav-item ${activeView === "companion" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "companion" ? "page" : undefined}
            onClick={() => setActiveView("companion")}
          >
            <span className="nav-icon">04</span>
            Companion
          </button>
        </nav>

        <div className="sidebar-footer">
          <span className="status-dot" />
          Controller local
        </div>
      </aside>

      <main className="main-content">
        <header className="topbar">
          <div>
            <p className="eyebrow">
              {activeView === "overview"
                ? "System overview"
                : activeView === "devices"
                  ? "Device discovery"
                  : activeView === "companion"
                    ? "USB pairing"
                    : taskMode === "distributed"
                      ? "Distributed compute"
                      : "Local compute"}
            </p>
            <h1>
              {activeView === "overview"
                ? "Controller"
                : activeView === "devices"
                  ? "Devices"
                  : activeView === "companion"
                    ? "Companion"
                    : "Tasks"}
            </h1>
          </div>
          <button
            className="refresh-button"
            type="button"
            onClick={refreshStatus}
            disabled={status.kind === "loading"}
          >
            {status.kind === "loading" ? "Scanning…" : "Scan devices"}
          </button>
        </header>

        {activeView === "companion" && (
          <section className="device-panel companion-desktop-panel" aria-label="Android companion pairing">
            <div className="panel-heading">
              <div>
                <p className="eyebrow">Explicit USB pairing</p>
                <h2>Connect a phone to this laptop</h2>
              </div>
              <span className={`connection-badge ${pairingSnapshot?.paired ? "connected" : "disconnected"}`}>
                {pairingSnapshot?.paired
                  ? "Paired"
                  : pairingSnapshot?.waiting_for_companion
                    ? "Waiting"
                    : "Not paired"}
              </span>
            </div>
            <p className="panel-detail companion-desktop-intro">
              Connect a phone with USB debugging enabled and approved. ATSYNC
              opens a loopback-only USB route; the phone receives read-only
              laptop status access after entering this one-time code.
            </p>
            <div className="companion-desktop-controls">
              <label>
                Authorized Android phone
                <select
                  value={companionDeviceId}
                  onChange={(event) => setCompanionDeviceId(event.currentTarget.value)}
                  disabled={pairingBusy || authorizedDevices.length === 0}
                >
                  {authorizedDevices.length === 0 && (
                    <option value="">No authorized ADB phone</option>
                  )}
                  {authorizedDevices.map((device) => (
                    <option key={device.id} value={device.id}>
                      {device.model ?? device.id} · {device.id}
                    </option>
                  ))}
                </select>
              </label>
              <button
                className="submit-task"
                type="button"
                onClick={() => void startCompanionPairing()}
                disabled={pairingBusy || !companionDeviceId}
              >
                {pairingBusy ? "Working…" : "Start pairing"}
              </button>
            </div>
            {pairingOffer && (
              <div className="companion-pairing-status">
                <div>
                  <p className="eyebrow">
                    {pairingSnapshot?.paired
                      ? "Session established"
                      : pairingSnapshot?.waiting_for_companion
                        ? "Enter this code on the phone"
                        : "No active session"}
                  </p>
                  {pairingSnapshot?.waiting_for_companion && (
                    <code className="companion-pairing-code">{pairingOffer.code}</code>
                  )}
                  <p className="panel-detail">
                    Target: {pairingOffer.device_id}
                    {pairingSnapshot?.waiting_for_companion &&
                      " · One-time code expires within 5 minutes"}
                  </p>
                </div>
                <button
                  className="cancel-task"
                  type="button"
                  onClick={() => void stopCompanionPairing()}
                  disabled={pairingBusy}
                >
                  Revoke / stop
                </button>
              </div>
            )}
            {pairingError && <p className="task-error" role="alert">{pairingError}</p>}
            <div className="companion-desktop-boundary">
              This milestone exposes only laptop name and online/session status.
              It does not expose a terminal, arbitrary commands, screen capture,
              or remote input.
            </div>
          </section>
        )}

        {activeView === "devices" && (
          <>
            <section className="device-panel worker-panel" aria-label="Detected Android devices">
              <div className="panel-heading">
                <div>
                  <p className="eyebrow">ADB discovery</p>
                  <h2>{data?.devices.length ?? 0} device{data?.devices.length === 1 ? "" : "s"} detected</h2>
                </div>
                <span className={`connection-badge ${computeDevices.length > 0 ? "connected" : "disconnected"}`}>
                  {computeDevices.length} compatible
                </span>
              </div>
              {(data?.devices ?? []).map((device) => (
                <div className="device-row" key={device.id}>
                  <div className="device-icon" aria-hidden="true">A</div>
                  <div>
                    <p className="panel-title">{device.model ?? device.id}</p>
                    <p className="panel-detail">
                      {device.id} · ADB {device.connection_state} · {device.compute_message}
                    </p>
                    {device.capabilities && (
                      <p className="panel-detail">
                        Protocol {device.capabilities.protocol_version} · {device.capabilities.supported_operations.join(", ")}
                        {device.capabilities.architecture && ` · ${device.capabilities.architecture}`}
                      </p>
                    )}
                  </div>
                  <span className={`connection-badge ${device.compute_supported ? "connected" : device.authorized ? "error" : "disconnected"}`}>
                    {device.compute_supported ? "Ready" : device.authorized ? "Unsupported" : device.connection_state}
                  </span>
                </div>
              ))}
              {data?.devices.length === 0 && (
                <div className="empty-device">
                  <div className="device-outline" aria-hidden="true"><span /></div>
                  <div>
                    <p className="panel-title">No ADB devices found</p>
                    <p className="panel-detail">Connect an Android device with USB debugging enabled, or connect it to ADB over the network.</p>
                  </div>
                </div>
              )}
            </section>
            {deviceError && <p className="task-error" role="alert">{deviceError}</p>}
            {deviceDetails && (
              <section className="device-panel device-details-panel" aria-label="Device details">
                <div className="panel-heading">
                  <div>
                    <p className="eyebrow">Detected device</p>
                    <h2>{deviceDetails.model ?? "Android device"}</h2>
                  </div>
                  <span className={`connection-badge ${deviceDetails.lock_status === "locked" ? "connected" : deviceDetails.lock_status === "unlocked" ? "error" : "disconnected"}`}>
                    Bootloader {deviceDetails.lock_status}
                  </span>
                </div>
                <dl className="details-grid">
                  <div><dt>Device ID</dt><dd>{deviceDetails.device_id}</dd></div>
                  <div><dt>Model</dt><dd>{deviceDetails.model ?? "Unknown"}</dd></div>
                  <div><dt>Brand</dt><dd>{deviceDetails.brand ?? "Unknown"}</dd></div>
                  <div><dt>Product</dt><dd>{deviceDetails.product ?? "Unknown"}</dd></div>
                  <div><dt>Android</dt><dd>{deviceDetails.android_version ?? "Unknown"} · API {deviceDetails.sdk_level ?? "Unknown"}</dd></div>
                  <div><dt>Verified boot</dt><dd>{deviceDetails.verified_boot_state ?? "Unknown"}</dd></div>
                </dl>
                <div className="device-actions">
                  <button
                    type="button"
                    onClick={() => void openUrl(deviceDetails.bootloader_search_url)}
                    disabled={!deviceDetails.bootloader_search_url}
                  >
                    Search bootloader unlock
                  </button>
                  <button
                    type="button"
                    onClick={() => void openUrl(deviceDetails.firmware_search_url)}
                    disabled={!deviceDetails.firmware_search_url}
                  >
                    Search official firmware
                  </button>
                </div>
              </section>
            )}
            <section className="device-panel worker-panel" aria-label="Registered workers">
            <div className="panel-heading">
              <div>
                <p className="eyebrow">Persistent worker registry</p>
                <h2>{workers.length === 0 ? "Not used by 1.0 tasks" : `${workers.length} worker${workers.length === 1 ? "" : "s"}`}</h2>
              </div>
              <span className={`connection-badge ${workers.length === 0 ? "disconnected" : "connected"}`}>
                {workers.length === 0 ? "One-shot mode" : "Registered"}
              </span>
            </div>
            {workers.length === 0 ? (
              <div className="empty-device">
                <div className="device-outline" aria-hidden="true"><span /></div>
                <div>
                  <p className="panel-title">No persistent worker service is installed</p>
                  <p className="panel-detail">
                    ATSYNC 1.0 starts a short-lived, fixed ADB worker for each distributed task. Compatible devices are listed above and selected in Tasks.
                  </p>
                </div>
              </div>
            ) : (
              workers.map((worker) => (
                <div className="device-row" key={worker.worker_id}>
                  <div className="device-icon" aria-hidden="true">W</div>
                  <div>
                    <p className="panel-title">{worker.worker_id}</p>
                    <p className="panel-detail">
                      Device {worker.device_id} · Protocol {worker.protocol_version} · {worker.status}
                    </p>
                  </div>
                </div>
              ))
            )}
          </section>
          </>
        )}

        {activeView === "tasks" && (
          <section className="device-panel worker-panel" aria-label={taskMode === "distributed" ? "Distributed compute tasks" : "Local compute tasks"}>
            <div className="panel-heading">
              <div>
                <p className="eyebrow">{taskMode === "distributed" ? "Distributed compute" : "Local compute"}</p>
                <h2>{taskCount === 0 ? "No tasks submitted" : `${taskCount} task${taskCount === 1 ? "" : "s"}`}</h2>
              </div>
              <span className={`connection-badge ${taskMode === "distributed" ? "connected" : "disconnected"}`}>
                {taskMode === "distributed"
                  ? `Controller + ${selectedDeviceIds.length} worker${selectedDeviceIds.length === 1 ? "" : "s"}`
                  : "Controller only"}
              </span>
            </div>
            <form
              className={`task-form ${taskMode === "distributed" ? "distributed-task-form" : ""}`}
              onSubmit={(event) => {
                event.preventDefault();
                void submitTask();
              }}
            >
              <label>
                Execution
                <select
                  value={taskMode}
                  onChange={(event) => {
                    const mode = event.currentTarget.value as "local" | "distributed";
                    setTaskMode(mode);
                    if (mode === "distributed") {
                      setTaskOperation("prime-count");
                      setTaskInput((current) => Number(current) < 100 ? "10000" : current);
                    }
                  }}
                >
                  <option value="local">Controller only</option>
                  <option value="distributed" disabled={computeDevices.length === 0}>
                    Controller + Android workers
                  </option>
                </select>
              </label>
              {taskMode === "distributed" && (
                <label>
                  Android workers for {taskOperation}
                  <select
                    multiple
                    size={Math.min(Math.max(operationDevices.length, 2), 5)}
                    value={selectedDeviceIds}
                    onChange={(event) => {
                      const selected = Array.from(
                        event.currentTarget.selectedOptions,
                        (option) => option.value,
                      );
                      if (selected.length > MAX_ANDROID_WORKERS_PER_TASK) {
                        setTaskError(`Select no more than ${MAX_ANDROID_WORKERS_PER_TASK} Android workers.`);
                        return;
                      }
                      setSelectedDeviceIds(selected);
                      setTaskError(null);
                    }}
                  >
                    {operationDevices.map((device) => (
                      <option key={device.id} value={device.id}>
                        {device.model ?? device.id} · {device.id}
                      </option>
                    ))}
                  </select>
                  <small className="worker-selection-hint">
                    Choose up to {MAX_ANDROID_WORKERS_PER_TASK}; hold Ctrl to select multiple.
                    Only workers advertising this operation are listed.
                  </small>
                </label>
              )}
              <label>
                Operation
                <select
                  value={taskOperation}
                  onChange={(event) => {
                    setTaskOperation(
                      event.currentTarget.value as
                        | "fibonacci"
                        | "prime-count"
                        | "sum-squares",
                    );
                    setSelectedDeviceIds([]);
                  }}
                >
                  <option value="fibonacci" disabled={taskMode === "distributed"}>
                    Fibonacci (controller only)
                  </option>
                  <option value="prime-count">Prime count</option>
                  <option value="sum-squares">Sum of squares</option>
                </select>
              </label>
              <label>
                Input
                <input
                  type="number"
                  min={taskMode === "distributed" ? 100 : 0}
                  max={taskMode === "distributed" ? 100000 : taskOperation === "fibonacci" ? 93 : 1000000}
                  value={taskInput}
                  onChange={(event) => setTaskInput(event.currentTarget.value)}
                />
              </label>
              <div className="task-actions">
                <button
                  className="submit-task"
                  type="submit"
                  disabled={
                    taskBusy ||
                    (taskMode === "distributed" &&
                      (selectedDeviceIds.length === 0 ||
                        selectedDeviceIds.length > MAX_ANDROID_WORKERS_PER_TASK))
                  }
                >
                  {taskBusy
                    ? "Computing…"
                    : taskMode === "distributed"
                      ? "Run distributed"
                      : "Run locally"}
                </button>
                {activeDistributedTaskId && (
                  <button
                    className="cancel-task"
                    type="button"
                    onClick={() => void cancelDistributedTask()}
                  >
                    Cancel task
                  </button>
                )}
              </div>
            </form>
            {taskProgress && (
              <p className={`task-progress ${taskProgress.stage}`} role="status">
                {taskProgress.message}
              </p>
            )}
            {taskError && <p className="task-error" role="alert">{taskError}</p>}
            {taskMode === "distributed" && distributedResults.length > 0 && (
              <div className="distributed-results">
                {distributedResults.map((result, index) => {
                  const baselineMs = Math.max(1, result.local_baseline_duration_ms);
                  const distributedMs = Math.max(1, result.total_duration_ms);
                  const comparativeLabel = distributedMs <= baselineMs
                    ? `${(baselineMs / distributedMs).toFixed(2)}× faster`
                    : `${(distributedMs / baselineMs).toFixed(1)}× slower`;
                  const workerIds = result.android_contributions
                    .map((contribution) => contribution.device_id)
                    .join(", ");
                  return (
                    <article className="distributed-result" key={`${workerIds}-${result.limit}-${index}`}>
                      <div className="distributed-result-heading">
                        <div>
                          <p className="panel-title">
                            {result.operation === "prime-count" ? "Prime count" : "Sum of squares"} through {result.limit.toLocaleString()}
                          </p>
                          <p className="panel-detail">
                            Combined {result.result_valid ? "verified" : "validation failed"} · {result.android_contributions.length} Android worker{result.android_contributions.length === 1 ? "" : "s"}
                          </p>
                        </div>
                        <strong>{result.combined_result.toLocaleString()}</strong>
                      </div>
                      <div className="contribution-grid">
                        <div>
                          <span>Controller contribution</span>
                          <strong>{result.controller_result.toLocaleString()}</strong>
                          <small>
                            {result.controller_range[0].toLocaleString()}–{result.controller_range[1].toLocaleString()} · {result.controller_range[1] - result.controller_range[0] + 1} values · {result.controller_duration_ms} ms
                          </small>
                          <small>
                            {result.measured_controller_items_per_second.toLocaleString(undefined, { maximumFractionDigits: 0 })} benchmark items/s
                          </small>
                        </div>
                        {result.android_contributions.map((contribution) => (
                          <div key={contribution.device_id}>
                            <span>Android · {contribution.device_id}</span>
                            <strong>{contribution.result.toLocaleString()}</strong>
                            <small>
                              {contribution.range[0].toLocaleString()}–{contribution.range[1].toLocaleString()} · {contribution.range[1] - contribution.range[0] + 1} values · {contribution.duration_ms} ms
                            </small>
                            <small>
                              {contribution.measured_items_per_second.toLocaleString(undefined, { maximumFractionDigits: 0 })} items/s (ADB included)
                            </small>
                          </div>
                        ))}
                        <div>
                          <span>Measured total</span>
                          <strong>{result.total_duration_ms} ms</strong>
                          <small>{comparativeLabel} vs local-only: {result.local_baseline_duration_ms} ms; includes setup, benchmarks, and validation</small>
                        </div>
                      </div>
                    </article>
                  );
                })}
              </div>
            )}
            {taskMode === "local" ? (
              tasks.length === 0 ? (
                <div className="empty-device">
                  <div className="device-outline" aria-hidden="true"><span /></div>
                  <div>
                    <p className="panel-title">No compute work has been submitted</p>
                    <p className="panel-detail">Local tasks execute on the Windows controller only.</p>
                  </div>
                </div>
              ) : (
                tasks.map((task) => (
                  <div className="task-row" key={task.task_id}>
                    <div>
                      <p className="panel-title">{task.task_id} · {task.operation}</p>
                      <p className="panel-detail">Input {task.input}</p>
                    </div>
                    <div className="task-result">
                      <span className={`connection-badge ${task.status === "completed" ? "connected" : task.status === "failed" ? "error" : "disconnected"}`}>
                        {task.status}
                      </span>
                      {(task.result || task.error) && (
                        <code>{task.result ?? task.error}</code>
                      )}
                    </div>
                  </div>
                ))
              )
            ) : (
              distributedResults.length === 0 && (
                <div className="empty-device">
                  <div className="device-outline" aria-hidden="true"><span /></div>
                  <div>
                    <p className="panel-title">Ready to share a bounded workload</p>
                    <p className="panel-detail">The controller benchmarks both devices, partitions prime counting, executes the ranges in parallel, and validates the merged result.</p>
                  </div>
                </div>
              )
            )}
          </section>
        )}

        {activeView === "overview" && status.kind === "loading" && (
          <section className="state-panel" aria-live="polite">
            <div className="spinner" aria-hidden="true" />
            <div>
              <p className="panel-title">Checking controller status</p>
              <p className="panel-detail">Reading the local ADB environment.</p>
            </div>
          </section>
        )}

        {activeView === "overview" && status.kind === "error" && (
          <section className="state-panel error" role="alert">
            <div className="state-symbol">!</div>
            <div>
              <p className="panel-title">Status unavailable</p>
              <p className="panel-detail">{status.message}</p>
            </div>
          </section>
        )}

        {activeView === "overview" && status.kind === "ready" && data && (
          <>
            <section className="summary-grid" aria-label="Controller summary">
              <article className="summary-card">
                <div className="card-label">Controller</div>
                <div className="card-value">Ready</div>
                <div className="card-detail">Desktop application boundary active</div>
              </article>
              <article className="summary-card">
                <div className="card-label">ADB</div>
                <div className="card-value">{data.adb_available ? "Available" : "Unavailable"}</div>
                <div className="card-detail">
                  {data.adb_available ? "Local Android Debug Bridge" : "Executable not found"}
                </div>
              </article>
              <article className="summary-card">
                <div className="card-label">Authorized ADB</div>
                <div className="card-value">{data.connected_devices}</div>
                <div className="card-detail">
                  {computeDevices.length} compatible compute worker{computeDevices.length === 1 ? "" : "s"}
                </div>
              </article>
              <article className="summary-card">
                <div className="card-label">Battery</div>
                <div className="card-value">
                  {resources?.battery_percent != null ? `${resources.battery_percent}%` : "Unknown"}
                </div>
                <div className="card-detail">
                  {resources?.message ?? "No device telemetry requested"}
                </div>
              </article>
              <article className="summary-card">
                <div className="card-label">CPU load average (1 min)</div>
                <div className="card-value">
                  {resources?.cpu_load_average_1m != null
                    ? resources.cpu_load_average_1m.toFixed(2)
                    : "Unknown"}
                </div>
                <div className="card-detail">Linux load average; not CPU utilization</div>
              </article>
              <article className="summary-card">
                <div className="card-label">Available memory</div>
                <div className="card-value">
                  {resources?.available_memory_mb != null
                    ? `${resources.available_memory_mb.toLocaleString()} MB`
                    : "Unknown"}
                </div>
                <div className="card-detail">Android MemAvailable snapshot</div>
              </article>
              <article className="summary-card">
                <div className="card-label">Thermal status</div>
                <div className="card-value">{resources?.thermal_status ?? "Unknown"}</div>
                <div className="card-detail">Reported by Android thermal service</div>
              </article>
            </section>

            {data.devices.length === 0 ? (
              <section className="device-panel">
                <div className="panel-heading">
                  <div>
                    <p className="eyebrow">ADB devices</p>
                    <h2>No devices connected</h2>
                  </div>
                  <span className={`connection-badge ${data.state}`}>
                    {data.state === "error" ? "Error" : "Disconnected"}
                  </span>
                </div>
                <div className="empty-device">
                  <div className="device-outline" aria-hidden="true">
                    <span />
                  </div>
                  <div>
                    <p className="panel-title">Connect an Android device to ADB</p>
                    <p className="panel-detail">
                      Enable USB debugging, accept the authorization prompt, or connect an ADB device over the network.
                    </p>
                  </div>
                </div>
              </section>
            ) : (
              <section className="device-panel">
                <div className="panel-heading">
                  <div>
                    <p className="eyebrow">ADB devices</p>
                    <h2>{data.connected_devices} authorized · {data.devices.length} detected</h2>
                  </div>
                  <span className={`connection-badge ${computeDevices.length > 0 ? "connected" : "disconnected"}`}>
                    {computeDevices.length} compatible
                  </span>
                </div>
                {data.devices.map((device) => (
                  <div className="device-row" key={device.id}>
                    <div className="device-icon" aria-hidden="true">A</div>
                    <div>
                      <p className="panel-title">{device.model ?? "Android device"}</p>
                      <p className="panel-detail">
                        {device.id} · ADB {device.connection_state} · {device.compute_message}
                      </p>
                      {device.capabilities && (
                        <p className="panel-detail">
                          Protocol {device.capabilities.protocol_version} · {device.capabilities.supported_operations.join(", ")}
                          {device.capabilities.architecture && ` · ${device.capabilities.architecture}`}
                        </p>
                      )}
                    </div>
                    <span className={`connection-badge ${device.compute_supported ? "connected" : device.authorized ? "error" : "disconnected"}`}>
                      {device.compute_supported ? "Ready" : device.authorized ? "Unsupported" : device.connection_state}
                    </span>
                  </div>
                ))}
              </section>
            )}
          </>
        )}
      </main>
    </div>
  );
}

export default App;
