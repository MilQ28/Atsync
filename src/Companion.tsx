import { useEffect, useState } from "react";
import type { FormEvent } from "react";
import "./Companion.css";
import WifiMonitorViewer from "./WifiMonitorViewer";
import { BrandMark } from "./IdentityIcons";

class ControllerRequestError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
    this.name = "ControllerRequestError";
  }
}

type SessionGrant = {
  session_token: string;
  expires_in_seconds: number;
};

type ControllerSnapshot = {
  controller_name: string;
  protocol_version: string;
  status: "online";
  session_expires_in_seconds: number;
};

type RemoteComputeTask = {
  request_id: string;
  operation: "prime-count" | "sum-squares";
  limit: number;
  device_id: string;
  status: "queued" | "running" | "completed" | "failed" | "cancelled";
  cancel_requested: boolean;
  error: string | null;
};

type RemoteComputeSnapshot = {
  task: RemoteComputeTask | null;
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function isRemoteComputeTask(value: unknown): value is RemoteComputeTask {
  return (
    isRecord(value) &&
    typeof value.request_id === "string" &&
    (value.operation === "prime-count" || value.operation === "sum-squares") &&
    typeof value.limit === "number" &&
    typeof value.device_id === "string" &&
    ["queued", "running", "completed", "failed", "cancelled"].includes(
      String(value.status),
    ) &&
    typeof value.cancel_requested === "boolean" &&
    (typeof value.error === "string" || value.error === null)
  );
}

function isRemoteComputeSnapshot(value: unknown): value is RemoteComputeSnapshot {
  return (
    isRecord(value) &&
    (value.task === null || isRemoteComputeTask(value.task))
  );
}

function isSessionGrant(value: unknown): value is SessionGrant {
  return (
    isRecord(value) &&
    typeof value.session_token === "string" &&
    /^[a-f0-9]{64}$/.test(value.session_token) &&
    typeof value.expires_in_seconds === "number" &&
    value.expires_in_seconds > 0
  );
}

function isControllerSnapshot(value: unknown): value is ControllerSnapshot {
  return (
    isRecord(value) &&
    typeof value.controller_name === "string" &&
    typeof value.protocol_version === "string" &&
    value.status === "online" &&
    typeof value.session_expires_in_seconds === "number" &&
    value.session_expires_in_seconds > 0
  );
}

async function requestController<T extends object>(
  path: string,
  init: RequestInit = {},
  validate: (payload: unknown) => payload is T,
): Promise<T> {
  const response = await fetch(`http://127.0.0.1:39541/v1/${path}`, {
    cache: "no-store",
    ...init,
  });
  const body = await response.text();
  let payload: unknown;
  try {
    payload = JSON.parse(body);
  } catch {
    throw new Error("The controller returned an unreadable response.");
  }
  if (!response.ok) {
    const message =
      isRecord(payload) && typeof payload.error === "string" ? payload.error : undefined;
    throw new ControllerRequestError(
      message ?? `Controller request failed (${response.status}).`,
      response.status,
    );
  }
  if (!validate(payload)) {
    throw new Error("The controller returned an invalid response.");
  }
  return payload;
}

function Companion() {
  const [code, setCode] = useState("");
  const [sessionToken, setSessionToken] = useState<string | null>(null);
  const [controller, setController] = useState<ControllerSnapshot | null>(null);
  const [computeTask, setComputeTask] = useState<RemoteComputeTask | null>(null);
  const [operation, setOperation] = useState<RemoteComputeTask["operation"]>("prime-count");
  const [limit, setLimit] = useState("10000");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [mode, setMode] = useState<"usb" | "wifi">("usb");

  const refreshStatus = async (token: string) => {
    const [snapshot, computeSnapshot] = await Promise.all([
      requestController(
      "status",
      { headers: { Authorization: `Bearer ${token}` } },
      isControllerSnapshot,
      ),
      requestController(
        "compute",
        { headers: { Authorization: `Bearer ${token}` } },
        isRemoteComputeSnapshot,
      ),
    ]);
    setController(snapshot);
    setComputeTask(computeSnapshot.task);
    setError(null);
  };

  useEffect(() => {
    if (!sessionToken) return;
    let active = true;
    const refresh = async () => {
      try {
        await refreshStatus(sessionToken);
      } catch (requestError) {
        if (!active) return;
        if (requestError instanceof ControllerRequestError && requestError.status === 401) {
          setSessionToken(null);
          setController(null);
          setComputeTask(null);
        } else {
          setController(null);
          setError(
            requestError instanceof Error ? requestError.message : String(requestError),
          );
        }
      }
    };
    const timer = window.setInterval(() => void refresh(), 1200);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [sessionToken]);

  const pair = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!/^\d{8}$/.test(code)) {
      setError("Enter the 8-digit code shown in the desktop app.");
      return;
    }

    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const grant = await requestController(
        "pair",
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ code }),
        },
        isSessionGrant,
      );
      setSessionToken(grant.session_token);
      setCode("");
      await refreshStatus(grant.session_token);
      setNotice("This phone is paired until you revoke it or the session expires.");
    } catch (requestError) {
      setError(requestError instanceof Error ? requestError.message : String(requestError));
    } finally {
      setBusy(false);
    }
  };

  const refresh = async () => {
    if (!sessionToken) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await refreshStatus(sessionToken);
    } catch (requestError) {
      setController(null);
      if (requestError instanceof ControllerRequestError && requestError.status === 401) {
        setSessionToken(null);
      }
      setError(requestError instanceof Error ? requestError.message : String(requestError));
    } finally {
      setBusy(false);
    }
  };

  const revoke = async () => {
    if (!sessionToken) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await requestController(
        "revoke",
        {
          method: "POST",
          headers: { Authorization: `Bearer ${sessionToken}` },
        },
        (payload): payload is { revoked: boolean } =>
          isRecord(payload) && payload.revoked === true,
      );
      setSessionToken(null);
      setController(null);
      setComputeTask(null);
      setNotice("The companion session has been revoked.");
    } catch (requestError) {
      setController(null);
      if (requestError instanceof ControllerRequestError && requestError.status === 401) {
        setSessionToken(null);
      }
      setError(requestError instanceof Error ? requestError.message : String(requestError));
    } finally {
      setBusy(false);
    }
  };

  const startCompute = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!sessionToken) return;
    const parsedLimit = Number(limit);
    if (
      !Number.isSafeInteger(parsedLimit) ||
      parsedLimit < 100 ||
      parsedLimit > 100_000
    ) {
      setError("Enter a whole number from 100 to 100,000.");
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const task = await requestController(
        "compute",
        {
          method: "POST",
          headers: {
            Authorization: `Bearer ${sessionToken}`,
            "Content-Type": "application/json",
          },
          body: JSON.stringify({ operation, limit: parsedLimit }),
        },
        isRemoteComputeTask,
      );
      setComputeTask(task);
      setNotice("The distributed task was queued on the ATSYNC controller.");
    } catch (requestError) {
      setError(requestError instanceof Error ? requestError.message : String(requestError));
    } finally {
      setBusy(false);
    }
  };

  const cancelCompute = async () => {
    if (!sessionToken || !computeTask) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const task = await requestController(
        "compute/cancel",
        {
          method: "POST",
          headers: {
            Authorization: `Bearer ${sessionToken}`,
            "Content-Type": "application/json",
          },
          body: JSON.stringify({ request_id: computeTask.request_id }),
        },
        isRemoteComputeTask,
      );
      setComputeTask(task);
      setNotice("Cancellation requested.");
    } catch (requestError) {
      setError(requestError instanceof Error ? requestError.message : String(requestError));
    } finally {
      setBusy(false);
    }
  };

  if (mode === "wifi") {
    return <WifiMonitorViewer onBack={() => setMode("usb")} />;
  }

  return (
    <main className="companion-shell">
      <header className="companion-header">
        <div className="companion-brand">
          <BrandMark className="companion-mark" />
          <span>ATSYNC</span>
        </div>
        <span className={`companion-state ${controller ? "online" : ""}`}>
          <span className="companion-state-dot" />
          {sessionToken ? "Paired" : "Not paired"}
        </span>
        <button
          className="wifi-viewer-back"
          type="button"
          onClick={() => setMode("wifi")}
        >
          Wi-Fi viewer
        </button>
      </header>

      <section className="companion-content">
        <p className="companion-eyebrow">USB companion · protocol 1.0</p>
        <h1>{sessionToken ? "PC connection" : "Pair your PC"}</h1>
        <p className="companion-intro">
          {sessionToken
            ? "This phone has a temporary, authenticated link to your ATSYNC controller."
            : "Connect this phone to the Windows PC by USB. Use the desktop app's Install / Update Companion action, then start pairing here. Pairing itself does not install apps."}
        </p>

        {sessionToken ? (
          <>
          <section className="companion-status-panel" aria-label="Laptop status">
            <div className="companion-status-heading">
              <div>
                <p className="companion-eyebrow">Controller status</p>
                <h2>{controller?.controller_name ?? "Status not loaded"}</h2>
              </div>
              <span className={`companion-online-badge ${controller ? "" : "pending"}`}>
                {controller ? "Online" : "Unavailable"}
              </span>
            </div>
            {controller ? (
              <dl className="companion-details">
                <div>
                  <dt>Protocol</dt>
                  <dd>{controller.protocol_version}</dd>
                </div>
                <div>
                  <dt>Maximum session lifetime</dt>
                  <dd>{Math.floor(controller.session_expires_in_seconds / 3600)} hours</dd>
                </div>
              </dl>
            ) : (
              <p className="companion-intro">
                The phone is paired, but laptop status could not be loaded. Retry
                the connection or revoke this session.
              </p>
            )}
            <div className="companion-actions">
              <button type="button" onClick={() => void refresh()} disabled={busy}>
                {busy ? "Checking…" : "Refresh status"}
              </button>
              <button
                className="companion-revoke"
                type="button"
                onClick={() => void revoke()}
                disabled={busy}
              >
                Revoke session
              </button>
            </div>
          </section>
          <section className="companion-status-panel companion-compute-panel" aria-label="Distributed compute controls">
            <div className="companion-status-heading">
              <div>
                <p className="companion-eyebrow">ATSYNC compute</p>
                <h2>{computeTask ? `${computeTask.operation} · ${computeTask.status}` : "No active task"}</h2>
              </div>
              {computeTask && <span className="companion-online-badge">{computeTask.status}</span>}
            </div>
            {computeTask && (
              <p className="companion-intro">
                Limit {computeTask.limit.toLocaleString()} · paired worker {computeTask.device_id}
                {computeTask.error ? ` · ${computeTask.error}` : ""}
              </p>
            )}
            {computeTask && ["queued", "running"].includes(computeTask.status) ? (
              <div className="companion-actions">
                <button
                  className="companion-revoke"
                  type="button"
                  onClick={() => void cancelCompute()}
                  disabled={busy || !controller || computeTask.cancel_requested}
                >
                  {computeTask.cancel_requested ? "Stopping…" : "Cancel task"}
                </button>
              </div>
            ) : (
              <form className="companion-compute-form" onSubmit={(event) => void startCompute(event)}>
                <label htmlFor="compute-operation">Operation</label>
                <select
                  id="compute-operation"
                  value={operation}
                  onChange={(event) => setOperation(event.currentTarget.value as RemoteComputeTask["operation"])}
                  disabled={busy || !controller}
                >
                  <option value="prime-count">Prime count</option>
                  <option value="sum-squares">Sum of squares</option>
                </select>
                <label htmlFor="compute-limit">Limit (100–100,000)</label>
                <input
                  id="compute-limit"
                  type="number"
                  min={100}
                  max={100000}
                  step={1}
                  value={limit}
                  onChange={(event) => setLimit(event.currentTarget.value)}
                  disabled={busy || !controller}
                />
                <button type="submit" disabled={busy || !controller}>
                  {busy ? "Working…" : "Run on laptop + this phone"}
                </button>
              </form>
            )}
          </section>
          </>
        ) : (
          <form className="companion-pair-form" onSubmit={(event) => void pair(event)}>
            <label htmlFor="pairing-code">One-time pairing code</label>
            <input
              id="pairing-code"
              autoComplete="one-time-code"
              inputMode="numeric"
              pattern="[0-9]{8}"
              maxLength={8}
              value={code}
              onChange={(event) => setCode(event.currentTarget.value.replace(/\D/g, ""))}
              placeholder="00000000"
              aria-describedby="pairing-help"
            />
            <small id="pairing-help">
              The code is shown on your PC and expires within 5 minutes.
            </small>
            <button type="submit" disabled={busy || code.length !== 8}>
              {busy ? "Pairing…" : "Pair with laptop"}
            </button>
          </form>
        )}

        {error && <p className="companion-message error" role="alert">{error}</p>}
        {notice && <p className="companion-message success" role="status">{notice}</p>}

        <aside className="companion-boundary">
          <strong>ATSYNC task access</strong>
          <p>
            This companion can only start or cancel built-in, bounded ATSYNC
            compute tasks. It does not expose a terminal, run arbitrary
            commands, capture the screen, or control input. The session token
            stays in memory on this phone.
          </p>
        </aside>
      </section>
    </main>
  );
}

export default Companion;
