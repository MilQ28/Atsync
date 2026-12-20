use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Write,
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, PartialEq, Serialize)]
struct ControllerStatus {
    controller_ready: bool,
    adb_available: bool,
    connected_devices: usize,
    state: &'static str,
    message: String,
    devices: Vec<AndroidDevice>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct AndroidDevice {
    id: String,
    connection_state: String,
    authorized: bool,
    model: Option<String>,
    product: Option<String>,
    compute_supported: bool,
    compute_message: String,
}

#[derive(Clone, Debug, Deserialize)]
struct WorkerRegistration {
    worker_id: String,
    device_id: String,
    protocol_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct WorkerSnapshot {
    worker_id: String,
    device_id: String,
    protocol_version: String,
    status: &'static str,
    registered_at_ms: u64,
    last_seen_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct DeviceResources {
    device_id: String,
    battery_percent: Option<u32>,
    status: &'static str,
    message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct DeviceDetails {
    device_id: String,
    model: Option<String>,
    brand: Option<String>,
    manufacturer: Option<String>,
    product: Option<String>,
    android_version: Option<String>,
    sdk_level: Option<String>,
    bootloader_locked: Option<bool>,
    verified_boot_state: Option<String>,
    vbmeta_state: Option<String>,
    lock_status: &'static str,
    bootloader_search_url: String,
    firmware_search_url: String,
}

#[derive(Default)]
struct WorkerRegistry {
    workers: Mutex<HashMap<String, WorkerSnapshot>>,
}

#[derive(Clone, Debug, Deserialize)]
struct TaskSubmission {
    operation: String,
    input: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct TaskSnapshot {
    task_id: String,
    operation: String,
    input: u64,
    status: &'static str,
    result: Option<String>,
    error: Option<String>,
}

#[derive(Default)]
struct TaskRegistry {
    tasks: Mutex<HashMap<String, TaskSnapshot>>,
}

#[derive(Debug, PartialEq, Serialize)]
struct DistributedTaskResult {
    operation: &'static str,
    limit: u64,
    controller_result: u64,
    android_result: u64,
    combined_result: u64,
    android_device_id: String,
    controller_range: [u64; 2],
    android_range: [u64; 2],
    controller_duration_ms: u64,
    android_duration_ms: u64,
    total_duration_ms: u64,
    local_baseline_duration_ms: u64,
    measured_controller_items_per_second: f64,
    measured_android_items_per_second: f64,
    result_valid: bool,
}

const ANDROID_PRIME_WORKER: &str = r#"
lo="$1"
hi="$2"
awk -v lo="$lo" -v hi="$hi" 'BEGIN {
  count=0
  for (n=lo; n<=hi; n++) {
    if (n<2) continue
    prime=1
    for (d=2; d*d<=n; d++) {
      if (n%d==0) { prime=0; break }
    }
    if (prime) count++
  }
  print count
}'
"#;

fn prime_count_range(start: u64, end: u64) -> u64 {
    if start > end {
        return 0;
    }
    (start..=end)
        .filter(|candidate| {
            if *candidate < 2 {
                return false;
            }
            let mut divisor = 2_u64;
            while divisor <= candidate / divisor {
                if candidate % divisor == 0 {
                    return false;
                }
                divisor += 1;
            }
            true
        })
        .count() as u64
}

fn fibonacci(value: u64) -> Result<u64, String> {
    if value > 93 {
        return Err("fibonacci input must be at most 93".to_string());
    }
    let mut previous = 0_u64;
    let mut current = 1_u64;
    for _ in 0..value {
        let next = previous
            .checked_add(current)
            .ok_or_else(|| "fibonacci result overflowed".to_string())?;
        previous = current;
        current = next;
    }
    Ok(previous)
}

fn prime_count(limit: u64) -> Result<u64, String> {
    if limit > 1_000_000 {
        return Err("prime-count input must be at most 1000000".to_string());
    }

    let mut count = 0_u64;
    for candidate in 2..=limit {
        let candidate_u64 = candidate;
        let root = (candidate_u64 as f64).sqrt() as u64;
        let mut divisor = 2_u64;
        let mut is_prime = true;
        while divisor <= root {
            if candidate_u64 % divisor == 0 {
                is_prime = false;
                break;
            }
            divisor += 1;
        }
        if is_prime {
            count += 1;
        }
    }
    Ok(count)
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().try_into().unwrap_or(u64::MAX)
        })
}

impl WorkerRegistry {
    fn register(&self, registration: WorkerRegistration) -> Result<WorkerSnapshot, String> {
        if registration.worker_id.trim().is_empty() {
            return Err("worker_id is required".to_string());
        }
        if registration.device_id.trim().is_empty() {
            return Err("device_id is required".to_string());
        }
        if registration.protocol_version != "1.0" {
            return Err("unsupported worker protocol version".to_string());
        }

        let now = unix_time_ms();
        let worker = WorkerSnapshot {
            worker_id: registration.worker_id.trim().to_string(),
            device_id: registration.device_id.trim().to_string(),
            protocol_version: registration.protocol_version,
            status: "online",
            registered_at_ms: now,
            last_seen_at_ms: now,
        };
        let mut workers = self
            .workers
            .lock()
            .map_err(|_| "worker registry lock is unavailable".to_string())?;
        workers.insert(worker.worker_id.clone(), worker.clone());
        Ok(worker)
    }

