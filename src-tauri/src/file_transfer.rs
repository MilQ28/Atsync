use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};
use tauri::State;

const SHARED_STORAGE_ROOT: &str = "/sdcard";
const TRANSFER_POLL_INTERVAL: Duration = Duration::from_millis(250);
const MAX_RETAINED_TRANSFERS: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Push,
    Pull,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TransferPreview {
    pub direction: TransferDirection,
    pub source: String,
    pub destination: String,
    pub size_bytes: u64,
    pub destination_exists: bool,
    pub destination_size_bytes: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TransferSnapshot {
    pub id: String,
    pub direction: TransferDirection,
    pub status: TransferStatus,
    pub source: String,
    pub destination: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub percentage: u8,
    pub stage: String,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct TransferManager {
    state: Arc<Mutex<TransferState>>,
    next_id: Arc<AtomicU64>,
}

#[derive(Default)]
struct TransferState {
    transfers: HashMap<String, ManagedTransfer>,
}

struct ManagedTransfer {
    snapshot: TransferSnapshot,
    cancellation: Arc<AtomicBool>,
}

enum TransferFailure {
    Cancelled,
    Failed(String),
}

struct TransferOperation<'a> {
    manager: &'a TransferManager,
    transfer_id: &'a str,
    device_id: &'a str,
    direction: TransferDirection,
    local_path: Option<&'a str>,
    remote_path: &'a str,
    overwrite_confirmed: bool,
    cancellation: &'a AtomicBool,
}

#[tauri::command]
pub fn list_remote_files(device_id: String, path: String) -> Result<Vec<RemoteEntry>, String> {
    validate_device(&device_id)?;
    validate_remote_path(&path)?;
    let directory = resolve_remote_directory(&device_id, &path)?;
    let quoted_directory = shell_quote(&directory);
    let script = format!(
        "find {quoted_directory} -mindepth 1 -maxdepth 1 \\( -type f -o -type d \\) -exec sh -c 'for path do if [ -L \"$path\" ]; then continue; fi; name=${{path##*/}}; if [ -f \"$path\" ]; then size=$(stat -c %s \"$path\") || exit 31; printf \"F\\000%s\\000%s\\000\" \"$name\" \"$size\"; elif [ -d \"$path\" ]; then printf \"D\\000%s\\0000\\000\" \"$name\"; fi; done' sh {{}} +"
    );
    let output = run_remote_shell(&device_id, &script)?;
    parse_remote_entries(&output.stdout, &path)
}

#[tauri::command]
pub fn preview_file_transfer(
    device_id: String,
    direction: TransferDirection,
    local_path: Option<String>,
    remote_path: String,
) -> Result<TransferPreview, String> {
    validate_device(&device_id)?;
    validate_remote_path(&remote_path)?;

    match direction {
        TransferDirection::Push => {
            let local_path = required_local_path(local_path.as_deref())?;
            let local_metadata = regular_file_metadata(local_path)?;
            let (_, destination_size) = inspect_remote_destination(&device_id, &remote_path)?;
            Ok(TransferPreview {
                direction,
                source: local_path.display().to_string(),
                destination: remote_path,
                size_bytes: local_metadata.len(),
                destination_exists: destination_size.is_some(),
                destination_size_bytes: destination_size,
            })
        }
        TransferDirection::Pull => {
            let local_path = required_local_path(local_path.as_deref())?;
            validate_local_destination(local_path)?;
            let (_, size_bytes) = inspect_remote_file(&device_id, &remote_path)?;
            let (destination_exists, destination_size_bytes) =
                inspect_local_destination(local_path)?;
            Ok(TransferPreview {
                direction,
                source: remote_path,
                destination: local_path.display().to_string(),
                size_bytes,
                destination_exists,
                destination_size_bytes,
            })
        }
    }
}

#[tauri::command]
pub fn start_file_transfer(
    state: State<'_, TransferManager>,
    device_id: String,
    direction: TransferDirection,
    local_path: Option<String>,
    remote_path: String,
    confirmed: bool,
    overwrite_confirmed: bool,
) -> Result<String, String> {
    if !confirmed {
        return Err("The file transfer must be confirmed before it can start.".into());
    }

    let preview = preview_file_transfer(
        device_id.clone(),
        direction,
        local_path.clone(),
        remote_path.clone(),
    )?;
    if preview.destination_exists && !overwrite_confirmed {
        return Err(
            "The destination already exists; confirm replacement in the preview first.".into(),
        );
    }

    let manager = state.inner().clone();
    let transfer_number = manager.next_id.fetch_add(1, Ordering::Relaxed) + 1;
    let id = format!("transfer-{transfer_number}");
    let cancellation = Arc::new(AtomicBool::new(false));
    let snapshot = TransferSnapshot {
        id: id.clone(),
        direction,
        status: TransferStatus::Running,
        source: preview.source.clone(),
        destination: preview.destination.clone(),
        total_bytes: preview.size_bytes,
        transferred_bytes: 0,
        percentage: 0,
        stage: "Preparing".into(),
        error: None,
    };

    {
        let mut state = manager
            .state
            .lock()
            .map_err(|_| "File transfer state is unavailable.".to_string())?;
        if state
            .transfers
            .values()
            .any(|transfer| transfer.snapshot.status == TransferStatus::Running)
        {
            return Err("Another file transfer is already running.".into());
        }
        prune_completed_transfers(&mut state);
        state.transfers.insert(
            id.clone(),
            ManagedTransfer {
                snapshot,
                cancellation: Arc::clone(&cancellation),
            },
        );
    }

    let transfer_id = id.clone();
    let worker_manager = manager.clone();
    let worker = thread::Builder::new()
        .name(format!("atsync-{id}"))
        .spawn(move || {
            let result = perform_transfer(TransferOperation {
                manager: &worker_manager,
                transfer_id: &transfer_id,
                device_id: &device_id,
                direction,
                local_path: local_path.as_deref(),
                remote_path: &remote_path,
                overwrite_confirmed,
                cancellation: &cancellation,
            });
            finish_transfer(&worker_manager, &transfer_id, result);
        });

    if let Err(error) = worker {
        if let Ok(mut state) = manager.state.lock() {
            state.transfers.remove(&id);
        }
        return Err(format!("Could not start the file transfer: {error}"));
    }

    Ok(id)
}

#[tauri::command]
pub fn get_file_transfer(
    state: State<'_, TransferManager>,
    transfer_id: String,
) -> Result<Option<TransferSnapshot>, String> {
    let state = state
        .state
        .lock()
        .map_err(|_| "File transfer state is unavailable.".to_string())?;
    Ok(state
        .transfers
        .get(&transfer_id)
        .map(|transfer| transfer.snapshot.clone()))
}

#[tauri::command]
pub fn cancel_file_transfer(
    state: State<'_, TransferManager>,
    transfer_id: String,
) -> Result<(), String> {
    let state = state
        .state
        .lock()
        .map_err(|_| "File transfer state is unavailable.".to_string())?;
    let transfer = state
        .transfers
        .get(&transfer_id)
        .ok_or_else(|| "The file transfer was not found.".to_string())?;
    if transfer.snapshot.status != TransferStatus::Running {
        return Err("The file transfer is no longer running.".into());
    }
    transfer.cancellation.store(true, Ordering::Release);
    Ok(())
}

fn perform_transfer(operation: TransferOperation<'_>) -> Result<(), TransferFailure> {
    let TransferOperation {
        manager,
        transfer_id,
        device_id,
        direction,
        local_path,
        remote_path,
        overwrite_confirmed,
        cancellation,
    } = operation;
    validate_device(device_id).map_err(TransferFailure::Failed)?;
    match direction {
        TransferDirection::Push => {
            let local_path = required_local_path(local_path).map_err(TransferFailure::Failed)?;
            let (destination, destination_size) =
                inspect_remote_destination(device_id, remote_path)
                    .map_err(TransferFailure::Failed)?;
            if destination_size.is_some() && !overwrite_confirmed {
                return Err(TransferFailure::Failed(
                    "The destination appeared after preview; replacement was not confirmed.".into(),
                ));
            }
            let local_size = regular_file_metadata(local_path)
                .map_err(TransferFailure::Failed)?
                .len();
            update_stage(manager, transfer_id, "Checking local checksum")
                .map_err(TransferFailure::Failed)?;
            let expected_hash = hash_local_file(local_path, cancellation)?;
            let temporary_path = remote_temporary_path(&destination, transfer_id);
            if remote_path_exists(device_id, &temporary_path).map_err(TransferFailure::Failed)? {
                return Err(TransferFailure::Failed(
                    "A temporary destination already exists; no file was changed.".into(),
                ));
            }

            let transfer_result = copy_to_remote(
                manager,
                transfer_id,
                device_id,
                local_path,
                &temporary_path,
                local_size,
                cancellation,
            )
            .and_then(|()| {
                check_not_cancelled(cancellation)?;
                update_stage(manager, transfer_id, "Verifying checksum")
                    .map_err(TransferFailure::Failed)?;
                let remote_hash =
                    hash_remote_file(device_id, &temporary_path, cancellation)?;
                if remote_hash != expected_hash {
                    return Err(TransferFailure::Failed(format!(
                        "Checksum mismatch for the staged Android file; expected {expected_hash}, received {remote_hash}."
                    )));
                }
                check_not_cancelled(cancellation)?;
                update_stage(manager, transfer_id, "Saving verified file")
                    .map_err(TransferFailure::Failed)?;
                commit_remote_file(
                    device_id,
                    &temporary_path,
                    &destination,
                    transfer_id,
                    overwrite_confirmed,
                )
                .map_err(TransferFailure::Failed)
            });

            if transfer_result.is_err() {
                let cleanup = remove_remote_file(device_id, &temporary_path);
                return match (transfer_result, cleanup) {
                    (Err(TransferFailure::Cancelled), Ok(())) => Err(TransferFailure::Cancelled),
                    (Err(TransferFailure::Cancelled), Err(cleanup_error)) => {
                        Err(TransferFailure::Failed(format!(
                            "Transfer cancelled, but the temporary Android file could not be removed: {cleanup_error}"
                        )))
                    }
                    (Err(TransferFailure::Failed(error)), Ok(())) => {
                        Err(TransferFailure::Failed(error))
                    }
                    (Err(TransferFailure::Failed(error)), Err(cleanup_error)) => {
                        Err(TransferFailure::Failed(format!(
                            "{error} Temporary Android file cleanup also failed: {cleanup_error}"
                        )))
                    }
                    (Ok(()), _) => Ok(()),
                };
            }
            Ok(())
        }
        TransferDirection::Pull => {
            let local_path = required_local_path(local_path).map_err(TransferFailure::Failed)?;
            validate_local_destination(local_path).map_err(TransferFailure::Failed)?;
            let (source, total_bytes) =
                inspect_remote_file(device_id, remote_path).map_err(TransferFailure::Failed)?;
            let (destination_exists, _) =
                inspect_local_destination(local_path).map_err(TransferFailure::Failed)?;
            if destination_exists && !overwrite_confirmed {
                return Err(TransferFailure::Failed(
                    "The local destination appeared after preview; replacement was not confirmed."
                        .into(),
                ));
            }
            update_stage(manager, transfer_id, "Checking phone checksum")
                .map_err(TransferFailure::Failed)?;
            let expected_hash = hash_remote_file(device_id, &source, cancellation)?;
            let temporary_path = local_temporary_path(local_path, transfer_id);
            let temporary_file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary_path)
                .map_err(|error| {
                    TransferFailure::Failed(format!(
                        "Could not create a temporary file beside the selected destination: {error}"
                    ))
                })?;
            drop(temporary_file);

            let transfer_result = copy_from_remote(
                manager,
                transfer_id,
                device_id,
                &source,
                &temporary_path,
                total_bytes,
                cancellation,
            )
            .and_then(|()| {
                check_not_cancelled(cancellation)?;
                update_stage(manager, transfer_id, "Verifying checksum")
                    .map_err(TransferFailure::Failed)?;
                let actual_hash = hash_local_file(&temporary_path, cancellation)?;
                if actual_hash != expected_hash {
                    return Err(TransferFailure::Failed(format!(
                        "Checksum mismatch for the downloaded file; expected {expected_hash}, received {actual_hash}."
                    )));
                }
                check_not_cancelled(cancellation)?;
                update_stage(manager, transfer_id, "Saving verified file")
                    .map_err(TransferFailure::Failed)?;
                commit_local_file(
                    &temporary_path,
                    local_path,
                    transfer_id,
                    overwrite_confirmed,
                )
                .map_err(TransferFailure::Failed)
            });

            if transfer_result.is_err() {
                let cleanup = remove_local_file(&temporary_path);
                return match (transfer_result, cleanup) {
                    (Err(TransferFailure::Cancelled), Ok(())) => Err(TransferFailure::Cancelled),
                    (Err(TransferFailure::Cancelled), Err(cleanup_error)) => {
                        Err(TransferFailure::Failed(format!(
                            "Transfer cancelled, but the temporary local file could not be removed: {cleanup_error}"
                        )))
                    }
                    (Err(TransferFailure::Failed(error)), Ok(())) => {
                        Err(TransferFailure::Failed(error))
                    }
                    (Err(TransferFailure::Failed(error)), Err(cleanup_error)) => {
                        Err(TransferFailure::Failed(format!(
                            "{error} Temporary local file cleanup also failed: {cleanup_error}"
                        )))
                    }
                    (Ok(()), _) => Ok(()),
                };
            }
            Ok(())
        }
    }
}

