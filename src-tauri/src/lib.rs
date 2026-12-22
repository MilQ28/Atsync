use serde::{Deserialize, Serialize};
#[cfg(not(target_os = "android"))]
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[cfg(not(target_os = "android"))]
use std::{fs::File, io::Read, path::Path};
use tauri::{Emitter, Manager};

mod companion;
#[cfg(not(target_os = "android"))]
mod file_transfer;
#[cfg(not(target_os = "android"))]
mod screen_control;
#[cfg(not(target_os = "android"))]
mod storage;
#[cfg(not(target_os = "android"))]
mod terminal;
#[cfg(not(target_os = "android"))]
mod throttling_lab;
#[cfg(not(target_os = "android"))]
mod wifi_monitor;
#[cfg(target_os = "android")]
mod wifi_monitor_client;
#[cfg(not(target_os = "android"))]
use storage::AppDatabase;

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
    capabilities: Option<AndroidWorkerCapabilities>,
    first_seen_ms: Option<u64>,
    last_seen_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct AndroidWorkerCapabilities {
    protocol_version: String,
    supported_operations: Vec<String>,
    architecture: Option<String>,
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
    status: String,
    registered_at_ms: u64,
    last_seen_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct DeviceResources {
    pub(crate) device_id: String,
    pub(crate) battery_percent: Option<u32>,
    pub(crate) battery_temperature_celsius: Option<f64>,
    pub(crate) charging_source: Option<String>,
    pub(crate) battery_health: Option<String>,
    pub(crate) display_wake_state: Option<String>,
    pub(crate) cpu_load_average_1m: Option<f64>,
    pub(crate) available_memory_mb: Option<u64>,
    pub(crate) thermal_status: Option<String>,
    pub(crate) status: &'static str,
    pub(crate) message: String,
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

#[derive(Clone, Debug, PartialEq, Serialize)]
struct CompanionInstallStatus {
    installed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct CompanionApkInfo {
    package_id: String,
    version_code: Option<String>,
    version_name: Option<String>,
    file_name: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct CompanionInstallResult {
    package_id: String,
    launched: bool,
    launch_error: Option<String>,
}

#[cfg(not(target_os = "android"))]
const ATSYNC_ANDROID_PACKAGE: &str = "com.atsync.desktop";
#[cfg(not(target_os = "android"))]
const MAX_COMPANION_APK_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
struct TaskSubmission {
    operation: String,
    input: u64,
    mode: String,
    device_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct TaskSnapshot {
    task_id: String,
    operation: String,
    input: u64,
    mode: String,
    device_ids: Vec<String>,
    status: String,
    progress_percent: u8,
    progress_stage: Option<String>,
    result: Option<String>,
    error: Option<String>,
    created_at_ms: u64,
    updated_at_ms: u64,
    retry_of: Option<String>,
}

#[derive(Default)]
struct TaskRuntime {
    cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl TaskRuntime {
    fn begin(&self, task_id: &str) -> Result<Arc<AtomicBool>, String> {
        let mut cancellations = self
            .cancellations
            .lock()
            .map_err(|_| "Task runtime lock is unavailable.".to_string())?;
        if cancellations.contains_key(task_id) {
            return Err("Task is already running.".to_string());
        }
        let cancellation = Arc::new(AtomicBool::new(false));
        cancellations.insert(task_id.to_string(), Arc::clone(&cancellation));
        Ok(cancellation)
    }

    fn cancel(&self, task_id: &str) -> Result<(), String> {
        let cancellations = self
            .cancellations
            .lock()
            .map_err(|_| "Task runtime lock is unavailable.".to_string())?;
        let cancellation = cancellations
            .get(task_id)
            .ok_or_else(|| "No active local task has that identifier.".to_string())?;
        cancellation.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn finish(&self, task_id: &str) -> Result<(), String> {
        let mut cancellations = self
            .cancellations
            .lock()
            .map_err(|_| "Task runtime lock is unavailable.".to_string())?;
        cancellations.remove(task_id);
        Ok(())
    }
}

#[derive(Default)]
struct ComputeTaskRegistry {
    tasks: Mutex<HashMap<String, ComputeTaskControl>>,
}

struct ComputeTaskControl {
    operation: DistributedOperation,
    cancellation: Arc<AtomicBool>,
}

impl ComputeTaskRegistry {
    fn register(
        &self,
        task_id: &str,
        operation: DistributedOperation,
    ) -> Result<Arc<AtomicBool>, String> {
        if task_id.len() < 16
            || task_id.len() > 64
            || !task_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err("Invalid distributed task identifier.".to_string());
        }

        let mut tasks = self
            .tasks
            .lock()
            .map_err(|_| "Compute task registry lock is unavailable.".to_string())?;
        if tasks.contains_key(task_id) {
            return Err("Distributed task identifier is already active.".to_string());
        }
        if !tasks.is_empty() {
            return Err("Another distributed task is already active.".to_string());
        }
        let cancellation = Arc::new(AtomicBool::new(false));
        tasks.insert(
            task_id.to_string(),
            ComputeTaskControl {
                operation,
                cancellation: Arc::clone(&cancellation),
            },
        );
        Ok(cancellation)
    }

    fn cancel(&self, task_id: &str) -> Result<(), String> {
        let tasks = self
            .tasks
            .lock()
            .map_err(|_| "Compute task registry lock is unavailable.".to_string())?;
        let task = tasks
            .get(task_id)
            .ok_or_else(|| "No active distributed task has that identifier.".to_string())?;
        task.cancellation.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn cancellation(
        &self,
        task_id: &str,
        operation: DistributedOperation,
    ) -> Result<Arc<AtomicBool>, String> {
        let tasks = self
            .tasks
            .lock()
            .map_err(|_| "Compute task registry lock is unavailable.".to_string())?;
        let task = tasks
            .get(task_id)
            .ok_or_else(|| "Distributed task was not prepared.".to_string())?;
        if task.operation != operation {
            return Err("Distributed task operation does not match its preparation.".to_string());
        }
        Ok(Arc::clone(&task.cancellation))
    }

    fn finish(&self, task_id: &str) -> Result<(), String> {
        let mut tasks = self
            .tasks
            .lock()
            .map_err(|_| "Compute task registry lock is unavailable.".to_string())?;
        tasks.remove(task_id);
        Ok(())
    }
}

#[derive(Debug, PartialEq, Serialize)]
struct DistributedTaskResult {
    operation: &'static str,
    limit: u64,
    controller_result: u64,
    android_result: u64,
    combined_result: u64,
    controller_range: [u64; 2],
    controller_duration_ms: u64,
    android_contributions: Vec<AndroidContribution>,
    total_duration_ms: u64,
    local_baseline_duration_ms: u64,
    measured_controller_items_per_second: f64,
    result_valid: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct DistributedTaskProgress {
    task_id: String,
    stage: String,
    message: String,
    percent: u8,
}

#[derive(Debug, PartialEq, Serialize)]
struct AndroidContribution {
    device_id: String,
    range: [u64; 2],
    result: u64,
    duration_ms: u64,
    measured_items_per_second: f64,
}

const MAX_ANDROID_WORKERS_PER_TASK: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum DistributedOperation {
    PrimeCount,
    SumSquares,
}

impl DistributedOperation {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "prime-count" => Ok(Self::PrimeCount),
            "sum-squares" => Ok(Self::SumSquares),
            _ => Err("Unsupported distributed operation.".to_string()),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::PrimeCount => "prime-count",
            Self::SumSquares => "sum-squares",
        }
    }
}

const ANDROID_COMPUTE_WORKER: &str = r#"
count_primes() {
  awk -v lo="$1" -v hi="$2" 'BEGIN {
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
}
sum_squares() {
  awk -v lo="$1" -v hi="$2" 'BEGIN {
    total=0
    for (n=lo; n<=hi; n++) total+=n*n
    printf "%.0f\n", total
  }'
}
if [ "$1" = "capabilities" ]; then
  command -v awk >/dev/null 2>&1 || exit 11
  prime_probe="$(count_primes 2 3)" || exit 12
  [ "$prime_probe" = "2" ] || exit 13
  squares_probe="$(sum_squares 2 3)" || exit 14
  [ "$squares_probe" = "13" ] || exit 15
  abi="$(getprop ro.product.cpu.abi 2>/dev/null || true)"
  printf 'ATSYNC_WORKER\t1.0\tprime-count,sum-squares\t%s\n' "$abi"
  exit 0
fi
operation="$1"
lo="$2"
hi="$3"
case "$operation" in
  prime-count) count_primes "$lo" "$hi" ;;
  sum-squares) sum_squares "$lo" "$hi" ;;
  *) exit 16 ;;
esac
"#;

#[cfg(test)]
fn sum_squares_range_with_cancellation(
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
) -> Result<u64, String> {
    sum_squares_range_with_progress(start, end, cancellation, |_| Ok(()))
}

fn sum_squares_range_with_progress<F>(
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
    mut report_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64) -> Result<(), String>,
{
    if end < start {
        return Ok(0);
    }

    let total_items = end - start + 1;
    let report_interval = (total_items / 100).max(1);
    let mut total = 0_u64;
    let mut completed_items = 0_u64;
    for value in start..=end {
        if cancellation.load(Ordering::Relaxed) {
            return Err("Task cancelled by user.".to_string());
        }
        let square = value
            .checked_mul(value)
            .ok_or_else(|| "Sum-of-squares result overflowed.".to_string())?;
        total = total
            .checked_add(square)
            .ok_or_else(|| "Sum-of-squares result overflowed.".to_string())?;
        completed_items += 1;
        if completed_items.is_multiple_of(report_interval) || completed_items == total_items {
            report_progress(completed_items)?;
        }
    }
    Ok(total)
}

fn distributed_range_with_cancellation(
    operation: DistributedOperation,
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
) -> Result<u64, String> {
    distributed_range_with_progress(operation, start, end, cancellation, |_| Ok(()))
}

fn distributed_range_with_progress<F>(
    operation: DistributedOperation,
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
    report_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64) -> Result<(), String>,
{
    match operation {
        DistributedOperation::PrimeCount => {
            prime_count_range_with_progress(start, end, cancellation, report_progress)
        }
        DistributedOperation::SumSquares => {
            sum_squares_range_with_progress(start, end, cancellation, report_progress)
        }
    }
}

#[cfg(test)]
fn prime_count_range_with_cancellation(
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
) -> Result<u64, String> {
    prime_count_range_with_progress(start, end, cancellation, |_| Ok(()))
}

fn prime_count_range_with_progress<F>(
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
    mut report_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64) -> Result<(), String>,
{
    if end < start {
        return Ok(0);
    }

    let total_items = end - start + 1;
    let report_interval = (total_items / 100).max(1);
    let mut prime_count = 0;
    let mut completed_items = 0_u64;
    for candidate in start..=end {
        if cancellation.load(Ordering::Relaxed) {
            return Err("Task cancelled by user.".to_string());
        }
        if candidate >= 2 {
            let mut divisor = 2_u64;
            let mut is_prime = true;
            while divisor <= candidate / divisor {
                if candidate % divisor == 0 {
                    is_prime = false;
                    break;
                }
                divisor += 1;
            }
            if is_prime {
                prime_count += 1;
            }
        }
        completed_items += 1;
        if completed_items.is_multiple_of(report_interval) || completed_items == total_items {
            report_progress(completed_items)?;
        }
    }
    Ok(prime_count)
}

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
fn sum_squares(limit: u64) -> Result<u64, String> {
    if limit > 1_000_000 {
        return Err("sum-squares input must be at most 1000000".to_string());
    }

    (1..=limit).try_fold(0_u64, |total, value| {
        let square = value
            .checked_mul(value)
            .ok_or_else(|| "sum-squares result overflowed".to_string())?;
        total
            .checked_add(square)
            .ok_or_else(|| "sum-squares result overflowed".to_string())
    })
}

fn progress_percent(completed: u64, total: u64) -> u8 {
    if total == 0 {
        return 100;
    }
    ((u128::from(completed.min(total)) * 100) / u128::from(total)) as u8
}

fn compute_local_task<F>(
    task: &TaskSnapshot,
    cancellation: &AtomicBool,
    mut report_progress: F,
) -> Result<String, String>
where
    F: FnMut(u8) -> Result<(), String>,
{
    if cancellation.load(Ordering::Relaxed) {
        return Err("Task cancelled by user.".to_string());
    }
    report_progress(0)?;

    let result = match task.operation.as_str() {
        "fibonacci" => {
            if task.input > 93 {
                return Err("fibonacci input must be at most 93".to_string());
            }
            let mut previous = 0_u64;
            let mut current = 1_u64;
            for index in 0..task.input {
                if cancellation.load(Ordering::Relaxed) {
                    return Err("Task cancelled by user.".to_string());
                }
                let next = previous
                    .checked_add(current)
                    .ok_or_else(|| "fibonacci result overflowed".to_string())?;
                previous = current;
                current = next;
                report_progress(progress_percent(index + 1, task.input))?;
            }
            previous
        }
        "prime-count" => {
            if task.input > 1_000_000 {
                return Err("prime-count input must be at most 1000000".to_string());
            }
            prime_count_range_with_progress(2, task.input, cancellation, |completed| {
                report_progress(progress_percent(completed, task.input.saturating_sub(1)))
            })?
        }
        "sum-squares" => {
            if task.input > 1_000_000 {
                return Err("sum-squares input must be at most 1000000".to_string());
            }
            sum_squares_range_with_progress(1, task.input, cancellation, |completed| {
                report_progress(progress_percent(completed, task.input))
            })?
        }
        _ => return Err("unsupported task operation".to_string()),
    };

    if cancellation.load(Ordering::Relaxed) {
        return Err("Task cancelled by user.".to_string());
    }
    report_progress(100)?;
    Ok(result.to_string())
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().try_into().unwrap_or(u64::MAX)
        })
}

