use serde::Serialize;
use std::{
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::State;

const MIN_TEST_SECONDS: u8 = 5;
const MAX_TEST_SECONDS: u8 = 15;
const MAX_CPU_ID: u8 = 63;
const START_TEMPERATURE_LIMIT_C: f64 = 40.0;
const STOP_TEMPERATURE_LIMIT_C: f64 = 42.0;
const MIN_START_BATTERY_PERCENT: u32 = 50;
const STOP_BATTERY_PERCENT: u32 = 40;
const MIN_START_MEMORY_MB: u64 = 512;
const STOP_MEMORY_MB: u64 = 256;
const CPU_TEST_SCRIPT: &str = r#"
duration="$1"
start=$(date +%s) || exit 70
end=$((start + duration))
batches=0
checksum=0
while [ "$(date +%s)" -lt "$end" ]; do
  i=0
  while [ "$i" -lt 10000 ]; do
    i=$((i + 1))
    checksum=$((checksum + i))
  done
  batches=$((batches + 1))
done
printf 'batches=%s\nchecksum=%s\n' "$batches" "$checksum"
"#;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ThrottlingLabInfo {
    online_cores: Vec<u8>,
    taskset_available: bool,
    timeout_available: bool,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ThrottleTestSnapshot {
    test_id: String,
    device_id: String,
    core_id: u8,
    duration_limit_seconds: u8,
    elapsed_seconds: u64,
    status: String,
    starting_temperature_celsius: Option<f64>,
    current_temperature_celsius: Option<f64>,
    peak_temperature_celsius: Option<f64>,
    thermal_status: Option<String>,
    starting_frequency_mhz: Option<u64>,
    current_frequency_mhz: Option<u64>,
    completed_batches: Option<u64>,
    batches_per_second: Option<f64>,
    message: Option<String>,
}

#[derive(Clone, Default)]
pub(crate) struct ThrottlingLabManager {
    active: Arc<Mutex<Option<Arc<ThrottleTest>>>>,
    next_id: Arc<AtomicU64>,
}

struct ThrottleTest {
    snapshot: Mutex<ThrottleTestSnapshot>,
    child: Mutex<Option<Child>>,
    cancelled: AtomicBool,
}

#[tauri::command]
pub(crate) async fn get_throttling_lab_info(
    device_id: String,
) -> Result<ThrottlingLabInfo, String> {
    tauri::async_runtime::spawn_blocking(move || get_info_blocking(&device_id))
        .await
        .map_err(|_| "Throttling lab capability check stopped unexpectedly.".to_string())?
}

#[tauri::command]
pub(crate) async fn start_throttle_test(
    manager: State<'_, ThrottlingLabManager>,
    device_id: String,
    core_id: u8,
    duration_seconds: u8,
) -> Result<ThrottleTestSnapshot, String> {
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager.start(&device_id, core_id, duration_seconds)
    })
    .await
    .map_err(|_| "Could not start the throttling test worker.".to_string())?
}

#[tauri::command]
pub(crate) fn get_throttle_test(
    manager: State<'_, ThrottlingLabManager>,
) -> Result<Option<ThrottleTestSnapshot>, String> {
    manager.current()
}

#[tauri::command]
pub(crate) fn cancel_throttle_test(
    manager: State<'_, ThrottlingLabManager>,
) -> Result<ThrottleTestSnapshot, String> {
    manager.cancel()
}