fn copy_to_remote(
    manager: &TransferManager,
    transfer_id: &str,
    device_id: &str,
    local_path: &Path,
    temporary_path: &str,
    total_bytes: u64,
    cancellation: &AtomicBool,
) -> Result<(), TransferFailure> {
    let mut command = Command::new("adb");
    command
        .args(["-s", device_id, "push"])
        .arg(local_path)
        .arg(temporary_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command
        .spawn()
        .map_err(|error| TransferFailure::Failed(format!("Could not start ADB push: {error}")))?;
    let device_id = device_id.to_string();
    let temporary_path = temporary_path.to_string();
    monitor_copy(
        manager,
        transfer_id,
        child,
        total_bytes,
        cancellation,
        move || remote_file_size(&device_id, &temporary_path).unwrap_or(0),
        "Copying to Android",
    )
}

fn copy_from_remote(
    manager: &TransferManager,
    transfer_id: &str,
    device_id: &str,
    remote_path: &str,
    temporary_path: &Path,
    total_bytes: u64,
    cancellation: &AtomicBool,
) -> Result<(), TransferFailure> {
    let mut command = Command::new("adb");
    command
        .args(["-s", device_id, "pull", remote_path])
        .arg(temporary_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command
        .spawn()
        .map_err(|error| TransferFailure::Failed(format!("Could not start ADB pull: {error}")))?;
    let temporary_path = temporary_path.to_path_buf();
    monitor_copy(
        manager,
        transfer_id,
        child,
        total_bytes,
        cancellation,
        move || {
            fs::metadata(&temporary_path)
                .map(|metadata| metadata.len())
                .unwrap_or(0)
        },
        "Copying to PC",
    )
}

fn monitor_copy(
    manager: &TransferManager,
    transfer_id: &str,
    mut child: Child,
    total_bytes: u64,
    cancellation: &AtomicBool,
    mut copied_bytes: impl FnMut() -> u64,
    stage: &str,
) -> Result<(), TransferFailure> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| TransferFailure::Failed("ADB transfer output was not available.".into()))?;
    let stderr = child.stderr.take().ok_or_else(|| {
        TransferFailure::Failed("ADB transfer error output was not available.".into())
    })?;
    let stdout_reader = thread::spawn(move || read_process_output(stdout));
    let stderr_reader = thread::spawn(move || read_process_output(stderr));

    loop {
        if cancellation.load(Ordering::Acquire) {
            let cleanup_errors = stop_and_collect(&mut child, stdout_reader, stderr_reader);
            return if cleanup_errors.is_empty() {
                Err(TransferFailure::Cancelled)
            } else {
                Err(TransferFailure::Failed(format!(
                    "Transfer cancellation did not stop cleanly: {}",
                    cleanup_errors.join("; ")
                )))
            };
        }

        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = join_process_output(stdout_reader)?;
                let stderr = join_process_output(stderr_reader)?;
                if status.success() {
                    let transferred = copied_bytes().min(total_bytes);
                    update_progress(manager, transfer_id, transferred, total_bytes, stage)
                        .map_err(TransferFailure::Failed)?;
                    return Ok(());
                }
                return Err(TransferFailure::Failed(adb_process_error(
                    &format!(
                        "ADB transfer failed (exit code {})",
                        status
                            .code()
                            .map_or_else(|| "unknown".into(), |code| code.to_string())
                    ),
                    &stdout,
                    &stderr,
                )));
            }
            Ok(None) => {}
            Err(error) => {
                let cleanup_errors = stop_and_collect(&mut child, stdout_reader, stderr_reader);
                let cleanup = if cleanup_errors.is_empty() {
                    String::new()
                } else {
                    format!(" Cleanup failed: {}", cleanup_errors.join("; "))
                };
                return Err(TransferFailure::Failed(format!(
                    "Could not inspect the ADB transfer process: {error}.{cleanup}"
                )));
            }
        }

        let transferred = copied_bytes().min(total_bytes);
        if let Err(error) = update_progress(manager, transfer_id, transferred, total_bytes, stage) {
            let cleanup_errors = stop_and_collect(&mut child, stdout_reader, stderr_reader);
            let cleanup = if cleanup_errors.is_empty() {
                String::new()
            } else {
                format!(" Cleanup failed: {}", cleanup_errors.join("; "))
            };
            return Err(TransferFailure::Failed(format!("{error}.{cleanup}")));
        }
        thread::sleep(TRANSFER_POLL_INTERVAL);
    }
}