    fn heartbeat(&self, worker_id: &str) -> Result<WorkerSnapshot, String> {
        let mut workers = self
            .workers
            .lock()
            .map_err(|_| "worker registry lock is unavailable".to_string())?;
        let worker = workers
            .get_mut(worker_id)
            .ok_or_else(|| "worker is not registered".to_string())?;
        worker.last_seen_at_ms = unix_time_ms();
        worker.status = "online";
        Ok(worker.clone())
    }

    fn list(&self) -> Result<Vec<WorkerSnapshot>, String> {
        let workers = self
            .workers
            .lock()
            .map_err(|_| "worker registry lock is unavailable".to_string())?;
        let mut snapshots: Vec<WorkerSnapshot> = workers.values().cloned().collect();
        snapshots.sort_by(|left, right| left.worker_id.cmp(&right.worker_id));
        Ok(snapshots)
    }
}

impl TaskRegistry {
    fn submit(&self, submission: TaskSubmission) -> Result<TaskSnapshot, String> {
        if submission.operation != "fibonacci" && submission.operation != "prime-count" {
            return Err("unsupported task operation".to_string());
        }

        let mut tasks = self
            .tasks
            .lock()
            .map_err(|_| "task registry lock is unavailable".to_string())?;
        let task_id = format!("task-{:04}", tasks.len() + 1);
        let task = TaskSnapshot {
            task_id: task_id.clone(),
            operation: submission.operation,
            input: submission.input,
            status: "queued",
            result: None,
            error: None,
        };
        tasks.insert(task_id, task.clone());
        Ok(task)
    }

    fn execute(&self, task_id: &str) -> Result<TaskSnapshot, String> {
        let mut tasks = self
            .tasks
            .lock()
            .map_err(|_| "task registry lock is unavailable".to_string())?;
        let task = tasks
            .get_mut(task_id)
            .ok_or_else(|| "task is not registered".to_string())?;
        task.status = "running";

        let result = match task.operation.as_str() {
            "fibonacci" => fibonacci(task.input).map(|value| value.to_string()),
            "prime-count" => prime_count(task.input).map(|value| value.to_string()),
            _ => Err("unsupported task operation".to_string()),
        };

        match result {
            Ok(value) => {
                task.status = "completed";
                task.result = Some(value);
                task.error = None;
            }
            Err(error) => {
                task.status = "failed";
                task.result = None;
                task.error = Some(error);
            }
        }
        Ok(task.clone())
    }

