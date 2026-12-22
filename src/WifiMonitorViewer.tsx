import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./WifiMonitorViewer.css";

type WifiMonitorProbe = {
  protocol_version: string;
  fingerprint: string;
  certificate_der: number[];
};

type WifiMonitorGrant = {
  session_token: string;
  expires_in_seconds: number;
};

type MonitorDeviceSnapshot = {
  device_id: string;
  model: string | null;
  battery_percent: number | null;
  battery_temperature_celsius: number | null;
  cpu_load_average_1m: number | null;
  available_memory_mb: number | null;
  thermal_status: string | null;
  battery_health: string | null;
  charging_source: string | null;
  connection_state: string;
  status: string;
};

type MonitorTaskSnapshot = {
  task_id: string;
  operation: string;
  status: string;
  progress_percent: number;
  progress_stage: string | null;
  updated_at_ms: number;
};

type WifiMonitorSnapshot = {
  protocol_version: string;
  generated_at_ms: number;
  devices: MonitorDeviceSnapshot[];
  tasks: MonitorTaskSnapshot[];
};

function displayMetric(value: string | number | null | undefined): string {
  if (value === null || value === undefined || value === "") return "Unavailable";
  return String(value);
}

function WifiMonitorViewer({ onBack }: { onBack: () => void }) {
  const [host, setHost] = useState("");
  const [probe, setProbe] = useState<WifiMonitorProbe | null>(null);
  const [fingerprintConfirmed, setFingerprintConfirmed] = useState(false);
  const [code, setCode] = useState("");
  const [session, setSession] = useState<WifiMonitorGrant | null>(null);
  const [snapshot, setSnapshot] = useState<WifiMonitorSnapshot | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = async (activeSession: WifiMonitorGrant, activeProbe: WifiMonitorProbe) => {
    const updated = await invoke<WifiMonitorSnapshot>("fetch_wifi_monitor_snapshot", {
      host: host.trim(),
      certificateDer: activeProbe.certificate_der,
      expectedFingerprint: activeProbe.fingerprint,
      sessionToken: activeSession.session_token,
    });
    setSnapshot(updated);
    setError(null);
  };

  useEffect(() => {
    if (!session || !probe) return;
    let active = true;
    let timer: number | undefined;
    const poll = async () => {
      try {
        await refresh(session, probe);
      } catch (cause) {
        if (!active) return;
        const message = cause instanceof Error ? cause.message : String(cause);
        if (message.includes("not authorized")) {
          setSession(null);
          setSnapshot(null);
          setProbe(null);
          setFingerprintConfirmed(false);
        }
        setError(message);
      } finally {
        if (active) timer = window.setTimeout(() => void poll(), 10_000);
      }
    };
    void poll();
    return () => {
      active = false;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [session, probe]);

  const inspectController = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    setProbe(null);
    setFingerprintConfirmed(false);
    setSnapshot(null);
    try {
      const inspected = await invoke<WifiMonitorProbe>("probe_wifi_monitor", {
        host: host.trim(),
      });
      setProbe(inspected);
      setNotice("Compare the fingerprint below with the one shown on the controller.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };

  const pair = async () => {
    if (!probe || !fingerprintConfirmed) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const grant = await invoke<WifiMonitorGrant>("pair_wifi_monitor", {
        host: host.trim(),
        certificateDer: probe.certificate_der,
        expectedFingerprint: probe.fingerprint,
        code,
      });
      setSession(grant);
      setCode("");
      setNotice("Paired securely. This viewer session remains only in memory.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };

  const revoke = async () => {
    if (!session || !probe) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await invoke("revoke_wifi_monitor", {
        host: host.trim(),
        certificateDer: probe.certificate_der,
        expectedFingerprint: probe.fingerprint,
        sessionToken: session.session_token,
      });
      setSession(null);
      setSnapshot(null);
      setProbe(null);
      setFingerprintConfirmed(false);
      setNotice("This viewer session has been revoked.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };

  const leaveViewer = async () => {
    if (session && probe) {
      setBusy(true);
      setError(null);
      try {
        await invoke("revoke_wifi_monitor", {
          host: host.trim(),
          certificateDer: probe.certificate_der,
          expectedFingerprint: probe.fingerprint,
          sessionToken: session.session_token,
        });
      } catch (cause) {
        setError(cause instanceof Error ? cause.message : String(cause));
        setBusy(false);
        return;
      }
    }
    onBack();
  };

  return (
    <main className="companion-shell">
      <header className="companion-header">
        <div className="companion-brand">
          <span className="wifi-viewer-brand-mark" aria-hidden="true">A</span>
          <span>ATSYNC</span>
        </div>
        <button
          className="wifi-viewer-back"
          type="button"
          onClick={() => void leaveViewer()}
          disabled={busy}
        >
          USB companion
        </button>
      </header>

      <section className="wifi-viewer-content">
        <p className="companion-eyebrow">Wi-Fi viewer · read-only</p>
        <h1>{session ? "Remote monitor" : "Connect to a controller"}</h1>
        <p className="companion-intro">
          View selected system health metrics and task summaries over your local
          network. This viewer does not access app usage, notifications, screen
          content, or device controls.
        </p>

        {!session && (
          <section className="wifi-viewer-panel" aria-label="Secure pairing">
            <label htmlFor="wifi-controller-address">Controller private IPv4 address</label>
            <div className="wifi-viewer-address-row">
              <input
                id="wifi-controller-address"
                autoComplete="off"
                inputMode="decimal"
                placeholder="192.168.1.20"
                value={host}
                onChange={(event) => {
                  setHost(event.currentTarget.value);
                  setProbe(null);
                  setFingerprintConfirmed(false);
                }}
                disabled={busy}
              />
              <button type="button" onClick={() => void inspectController()} disabled={busy || !host.trim()}>
                {busy ? "Checking…" : "Inspect"}
              </button>
            </div>

            {probe && (
              <>
                <div className="wifi-viewer-fingerprint">
                  <span>TLS SHA-256 fingerprint</span>
                  <code>{probe.fingerprint}</code>
                  <small>
                    Compare every character with the fingerprint on the controller.
                    Do not pair if they differ.
                  </small>
                </div>
                <label className="wifi-viewer-confirm">
                  <input
                    type="checkbox"
                    checked={fingerprintConfirmed}
                    onChange={(event) => setFingerprintConfirmed(event.currentTarget.checked)}
                    disabled={busy}
                  />
                  <span>I confirmed the fingerprint matches the controller.</span>
                </label>
                <label htmlFor="wifi-pairing-code">One-time pairing code</label>
                <input
                  id="wifi-pairing-code"
                  className="wifi-viewer-code"
                  autoComplete="one-time-code"
                  inputMode="numeric"
                  maxLength={8}
                  placeholder="00000000"
                  value={code}
                  onChange={(event) => setCode(event.currentTarget.value.replace(/\D/g, ""))}
                  disabled={busy || !fingerprintConfirmed}
                />
                <button
                  className="wifi-viewer-primary"
                  type="button"
                  onClick={() => void pair()}
                  disabled={busy || !fingerprintConfirmed || code.length !== 8}
                >
                  {busy ? "Pairing…" : "Pair securely"}
                </button>
              </>
            )}
          </section>
        )}

        {session && (
          <>
            <section className="wifi-viewer-panel" aria-label="Remote controller status">
              <div className="wifi-viewer-heading">
                <div>
                  <span>Secure controller</span>
                  <strong>{host}</strong>
                </div>
                <button type="button" onClick={() => void revoke()} disabled={busy}>
                  {busy ? "Revoking…" : "Revoke"}
                </button>
              </div>
              <p className="wifi-viewer-polling">
                Refreshes every 10 seconds · session expires in up to{" "}
                {Math.ceil(session.expires_in_seconds / 60)} minutes
              </p>
            </section>

            {snapshot ? (
              <>
                <section className="wifi-viewer-panel" aria-label="Connected Android devices">
                  <div className="wifi-viewer-heading">
                    <div>
                      <span>System health</span>
                      <strong>{snapshot.devices.length} Android device{snapshot.devices.length === 1 ? "" : "s"}</strong>
                    </div>
                    <small>{new Date(snapshot.generated_at_ms).toLocaleTimeString()}</small>
                  </div>
                  {snapshot.devices.length === 0 ? (
                    <p className="wifi-viewer-empty">No authorized Android devices are connected to the controller.</p>
                  ) : (
                    <div className="wifi-viewer-devices">
                      {snapshot.devices.map((device) => (
                        <article className="wifi-viewer-device" key={device.device_id}>
                          <div className="wifi-viewer-device-title">
                            <strong>{device.model || "Android device"}</strong>
                            <span>{device.connection_state} · {device.status}</span>
                          </div>
                          <code>{device.device_id}</code>
                          <dl>
                            <div><dt>Battery</dt><dd>{displayMetric(device.battery_percent === null ? null : `${device.battery_percent}%`)}</dd></div>
                            <div><dt>Temperature</dt><dd>{displayMetric(device.battery_temperature_celsius === null ? null : `${device.battery_temperature_celsius.toFixed(1)}°C`)}</dd></div>
                            <div><dt>Thermal</dt><dd>{displayMetric(device.thermal_status)}</dd></div>
                            <div><dt>Memory available</dt><dd>{displayMetric(device.available_memory_mb === null ? null : `${device.available_memory_mb.toLocaleString()} MB`)}</dd></div>
                            <div><dt>CPU load · 1 min</dt><dd>{displayMetric(device.cpu_load_average_1m?.toFixed(2))}</dd></div>
                            <div><dt>Charging</dt><dd>{displayMetric(device.charging_source)}</dd></div>
                          </dl>
                        </article>
                      ))}
                    </div>
                  )}
                </section>

                <section className="wifi-viewer-panel" aria-label="Controller task summaries">
                  <div className="wifi-viewer-heading">
                    <div>
                      <span>Controller activity</span>
                      <strong>Recent tasks</strong>
                    </div>
                  </div>
                  {snapshot.tasks.length === 0 ? (
                    <p className="wifi-viewer-empty">No task history is available.</p>
                  ) : (
                    <ul className="wifi-viewer-tasks">
                      {snapshot.tasks.map((task) => (
                        <li key={task.task_id}>
                          <div><strong>{task.operation}</strong><span>{task.status}</span></div>
                          <div>
                            <progress max={100} value={task.progress_percent} aria-label={`${task.operation} progress`} />
                            <small>{task.progress_percent}% · {task.progress_stage || "Unknown stage"}</small>
                          </div>
                        </li>
                      ))}
                    </ul>
                  )}
                </section>
              </>
            ) : (
              <section className="wifi-viewer-panel" role="status">
                <p className="wifi-viewer-empty">Waiting for the first secure snapshot…</p>
              </section>
            )}
          </>
        )}

        {error && <p className="wifi-viewer-message error" role="alert">{error}</p>}
        {notice && <p className="wifi-viewer-message" role="status">{notice}</p>}
        <aside className="wifi-viewer-boundary">
          If either app restarts, the session and certificate pin are cleared.
          Compare a new fingerprint and pair again; never send pairing codes over
          unverified connections.
        </aside>
      </section>
    </main>
  );
}

export default WifiMonitorViewer;