fn read_process_output(mut reader: impl Read) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    reader
        .read_to_end(&mut output)
        .map_err(|error| format!("Could not read ADB output: {error}"))?;
    Ok(output)
}

fn join_process_output(
    reader: thread::JoinHandle<Result<Vec<u8>, String>>,
) -> Result<Vec<u8>, TransferFailure> {
    reader
        .join()
        .map_err(|_| TransferFailure::Failed("Could not collect ADB transfer output.".into()))?
        .map_err(TransferFailure::Failed)
}

fn run_remote_shell_cancellable(
    device_id: &str,
    script: &str,
    cancellation: &AtomicBool,
) -> Result<Vec<u8>, TransferFailure> {
    let mut child = Command::new("adb")
        .args(["-s", device_id, "exec-out", "sh", "-c", script])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            TransferFailure::Failed(format!("Could not start Android checksum: {error}"))
        })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        TransferFailure::Failed("Android checksum output was not available.".into())
    })?;
    let stderr = child.stderr.take().ok_or_else(|| {
        TransferFailure::Failed("Android checksum error output was not available.".into())
    })?;
    let stdout_reader = thread::spawn(move || read_process_output(stdout));
    let stderr_reader = thread::spawn(move || read_process_output(stderr));

    loop {
        if cancellation.load(Ordering::Acquire) {
            let cleanup_errors = stop_and_collect(&mut child, stdout_reader, stderr_reader);
            return if cleanup_errors.is_empty() {
                Err(TransferFailure::Cancelled)
            } else {
                Err(TransferFailure::Failed(format!(
                    "Cancellation was requested, but the Android checksum process did not stop cleanly: {}",
                    cleanup_errors.join("; ")
                )))
            };
        }

        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = join_process_output(stdout_reader)?;
                let stderr = join_process_output(stderr_reader)?;
                if status.success() {
                    return Ok(stdout);
                }
                return Err(TransferFailure::Failed(adb_process_error(
                    &format!(
                        "Android checksum failed (exit code {})",
                        status
                            .code()
                            .map_or_else(|| "unknown".into(), |code| code.to_string())
                    ),
                    &stdout,
                    &stderr,
                )));
            }
            Ok(None) => thread::sleep(TRANSFER_POLL_INTERVAL),
            Err(error) => {
                let cleanup_errors = stop_and_collect(&mut child, stdout_reader, stderr_reader);
                let cleanup = if cleanup_errors.is_empty() {
                    String::new()
                } else {
                    format!(" Cleanup failed: {}", cleanup_errors.join("; "))
                };
                return Err(TransferFailure::Failed(format!(
                    "Could not inspect the Android checksum process: {error}.{cleanup}"
                )));
            }
        }
    }
}