    fn list(&self) -> Result<Vec<TaskSnapshot>, String> {
        let tasks = self
            .tasks
            .lock()
            .map_err(|_| "task registry lock is unavailable".to_string())?;
        let mut snapshots: Vec<TaskSnapshot> = tasks.values().cloned().collect();
        snapshots.sort_by(|left, right| left.task_id.cmp(&right.task_id));
        Ok(snapshots)
    }
}

fn parse_devices(output: &str) -> Vec<AndroidDevice> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let id = (*fields.first()?).to_string();
            let connection_state = (*fields.get(1)?).to_string();
            if id == "List" || connection_state.is_empty() {
                return None;
            }
            let authorized = connection_state == "device";

            let model = fields
                .iter()
                .find_map(|field| field.strip_prefix("model:"))
                .map(|value| value.replace('_', " "));
            let product = fields
                .iter()
                .find_map(|field| field.strip_prefix("product:"))
                .map(str::to_string);

            Some(AndroidDevice {
                id,
                connection_state,
                authorized,
                model,
                product,
                compute_supported: false,
                compute_message: if authorized {
                    "Compatibility check pending.".to_string()
                } else {
                    "Authorize this device in the Android USB debugging prompt.".to_string()
                },
            })
        })
        .collect()
}

fn adb_connected_devices() -> Result<Vec<AndroidDevice>, String> {
    let output = Command::new("adb")
        .args(["devices", "-l"])
        .output()
        .map_err(|error| format!("Android Debug Bridge is unavailable: {error}"))?;
    if !output.status.success() {
        return Err("Android Debug Bridge could not list devices.".to_string());
    }
    Ok(parse_devices(&String::from_utf8_lossy(&output.stdout)))
}

fn probe_android_worker(device_id: &str) -> Result<(), String> {
    let (result, _) =
        run_android_prime_range_with_timeout(device_id, 2, 3, Duration::from_secs(3))?;
    if result == 2 {
        Ok(())
    } else {
        Err("The Android worker returned an unexpected capability-probe result.".to_string())
    }
}

fn validate_device_id(device_id: &str) -> Result<(), String> {
    if device_id.is_empty()
        || !device_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-[]%@".contains(&byte))
    {
        return Err("Invalid Android device identifier.".to_string());
    }
    Ok(())
}

fn run_android_prime_range(device_id: &str, start: u64, end: u64) -> Result<(u64, u64), String> {
    run_android_prime_range_with_timeout(device_id, start, end, Duration::from_secs(30))
}

fn run_android_prime_range_with_timeout(
    device_id: &str,
    start: u64,
    end: u64,
    timeout: Duration,
) -> Result<(u64, u64), String> {
    validate_device_id(device_id)?;
    if start < 2 || end < start || end > 100_000 {
        return Err("Android worker range is outside the supported bounds.".to_string());
    }

    let started = Instant::now();
    let mut child = Command::new("adb")
        .args([
            "-s",
            device_id,
            "shell",
            "-T",
            "sh",
            "-s",
            &start.to_string(),
            &end.to_string(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start Android worker: {error}"))?;

    if let Some(mut stdin) = child.stdin.take()
        && let Err(error) = stdin.write_all(ANDROID_PRIME_WORKER.as_bytes())
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Could not send bounded worker program: {error}"));
    }

    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "Android worker exceeded the {}-second execution limit.",
                    timeout.as_secs()
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Could not monitor Android worker: {error}"));
            }
        }
    }

    let output = child
        .wait_with_output()
        .map_err(|error| format!("Could not collect Android worker result: {error}"))?;
    if !output.status.success() {
        return Err("Android worker failed to execute its bounded task.".to_string());
    }

    let result = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u64>()
        .map_err(|_| "Android worker returned an invalid result.".to_string())?;
    Ok((result, started.elapsed().as_millis() as u64))
}

fn measured_items_per_second(items: u64, elapsed: Duration) -> f64 {
    items as f64 / elapsed.as_secs_f64().max(0.000_001)
}

