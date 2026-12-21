use serde::{Deserialize, Serialize};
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
use tauri::Emitter;

mod companion;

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
    status: &'static str,
    registered_at_ms: u64,
    last_seen_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct DeviceResources {
    device_id: String,
    battery_percent: Option<u32>,
    cpu_load_average_1m: Option<f64>,
    available_memory_mb: Option<u64>,
    thermal_status: Option<String>,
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

fn sum_squares_range_with_cancellation(
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
) -> Result<u64, String> {
    let mut total = 0_u64;
    for value in start..=end {
        if cancellation.load(Ordering::Relaxed) {
            return Err("Distributed task cancelled by user.".to_string());
        }
        let square = value
            .checked_mul(value)
            .ok_or_else(|| "Sum-of-squares result overflowed.".to_string())?;
        total = total
            .checked_add(square)
            .ok_or_else(|| "Sum-of-squares result overflowed.".to_string())?;
    }
    Ok(total)
}

fn distributed_range_with_cancellation(
    operation: DistributedOperation,
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
) -> Result<u64, String> {
    match operation {
        DistributedOperation::PrimeCount => {
            prime_count_range_with_cancellation(start, end, cancellation)
        }
        DistributedOperation::SumSquares => {
            sum_squares_range_with_cancellation(start, end, cancellation)
        }
    }
}

fn prime_count_range_with_cancellation(
    start: u64,
    end: u64,
    cancellation: &AtomicBool,
) -> Result<u64, String> {
    let mut prime_count = 0;
    for candidate in start..=end {
        if cancellation.load(Ordering::Relaxed) {
            return Err("Distributed task cancelled by user.".to_string());
        }
        if candidate < 2 {
            continue;
        }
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
    Ok(prime_count)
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
        if submission.operation != "fibonacci"
            && submission.operation != "prime-count"
            && submission.operation != "sum-squares"
        {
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
            "sum-squares" => sum_squares(task.input).map(|value| value.to_string()),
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
                capabilities: None,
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
        return Err("Distributed task cancelled by user.".to_string());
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
        return Err("Distributed task cancelled by user.".to_string());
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
                return Err("Distributed task cancelled by user.".to_string());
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
            status: "error",
            message: "The selected Android device is not currently authorized.".to_string(),
        };
    }

    match Command::new("adb")
        .args([
            "-s",
            device_id.trim(),
            "shell",
            "cat /proc/loadavg 2>/dev/null; grep '^MemAvailable:' /proc/meminfo 2>/dev/null; dumpsys battery 2>/dev/null; dumpsys thermalservice 2>/dev/null | grep -i 'thermal status'; true",
        ])
        .output()
    {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            DeviceResources {
                device_id: device_id.trim().to_string(),
                battery_percent: parse_battery(&text),
                cpu_load_average_1m: parse_cpu_load_average(&text),
                available_memory_mb: parse_available_memory_mb(&text),
                thermal_status: parse_thermal_status(&text).map(str::to_string),
                status: "available",
                message: "On-demand Android resource snapshot; unavailable metrics remain unknown."
                    .to_string(),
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
            status: "error",
            message: format!("ADB is unavailable: {error}"),
        },
    }
}

#[tauri::command]
async fn execute_distributed_task(
    app: tauri::AppHandle,
    registry: tauri::State<'_, ComputeTaskRegistry>,
    task_id: String,
    device_ids: Vec<String>,
    limit: u64,
    operation: String,
) -> Result<DistributedTaskResult, String> {
    let operation = DistributedOperation::parse(&operation)?;
    let task_cancellation = registry.cancellation(&task_id, operation)?;
    let task_id_for_worker = task_id.clone();
    let app_for_worker = app.clone();
    let execution = tauri::async_runtime::spawn_blocking(move || {
        let report_progress = |stage: &str, message: &str| {
            emit_task_progress(&app_for_worker, &task_id_for_worker, stage, message)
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
            emit_task_progress(&app, &task_id, "completed", "Distributed task completed.")?;
            Ok(result)
        }
        Err(error) => {
            let (stage, message) = if error == "Distributed task cancelled by user." {
                ("cancelled", "Distributed task cancelled.")
            } else {
                ("failed", "Distributed task failed.")
            };
            emit_task_progress(&app, &task_id, stage, message)?;
            Err(error)
        }
    }
}

#[tauri::command]
fn prepare_distributed_task(
    registry: tauri::State<'_, ComputeTaskRegistry>,
    task_id: String,
    operation: String,
) -> Result<(), String> {
    let operation = DistributedOperation::parse(&operation)?;
    registry.register(&task_id, operation).map(|_| ())
}

#[tauri::command]
fn cancel_distributed_task(
    registry: tauri::State<'_, ComputeTaskRegistry>,
    task_id: String,
) -> Result<(), String> {
    registry.cancel(task_id.trim())
}

fn emit_task_progress(
    app: &tauri::AppHandle,
    task_id: &str,
    stage: &str,
    message: &str,
) -> Result<(), String> {
    app.emit(
        "distributed-task-progress",
        DistributedTaskProgress {
            task_id: task_id.to_string(),
            stage: stage.to_string(),
            message: message.to_string(),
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
    F: FnMut(&str, &str) -> Result<(), String>,
{
    let total_started = Instant::now();
    if cancellation.load(Ordering::Relaxed) {
        return Err("Distributed task cancelled by user.".to_string());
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
        "checking_devices",
        "Checking worker authorization and compatibility.",
    )?;
    let connected_devices = adb_connected_devices()?;
    for device_id in &device_ids {
        if cancellation.load(Ordering::Relaxed) {
            return Err("Distributed task cancelled by user.".to_string());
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

    let benchmark_end = limit.min(5_000);
    let benchmark_items = benchmark_end - start + 1;
    report_progress(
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
        "running",
        "Computing assigned ranges across the selected devices.",
    )?;
    let (controller_run, worker_runs) = thread::scope(|scope| {
        let controller = scope.spawn(|| {
            let started = Instant::now();
            let result = distributed_range_with_cancellation(
                operation,
                controller_range[0],
                controller_range[1],
                cancellation_flag,
            );
            (result, started.elapsed().as_millis() as u64)
        });
        let workers: Vec<_> = device_ids
            .iter()
            .zip(android_ranges)
            .map(|(device_id, range)| {
                scope.spawn(move || {
                    run_android_operation_range_with_cancellation(
                        device_id,
                        operation,
                        range[0],
                        range[1],
                        Duration::from_secs(30),
                        Some(cancellation_flag),
                    )
                })
            })
            .collect();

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

#[tauri::command]
fn is_android_runtime() -> bool {
    cfg!(target_os = "android")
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

        if let Some(previous_device_id) = service.stop()? {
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(WorkerRegistry::default())
        .manage(TaskRegistry::default())
        .manage(ComputeTaskRegistry::default())
        .manage(companion::CompanionService::default())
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
            list_tasks,
            is_android_runtime,
            begin_companion_pairing,
            get_companion_pairing_state,
            revoke_companion_pairing
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::{
        AndroidDevice, ComputeTaskRegistry, DistributedOperation, TaskRegistry, TaskSubmission,
        WorkerRegistration, WorkerRegistry, fibonacci, infer_bootloader_lock,
        parse_android_worker_capabilities, parse_battery, parse_devices, prime_count,
        prime_count_range_with_cancellation, schedule_ranges, sum_squares,
        sum_squares_range_with_cancellation, supports_any_distributed_operation,
        supports_distributed_operation, url_encode_search,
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
            Err("Distributed task cancelled by user.".to_string())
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
    fn submits_and_executes_sum_squares_task() {
        let registry = TaskRegistry::default();
        let task = registry
            .submit(TaskSubmission {
                operation: "sum-squares".to_string(),
                input: 5,
            })
            .expect("sum-squares task should submit");

        let completed = registry
            .execute(&task.task_id)
            .expect("sum-squares task should execute");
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
            "Android resources: battery={:?}% load_1m={:?} available_memory_mb={:?} thermal={:?}",
            resources.battery_percent,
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
            |stage, _| {
                progress_stages.push(stage.to_string());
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
            |_, _| Ok(()),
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