fn stop_child(child: &mut Child) -> Result<(), String> {
    match child.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => stop_running_child(child),
        Err(inspect_error) => stop_running_child(child).map_err(|stop_error| {
            format!("Could not inspect process ({inspect_error}); {stop_error}")
        }),
    }
}

fn stop_running_child(child: &mut Child) -> Result<(), String> {
    match child.kill() {
        Ok(()) => child
            .wait()
            .map(|_| ())
            .map_err(|error| format!("Could not reap stopped process: {error}")),
        Err(kill_error) => child.wait().map(|_| ()).map_err(|wait_error| {
            format!("Could not stop process ({kill_error}) or wait for it ({wait_error})")
        }),
    }
}

fn stop_and_collect(
    child: &mut Child,
    stdout_reader: thread::JoinHandle<Result<Vec<u8>, String>>,
    stderr_reader: thread::JoinHandle<Result<Vec<u8>, String>>,
) -> Vec<String> {
    let mut errors = Vec::new();
    if let Err(error) = stop_child(child) {
        errors.push(error);
    }
    if let Err(TransferFailure::Failed(error)) = join_process_output(stdout_reader) {
        errors.push(error);
    }
    if let Err(TransferFailure::Failed(error)) = join_process_output(stderr_reader) {
        errors.push(error);
    }
    errors
}

fn update_progress(
    manager: &TransferManager,
    transfer_id: &str,
    transferred_bytes: u64,
    total_bytes: u64,
    stage: &str,
) -> Result<(), String> {
    let mut state = manager
        .state
        .lock()
        .map_err(|_| "File transfer state is unavailable.".to_string())?;
    let snapshot = state
        .transfers
        .get_mut(transfer_id)
        .ok_or_else(|| "The file transfer state disappeared.".to_string())?;
    snapshot.snapshot.transferred_bytes = transferred_bytes.min(total_bytes);
    snapshot.snapshot.percentage = if total_bytes == 0 {
        0
    } else {
        ((u128::from(transferred_bytes.min(total_bytes)) * 100) / u128::from(total_bytes)).min(99)
            as u8
    };
    snapshot.snapshot.stage = stage.into();
    Ok(())
}

fn update_stage(manager: &TransferManager, transfer_id: &str, stage: &str) -> Result<(), String> {
    let mut state = manager
        .state
        .lock()
        .map_err(|_| "File transfer state is unavailable.".to_string())?;
    let snapshot = state
        .transfers
        .get_mut(transfer_id)
        .ok_or_else(|| "The file transfer state disappeared.".to_string())?;
    snapshot.snapshot.stage = stage.into();
    Ok(())
}

fn finish_transfer(
    manager: &TransferManager,
    transfer_id: &str,
    result: Result<(), TransferFailure>,
) {
    let mut state = match manager.state.lock() {
        Ok(state) => state,
        Err(_) => {
            eprintln!("ATSYNC could not record the final state for transfer {transfer_id}.");
            return;
        }
    };
    let Some(transfer) = state.transfers.get_mut(transfer_id) else {
        eprintln!("ATSYNC lost the state record for transfer {transfer_id}.");
        return;
    };
    match result {
        Ok(()) => {
            transfer.snapshot.status = TransferStatus::Completed;
            transfer.snapshot.transferred_bytes = transfer.snapshot.total_bytes;
            transfer.snapshot.percentage = 100;
            transfer.snapshot.stage = "Completed".into();
            transfer.snapshot.error = None;
        }
        Err(TransferFailure::Cancelled) => {
            transfer.snapshot.status = TransferStatus::Cancelled;
            transfer.snapshot.stage = "Cancelled".into();
            transfer.snapshot.error = None;
        }
        Err(TransferFailure::Failed(error)) => {
            transfer.snapshot.status = TransferStatus::Failed;
            transfer.snapshot.stage = "Failed".into();
            transfer.snapshot.error = Some(error);
        }
    }
}

fn prune_completed_transfers(state: &mut TransferState) {
    let completed = state
        .transfers
        .iter()
        .filter(|(_, transfer)| transfer.snapshot.status != TransferStatus::Running)
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    if completed.len() >= MAX_RETAINED_TRANSFERS {
        for id in completed
            .into_iter()
            .take(state.transfers.len().saturating_sub(MAX_RETAINED_TRANSFERS) + 1)
        {
            state.transfers.remove(&id);
        }
    }
}

fn validate_device(device_id: &str) -> Result<(), String> {
    if device_id.is_empty()
        || device_id.len() > 256
        || !device_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
    {
        return Err("The selected ADB device ID is invalid.".into());
    }
    let output = Command::new("adb")
        .args(["-s", device_id, "get-state"])
        .output()
        .map_err(|error| format!("Could not start ADB: {error}"))?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != "device" {
        return Err("The selected phone is not connected and authorized for ADB.".into());
    }
    Ok(())
}

fn validate_remote_path(path: &str) -> Result<(), String> {
    if path == SHARED_STORAGE_ROOT {
        return Ok(());
    }
    let Some(relative) = path.strip_prefix("/sdcard/") else {
        return Err("Android paths must stay inside shared storage (/sdcard).".into());
    };
    if relative.is_empty() || path.ends_with('/') || path.contains('\\') {
        return Err("The Android path is not a valid shared-storage path.".into());
    }
    for component in relative.split('/') {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.chars().any(char::is_control)
        {
            return Err("The Android path contains an invalid component.".into());
        }
    }
    Ok(())
}

fn required_local_path(path: Option<&str>) -> Result<&Path, String> {
    let path = path.ok_or_else(|| "A local file path must be selected.".to_string())?;
    if path.is_empty() || path.chars().any(char::is_control) {
        return Err("The local file path is invalid.".into());
    }
    Ok(Path::new(path))
}

fn regular_file_metadata(path: &Path) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("Could not inspect the selected local file: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err(
            "The selected local path must be a regular file, not a folder or symlink.".into(),
        );
    }
    Ok(metadata)
}

fn validate_local_destination(path: &Path) -> Result<(), String> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err("Choose an absolute local destination file path.".into());
    }
    let parent = path
        .parent()
        .ok_or_else(|| "The selected destination has no parent directory.".to_string())?;
    let metadata = fs::metadata(parent)
        .map_err(|error| format!("Could not access the destination folder: {error}"))?;
    if !metadata.is_dir() {
        return Err("The selected destination parent is not a folder.".into());
    }
    Ok(())
}