static NEXT_TASK_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn next_task_id() -> String {
    let sequence = NEXT_TASK_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("task-{}-{}-{sequence}", unix_time_ms(), std::process::id())
}

fn create_task_snapshot(submission: TaskSubmission) -> Result<TaskSnapshot, String> {
    if !matches!(
        submission.operation.as_str(),
        "fibonacci" | "prime-count" | "sum-squares"
    ) {
        return Err("unsupported task operation".to_string());
    }
    if !matches!(submission.mode.as_str(), "local" | "distributed") {
        return Err("unsupported task execution mode".to_string());
    }
    match (submission.mode.as_str(), submission.operation.as_str()) {
        ("local", "fibonacci") if submission.input <= 93 => {}
        ("local", "fibonacci") => {
            return Err("fibonacci input must be at most 93".to_string());
        }
        ("local", "prime-count" | "sum-squares") if submission.input <= 1_000_000 => {}
        ("local", "prime-count") => {
            return Err("prime-count input must be at most 1000000".to_string());
        }
        ("local", "sum-squares") => {
            return Err("sum-squares input must be at most 1000000".to_string());
        }
        ("distributed", "prime-count" | "sum-squares")
            if (100..=100_000).contains(&submission.input) => {}
        ("distributed", _) => {
            return Err("Distributed tasks require an input from 100 to 100000.".to_string());
        }
        _ => return Err("Fibonacci is available only in controller mode.".to_string()),
    }

    let device_ids = if submission.mode == "distributed" {
        let normalized = normalize_device_ids(submission.device_ids)?;
        if normalized.is_empty() {
            return Err("Select at least one Android worker.".to_string());
        }
        normalized
    } else {
        if !submission.device_ids.is_empty() {
            return Err("Local tasks cannot include Android workers.".to_string());
        }
        Vec::new()
    };

    let now = unix_time_ms();
    Ok(TaskSnapshot {
        task_id: next_task_id(),
        operation: submission.operation,
        input: submission.input,
        mode: submission.mode,
        device_ids,
        status: "queued".to_string(),
        progress_percent: 0,
        progress_stage: Some("queued".to_string()),
        result: None,
        error: None,
        created_at_ms: now,
        updated_at_ms: now,
        retry_of: None,
    })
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
                capabilities: None,
                first_seen_ms: None,
                last_seen_ms: None,
            })
        })
        .collect()
}

pub(crate) fn adb_connected_devices() -> Result<Vec<AndroidDevice>, String> {
    let output = Command::new("adb")
        .args(["devices", "-l"])
        .output()
        .map_err(|error| format!("Android Debug Bridge is unavailable: {error}"))?;
    if !output.status.success() {
        return Err("Android Debug Bridge could not list devices.".to_string());
    }
    Ok(parse_devices(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_android_worker_capabilities(output: &str) -> Result<AndroidWorkerCapabilities, String> {
    let lines: Vec<&str> = output.lines().collect();
    let fields: Vec<&str> = lines
        .first()
        .ok_or_else(|| "Android worker returned an empty capability handshake.".to_string())?
        .split('\t')
        .collect();
    if lines.len() != 1
        || fields.len() != 4
        || fields[0] != "ATSYNC_WORKER"
        || !is_capability_token(fields[1], 16)
        || fields[2].is_empty()
        || fields[2]
            .split(',')
            .any(|operation| !is_capability_token(operation, 48))
        || (!fields[3].is_empty() && !is_capability_token(fields[3], 64))
    {
        return Err("Android worker returned a malformed capability handshake.".to_string());
    }

    let supported_operations: Vec<String> = fields[2]
        .split(',')
        .map(str::to_string)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut supported_operations = supported_operations;
    supported_operations.sort();

    Ok(AndroidWorkerCapabilities {
        protocol_version: fields[1].to_string(),
        supported_operations,
        architecture: (!fields[3].is_empty()).then(|| fields[3].to_string()),
    })
}

fn is_capability_token(value: &str, max_length: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn supports_distributed_operation(
    capabilities: &AndroidWorkerCapabilities,
    operation: DistributedOperation,
) -> bool {
    capabilities.protocol_version == "1.0"
        && capabilities
            .supported_operations
            .iter()
            .any(|supported| supported == operation.as_str())
}

fn supports_any_distributed_operation(capabilities: &AndroidWorkerCapabilities) -> bool {
    [
        DistributedOperation::PrimeCount,
        DistributedOperation::SumSquares,
    ]
    .into_iter()
    .any(|operation| supports_distributed_operation(capabilities, operation))
}

fn probe_android_worker(device_id: &str) -> Result<AndroidWorkerCapabilities, String> {
    let (output, _) = run_android_worker_script(
        device_id,
        &[String::from("capabilities")],
        Duration::from_secs(3),
    )?;
    parse_android_worker_capabilities(&output)
}

pub(crate) fn validate_device_id(device_id: &str) -> Result<(), String> {
    if device_id.is_empty()
        || !device_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-[]%@".contains(&byte))
    {
        return Err("Invalid Android device identifier.".to_string());
    }
    Ok(())
}

fn run_android_operation_range_with_cancellation(
    device_id: &str,
    operation: DistributedOperation,
    start: u64,
    end: u64,
    timeout: Duration,
    cancellation: Option<&AtomicBool>,
) -> Result<(u64, u64), String> {
    if end < start || end > 100_000 {
        return Err("Android worker range is outside the supported bounds.".to_string());
    }

    let arguments = [
        operation.as_str().to_string(),
        start.to_string(),
        end.to_string(),
    ];
    let (output, duration_ms) =
        run_android_worker_script_with_cancellation(device_id, &arguments, timeout, cancellation)?;
    let result = output
        .parse::<u64>()
        .map_err(|_| "Android worker returned an invalid result.".to_string())?;
    Ok((result, duration_ms))
}

fn run_android_worker_script(
    device_id: &str,
    arguments: &[String],
    timeout: Duration,
) -> Result<(String, u64), String> {
    run_android_worker_script_with_cancellation(device_id, arguments, timeout, None)
}

fn run_android_worker_script_with_cancellation(
    device_id: &str,
    arguments: &[String],
    timeout: Duration,
    cancellation: Option<&AtomicBool>,
) -> Result<(String, u64), String> {
    if cancellation.is_some_and(|token| token.load(Ordering::Relaxed)) {
        return Err("Task cancelled by user.".to_string());
    }
    validate_device_id(device_id)?;
    if arguments.is_empty()
        || arguments.iter().any(|argument| {
            argument.is_empty()
                || !argument
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
    {
        return Err("Invalid Android worker argument.".to_string());
    }

    let started = Instant::now();
    let mut command = Command::new("adb");
    command
        .args(["-s", device_id, "shell", "-T", "sh", "-s"])
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start Android worker: {error}"))?;

    if cancellation.is_some_and(|token| token.load(Ordering::Relaxed)) {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Task cancelled by user.".to_string());
    }

    if let Some(mut stdin) = child.stdin.take()
        && let Err(error) = stdin.write_all(ANDROID_COMPUTE_WORKER.as_bytes())
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Could not send bounded worker program: {error}"));
    }

    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if cancellation.is_some_and(|token| token.load(Ordering::Relaxed)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Task cancelled by user.".to_string());
            }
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

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((stdout, started.elapsed().as_millis() as u64))
}

fn measured_items_per_second(items: u64, elapsed: Duration) -> f64 {
    items as f64 / elapsed.as_secs_f64().max(0.000_001)
}

fn schedule_ranges(start: u64, limit: u64, rates: &[f64]) -> Result<Vec<[u64; 2]>, String> {
    if !(100..=100_000).contains(&limit)
        || start == 0
        || start > limit
        || rates.len() < 2
        || rates.len() > MAX_ANDROID_WORKERS_PER_TASK + 1
        || rates.iter().any(|rate| !rate.is_finite() || *rate <= 0.0)
    {
        return Err("Invalid workload or measured worker performance.".to_string());
    }

    let total_items = limit - start + 1;
    if rates.len() as u64 > total_items {
        return Err("There are more workers than items to schedule.".to_string());
    }

    let fastest_rate = rates.iter().copied().fold(0.0_f64, f64::max);
    let weights: Vec<u64> = rates
        .iter()
        .map(|rate| ((rate / fastest_rate) * 1_000_000_000.0).round() as u64)
        .map(|weight| weight.max(1))
        .collect();
    let total_weight: u64 = weights.iter().sum();
    let remaining_items = total_items - rates.len() as u64;
    let quotas: Vec<(u64, u64)> = weights
        .iter()
        .map(|weight| {
            let numerator = remaining_items * weight;
            (numerator / total_weight, numerator % total_weight)
        })
        .collect();
    let mut item_counts: Vec<u64> = quotas
        .iter()
        .map(|(whole_items, _)| 1 + *whole_items)
        .collect();
    let assigned_items: u64 = item_counts.iter().sum();
    let remainder = (total_items - assigned_items) as usize;
    let mut priority: Vec<usize> = (0..rates.len()).collect();
    priority.sort_by(|left, right| {
        quotas[*right]
            .1
            .cmp(&quotas[*left].1)
            .then_with(|| left.cmp(right))
    });
    for index in priority.into_iter().take(remainder) {
        item_counts[index] += 1;
    }

    let mut next = start;
    Ok(item_counts
        .into_iter()
        .map(|count| {
            let range = [next, next + count - 1];
            next = range[1] + 1;
            range
        })
        .collect())
}

fn normalize_device_ids(device_ids: Vec<String>) -> Result<Vec<String>, String> {
    if device_ids.is_empty() || device_ids.len() > MAX_ANDROID_WORKERS_PER_TASK {
        return Err(format!(
            "Select between 1 and {MAX_ANDROID_WORKERS_PER_TASK} Android workers."
        ));
    }

    let device_ids: Vec<String> = device_ids
        .into_iter()
        .map(|device_id| device_id.trim().to_string())
        .collect();
    let mut unique_device_ids = HashSet::with_capacity(device_ids.len());
    for device_id in &device_ids {
        validate_device_id(device_id)?;
        if !unique_device_ids.insert(device_id.as_str()) {
            return Err("The same Android worker was selected more than once.".to_string());
        }
    }
    Ok(device_ids)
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

fn parse_battery_temperature_celsius(output: &str) -> Option<f64> {
    let tenths_celsius = output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "temperature")
            .then(|| value.trim().parse::<u32>().ok())
            .flatten()
    })?;
    (tenths_celsius <= 1000).then_some(f64::from(tenths_celsius) / 10.0)
}

fn parse_battery_charging_source(output: &str) -> Option<&'static str> {
    for (field, source) in [
        ("AC powered", "AC"),
        ("USB powered", "USB"),
        ("Wireless powered", "Wireless"),
        ("Dock powered", "Dock"),
    ] {
        if output.lines().any(|line| {
            line.split_once(':')
                .is_some_and(|(key, value)| key.trim() == field && value.trim() == "true")
        }) {
            return Some(source);
        }
    }

    let has_powered_state = output.lines().any(|line| {
        [
            "AC powered",
            "USB powered",
            "Wireless powered",
            "Dock powered",
        ]
        .iter()
        .any(|field| {
            line.split_once(':')
                .is_some_and(|(key, value)| key.trim() == *field && value.trim() == "false")
        })
    });
    if has_powered_state {
        return Some("Not charging");
    }

    output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() != "status" {
            return None;
        }
        match value.trim().parse::<u32>().ok()? {
            2 => Some("Charging"),
            3 => Some("Discharging"),
            4 => Some("Not charging"),
            5 => Some("Full"),
            _ => None,
        }
    })
}