impl ThrottlingLabManager {
    fn start(
        &self,
        device_id: &str,
        core_id: u8,
        duration_seconds: u8,
    ) -> Result<ThrottleTestSnapshot, String> {
        validate_duration(duration_seconds)?;

        super::validate_device_id(device_id)?;
        ensure_authorized_device(device_id)?;
        let info = get_info_blocking(device_id)?;
        if !info.online_cores.contains(&core_id) {
            return Err("Choose an online CPU core reported by the selected phone.".to_string());
        }
        if !info.taskset_available || !info.timeout_available {
            return Err(
                "The phone must provide taskset and timeout for a bounded, core-pinned test."
                    .to_string(),
            );
        }

        let initial_resources = super::get_device_resources_blocking(device_id.to_string());
        validate_preflight(&initial_resources)?;
        let starting_frequency_mhz = read_frequency_mhz(device_id, core_id);

        let mut active = self
            .active
            .lock()
            .map_err(|_| "Throttling test state is unavailable.".to_string())?;
        if let Some(test) = active.as_ref() {
            let snapshot = test
                .snapshot
                .lock()
                .map_err(|_| "Throttling test snapshot is unavailable.".to_string())?;
            if snapshot.status == "running" {
                return Err("A throttling test is already running.".to_string());
            }
        }

        let number = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let test_id = format!("throttle-{number}");
        let timeout_seconds = duration_seconds.saturating_add(3);
        let timeout_argument = format!("{timeout_seconds}s");
        let core_mask_argument = cpu_mask(core_id)?;
        let duration_argument = duration_seconds.to_string();
        let child = Command::new("adb")
            .args([
                "-s",
                device_id,
                "exec-out",
                "timeout",
                &timeout_argument,
                "taskset",
                &core_mask_argument,
                "sh",
                "-c",
                CPU_TEST_SCRIPT,
                "atsync-throttle",
                &duration_argument,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    "ADB was not found on PATH.".to_string()
                } else {
                    format!("Could not start the bounded CPU test: {error}")
                }
            })?;

        let snapshot = ThrottleTestSnapshot {
            test_id,
            device_id: device_id.to_string(),
            core_id,
            duration_limit_seconds: duration_seconds,
            elapsed_seconds: 0,
            status: "running".to_string(),
            starting_temperature_celsius: initial_resources.battery_temperature_celsius,
            current_temperature_celsius: initial_resources.battery_temperature_celsius,
            peak_temperature_celsius: initial_resources.battery_temperature_celsius,
            thermal_status: initial_resources.thermal_status.clone(),
            starting_frequency_mhz,
            current_frequency_mhz: starting_frequency_mhz,
            completed_batches: None,
            batches_per_second: None,
            message: Some("Short single-core test; monitoring safety limits.".to_string()),
        };
        let test = Arc::new(ThrottleTest {
            snapshot: Mutex::new(snapshot.clone()),
            child: Mutex::new(Some(child)),
            cancelled: AtomicBool::new(false),
        });
        *active = Some(Arc::clone(&test));

        let monitor = Arc::clone(&test);
        if let Err(error) = thread::Builder::new()
            .name("atsync-throttle-monitor".to_string())
            .spawn(move || monitor_test(monitor))
        {
            let cleanup_error = terminate_child(&test).err();
            *active = None;
            return Err(cleanup_error.map_or_else(
                || format!("Could not monitor the CPU test: {error}"),
                |cleanup| {
                    format!(
                        "Could not monitor the CPU test: {error}. Stopping its ADB process also failed: {cleanup}"
                    )
                },
            ));
        }

        Ok(snapshot)
    }

    fn current(&self) -> Result<Option<ThrottleTestSnapshot>, String> {
        let active = self
            .active
            .lock()
            .map_err(|_| "Throttling test state is unavailable.".to_string())?;
        active
            .as_ref()
            .map(|test| {
                test.snapshot
                    .lock()
                    .map(|snapshot| snapshot.clone())
                    .map_err(|_| "Throttling test snapshot is unavailable.".to_string())
            })
            .transpose()
    }

    fn cancel(&self) -> Result<ThrottleTestSnapshot, String> {
        let active = self
            .active
            .lock()
            .map_err(|_| "Throttling test state is unavailable.".to_string())?;
        let test = active
            .as_ref()
            .ok_or_else(|| "No throttling test is active.".to_string())?;
        let snapshot = test
            .snapshot
            .lock()
            .map_err(|_| "Throttling test snapshot is unavailable.".to_string())?;
        if snapshot.status != "running" {
            return Err("No throttling test is active.".to_string());
        }
        test.cancelled.store(true, Ordering::Relaxed);
        let mut child = test
            .child
            .lock()
            .map_err(|_| "Throttling test process is unavailable.".to_string())?;
        if let Some(child) = child.as_mut()
            && child
                .try_wait()
                .map_err(|error| format!("Could not inspect the CPU test process: {error}"))?
                .is_none()
        {
            child
                .kill()
                .map_err(|error| format!("Could not stop the CPU test: {error}"))?;
        }
        Ok(snapshot.clone())
    }
}

