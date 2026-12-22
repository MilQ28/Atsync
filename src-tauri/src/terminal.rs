use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tauri::State;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TerminalMode {
    AdbShell,
    Fastboot,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct TerminalSnapshot {
    pub id: String,
    pub mode: TerminalMode,
    pub device_id: String,
    pub command: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub output: String,
}

#[derive(Clone, Default)]
pub struct TerminalManager {
    active: Arc<Mutex<Option<TerminalProcess>>>,
    next_id: Arc<AtomicU64>,
}

struct TerminalProcess {
    snapshot: TerminalSnapshot,
    child: Child,
    output: Arc<Mutex<String>>,
}

impl Drop for TerminalProcess {
    fn drop(&mut self) {
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
}

#[tauri::command]
pub fn start_terminal_command(
    manager: State<'_, TerminalManager>,
    mode: TerminalMode,
    device_id: String,
    command: String,
    confirmed: bool,
) -> Result<TerminalSnapshot, String> {
    let device_id = device_id.trim().to_string();
    super::validate_device_id(&device_id)?;
    let command = command.trim().to_string();
    if command.is_empty() {
        return Err("Enter a command.".to_string());
    }
    if command.contains('\n') || command.contains('\r') {
        return Err("Enter one terminal command at a time.".to_string());
    }
    if mode == TerminalMode::Fastboot && is_destructive_fastboot_command(&command) && !confirmed {
        return Err("Destructive fastboot commands require explicit confirmation.".to_string());
    }

    manager.start(mode, &device_id, &command)
}

#[tauri::command]
pub fn get_terminal_command(
    manager: State<'_, TerminalManager>,
) -> Result<Option<TerminalSnapshot>, String> {
    manager.current()
}

#[tauri::command]
pub fn cancel_terminal_command(
    manager: State<'_, TerminalManager>,
) -> Result<TerminalSnapshot, String> {
    manager.cancel()
}

impl TerminalManager {
    fn start(
        &self,
        mode: TerminalMode,
        device_id: &str,
        command: &str,
    ) -> Result<TerminalSnapshot, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "Terminal state is unavailable.".to_string())?;
        if let Some(process) = active.as_mut() {
            match process.child.try_wait() {
                Ok(None) => {
                    return Err("Finish or cancel the active terminal command first.".to_string());
                }
                Ok(Some(_)) => {
                    active.take();
                }
                Err(error) => {
                    return Err(format!(
                        "Could not check the active terminal command: {error}"
                    ));
                }
            }
        }

        let mut process = match mode {
            TerminalMode::AdbShell => {
                ensure_authorized_adb_device(device_id)?;
                Command::new("adb")
                    .args(["-s", device_id, "shell", command])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
            }
            TerminalMode::Fastboot => {
                let mut arguments = vec!["-s".to_string(), device_id.to_string()];
                arguments.extend(split_terminal_arguments(command)?);
                Command::new("fastboot")
                    .args(arguments)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
            }
        }
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                match mode {
                    TerminalMode::AdbShell => "ADB was not found on PATH.".to_string(),
                    TerminalMode::Fastboot => "fastboot was not found on PATH.".to_string(),
                }
            } else {
                format!("Could not start terminal command: {error}")
            }
        })?;

        let number = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let output = Arc::new(Mutex::new(String::new()));
        capture_pipes(&mut process, Arc::clone(&output));

        let snapshot = TerminalSnapshot {
            id: format!("terminal-{number}"),
            mode,
            device_id: device_id.to_string(),
            command: command.to_string(),
            status: "running".to_string(),
            exit_code: None,
            output: String::new(),
        };
        *active = Some(TerminalProcess {
            snapshot: snapshot.clone(),
            child: process,
            output,
        });
        Ok(snapshot)
    }

    fn current(&self) -> Result<Option<TerminalSnapshot>, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "Terminal state is unavailable.".to_string())?;
        let Some(process) = active.as_mut() else {
            return Ok(None);
        };
        match process.child.try_wait() {
            Ok(Some(status)) => {
                process.snapshot.status = if status.success() {
                    "completed".to_string()
                } else {
                    "failed".to_string()
                };
                process.snapshot.exit_code = status.code();
                process.snapshot.output = process
                    .output
                    .lock()
                    .map(|output| output.clone())
                    .unwrap_or_else(|_| String::new());
                Ok(Some(process.snapshot.clone()))
            }
            Ok(None) => {
                process.snapshot.output = process
                    .output
                    .lock()
                    .map(|output| output.clone())
                    .unwrap_or_else(|_| String::new());
                Ok(Some(process.snapshot.clone()))
            }
            Err(error) => Err(format!("Could not inspect terminal command: {error}")),
        }
    }

    fn cancel(&self) -> Result<TerminalSnapshot, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "Terminal state is unavailable.".to_string())?;
        let mut process = active
            .take()
            .ok_or_else(|| "No terminal command is active.".to_string())?;
        if process
            .child
            .try_wait()
            .map_err(|error| format!("Could not inspect terminal command: {error}"))?
            .is_none()
        {
            process
                .child
                .kill()
                .map_err(|error| format!("Could not cancel terminal command: {error}"))?;
            let status = process
                .child
                .wait()
                .map_err(|error| format!("Could not confirm terminal cancellation: {error}"))?;
            process.snapshot.exit_code = status.code();
        }
        process.snapshot.status = "cancelled".to_string();
        process.snapshot.output = process
            .output
            .lock()
            .map(|output| output.clone())
            .unwrap_or_else(|_| String::new());
        Ok(process.snapshot.clone())
    }
}