fn inspect_local_destination(path: &Path) -> Result<(bool, Option<u64>), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok((true, Some(metadata.len()))),
        Ok(_) => Err("The local destination exists but is not a regular file.".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((false, None)),
        Err(error) => Err(format!("Could not inspect the local destination: {error}")),
    }
}

fn resolve_remote_directory(device_id: &str, path: &str) -> Result<String, String> {
    validate_remote_path(path)?;
    let script = format!(
        "root=$(readlink -f {root}) || exit 20; directory=$(readlink -f {path}) || exit 21; case \"$directory\" in \"$root\"|\"$root\"/*) ;; *) exit 22;; esac; [ -d \"$directory\" ] || exit 23; printf '%s' \"$directory\"",
        root = shell_quote(SHARED_STORAGE_ROOT),
        path = shell_quote(path),
    );
    let output = run_remote_shell(device_id, &script)?;
    String::from_utf8(output.stdout)
        .map_err(|_| "Android returned an invalid directory path.".to_string())
}

fn inspect_remote_destination(
    device_id: &str,
    path: &str,
) -> Result<(String, Option<u64>), String> {
    validate_remote_path(path)?;
    let (parent, name) = path
        .rsplit_once('/')
        .ok_or_else(|| "The Android destination must include a file name.".to_string())?;
    if name.is_empty() {
        return Err("The Android destination must include a file name.".into());
    }
    let parent = if parent.is_empty() { "/" } else { parent };
    let canonical_parent = resolve_remote_directory(device_id, parent)?;
    let target = format!("{canonical_parent}/{name}");
    let script = format!(
        "target={target}; if [ -L \"$target\" ]; then exit 24; fi; if [ -e \"$target\" ]; then [ -f \"$target\" ] || exit 25; size=$(stat -c %s \"$target\") || exit 26; printf '1\\000%s\\000' \"$size\"; else printf '0\\0000\\000'; fi",
        target = shell_quote(&target),
    );
    let output = run_remote_shell(device_id, &script)?;
    let fields = output.stdout.split(|byte| *byte == 0).collect::<Vec<_>>();
    if fields.len() < 3 {
        return Err("Android returned an invalid destination preview.".into());
    }
    let exists = fields[0] == b"1";
    let size = parse_u64(fields[1], "Android destination size")?;
    Ok((target, exists.then_some(size)))
}

fn inspect_remote_file(device_id: &str, path: &str) -> Result<(String, u64), String> {
    validate_remote_path(path)?;
    let script = format!(
        "root=$(readlink -f {root}) || exit 20; input={input}; if [ -L \"$input\" ]; then exit 24; fi; file=$(readlink -f \"$input\") || exit 21; case \"$file\" in \"$root\"/*) ;; *) exit 22;; esac; [ -f \"$file\" ] || exit 27; size=$(stat -c %s \"$file\") || exit 26; printf '%s\\000%s' \"$file\" \"$size\"",
        root = shell_quote(SHARED_STORAGE_ROOT),
        input = shell_quote(path),
    );
    let output = run_remote_shell(device_id, &script)?;
    let fields = output
        .stdout
        .splitn(2, |byte| *byte == 0)
        .collect::<Vec<_>>();
    if fields.len() != 2 {
        return Err("Android returned invalid file metadata.".into());
    }
    let file = String::from_utf8(fields[0].to_vec())
        .map_err(|_| "Android returned a file path that is not valid UTF-8.".to_string())?;
    let size = parse_u64(fields[1], "Android file size")?;
    Ok((file, size))
}

fn remote_path_exists(device_id: &str, path: &str) -> Result<bool, String> {
    let script = format!(
        "if [ -e {path} ] || [ -L {path} ]; then printf '1'; else printf '0'; fi",
        path = shell_quote(path),
    );
    let output = run_remote_shell(device_id, &script)?;
    match output.stdout.as_slice() {
        b"0" => Ok(false),
        b"1" => Ok(true),
        _ => Err("Android returned invalid temporary-file metadata.".into()),
    }
}

fn remote_file_size(device_id: &str, path: &str) -> Result<u64, String> {
    let script = format!("stat -c %s {}", shell_quote(path));
    let output = run_remote_shell(device_id, &script)?;
    parse_u64(&output.stdout, "Android transfer progress")
}

fn hash_remote_file(
    device_id: &str,
    path: &str,
    cancellation: &AtomicBool,
) -> Result<String, TransferFailure> {
    let script = format!("sha256sum {}", shell_quote(path));
    let output = run_remote_shell_cancellable(device_id, &script, cancellation)?;
    let digest = String::from_utf8_lossy(&output)
        .split_whitespace()
        .next()
        .ok_or_else(|| {
            TransferFailure::Failed("Android did not return a SHA-256 checksum.".into())
        })?
        .to_ascii_lowercase();
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(TransferFailure::Failed(
            "Android returned an invalid SHA-256 checksum.".into(),
        ));
    }
    Ok(digest)
}