fn schedule_prime_ranges(
    limit: u64,
    controller_rate: f64,
    android_rate: f64,
) -> Result<([u64; 2], [u64; 2]), String> {
    if !(100..=100_000).contains(&limit)
        || !controller_rate.is_finite()
        || !android_rate.is_finite()
        || controller_rate <= 0.0
        || android_rate <= 0.0
    {
        return Err("Invalid workload or measured worker performance.".to_string());
    }

    let fastest_rate = controller_rate.max(android_rate);
    let normalized_controller_rate = controller_rate / fastest_rate;
    let normalized_android_rate = android_rate / fastest_rate;
    let android_share = (normalized_android_rate
        / (normalized_controller_rate + normalized_android_rate))
        .clamp(0.05, 0.8);
    let total_items = limit - 1;
    let android_items =
        ((total_items as f64 * android_share).round() as u64).clamp(1, total_items - 1);
    let android_start = limit - android_items + 1;
    Ok(([2, android_start - 1], [android_start, limit]))
}

fn parse_battery(output: &str) -> Option<u32> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() != "level" {
            return None;
        }
        value.trim().parse().ok()
    })
}

fn read_android_property(device_id: &str, property: &str) -> Option<String> {
    let output = Command::new("adb")
        .args(["-s", device_id, "shell", "getprop", property])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!value.is_empty() && value != "unknown").then_some(value)
}

fn url_encode_search(query: &str) -> String {
    query
        .as_bytes()
        .iter()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (*byte as char).to_string()
            }
            b' ' => "+".to_string(),
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

fn infer_bootloader_lock(
    flash_locked: Option<&str>,
    verified_boot: Option<&str>,
    vbmeta: Option<&str>,
) -> Option<bool> {
    if let Some(value) = flash_locked {
        return match value.trim() {
            "0" | "unlocked" => Some(false),
            "1" | "locked" => Some(true),
            _ => None,
        };
    }
    if let Some(value) = vbmeta {
        if value.eq_ignore_ascii_case("locked") {
            return Some(true);
        }
        if value.eq_ignore_ascii_case("unlocked") {
            return Some(false);
        }
    }
    if let Some(value) = verified_boot {
        if value.eq_ignore_ascii_case("green") {
            return Some(true);
        }
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "orange" | "yellow" | "red"
        ) {
            return Some(false);
        }
    }
    None
}

#[tauri::command]
fn get_controller_status() -> ControllerStatus {
    match Command::new("adb").args(["devices", "-l"]).output() {
        Ok(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut devices = parse_devices(&stdout);
            for device in &mut devices {
                if device.authorized {
                    if probe_android_worker(&device.id).is_ok() {
                        device.compute_supported = true;
                        device.compute_message =
                            "Compatible Android shell worker detected.".to_string();
                    } else {
                        device.compute_message =
                            "This device does not support the current Android compute worker."
                                .to_string();
                    }
                }
            }
            let connected_devices = devices.iter().filter(|device| device.authorized).count();
            if connected_devices == 0 {
                ControllerStatus {
                    controller_ready: true,
                    adb_available: true,
                    connected_devices,
                    state: "disconnected",
                    message: if devices.is_empty() {
                        "No Android devices are connected through ADB.".to_string()
                    } else {
                        "Android devices were found, but none are authorized for ADB.".to_string()
                    },
                    devices,
                }
            } else {
                let compatible_devices = devices
                    .iter()
                    .filter(|device| device.compute_supported)
                    .count();
                ControllerStatus {
                    controller_ready: true,
                    adb_available: true,
                    connected_devices,
                    state: "connected",
                    message: format!(
                        "{connected_devices} authorized Android device{}; {compatible_devices} compatible compute worker{}.",
                        if connected_devices == 1 { "" } else { "s" },
                        if compatible_devices == 1 { "" } else { "s" }
                    ),
                    devices,
                }
            }
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            ControllerStatus {
                controller_ready: true,
                adb_available: false,
                connected_devices: 0,
                state: "error",
                message: if stderr.trim().is_empty() {
                    "ADB returned an unsuccessful status.".to_string()
                } else {
                    stderr.trim().to_string()
                },
                devices: Vec::new(),
            }
        }
        Err(error) => ControllerStatus {
            controller_ready: true,
            adb_available: false,
            connected_devices: 0,
            state: "error",
            message: format!("ADB is unavailable: {error}"),
            devices: Vec::new(),
        },
    }
}

