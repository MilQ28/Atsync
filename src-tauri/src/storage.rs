use super::{AndroidDevice, TaskSnapshot, WorkerSnapshot};
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

const SCHEMA_VERSION: i64 = 1;

#[derive(Clone)]
pub(crate) struct AppDatabase {
    connection: Arc<Mutex<Connection>>,
}

impl AppDatabase {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let connection = Connection::open(path)
            .map_err(|error| format!("Could not open ATSYNC database: {error}"))?;
        Self::from_connection(connection)
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Result<Self, String> {
        let connection = Connection::open_in_memory()
            .map_err(|error| format!("Could not open in-memory ATSYNC database: {error}"))?;
        Self::from_connection(connection)
    }

    fn from_connection(mut connection: Connection) -> Result<Self, String> {
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(|error| format!("Could not configure ATSYNC database: {error}"))?;
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(|error| format!("Could not configure ATSYNC database: {error}"))?;

        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|error| format!("Could not read ATSYNC database version: {error}"))?;
        if version > SCHEMA_VERSION {
            return Err(format!(
                "ATSYNC database version {version} is newer than supported version {SCHEMA_VERSION}."
            ));
        }
        if version == 0 {
            let transaction = connection
                .transaction()
                .map_err(|error| format!("Could not start ATSYNC database migration: {error}"))?;
            transaction
                .execute_batch(
                    "CREATE TABLE device_registry (
                        device_id TEXT PRIMARY KEY NOT NULL,
                        model TEXT,
                        product TEXT,
                        first_seen_ms INTEGER NOT NULL,
                        last_seen_ms INTEGER NOT NULL
                    );
                    CREATE TABLE worker_registry (
                        worker_id TEXT PRIMARY KEY NOT NULL,
                        device_id TEXT NOT NULL,
                        protocol_version TEXT NOT NULL,
                        status TEXT NOT NULL CHECK (status IN ('online', 'offline')),
                        registered_at_ms INTEGER NOT NULL,
                        last_seen_at_ms INTEGER NOT NULL
                    );
                    CREATE TABLE task_history (
                        task_id TEXT PRIMARY KEY NOT NULL,
                        operation TEXT NOT NULL,
                        input INTEGER NOT NULL CHECK (input >= 0),
                        mode TEXT NOT NULL CHECK (mode IN ('local', 'distributed')),
                        device_ids_json TEXT NOT NULL,
                        status TEXT NOT NULL CHECK (
                            status IN ('queued', 'running', 'completed', 'failed', 'cancelled')
                        ),
                        progress_percent INTEGER NOT NULL DEFAULT 0
                            CHECK (progress_percent BETWEEN 0 AND 100),
                        progress_stage TEXT,
                        result TEXT,
                        error TEXT,
                        created_at_ms INTEGER NOT NULL,
                        updated_at_ms INTEGER NOT NULL,
                        retry_of TEXT REFERENCES task_history(task_id)
                    );
                    CREATE INDEX task_history_created_at
                        ON task_history(created_at_ms DESC);
                    PRAGMA user_version = 1;",
                )
                .map_err(|error| format!("Could not create ATSYNC database schema: {error}"))?;
            transaction
                .commit()
                .map_err(|error| format!("Could not finish ATSYNC database migration: {error}"))?;
        }

        let database = Self {
            connection: Arc::new(Mutex::new(connection)),
        };
        database.recover_interrupted_tasks()?;
        database.mark_workers_offline()?;
        Ok(database)
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.connection
            .lock()
            .map_err(|_| "ATSYNC database lock is unavailable.".to_string())
    }

    pub(crate) fn record_devices(
        &self,
        current_devices: Vec<AndroidDevice>,
        now_ms: u64,
    ) -> Result<Vec<AndroidDevice>, String> {
        let now_ms = to_sql_integer(now_ms, "device timestamp")?;
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| format!("Could not start device registry update: {error}"))?;

        for device in current_devices
            .iter()
            .filter(|device| device.connection_state != "offline")
        {
            transaction
                .execute(
                    "INSERT INTO device_registry (
                        device_id, model, product, first_seen_ms, last_seen_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?4)
                    ON CONFLICT(device_id) DO UPDATE SET
                        model = COALESCE(excluded.model, device_registry.model),
                        product = COALESCE(excluded.product, device_registry.product),
                        last_seen_ms = excluded.last_seen_ms",
                    params![device.id, device.model, device.product, now_ms],
                )
                .map_err(|error| format!("Could not save an Android device record: {error}"))?;
        }

        let mut statement = transaction
            .prepare(
                "SELECT device_id, model, product, first_seen_ms, last_seen_ms
                 FROM device_registry ORDER BY first_seen_ms, device_id",
            )
            .map_err(|error| format!("Could not read the Android device registry: {error}"))?;
        let records = statement
            .query_map([], device_from_row)
            .map_err(|error| format!("Could not read the Android device registry: {error}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("Could not decode the Android device registry: {error}"))?;
        drop(statement);
        transaction
            .commit()
            .map_err(|error| format!("Could not finish device registry update: {error}"))?;

        let mut current_devices = current_devices;
        let current_ids: HashSet<String> = current_devices
            .iter()
            .map(|device| device.id.clone())
            .collect();
        let records_by_id: std::collections::HashMap<String, StoredDevice> = records
            .into_iter()
            .map(|record| (record.device_id.clone(), record))
            .collect();
        for device in &mut current_devices {
            if let Some(record) = records_by_id.get(&device.id) {
                device.first_seen_ms = Some(record.first_seen_ms);
                device.last_seen_ms = Some(record.last_seen_ms);
                if device.model.is_none() {
                    device.model = record.model.clone();
                }
                if device.product.is_none() {
                    device.product = record.product.clone();
                }
            }
        }
        for record in records_by_id.values() {
            if !current_ids.contains(&record.device_id) {
                current_devices.push(AndroidDevice {
                    id: record.device_id.clone(),
                    connection_state: "offline".to_string(),
                    authorized: false,
                    model: record.model.clone(),
                    product: record.product.clone(),
                    compute_supported: false,
                    compute_message: "Previously detected; not currently connected.".to_string(),
                    capabilities: None,
                    first_seen_ms: Some(record.first_seen_ms),
                    last_seen_ms: Some(record.last_seen_ms),
                });
            }
        }
        Ok(current_devices)
    }

    pub(crate) fn save_worker(&self, worker: &WorkerSnapshot) -> Result<(), String> {
        let connection = self.connection()?;
        connection
            .execute(
                "INSERT INTO worker_registry (
                    worker_id, device_id, protocol_version, status,
                    registered_at_ms, last_seen_at_ms
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(worker_id) DO UPDATE SET
                    device_id = excluded.device_id,
                    protocol_version = excluded.protocol_version,
                    status = excluded.status,
                    last_seen_at_ms = excluded.last_seen_at_ms",
                params![
                    worker.worker_id,
                    worker.device_id,
                    worker.protocol_version,
                    worker.status,
                    to_sql_integer(worker.registered_at_ms, "worker registration time")?,
                    to_sql_integer(worker.last_seen_at_ms, "worker heartbeat time")?
                ],
            )
            .map_err(|error| format!("Could not save worker registry entry: {error}"))?;
        Ok(())
    }

    pub(crate) fn register_worker(
        &self,
        worker: &WorkerSnapshot,
    ) -> Result<WorkerSnapshot, String> {
        self.save_worker(worker)?;
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT worker_id, device_id, protocol_version, status,
                        registered_at_ms, last_seen_at_ms
                 FROM worker_registry WHERE worker_id = ?1",
                [&worker.worker_id],
                worker_from_row,
            )
            .map_err(|error| format!("Could not read registered worker: {error}"))
    }

    pub(crate) fn heartbeat_worker(
        &self,
        worker_id: &str,
        now_ms: u64,
    ) -> Result<WorkerSnapshot, String> {
        let connection = self.connection()?;
        let changed = connection
            .execute(
                "UPDATE worker_registry
                 SET status = 'online', last_seen_at_ms = ?2
                 WHERE worker_id = ?1",
                params![worker_id, to_sql_integer(now_ms, "worker heartbeat time")?],
            )
            .map_err(|error| format!("Could not update worker heartbeat: {error}"))?;
        if changed == 0 {
            return Err("worker is not registered".to_string());
        }
        connection
            .query_row(
                "SELECT worker_id, device_id, protocol_version, status,
                        registered_at_ms, last_seen_at_ms
                 FROM worker_registry WHERE worker_id = ?1",
                [worker_id],
                worker_from_row,
            )
            .map_err(|error| format!("Could not read worker heartbeat: {error}"))
    }

    pub(crate) fn list_workers(&self) -> Result<Vec<WorkerSnapshot>, String> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT worker_id, device_id, protocol_version, status,
                        registered_at_ms, last_seen_at_ms
                 FROM worker_registry ORDER BY worker_id",
            )
            .map_err(|error| format!("Could not read worker registry: {error}"))?;
        statement
            .query_map([], worker_from_row)
            .map_err(|error| format!("Could not read worker registry: {error}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("Could not decode worker registry: {error}"))
    }

    pub(crate) fn insert_task(&self, task: &TaskSnapshot) -> Result<(), String> {
        let connection = self.connection()?;
        insert_task(&connection, task)
    }

    pub(crate) fn update_task(&self, task: &TaskSnapshot) -> Result<(), String> {
        let connection = self.connection()?;
        let changed = connection
            .execute(
                "UPDATE task_history SET
                    operation = ?2, input = ?3, mode = ?4, device_ids_json = ?5,
                    status = ?6, progress_percent = ?7, progress_stage = ?8,
                    result = ?9, error = ?10, updated_at_ms = ?11, retry_of = ?12
                 WHERE task_id = ?1",
                params![
                    task.task_id,
                    task.operation,
                    to_sql_integer(task.input, "task input")?,
                    task.mode,
                    serde_json::to_string(&task.device_ids)
                        .map_err(|error| format!("Could not encode task device list: {error}"))?,
                    task.status,
                    i64::from(task.progress_percent),
                    task.progress_stage,
                    task.result,
                    task.error,
                    to_sql_integer(task.updated_at_ms, "task update time")?,
                    task.retry_of
                ],
            )
            .map_err(|error| format!("Could not update task history: {error}"))?;
        if changed == 0 {
            return Err("task is not registered".to_string());
        }
        Ok(())
    }

    pub(crate) fn update_task_progress(
        &self,
        task_id: &str,
        progress_percent: u8,
        progress_stage: &str,
        now_ms: u64,
    ) -> Result<TaskSnapshot, String> {
        let connection = self.connection()?;
        let changed = connection
            .execute(
                "UPDATE task_history SET
                    progress_percent = MAX(progress_percent, ?2),
                    progress_stage = ?3, updated_at_ms = ?4
                 WHERE task_id = ?1 AND status = 'running'",
                params![
                    task_id,
                    i64::from(progress_percent.min(100)),
                    progress_stage,
                    to_sql_integer(now_ms, "task update time")?
                ],
            )
            .map_err(|error| format!("Could not save task progress: {error}"))?;
        if changed == 0 {
            return Err("task is not running".to_string());
        }
        query_task(&connection, task_id)?.ok_or_else(|| "task is not registered".to_string())
    }

    pub(crate) fn task(&self, task_id: &str) -> Result<Option<TaskSnapshot>, String> {
        let connection = self.connection()?;
        query_task(&connection, task_id)
    }

    pub(crate) fn list_tasks(&self) -> Result<Vec<TaskSnapshot>, String> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT task_id, operation, input, mode, device_ids_json, status,
                        progress_percent, progress_stage, result, error,
                        created_at_ms, updated_at_ms, retry_of
                 FROM task_history ORDER BY created_at_ms DESC, task_id DESC",
            )
            .map_err(|error| format!("Could not read task history: {error}"))?;
        statement
            .query_map([], task_from_row)
            .map_err(|error| format!("Could not read task history: {error}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("Could not decode task history: {error}"))
    }

    pub(crate) fn list_recent_tasks(&self, limit: usize) -> Result<Vec<TaskSnapshot>, String> {
        let limit = limit.min(50) as i64;
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT task_id, operation, input, mode, device_ids_json, status,
                        progress_percent, progress_stage, result, error,
                        created_at_ms, updated_at_ms, retry_of
                 FROM task_history ORDER BY created_at_ms DESC, task_id DESC LIMIT ?1",
            )
            .map_err(|error| format!("Could not read recent task history: {error}"))?;
        statement
            .query_map([limit], task_from_row)
            .map_err(|error| format!("Could not read recent task history: {error}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("Could not decode recent task history: {error}"))
    }

    pub(crate) fn retry_task(
        &self,
        task_id: &str,
        new_task_id: String,
        now_ms: u64,
    ) -> Result<TaskSnapshot, String> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|error| format!("Could not start task retry: {error}"))?;
        let original = query_task(&transaction, task_id)?
            .ok_or_else(|| "task is not registered".to_string())?;
        if !matches!(original.status.as_str(), "failed" | "cancelled") {
            return Err("Only failed or cancelled tasks can be retried.".to_string());
        }
        let retry = TaskSnapshot {
            task_id: new_task_id,
            status: "queued".to_string(),
            progress_percent: 0,
            progress_stage: Some("queued".to_string()),
            result: None,
            error: None,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            retry_of: Some(original.task_id),
            ..original
        };
        insert_task(&transaction, &retry)?;
        transaction
            .commit()
            .map_err(|error| format!("Could not finish task retry: {error}"))?;
        Ok(retry)
    }

    fn recover_interrupted_tasks(&self) -> Result<(), String> {
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE task_history SET
                    status = 'failed',
                    progress_stage = 'interrupted',
                    error = 'ATSYNC closed before this task finished; it was not automatically retried.',
                    updated_at_ms = CAST(strftime('%s', 'now') AS INTEGER) * 1000
                 WHERE status IN ('queued', 'running')",
                [],
            )
            .map_err(|error| format!("Could not recover interrupted task history: {error}"))?;
        Ok(())
    }

    fn mark_workers_offline(&self) -> Result<(), String> {
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE worker_registry SET status = 'offline' WHERE status != 'offline'",
                [],
            )
            .map_err(|error| format!("Could not restore worker registry: {error}"))?;
        Ok(())
    }
}

