import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import "./App.css";
import Companion from "./Companion";
import DeviceMonitor from "./DeviceMonitor";
import FileTransfers from "./FileTransfers";
import ScreenControl from "./ScreenControl";
import Terminal from "./Terminal";
import WifiMonitorController from "./WifiMonitorController";
import { BrandMark, DeviceTypeIcon } from "./IdentityIcons";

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
  first_seen_ms: number | null;
  last_seen_ms: number | null;
};

type StatusState =
  | { kind: "loading" }
  | { kind: "ready"; data: ControllerStatus }
  | { kind: "error"; message: string };

type WorkerSnapshot = {
  worker_id: string;
  device_id: string;
  protocol_version: string;
  status: "online" | "offline";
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
  mode: "local" | "distributed";
  device_ids: string[];
  status: "queued" | "running" | "completed" | "failed" | "cancelled";
  progress_percent: number;
  progress_stage: string | null;
  result: string | null;
  error: string | null;
  created_at_ms: number;
  updated_at_ms: number;
  retry_of: string | null;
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
  percent: number;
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

type CompanionComputeTask = {
  request_id: string;
  operation: "prime-count" | "sum-squares";
  limit: number;
  device_id: string;
  status: "queued" | "running" | "completed" | "failed" | "cancelled";
  cancel_requested: boolean;
  error: string | null;
};

type CompanionApkInfo = {
  package_id: string;
  version_code: string | null;
  version_name: string | null;
  file_name: string;
  sha256: string;
};

type CompanionInstallResult = {
  package_id: string;
  launched: boolean;
  launch_error: string | null;
};

type CompanionInstallStatus =
  | "unknown"
  | "checking"
  | "installed"
  | "not-installed";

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
    "overview" | "devices" | "tasks" | "files" | "companion" | "screen" | "terminal" | "monitor" | "wifi"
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
  const [activeLocalTaskId, setActiveLocalTaskId] = useState<string | null>(null);
  const [taskProgress, setTaskProgress] = useState<DistributedTaskProgress | null>(null);
  const [companionDeviceId, setCompanionDeviceId] = useState("");
  const [pairingOffer, setPairingOffer] = useState<CompanionPairingOffer | null>(null);
  const [pairingSnapshot, setPairingSnapshot] =
    useState<CompanionPairingSnapshot | null>(null);
  const [pairingError, setPairingError] = useState<string | null>(null);
  const [pairingBusy, setPairingBusy] = useState(false);
  const [companionInstallStatus, setCompanionInstallStatus] =
    useState<CompanionInstallStatus>("unknown");
  const [companionInstallBusy, setCompanionInstallBusy] = useState(false);
  const [companionInstallError, setCompanionInstallError] = useState<string | null>(null);
  const [companionInstallNotice, setCompanionInstallNotice] = useState<string | null>(null);
  const taskLockRef = useRef(false);
  const activeTaskIdRef = useRef<string | null>(null);
  const remoteComputeRequestIdRef = useRef<string | null>(null);
  const data = status.kind === "ready" ? status.data : null;

  const replaceTask = (task: TaskSnapshot) => {
    setTasks((current) => [
      task,
      ...current.filter((item) => item.task_id !== task.task_id),
    ]);
  };

  const handleTaskProgress = (progress: DistributedTaskProgress) => {
    setTaskProgress(progress);
    setTasks((current) =>
      current.map((task) =>
        task.task_id === progress.task_id
          ? {
              ...task,
              progress_percent: progress.percent,
              progress_stage: progress.stage,
              updated_at_ms: Date.now(),
              status:
                progress.stage === "completed"
                  ? "completed"
                  : progress.stage === "failed"
                    ? "failed"
                    : progress.stage === "cancelled"
                      ? "cancelled"
                    : task.status === "queued"
                      ? "running"
                      : task.status,
            }
          : task,
      ),
    );
  };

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

  const runDistributedTask = async (
    taskId: string,
    operation: "prime-count" | "sum-squares",
    limit: number,
    deviceIds: string[],
    remoteRequestId?: string,
  ): Promise<DistributedTaskResult> => {
    const unlisten = await listen<DistributedTaskProgress>(
      "distributed-task-progress",
      ({ payload }) => {
        if (payload.task_id === taskId) handleTaskProgress(payload);
      },
    );
    try {
      await invoke("prepare_distributed_task", { taskId, operation });
      setActiveDistributedTaskId(taskId);
      activeTaskIdRef.current = taskId;
      setTaskProgress({
        task_id: taskId,
        stage: "starting",
        message: "Preparing distributed task.",
        percent: 0,
      });
      if (remoteRequestId) {
        await invoke("update_companion_compute_task", {
          requestId: remoteRequestId,
          status: "running",
          error: null,
        });
        if (await invoke<boolean>("companion_compute_cancellation_requested", {
          requestId: remoteRequestId,
        })) {
          await invoke("cancel_distributed_task", { taskId });
        }
      }
      const result = await invoke<DistributedTaskResult>("execute_distributed_task", {
        taskId,
        deviceIds,
        limit,
        operation,
      });
      if (remoteRequestId) {
        await invoke("update_companion_compute_task", {
          requestId: remoteRequestId,
          status: result.result_valid ? "completed" : "failed",
          error: result.result_valid
            ? null
            : "Worker results did not match the controller's validation result.",
        });
      }
      const savedTasks = await invoke<TaskSnapshot[]>("list_tasks");
      setTasks(savedTasks);
      return result;
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      try {
        const failedTask = await invoke<TaskSnapshot>("finalize_task_failure", {
          taskId,
          error: message,
        });
        replaceTask(failedTask);
      } catch (finalizeError) {
        const finalizeMessage =
          finalizeError instanceof Error ? finalizeError.message : String(finalizeError);
        throw new Error(`${message}; could not save task failure: ${finalizeMessage}`);
      }
      if (remoteRequestId) {
        const cancelled = message.includes("cancelled by user");
        try {
          await invoke("update_companion_compute_task", {
            requestId: remoteRequestId,
            status: cancelled ? "cancelled" : "failed",
            error: cancelled ? null : message,
          });
        } catch (updateError) {
          console.error("Could not update companion compute task state:", updateError);
        }
      }
      throw error;
    } finally {
      unlisten();
      activeTaskIdRef.current = null;
      setActiveDistributedTaskId(null);
    }
  };

  const runLocalTask = async (taskId: string): Promise<TaskSnapshot> => {
    const unlisten = await listen<DistributedTaskProgress>(
      "distributed-task-progress",
      ({ payload }) => {
        if (payload.task_id === taskId) {
          handleTaskProgress(payload);
          if (payload.stage === "computing") setActiveLocalTaskId(taskId);
        }
      },
    );
    setTaskProgress({
      task_id: taskId,
      stage: "queued",
      message: "Starting local task.",
      percent: 0,
    });
    try {
      const task = await invoke<TaskSnapshot>("execute_task", { taskId });
      replaceTask(task);
      return task;
    } finally {
      unlisten();
      setActiveLocalTaskId(null);
    }
  };

  const submitTask = async () => {
    if (taskLockRef.current) return;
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
    taskLockRef.current = true;
    setTaskBusy(true);
    try {
      if (taskMode === "distributed") {
        if (taskOperation === "fibonacci") {
          setTaskError("Fibonacci is available only on the controller.");
          return;
        }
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
        const task = await invoke<TaskSnapshot>("submit_task", {
          submission: {
            operation: taskOperation,
            input,
            mode: "distributed",
            deviceIds: selectedDeviceIds,
          },
        });
        replaceTask(task);
        const result = await runDistributedTask(
          task.task_id,
          taskOperation,
          input,
          selectedDeviceIds,
        );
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
          mode: "local",
          deviceIds: [],
        },
      });
      replaceTask(task);
      const completed = await runLocalTask(task.task_id);
      if (completed.status === "failed") {
        setTaskError(completed.error ?? "Local task failed.");
      }
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setTaskError(
        message.includes("cancelled by user")
          ? "Distributed task cancelled."
          : message,
      );
    } finally {
      taskLockRef.current = false;
      setTaskBusy(false);
      setActiveDistributedTaskId(null);
      activeTaskIdRef.current = null;
    }
  };

  const cancelActiveTask = async () => {
    if (activeLocalTaskId) {
      setTaskError("Stopping local task…");
      try {
        await invoke("cancel_local_task", { taskId: activeLocalTaskId });
      } catch (error) {
        setTaskError(error instanceof Error ? error.message : String(error));
      }
      return;
    }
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

  const retryHistoryTask = async (taskId: string) => {
    if (taskLockRef.current) return;
    taskLockRef.current = true;
    setTaskBusy(true);
    setTaskError(null);
    setTaskProgress(null);
    try {
      const retry = await invoke<TaskSnapshot>("retry_task", { taskId });
      replaceTask(retry);
      setTaskOperation(retry.operation as typeof taskOperation);
      setTaskInput(String(retry.input));
      setTaskMode(retry.mode);
      if (retry.mode === "local") {
        const completed = await runLocalTask(retry.task_id);
        if (completed.status === "failed") {
          setTaskError(completed.error ?? "Local task failed.");
        }
      } else {
        setSelectedDeviceIds(retry.device_ids);
        const result = await runDistributedTask(
          retry.task_id,
          retry.operation as "prime-count" | "sum-squares",
          retry.input,
          retry.device_ids,
        );
        setDistributedResults((current) => [result, ...current]);
        if (!result.result_valid) {
          setTaskError("Worker results did not match the controller's validation result.");
        }
      }
    } catch (error) {
      setTaskError(error instanceof Error ? error.message : String(error));
    } finally {
      taskLockRef.current = false;
      setTaskBusy(false);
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
      if (remoteComputeRequestIdRef.current && activeTaskIdRef.current) {
        await invoke("cancel_distributed_task", {
          taskId: activeTaskIdRef.current,
        });
      }
      await invoke("revoke_companion_pairing");
      setPairingOffer(null);
      setPairingSnapshot(null);
    } catch (error) {
      setPairingError(error instanceof Error ? error.message : String(error));
    } finally {
      setPairingBusy(false);
    }
  };

  const installOrUpdateCompanion = async () => {
    if (!companionDeviceId || companionInstallBusy) return;
    setCompanionInstallBusy(true);
    setCompanionInstallError(null);
    setCompanionInstallNotice(null);
    try {
      const selectedPath = await open({
        multiple: false,
        directory: false,
        filters: [{ name: "ATSYNC Companion APK", extensions: ["apk"] }],
      });
      if (typeof selectedPath !== "string") return;

      const apk = await invoke<CompanionApkInfo>("inspect_companion_apk", {
        apkPath: selectedPath,
      });
      const target = status.kind === "ready"
        ? status.data.devices.find((device) => device.id === companionDeviceId)
        : undefined;
      const versionLabel = [
        apk.version_name && `version ${apk.version_name}`,
        apk.version_code && `code ${apk.version_code}`,
      ]
        .filter(Boolean)
        .join(" · ") || "version not declared";
      const approved = window.confirm(
        `Install or update ATSYNC Companion on ${target?.model ?? "Phone"} (${companionDeviceId})?\n\n` +
          `APK: ${apk.file_name}\n${versionLabel}\nSHA-256: ${apk.sha256}\n\n` +
          "Android will verify the APK signature. Existing app data is kept when the update is accepted. " +
          "A signature mismatch or downgrade fails without uninstalling the current app. The app will open after installation.",
      );
      if (!approved) return;

      const result = await invoke<CompanionInstallResult>("install_companion_apk", {
        deviceId: companionDeviceId,
        apkPath: selectedPath,
        expectedSha256: apk.sha256,
        launchAfterInstall: true,
      });
      setCompanionInstallStatus("installed");
      if (result.launch_error) {
        setCompanionInstallError(result.launch_error);
      } else {
        setCompanionInstallNotice(
          result.launched
            ? "ATSYNC Companion installed/updated and opened on the selected phone."
            : "ATSYNC Companion installed/updated.",
        );
      }
    } catch (error) {
      setCompanionInstallError(error instanceof Error ? error.message : String(error));
    } finally {
      setCompanionInstallBusy(false);
    }
  };

  useEffect(() => {
    if (!pairingOffer) {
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
  }, [pairingOffer]);

  useEffect(() => {
    if (!pairingOffer || !data) return;
    let active = true;

    const pollRemoteCompute = async () => {
      const activeRequestId = remoteComputeRequestIdRef.current;
      if (activeRequestId) {
        try {
          const cancellationRequested = await invoke<boolean>(
            "companion_compute_cancellation_requested",
            { requestId: activeRequestId },
          );
          const activeTaskId = activeTaskIdRef.current;
          if (cancellationRequested && activeTaskId) {
            await invoke("cancel_distributed_task", { taskId: activeTaskId });
          }
        } catch (error) {
          if (active) {
            setPairingError(error instanceof Error ? error.message : String(error));
          }
        }
        return;
      }
      if (!active || taskLockRef.current || !pairingSnapshot?.paired) return;

      let request: CompanionComputeTask | null = null;
      try {
        request = await invoke<CompanionComputeTask | null>(
          "take_companion_compute_request",
        );
        if (!request) return;
        remoteComputeRequestIdRef.current = request.request_id;
        taskLockRef.current = true;
        setTaskBusy(true);
        setTaskMode("distributed");
        setTaskOperation(request.operation);
        setTaskInput(String(request.limit));
        setTaskError(null);
        setTaskProgress(null);

        const pairedDevice = data.devices.find(
          (device) =>
            device.id === request?.device_id &&
            device.compute_supported &&
            device.capabilities?.supported_operations.includes(request.operation),
        );
        if (!pairedDevice) {
          const message = "The paired phone is not currently available for this compute operation.";
          await invoke("update_companion_compute_task", {
            requestId: request.request_id,
            status: "failed",
            error: message,
          });
          setTaskError(message);
          return;
        }

        const task = await invoke<TaskSnapshot>("submit_task", {
          submission: {
            operation: request.operation,
            input: request.limit,
            mode: "distributed",
            deviceIds: [request.device_id],
          },
        });
        replaceTask(task);
        const result = await runDistributedTask(
          task.task_id,
          request.operation,
          request.limit,
          [request.device_id],
          request.request_id,
        );
        setDistributedResults((current) => [result, ...current]);
        if (!result.result_valid) {
          setTaskError("Worker results did not match the controller's validation result.");
        }
      } catch (error) {
        if (active) {
          setTaskError(error instanceof Error ? error.message : String(error));
        }
      } finally {
        if (request) remoteComputeRequestIdRef.current = null;
        taskLockRef.current = false;
        setTaskBusy(false);
      }
    };

    void pollRemoteCompute();
    const timer = window.setInterval(() => void pollRemoteCompute(), 800);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [pairingOffer, pairingSnapshot?.paired, data]);

  const computeDevices = data?.devices.filter((device) => device.compute_supported) ?? [];
  const authorizedDevices = data?.devices.filter((device) => device.authorized) ?? [];
  const operationDevices = computeDevices.filter((device) =>
    device.capabilities?.supported_operations.includes(taskOperation),
  );
  const taskCount = tasks.length;

  useEffect(() => {
    const targetIsAuthorized = data?.devices.some(
      (device) => device.id === companionDeviceId && device.authorized,
    );
    if (!companionDeviceId || !targetIsAuthorized) {
      setCompanionInstallStatus("unknown");
      return;
    }
    let active = true;
    setCompanionInstallStatus("checking");
    void invoke<{ installed: boolean }>("get_companion_install_status", {
      deviceId: companionDeviceId,
    })
      .then(({ installed }) => {
        if (active) {
          setCompanionInstallStatus(installed ? "installed" : "not-installed");
        }
      })
      .catch((error: unknown) => {
        if (active) {
          setCompanionInstallStatus("unknown");
          setCompanionInstallError(error instanceof Error ? error.message : String(error));
        }
      });
    return () => {
      active = false;
    };
  }, [companionDeviceId, data?.devices]);

  return (
    <div className="app-shell">
      <aside className="sidebar" aria-label="Primary navigation">
        <div className="brand">
          <BrandMark className="brand-mark" />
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
            className={`nav-item ${activeView === "files" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "files" ? "page" : undefined}
            onClick={() => setActiveView("files")}
          >
            <span className="nav-icon">04</span>
            Files
          </button>
          <button
            className={`nav-item ${activeView === "companion" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "companion" ? "page" : undefined}
            onClick={() => setActiveView("companion")}
          >
            <span className="nav-icon">05</span>
            Companion
          </button>
          <button
            className={`nav-item ${activeView === "screen" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "screen" ? "page" : undefined}
            onClick={() => setActiveView("screen")}
          >
            <span className="nav-icon">06</span>
            Screen
          </button>
          <button
            className={`nav-item ${activeView === "terminal" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "terminal" ? "page" : undefined}
            onClick={() => setActiveView("terminal")}
          >
            <span className="nav-icon">07</span>
            Terminal
          </button>
          <button
            className={`nav-item ${activeView === "monitor" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "monitor" ? "page" : undefined}
            onClick={() => setActiveView("monitor")}
          >
            <span className="nav-icon">08</span>
            Monitor
          </button>
          <button
            className={`nav-item ${activeView === "wifi" ? "active" : ""}`}
            type="button"
            aria-current={activeView === "wifi" ? "page" : undefined}
            onClick={() => setActiveView("wifi")}
          >
            <span className="nav-icon">09</span>
            Wi-Fi
          </button>
        </nav>

        <div className="sidebar-footer">
          <span className="status-dot" />
          <DeviceTypeIcon className="sidebar-device-icon" type="pc" />
          <span>PC · Controller</span>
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
                  : activeView === "files"
                    ? "USB file transfer"
                    : activeView === "companion"
                      ? "USB pairing"
                      : activeView === "screen"
                        ? "Live screen · scrcpy"
                      : activeView === "terminal"
                        ? "ADB · fastboot"
                      : activeView === "monitor"
                        ? "Read-only · live device status"
                      : activeView === "wifi"
                        ? "Read-only · secure local network"
                      : taskMode === "distributed"
                        ? "Distributed compute"
                        : "Local compute"}
            </p>
            <h1>
              {activeView === "overview"
                ? "Controller"
                : activeView === "devices"
                  ? "Devices"
                  : activeView === "files"
                    ? "Files"
                    : activeView === "companion"
                      ? "Companion"
                        : activeView === "screen"
                          ? "Screen"
                      : activeView === "terminal"
                        ? "Terminal"
                      : activeView === "monitor"
                        ? "Monitor"
                      : activeView === "wifi"
                        ? "Wi-Fi Monitor"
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

        {activeView === "files" && (
          <FileTransfers devices={data?.devices ?? []} />
        )}

        {activeView === "screen" && (
          <ScreenControl devices={data?.devices ?? []} />
        )}

        {activeView === "terminal" && (
          <Terminal devices={data?.devices ?? []} />
        )}

        {activeView === "monitor" && (
          <DeviceMonitor devices={data?.devices ?? []} />
        )}

        {activeView === "wifi" && (
          <WifiMonitorController
            devices={
              data?.devices.filter(
                (device) =>
                  device.authorized && device.connection_state !== "offline",
              ) ?? []
            }
          />
        )}

        {activeView === "companion" && (
          <section className="device-panel companion-desktop-panel" aria-label="Android companion pairing">
            <div className="panel-heading">
              <div>
                <p className="eyebrow">Explicit USB pairing</p>
                <h2>Connect a phone to this PC</h2>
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
              opens a loopback-only USB route. After pairing, the phone can read
              controller status and start or cancel the built-in distributed
              compute tasks. Install/update is a separate, user-confirmed ADB
              action; disconnecting or ejecting does not uninstall the app.
            </p>
            <div className="companion-desktop-controls">
              <label>
                Authorized phone
                <select
                  value={companionDeviceId}
                  onChange={(event) => setCompanionDeviceId(event.currentTarget.value)}
                  disabled={
                    pairingBusy ||
                    companionInstallBusy ||
                    authorizedDevices.length === 0
                  }
                >
                  {authorizedDevices.length === 0 && (
                    <option value="">No authorized ADB phone</option>
                  )}
                  {authorizedDevices.map((device) => (
                    <option key={device.id} value={device.id}>
                      {device.model ?? device.id} · Phone · {device.id}
                    </option>
                  ))}
                </select>
              </label>
              <button
                className="submit-task"
                type="button"
                onClick={() => void startCompanionPairing()}
                disabled={pairingBusy || companionInstallBusy || !companionDeviceId}
              >
                {pairingBusy ? "Working…" : "Start pairing"}
              </button>
            </div>
            <div className="companion-install-row">
              <p className="panel-detail" role="status">
                Companion app:{" "}
                {companionInstallStatus === "checking"
                  ? "Checking phone…"
                  : companionInstallStatus === "installed"
                    ? "Installed · update keeps app data"
                    : companionInstallStatus === "not-installed"
                      ? "Not installed"
                      : "Status unavailable"}
              </p>
              <button
                className="submit-task"
                type="button"
                onClick={() => void installOrUpdateCompanion()}
                disabled={
                  companionInstallBusy ||
                  !authorizedDevices.some((device) => device.id === companionDeviceId)
                }
              >
                {companionInstallBusy
                  ? "Installing…"
                  : companionInstallStatus === "installed"
                    ? "Update / reinstall"
                    : "Install companion"}
              </button>
            </div>
            <p className="panel-detail companion-install-help">
              Choose the APK from this PC. ATSYNC checks its package ID and
              checksum, asks you to confirm the target phone, then installs it
              over authorized ADB and opens the app. It never uninstalls an
              existing app to bypass a signature or downgrade error.
            </p>
            {companionInstallError && (
              <p className="task-error" role="alert">{companionInstallError}</p>
            )}
            {companionInstallNotice && (
              <p className="task-progress completed" role="status">
                {companionInstallNotice}
              </p>
            )}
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
              Remote control is limited to the built-in prime-count and
              sum-of-squares workloads with validated input limits. It does not
              expose a terminal, arbitrary commands, screen capture, or remote
              input.
            </div>
          </section>
        )}

        {activeView === "devices" && (
          <>
            <section className="device-panel worker-panel" aria-label="Detected Android devices">
              <div className="panel-heading">
                <div>
                  <p className="eyebrow">Known phones</p>
                  <h2>
                    {data?.connected_devices ?? 0} connected · {data?.devices.length ?? 0} registered
                  </h2>
                </div>
                <span className={`connection-badge ${computeDevices.length > 0 ? "connected" : "disconnected"}`}>
                  {computeDevices.length} compatible
                </span>
              </div>
              {(data?.devices ?? []).map((device) => (
                <div className="device-row" key={device.id}>
                  <div className="device-icon"><DeviceTypeIcon type="phone" /></div>
                  <div>
                    <p className="panel-title">{device.model ?? device.id}</p>
                    <p className="panel-detail">
                      Phone · {device.id} · ADB {device.connection_state} · {device.compute_message}
                    </p>
                    {device.last_seen_ms !== null && (
                      <p className="panel-detail">
                        Last seen {new Date(device.last_seen_ms).toLocaleString()}
                      </p>
                    )}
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
                <h2>{workers.length} worker registration{workers.length === 1 ? "" : "s"}</h2>
              </div>
              <span className={`connection-badge ${workers.length === 0 ? "disconnected" : "connected"}`}>
                {workers.length === 0 ? "No registrations" : "Persisted"}
              </span>
            </div>
            {workers.length === 0 ? (
              <div className="empty-device">
                <div className="device-outline" aria-hidden="true"><span /></div>
                <div>
                  <p className="panel-title">No worker registration is stored</p>
                  <p className="panel-detail">
                    ATSYNC currently uses a short-lived, fixed ADB worker for distributed tasks. Device discovery and task history persist locally; no background phone service is installed.
                  </p>
                </div>
              </div>
            ) : (
              workers.map((worker) => (
                <div className="device-row" key={worker.worker_id}>
                  <div className="device-icon"><DeviceTypeIcon type="phone" /></div>
                  <div>
                    <p className="panel-title">{worker.worker_id}</p>
                    <p className="panel-detail">
                      Phone · {worker.device_id} · Protocol {worker.protocol_version} · {worker.status} · Last seen {new Date(worker.last_seen_at_ms).toLocaleString()}
                    </p>
                  </div>
                  <span className={`connection-badge ${worker.status === "online" ? "connected" : "disconnected"}`}>
                    {worker.status}
                  </span>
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
                {(activeDistributedTaskId || activeLocalTaskId) && (
                  <button
                    className="cancel-task"
                    type="button"
                    onClick={() => void cancelActiveTask()}
                  >
                    Cancel {activeLocalTaskId ? "local" : "distributed"} task
                  </button>
                )}
              </div>
            </form>
            {taskProgress && (
              <div
                className={`task-progress ${taskProgress.stage}`}
                role="status"
                aria-label={`${taskProgress.message} ${taskProgress.percent}%`}
              >
                <div className="task-progress-heading">
                  <span>{taskProgress.message}</span>
                  <strong>{taskProgress.percent}%</strong>
                </div>
                <progress max={100} value={taskProgress.percent}>
                  {taskProgress.percent}%
                </progress>
              </div>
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
            <div className="task-history-heading">
              <p className="eyebrow">Persistent history</p>
            </div>
            {tasks.length === 0 ? (
              <div className="empty-device">
                <div className="device-outline" aria-hidden="true"><span /></div>
                <div>
                  <p className="panel-title">No compute work has been submitted</p>
                  <p className="panel-detail">
                    Local and distributed tasks will remain here after ATSYNC closes.
                  </p>
                </div>
              </div>
            ) : (
              tasks.map((task) => (
                <div className="task-row" key={task.task_id}>
                  <div className="task-row-details">
                    <p className="panel-title">
                      {task.operation} · {task.mode} · input {task.input.toLocaleString()}
                    </p>
                    <p className="panel-detail">
                      {task.task_id}
                      {task.retry_of && ` · retry of ${task.retry_of}`}
                      {task.device_ids.length > 0 &&
                        ` · ${task.device_ids.length} Android worker${task.device_ids.length === 1 ? "" : "s"}`}
                    </p>
                    <div className="task-history-progress">
                      <progress
                        max={100}
                        value={task.progress_percent}
                        aria-label={`${task.operation} ${task.progress_percent}%`}
                      >
                        {task.progress_percent}%
                      </progress>
                      <span>{task.progress_percent}%</span>
                    </div>
                    {(task.result || task.error) && (
                      <p className="panel-detail task-history-outcome">
                        {task.error ? `Error: ${task.error}` : `Result: ${task.result}`}
                      </p>
                    )}
                  </div>
                  <div className="task-result">
                    <span
                      className={`connection-badge ${
                        task.status === "completed"
                          ? "connected"
                          : task.status === "failed"
                            ? "error"
                            : task.status === "running"
                              ? "connected"
                              : "disconnected"
                      }`}
                    >
                      {task.status}
                    </span>
                    {(task.status === "failed" || task.status === "cancelled") && (
                      <button
                        className="retry-task"
                        type="button"
                        onClick={() => void retryHistoryTask(task.task_id)}
                        disabled={taskBusy}
                      >
                        Retry
                      </button>
                    )}
                  </div>
                </div>
              ))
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
                    <p className="eyebrow">Connected phones</p>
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
                    <div className="device-icon"><DeviceTypeIcon type="phone" /></div>
                    <div>
                      <p className="panel-title">{device.model ?? "Android device"}</p>
                      <p className="panel-detail">
                        Phone · {device.id} · ADB {device.connection_state} · {device.compute_message}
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