#[tauri::command]
fn get_device_resources(device_id: String) -> DeviceResources {
    if validate_device_id(device_id.trim()).is_err() {
        return DeviceResources {
            device_id,
            battery_percent: None,
            status: "error",
            message: "Invalid device identifier.".to_string(),
        };
    }

    let authorized = match adb_connected_devices() {
        Ok(devices) => devices
            .iter()
            .any(|device| device.id == device_id.trim() && device.authorized),
        Err(error) => {
            return DeviceResources {
                device_id,
                battery_percent: None,
                status: "error",
                message: error,
            };
        }
    };
    if !authorized {
        return DeviceResources {
            device_id,
            battery_percent: None,
            status: "error",
            message: "The selected Android device is not currently authorized.".to_string(),
        };
    }

    match Command::new("adb")
        .args(["-s", device_id.trim(), "shell", "dumpsys", "battery"])
        .output()
    {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            DeviceResources {
                device_id: device_id.trim().to_string(),
                battery_percent: parse_battery(&text),
                status: "available",
                message: "Battery snapshot read from the Android device.".to_string(),
            }
        }

        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            DeviceResources {
                device_id,
                battery_percent: None,
                status: "error",
                message: if stderr.trim().is_empty() {
                    "ADB could not read device resources.".to_string()
                } else {
                    stderr.trim().to_string()
                },
            }
        }

        Err(error) => DeviceResources {
            device_id,
            battery_percent: None,
            status: "error",
            message: format!("ADB is unavailable: {error}"),
        },
    }
}

#[tauri::command]
fn execute_distributed_prime_count(
    device_id: String,
    limit: u64,
) -> Result<DistributedTaskResult, String> {
    if !(100..=100_000).contains(&limit) {
        return Err("Distributed prime-count limit must be between 100 and 100000.".to_string());
    }

    validate_device_id(&device_id)?;
    if !adb_connected_devices()?
        .iter()
        .any(|device| device.id == device_id && device.authorized)
    {
        return Err("The selected Android device is not currently authorized.".to_string());
    }
    probe_android_worker(&device_id)?;

    let benchmark_end = limit.min(5_000);
    let benchmark_items = benchmark_end - 1;
    let controller_benchmark_started = Instant::now();
    std::hint::black_box(prime_count_range(2, benchmark_end));
    let controller_benchmark_duration = controller_benchmark_started.elapsed();
    let (_, android_benchmark_ms) = run_android_prime_range(&device_id, 2, benchmark_end)?;
    let android_benchmark_duration = Duration::from_millis(android_benchmark_ms.max(1));
    let controller_rate = measured_items_per_second(benchmark_items, controller_benchmark_duration);
    let android_rate = measured_items_per_second(benchmark_items, android_benchmark_duration);
    let (controller_range, android_range) =
        schedule_prime_ranges(limit, controller_rate, android_rate)?;
    let controller_end = controller_range[1];
    let android_start = android_range[0];

    let local_baseline_started = Instant::now();
    let baseline_result = std::hint::black_box(prime_count_range(2, limit));
    let local_baseline_duration_ms = local_baseline_started.elapsed().as_millis() as u64;
    let total_started = Instant::now();

    let (controller_result, controller_duration_ms, (android_result, android_duration_ms)) =
        thread::scope(|scope| {
            let controller = scope.spawn(|| {
                let started = Instant::now();
                let result = prime_count_range(2, controller_end);
                (result, started.elapsed().as_millis() as u64)
            });
            let android = scope.spawn(|| run_android_prime_range(&device_id, android_start, limit));

            let controller_result = controller
                .join()
                .map_err(|_| "Controller compute worker failed.".to_string())?;
            let android_result = android
                .join()
                .map_err(|_| "Android compute worker failed.".to_string())??;

            Ok::<_, String>((controller_result.0, controller_result.1, android_result))
        })?;

    let combined_result = controller_result + android_result;
    Ok(DistributedTaskResult {
        operation: "prime-count",
        limit,
        controller_result,
        android_result,
        combined_result,
        android_device_id: device_id,
        controller_range: [2, controller_end],
        android_range,
        controller_duration_ms,
        android_duration_ms,
        total_duration_ms: total_started.elapsed().as_millis() as u64,
        local_baseline_duration_ms,
        measured_controller_items_per_second: controller_rate,
        measured_android_items_per_second: android_rate,
        result_valid: combined_result == baseline_result,
    })
}