fn insert_task(connection: &Connection, task: &TaskSnapshot) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO task_history (
                task_id, operation, input, mode, device_ids_json, status,
                progress_percent, progress_stage, result, error,
                created_at_ms, updated_at_ms, retry_of
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                task.task_id,
                task.operation,
                to_sql_integer(task.input, "task input")?,
                task.mode,
                serde_json::to_string(&task.device_ids)
                    .map_err(|error| format!("Could not encode task device list: {error}"))?,
                task.status,
                i64::from(task.progress_percent),
                task.progress_stage,
                task.result,
                task.error,
                to_sql_integer(task.created_at_ms, "task creation time")?,
                to_sql_integer(task.updated_at_ms, "task update time")?,
                task.retry_of
            ],
        )
        .map_err(|error| format!("Could not save task history: {error}"))?;
    Ok(())
}

fn query_task(connection: &Connection, task_id: &str) -> Result<Option<TaskSnapshot>, String> {
    connection
        .query_row(
            "SELECT task_id, operation, input, mode, device_ids_json, status,
                    progress_percent, progress_stage, result, error,
                    created_at_ms, updated_at_ms, retry_of
             FROM task_history WHERE task_id = ?1",
            [task_id],
            task_from_row,
        )
        .optional()
        .map_err(|error| format!("Could not read task history entry: {error}"))
}