fn capture_pipes(process: &mut Child, output: Arc<Mutex<String>>) {
    if let Some(stdout) = process.stdout.take() {
        let target = Arc::clone(&output);
        std::thread::spawn(move || {
            append_lines(target, stdout);
        });
    }
    if let Some(stderr) = process.stderr.take() {
        let target = Arc::clone(&output);
        std::thread::spawn(move || {
            append_lines(target, stderr);
        });
    }
}

fn append_lines<R: Read>(target: Arc<Mutex<String>>, mut reader: R) {
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => {
                if let Ok(text) = std::str::from_utf8(&buffer[..length])
                    && let Ok(mut output) = target.lock()
                {
                    output.push_str(text);
                }
            }
            Err(_) => break,
        }
    }
}

fn ensure_authorized_adb_device(device_id: &str) -> Result<(), String> {
    let output = Command::new("adb")
        .args(["devices"])
        .output()
        .map_err(|error| format!("Could not start ADB: {error}"))?;
    if !output.status.success() {
        return Err("ADB device discovery failed.".to_string());
    }
    if super::parse_devices(&String::from_utf8_lossy(&output.stdout))
        .iter()
        .any(|device| device.id == device_id && device.authorized)
    {
        Ok(())
    } else {
        Err("The selected Android device is not currently authorized in ADB.".to_string())
    }
}

pub fn is_destructive_fastboot_command(command: &str) -> bool {
    let lower = command.trim().to_ascii_lowercase();
    let first = lower.split_whitespace().next().unwrap_or("");
    matches!(first, "flash" | "erase" | "format")
}

fn split_terminal_arguments(command: &str) -> Result<Vec<String>, String> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escape = false;
    for character in command.chars() {
        if escape {
            current.push(character);
            escape = false;
        } else if character == '\\' {
            escape = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character.is_whitespace() && !quoted {
            if !current.is_empty() {
                arguments.push(std::mem::take(&mut current));
            }
        } else {
            current.push(character);
        }
    }
    if quoted {
        return Err("Fastboot command has an unterminated quote.".to_string());
    }
    if escape {
        return Err("Fastboot command has a trailing escape.".to_string());
    }
    if current.is_empty() && arguments.is_empty() {
        return Err("Enter a fastboot command.".to_string());
    }
    if !current.is_empty() {
        arguments.push(current);
    }
    Ok(arguments)
}

#[cfg(test)]
mod tests {
    #[test]
    fn fastboot_destructive_commands_require_confirmation() {
        assert!(super::is_destructive_fastboot_command(
            "flash boot boot.img"
        ));
        assert!(super::is_destructive_fastboot_command("erase userdata"));
        assert!(super::is_destructive_fastboot_command("format cache"));
        assert!(!super::is_destructive_fastboot_command("getvar all"));
    }

    #[test]
    fn fastboot_arguments_honor_quotes_and_backslashes() {
        assert_eq!(
            super::split_terminal_arguments("oem fwversion \"release 1\"").unwrap(),
            ["oem", "fwversion", "release 1"]
        );
    }
}