#[tauri::command]
fn get_device_details(device_id: String) -> Result<DeviceDetails, String> {
    let device_id = device_id.trim().to_string();
    if validate_device_id(&device_id).is_err() {
        return Err("Invalid Android device identifier.".to_string());
    }
    if !adb_connected_devices()?
        .iter()
        .any(|device| device.id == device_id && device.authorized)
    {
        return Err("The selected Android device is not currently authorized.".to_string());
    }

    let model = read_android_property(&device_id, "ro.product.model");
    let brand = read_android_property(&device_id, "ro.product.brand");
    let manufacturer = read_android_property(&device_id, "ro.product.manufacturer");
    let product = read_android_property(&device_id, "ro.product.device");
    let android_version = read_android_property(&device_id, "ro.build.version.release");
    let sdk_level = read_android_property(&device_id, "ro.build.version.sdk");
    let flash_locked = read_android_property(&device_id, "ro.boot.flash.locked");
    let verified_boot_state = read_android_property(&device_id, "ro.boot.verifiedbootstate");
    let vbmeta_state = read_android_property(&device_id, "ro.boot.vbmeta.device_state");
    let bootloader_locked = infer_bootloader_lock(
        flash_locked.as_deref(),
        verified_boot_state.as_deref(),
        vbmeta_state.as_deref(),
    );
    let lock_status = match bootloader_locked {
        Some(true) => "locked",
        Some(false) => "unlocked",
        None => "unknown",
    };

    let identity = vec![brand.as_deref(), model.as_deref(), product.as_deref()]
        .into_iter()
        .flatten()
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let mut identity = identity;
    identity.sort();
    let identity_query = identity.join(" ");
    let bootloader_query = format!("{identity_query} official bootloader unlock");
    let firmware_query = format!("{identity_query} official stock firmware");

    Ok(DeviceDetails {
        device_id,
        model,
        brand,
        manufacturer,
        product,
        android_version,
        sdk_level,
        bootloader_locked,
        verified_boot_state,
        vbmeta_state,
        lock_status,
        bootloader_search_url: format!(
            "https://duckduckgo.com/?q={}",
            url_encode_search(&bootloader_query)
        ),
        firmware_search_url: format!(
            "https://duckduckgo.com/?q={}",
            url_encode_search(&firmware_query)
        ),
    })
}

#[tauri::command]
fn register_worker(
    registry: tauri::State<'_, WorkerRegistry>,
    registration: WorkerRegistration,
) -> Result<WorkerSnapshot, String> {
    registry.register(registration)
}

#[tauri::command]
fn heartbeat_worker(
    registry: tauri::State<'_, WorkerRegistry>,
    worker_id: String,
) -> Result<WorkerSnapshot, String> {
    registry.heartbeat(worker_id.trim())
}

#[tauri::command]
fn list_workers(registry: tauri::State<'_, WorkerRegistry>) -> Result<Vec<WorkerSnapshot>, String> {
    registry.list()
}

#[tauri::command]
fn submit_task(
    registry: tauri::State<'_, TaskRegistry>,
    submission: TaskSubmission,
) -> Result<TaskSnapshot, String> {
    registry.submit(submission)
}

