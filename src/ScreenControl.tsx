import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./ScreenControl.css";

type ScreenDevice = {
  id: string;
  model: string | null;
  authorized: boolean;
  connection_state: string;
};

type ScreenSessionSnapshot = {
  device_id: string;
  status: "running" | "stopped";
  message: string | null;
};

type ScreenControlProps = {
  devices: ScreenDevice[];
};

function ScreenControl({ devices }: ScreenControlProps) {
  const authorizedDevices = devices.filter(
    (device) => device.authorized && device.connection_state === "device",
  );
  const [selectedDeviceId, setSelectedDeviceId] = useState("");
  const [session, setSession] = useState<ScreenSessionSnapshot | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    setSelectedDeviceId((current) =>
      authorizedDevices.some((device) => device.id === current)
        ? current
        : (authorizedDevices[0]?.id ?? ""),
    );
  }, [devices]);

  useEffect(() => {
    let active = true;
    void invoke<ScreenSessionSnapshot | null>("get_screen_session")
      .then((snapshot) => {
        if (active) setSession(snapshot);
      })
      .catch((requestError: unknown) => {
        if (active) {
          setError(
            requestError instanceof Error
              ? requestError.message
              : String(requestError),
          );
        }
      });
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    if (session?.status !== "running") return;
    let active = true;
    const timer = window.setInterval(() => {
      void invoke<ScreenSessionSnapshot | null>("get_screen_session")
        .then((snapshot) => {
          if (!active) return;
          if (snapshot?.status === "stopped") {
            setError(snapshot.message ?? "The scrcpy session stopped.");
          }
          setSession(snapshot);
        })
        .catch((requestError: unknown) => {
          if (active) {
            setError(
              requestError instanceof Error
                ? requestError.message
                : String(requestError),
            );
          }
        });
    }, 1000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [session?.device_id, session?.status]);

  const startSession = async () => {
    if (!selectedDeviceId) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const snapshot = await invoke<ScreenSessionSnapshot>("start_screen_session", {
        deviceId: selectedDeviceId,
      });
      setSession(snapshot);
      setNotice(
        "scrcpy opened in its own window. Screen and remote input are active only while this session runs.",
      );
    } catch (requestError) {
      setError(
        requestError instanceof Error ? requestError.message : String(requestError),
      );
    } finally {
      setBusy(false);
    }
  };

  const stopSession = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await invoke<ScreenSessionSnapshot>("stop_screen_session");
      setSession(null);
      setNotice("The scrcpy session has stopped.");
    } catch (requestError) {
      setError(
        requestError instanceof Error ? requestError.message : String(requestError),
      );
    } finally {
      setBusy(false);
    }
  };

  const activeDevice = authorizedDevices.find(
    (device) => device.id === session?.device_id,
  );

  return (
    <section className="device-panel screen-control-panel" aria-label="Phone screen control">
      <div className="panel-heading">
        <div>
          <p className="eyebrow">Visible screen session</p>
          <h2>Mirror and control a phone</h2>
        </div>
        <span
          className={`connection-badge ${
            session?.status === "running" ? "connected" : "disconnected"
          }`}
          role="status"
        >
          {session?.status === "running" ? "Session active" : "Stopped"}
        </span>
      </div>

      <p className="panel-detail">
        ATSYNC opens the official scrcpy window for the selected authorized
        phone. Use that window for the live display and remote input.
      </p>

      <div className="screen-control-row">
        <label className="screen-device-field">
          Authorized phone
          <select
            value={selectedDeviceId}
            onChange={(event) => setSelectedDeviceId(event.currentTarget.value)}
            disabled={busy || session?.status === "running" || authorizedDevices.length === 0}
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

        {session?.status === "running" ? (
          <button
            className="cancel-task"
            type="button"
            onClick={() => void stopSession()}
            disabled={busy}
          >
            {busy ? "Stopping…" : "Stop screen session"}
          </button>
        ) : (
          <button
            className="submit-task"
            type="button"
            onClick={() => void startSession()}
            disabled={busy || !selectedDeviceId}
          >
            {busy ? "Starting…" : "Start screen session"}
          </button>
        )}
      </div>

      {session?.status === "running" && (
        <p className="screen-session-target" role="status">
          Active target: {activeDevice?.model ?? "Android phone"} · {session.device_id}
        </p>
      )}

      <div className="screen-control-boundary">
        Starting a session visibly mirrors the selected phone and enables
        keyboard/mouse input in the scrcpy window. Close the session when
        finished; ATSYNC does not capture the screen in the background.
      </div>

      {notice && <p className="task-progress completed" role="status">{notice}</p>}
      {error && <p className="task-error" role="alert">{error}</p>}
    </section>
  );
}

export default ScreenControl;