fn parse_battery_health(output: &str) -> Option<&'static str> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() != "health" {
            return None;
        }
        match value.trim().parse::<u32>().ok()? {
            1 => Some("Unknown"),
            2 => Some("Good"),
            3 => Some("Overheat"),
            4 => Some("Dead"),
            5 => Some("Over voltage"),
            6 => Some("Failure"),
            7 => Some("Cold"),
            _ => None,
        }
    })
}

fn parse_display_wake_state(output: &str) -> Option<&'static str> {
    output.lines().find_map(|line| {
        let (_, value) = line.split_once("mWakefulness=")?;
        match value.trim() {
            "Awake" => Some("Awake"),
            "Asleep" => Some("Asleep"),
            _ => None,
        }
    })
}

fn parse_cpu_load_average(output: &str) -> Option<f64> {
    let load = output
        .lines()
        .next()?
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()?;
    (load.is_finite() && load >= 0.0).then_some(load)
}

fn parse_available_memory_mb(output: &str) -> Option<u64> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() != "MemAvailable" {
            return None;
        }
        let mut fields = value.split_whitespace();
        let kilobytes = fields.next()?.parse::<u64>().ok()?;
        (fields.next()? == "kB").then_some(kilobytes / 1024)
    })
}

fn parse_thermal_status(output: &str) -> Option<&'static str> {
    output.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !key.trim().eq_ignore_ascii_case("Current thermal status")
            && !key.trim().eq_ignore_ascii_case("Thermal Status")
        {
            return None;
        }
        match value.trim().parse::<u32>().ok()? {
            0 => Some("Normal"),
            1 => Some("Light"),
            2 => Some("Moderate"),
            3 => Some("Severe"),
            4 => Some("Critical"),
            5 => Some("Emergency"),
            6 => Some("Shutdown"),
            _ => None,
        }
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

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn get_controller_status(
    database: tauri::State<'_, AppDatabase>,
) -> Result<ControllerStatus, String> {
    let database = database.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut status = get_controller_status_blocking();
        status.devices = database.record_devices(status.devices, unix_time_ms())?;
        Ok(status)
    })
    .await
    .map_err(|_| "Device discovery worker stopped unexpectedly.".to_string())?
}

#[cfg(target_os = "android")]
#[tauri::command]
async fn get_controller_status() -> ControllerStatus {
    tauri::async_runtime::spawn_blocking(get_controller_status_blocking)
        .await
        .unwrap_or_else(|_| ControllerStatus {
            controller_ready: true,
            adb_available: false,
            connected_devices: 0,
            state: "error",
            message: "Device discovery worker stopped unexpectedly.".to_string(),
            devices: Vec::new(),
        })
}