#[tauri::command]
fn execute_task(
    registry: tauri::State<'_, TaskRegistry>,
    task_id: String,
) -> Result<TaskSnapshot, String> {
    registry.execute(task_id.trim())
}

#[tauri::command]
fn list_tasks(registry: tauri::State<'_, TaskRegistry>) -> Result<Vec<TaskSnapshot>, String> {
    registry.list()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(WorkerRegistry::default())
        .manage(TaskRegistry::default())
        .invoke_handler(tauri::generate_handler![
            get_controller_status,
            get_device_resources,
            get_device_details,
            execute_distributed_prime_count,
            register_worker,
            heartbeat_worker,
            list_workers,
            submit_task,
            execute_task,
            list_tasks
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::{
        AndroidDevice, TaskRegistry, TaskSubmission, WorkerRegistration, WorkerRegistry,
        execute_distributed_prime_count, fibonacci, infer_bootloader_lock, parse_battery,
        parse_devices, prime_count, schedule_prime_ranges, url_encode_search,
    };

    #[test]
    fn parses_authorized_and_unauthorized_devices() {
        let output = "List of devices attached\nABC123\tdevice product:Pixel model:Pixel_8\nXYZ789\tunauthorized\nTCP456\toffline\n";
        let devices = parse_devices(output);
        assert_eq!(devices.len(), 3);
        assert!(devices[0].authorized);
        assert!(!devices[1].authorized);
        assert!(!devices[0].compute_supported);
        assert_eq!(devices[2].connection_state, "offline");
    }

    #[test]
    fn returns_zero_without_devices() {
        let output = "List of devices attached\n";
        assert_eq!(parse_devices(output).len(), 0);
    }

    #[test]
    fn parses_device_identity() {
        let output =
            "List of devices attached\nABC123\tdevice product:Pixel model:Pixel_8 transport_id:1\n";
        assert_eq!(
            parse_devices(output),
            vec![AndroidDevice {
                id: "ABC123".to_string(),
                connection_state: "device".to_string(),
                authorized: true,
                model: Some("Pixel 8".to_string()),
                product: Some("Pixel".to_string()),
                compute_supported: false,
                compute_message: "Compatibility check pending.".to_string(),
            }]
        );
    }

    #[test]
    fn registers_supported_worker() {
        let registry = WorkerRegistry::default();
        let worker = registry
            .register(WorkerRegistration {
                worker_id: "worker-1".to_string(),
                device_id: "ABC123".to_string(),
                protocol_version: "1.0".to_string(),
            })
            .expect("worker should register");

        assert_eq!(worker.worker_id, "worker-1");
        assert_eq!(worker.status, "online");
        assert_eq!(registry.list().expect("workers should list").len(), 1);
    }

    #[test]
    fn rejects_unsupported_protocol() {
        let registry = WorkerRegistry::default();
        let error = registry
            .register(WorkerRegistration {
                worker_id: "worker-1".to_string(),
                device_id: "ABC123".to_string(),
                protocol_version: "0.9".to_string(),
            })
            .expect_err("unsupported protocol should fail");

        assert_eq!(error, "unsupported worker protocol version");
    }

    #[test]
    fn heartbeats_only_registered_worker() {
        let registry = WorkerRegistry::default();
        let error = registry
            .heartbeat("missing-worker")
            .expect_err("unknown worker should fail");

        assert_eq!(error, "worker is not registered");
    }

    #[test]
    fn parses_battery_level() {
        let output = "Current Battery Service state:\n  AC powered: false\n  level: 73\n";
        assert_eq!(parse_battery(output), Some(73));
    }

    #[test]
    fn ignores_missing_battery_level() {
        let output = "Current Battery Service state:\n  status: 3\n";
        assert_eq!(parse_battery(output), None);
    }

    #[test]
    fn submits_and_executes_fibonacci_task() {
        let registry = TaskRegistry::default();
        let task = registry
            .submit(TaskSubmission {
                operation: "fibonacci".to_string(),
                input: 10,
            })
            .expect("task should submit");
        assert_eq!(task.status, "queued");

        let completed = registry
            .execute(&task.task_id)
            .expect("task should execute");
        assert_eq!(completed.status, "completed");
        assert_eq!(completed.result, Some("55".to_string()));
    }

    #[test]
    fn rejects_unsupported_task() {
        let registry = TaskRegistry::default();
        let error = registry
            .submit(TaskSubmission {
                operation: "shell".to_string(),
                input: 1,
            })
            .expect_err("shell tasks must be rejected");

        assert_eq!(error, "unsupported task operation");
    }

    #[test]
    fn validates_compute_limits() {
        assert_eq!(fibonacci(10), Ok(55));
        assert!(fibonacci(94).is_err());
        assert_eq!(prime_count(10), Ok(4));
        assert!(prime_count(1_000_001).is_err());
    }

    #[test]
    fn scheduler_partitions_a_bounded_range_without_gaps() {
        let (controller, android) = schedule_prime_ranges(10_000, 1_000.0, 1_000.0)
            .expect("valid worker rates should schedule");

        assert_eq!(controller[0], 2);
        assert_eq!(controller[1] + 1, android[0]);
        assert_eq!(android[1], 10_000);
        let scheduled_items = (controller[1] - controller[0] + 1) + (android[1] - android[0] + 1);
        assert_eq!(scheduled_items, 9_999);

        let (controller, android) =
            schedule_prime_ranges(100, f64::MAX, f64::MAX).expect("finite extreme rates schedule");
        assert_eq!(controller[1] + 1, android[0]);
        assert_eq!(android[1], 100);
    }

    #[test]
    fn android_worker_rejects_malformed_serial() {
        assert!(super::validate_device_id("serial;reboot").is_err());
        assert!(super::validate_device_id("ABC123").is_ok());
        assert!(super::validate_device_id("[fe80::1234%wlan0]:5555").is_ok());
    }

    #[test]
    #[ignore = "requires an authorized Android device and ATSYNC_TEST_ANDROID_DEVICE"]
    fn distributed_task_finishes_and_validates_across_controller_and_android() {
        let device_id = std::env::var("ATSYNC_TEST_ANDROID_DEVICE")
            .expect("set ATSYNC_TEST_ANDROID_DEVICE to an authorized device ID");
        let status = super::get_controller_status();
        let detected_device = status
            .devices
            .iter()
            .find(|device| device.id == device_id)
            .expect("the selected device should be discovered dynamically");
        assert!(detected_device.authorized);
        assert!(detected_device.compute_supported);
        super::probe_android_worker(&device_id)
            .expect("authorized devices must pass the runtime worker capability probe");
        let result = execute_distributed_prime_count(device_id, 10_000)
            .expect("distributed task should execute");
        println!(
            "controller={} android={} combined={} total_ms={} local_ms={} android_ms={} controller_rate={:.0}/s android_rate={:.0}/s",
            result.controller_result,
            result.android_result,
            result.combined_result,
            result.total_duration_ms,
            result.local_baseline_duration_ms,
            result.android_duration_ms,
            result.measured_controller_items_per_second,
            result.measured_android_items_per_second
        );
        assert_eq!(result.combined_result, 1_229);
        assert!(result.android_result > 0);
        assert!(result.result_valid);
        assert_eq!(result.controller_range[1] + 1, result.android_range[0]);
    }

    #[test]
    fn infers_locked_bootloader_from_android_properties() {
        assert_eq!(
            infer_bootloader_lock(Some("1"), Some("green"), Some("locked")),
            Some(true)
        );
    }

    #[test]
    fn infers_unlocked_bootloader_from_android_properties() {
        assert_eq!(
            infer_bootloader_lock(Some("0"), Some("orange"), Some("unlocked")),
            Some(false)
        );
    }

    #[test]
    fn encodes_bootloader_search_query() {
        assert_eq!(
            url_encode_search("Infinix X6833B official bootloader unlock"),
            "Infinix+X6833B+official+bootloader+unlock"
        );
    }
}
