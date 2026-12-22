import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./DeviceMonitor.css";

type MonitorDevice = {
  id: string;
  model: string | null;
  authorized: boolean;
  connection_state: string;
};

type DeviceResources = {
  device_id: string;
  battery_percent: number | null;
  battery_temperature_celsius: number | null;
  charging_source: string | null;
  battery_health: string | null;
  display_wake_state: string | null;
  cpu_load_average_1m: number | null;
  available_memory_mb: number | null;
  thermal_status: string | null;
  status: "available" | "error";
  message: string;
};

type ThrottlingLabInfo = {
  online_cores: number[];
  taskset_available: boolean;
  timeout_available: boolean;
};

type ThrottleTestSnapshot = {
  test_id: string;
  device_id: string;
  core_id: number;
  duration_limit_seconds: number;
  elapsed_seconds: number;
  status: "running" | "completed" | "cancelled" | "stopped" | "failed";
  starting_temperature_celsius: number | null;
  current_temperature_celsius: number | null;
  peak_temperature_celsius: number | null;
  thermal_status: string | null;
  starting_frequency_mhz: number | null;
  current_frequency_mhz: number | null;
  completed_batches: number | null;
  batches_per_second: number | null;
  message: string | null;
};

type Reading = {
  capturedAt: number;
  battery: number | null;
  batteryTemperature: number | null;
  thermal: string | null;
};

const POLL_INTERVALS = [
  { value: 5_000, label: "5 seconds" },
  { value: 10_000, label: "10 seconds" },
  { value: 30_000, label: "30 seconds" },
];

function isThermalElevated(status: string | null): boolean {
  if (!status) return false;
  return ["severe", "critical", "emergency", "shutdown"].includes(
    status.toLowerCase(),
  );
}

function formatMetric(value: number | null, suffix = ""): string {
  return value === null ? "Unavailable" : `${value}${suffix}`;
}

