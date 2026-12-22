use serde::Serialize;
use std::{
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

#[derive(Clone, Default)]
pub(crate) struct ScreenSessionManager {
    active: Arc<Mutex<Option<ScreenProcess>>>,
}

struct ScreenProcess {
    device_id: String,
    child: Child,
}

impl Drop for ScreenProcess {
    fn drop(&mut self) {
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                if let Err(error) = self.child.kill() {
                    eprintln!("Could not stop scrcpy during cleanup: {error}");
                }
                if let Err(error) = self.child.wait() {
                    eprintln!("Could not reap scrcpy during cleanup: {error}");
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ScreenSessionSnapshot {
    device_id: String,
    status: String,
    message: Option<String>,
}

impl ScreenSessionManager {
    pub(crate) fn start(&self, device_id: &str) -> Result<ScreenSessionSnapshot, String> {
        super::validate_device_id(device_id)?;
        let devices = super::adb_connected_devices()?;
        ensure_authorized_device(device_id, &devices)?;
        let arguments = scrcpy_arguments(device_id)?;

        let mut active = self
            .active
            .lock()
            .map_err(|_| "Screen session state is unavailable.".to_string())?;
        if let Some(session) = active.as_mut() {
            match session.child.try_wait() {
                Ok(None) => {
                    return Err(format!(
                        "A screen session is already running for {}. Stop it before selecting another phone.",
                        session.device_id
                    ));
                }
                Ok(Some(_)) => {
                    active.take();
                }
                Err(error) => {
                    return Err(format!(
                        "Could not check the current scrcpy session: {error}"
                    ));
                }
            }
        }

        let child = Command::new("scrcpy")
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    "scrcpy was not found. Install scrcpy, restart ATSYNC, and try again."
                        .to_string()
                } else {
                    format!("Could not start scrcpy: {error}")
                }
            })?;

        let mut session = ScreenProcess {
            device_id: device_id.to_string(),
            child,
        };
        thread::sleep(Duration::from_millis(250));
        if let Some(status) = session
            .child
            .try_wait()
            .map_err(|error| format!("Could not check scrcpy startup: {error}"))?
        {
            return Err(scrcpy_exit_message(status));
        }

        *active = Some(session);
        Ok(ScreenSessionSnapshot {
            device_id: device_id.to_string(),
            status: "running".to_string(),
            message: None,
        })
    }

    pub(crate) fn current(&self) -> Result<Option<ScreenSessionSnapshot>, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "Screen session state is unavailable.".to_string())?;
        let Some(session) = active.as_mut() else {
            return Ok(None);
        };
        match session.child.try_wait() {
            Ok(None) => Ok(Some(ScreenSessionSnapshot {
                device_id: session.device_id.clone(),
                status: "running".to_string(),
                message: None,
            })),
            Ok(Some(status)) => {
                let snapshot = ScreenSessionSnapshot {
                    device_id: session.device_id.clone(),
                    status: "stopped".to_string(),
                    message: Some(scrcpy_exit_message(status)),
                };
                active.take();
                Ok(Some(snapshot))
            }
            Err(error) => Err(format!("Could not check the scrcpy session: {error}")),
        }
    }

    pub(crate) fn stop(&self) -> Result<ScreenSessionSnapshot, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "Screen session state is unavailable.".to_string())?;
        let mut session = active
            .take()
            .ok_or_else(|| "No screen session is currently active.".to_string())?;
        if session
            .child
            .try_wait()
            .map_err(|error| format!("Could not check scrcpy before stopping: {error}"))?
            .is_none()
        {
            session
                .child
                .kill()
                .map_err(|error| format!("Could not stop scrcpy: {error}"))?;
            session
                .child
                .wait()
                .map_err(|error| format!("Could not confirm scrcpy stopped: {error}"))?;
        }
        Ok(ScreenSessionSnapshot {
            device_id: session.device_id.clone(),
            status: "stopped".to_string(),
            message: None,
        })
    }
}

fn scrcpy_arguments(device_id: &str) -> Result<[String; 2], String> {
    super::validate_device_id(device_id)?;
    if device_id.starts_with('-') {
        return Err("Invalid Android device identifier.".to_string());
    }
    Ok(["--serial".to_string(), device_id.to_string()])
}

fn ensure_authorized_device(
    device_id: &str,
    devices: &[super::AndroidDevice],
) -> Result<(), String> {
    match devices.iter().find(|device| device.id == device_id) {
        Some(device) if device.authorized && device.connection_state == "device" => Ok(()),
        Some(_) => Err("The selected Android device is not authorized for ADB.".to_string()),
        None => Err("The selected Android device is no longer connected.".to_string()),
    }
}

fn scrcpy_exit_message(status: ExitStatus) -> String {
    format!(
        "scrcpy exited during startup or the active session ({}). Check the device connection and scrcpy compatibility.",
        status
    )
}

#[cfg(test)]
mod tests {
    use super::{ScreenSessionManager, ensure_authorized_device, scrcpy_arguments};
    use crate::AndroidDevice;

    fn device(id: &str, connection_state: &str) -> AndroidDevice {
        AndroidDevice {
            id: id.to_string(),
            connection_state: connection_state.to_string(),
            authorized: connection_state == "device",
            model: None,
            product: None,
            compute_supported: false,
            compute_message: String::new(),
            capabilities: None,
            first_seen_ms: None,
            last_seen_ms: None,
        }
    }

    #[test]
    fn scrcpy_is_scoped_to_the_selected_device() {
        assert_eq!(
            scrcpy_arguments("usb:1-1").expect("valid device id"),
            ["--serial".to_string(), "usb:1-1".to_string()]
        );
    }

    #[test]
    fn rejects_command_like_device_identifiers() {
        assert!(scrcpy_arguments("--help").is_err());
        assert!(scrcpy_arguments("phone one").is_err());
    }

    #[test]
    fn screen_session_requires_the_selected_device_to_be_authorized() {
        let devices = vec![
            device("authorized", "device"),
            device("pending", "unauthorized"),
        ];
        assert!(ensure_authorized_device("authorized", &devices).is_ok());
        assert!(ensure_authorized_device("pending", &devices).is_err());
        assert!(ensure_authorized_device("missing", &devices).is_err());
    }

    #[test]
    #[ignore = "requires scrcpy and ATSYNC_TEST_ANDROID_DEVICE; opens a visible screen window"]
    fn scrcpy_session_starts_and_stops_on_the_selected_device() {
        let device_id = std::env::var("ATSYNC_TEST_ANDROID_DEVICE")
            .expect("set ATSYNC_TEST_ANDROID_DEVICE to an authorized device id");
        let manager = ScreenSessionManager::default();
        let started = manager
            .start(&device_id)
            .expect("scrcpy should start for the authorized device");
        assert_eq!(started.device_id, device_id);
        assert_eq!(started.status, "running");

        std::thread::sleep(std::time::Duration::from_secs(2));
        assert_eq!(
            manager
                .current()
                .expect("session status should be readable")
                .expect("screen session should still be active")
                .status,
            "running"
        );
        assert_eq!(
            manager.stop().expect("scrcpy should stop").status,
            "stopped"
        );
        assert!(
            manager
                .current()
                .expect("state should be readable")
                .is_none()
        );
    }
}