fn hash_local_file(path: &Path, cancellation: &AtomicBool) -> Result<String, TransferFailure> {
    let mut file = File::open(path).map_err(|error| {
        TransferFailure::Failed(format!("Could not read the selected local file: {error}"))
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        check_not_cancelled(cancellation)?;
        let bytes_read = file.read(&mut buffer).map_err(|error| {
            TransferFailure::Failed(format!("Could not checksum the local file: {error}"))
        })?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn commit_remote_file(
    device_id: &str,
    temporary_path: &str,
    destination: &str,
    transfer_id: &str,
    overwrite_confirmed: bool,
) -> Result<(), String> {
    let backup = remote_temporary_path(destination, &format!("{transfer_id}-backup"));
    let script = format!(
        "temporary={temporary}; destination={destination}; backup={backup}; if [ -L \"$destination\" ]; then printf 'ATSYNC: destination became a symbolic link; refusing to replace it\\n' >&2; exit 41; fi; if [ -e \"$destination\" ]; then if [ {overwrite} -ne 1 ]; then printf 'ATSYNC: destination appeared after preview; replacement was not confirmed\\n' >&2; exit 42; fi; if ! [ -f \"$destination\" ]; then printf 'ATSYNC: destination is not a regular file\\n' >&2; exit 43; fi; if [ -e \"$backup\" ] || [ -L \"$backup\" ]; then printf 'ATSYNC: backup path already exists; destination was not changed\\n' >&2; exit 44; fi; if ! mv \"$destination\" \"$backup\"; then printf 'ATSYNC: could not preserve the existing destination\\n' >&2; exit 45; fi; if mv \"$temporary\" \"$destination\"; then if ! rm \"$backup\"; then printf 'ATSYNC: verified file is saved, but the previous version remains at %s\\n' \"$backup\" >&2; exit 46; fi; else if mv \"$backup\" \"$destination\"; then printf 'ATSYNC: commit failed; previous destination was restored\\n' >&2; exit 48; else printf 'ATSYNC: commit and restore failed; previous version remains at %s\\n' \"$backup\" >&2; exit 47; fi; fi; else if ! mv \"$temporary\" \"$destination\"; then printf 'ATSYNC: could not move the verified temporary file into place\\n' >&2; exit 49; fi; fi",
        temporary = shell_quote(temporary_path),
        destination = shell_quote(destination),
        backup = shell_quote(&backup),
        overwrite = if overwrite_confirmed { 1 } else { 0 },
    );
    run_remote_shell(device_id, &script).map(|_| ())
}

fn commit_local_file(
    temporary_path: &Path,
    destination: &Path,
    transfer_id: &str,
    overwrite_confirmed: bool,
) -> Result<(), String> {
    let (exists, _) = inspect_local_destination(destination)?;
    if exists && !overwrite_confirmed {
        return Err(
            "The local destination appeared after preview; replacement was not confirmed.".into(),
        );
    }
    if !exists {
        return fs::rename(temporary_path, destination)
            .map_err(|error| format!("Could not save the verified local file: {error}"));
    }

    let backup = local_temporary_path(destination, &format!("{transfer_id}-backup"));
    if backup.exists() {
        return Err("A local backup path already exists; the destination was not changed.".into());
    }
    #[cfg(windows)]
    {
        // Windows can reject same-directory renames for some temporary-file
        // providers. Copying the backup keeps replacement deterministic while
        // preserving the original until the verified file is committed.
        fs::copy(destination, &backup)
            .map_err(|error| format!("Could not preserve the existing local file: {error}"))?;
        fs::remove_file(destination)
            .map_err(|error| format!("Could not prepare the local destination: {error}"))?;
    }
    #[cfg(not(windows))]
    fs::rename(destination, &backup)
        .map_err(|error| format!("Could not preserve the existing local file: {error}"))?;
    let commit_result = {
        #[cfg(windows)]
        {
            fs::copy(temporary_path, destination).and_then(|_| fs::remove_file(temporary_path))
        }
        #[cfg(not(windows))]
        {
            fs::rename(temporary_path, destination)
        }
    };
    if let Err(error) = commit_result {
        let _ = fs::remove_file(destination);
        let restore_result = {
            #[cfg(windows)]
            {
                fs::copy(&backup, destination).map(|_| ())
            }
            #[cfg(not(windows))]
            {
                fs::rename(&backup, destination)
            }
        };
        return match restore_result {
            Ok(()) => Err(format!(
                "Could not save the verified file; the existing destination was restored: {error}"
            )),
            Err(restore_error) => Err(format!(
                "Could not save the verified file ({error}) or restore the existing file ({restore_error}); the backup remains at {}.",
                backup.display()
            )),
        };
    }
    fs::remove_file(&backup).map_err(|error| {
        format!(
            "The verified file was saved, but its previous version remains at {}: {error}",
            backup.display()
        )
    })
}

fn remove_remote_file(device_id: &str, path: &str) -> Result<(), String> {
    let script = format!(
        "if [ -e {path} ] || [ -L {path} ]; then rm {path}; fi",
        path = shell_quote(path)
    );
    run_remote_shell(device_id, &script).map(|_| ())
}

fn remove_local_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Could not remove temporary file {}: {error}",
            path.display()
        )),
    }
}

fn local_temporary_path(destination: &Path, suffix: &str) -> PathBuf {
    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("atsync-transfer");
    destination.with_file_name(format!(".{file_name}.atsync-{suffix}.part"))
}

fn remote_temporary_path(destination: &str, suffix: &str) -> String {
    let (parent, _) = destination
        .rsplit_once('/')
        .unwrap_or((SHARED_STORAGE_ROOT, destination));
    format!("{parent}/.atsync-{suffix}.part")
}

fn run_remote_shell(device_id: &str, script: &str) -> Result<Output, String> {
    let output = Command::new("adb")
        .args(["-s", device_id, "exec-out", "sh", "-c", script])
        .output()
        .map_err(|error| format!("Could not start ADB: {error}"))?;
    if !output.status.success() {
        return Err(adb_process_error(
            &format!(
                "Android shared-storage operation failed (exit code {})",
                output
                    .status
                    .code()
                    .map_or_else(|| "unknown".into(), |code| code.to_string())
            ),
            &output.stdout,
            &output.stderr,
        ));
    }
    Ok(output)
}

