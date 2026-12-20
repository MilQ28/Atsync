import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import "./App.css";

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

type DistributedTaskResult = {
  operation: "prime-count";
  limit: number;
  controller_result: number;
  android_result: number;
  combined_result: number;
  android_device_id: string;
  controller_range: [number, number];
  android_range: [number, number];
  controller_duration_ms: number;
  android_duration_ms: number;
  total_duration_ms: number;
  local_baseline_duration_ms: number;
  measured_controller_items_per_second: number;
  measured_android_items_per_second: number;
  result_valid: boolean;
};

function App() {
  const [status, setStatus] = useState<StatusState>({ kind: "loading" });
  const [activeView, setActiveView] = useState<"overview" | "devices" | "tasks">("overview");
  const [workers, setWorkers] = useState<WorkerSnapshot[]>([]);
  const [resources, setResources] = useState<DeviceResources | null>(null);
  const [deviceDetails, setDeviceDetails] = useState<DeviceDetails | null>(null);
  const [selectedDeviceId, setSelectedDeviceId] = useState("");
  const [deviceError, setDeviceError] = useState<string | null>(null);
  const [deviceRefreshRevision, setDeviceRefreshRevision] = useState(0);
  const [tasks, setTasks] = useState<TaskSnapshot[]>([]);
  const [taskOperation, setTaskOperation] = useState<"fibonacci" | "prime-count">("fibonacci");
  const [taskInput, setTaskInput] = useState("10");
  const [taskMode, setTaskMode] = useState<"local" | "distributed">("local");
  const [distributedResults, setDistributedResults] = useState<DistributedTaskResult[]>([]);
  const [taskError, setTaskError] = useState<string | null>(null);
  const [taskBusy, setTaskBusy] = useState(false);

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
    } catch (error) {
      setStatus({
        kind: "error",
        message: error instanceof Error ? error.message : String(error),
      });
      setSelectedDeviceId("");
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
    setTaskBusy(true);
    try {
      if (taskMode === "distributed") {
        if (taskOperation !== "prime-count") {
          setTaskError("Distributed execution currently supports prime-count only.");
          return;
        }
        const selectedDevice = data?.devices.find((device) => device.id === selectedDeviceId);
        if (!selectedDevice?.compute_supported) {
          setTaskError("Select an authorized, compatible Android compute device.");
          return;
        }
        const result = await invoke<DistributedTaskResult>("execute_distributed_prime_count", {
          deviceId: selectedDevice.id,
          limit: input,
        });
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
      setTaskError(error instanceof Error ? error.message : String(error));
    } finally {
      setTaskBusy(false);
    }
  };

  const data = status.kind === "ready" ? status.data : null;
  const computeDevices = data?.devices.filter((device) => device.compute_supported) ?? [];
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
                  : taskMode === "distributed"
                    ? "Distributed compute"
                    : "Local compute"}
            </p>
            <h1>
              {activeView === "overview"
                ? "Controller"
                : activeView === "devices"
                  ? "Devices"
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
                {taskMode === "distributed" ? "Controller + Android" : "Controller only"}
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
                    if (mode === "distributed") setTaskOperation("prime-count");
                  }}
                >
                  <option value="local">Controller only</option>
                  <option value="distributed" disabled={computeDevices.length === 0}>
                    Controller + Android worker
                  </option>
                </select>
              </label>
              {taskMode === "distributed" && (
                <label>
                  Android worker
                  <select
                    value={selectedDeviceId}
                    onChange={(event) => setSelectedDeviceId(event.currentTarget.value)}
                  >
                    {computeDevices.map((device) => (
                      <option key={device.id} value={device.id}>
                        {device.model ?? device.id} · {device.id}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <label>
                Operation
                <select
                  value={taskOperation}
                  onChange={(event) =>
                    setTaskOperation(event.currentTarget.value as "fibonacci" | "prime-count")
                  }
                >
                  <option value="fibonacci" disabled={taskMode === "distributed"}>
                    Fibonacci (controller only)
                  </option>
                  <option value="prime-count">Prime count</option>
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
              <button
                className="submit-task"
                type="submit"
                disabled={taskBusy || (taskMode === "distributed" && !selectedDeviceId)}
              >
                {taskBusy
                  ? "Computing…"
                  : taskMode === "distributed"
                    ? "Run distributed"
                    : "Run locally"}
              </button>
            </form>
            {taskError && <p className="task-error" role="alert">{taskError}</p>}
            {taskMode === "distributed" && distributedResults.length > 0 && (
              <div className="distributed-results">
                {distributedResults.map((result, index) => {
                  const baselineMs = Math.max(1, result.local_baseline_duration_ms);
                  const distributedMs = Math.max(1, result.total_duration_ms);
                  const comparativeLabel = distributedMs <= baselineMs
                    ? `${(baselineMs / distributedMs).toFixed(2)}× faster`
                    : `${(distributedMs / baselineMs).toFixed(1)}× slower`;
                  return (
                    <article className="distributed-result" key={`${result.android_device_id}-${result.limit}-${index}`}>
                      <div className="distributed-result-heading">
                        <div>
                          <p className="panel-title">Prime count through {result.limit.toLocaleString()}</p>
                          <p className="panel-detail">
                            Combined {result.result_valid ? "verified" : "validation failed"} · Device {result.android_device_id}
                          </p>
                        </div>
                        <strong>{result.combined_result.toLocaleString()}</strong>
                      </div>
                      <div className="contribution-grid">
                        <div>
                          <span>Controller contribution</span>
                          <strong>{result.controller_result.toLocaleString()}</strong>
                          <small>{result.controller_range[0].toLocaleString()}–{result.controller_range[1].toLocaleString()} · {result.controller_duration_ms} ms</small>
                        </div>
                        <div>
                          <span>Android contribution</span>
                          <strong>{result.android_result.toLocaleString()}</strong>
                          <small>{result.android_range[0].toLocaleString()}–{result.android_range[1].toLocaleString()} · {result.android_duration_ms} ms</small>
                        </div>
                        <div>
                          <span>Measured total</span>
                          <strong>{result.total_duration_ms} ms</strong>
                          <small>{comparativeLabel} vs local-only: {result.local_baseline_duration_ms} ms</small>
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