fn get_controller_status_blocking() -> ControllerStatus {
    match Command::new("adb").args(["devices", "-l"]).output() {
        Ok(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut devices = parse_devices(&stdout);
            for device in &mut devices {
                if device.authorized {
                    match probe_android_worker(&device.id) {
                        Ok(capabilities) => {
                            device.compute_supported =
                                supports_any_distributed_operation(&capabilities);
                            device.compute_message = if device.compute_supported {
                                "Compatible worker protocol and operation detected.".to_string()
                            } else if capabilities.protocol_version != "1.0" {
                                format!(
                                    "Unsupported worker protocol {}.",
                                    capabilities.protocol_version
                                )
                            } else {
                                "Worker does not advertise a supported operation.".to_string()
                            };
                            device.capabilities = Some(capabilities);
                        }
                        Err(_) => {
                            device.compute_message =
                                "Worker capability handshake failed; check ADB authorization and shell support."
                                    .to_string();
                        }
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

fn create_worker_snapshot(registration: WorkerRegistration) -> Result<WorkerSnapshot, String> {
    let worker_id = registration.worker_id.trim();
    let device_id = registration.device_id.trim();
    if worker_id.is_empty() {
        return Err("worker_id is required".to_string());
    }
    if device_id.is_empty() {
        return Err("device_id is required".to_string());
    }
    if registration.protocol_version != "1.0" {
        return Err("unsupported worker protocol version".to_string());
    }

    let now = unix_time_ms();
    Ok(WorkerSnapshot {
        worker_id: worker_id.to_string(),
        device_id: device_id.to_string(),
        protocol_version: registration.protocol_version,
        status: "online".to_string(),
        registered_at_ms: now,
        last_seen_at_ms: now,
    })
}

#[tauri::command]
async fn get_device_resources(device_id: String) -> DeviceResources {
    let device_id_on_failure = device_id.clone();
    tauri::async_runtime::spawn_blocking(move || get_device_resources_blocking(device_id))
        .await
        .unwrap_or_else(|_| DeviceResources {
            device_id: device_id_on_failure,
            battery_percent: None,
            cpu_load_average_1m: None,
            available_memory_mb: None,
            thermal_status: None,
            battery_temperature_celsius: None,
            charging_source: None,
            battery_health: None,
            display_wake_state: None,
            status: "error",
            message: "Device resource worker stopped unexpectedly.".to_string(),
        })
}

fn get_device_resources_blocking(device_id: String) -> DeviceResources {
    if validate_device_id(device_id.trim()).is_err() {
        return DeviceResources {
            device_id,
            battery_percent: None,
            cpu_load_average_1m: None,
            available_memory_mb: None,
            thermal_status: None,
            battery_temperature_celsius: None,
            charging_source: None,
            battery_health: None,
            display_wake_state: None,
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
                cpu_load_average_1m: None,
                available_memory_mb: None,
                thermal_status: None,
                battery_temperature_celsius: None,
                charging_source: None,
                battery_health: None,
                display_wake_state: None,
                status: "error",
                message: error,
            };
        }
    };
    if !authorized {
        return DeviceResources {
            device_id,
            battery_percent: None,
            cpu_load_average_1m: None,
            available_memory_mb: None,
            thermal_status: None,
            battery_temperature_celsius: None,
            charging_source: None,
            battery_health: None,
            display_wake_state: None,
            status: "error",
            message: "The selected Android device is not currently authorized.".to_string(),
        };
    }

    match Command::new("adb")
        .args([
            "-s",
            device_id.trim(),
            "shell",
            "cat /proc/loadavg 2>/dev/null; grep '^MemAvailable:' /proc/meminfo 2>/dev/null; dumpsys battery 2>/dev/null; dumpsys thermalservice 2>/dev/null | grep -i 'thermal status'; dumpsys power 2>/dev/null | grep 'mWakefulness='; true",
        ])
        .output()
    {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            DeviceResources {
                device_id: device_id.trim().to_string(),
                battery_percent: parse_battery(&text),
                battery_temperature_celsius: parse_battery_temperature_celsius(&text),
                charging_source: parse_battery_charging_source(&text).map(str::to_string),
                battery_health: parse_battery_health(&text).map(str::to_string),
                display_wake_state: parse_display_wake_state(&text).map(str::to_string),
                cpu_load_average_1m: parse_cpu_load_average(&text),
                available_memory_mb: parse_available_memory_mb(&text),
                thermal_status: parse_thermal_status(&text).map(str::to_string),
                status: "available",
                message: "Android device snapshot; unavailable metrics remain unknown.".to_string(),
            }
        }

        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            DeviceResources {
                device_id,
                battery_percent: None,
                cpu_load_average_1m: None,
                available_memory_mb: None,
                thermal_status: None,
                battery_temperature_celsius: None,
                charging_source: None,
                battery_health: None,
                display_wake_state: None,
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
            cpu_load_average_1m: None,
            available_memory_mb: None,
            thermal_status: None,
            battery_temperature_celsius: None,
            charging_source: None,
            battery_health: None,
            display_wake_state: None,
            status: "error",
            message: format!("ADB is unavailable: {error}"),
        },
    }
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn execute_distributed_task(
    app: tauri::AppHandle,
    database: tauri::State<'_, AppDatabase>,
    registry: tauri::State<'_, ComputeTaskRegistry>,
    task_id: String,
    device_ids: Vec<String>,
    limit: u64,
    operation: String,
) -> Result<DistributedTaskResult, String> {
    let operation = DistributedOperation::parse(&operation)?;
    let task_id = task_id.trim().to_string();
    let database = database.inner().clone();
    let task = database
        .task(&task_id)?
        .ok_or_else(|| "Task is not registered.".to_string())?;
    if task.mode != "distributed"
        || task.operation != operation.as_str()
        || task.input != limit
        || task.device_ids != normalize_device_ids(device_ids.clone())?
    {
        return Err("Distributed task details do not match its saved history.".to_string());
    }
    let task_cancellation = registry.cancellation(&task_id, operation)?;
    let task_id_for_worker = task_id.clone();
    let app_for_worker = app.clone();
    let database_for_worker = database.clone();
    let execution = tauri::async_runtime::spawn_blocking(move || {
        let report_progress = |percent: u8, stage: &str, message: &str| {
            emit_task_progress(
                &app_for_worker,
                &database_for_worker,
                &task_id_for_worker,
                percent,
                stage,
                message,
            )
        };
        execute_distributed_task_blocking(
            device_ids,
            limit,
            operation,
            task_cancellation,
            report_progress,
        )
    })
    .await;
    let cleanup = registry.finish(&task_id);
    let result = execution
        .map_err(|_| "Distributed compute worker stopped unexpectedly.".to_string())
        .and_then(|result| result);
    cleanup?;
    match result {
        Ok(result) => {
            let mut task = database
                .task(&task_id)?
                .ok_or_else(|| "Task disappeared from history.".to_string())?;
            task.status = if result.result_valid {
                "completed".to_string()
            } else {
                "failed".to_string()
            };
            task.progress_percent = if result.result_valid { 100 } else { 95 };
            task.progress_stage = Some(if result.result_valid {
                "completed".to_string()
            } else {
                "validation_failed".to_string()
            });
            task.result = Some(result.combined_result.to_string());
            task.error = (!result.result_valid).then(|| {
                "Worker results did not match the controller's validation result.".to_string()
            });
            task.updated_at_ms = unix_time_ms();
            database.update_task(&task)?;
            emit_task_state(
                &app,
                &task,
                if result.result_valid {
                    "Distributed task completed."
                } else {
                    "Distributed result validation failed."
                },
            )?;
            Ok(result)
        }
        Err(error) => {
            let cancelled = error == "Task cancelled by user.";
            let mut task = database
                .task(&task_id)?
                .ok_or_else(|| "Task disappeared from history.".to_string())?;
            task.status = if cancelled {
                "cancelled".to_string()
            } else {
                "failed".to_string()
            };
            task.progress_stage = Some(if cancelled {
                "cancelled".to_string()
            } else {
                "failed".to_string()
            });
            task.error = if cancelled { None } else { Some(error.clone()) };
            task.updated_at_ms = unix_time_ms();
            database.update_task(&task)?;
            emit_task_state(
                &app,
                &task,
                if cancelled {
                    "Distributed task cancelled."
                } else {
                    "Distributed task failed."
                },
            )?;
            Err(error)
        }
    }
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn prepare_distributed_task(
    registry: tauri::State<'_, ComputeTaskRegistry>,
    database: tauri::State<'_, AppDatabase>,
    task_id: String,
    operation: String,
) -> Result<(), String> {
    let operation = DistributedOperation::parse(&operation)?;
    let task_id = task_id.trim().to_string();
    let database = database.inner();
    let task = database
        .task(&task_id)?
        .ok_or_else(|| "Task is not registered.".to_string())?;
    if task.mode != "distributed" || task.operation != operation.as_str() {
        return Err("Only a matching distributed task can be prepared.".to_string());
    }
    registry.register(&task_id, operation)?;
    let mut task = task;
    task.status = "running".to_string();
    task.progress_stage = Some("checking_devices".to_string());
    task.updated_at_ms = unix_time_ms();
    if let Err(error) = database.update_task(&task) {
        let _ = registry.finish(&task_id);
        return Err(error);
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn cancel_distributed_task(
    registry: tauri::State<'_, ComputeTaskRegistry>,
    task_id: String,
) -> Result<(), String> {
    registry.cancel(task_id.trim())
}

#[cfg(not(target_os = "android"))]
fn emit_task_progress(
    app: &tauri::AppHandle,
    database: &AppDatabase,
    task_id: &str,
    percent: u8,
    stage: &str,
    message: &str,
) -> Result<(), String> {
    let task = database.update_task_progress(task_id, percent, stage, unix_time_ms())?;
    emit_task_state(app, &task, message)
}

fn emit_task_state(
    app: &tauri::AppHandle,
    task: &TaskSnapshot,
    message: &str,
) -> Result<(), String> {
    app.emit(
        "distributed-task-progress",
        DistributedTaskProgress {
            task_id: task.task_id.clone(),
            stage: task.progress_stage.clone().unwrap_or_default(),
            message: message.to_string(),
            percent: task.progress_percent,
        },
    )
    .map_err(|_| "Could not report distributed task progress.".to_string())
}

fn execute_distributed_task_blocking<F>(
    device_ids: Vec<String>,
    limit: u64,
    operation: DistributedOperation,
    cancellation: Arc<AtomicBool>,
    mut report_progress: F,
) -> Result<DistributedTaskResult, String>
where
    F: FnMut(u8, &str, &str) -> Result<(), String>,
{
    let total_started = Instant::now();
    if cancellation.load(Ordering::Relaxed) {
        return Err("Task cancelled by user.".to_string());
    }
    if !(100..=100_000).contains(&limit) {
        return Err("Distributed workload limit must be between 100 and 100000.".to_string());
    }
    let device_ids = normalize_device_ids(device_ids)?;
    let start = match operation {
        DistributedOperation::PrimeCount => 2,
        DistributedOperation::SumSquares => 1,
    };

    report_progress(
        0,
        "checking_devices",
        "Checking worker authorization and compatibility.",
    )?;
    let connected_devices = adb_connected_devices()?;
    for device_id in &device_ids {
        if cancellation.load(Ordering::Relaxed) {
            return Err("Task cancelled by user.".to_string());
        }
        if !connected_devices
            .iter()
            .any(|device| device.id == *device_id && device.authorized)
        {
            return Err("A selected Android device is not currently authorized.".to_string());
        }
        let capabilities = probe_android_worker(device_id)?;
        if !supports_distributed_operation(&capabilities, operation) {
            return Err(format!(
                "Android worker does not support {}.",
                operation.as_str()
            ));
        }
    }
    report_progress(
        5,
        "checking_devices",
        "All selected workers are authorized and compatible.",
    )?;

    let benchmark_end = limit.min(5_000);
    let benchmark_items = benchmark_end - start + 1;
    report_progress(
        10,
        "benchmarking",
        "Measuring controller and worker throughput.",
    )?;
    let controller_benchmark_started = Instant::now();
    std::hint::black_box(distributed_range_with_cancellation(
        operation,
        start,
        benchmark_end,
        &cancellation,
    )?);
    let controller_benchmark_duration = controller_benchmark_started.elapsed();
    let controller_rate = measured_items_per_second(benchmark_items, controller_benchmark_duration);
    let mut worker_rates = Vec::with_capacity(device_ids.len());
    for device_id in &device_ids {
        let (_, android_benchmark_ms) = run_android_operation_range_with_cancellation(
            device_id,
            operation,
            start,
            benchmark_end,
            Duration::from_secs(30),
            Some(&cancellation),
        )?;
        let android_benchmark_duration = Duration::from_millis(android_benchmark_ms.max(1));
        worker_rates.push(measured_items_per_second(
            benchmark_items,
            android_benchmark_duration,
        ));
    }
    report_progress(
        20,
        "benchmarking",
        "Worker throughput measurements are complete.",
    )?;
    report_progress(
        25,
        "partitioning",
        "Assigning non-overlapping ranges using measured throughput.",
    )?;
    let ranges = schedule_ranges(
        start,
        limit,
        &std::iter::once(controller_rate)
            .chain(worker_rates.iter().copied())
            .collect::<Vec<_>>(),
    )?;
    let controller_range = ranges[0];
    let android_ranges = &ranges[1..];

    let local_baseline_started = Instant::now();
    let baseline_result = std::hint::black_box(distributed_range_with_cancellation(
        operation,
        start,
        limit,
        &cancellation,
    )?);
    let local_baseline_duration_ms = local_baseline_started.elapsed().as_millis() as u64;
    let cancellation_flag = cancellation.as_ref();

    report_progress(
        30,
        "running",
        "Computing assigned ranges across the selected devices.",
    )?;
    let (controller_run, worker_runs) = thread::scope(|scope| {
        let total_items = limit - start + 1;
        let (progress_sender, progress_receiver) = std::sync::mpsc::channel::<u64>();
        let controller_progress_sender = progress_sender.clone();
        let controller = scope.spawn(move || {
            let started = Instant::now();
            let mut last_completed = 0;
            let result = distributed_range_with_progress(
                operation,
                controller_range[0],
                controller_range[1],
                cancellation_flag,
                |completed| {
                    let delta = completed - last_completed;
                    last_completed = completed;
                    if delta > 0 {
                        controller_progress_sender
                            .send(delta)
                            .map_err(|_| "Task progress receiver stopped.".to_string())?;
                    }
                    Ok(())
                },
            );
            (result, started.elapsed().as_millis() as u64)
        });
        let workers: Vec<_> = device_ids
            .iter()
            .zip(android_ranges)
            .map(|(device_id, range)| {
                let progress_sender = progress_sender.clone();
                let range_items = range[1] - range[0] + 1;
                scope.spawn(move || {
                    let result = run_android_operation_range_with_cancellation(
                        device_id,
                        operation,
                        range[0],
                        range[1],
                        Duration::from_secs(30),
                        Some(cancellation_flag),
                    );
                    if result.is_ok() {
                        let _ = progress_sender.send(range_items);
                    }
                    result
                })
            })
            .collect();
        drop(progress_sender);

        let mut completed_items = 0_u64;
        let mut last_percent = 30_u8;
        let mut progress_error = None;
        while let Ok(completed) = progress_receiver.recv() {
            completed_items = completed_items.saturating_add(completed).min(total_items);
            let percent =
                30 + (u16::from(progress_percent(completed_items, total_items)) * 60 / 100) as u8;
            if percent > last_percent && progress_error.is_none() {
                if let Err(error) = report_progress(
                    percent,
                    "running",
                    &format!("Computed {completed_items} of {total_items} assigned values."),
                ) {
                    cancellation.store(true, Ordering::Relaxed);
                    progress_error = Some(error);
                }
                last_percent = percent;
            }
        }

        let controller_run = controller
            .join()
            .map_err(|_| "Controller compute worker failed.".to_string())?;
        let worker_runs = workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| "Android compute worker failed.".to_string())?
            })
            .collect::<Result<Vec<_>, String>>()?;

        if let Some(error) = progress_error {
            return Err(error);
        }
        Ok::<_, String>((controller_run, worker_runs))
    })?;

    let controller_result = controller_run.0?;
    let controller_duration_ms = controller_run.1;
    let android_contributions: Vec<AndroidContribution> = device_ids
        .into_iter()
        .zip(android_ranges.iter().copied())
        .zip(worker_runs)
        .zip(worker_rates)
        .map(
            |(((device_id, range), (result, duration_ms)), measured_items_per_second)| {
                AndroidContribution {
                    device_id,
                    range,
                    result,
                    duration_ms,
                    measured_items_per_second,
                }
            },
        )
        .collect();
    let android_result: u64 = android_contributions
        .iter()
        .map(|contribution| contribution.result)
        .sum();
    let combined_result = controller_result
        .checked_add(android_result)
        .ok_or_else(|| "Combined task result overflowed.".to_string())?;
    report_progress(
        95,
        "validating",
        "Validating the combined result against a local reference.",
    )?;
    Ok(DistributedTaskResult {
        operation: operation.as_str(),
        limit,
        controller_result,
        android_result,
        combined_result,
        controller_range,
        controller_duration_ms,
        android_contributions,
        total_duration_ms: total_started.elapsed().as_millis() as u64,
        local_baseline_duration_ms,
        measured_controller_items_per_second: controller_rate,
        result_valid: combined_result == baseline_result,
    })
}

#[tauri::command]
async fn get_device_details(device_id: String) -> Result<DeviceDetails, String> {
    tauri::async_runtime::spawn_blocking(move || get_device_details_blocking(device_id))
        .await
        .map_err(|_| "Device details worker stopped unexpectedly.".to_string())?
}

fn get_device_details_blocking(device_id: String) -> Result<DeviceDetails, String> {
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

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn register_worker(
    database: tauri::State<'_, AppDatabase>,
    registration: WorkerRegistration,
) -> Result<WorkerSnapshot, String> {
    let worker = create_worker_snapshot(registration)?;
    database.register_worker(&worker)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn heartbeat_worker(
    database: tauri::State<'_, AppDatabase>,
    worker_id: String,
) -> Result<WorkerSnapshot, String> {
    database.heartbeat_worker(worker_id.trim(), unix_time_ms())
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn list_workers(database: tauri::State<'_, AppDatabase>) -> Result<Vec<WorkerSnapshot>, String> {
    database.list_workers()
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn submit_task(
    database: tauri::State<'_, AppDatabase>,
    submission: TaskSubmission,
) -> Result<TaskSnapshot, String> {
    let task = create_task_snapshot(submission)?;
    database.insert_task(&task)?;
    Ok(task)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn execute_task(
    app: tauri::AppHandle,
    database: tauri::State<'_, AppDatabase>,
    runtime: tauri::State<'_, TaskRuntime>,
    task_id: String,
) -> Result<TaskSnapshot, String> {
    let task_id = task_id.trim().to_string();
    let database = database.inner().clone();
    let task = database
        .task(&task_id)?
        .ok_or_else(|| "Task is not registered.".to_string())?;
    if task.mode != "local" || task.status != "queued" {
        return Err("Only queued local tasks can be executed here.".to_string());
    }

    let cancellation = runtime.begin(&task_id)?;
    let mut running_task = task.clone();
    running_task.status = "running".to_string();
    running_task.progress_stage = Some("computing".to_string());
    running_task.updated_at_ms = unix_time_ms();
    if let Err(error) = database.update_task(&running_task) {
        let _ = runtime.finish(&task_id);
        return Err(error);
    }
    if let Err(error) = emit_task_state(&app, &running_task, "Local task started.") {
        running_task.status = "failed".to_string();
        running_task.progress_stage = Some("failed".to_string());
        running_task.error = Some(error.clone());
        running_task.updated_at_ms = unix_time_ms();
        database.update_task(&running_task)?;
        runtime.finish(&task_id)?;
        return Err(error);
    }

    let app_for_worker = app.clone();
    let database_for_worker = database.clone();
    let task_for_worker = running_task.clone();
    let execution = tauri::async_runtime::spawn_blocking(move || {
        compute_local_task(&task_for_worker, &cancellation, |percent| {
            emit_task_progress(
                &app_for_worker,
                &database_for_worker,
                &task_for_worker.task_id,
                percent,
                "computing",
                "Computing on the controller.",
            )
        })
    })
    .await
    .map_err(|_| "Local compute worker stopped unexpectedly.".to_string());
    let cleanup = runtime.finish(&task_id);
    let result = execution.and_then(|result| result);
    cleanup?;

    let mut completed_task = database
        .task(&task_id)?
        .ok_or_else(|| "Task disappeared from history.".to_string())?;
    match result {
        Ok(value) => {
            completed_task.status = "completed".to_string();
            completed_task.progress_percent = 100;
            completed_task.progress_stage = Some("completed".to_string());
            completed_task.result = Some(value);
            completed_task.error = None;
        }
        Err(error) if error == "Task cancelled by user." => {
            completed_task.status = "cancelled".to_string();
            completed_task.progress_stage = Some("cancelled".to_string());
            completed_task.result = None;
            completed_task.error = None;
        }
        Err(error) => {
            completed_task.status = "failed".to_string();
            completed_task.progress_stage = Some("failed".to_string());
            completed_task.result = None;
            completed_task.error = Some(error);
        }
    }
    completed_task.updated_at_ms = unix_time_ms();
    database.update_task(&completed_task)?;
    let message = match completed_task.status.as_str() {
        "completed" => "Local task completed.",
        "cancelled" => "Local task cancelled.",
        _ => "Local task failed.",
    };
    emit_task_state(&app, &completed_task, message)?;
    Ok(completed_task)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn cancel_local_task(
    runtime: tauri::State<'_, TaskRuntime>,
    task_id: String,
) -> Result<(), String> {
    runtime.cancel(task_id.trim())
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn retry_task(
    database: tauri::State<'_, AppDatabase>,
    task_id: String,
) -> Result<TaskSnapshot, String> {
    database.retry_task(task_id.trim(), next_task_id(), unix_time_ms())
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn finalize_task_failure(
    app: tauri::AppHandle,
    database: tauri::State<'_, AppDatabase>,
    task_id: String,
    error: String,
) -> Result<TaskSnapshot, String> {
    let task_id = task_id.trim();
    let mut task = database
        .task(task_id)?
        .ok_or_else(|| "Task is not registered.".to_string())?;
    if matches!(task.status.as_str(), "completed" | "failed" | "cancelled") {
        return Ok(task);
    }

    let cancelled = error.contains("cancelled by user");
    task.status = if cancelled {
        "cancelled".to_string()
    } else {
        "failed".to_string()
    };
    task.progress_stage = Some(if cancelled {
        "cancelled".to_string()
    } else {
        "failed".to_string()
    });
    task.error = if cancelled { None } else { Some(error) };
    task.updated_at_ms = unix_time_ms();
    database.update_task(&task)?;
    emit_task_state(
        &app,
        &task,
        if cancelled {
            "Task cancelled."
        } else {
            "Task failed."
        },
    )?;
    Ok(task)
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn list_tasks(database: tauri::State<'_, AppDatabase>) -> Result<Vec<TaskSnapshot>, String> {
    database.list_tasks()
}

#[tauri::command]
fn is_android_runtime() -> bool {
    cfg!(target_os = "android")
}

#[tauri::command]
async fn get_companion_install_status(device_id: String) -> Result<CompanionInstallStatus, String> {
    #[cfg(target_os = "android")]
    {
        let _ = device_id;
        Err("Check companion installation from the desktop controller.".to_string())
    }

    #[cfg(not(target_os = "android"))]
    {
        let device_id = device_id.trim().to_string();
        tauri::async_runtime::spawn_blocking(move || companion_install_status_blocking(&device_id))
            .await
            .map_err(|_| "Companion status check stopped unexpectedly.".to_string())?
    }
}

#[tauri::command]
async fn inspect_companion_apk(apk_path: String) -> Result<CompanionApkInfo, String> {
    #[cfg(target_os = "android")]
    {
        let _ = apk_path;
        Err("Inspect companion APKs from the desktop controller.".to_string())
    }

    #[cfg(not(target_os = "android"))]
    {
        tauri::async_runtime::spawn_blocking(move || {
            inspect_companion_apk_blocking(Path::new(&apk_path))
        })
        .await
        .map_err(|_| "Companion APK inspection stopped unexpectedly.".to_string())?
    }
}

#[tauri::command]
async fn install_companion_apk(
    device_id: String,
    apk_path: String,
    expected_sha256: String,
    launch_after_install: bool,
) -> Result<CompanionInstallResult, String> {
    #[cfg(target_os = "android")]
    {
        let _ = (device_id, apk_path, expected_sha256, launch_after_install);
        Err("Install the companion from the desktop controller.".to_string())
    }

    #[cfg(not(target_os = "android"))]
    {
        let device_id = device_id.trim().to_string();
        tauri::async_runtime::spawn_blocking(move || {
            install_companion_apk_blocking(
                &device_id,
                Path::new(&apk_path),
                &expected_sha256,
                launch_after_install,
            )
        })
        .await
        .map_err(|_| "Companion installation stopped unexpectedly.".to_string())?
    }
}

#[cfg(not(target_os = "android"))]
fn companion_install_status_blocking(device_id: &str) -> Result<CompanionInstallStatus, String> {
    validate_device_id(device_id)?;
    ensure_authorized_adb_device(device_id)?;
    let output = Command::new("adb")
        .args([
            "-s",
            device_id,
            "shell",
            "pm",
            "path",
            ATSYNC_ANDROID_PACKAGE,
        ])
        .output()
        .map_err(|error| format!("Could not check the companion on this phone: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not check companion installation: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let installed = String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.trim().starts_with("package:"));
    Ok(CompanionInstallStatus { installed })
}

#[cfg(not(target_os = "android"))]
fn inspect_companion_apk_blocking(apk_path: &Path) -> Result<CompanionApkInfo, String> {
    let metadata = std::fs::metadata(apk_path)
        .map_err(|error| format!("Could not read the selected APK: {error}"))?;
    if !metadata.is_file() {
        return Err("Select an APK file, not a folder.".to_string());
    }
    if metadata.len() == 0 || metadata.len() > MAX_COMPANION_APK_BYTES {
        return Err("The APK must be between 1 byte and 512 MB.".to_string());
    }
    if !apk_path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("apk"))
    {
        return Err("Select a file with the .apk extension.".to_string());
    }

    let canonical_path = apk_path
        .canonicalize()
        .map_err(|error| format!("Could not resolve the selected APK path: {error}"))?;
    let axml = rusty_axml::parse_from_apk(&canonical_path)
        .map_err(|error| format!("The selected APK manifest could not be read: {error}"))?;
    let manifest = axml.root().borrow();
    if manifest.element_type() != "manifest" {
        return Err("The selected APK does not have a valid Android manifest.".to_string());
    }
    let package_id = manifest
        .get_attr("package")
        .ok_or_else(|| "The selected APK does not declare a package identifier.".to_string())?
        .to_string();
    if package_id != ATSYNC_ANDROID_PACKAGE {
        return Err(format!(
            "This APK is for {package_id}, not ATSYNC Companion ({ATSYNC_ANDROID_PACKAGE})."
        ));
    }
    let version_code = manifest.get_attr("android:versionCode").map(str::to_string);
    let version_name = manifest.get_attr("android:versionName").map(str::to_string);
    drop(manifest);

    let mut file = File::open(&canonical_path)
        .map_err(|error| format!("Could not open the selected APK: {error}"))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let bytes_read = file
            .read(&mut buffer)
            .map_err(|error| format!("Could not read the selected APK: {error}"))?;
        if bytes_read == 0 {
            break;
        }
        digest.update(&buffer[..bytes_read]);
    }
    let sha256 = format!("{:x}", digest.finalize());
    let file_name = canonical_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "The selected APK filename is not valid Unicode.".to_string())?
        .to_string();

    Ok(CompanionApkInfo {
        package_id,
        version_code,
        version_name,
        file_name,
        sha256,
    })
}

#[cfg(not(target_os = "android"))]
fn install_companion_apk_blocking(
    device_id: &str,
    apk_path: &Path,
    expected_sha256: &str,
    launch_after_install: bool,
) -> Result<CompanionInstallResult, String> {
    validate_device_id(device_id)?;
    ensure_authorized_adb_device(device_id)?;
    let apk_info = inspect_companion_apk_blocking(apk_path)?;
    if !apk_info.sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err(
            "The selected APK changed after confirmation. Review it and try again.".to_string(),
        );
    }

    let apk_path = apk_path
        .canonicalize()
        .map_err(|error| format!("Could not resolve the selected APK path: {error}"))?;
    let output = Command::new("adb")
        .args(["-s", device_id, "install", "-r"])
        .arg(&apk_path)
        .output()
        .map_err(|error| format!("Could not start the Android app installer: {error}"))?;
    if !output.status.success() {
        let details = String::from_utf8_lossy(&output.stderr);
        let details = if details.trim().is_empty() {
            String::from_utf8_lossy(&output.stdout)
        } else {
            details
        };
        return Err(format!(
            "Android rejected the install/update. The existing app was not removed. {}",
            details.trim()
        ));
    }

    let launch_error = if launch_after_install {
        let output = Command::new("adb")
            .args([
                "-s",
                device_id,
                "shell",
                "am",
                "start",
                "-a",
                "android.intent.action.MAIN",
                "-c",
                "android.intent.category.LAUNCHER",
                "-p",
                ATSYNC_ANDROID_PACKAGE,
            ])
            .output();
        match output {
            Ok(output) if output.status.success() => None,
            Ok(output) => {
                let details = String::from_utf8_lossy(&output.stderr);
                Some(format!(
                    "Installed, but Android could not open the companion: {}",
                    details.trim()
                ))
            }
            Err(error) => Some(format!(
                "Installed, but could not start the Android launcher: {error}"
            )),
        }
    } else {
        None
    };

    Ok(CompanionInstallResult {
        package_id: ATSYNC_ANDROID_PACKAGE.to_string(),
        launched: launch_after_install && launch_error.is_none(),
        launch_error,
    })
}

#[tauri::command]
fn begin_companion_pairing(
    service: tauri::State<'_, companion::CompanionService>,
    device_id: String,
) -> Result<companion::PairingOffer, String> {
    #[cfg(target_os = "android")]
    {
        let _ = (service, device_id);
        Err("Start USB pairing from the desktop controller.".to_string())
    }

    #[cfg(not(target_os = "android"))]
    {
        let device_id = device_id.trim().to_string();
        validate_device_id(&device_id)?;
        ensure_authorized_adb_device(&device_id)?;

        if let Some(previous_device_id) = service.stop_for_pairing()? {
            set_adb_reverse(&previous_device_id, false)?;
        }

        let offer = service.begin_pairing(device_id.clone())?;
        if let Err(error) = set_adb_reverse(&device_id, true) {
            let cleanup = set_adb_reverse(&device_id, false);
            service.stop()?;
            return match cleanup {
                Ok(()) => Err(error),
                Err(cleanup_error) => Err(format!(
                    "{error}; USB route cleanup failed: {cleanup_error}"
                )),
            };
        }
        Ok(offer)
    }
}

#[tauri::command]
fn get_companion_pairing_state(
    service: tauri::State<'_, companion::CompanionService>,
) -> Result<companion::PairingSnapshot, String> {
    service.snapshot()
}

#[tauri::command]
fn revoke_companion_pairing(
    service: tauri::State<'_, companion::CompanionService>,
) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let _ = service;
        Err("Revoke the companion session from the connected controller.".to_string())
    }

    #[cfg(not(target_os = "android"))]
    {
        if let Some(device_id) = service.stop()? {
            set_adb_reverse(&device_id, false)?;
        }
        Ok(())
    }
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn list_wifi_monitor_interfaces() -> Result<Vec<wifi_monitor::PrivateInterface>, String> {
    wifi_monitor::WifiMonitorService::list_private_interfaces()
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn start_wifi_monitor(
    service: tauri::State<'_, wifi_monitor::WifiMonitorService>,
    database: tauri::State<'_, AppDatabase>,
    interface_ip: String,
    device_ids: Vec<String>,
) -> Result<wifi_monitor::WifiMonitorOffer, String> {
    let service = service.inner().clone();
    let database = database.inner().clone();
    let interface_ip = interface_ip.trim().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let selected_ids = device_ids
            .into_iter()
            .map(|device_id| device_id.trim().to_string())
            .collect::<Vec<_>>();
        if selected_ids.is_empty() || selected_ids.len() > 8 {
            return Err("Select between one and eight Android devices to share.".to_string());
        }
        let unique_ids = selected_ids.iter().collect::<HashSet<_>>();
        if unique_ids.len() != selected_ids.len() {
            return Err("A device can only be selected once.".to_string());
        }
        for device_id in &selected_ids {
            validate_device_id(device_id)?;
        }
        let connected_devices = adb_connected_devices()?;
        let selected_devices = selected_ids
            .iter()
            .map(|device_id| {
                connected_devices
                    .iter()
                    .find(|device| device.id == *device_id && device.authorized)
                    .cloned()
                    .ok_or_else(|| "Select only connected, authorized Android devices.".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let snapshot_devices = selected_devices.clone();
        let snapshot_database = database.clone();
        let snapshot_provider: wifi_monitor::SnapshotProvider = Arc::new(move || {
            let connected_devices = adb_connected_devices()?;
            let devices = snapshot_devices
                .iter()
                .map(|selected_device| {
                    let current_device = connected_devices
                        .iter()
                        .find(|device| device.id == selected_device.id);
                    let connected = current_device.is_some_and(|device| device.authorized);
                    let resources = if connected {
                        get_device_resources_blocking(selected_device.id.clone())
                    } else {
                        DeviceResources {
                            device_id: selected_device.id.clone(),
                            battery_percent: None,
                            battery_temperature_celsius: None,
                            charging_source: None,
                            battery_health: None,
                            display_wake_state: None,
                            cpu_load_average_1m: None,
                            available_memory_mb: None,
                            thermal_status: None,
                            status: "error",
                            message: "Selected device is disconnected or unauthorized.".to_string(),
                        }
                    };
                    wifi_monitor::MonitorDeviceSnapshot {
                        device_id: selected_device.id.clone(),
                        model: current_device
                            .and_then(|device| device.model.clone())
                            .or_else(|| selected_device.model.clone()),
                        battery_percent: resources.battery_percent,
                        battery_temperature_celsius: resources.battery_temperature_celsius,
                        cpu_load_average_1m: resources.cpu_load_average_1m,
                        available_memory_mb: resources.available_memory_mb,
                        thermal_status: resources.thermal_status,
                        battery_health: resources.battery_health,
                        charging_source: resources.charging_source,
                        connection_state: current_device
                            .map(|device| device.connection_state.clone())
                            .unwrap_or_else(|| "offline".to_string()),
                        status: resources.status.to_string(),
                    }
                })
                .collect();
            let tasks = snapshot_database
                .list_recent_tasks(50)?
                .into_iter()
                .map(|task| wifi_monitor::MonitorTaskSnapshot {
                    task_id: task.task_id,
                    operation: task.operation,
                    status: task.status,
                    progress_percent: task.progress_percent,
                    progress_stage: task.progress_stage,
                    updated_at_ms: task.updated_at_ms,
                })
                .collect();
            Ok(wifi_monitor::WifiMonitorSnapshot {
                protocol_version: "2.0",
                generated_at_ms: unix_time_ms(),
                devices,
                tasks,
            })
        });
        service.start(&interface_ip, selected_ids, snapshot_provider)
    })
    .await
    .map_err(|_| "Wi-Fi monitor startup stopped unexpectedly.".to_string())?
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn get_wifi_monitor_state(
    service: tauri::State<'_, wifi_monitor::WifiMonitorService>,
) -> Result<Option<wifi_monitor::WifiMonitorOffer>, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.current())
        .await
        .map_err(|_| "Wi-Fi monitor state worker stopped unexpectedly.".to_string())?
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn refresh_wifi_monitor_pairing_code(
    service: tauri::State<'_, wifi_monitor::WifiMonitorService>,
) -> Result<wifi_monitor::WifiMonitorOffer, String> {
    service.rotate_pairing_code()
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn stop_wifi_monitor(
    service: tauri::State<'_, wifi_monitor::WifiMonitorService>,
) -> Result<(), String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.stop())
        .await
        .map_err(|_| "Wi-Fi monitor shutdown stopped unexpectedly.".to_string())?
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn start_screen_session(
    manager: tauri::State<'_, screen_control::ScreenSessionManager>,
    device_id: String,
) -> Result<screen_control::ScreenSessionSnapshot, String> {
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || manager.start(&device_id))
        .await
        .map_err(|_| "Screen-session startup stopped unexpectedly.".to_string())?
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
fn get_screen_session(
    manager: tauri::State<'_, screen_control::ScreenSessionManager>,
) -> Result<Option<screen_control::ScreenSessionSnapshot>, String> {
    manager.current()
}

#[cfg(not(target_os = "android"))]
#[tauri::command]
async fn stop_screen_session(
    manager: tauri::State<'_, screen_control::ScreenSessionManager>,
) -> Result<screen_control::ScreenSessionSnapshot, String> {
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || manager.stop())
        .await
        .map_err(|_| "Screen-session shutdown stopped unexpectedly.".to_string())?
}

#[tauri::command]
fn take_companion_compute_request(
    service: tauri::State<'_, companion::CompanionService>,
) -> Result<Option<companion::RemoteComputeTask>, String> {
    service.claim_compute_task()
}

#[tauri::command]
fn update_companion_compute_task(
    service: tauri::State<'_, companion::CompanionService>,
    request_id: String,
    status: String,
    error: Option<String>,
) -> Result<(), String> {
    service.update_compute_task(request_id.trim(), status.trim(), error)
}

#[tauri::command]
fn companion_compute_cancellation_requested(
    service: tauri::State<'_, companion::CompanionService>,
    request_id: String,
) -> Result<bool, String> {
    service.compute_cancellation_requested(request_id.trim())
}

#[cfg(not(target_os = "android"))]
fn ensure_authorized_adb_device(device_id: &str) -> Result<(), String> {
    let output = Command::new("adb")
        .args(["devices"])
        .output()
        .map_err(|error| format!("Could not start ADB: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ADB device discovery failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if parse_devices(&String::from_utf8_lossy(&output.stdout))
        .iter()
        .any(|device| device.id == device_id && device.authorized)
    {
        Ok(())
    } else {
        Err("Select an Android device that is connected and authorized in ADB.".to_string())
    }
}

#[cfg(not(target_os = "android"))]
fn set_adb_reverse(device_id: &str, enabled: bool) -> Result<(), String> {
    validate_device_id(device_id)?;
    let port = companion::COMPANION_PORT.to_string();
    let port_argument = format!("tcp:{port}");
    let mut command = Command::new("adb");
    command.args(["-s", device_id, "reverse"]);
    if enabled {
        command.args([port_argument.as_str(), port_argument.as_str()]);
    } else {
        command.arg("--remove");
        command.arg(port_argument);
    }
    let output = command
        .output()
        .map_err(|error| format!("Could not configure the USB companion route: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Could not configure the USB companion route: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(not(target_os = "android"))]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;
            let database = AppDatabase::open(&app_data_dir.join("atsync.sqlite3"))
                .map_err(std::io::Error::other)?;
            if !app.manage(database) {
                return Err(
                    std::io::Error::other("ATSYNC database state was already managed.").into(),
                );
            }
            app.manage(TaskRuntime::default());
            app.manage(ComputeTaskRegistry::default());
            app.manage(companion::CompanionService::default());
            app.manage(file_transfer::TransferManager::default());
            app.manage(screen_control::ScreenSessionManager::default());
            app.manage(terminal::TerminalManager::default());
            app.manage(throttling_lab::ThrottlingLabManager::default());
            app.manage(wifi_monitor::WifiMonitorService::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_controller_status,
            get_device_resources,
            get_device_details,
            prepare_distributed_task,
            execute_distributed_task,
            cancel_distributed_task,
            register_worker,
            heartbeat_worker,
            list_workers,
            submit_task,
            execute_task,
            cancel_local_task,
            retry_task,
            finalize_task_failure,
            list_tasks,
            is_android_runtime,
            get_companion_install_status,
            inspect_companion_apk,
            install_companion_apk,
            begin_companion_pairing,
            get_companion_pairing_state,
            revoke_companion_pairing,
            list_wifi_monitor_interfaces,
            start_wifi_monitor,
            get_wifi_monitor_state,
            refresh_wifi_monitor_pairing_code,
            stop_wifi_monitor,
            take_companion_compute_request,
            update_companion_compute_task,
            companion_compute_cancellation_requested,
            start_screen_session,
            get_screen_session,
            stop_screen_session,
            file_transfer::list_remote_files,
            file_transfer::preview_file_transfer,
            file_transfer::start_file_transfer,
            file_transfer::get_file_transfer,
            file_transfer::cancel_file_transfer,
            terminal::start_terminal_command,
            terminal::get_terminal_command,
            terminal::cancel_terminal_command,
            throttling_lab::get_throttling_lab_info,
            throttling_lab::start_throttle_test,
            throttling_lab::get_throttle_test,
            throttling_lab::cancel_throttle_test
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(target_os = "android")]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            is_android_runtime,
            wifi_monitor_client::probe_wifi_monitor,
            wifi_monitor_client::pair_wifi_monitor,
            wifi_monitor_client::fetch_wifi_monitor_snapshot,
            wifi_monitor_client::revoke_wifi_monitor
        ])
        .run(tauri::generate_context!())
        .expect("error while running Android companion");
}

#[cfg(test)]
mod tests {
    use super::{
        AndroidDevice, ComputeTaskRegistry, DistributedOperation, TaskSubmission,
        WorkerRegistration, compute_local_task, create_task_snapshot, create_worker_snapshot,
        fibonacci, infer_bootloader_lock, parse_android_worker_capabilities, parse_battery,
        parse_battery_charging_source, parse_battery_health, parse_battery_temperature_celsius,
        parse_devices, parse_display_wake_state, prime_count, prime_count_range_with_cancellation,
        schedule_ranges, sum_squares, sum_squares_range_with_cancellation,
        supports_any_distributed_operation, supports_distributed_operation, url_encode_search,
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
    fn cancellation_stops_controller_prime_count() {
        let cancellation = std::sync::atomic::AtomicBool::new(true);
        assert_eq!(
            prime_count_range_with_cancellation(2, 100, &cancellation),
            Err("Task cancelled by user.".to_string())
        );
    }

    #[test]
    fn sum_squares_matches_known_values_and_checks_limit() {
        assert_eq!(sum_squares(5), Ok(55));
        assert_eq!(sum_squares(0), Ok(0));
        assert!(sum_squares(1_000_001).is_err());
    }

    #[test]
    fn sum_squares_range_honors_cancellation() {
        let cancellation = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(
            sum_squares_range_with_cancellation(1, 5, &cancellation),
            Ok(55)
        );

        cancellation.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(sum_squares_range_with_cancellation(1, 5, &cancellation).is_err());
    }

    #[test]
    fn compute_task_registry_cancels_only_active_task() {
        let registry = ComputeTaskRegistry::default();
        let cancellation = registry
            .register("task-identifier-123", DistributedOperation::PrimeCount)
            .expect("valid task should register");

        assert!(
            registry
                .register("task-identifier-123", DistributedOperation::PrimeCount)
                .is_err()
        );
        assert!(
            registry
                .register("another-task-identifier", DistributedOperation::PrimeCount)
                .is_err()
        );
        assert!(
            registry
                .cancellation("task-identifier-123", DistributedOperation::SumSquares)
                .is_err()
        );
        registry
            .cancel("task-identifier-123")
            .expect("active task should cancel");
        assert!(cancellation.load(std::sync::atomic::Ordering::Relaxed));

        registry
            .finish("task-identifier-123")
            .expect("completed task should be removed");
        assert!(registry.cancel("task-identifier-123").is_err());
        assert!(
            registry
                .register("../unsafe-task-id", DistributedOperation::PrimeCount)
                .is_err()
        );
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
                capabilities: None,
                first_seen_ms: None,
                last_seen_ms: None,
            }]
        );
    }

    #[test]
    fn parses_versioned_worker_capabilities() {
        let capabilities = parse_android_worker_capabilities(
            "ATSYNC_WORKER\t1.0\tprime-count,sum-squares,prime-count\tarm64-v8a\n",
        )
        .expect("valid capability handshake should parse");

        assert_eq!(capabilities.protocol_version, "1.0");
        assert_eq!(
            capabilities.supported_operations,
            vec!["prime-count".to_string(), "sum-squares".to_string()]
        );
        assert_eq!(capabilities.architecture.as_deref(), Some("arm64-v8a"));
        assert!(supports_any_distributed_operation(&capabilities));
        assert!(supports_distributed_operation(
            &capabilities,
            DistributedOperation::SumSquares
        ));
    }

    #[test]
    fn keeps_unknown_worker_protocol_visible_but_incompatible() {
        let capabilities = parse_android_worker_capabilities(
            "ATSYNC_WORKER\t2.0\tprime-count,sum-squares\taarch64\n",
        )
        .expect("well-formed future protocol should parse");

        assert!(!supports_any_distributed_operation(&capabilities));
    }

    #[test]
    fn rejects_malformed_worker_capability_handshake() {
        for output in [
            "",
            "ATSYNC_WORKER\t1.0\t\tarm64-v8a\n",
            "ATSYNC_WORKER\t1.0\tprime count\tarm64-v8a\n",
            "ATSYNC_WORKER\t1.0\tprime-count\tarm64-v8a\nextra\n",
        ] {
            assert!(
                parse_android_worker_capabilities(output).is_err(),
                "unexpectedly accepted {output:?}"
            );
        }
    }

    #[test]
    fn registers_supported_worker() {
        let worker = create_worker_snapshot(WorkerRegistration {
            worker_id: "worker-1".to_string(),
            device_id: "ABC123".to_string(),
            protocol_version: "1.0".to_string(),
        })
        .expect("worker should register");

        assert_eq!(worker.worker_id, "worker-1");
        assert_eq!(worker.status, "online");
    }

    #[test]
    fn rejects_unsupported_protocol() {
        let error = create_worker_snapshot(WorkerRegistration {
            worker_id: "worker-1".to_string(),
            device_id: "ABC123".to_string(),
            protocol_version: "0.9".to_string(),
        })
        .expect_err("unsupported protocol should fail");

        assert_eq!(error, "unsupported worker protocol version");
    }

    #[test]
    fn worker_registration_requires_identifiers() {
        for (worker_id, device_id) in [("", "ABC123"), ("worker-1", "  ")] {
            assert!(
                create_worker_snapshot(WorkerRegistration {
                    worker_id: worker_id.to_string(),
                    device_id: device_id.to_string(),
                    protocol_version: "1.0".to_string(),
                })
                .is_err()
            );
        }
    }

    #[test]
    fn parses_battery_level() {
        let output = "Current Battery Service state:\n  AC powered: false\n  level: 73\n";
        assert_eq!(parse_battery(output), Some(73));
    }

    #[test]
    fn parses_screenless_monitoring_fields_without_inventing_values() {
        let battery = "  AC powered: false\n  USB powered: true\n  Wireless powered: false\n  level: 73\n  temperature: 370\n  health: 2\n";
        assert_eq!(parse_battery_temperature_celsius(battery), Some(37.0));
        assert_eq!(parse_battery_charging_source(battery), Some("USB"));
        assert_eq!(parse_battery_health(battery), Some("Good"));
        assert_eq!(
            parse_display_wake_state("mWakefulness=Asleep\n"),
            Some("Asleep")
        );
        assert_eq!(
            parse_battery_temperature_celsius("temperature: unknown\n"),
            None
        );
        assert_eq!(parse_battery_charging_source("level: 55\n"), None);
        assert_eq!(parse_display_wake_state("Power state unavailable\n"), None);
    }

    #[test]
    fn ignores_missing_battery_level() {
        let output = "Current Battery Service state:\n  status: 3\n";
        assert_eq!(parse_battery(output), None);
    }

    #[test]
    fn parses_android_resource_metrics_without_inventing_missing_values() {
        assert_eq!(
            super::parse_cpu_load_average("0.42 0.31 0.28 1/300 1234\n"),
            Some(0.42)
        );
        assert_eq!(
            super::parse_available_memory_mb("MemAvailable: 1048576 kB\n"),
            Some(1024)
        );
        assert_eq!(
            super::parse_thermal_status("Current thermal status: 2\n"),
            Some("Moderate")
        );
        assert_eq!(
            super::parse_thermal_status("Thermal Status: 0\n"),
            Some("Normal")
        );
        assert_eq!(super::parse_cpu_load_average("unknown\n"), None);
        assert_eq!(super::parse_available_memory_mb("MemFree: 2048 kB\n"), None);
        assert_eq!(
            super::parse_thermal_status("Current thermal status: 9\n"),
            None
        );
    }

    #[test]
    fn creates_and_computes_fibonacci_task() {
        let task = create_task_snapshot(TaskSubmission {
            operation: "fibonacci".to_string(),
            input: 10,
            mode: "local".to_string(),
            device_ids: Vec::new(),
        })
        .expect("task should submit");
        assert_eq!(task.status, "queued");
        let cancellation = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(
            compute_local_task(&task, &cancellation, |_| Ok(())),
            Ok("55".to_string())
        );
    }

    #[test]
    fn creates_and_computes_sum_squares_task() {
        let task = create_task_snapshot(TaskSubmission {
            operation: "sum-squares".to_string(),
            input: 5,
            mode: "local".to_string(),
            device_ids: Vec::new(),
        })
        .expect("sum-squares task should submit");
        let cancellation = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(
            compute_local_task(&task, &cancellation, |_| Ok(())),
            Ok("55".to_string())
        );
    }

    #[test]
    fn rejects_unsupported_task() {
        let error = create_task_snapshot(TaskSubmission {
            operation: "shell".to_string(),
            input: 1,
            mode: "local".to_string(),
            device_ids: Vec::new(),
        })
        .expect_err("shell tasks must be rejected");

        assert_eq!(error, "unsupported task operation");
    }

    #[test]
    fn local_task_cancellation_stops_compute_and_reports_monotonic_progress() {
        let task = create_task_snapshot(TaskSubmission {
            operation: "sum-squares".to_string(),
            input: 100_000,
            mode: "local".to_string(),
            device_ids: Vec::new(),
        })
        .expect("bounded local task should be accepted");
        let cancellation = std::sync::atomic::AtomicBool::new(false);
        let mut progress = Vec::new();
        let result = compute_local_task(&task, &cancellation, |percent| {
            progress.push(percent);
            if percent > 0 {
                cancellation.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Ok(())
        });

        assert_eq!(result, Err("Task cancelled by user.".to_string()));
        assert!(progress.iter().any(|percent| *percent > 0));
        assert!(progress.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn validates_compute_limits() {
        assert_eq!(fibonacci(10), Ok(55));
        assert!(fibonacci(94).is_err());
        assert_eq!(prime_count(10), Ok(4));
        assert!(prime_count(1_000_001).is_err());
    }

    #[test]
    fn scheduler_partitions_a_bounded_range_across_multiple_workers() {
        let rates = [1_000.0, 100.0, 10.0];
        let ranges =
            schedule_ranges(2, 10_000, &rates).expect("valid worker rates should schedule");

        assert_eq!(ranges.len(), rates.len());
        assert_eq!(ranges[0][0], 2);
        assert_eq!(ranges.last().expect("workers are present")[1], 10_000);
        for pair in ranges.windows(2) {
            assert_eq!(pair[0][1] + 1, pair[1][0]);
        }

        let item_counts: Vec<u64> = ranges.iter().map(|range| range[1] - range[0] + 1).collect();
        assert_eq!(item_counts.iter().sum::<u64>(), 9_999);
        assert!(item_counts[0] > item_counts[1]);
        assert!(item_counts[1] > item_counts[2]);

        let equal_rate_ranges = schedule_ranges(2, 100, &[f64::MAX, f64::MAX, f64::MAX])
            .expect("finite extreme rates should schedule");
        assert_eq!(equal_rate_ranges.len(), 3);
        assert_eq!(equal_rate_ranges[0][0], 2);
        assert_eq!(equal_rate_ranges[2][1], 100);
        for pair in equal_rate_ranges.windows(2) {
            assert_eq!(pair[0][1] + 1, pair[1][0]);
        }
    }

    #[test]
    fn scheduler_supports_one_based_sum_squares_ranges() {
        let ranges = schedule_ranges(1, 100, &[100.0, 10.0])
            .expect("sum-squares ranges should include the first value");
        assert_eq!(ranges[0][0], 1);
        assert_eq!(ranges.last().expect("workers are present")[1], 100);
        for pair in ranges.windows(2) {
            assert_eq!(pair[0][1] + 1, pair[1][0]);
        }
        assert_eq!(
            ranges
                .iter()
                .map(|range| range[1] - range[0] + 1)
                .sum::<u64>(),
            100
        );
    }

    #[test]
    fn scheduler_rejects_missing_or_invalid_worker_rates() {
        assert!(schedule_ranges(2, 10_000, &[1_000.0]).is_err());
        assert!(schedule_ranges(2, 10_000, &[1_000.0, 0.0]).is_err());
        assert!(schedule_ranges(2, 10_000, &[1_000.0, f64::NAN]).is_err());
    }

    #[test]
    fn worker_selection_is_bounded_unique_and_validated() {
        assert_eq!(
            super::normalize_device_ids(vec![" ADB-1 ".to_string(), "ADB-2".to_string()])
                .expect("valid worker IDs should normalize"),
            vec!["ADB-1".to_string(), "ADB-2".to_string()]
        );
        assert!(super::normalize_device_ids(Vec::new()).is_err());
        assert!(
            super::normalize_device_ids(vec!["ADB-1".to_string(), " ADB-1 ".to_string()]).is_err()
        );
        assert!(super::normalize_device_ids(vec!["ADB;reboot".to_string()]).is_err());

        let too_many = (0..=super::MAX_ANDROID_WORKERS_PER_TASK)
            .map(|index| format!("ADB-{index}"))
            .collect();
        assert!(super::normalize_device_ids(too_many).is_err());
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
        let status = super::get_controller_status_blocking();
        let detected_device = status
            .devices
            .iter()
            .find(|device| device.id == device_id)
            .expect("the selected device should be discovered dynamically");
        assert!(detected_device.authorized);
        assert!(detected_device.compute_supported);
        let capabilities = detected_device
            .capabilities
            .as_ref()
            .expect("the Android worker should report its capabilities");
        assert_eq!(capabilities.protocol_version, "1.0");
        assert!(
            capabilities
                .supported_operations
                .iter()
                .any(|operation| operation == "prime-count")
        );
        assert!(
            capabilities
                .supported_operations
                .iter()
                .any(|operation| operation == "sum-squares")
        );
        let resources = super::get_device_resources_blocking(device_id.clone());
        assert_eq!(resources.status, "available");
        assert!(
            resources.battery_percent.is_some()
                || resources.cpu_load_average_1m.is_some()
                || resources.available_memory_mb.is_some()
                || resources.thermal_status.is_some(),
            "the authorized device should report at least one resource metric"
        );
        println!(
            "Android resources: battery={:?}% battery_temp_c={:?} charge_source={:?} battery_health={:?} wake_state={:?} load_1m={:?} available_memory_mb={:?} thermal={:?}",
            resources.battery_percent,
            resources.battery_temperature_celsius,
            resources.charging_source,
            resources.battery_health,
            resources.display_wake_state,
            resources.cpu_load_average_1m,
            resources.available_memory_mb,
            resources.thermal_status
        );
        let mut progress_stages = Vec::new();
        let result = super::execute_distributed_task_blocking(
            vec![device_id.clone()],
            10_000,
            DistributedOperation::PrimeCount,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            |_, stage, _| {
                if progress_stages.last().map(String::as_str) != Some(stage) {
                    progress_stages.push(stage.to_string());
                }
                Ok(())
            },
        )
        .expect("distributed task should execute");
        assert_eq!(
            progress_stages,
            [
                "checking_devices",
                "benchmarking",
                "partitioning",
                "running",
                "validating"
            ]
        );
        let contribution = result
            .android_contributions
            .first()
            .expect("the selected Android worker should contribute");
        println!(
            "controller={} android={} combined={} total_ms={} local_ms={} android_ms={} controller_rate={:.0}/s android_rate={:.0}/s",
            result.controller_result,
            result.android_result,
            result.combined_result,
            result.total_duration_ms,
            result.local_baseline_duration_ms,
            contribution.duration_ms,
            result.measured_controller_items_per_second,
            contribution.measured_items_per_second
        );
        assert_eq!(result.combined_result, 1_229);
        assert!(result.result_valid);
        assert!(contribution.range[0] <= contribution.range[1]);
        assert_eq!(result.controller_range[1] + 1, contribution.range[0]);
        assert_eq!(contribution.device_id, device_id);
        assert_eq!(contribution.range[1], 10_000);

        let sum_squares_result = super::execute_distributed_task_blocking(
            vec![device_id.clone()],
            100,
            DistributedOperation::SumSquares,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            |_, _, _| Ok(()),
        )
        .expect("sum-squares should execute on the compatible Android worker");
        assert_eq!(sum_squares_result.operation, "sum-squares");
        assert_eq!(sum_squares_result.combined_result, 338_350);
        assert!(sum_squares_result.result_valid);
        let sum_squares_contribution = sum_squares_result
            .android_contributions
            .first()
            .expect("the Android worker should receive a sum-squares range");
        assert_eq!(sum_squares_contribution.device_id, device_id);
        assert_eq!(
            sum_squares_result.controller_range[1] + 1,
            sum_squares_contribution.range[0]
        );
        assert_eq!(sum_squares_contribution.range[1], 100);
        assert_eq!(
            sum_squares_result.android_result,
            sum_squares_contribution.result
        );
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