export default function DeviceMonitor({
  devices,
}: {
  devices: MonitorDevice[];
}) {
  const authorizedDevices = useMemo(
    () =>
      devices.filter(
        (device) =>
          device.authorized && device.connection_state === "device",
      ),
    [devices],
  );
  const [deviceId, setDeviceId] = useState("");
  const [intervalMs, setIntervalMs] = useState(10_000);
  const [monitoring, setMonitoring] = useState(true);
  const [snapshot, setSnapshot] = useState<DeviceResources | null>(null);
  const [capturedAt, setCapturedAt] = useState<number | null>(null);
  const [readings, setReadings] = useState<Reading[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [polling, setPolling] = useState(false);
  const [throttlingInfo, setThrottlingInfo] =
    useState<ThrottlingLabInfo | null>(null);
  const [throttleTest, setThrottleTest] =
    useState<ThrottleTestSnapshot | null>(null);
  const [selectedCore, setSelectedCore] = useState<number | null>(null);
  const [testDuration, setTestDuration] = useState(5);
  const [throttleBusy, setThrottleBusy] = useState(false);
  const [throttleError, setThrottleError] = useState<string | null>(null);

  useEffect(() => {
    setDeviceId((current) =>
      authorizedDevices.some((device) => device.id === current)
        ? current
        : (authorizedDevices[0]?.id ?? ""),
    );
  }, [authorizedDevices]);

  useEffect(() => {
    if (!deviceId || !monitoring) return;
    let active = true;
    let timer: number | undefined;

    const poll = async () => {
      if (!active) return;
      setPolling(true);
      try {
        const next = await invoke<DeviceResources>("get_device_resources", {
          deviceId,
        });
        if (active) {
          setSnapshot(next);
          setCapturedAt(Date.now());
          setError(next.status === "error" ? next.message : null);
          if (next.status === "available") {
            setReadings((current) =>
              [
                {
                  capturedAt: Date.now(),
                  battery: next.battery_percent,
                  batteryTemperature: next.battery_temperature_celsius,
                  thermal: next.thermal_status,
                },
                ...current,
              ].slice(0, 20),
            );
          }
        }
      } catch (reason) {
        if (active) {
          setError(reason instanceof Error ? reason.message : String(reason));
        }
      } finally {
        if (active) {
          setPolling(false);
          timer = window.setTimeout(() => void poll(), intervalMs);
        }
      }
    };

    void poll();
    return () => {
      active = false;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [deviceId, intervalMs, monitoring]);

  useEffect(() => {
    setSnapshot(null);
    setCapturedAt(null);
    setReadings([]);
    setError(null);
  }, [deviceId]);

  useEffect(() => {
    if (!deviceId) {
      setThrottlingInfo(null);
      setThrottleError(null);
      return;
    }

    let active = true;
    setThrottlingInfo(null);
    setThrottleError(null);
    void invoke<ThrottlingLabInfo>("get_throttling_lab_info", { deviceId })
      .then((info) => {
        if (!active) return;
        setThrottlingInfo(info);
        setSelectedCore((current) =>
          current !== null && info.online_cores.includes(current)
            ? current
            : (info.online_cores[0] ?? null),
        );
      })
      .catch((reason: unknown) => {
        if (active) {
          setThrottleError(
            reason instanceof Error ? reason.message : String(reason),
          );
        }
      });

    return () => {
      active = false;
    };
  }, [deviceId]);

  useEffect(() => {
    let active = true;
    let timer: number | undefined;

    const pollTest = async () => {
      try {
        const current = await invoke<ThrottleTestSnapshot | null>(
          "get_throttle_test",
        );
        if (active) {
          setThrottleTest(current);
          if (current?.status === "running") {
            timer = window.setTimeout(() => void pollTest(), 1_000);
          }
        }
      } catch (reason) {
        if (active) {
          setThrottleError(
            reason instanceof Error ? reason.message : String(reason),
          );
        }
      }
    };

    void pollTest();
    return () => {
      active = false;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [throttleTest?.status]);

  const startThrottleTest = async () => {
    if (!deviceId || selectedCore === null) return;
    const confirmed = window.confirm(
      `Run a CPU-only workload on core ${selectedCore} for up to ${testDuration} seconds? The test automatically stops if phone safety readings become unsafe or unavailable.`,
    );
    if (!confirmed) return;

    setThrottleBusy(true);
    setThrottleError(null);
    try {
      const current = await invoke<ThrottleTestSnapshot>(
        "start_throttle_test",
        {
          deviceId,
          coreId: selectedCore,
          durationSeconds: testDuration,
        },
      );
      setThrottleTest(current);
    } catch (reason) {
      setThrottleError(
        reason instanceof Error ? reason.message : String(reason),
      );
    } finally {
      setThrottleBusy(false);
    }
  };

  const cancelThrottleTest = async () => {
    setThrottleBusy(true);
    setThrottleError(null);
    try {
      const current = await invoke<ThrottleTestSnapshot>(
        "cancel_throttle_test",
      );
      setThrottleTest(current);
    } catch (reason) {
      setThrottleError(
        reason instanceof Error ? reason.message : String(reason),
      );
    } finally {
      setThrottleBusy(false);
    }
  };

  const alerts: string[] = [];
  if (
    snapshot?.battery_temperature_celsius !== null &&
    snapshot?.battery_temperature_celsius !== undefined &&
    snapshot.battery_temperature_celsius >= 45
  ) {
    alerts.push(
      `Battery temperature is ${snapshot.battery_temperature_celsius.toFixed(1)}°C. Stop compute tasks and let the phone cool.`,
    );
  }
  if (isThermalElevated(snapshot?.thermal_status ?? null)) {
    alerts.push(
      `Android reports ${snapshot?.thermal_status} thermal status. Avoid additional workload.`,
    );
  }
  if (snapshot?.battery_health && snapshot.battery_health !== "Good") {
    alerts.push(`Android reports battery health: ${snapshot.battery_health}.`);
  }
  if (snapshot?.battery_percent !== null && snapshot?.battery_percent !== undefined && snapshot.battery_percent <= 15) {
    alerts.push("Battery is at or below 15%.");
  }
  if (snapshot?.available_memory_mb !== null && snapshot?.available_memory_mb !== undefined && snapshot.available_memory_mb <= 256) {
    alerts.push("Available memory is low (256 MB or less).");
  }

  const activeDevice = authorizedDevices.find((device) => device.id === deviceId);
  const lastUpdated = capturedAt
    ? new Date(capturedAt).toLocaleTimeString()
    : "No readings yet";

  return (
    <section className="device-panel monitor-panel" aria-label="Android phone monitor">
      <div className="panel-heading">
        <div>
          <p className="eyebrow">Read-only ADB monitoring</p>
          <h2>Phone health and status</h2>
        </div>
        <span
          className={`connection-badge ${deviceId && monitoring ? "connected" : "disconnected"}`}
          role="status"
        >
          {!deviceId
            ? "No device"
            : monitoring
              ? polling
                ? "Updating"
                : "Monitoring"
              : "Paused"}
        </span>
      </div>

      <div className="monitor-toolbar">
        <label>
          Android phone
          <select
            value={deviceId}
            onChange={(event) => setDeviceId(event.currentTarget.value)}
            disabled={authorizedDevices.length === 0}
          >
            {authorizedDevices.length === 0 && (
              <option value="">No authorized ADB phone</option>
            )}
            {authorizedDevices.map((device) => (
              <option key={device.id} value={device.id}>
                {device.model ?? "Android phone"} · {device.id}
              </option>
            ))}
          </select>
        </label>
        <label>
          Update interval
          <select
            value={intervalMs}
            onChange={(event) => setIntervalMs(Number(event.currentTarget.value))}
          >
            {POLL_INTERVALS.map((interval) => (
              <option key={interval.value} value={interval.value}>
                {interval.label}
              </option>
            ))}
          </select>
        </label>
        <button
          className={monitoring ? "cancel-task" : "submit-task"}
          type="button"
          onClick={() => setMonitoring((current) => !current)}
          disabled={!deviceId}
        >
          {monitoring ? "Pause monitoring" : "Resume monitoring"}
        </button>
        <span className="monitor-updated" role="status">
          Last update: {lastUpdated}
        </span>
      </div>

      {authorizedDevices.length === 0 ? (
        <div className="empty-device">
          <div className="device-outline" aria-hidden="true"><span /></div>
          <div>
            <p className="panel-title">No authorized phone available</p>
            <p className="panel-detail">
              Connect the phone with USB debugging enabled and approve its ADB authorization.
            </p>
          </div>
        </div>
      ) : (
        <>
          <div className="monitor-device-line">
            <span className="status-dot" />
            <strong>{activeDevice?.model ?? "Android phone"}</strong>
            <span>{deviceId}</span>
            <span>ADB connected</span>
          </div>

          {alerts.length > 0 && (
            <div className="monitor-alerts" role="alert">
              <strong>Attention</strong>
              <ul>
                {alerts.map((alert) => <li key={alert}>{alert}</li>)}
              </ul>
            </div>
          )}

          <div className="monitor-grid" aria-live="polite">
            <article className="monitor-metric">
              <span>Battery</span>
              <strong>{formatMetric(snapshot?.battery_percent ?? null, "%")}</strong>
              <small>{snapshot?.charging_source ?? "Charging state unavailable"}</small>
            </article>
            <article className="monitor-metric">
              <span>Battery temperature</span>
              <strong>
                {snapshot?.battery_temperature_celsius == null
                  ? "Unavailable"
                  : `${snapshot.battery_temperature_celsius.toFixed(1)}°C`}
              </strong>
              <small>Android battery sensor</small>
            </article>
            <article className="monitor-metric">
              <span>Thermal status</span>
              <strong>{snapshot?.thermal_status ?? "Unavailable"}</strong>
              <small>Android thermal service</small>
            </article>
            <article className="monitor-metric">
              <span>Battery health</span>
              <strong>{snapshot?.battery_health ?? "Unavailable"}</strong>
              <small>Android battery service</small>
            </article>
            <article className="monitor-metric">
              <span>System wake state</span>
              <strong>{snapshot?.display_wake_state ?? "Unavailable"}</strong>
              <small>Not a physical screen diagnostic</small>
            </article>
            <article className="monitor-metric">
              <span>CPU load average · 1 min</span>
              <strong>
                {snapshot?.cpu_load_average_1m == null
                  ? "Unavailable"
                  : snapshot.cpu_load_average_1m.toFixed(2)}
              </strong>
              <small>Load average, not CPU utilization</small>
            </article>
            <article className="monitor-metric">
              <span>Available memory</span>
              <strong>
                {snapshot?.available_memory_mb == null
                  ? "Unavailable"
                  : `${snapshot.available_memory_mb.toLocaleString()} MB`}
              </strong>
              <small>Android MemAvailable</small>
            </article>
          </div>

          <section className="throttle-lab" aria-labelledby="throttle-lab-title">
            <div className="monitor-history-heading">
              <div>
                <p className="eyebrow">Optional, bounded workload</p>
                <h3 id="throttle-lab-title">Short CPU test</h3>
              </div>
              <span role="status">
                {throttleTest?.status === "running"
                  ? "Test running"
                  : throttlingInfo
                    ? `${throttlingInfo.online_cores.length} online cores`
                    : "Checking phone"}
              </span>
            </div>
            <p className="panel-detail">
              Runs a simple CPU loop on one selected core. This is a brief
              throughput sample, not a sustained stress test or a universal
              performance score. Battery temperature may differ from CPU
              temperature.
            </p>
            <div className="throttle-controls">
              <label>
                CPU core
                <select
                  value={selectedCore ?? ""}
                  onChange={(event) =>
                    setSelectedCore(
                      event.currentTarget.value
                        ? Number(event.currentTarget.value)
                        : null,
                    )
                  }
                  disabled={
                    !throttlingInfo ||
                    throttleTest?.status === "running" ||
                    throttleBusy
                  }
                >
                  {throttlingInfo?.online_cores.map((core) => (
                    <option key={core} value={core}>
                      Core {core}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Duration limit
                <select
                  value={testDuration}
                  onChange={(event) =>
                    setTestDuration(Number(event.currentTarget.value))
                  }
                  disabled={
                    !throttlingInfo ||
                    throttleTest?.status === "running" ||
                    throttleBusy
                  }
                >
                  {[5, 10, 15].map((seconds) => (
                    <option key={seconds} value={seconds}>
                      {seconds} seconds
                    </option>
                  ))}
                </select>
              </label>
              {throttleTest?.status === "running" ? (
                <button
                  className="cancel-task"
                  type="button"
                  onClick={() => void cancelThrottleTest()}
                  disabled={throttleBusy}
                >
                  {throttleBusy ? "Stopping…" : "Stop test"}
                </button>
              ) : (
                <button
                  className="submit-task"
                  type="button"
                  onClick={() => void startThrottleTest()}
                  disabled={
                    !throttlingInfo ||
                    !throttlingInfo.taskset_available ||
                    !throttlingInfo.timeout_available ||
                    selectedCore === null ||
                    throttleBusy
                  }
                >
                  {throttleBusy ? "Starting…" : "Run short test"}
                </button>
              )}
            </div>
            <p className="throttle-safety-note">
              Safety gate: battery ≥50%, battery temperature &lt;40°C, thermal
              state Normal, Good battery health, and ≥512 MB available memory.
              The test stops on missing telemetry, temperature ≥42°C, thermal
              changes, battery &lt;40%, or memory ≤256 MB.
            </p>
            {throttleError && (
              <p className="task-error" role="alert">
                {throttleError}
              </p>
            )}
            {throttleTest && (
              <div className="throttle-result" aria-live="polite">
                <div className="monitor-grid">
                  <article className="monitor-metric">
                    <span>Test status · core {throttleTest.core_id}</span>
                    <strong>{throttleTest.status}</strong>
                    <progress
                      className="throttle-progress"
                      max={throttleTest.duration_limit_seconds}
                      value={Math.min(
                        throttleTest.elapsed_seconds,
                        throttleTest.duration_limit_seconds,
                      )}
                      aria-label="CPU test duration"
                    />
                    <small>
                      {throttleTest.elapsed_seconds}s /{" "}
                      {throttleTest.duration_limit_seconds}s maximum
                    </small>
                  </article>
                  <article className="monitor-metric">
                    <span>Battery temperature · current / peak</span>
                    <strong>
                      {throttleTest.current_temperature_celsius == null
                        ? "Unavailable"
                        : `${throttleTest.current_temperature_celsius.toFixed(1)}°C`}
                    </strong>
                    <small>
                      Peak{" "}
                      {throttleTest.peak_temperature_celsius == null
                        ? "unavailable"
                        : `${throttleTest.peak_temperature_celsius.toFixed(1)}°C`}
                      {" · "}Start{" "}
                      {throttleTest.starting_temperature_celsius == null
                        ? "unavailable"
                        : `${throttleTest.starting_temperature_celsius.toFixed(1)}°C`}
                      {" · "}Thermal{" "}
                      {throttleTest.thermal_status ?? "unavailable"}
                    </small>
                  </article>
                  <article className="monitor-metric">
                    <span>CPU frequency · start / current</span>
                    <strong>
                      {throttleTest.current_frequency_mhz == null
                        ? "Unavailable"
                        : `${throttleTest.current_frequency_mhz} MHz`}
                    </strong>
                    <small>
                      Start{" "}
                      {throttleTest.starting_frequency_mhz == null
                        ? "unavailable"
                        : `${throttleTest.starting_frequency_mhz} MHz`}
                    </small>
                  </article>
                  <article className="monitor-metric">
                    <span>Measured loop throughput</span>
                    <strong>
                      {throttleTest.batches_per_second == null
                        ? "Unavailable"
                        : `${throttleTest.batches_per_second.toFixed(1)} batches/s`}
                    </strong>
                    <small>
                      {throttleTest.completed_batches == null
                        ? "No completed sample"
                        : `${throttleTest.completed_batches.toLocaleString()} batches`}
                    </small>
                  </article>
                </div>
                <p className="panel-detail">
                  Test {throttleTest.test_id} · {throttleTest.device_id}
                </p>
                {throttleTest.message && (
                  <p className="panel-detail" role="status">
                    {throttleTest.message}
                  </p>
                )}
              </div>
            )}
          </section>

          <div className="monitor-history">
            <div className="monitor-history-heading">
              <div>
                <p className="eyebrow">Recent samples</p>
                <h3>In this session</h3>
              </div>
              <span>{readings.length} / 20</span>
            </div>
            {readings.length === 0 ? (
              <p className="panel-detail">Waiting for the first device reading…</p>
            ) : (
              <div className="monitor-history-list">
                {readings.slice(0, 6).map((reading) => (
                  <div className="monitor-history-row" key={reading.capturedAt}>
                    <time>{new Date(reading.capturedAt).toLocaleTimeString()}</time>
                    <span>Battery {formatMetric(reading.battery, "%")}</span>
                    <span>
                      Temperature{" "}
                      {reading.batteryTemperature == null
                        ? "Unavailable"
                        : `${reading.batteryTemperature.toFixed(1)}°C`}
                    </span>
                    <span>Thermal {reading.thermal ?? "Unavailable"}</span>
                  </div>
                ))}
              </div>
            )}
          </div>
        </>
      )}

      {error && <p className="task-error" role="alert">{error}</p>}
      <p className="monitor-boundary">
        ATSYNC reads status periodically through authorized ADB; it does not turn on the display, unlock the phone, or diagnose whether the physical panel is damaged. Monitoring pauses when you leave this view.
      </p>
    </section>
  );
}
