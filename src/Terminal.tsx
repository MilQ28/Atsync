import { useEffect, useMemo, useState } from "react";
import type { FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./Terminal.css";

type TerminalDevice = {
  id: string;
  model: string | null;
  authorized: boolean;
  connection_state: string;
};

type TerminalMode = "adb_shell" | "fastboot";

type TerminalSnapshot = {
  id: string;
  mode: TerminalMode;
  device_id: string;
  command: string;
  status: "running" | "completed" | "failed" | "cancelled";
  exit_code: number | null;
  output: string;
};

export default function Terminal({ devices }: { devices: TerminalDevice[] }) {
  const authorizedDevices = useMemo(
    () =>
      devices.filter(
        (device) =>
          device.authorized && device.connection_state === "device",
      ),
    [devices],
  );
  const [deviceId, setDeviceId] = useState("");
  const [mode, setMode] = useState<TerminalMode>("adb_shell");
  const [command, setCommand] = useState("");
  const [snapshot, setSnapshot] = useState<TerminalSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setDeviceId((current) =>
      authorizedDevices.some((device) => device.id === current)
        ? current
        : (authorizedDevices[0]?.id ?? ""),
    );
  }, [authorizedDevices]);

  useEffect(() => {
    if (snapshot?.status !== "running") return;
    let active = true;
    const timer = window.setInterval(() => {
      void invoke<TerminalSnapshot | null>("get_terminal_command")
        .then((next) => {
          if (active) setSnapshot(next);
        })
        .catch((reason: unknown) => {
          if (active) {
            setError(reason instanceof Error ? reason.message : String(reason));
          }
        });
    }, 500);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [snapshot?.status]);

  const isDestructive = (text: string) =>
    /^(flash|erase|format)(\s|$)/i.test(text.trim());

  const runCommand = async (event: FormEvent) => {
    event.preventDefault();
    if (!deviceId || !command.trim()) return;
    if (
      mode === "fastboot" &&
      isDestructive(command) &&
      !window.confirm(
        "This fastboot command is destructive. Flash, erase, or format will write or remove data. Continue only if you understand the device-specific consequences?",
      )
    ) {
      return;
    }
    setError(null);
    try {
      const next = await invoke<TerminalSnapshot>("start_terminal_command", {
        mode,
        deviceId,
        command: command.trim(),
        confirmed: mode === "fastboot" && isDestructive(command),
      });
      setSnapshot(next);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const cancelCommand = async () => {
    try {
      const next = await invoke<TerminalSnapshot>("cancel_terminal_command");
      setSnapshot(next);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  return (
    <section className="device-panel terminal-panel" aria-label="ADB and fastboot terminal">
      <div className="panel-heading">
        <div>
          <p className="eyebrow">Desktop-only command scope</p>
          <h2>ADB and fastboot terminal</h2>
        </div>
        <span className={`connection-badge ${snapshot?.status === "running" ? "connected" : "disconnected"}`}>
          {snapshot?.status === "running" ? "Running" : "Idle"}
        </span>
      </div>

      <form className="terminal-controls" onSubmit={(event) => void runCommand(event)}>
        <label>
          Device
          <select
            value={deviceId}
            onChange={(event) => setDeviceId(event.currentTarget.value)}
            disabled={snapshot?.status === "running"}
          >
            {authorizedDevices.length === 0 && <option value="">No authorized ADB phone</option>}
            {authorizedDevices.map((device) => (
              <option key={device.id} value={device.id}>
                {device.model ?? "Android phone"} · {device.id}
              </option>
            ))}
          </select>
        </label>
        <label>
          Scope
          <select
            value={mode}
            onChange={(event) => setMode(event.currentTarget.value as TerminalMode)}
            disabled={snapshot?.status === "running"}
          >
            <option value="adb_shell">ADB shell</option>
            <option value="fastboot">Fastboot</option>
          </select>
        </label>
        <label className="terminal-command">
          Command
          <input
            value={command}
            onChange={(event) => setCommand(event.currentTarget.value)}
            placeholder={mode === "adb_shell" ? "getprop ro.build.version.release" : "getvar all"}
            disabled={snapshot?.status === "running"}
          />
        </label>
        {snapshot?.status === "running" ? (
          <button className="cancel-task" type="button" onClick={() => void cancelCommand()}>
            Cancel command
          </button>
        ) : (
          <button className="submit-task" type="submit" disabled={!deviceId || !command.trim()}>
            Run command
          </button>
        )}
      </form>

      <div className="terminal-output" role="log" aria-live="polite">
        {snapshot ? (
          <>
            <div className="terminal-command-line">
              <span>{snapshot.mode === "adb_shell" ? "adb shell" : "fastboot -s"}</span>
              {snapshot.mode === "fastboot" ? ` ${snapshot.device_id}` : ""}
              {` ${snapshot.command}`}
            </div>
            <pre>{snapshot.output || "(no output)"}</pre>
            {snapshot.status !== "running" && (
              <p className="terminal-status">
                {snapshot.status} · exit code {snapshot.exit_code ?? "unknown"}
              </p>
            )}
          </>
        ) : (
          <p className="panel-detail">No command has been run in this session.</p>
        )}
      </div>

      <div className="terminal-boundary">
        Commands remain inside the desktop app. Flash, erase, and format fastboot commands require a separate confirmation. ATSYNC does not provide FRP, account, lock, or thermal-protection bypasses.
      </div>
      {error && <p className="task-error" role="alert">{error}</p>}
    </section>
  );
}