fn to_sql_integer(value: u64, field: &str) -> Result<i64, String> {
    i64::try_from(value).map_err(|_| format!("{field} exceeds SQLite's integer range."))
}

struct StoredDevice {
    device_id: String,
    model: Option<String>,
    product: Option<String>,
    first_seen_ms: u64,
    last_seen_ms: u64,
}

fn device_from_row(row: &Row<'_>) -> rusqlite::Result<StoredDevice> {
    Ok(StoredDevice {
        device_id: row.get(0)?,
        model: row.get(1)?,
        product: row.get(2)?,
        first_seen_ms: row.get::<_, i64>(3)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        last_seen_ms: row.get::<_, i64>(4)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
    })
}

fn worker_from_row(row: &Row<'_>) -> rusqlite::Result<WorkerSnapshot> {
    Ok(WorkerSnapshot {
        worker_id: row.get(0)?,
        device_id: row.get(1)?,
        protocol_version: row.get(2)?,
        status: row.get(3)?,
        registered_at_ms: row.get::<_, i64>(4)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        last_seen_at_ms: row.get::<_, i64>(5)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
    })
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<TaskSnapshot> {
    let device_ids_json: String = row.get(4)?;
    let device_ids = serde_json::from_str(&device_ids_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(TaskSnapshot {
        task_id: row.get(0)?,
        operation: row.get(1)?,
        input: row.get::<_, i64>(2)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        mode: row.get(3)?,
        device_ids,
        status: row.get(5)?,
        progress_percent: row.get::<_, i64>(6)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        progress_stage: row.get(7)?,
        result: row.get(8)?,
        error: row.get(9)?,
        created_at_ms: row.get::<_, i64>(10)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                10,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        updated_at_ms: row.get::<_, i64>(11)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                11,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        retry_of: row.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::AppDatabase;
    use crate::{AndroidDevice, TaskSnapshot, WorkerSnapshot};
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    static TEST_PATH_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn temporary_database_path() -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after UNIX epoch")
            .as_nanos();
        let sequence = TEST_PATH_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "atsync-storage-{}-{timestamp}-{sequence}",
                std::process::id()
            ))
            .join("atsync.sqlite3")
    }

    fn queued_local_task(task_id: &str) -> TaskSnapshot {
        TaskSnapshot {
            task_id: task_id.to_string(),
            operation: "prime-count".to_string(),
            input: 100,
            mode: "local".to_string(),
            device_ids: Vec::new(),
            status: "queued".to_string(),
            progress_percent: 0,
            progress_stage: Some("queued".to_string()),
            result: None,
            error: None,
            created_at_ms: 10,
            updated_at_ms: 10,
            retry_of: None,
        }
    }

    #[test]
    fn recent_task_snapshot_is_bounded_and_newest_first() {
        let database = AppDatabase::in_memory().expect("database should initialize");
        for (task_id, created_at_ms) in [("oldest", 10), ("middle", 20), ("newest", 30)] {
            let mut task = queued_local_task(task_id);
            task.created_at_ms = created_at_ms;
            task.updated_at_ms = created_at_ms;
            database.insert_task(&task).expect("task should be stored");
        }

        let tasks = database
            .list_recent_tasks(2)
            .expect("recent task summaries should load");
        assert_eq!(
            tasks
                .iter()
                .map(|task| task.task_id.as_str())
                .collect::<Vec<_>>(),
            ["newest", "middle"]
        );
    }

    #[test]
    fn device_and_task_history_survive_database_reopen() {
        let path = temporary_database_path();
        fs::create_dir_all(path.parent().expect("database parent should exist"))
            .expect("test database directory should be created");

        let database = AppDatabase::open(&path).expect("database should initialize");
        let device = AndroidDevice {
            id: "TEST-DEVICE".to_string(),
            connection_state: "device".to_string(),
            authorized: true,
            model: Some("Test Phone".to_string()),
            product: Some("test_product".to_string()),
            compute_supported: true,
            compute_message: "supported".to_string(),
            capabilities: None,
            first_seen_ms: None,
            last_seen_ms: None,
        };
        database
            .record_devices(vec![device], 20)
            .expect("device should be persisted");
        database
            .insert_task(&queued_local_task("task-before-reopen"))
            .expect("task should be persisted");
        let mut completed_task = queued_local_task("task-completed-before-reopen");
        completed_task.status = "completed".to_string();
        completed_task.progress_percent = 100;
        completed_task.progress_stage = Some("completed".to_string());
        completed_task.result = Some("4".to_string());
        database
            .insert_task(&completed_task)
            .expect("completed task should be persisted");
        drop(database);

        let reopened = AppDatabase::open(&path).expect("database should reopen");
        let devices = reopened
            .record_devices(Vec::new(), 30)
            .expect("known devices should be loaded");
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "TEST-DEVICE");
        assert_eq!(devices[0].connection_state, "offline");
        assert_eq!(devices[0].first_seen_ms, Some(20));
        assert_eq!(devices[0].last_seen_ms, Some(20));
        assert_eq!(
            reopened
                .task("task-before-reopen")
                .expect("task should load")
                .expect("task should exist")
                .status,
            "failed"
        );
        assert_eq!(
            reopened
                .task("task-before-reopen")
                .expect("recovered task should load")
                .expect("recovered task should exist")
                .error
                .as_deref(),
            Some("ATSYNC closed before this task finished; it was not automatically retried.")
        );
        let persisted_result = reopened
            .task("task-completed-before-reopen")
            .expect("completed task should load")
            .expect("completed task should exist");
        assert_eq!(persisted_result.status, "completed");
        assert_eq!(persisted_result.progress_percent, 100);
        assert_eq!(persisted_result.result.as_deref(), Some("4"));

        drop(reopened);
        fs::remove_dir_all(path.parent().expect("database parent should exist"))
            .expect("test database directory should be removed");
    }

    #[test]
    fn offline_adb_scan_does_not_advance_last_seen_time() {
        let database = AppDatabase::in_memory().expect("database should initialize");
        let device = AndroidDevice {
            id: "TEST-DEVICE".to_string(),
            connection_state: "device".to_string(),
            authorized: true,
            model: Some("Test Phone".to_string()),
            product: None,
            compute_supported: false,
            compute_message: "supported".to_string(),
            capabilities: None,
            first_seen_ms: None,
            last_seen_ms: None,
        };
        database
            .record_devices(vec![device.clone()], 20)
            .expect("connected device should be recorded");

        let mut offline_device = device;
        offline_device.connection_state = "offline".to_string();
        offline_device.authorized = false;
        let devices = database
            .record_devices(vec![offline_device], 90)
            .expect("offline scan should still be displayable");

        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].connection_state, "offline");
        assert_eq!(devices[0].last_seen_ms, Some(20));
    }

    #[test]
    fn task_progress_is_persisted_and_never_moves_backward() {
        let database = AppDatabase::in_memory().expect("database should initialize");
        let mut task = queued_local_task("task-progress");
        task.status = "running".to_string();
        task.progress_stage = Some("computing".to_string());
        database
            .insert_task(&task)
            .expect("running task should be stored");

        database
            .update_task_progress("task-progress", 45, "computing", 20)
            .expect("progress should be saved");
        let updated = database
            .update_task_progress("task-progress", 30, "computing", 30)
            .expect("subsequent progress should be accepted");

        assert_eq!(updated.progress_percent, 45);
        assert_eq!(
            database.list_tasks().expect("task history should load")[0].progress_percent,
            45
        );
    }

    #[test]
    fn task_retry_creates_a_new_history_entry_without_overwriting_original() {
        let database = AppDatabase::in_memory().expect("database should initialize");
        let mut original = queued_local_task("task-original");
        original.status = "failed".to_string();
        original.progress_percent = 40;
        original.error = Some("temporary worker error".to_string());
        database
            .insert_task(&original)
            .expect("original task should be stored");

        let retried = database
            .retry_task("task-original", "task-retry".to_string(), 50)
            .expect("failed task should be retryable");
        assert_eq!(retried.status, "queued");
        assert_eq!(retried.progress_percent, 0);
        assert_eq!(retried.retry_of.as_deref(), Some("task-original"));
        assert_eq!(retried.operation, original.operation);
        assert_eq!(retried.input, original.input);

        let tasks = database.list_tasks().expect("task history should load");
        assert_eq!(tasks.len(), 2);
        let original_after_retry = database
            .task("task-original")
            .expect("original should load")
            .expect("original should remain");
        assert_eq!(original_after_retry.status, "failed");
        assert_eq!(
            database
                .retry_task("task-retry", "task-retry-again".to_string(), 60)
                .expect_err("queued task must not be retried"),
            "Only failed or cancelled tasks can be retried."
        );
    }

    #[test]
    fn worker_registry_survives_restart_as_offline() {
        let path = temporary_database_path();
        fs::create_dir_all(path.parent().expect("database parent should exist"))
            .expect("test database directory should be created");
        let database = AppDatabase::open(&path).expect("database should initialize");
        database
            .save_worker(&WorkerSnapshot {
                worker_id: "worker-test".to_string(),
                device_id: "TEST-DEVICE".to_string(),
                protocol_version: "1.0".to_string(),
                status: "online".to_string(),
                registered_at_ms: 10,
                last_seen_at_ms: 20,
            })
            .expect("worker should be persisted");
        drop(database);

        let reopened = AppDatabase::open(&path).expect("database should reopen");
        let workers = reopened
            .list_workers()
            .expect("worker registry should load");
        assert_eq!(workers.len(), 1);
        assert_eq!(workers[0].status, "offline");
        assert_eq!(workers[0].registered_at_ms, 10);
        assert_eq!(workers[0].last_seen_at_ms, 20);

        drop(reopened);
        fs::remove_dir_all(path.parent().expect("database parent should exist"))
            .expect("test database directory should be removed");
    }
}