fn get_info_blocking(device_id: &str) -> Result<ThrottlingLabInfo, String> {
    super::validate_device_id(device_id)?;
    ensure_authorized_device(device_id)?;
    let output = Command::new("adb")
        .args([
            "-s",
            device_id,
            "shell",
            "cat /sys/devices/system/cpu/online 2>/dev/null; command -v taskset; command -v timeout",
        ])
        .output()
        .map_err(|error| format!("Could not inspect Android CPU capabilities: {error}"))?;
    if !output.status.success() {
        return Err("Could not read Android CPU capabilities.".to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = stdout.lines();
    let online_cores = parse_online_cores(lines.next().unwrap_or(""))?;
    let taskset_available = lines.next().is_some_and(|path| !path.trim().is_empty());
    let timeout_available = lines.next().is_some_and(|path| !path.trim().is_empty());
    Ok(ThrottlingLabInfo {
        online_cores,
        taskset_available,
        timeout_available,
    })
}

fn parse_online_cores(input: &str) -> Result<Vec<u8>, String> {
    let mut cores = Vec::new();
    for range in input.trim().split(',') {
        let mut endpoints = range.split('-');
        let start = endpoints
            .next()
            .and_then(|value| value.parse::<u8>().ok())
            .ok_or_else(|| "Android reported an invalid online CPU list.".to_string())?;
        let end = match endpoints.next() {
            Some(value) => value
                .parse::<u8>()
                .map_err(|_| "Android reported an invalid online CPU range.".to_string())?,
            None => start,
        };
        if endpoints.next().is_some() || end < start || end > MAX_CPU_ID {
            return Err("Android reported an unsupported online CPU range.".to_string());
        }
        for core in start..=end {
            if cores.contains(&core) || cores.len() >= 32 {
                return Err("Android reported duplicate or excessive online CPU IDs.".to_string());
            }
            cores.push(core);
        }
    }
    if cores.is_empty() {
        return Err("Android did not report any online CPU cores.".to_string());
    }
    Ok(cores)
}

fn validate_duration(duration_seconds: u8) -> Result<(), String> {
    if (MIN_TEST_SECONDS..=MAX_TEST_SECONDS).contains(&duration_seconds) {
        Ok(())
    } else {
        Err(format!(
            "Choose a test duration from {MIN_TEST_SECONDS} to {MAX_TEST_SECONDS} seconds."
        ))
    }
}

fn cpu_mask(core_id: u8) -> Result<String, String> {
    if core_id > MAX_CPU_ID {
        return Err("The selected CPU core is outside the supported range.".to_string());
    }
    Ok(format!("{:x}", 1_u64 << core_id))
}

fn read_frequency_mhz(device_id: &str, core_id: u8) -> Option<u64> {
    if core_id > MAX_CPU_ID || super::validate_device_id(device_id).is_err() {
        return None;
    }
    let path = format!("/sys/devices/system/cpu/cpu{core_id}/cpufreq/scaling_cur_freq");
    let output = Command::new("adb")
        .args(["-s", device_id, "shell", "cat", &path])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let kilohertz = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(kilohertz / 1000)
}

fn ensure_authorized_device(device_id: &str) -> Result<(), String> {
    if super::adb_connected_devices()?
        .iter()
        .any(|device| device.id == device_id && device.authorized)
    {
        Ok(())
    } else {
        Err("Select an Android phone that is connected and authorized in ADB.".to_string())
    }
}

fn validate_preflight(resources: &super::DeviceResources) -> Result<(), String> {
    if resources.status != "available" {
        return Err("Could not read current phone health; CPU test is blocked.".to_string());
    }
    let temperature = resources
        .battery_temperature_celsius
        .ok_or_else(|| "Battery temperature is unavailable; CPU test is blocked.".to_string())?;
    if temperature >= START_TEMPERATURE_LIMIT_C {
        return Err(format!(
            "Let the phone cool below {START_TEMPERATURE_LIMIT_C:.0}°C before testing."
        ));
    }
    if !temperature.is_finite() || temperature < 0.0 {
        return Err("Battery temperature is invalid; CPU test is blocked.".to_string());
    }
    if resources.thermal_status.as_deref() != Some("Normal") {
        return Err("Android thermal status must be Normal before testing.".to_string());
    }
    if resources.battery_health.as_deref() != Some("Good") {
        return Err("Android battery health must be Good before testing.".to_string());
    }
    if resources
        .battery_percent
        .is_none_or(|battery| battery < MIN_START_BATTERY_PERCENT)
    {
        return Err(format!(
            "Battery must be at least {MIN_START_BATTERY_PERCENT}% before testing."
        ));
    }
    if resources
        .available_memory_mb
        .is_none_or(|memory| memory < MIN_START_MEMORY_MB)
    {
        return Err(format!(
            "Available memory must be at least {MIN_START_MEMORY_MB} MB before testing."
        ));
    }
    Ok(())
}

fn safety_stop_reason(resources: &super::DeviceResources) -> Option<String> {
    if resources.status != "available" {
        return Some("Phone telemetry became unavailable; the test was stopped.".to_string());
    }
    let temperature = match resources.battery_temperature_celsius {
        Some(temperature) => temperature,
        None => {
            return Some(
                "Battery temperature became unavailable; the test was stopped.".to_string(),
            );
        }
    };
    if !temperature.is_finite() || temperature < 0.0 {
        return Some("Battery temperature is invalid; the test was stopped.".to_string());
    }
    if temperature >= STOP_TEMPERATURE_LIMIT_C {
        return Some(format!(
            "Battery temperature reached {STOP_TEMPERATURE_LIMIT_C:.0}°C; the test was stopped."
        ));
    }
    if resources.thermal_status.as_deref() != Some("Normal") {
        return Some(
            "Android thermal status changed from Normal; the test was stopped.".to_string(),
        );
    }
    if resources.battery_health.as_deref() != Some("Good") {
        return Some(
            "Battery health is no longer reported as Good; the test was stopped.".to_string(),
        );
    }
    if resources
        .battery_percent
        .is_none_or(|battery| battery < STOP_BATTERY_PERCENT)
    {
        return Some("Battery fell below the 40% safety limit; the test was stopped.".to_string());
    }
    if resources
        .available_memory_mb
        .is_none_or(|memory| memory <= STOP_MEMORY_MB)
    {
        return Some("Available memory fell to 256 MB or less; the test was stopped.".to_string());
    }
    None
}

fn monitor_test(test: Arc<ThrottleTest>) {
    let started = Instant::now();
    let (duration_seconds, device_id, core_id) = match test.snapshot.lock() {
        Ok(snapshot) => (
            snapshot.duration_limit_seconds,
            snapshot.device_id.clone(),
            snapshot.core_id,
        ),
        Err(_) => return,
    };
    let duration = Duration::from_secs(u64::from(duration_seconds));
    let hard_deadline = duration + Duration::from_secs(3);
    let mut stop_reason = None;
    let mut deadline_reached = false;
    let mut termination_error_reported = false;

    loop {
        if test.cancelled.load(Ordering::Relaxed) {
            stop_reason = Some("Test cancelled by user.".to_string());
            if let Err(error) = terminate_child(&test) {
                stop_reason = Some(format!(
                    "Test cancelled, but stopping its ADB process failed: {error}"
                ));
            }
        }

        if stop_reason.is_none() {
            let resources = super::get_device_resources_blocking(device_id.clone());
            stop_reason = safety_stop_reason(&resources);
            let frequency = read_frequency_mhz(&device_id, core_id);
            if let Ok(mut snapshot) = test.snapshot.lock() {
                snapshot.elapsed_seconds = started.elapsed().as_secs();
                snapshot.current_frequency_mhz = frequency;
                snapshot.thermal_status = resources.thermal_status.clone();
                if let Some(temperature) = resources.battery_temperature_celsius {
                    snapshot.current_temperature_celsius = Some(temperature);
                    snapshot.peak_temperature_celsius = Some(
                        snapshot
                            .peak_temperature_celsius
                            .unwrap_or(temperature)
                            .max(temperature),
                    );
                }
            }
            if stop_reason.is_some() {
                let reason = stop_reason.take().unwrap_or_default();
                stop_reason = Some(match terminate_child(&test) {
                    Ok(()) => reason,
                    Err(error) => format!("{reason} Stopping its ADB process failed: {error}"),
                });
            }
        }

        if started.elapsed() >= hard_deadline {
            if !deadline_reached {
                if stop_reason.is_none() {
                    stop_reason = Some(
                        "The CPU worker exceeded its hard duration limit and was stopped."
                            .to_string(),
                    );
                }
                deadline_reached = true;
            }
            if let Err(error) = terminate_child(&test)
                && !termination_error_reported
            {
                if let Some(reason) = stop_reason.as_mut() {
                    reason.push_str(&format!(" Stopping its ADB process failed: {error}"));
                }
                termination_error_reported = true;
            }
        }

        let child_status = test
            .child
            .lock()
            .map_err(|_| "Throttling test process state is unavailable.".to_string())
            .and_then(|mut slot| {
                slot.as_mut()
                    .ok_or_else(|| "Throttling test process was already released.".to_string())?
                    .try_wait()
                    .map_err(|error| format!("Could not inspect CPU test process: {error}"))
            });
        match child_status {
            Ok(Some(status)) => {
                let (batches, output_message) = take_child_output(&test);
                let final_resources = super::get_device_resources_blocking(device_id.clone());
                let final_frequency = read_frequency_mhz(&device_id, core_id);
                let elapsed = started.elapsed();
                if let Ok(mut snapshot) = test.snapshot.lock() {
                    snapshot.elapsed_seconds = elapsed.as_secs();
                    snapshot.current_frequency_mhz = final_frequency;
                    snapshot.thermal_status = final_resources.thermal_status.clone();
                    if let Some(temperature) = final_resources.battery_temperature_celsius {
                        snapshot.current_temperature_celsius = Some(temperature);
                        snapshot.peak_temperature_celsius = Some(
                            snapshot
                                .peak_temperature_celsius
                                .unwrap_or(temperature)
                                .max(temperature),
                        );
                    }
                    snapshot.completed_batches = batches;
                    snapshot.batches_per_second =
                        batches.map(|count| count as f64 / elapsed.as_secs_f64().max(0.001));
                    snapshot.status = if test.cancelled.load(Ordering::Relaxed) {
                        "cancelled".to_string()
                    } else if stop_reason.is_some() {
                        "stopped".to_string()
                    } else if status.success() {
                        "completed".to_string()
                    } else {
                        "failed".to_string()
                    };
                    snapshot.message = stop_reason.or(output_message).or_else(|| {
                        (!status.success())
                            .then(|| format!("The bounded CPU worker exited with status {status}."))
                    });
                }
                return;
            }
            Ok(None) => {}
            Err(error) => {
                stop_reason = Some(error);
                if let Err(stop_error) = terminate_child(&test) {
                    stop_reason = Some(format!(
                        "{} Stopping its ADB process failed: {stop_error}",
                        stop_reason.unwrap_or_default()
                    ));
                }
            }
        }
        thread::sleep(Duration::from_secs(1));
    }
}

fn terminate_child(test: &ThrottleTest) -> Result<(), String> {
    let mut slot = test
        .child
        .lock()
        .map_err(|_| "Throttling test process state is unavailable.".to_string())?;
    let Some(child) = slot.as_mut() else {
        return Ok(());
    };
    match child.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => child
            .kill()
            .map_err(|error| format!("Could not terminate the ADB process: {error}")),
        Err(error) => child.kill().map_err(|kill_error| {
            format!("Process status failed ({error}) and termination failed ({kill_error})")
        }),
    }
}

fn take_child_output(test: &ThrottleTest) -> (Option<u64>, Option<String>) {
    let Ok(mut child) = test.child.lock() else {
        return (None, Some("Could not read CPU test output.".to_string()));
    };
    let Some(child) = child.take() else {
        return (
            None,
            Some("CPU test process was already released.".to_string()),
        );
    };
    match child.wait_with_output() {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let batches = stdout.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key == "batches")
                    .then(|| value.parse::<u64>().ok())
                    .flatten()
            });
            let stderr = String::from_utf8_lossy(&output.stderr);
            let message = (!output.status.success() && !stderr.trim().is_empty())
                .then(|| stderr.trim().to_string());
            (batches, message)
        }
        Err(error) => (
            None,
            Some(format!("Could not collect CPU test output: {error}")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::DeviceResources;

    fn normal_resources() -> DeviceResources {
        DeviceResources {
            device_id: "device-1".to_string(),
            battery_percent: Some(80),
            battery_temperature_celsius: Some(35.0),
            charging_source: Some("USB".to_string()),
            battery_health: Some("Good".to_string()),
            display_wake_state: Some("Awake".to_string()),
            cpu_load_average_1m: Some(0.1),
            available_memory_mb: Some(1024),
            thermal_status: Some("Normal".to_string()),
            status: "available",
            message: String::new(),
        }
    }

    #[test]
    fn parses_cpu_online_ranges_without_duplicates_or_unbounded_ranges() {
        assert_eq!(
            super::parse_online_cores("0-3,6-7\n"),
            Ok(vec![0, 1, 2, 3, 6, 7])
        );
        assert!(super::parse_online_cores("0-999\n").is_err());
        assert!(super::parse_online_cores("3-1\n").is_err());
        assert!(super::parse_online_cores("0,0\n").is_err());
    }

    #[test]
    fn limits_cpu_test_duration_to_five_through_fifteen_seconds() {
        assert!(super::validate_duration(4).is_err());
        assert!(super::validate_duration(5).is_ok());
        assert!(super::validate_duration(15).is_ok());
        assert!(super::validate_duration(16).is_err());
    }

    #[test]
    fn creates_a_single_core_affinity_mask() {
        assert_eq!(super::cpu_mask(0), Ok("1".to_string()));
        assert_eq!(super::cpu_mask(7), Ok("80".to_string()));
        assert_eq!(super::cpu_mask(63), Ok("8000000000000000".to_string()));
        assert!(super::cpu_mask(64).is_err());
    }

    #[test]
    fn preflight_requires_cool_healthy_device_with_headroom() {
        assert!(super::validate_preflight(&normal_resources()).is_ok());

        let mut hot = normal_resources();
        hot.battery_temperature_celsius = Some(40.0);
        assert!(super::validate_preflight(&hot).is_err());

        let mut warm = normal_resources();
        warm.thermal_status = Some("Light".to_string());
        assert!(super::validate_preflight(&warm).is_err());

        let mut unknown = normal_resources();
        unknown.battery_temperature_celsius = None;
        assert!(super::validate_preflight(&unknown).is_err());

        let mut low_battery = normal_resources();
        low_battery.battery_percent = Some(49);
        assert!(super::validate_preflight(&low_battery).is_err());

        let mut low_memory = normal_resources();
        low_memory.available_memory_mb = Some(511);
        assert!(super::validate_preflight(&low_memory).is_err());
    }

    #[test]
    fn safety_monitor_stops_when_temperature_or_thermal_status_rises() {
        assert_eq!(super::safety_stop_reason(&normal_resources()), None);

        let mut hot = normal_resources();
        hot.battery_temperature_celsius = Some(42.0);
        assert!(super::safety_stop_reason(&hot).is_some());

        let mut warm = normal_resources();
        warm.thermal_status = Some("Moderate".to_string());
        assert!(super::safety_stop_reason(&warm).is_some());

        let mut unknown = normal_resources();
        unknown.thermal_status = None;
        assert!(super::safety_stop_reason(&unknown).is_some());

        let mut unknown_temperature = normal_resources();
        unknown_temperature.battery_temperature_celsius = None;
        assert!(super::safety_stop_reason(&unknown_temperature).is_some());

        let mut invalid_temperature = normal_resources();
        invalid_temperature.battery_temperature_celsius = Some(f64::NAN);
        assert!(super::safety_stop_reason(&invalid_temperature).is_some());

        let mut low_memory = normal_resources();
        low_memory.available_memory_mb = Some(256);
        assert!(super::safety_stop_reason(&low_memory).is_some());
    }

    #[test]
    #[ignore = "requires ATSYNC_TEST_ANDROID_DEVICE and runs a bounded 5-second CPU sample"]
    fn authorized_android_short_cpu_test_completes_with_a_measured_result() {
        let device_id = std::env::var("ATSYNC_TEST_ANDROID_DEVICE")
            .expect("set ATSYNC_TEST_ANDROID_DEVICE to an authorized ADB serial");
        let manager = super::ThrottlingLabManager::default();
        manager
            .start(&device_id, 0, 5)
            .expect("safe 5-second single-core test should start");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);

        loop {
            let snapshot = manager
                .current()
                .expect("test state should remain available")
                .expect("test snapshot should exist");
            if snapshot.status != "running" {
                assert_eq!(snapshot.status, "completed", "{:?}", snapshot.message);
                assert!(
                    snapshot
                        .completed_batches
                        .is_some_and(|batches| batches > 0),
                    "the worker should return measured loop batches"
                );
                assert!(
                    snapshot.elapsed_seconds >= 4,
                    "the worker should run for approximately the requested five seconds"
                );
                break;
            }
            if std::time::Instant::now() >= deadline {
                let _ = manager.cancel();
                panic!("bounded phone test did not finish in time");
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}