fn adb_process_error(label: &str, stdout: &[u8], stderr: &[u8]) -> String {
    let details = String::from_utf8_lossy(if stderr.is_empty() { stdout } else { stderr });
    let details = details.trim();
    if details.is_empty() {
        format!("{label} (exit status unavailable).")
    } else {
        format!(
            "{label}: {}",
            details.chars().take(1200).collect::<String>()
        )
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn parse_u64(bytes: &[u8], label: &str) -> Result<u64, String> {
    std::str::from_utf8(bytes)
        .map_err(|_| format!("Android returned an invalid {label}."))?
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("Android returned an invalid {label}."))
}

fn parse_remote_entries(bytes: &[u8], directory: &str) -> Result<Vec<RemoteEntry>, String> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let fields = bytes.split(|byte| *byte == 0).collect::<Vec<_>>();
    if !fields.last().is_some_and(|field| field.is_empty()) || (fields.len() - 1) % 3 != 0 {
        return Err("Android returned an incomplete shared-storage listing.".into());
    }
    let mut entries = Vec::with_capacity((fields.len() - 1) / 3);
    for record in fields[..fields.len() - 1].chunks_exact(3) {
        let name = std::str::from_utf8(record[1])
            .map_err(|_| "An Android file name is not valid UTF-8.".to_string())?;
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.chars().any(char::is_control)
        {
            return Err("Android returned an invalid file name.".into());
        }
        let is_directory = match record[0] {
            b"F" => false,
            b"D" => true,
            _ => return Err("Android returned an unknown file type.".into()),
        };
        let size_bytes = parse_u64(record[2], "file size")?;
        if name.starts_with(".atsync-") {
            continue;
        }
        entries.push(RemoteEntry {
            name: name.into(),
            path: format!("{}/{}", directory.trim_end_matches('/'), name),
            is_directory,
            size_bytes,
        });
    }
    entries.sort_by(|left, right| {
        right
            .is_directory
            .cmp(&left.is_directory)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok(entries)
}

fn check_not_cancelled(cancellation: &AtomicBool) -> Result<(), TransferFailure> {
    if cancellation.load(Ordering::Acquire) {
        Err(TransferFailure::Cancelled)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn remote_paths_are_confined_to_shared_storage() {
        for path in [
            "/sdcard/../data/local/tmp",
            "/sdcard/folder/../../private",
            "/sdcard/folder\\file",
            "/storage/emulated/0/file.txt",
            "/sdcard/folder//file.txt",
        ] {
            assert!(validate_remote_path(path).is_err(), "accepted {path}");
        }
        assert!(validate_remote_path("/sdcard").is_ok());
        assert!(validate_remote_path("/sdcard/Download/file name.txt").is_ok());
    }

    #[test]
    fn shell_quoting_preserves_single_quotes_without_interpolation() {
        assert_eq!(
            shell_quote("/sdcard/O'Brien file"),
            "'/sdcard/O'\\''Brien file'"
        );
    }

    #[test]
    fn parses_remote_listing_with_spaces_and_sorts_directories_first() {
        let bytes = b"D\0Documents\x000\0F\0notes for class.txt\x0012\0";
        let entries = parse_remote_entries(bytes, "/sdcard").expect("listing should parse");

        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_directory);
        assert_eq!(entries[1].name, "notes for class.txt");
        assert_eq!(entries[1].size_bytes, 12);
        assert_eq!(entries[1].path, "/sdcard/notes for class.txt");
    }

    #[test]
    fn malformed_remote_listing_is_rejected() {
        assert!(parse_remote_entries(b"F\0missing-size\0", "/sdcard").is_err());
        assert!(parse_remote_entries(b"X\0unknown\x000\0", "/sdcard").is_err());
        assert!(parse_remote_entries(b"F\0../escape\x000\0", "/sdcard").is_err());
    }

    #[test]
    #[ignore = "requires ATSYNC_TEST_ANDROID_DEVICE and creates one temporary file under /sdcard"]
    fn authorized_android_file_transfer_round_trip_checks_checksum() {
        let device_id = std::env::var("ATSYNC_TEST_ANDROID_DEVICE")
            .expect("set ATSYNC_TEST_ANDROID_DEVICE to an authorized ADB device ID");
        let directory = test_directory();
        fs::create_dir_all(&directory).expect("test directory should be created");
        let source = directory.join("source.bin");
        let destination = directory.join("downloaded.bin");
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after epoch")
            .as_nanos();
        let transfer_id = format!("hardware-{}-{timestamp}", std::process::id());
        let remote_path = format!("{SHARED_STORAGE_ROOT}/.atsync-test-{transfer_id}.bin");
        let manager = TransferManager::default();
        let cancellation = AtomicBool::new(false);
        let mut remote_file_created = false;

        let result = (|| -> Result<(), String> {
            list_remote_files(device_id.clone(), SHARED_STORAGE_ROOT.into())?;
            if remote_path_exists(&device_id, &remote_path)? {
                return Err("The unique Android test destination already exists.".into());
            }
            let payload = (0..4096)
                .map(|value| (value % 251) as u8)
                .collect::<Vec<_>>();
            fs::write(&source, &payload)
                .map_err(|error| format!("Could not create the local test source: {error}"))?;

            let push_id = format!("{transfer_id}-push");
            register_test_transfer(
                &manager,
                &push_id,
                TransferDirection::Push,
                source.display().to_string(),
                remote_path.clone(),
                payload.len() as u64,
            );
            perform_transfer(TransferOperation {
                manager: &manager,
                transfer_id: &push_id,
                device_id: &device_id,
                direction: TransferDirection::Push,
                local_path: source.to_str(),
                remote_path: &remote_path,
                overwrite_confirmed: false,
                cancellation: &cancellation,
            })
            .map_err(transfer_failure_message)?;
            remote_file_created = true;
            let push_progress = manager
                .state
                .lock()
                .map_err(|_| "Test transfer state was poisoned.".to_string())?
                .transfers[&push_id]
                .snapshot
                .clone();
            if push_progress.percentage != 99
                || push_progress.transferred_bytes != payload.len() as u64
            {
                return Err("Push progress did not report the copied byte count.".into());
            }

            let pull_id = format!("{transfer_id}-pull");
            register_test_transfer(
                &manager,
                &pull_id,
                TransferDirection::Pull,
                remote_path.clone(),
                destination.display().to_string(),
                payload.len() as u64,
            );
            perform_transfer(TransferOperation {
                manager: &manager,
                transfer_id: &pull_id,
                device_id: &device_id,
                direction: TransferDirection::Pull,
                local_path: destination.to_str(),
                remote_path: &remote_path,
                overwrite_confirmed: false,
                cancellation: &cancellation,
            })
            .map_err(transfer_failure_message)?;

            let downloaded = fs::read(&destination)
                .map_err(|error| format!("Could not read the downloaded test file: {error}"))?;
            if downloaded != payload {
                return Err("The Android round-trip payload did not match.".into());
            }

            let replacement = (0..4096)
                .map(|value| ((value * 7) % 253) as u8)
                .collect::<Vec<_>>();
            let replacement_source = directory.join("replacement.bin");
            fs::write(&replacement_source, &replacement).map_err(|error| {
                format!("Could not create the replacement test source: {error}")
            })?;

            let unconfirmed_id = format!("{transfer_id}-unconfirmed");
            register_test_transfer(
                &manager,
                &unconfirmed_id,
                TransferDirection::Push,
                replacement_source.display().to_string(),
                remote_path.clone(),
                replacement.len() as u64,
            );
            if perform_transfer(TransferOperation {
                manager: &manager,
                transfer_id: &unconfirmed_id,
                device_id: &device_id,
                direction: TransferDirection::Push,
                local_path: replacement_source.to_str(),
                remote_path: &remote_path,
                overwrite_confirmed: false,
                cancellation: &cancellation,
            })
            .is_ok()
            {
                return Err("An existing destination was replaced without confirmation.".into());
            }
            if hash_remote_file(&device_id, &remote_path, &cancellation)
                .map_err(transfer_failure_message)?
                != hash_local_file(&source, &cancellation).map_err(transfer_failure_message)?
            {
                return Err("The rejected replacement changed the existing Android file.".into());
            }

            let confirmed_id = format!("{transfer_id}-confirmed");
            register_test_transfer(
                &manager,
                &confirmed_id,
                TransferDirection::Push,
                replacement_source.display().to_string(),
                remote_path.clone(),
                replacement.len() as u64,
            );
            perform_transfer(TransferOperation {
                manager: &manager,
                transfer_id: &confirmed_id,
                device_id: &device_id,
                direction: TransferDirection::Push,
                local_path: replacement_source.to_str(),
                remote_path: &remote_path,
                overwrite_confirmed: true,
                cancellation: &cancellation,
            })
            .map_err(transfer_failure_message)?;

            let replacement_pull_id = format!("{transfer_id}-replacement-pull");
            register_test_transfer(
                &manager,
                &replacement_pull_id,
                TransferDirection::Pull,
                remote_path.clone(),
                destination.display().to_string(),
                replacement.len() as u64,
            );
            perform_transfer(TransferOperation {
                manager: &manager,
                transfer_id: &replacement_pull_id,
                device_id: &device_id,
                direction: TransferDirection::Pull,
                local_path: destination.to_str(),
                remote_path: &remote_path,
                overwrite_confirmed: true,
                cancellation: &cancellation,
            })
            .map_err(transfer_failure_message)?;
            if fs::read(&destination)
                .map_err(|error| format!("Could not read the replacement file: {error}"))?
                != replacement
            {
                return Err("The confirmed replacement round trip did not match.".into());
            }

            remove_remote_file(&device_id, &remote_path)?;
            remote_file_created = false;
            let cancellation_source = directory.join("cancellation.bin");
            let cancellation_payload = vec![0x5a; 16 * 1024 * 1024];
            fs::write(&cancellation_source, &cancellation_payload).map_err(|error| {
                format!("Could not create the cancellation test source: {error}")
            })?;
            let cancellation_id = format!("{transfer_id}-cancel");
            register_test_transfer(
                &manager,
                &cancellation_id,
                TransferDirection::Push,
                cancellation_source.display().to_string(),
                remote_path.clone(),
                cancellation_payload.len() as u64,
            );
            let cancellation_signal = Arc::new(AtomicBool::new(false));
            let cancel_worker = Arc::clone(&cancellation_signal);
            let cancel_thread = thread::spawn(move || {
                thread::sleep(Duration::from_millis(200));
                cancel_worker.store(true, Ordering::Release);
            });
            let cancellation_result = perform_transfer(TransferOperation {
                manager: &manager,
                transfer_id: &cancellation_id,
                device_id: &device_id,
                direction: TransferDirection::Push,
                local_path: cancellation_source.to_str(),
                remote_path: &remote_path,
                overwrite_confirmed: false,
                cancellation: &cancellation_signal,
            });
            cancel_thread
                .join()
                .map_err(|_| "The cancellation signal thread failed.".to_string())?;
            let cancellation_temp = remote_temporary_path(&remote_path, &cancellation_id);
            let final_exists = remote_path_exists(&device_id, &remote_path)?;
            let temp_exists = remote_path_exists(&device_id, &cancellation_temp)?;
            if temp_exists {
                remove_remote_file(&device_id, &cancellation_temp)?;
            }
            if final_exists {
                remote_file_created = true;
            }
            if !matches!(cancellation_result, Err(TransferFailure::Cancelled)) {
                return Err("The active ADB transfer did not report cancellation.".into());
            }
            if final_exists || temp_exists {
                return Err(
                    "Cancellation left an Android destination or temporary file behind.".into(),
                );
            }
            Ok(())
        })();

        let remote_cleanup = if remote_file_created {
            remove_remote_file(&device_id, &remote_path)
        } else {
            Ok(())
        };
        let local_cleanup = fs::remove_dir_all(&directory)
            .map_err(|error| format!("Could not clean the local test directory: {error}"));

        assert!(result.is_ok(), "round-trip failed: {result:?}");
        assert!(
            remote_cleanup.is_ok(),
            "remote cleanup failed: {remote_cleanup:?}"
        );
        assert!(
            local_cleanup.is_ok(),
            "local cleanup failed: {local_cleanup:?}"
        );
    }

    #[test]
    fn local_commit_requires_confirmation_before_replacement() {
        let directory = test_directory();
        fs::create_dir_all(&directory).expect("test directory should be created");
        let source = directory.join("staged.part");
        let destination = directory.join("destination.txt");
        fs::write(&source, b"new").expect("staged file should be written");
        fs::write(&destination, b"old").expect("destination should be written");

        let result = commit_local_file(&source, &destination, "test", false);

        assert!(result.is_err());
        assert_eq!(
            fs::read(&destination).expect("old file should remain"),
            b"old"
        );
        assert_eq!(
            fs::read(&source).expect("staged file should remain"),
            b"new"
        );
        fs::remove_dir_all(&directory).expect("test directory should be removed");
    }

    #[test]
    fn local_commit_replaces_only_after_confirmation() {
        let directory = test_directory();
        fs::create_dir_all(&directory).expect("test directory should be created");
        let source = directory.join("staged.part");
        let destination = directory.join("destination.txt");
        fs::write(&source, b"new").expect("staged file should be written");
        fs::write(&destination, b"old").expect("destination should be written");

        commit_local_file(&source, &destination, "test", true)
            .expect("confirmed replacement should succeed");

        assert_eq!(
            fs::read(&destination).expect("new file should exist"),
            b"new"
        );
        assert!(
            !directory
                .join(".destination.txt.atsync-test-backup.part")
                .exists()
        );
        fs::remove_dir_all(&directory).expect("test directory should be removed");
    }

    #[test]
    fn progress_reaches_one_hundred_only_after_success() {
        let manager = TransferManager::default();
        register_test_transfer(
            &manager,
            "progress-test",
            TransferDirection::Push,
            "source".into(),
            "destination".into(),
            100,
        );

        update_progress(&manager, "progress-test", 100, 100, "Verifying")
            .expect("progress should update");
        let before_finish = manager
            .state
            .lock()
            .expect("transfer state should be available")
            .transfers["progress-test"]
            .snapshot
            .clone();
        assert_eq!(before_finish.percentage, 99);

        finish_transfer(&manager, "progress-test", Ok(()));
        let after_finish = manager
            .state
            .lock()
            .expect("transfer state should be available")
            .transfers["progress-test"]
            .snapshot
            .clone();
        assert_eq!(after_finish.percentage, 100);
        assert_eq!(after_finish.status, TransferStatus::Completed);
    }

    fn test_directory() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("atsync-file-transfer-{unique}"))
    }

    fn register_test_transfer(
        manager: &TransferManager,
        id: &str,
        direction: TransferDirection,
        source: String,
        destination: String,
        total_bytes: u64,
    ) {
        let snapshot = TransferSnapshot {
            id: id.into(),
            direction,
            status: TransferStatus::Running,
            source,
            destination,
            total_bytes,
            transferred_bytes: 0,
            percentage: 0,
            stage: "Test".into(),
            error: None,
        };
        manager
            .state
            .lock()
            .expect("test transfer state should not be poisoned")
            .transfers
            .insert(
                id.into(),
                ManagedTransfer {
                    snapshot,
                    cancellation: Arc::new(AtomicBool::new(false)),
                },
            );
    }

    fn transfer_failure_message(failure: TransferFailure) -> String {
        match failure {
            TransferFailure::Cancelled => "unexpectedly cancelled".into(),
            TransferFailure::Failed(error) => error,
        }
    }
}
