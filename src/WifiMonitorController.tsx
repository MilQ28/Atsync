import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./WifiMonitorController.css";

type PrivateInterface = {
  name: string;
  ipv4: string;
  prefix_length: number;
};

type WifiMonitorOffer = {
  address: string;
  port: number;
  pairing_code: string;
  code_expires_in_seconds: number;
  certificate_fingerprint: string;
};

type DeviceOption = {
  id: string;
  model: string | null;
};

function WifiMonitorController({ devices }: { devices: DeviceOption[] }) {
  const [interfaces, setInterfaces] = useState<PrivateInterface[]>([]);
  const [selectedIp, setSelectedIp] = useState("");
  const [selectedDeviceIds, setSelectedDeviceIds] = useState<string[]>([]);
  const [offer, setOffer] = useState<WifiMonitorOffer | null>(null);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void Promise.all([
      invoke<PrivateInterface[]>("list_wifi_monitor_interfaces"),
      invoke<WifiMonitorOffer | null>("get_wifi_monitor_state"),
    ])
      .then(([availableInterfaces, currentOffer]) => {
        if (!active) return;
        setInterfaces(availableInterfaces);
        setSelectedIp(
          currentOffer?.address ?? availableInterfaces[0]?.ipv4 ?? "",
        );
        setOffer(currentOffer);
      })
      .catch((cause: unknown) => {
        if (active) setError(cause instanceof Error ? cause.message : String(cause));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    if (offer) return;
    setSelectedDeviceIds((current) =>
      current.filter((deviceId) => devices.some((device) => device.id === deviceId)),
    );
  }, [devices, offer]);

  const start = async () => {
    if (!selectedIp || selectedDeviceIds.length === 0) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const currentOffer = await invoke<WifiMonitorOffer>("start_wifi_monitor", {
        interfaceIp: selectedIp,
        deviceIds: selectedDeviceIds,
      });
      setOffer(currentOffer);
      setNotice("The read-only monitor is available on this private network.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };

  const rotateCode = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      setOffer(
        await invoke<WifiMonitorOffer>("refresh_wifi_monitor_pairing_code"),
      );
      setNotice("A new one-time pairing code is ready.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };

  const stop = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await invoke("stop_wifi_monitor");
      setOffer(null);
      setNotice("Wi-Fi monitoring stopped and viewer sessions revoked.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="device-panel wifi-monitor-panel" aria-label="Wi-Fi remote monitor">
      <div className="panel-heading">
        <div>
          <p className="eyebrow">Read-only · local network</p>
          <h2>Remote monitor</h2>
        </div>
        <span className={`wifi-monitor-state ${offer ? "online" : ""}`}>
          <span aria-hidden="true" />
          {offer ? "Listening" : "Stopped"}
        </span>
      </div>

      <p className="wifi-monitor-description">
        Choose the connected Android devices to share, then pair a third ATSYNC
        Android device to view their health snapshots and controller task summaries.
        This does not share app usage, notifications, screen content, or controls.
      </p>

      {!offer && (
        <div className="wifi-monitor-start">
          <fieldset className="wifi-monitor-devices">
            <legend>Android devices to share</legend>
            {devices.length === 0 ? (
              <p className="wifi-monitor-hint">
                No connected, authorized Android devices are available.
              </p>
            ) : (
              devices.map((device) => (
                <label key={device.id}>
                  <input
                    type="checkbox"
                    checked={selectedDeviceIds.includes(device.id)}
                    onChange={() =>
                      setSelectedDeviceIds((current) =>
                        current.includes(device.id)
                          ? current.filter((id) => id !== device.id)
                          : [...current, device.id],
                      )
                    }
                    disabled={busy}
                  />
                  <span>{device.model || "Android device"} · {device.id}</span>
                </label>
              ))
            )}
          </fieldset>
          <label htmlFor="wifi-interface">Private network interface</label>
          <select
            id="wifi-interface"
            value={selectedIp}
            onChange={(event) => setSelectedIp(event.currentTarget.value)}
            disabled={loading || busy || interfaces.length === 0}
          >
            {interfaces.map((networkInterface) => (
              <option key={networkInterface.ipv4} value={networkInterface.ipv4}>
                {networkInterface.name} · {networkInterface.ipv4}/
                {networkInterface.prefix_length}
              </option>
            ))}
          </select>
          <button
            className="primary-button"
            type="button"
            onClick={() => void start()}
            disabled={loading || busy || !selectedIp || selectedDeviceIds.length === 0}
          >
            {loading ? "Checking interfaces…" : busy ? "Starting…" : "Start Wi-Fi monitor"}
          </button>
          {!loading && interfaces.length === 0 && (
            <p className="wifi-monitor-hint">
              No private IPv4 interface is available. Connect to your local Wi-Fi network first.
            </p>
          )}
        </div>
      )}

      {offer && (
        <div className="wifi-monitor-offer" aria-label="Pairing details">
          <p className="wifi-monitor-shared-count">
            Sharing {selectedDeviceIds.length} selected Android device
            {selectedDeviceIds.length === 1 ? "" : "s"} and recent task summaries.
          </p>
          <div className="wifi-monitor-address">
            <span>Viewer address</span>
            <strong>https://{offer.address}:{offer.port}</strong>
          </div>
          <div className="wifi-monitor-pairing">
            <div>
              <span>One-time pairing code · 5 minutes</span>
              <strong className="wifi-monitor-code">{offer.pairing_code}</strong>
            </div>
            <button type="button" onClick={() => void rotateCode()} disabled={busy}>
              New code
            </button>
          </div>
          <div className="wifi-monitor-fingerprint">
            <span>Compare this TLS fingerprint on both devices before pairing</span>
            <code>{offer.certificate_fingerprint}</code>
          </div>
          <p className="wifi-monitor-hint">
            The service is bound only to the selected private interface. Stopping it
            revokes all active viewer sessions; restarting creates a new TLS identity.
          </p>
          <button
            className="wifi-monitor-stop"
            type="button"
            onClick={() => void stop()}
            disabled={busy}
          >
            {busy ? "Stopping…" : "Stop monitor and revoke viewers"}
          </button>
        </div>
      )}

      {error && <p className="wifi-monitor-message error" role="alert">{error}</p>}
      {notice && <p className="wifi-monitor-message" role="status">{notice}</p>}
    </section>
  );
}

export default WifiMonitorController;
