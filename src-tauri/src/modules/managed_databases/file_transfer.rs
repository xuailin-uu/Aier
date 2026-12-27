use super::{
    domain::*,
    service::{Connection, Inner, ManagedDatabaseService, busy, driver_error},
    sql_script::{SqlSplitter, SqlStatement},
};
use crate::{
    error::{AppErrorDto, AppResult, ResultExt},
    tasks::TaskState,
};
use futures::TryStreamExt;
use parking_lot::{Mutex, RwLock};
use sha2::{Digest, Sha256};
use sqlx::{
    ConnectOptions, Connection as _, MySqlConnection, Row, TypeInfo, ValueRef,
    mysql::MySqlConnectOptions,
    postgres::PgConnection,
    sqlite::{SqliteConnectOptions, SqliteConnection as SqliteClient},
};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    fs::File as AsyncFile,
    io::{AsyncWriteExt, BufWriter},
    sync::{OwnedSemaphorePermit, Semaphore},
};
use tokio_util::sync::CancellationToken;

const MAX_FILE_INPUT_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_FILE_OUTPUT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_FILE_TABLES: usize = 2000;
const FILE_BUFFER_BYTES: usize = 256 * 1024;
const FILE_CELL_BYTES: usize = 256 * 1024;
const MAX_EXPORT_ROW_SQL_BYTES: usize = 1024 * 1024;
const FILE_TASK_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const FILE_PROGRESS_BYTES: u64 = 16 * 1024 * 1024;

type FileSink = Arc<dyn Fn(DatabaseFileTaskFrame) -> bool + Send + Sync>;

#[derive(Default)]
struct FileProgress {
    owner: String,
    task_id: String,
    subscription_id: String,
    sink: Option<FileSink>,
    latest: Option<DatabaseFileTaskFrame>,
}

impl FileProgress {
    fn require(&self, owner: &str, id: &str) -> AppResult<()> {
        validate_id(id)?;
        if self.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "文件任务属于其他窗口",
            ));
        }
        if self.task_id != id {
            return Err(stale_file_task());
        }
        Ok(())
    }

    fn detach(&mut self, owner: &str, id: &str, subscription: &str) -> AppResult<()> {
        self.require(owner, id)?;
        if self.subscription_id != subscription {
            return Err(stale_file_task());
        }
        self.sink = None;
        Ok(())
    }

    fn attach(
        &mut self,
        owner: &str,
        id: &str,
        subscription: String,
        sink: FileSink,
    ) -> AppResult<Option<DatabaseFileTaskFrame>> {
        self.require(owner, id)?;
        validate_id(&subscription)?;
        if self.sink.is_some() && self.subscription_id != subscription {
            return Err(busy());
        }
        self.subscription_id = subscription;
        if !self.latest.as_ref().is_some_and(|frame| frame.terminal) {
            self.sink = Some(sink);
        }
        Ok(self.latest.clone())
    }

    fn publish(state: &Mutex<Self>, frame: DatabaseFileTaskFrame) -> bool {
        let (sink, token) = {
            let mut current = state.lock();
            if current.task_id != frame.task_id {
                return false;
            }
            if current
                .latest
                .as_ref()
                .is_some_and(|last| last.terminal || last.sequence >= frame.sequence)
            {
                return true;
            }
            let sink = if frame.terminal {
                current.sink.take()
            } else {
                current.sink.clone()
            };
            current.latest = Some(frame.clone());
            (sink, current.subscription_id.clone())
        };
        if sink.is_none_or(|send| send(frame)) {
            return true;
        }
        let current = state.lock();
        current.sink.is_none() || current.subscription_id != token
    }
}

struct FileTask {
    owner: String,
    id: String,
    cancellation: CancellationToken,
    finished: CancellationToken,
}

#[derive(Default)]
struct Progress {
    phase: Option<DatabaseFileTaskPhase>,
    bytes_processed: u64,
    total_bytes: Option<u64>,
    statements_completed: u32,
    statements_total: Option<u32>,
    rows_exported: u64,
    failed_line: Option<u64>,
    partial: bool,
}

struct Reporter {
    id: String,
    sequence: AtomicU32,
    progress: Mutex<Progress>,
    last_sent: Mutex<(Instant, u64)>,
    cancellation: CancellationToken,
    sink: FileSink,
}

pub(super) struct FileRuntime {
    slots: Arc<Semaphore>,
    blocking_slots: Arc<Semaphore>,
    tasks: RwLock<HashMap<String, Arc<FileTask>>>,
    // One execution slot, one last frame, one replaceable view. Never retain file contents.
    progress: Arc<Mutex<FileProgress>>,
    #[cfg(feature = "desktop")]
    dialog_app: Mutex<Option<tauri::AppHandle>>,
}

impl FileRuntime {
    pub(super) fn new(blocking_slots: Arc<Semaphore>) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(1)),
            blocking_slots,
            tasks: RwLock::new(HashMap::new()),
            progress: Arc::default(),
            #[cfg(feature = "desktop")]
            dialog_app: Mutex::new(None),
        }
    }

    #[cfg(feature = "desktop")]
    pub(super) fn set_app_handle(&self, app: tauri::AppHandle) {
        *self.dialog_app.lock() = Some(app);
    }
}

impl Reporter {
    fn new(id: String, cancellation: CancellationToken, sink: FileSink) -> Self {
        Self {
            id,
            sequence: AtomicU32::new(0),
            progress: Mutex::new(Progress::default()),
            last_sent: Mutex::new((Instant::now(), 0)),
            cancellation,
            sink,
        }
    }

    fn report(
        &self,
        phase: DatabaseFileTaskPhase,
        update: impl FnOnce(&mut Progress),
        outcome: Option<DatabaseFileTaskOutcome>,
        error: Option<AppErrorDto>,
        terminal: bool,
    ) {
        let mut progress = self.progress.lock();
        progress.phase = Some(phase);
        update(&mut progress);
        let now = Instant::now();
        let mut last_sent = self.last_sent.lock();
        let changed_bytes = progress.bytes_processed.saturating_sub(last_sent.1);
        let statement_checkpoint =
            progress.statements_completed > 0 && progress.statements_completed.is_multiple_of(1000);
        if !terminal
            && now.duration_since(last_sent.0) < Duration::from_millis(250)
            && changed_bytes < FILE_PROGRESS_BYTES
            && !statement_checkpoint
        {
            return;
        }
        *last_sent = (now, progress.bytes_processed);
        let frame = DatabaseFileTaskFrame {
            task_id: self.id.clone(),
            sequence: self.sequence.fetch_add(1, Ordering::Relaxed),
            phase,
            bytes_processed: progress.bytes_processed,
            total_bytes: progress.total_bytes,
            statements_completed: progress.statements_completed,
            statements_total: progress.statements_total,
            rows_exported: progress.rows_exported,
            failed_line: progress.failed_line,
            partial: progress.partial,
            terminal,
            outcome,
            error,
        };
        if !(self.sink)(frame) {
            self.cancellation.cancel();
        }
    }

    fn set_total_bytes(&self, total: u64) {
        self.progress.lock().total_bytes = Some(total);
    }
}

fn invalid_path() -> AppErrorDto {
    AppErrorDto::new(
        "database.file_invalid_path",
        "所选文件路径无效或包含重解析点",
    )
}

fn is_network_path(path: &Path) -> bool {
    let value = path.to_string_lossy();
    value.starts_with("\\\\") || value.starts_with("//")
}

#[cfg(windows)]
fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x0400 != 0
}

#[cfg(not(windows))]
fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn validate_ancestors(path: &Path) -> AppResult<()> {
    if !path.is_absolute()
        || is_network_path(path)
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(invalid_path());
    }
    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor).map_err(|_| invalid_path())?;
        if is_reparse_point(&metadata) {
            return Err(invalid_path());
        }
    }
    Ok(())
}

fn open_script(path: &Path) -> AppResult<(File, u64)> {
    validate_ancestors(path)?;
    let mut file = OpenOptions::new()
        .read(true)
        .open(path)
        .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法打开所选 SQL 文件"))?;
    let metadata = file
        .metadata()
        .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法读取 SQL 文件属性"))?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_INPUT_BYTES {
        return Err(AppErrorDto::new(
            "database.file_limit_exceeded",
            "SQL 文件必须是普通文件且不超过 1 GiB",
        ));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法读取 SQL 文件"))?;
    Ok((file, metadata.len()))
}

fn validate_export_target(path: &Path) -> AppResult<()> {
    if !path.is_absolute()
        || is_network_path(path)
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(invalid_path());
    }
    let parent = path.parent().ok_or_else(invalid_path)?;
    validate_ancestors(parent)?;
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() || is_reparse_point(&metadata) => Err(invalid_path()),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(invalid_path()),
    }
}

#[derive(Clone, Copy)]
enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

struct TextDecoder {
    encoding: TextEncoding,
    pending: Vec<u8>,
    high_surrogate: Option<u16>,
}

impl TextDecoder {
    fn new(encoding: TextEncoding) -> Self {
        Self {
            encoding,
            pending: Vec::with_capacity(4),
            high_surrogate: None,
        }
    }

    fn feed(&mut self, bytes: &[u8], final_chunk: bool) -> AppResult<String> {
        self.pending.extend_from_slice(bytes);
        match self.encoding {
            TextEncoding::Utf8 => self.decode_utf8(final_chunk),
            TextEncoding::Utf16Le => self.decode_utf16(true, final_chunk),
            TextEncoding::Utf16Be => self.decode_utf16(false, final_chunk),
        }
    }

    fn decode_utf8(&mut self, final_chunk: bool) -> AppResult<String> {
        match std::str::from_utf8(&self.pending) {
            Ok(text) => {
                let decoded = text.to_owned();
                self.pending.clear();
                Ok(decoded)
            }
            Err(error) if error.error_len().is_none() && !final_chunk => {
                let valid = error.valid_up_to();
                let decoded = std::str::from_utf8(&self.pending[..valid])
                    .map_err(|_| invalid_encoding())?
                    .to_owned();
                self.pending.drain(..valid);
                Ok(decoded)
            }
            Err(_) => Err(invalid_encoding()),
        }
    }

    fn decode_utf16(&mut self, little_endian: bool, final_chunk: bool) -> AppResult<String> {
        let paired_length = self.pending.len() & !1;
        let remaining = self.pending.split_off(paired_length);
        let pairs = std::mem::replace(&mut self.pending, remaining);
        let mut output = String::with_capacity(pairs.len());
        for pair in pairs.chunks_exact(2) {
            let unit = if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            };
            match self.high_surrogate.take() {
                Some(high) if (0xdc00..=0xdfff).contains(&unit) => {
                    let scalar =
                        0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(unit) - 0xdc00);
                    output.push(char::from_u32(scalar).ok_or_else(invalid_encoding)?);
                }
                Some(_) => return Err(invalid_encoding()),
                None if (0xd800..=0xdbff).contains(&unit) => self.high_surrogate = Some(unit),
                None if (0xdc00..=0xdfff).contains(&unit) => return Err(invalid_encoding()),
                None => output.push(char::from_u32(u32::from(unit)).ok_or_else(invalid_encoding)?),
            }
        }
        if final_chunk && (!self.pending.is_empty() || self.high_surrogate.is_some()) {
            return Err(invalid_encoding());
        }
        Ok(output)
    }
}

fn invalid_encoding() -> AppErrorDto {
    AppErrorDto::new(
        "database.file_invalid_encoding",
        "SQL 文件编码无效，仅支持 UTF-8、UTF-8 BOM、UTF-16 LE 与 UTF-16 BE",
    )
}

fn scan_sql_file(
    mut file: File,
    no_backslash_escapes: bool,
    cancellation: &CancellationToken,
    progress: &AtomicU64,
    mut emit: impl FnMut(SqlStatement) -> AppResult<()>,
) -> AppResult<(File, u64, u32)> {
    file.seek(SeekFrom::Start(0))
        .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法读取 SQL 文件"))?;
    let size = file
        .metadata()
        .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法读取 SQL 文件属性"))?
        .len();
    if size > MAX_FILE_INPUT_BYTES {
        return Err(AppErrorDto::new(
            "database.file_limit_exceeded",
            "SQL 文件不超过 1 GiB",
        ));
    }
    let mut header = [0_u8; 3];
    let mut header_length = 0;
    while header_length < header.len() {
        let read = file
            .read(&mut header[header_length..])
            .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法读取 SQL 文件"))?;
        if read == 0 {
            break;
        }
        header_length += read;
    }
    let (encoding, prefix) = match &header[..header_length] {
        [0xef, 0xbb, 0xbf, rest @ ..] => (TextEncoding::Utf8, rest.to_vec()),
        [0xff, 0xfe, rest @ ..] => (TextEncoding::Utf16Le, rest.to_vec()),
        [0xfe, 0xff, rest @ ..] => (TextEncoding::Utf16Be, rest.to_vec()),
        bytes => (TextEncoding::Utf8, bytes.to_vec()),
    };
    let mut decoder = TextDecoder::new(encoding);
    let mut splitter = SqlSplitter::new(no_backslash_escapes);
    if !prefix.is_empty() {
        let decoded = decoder.feed(&prefix, false)?;
        splitter.feed(decoded.as_bytes(), &mut emit)?;
    }
    let mut raw_buffer = vec![0_u8; FILE_BUFFER_BYTES];
    let mut raw_count = header_length as u64;
    progress.store(raw_count, Ordering::Release);
    loop {
        if cancellation.is_cancelled() {
            return Err(AppErrorDto::new("database.cancelled", "SQL 文件操作已取消"));
        }
        let read = file
            .read(&mut raw_buffer)
            .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法读取 SQL 文件"))?;
        if read == 0 {
            break;
        }
        raw_count = raw_count.saturating_add(read as u64);
        if raw_count > MAX_FILE_INPUT_BYTES {
            return Err(AppErrorDto::new(
                "database.file_limit_exceeded",
                "SQL 文件不超过 1 GiB",
            ));
        }
        progress.store(raw_count, Ordering::Release);
        let decoded = decoder.feed(&raw_buffer[..read], false)?;
        splitter.feed(decoded.as_bytes(), &mut emit)?;
    }
    let final_text = decoder.feed(&[], true)?;
    splitter.feed(final_text.as_bytes(), &mut emit)?;
    let count = splitter.finish(&mut emit)?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| AppErrorDto::new("database.file_read_failed", "无法重读 SQL 文件"))?;
    Ok((file, size, count))
}

struct FileConnectionIdentity {
    id: u32,
    server_uuid: uuid::Uuid,
    lock_name: String,
}

struct FileConnections {
    data: MySqlConnection,
    control: MySqlConnection,
    identity: FileConnectionIdentity,
    no_backslash_escapes: bool,
    _physical: [OwnedSemaphorePermit; 2],
}

async fn connect_file_connections(
    inner: &Inner,
    connection: &Connection,
    cancellation: &CancellationToken,
) -> AppResult<FileConnections> {
    let physical_data = inner
        .physical_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            AppErrorDto::new(
                "database.limit_exceeded",
                "文件任务需要两个受控数据库连接，当前物理连接预算不足",
            )
        })?;
    let physical_control = inner
        .physical_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            AppErrorDto::new(
                "database.limit_exceeded",
                "文件任务需要两个受控数据库连接，当前物理连接预算不足",
            )
        })?;
    let operation = inner
        .operation_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    let options: MySqlConnectOptions = connection.pool.connect_options().as_ref().clone();
    let connect = async {
        let data = MySqlConnection::connect_with(&options)
            .await
            .map_err(driver_error)?;
        let control = match MySqlConnection::connect_with(&options).await {
            Ok(control) => control,
            Err(error) => {
                let data = data;
                let _ = data.close().await;
                return Err(driver_error(error));
            }
        };
        Ok((data, control))
    };
    let (mut data, mut control) = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(AppErrorDto::new("database.cancelled", "数据库文件任务已取消")),
        result = tokio::time::timeout(Duration::from_secs(10), connect) => result
            .map_err(|_| AppErrorDto::new("database.timeout", "文件任务连接数据库超时").retryable())??,
    };
    drop(operation);
    let identity_result = async {
        let id: u32 = sqlx::query_scalar("SELECT CONNECTION_ID()")
            .fetch_one(&mut data)
            .await
            .map_err(driver_error)?;
        let server_uuid: String = sqlx::query_scalar("SELECT @@server_uuid")
            .fetch_one(&mut data)
            .await
            .map_err(driver_error)?;
        let server_uuid = uuid::Uuid::parse_str(&server_uuid).map_err(|_| {
            AppErrorDto::new("database.cancel_unconfirmed", "无法确认数据库实例身份")
        })?;
        let lock_name = format!("toolbox_file_{}", uuid::Uuid::new_v4().simple());
        let acquired: Option<i64> = sqlx::query_scalar("SELECT GET_LOCK(?,0)")
            .bind(&lock_name)
            .fetch_one(&mut data)
            .await
            .map_err(driver_error)?;
        if acquired != Some(1) {
            return Err(
                AppErrorDto::new("database.busy", "无法取得文件任务连接的生命周期锁").retryable(),
            );
        }
        let control_uuid: String = sqlx::query_scalar("SELECT @@server_uuid")
            .fetch_one(&mut control)
            .await
            .map_err(driver_error)?;
        if uuid::Uuid::parse_str(&control_uuid).ok() != Some(server_uuid) {
            return Err(AppErrorDto::new(
                "database.cancel_unconfirmed",
                "数据库节点在文件任务连接期间发生变化",
            ));
        }
        let mode: String = sqlx::query_scalar("SELECT @@SESSION.sql_mode")
            .fetch_one(&mut data)
            .await
            .map_err(driver_error)?;
        let no_backslash_escapes = mode
            .split(',')
            .any(|value| value.eq_ignore_ascii_case("NO_BACKSLASH_ESCAPES"));
        sqlx::query("SET NAMES utf8mb4")
            .execute(&mut data)
            .await
            .map_err(driver_error)?;
        Ok((
            FileConnectionIdentity {
                id,
                server_uuid,
                lock_name,
            },
            no_backslash_escapes,
        ))
    }
    .await;
    let (identity, no_backslash_escapes) = match identity_result {
        Ok(value) => value,
        Err(error) => {
            let _ = data.close().await;
            let _ = control.close().await;
            return Err(error);
        }
    };
    let _ = no_backslash_escapes;
    Ok(FileConnections {
        data,
        control,
        identity,
        no_backslash_escapes,
        _physical: [physical_data, physical_control],
    })
}

async fn terminate_file_connection(
    control: &mut MySqlConnection,
    identity: &FileConnectionIdentity,
) -> AppResult<()> {
    let terminate = async {
        let server_uuid: String = sqlx::query_scalar("SELECT @@server_uuid")
            .fetch_one(&mut *control)
            .await
            .map_err(|_| cancel_unconfirmed())?;
        if uuid::Uuid::parse_str(&server_uuid).ok() != Some(identity.server_uuid) {
            return Err(cancel_unconfirmed());
        }
        let owner: Option<u64> = sqlx::query_scalar("SELECT CAST(IS_USED_LOCK(?) AS UNSIGNED)")
            .bind(&identity.lock_name)
            .fetch_one(&mut *control)
            .await
            .map_err(|_| cancel_unconfirmed())?;
        if owner != Some(u64::from(identity.id)) {
            let active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID=?",
            )
            .bind(identity.id)
            .fetch_one(&mut *control)
            .await
            .map_err(|_| cancel_unconfirmed())?;
            if active == 0 {
                return Ok(());
            }
            return Err(cancel_unconfirmed());
        }
        let killed = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "KILL CONNECTION {}",
            identity.id
        )))
        .execute(&mut *control)
        .await;
        if let Err(error) = killed {
            let missing = error
                .as_database_error()
                .and_then(|value| value.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
                .is_some_and(|value| value.number() == 1094);
            if !missing {
                return Err(cancel_unconfirmed());
            }
        }
        for _ in 0..20 {
            let active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID=?",
            )
            .bind(identity.id)
            .fetch_one(&mut *control)
            .await
            .map_err(|_| cancel_unconfirmed())?;
            if active == 0 {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(cancel_unconfirmed())
    };
    tokio::time::timeout(Duration::from_millis(1200), terminate)
        .await
        .unwrap_or_else(|_| Err(cancel_unconfirmed()))
}

fn cancel_unconfirmed() -> AppErrorDto {
    AppErrorDto::new(
        "database.cancel_unconfirmed",
        "已请求停止 SQL 文件操作，但无法确认服务器语句终止",
    )
    .retryable()
}

fn is_cancelled(error: &AppErrorDto) -> bool {
    error.code == "database.cancelled"
}

async fn execute_file_statement(
    connection: &mut MySqlConnection,
    statement: &SqlStatement,
) -> AppResult<()> {
    let mut rows =
        sqlx::raw_sql(sqlx::AssertSqlSafe(statement.sql.clone())).fetch(&mut *connection);
    while rows
        .try_next()
        .await
        .map_err(super::query::query_error)?
        .is_some()
    {
        // Drain result rows without retaining them in the UI or query cache.
    }
    Ok(())
}

struct ScriptExecution {
    input_size: u64,
    statement_count: u32,
    database: String,
    no_backslash_escapes: bool,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
    progress_bytes: Arc<AtomicU64>,
}

async fn execute_script(
    file: File,
    context: ScriptExecution,
    connection: &mut MySqlConnection,
) -> AppResult<()> {
    let ScriptExecution {
        input_size,
        statement_count,
        database,
        no_backslash_escapes,
        cancellation,
        reporter,
        progress_bytes,
    } = context;
    let database = quote_mysql_identifier(&database)?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("USE {database}")))
        .execute(&mut *connection)
        .await
        .map_err(super::query::query_error)?;
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    let read_cancel = cancellation.child_token();
    let reader_cancel = read_cancel.clone();
    let read_progress = progress_bytes.clone();
    let reader = tokio::task::spawn_blocking(move || {
        scan_sql_file(
            file,
            no_backslash_escapes,
            &reader_cancel,
            &read_progress,
            |statement| {
                sender
                    .blocking_send(statement)
                    .map_err(|_| AppErrorDto::new("database.cancelled", "SQL 文件读取已停止"))
            },
        )
    });
    let mut completed = 0_u32;
    let execution = async {
        loop {
            let statement = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(AppErrorDto::new("database.cancelled", "SQL 文件操作已取消")),
                statement = receiver.recv() => match statement { Some(statement) => statement, None => break },
            };
            if cancellation.is_cancelled() {
                return Err(AppErrorDto::new("database.cancelled", "SQL 文件操作已取消"));
            }
            let line = statement.line;
            execute_file_statement(connection, &statement)
                .await
                .inspect_err(|error| {
                    reporter.report(
                        DatabaseFileTaskPhase::Executing,
                        |progress| {
                            progress.failed_line = Some(line);
                            progress.statements_completed = completed;
                            progress.statements_total = Some(statement_count);
                            progress.bytes_processed =
                                input_size.saturating_add(progress_bytes.load(Ordering::Acquire));
                            progress.total_bytes = Some(input_size.saturating_mul(2));
                            progress.partial = completed > 0;
                        },
                        None,
                        Some(error.clone()),
                        false,
                    );
                })?;
            completed = completed.saturating_add(1);
            reporter.report(
                DatabaseFileTaskPhase::Executing,
                |progress| {
                    progress.statements_completed = completed;
                    progress.statements_total = Some(statement_count);
                    progress.bytes_processed =
                        input_size.saturating_add(progress_bytes.load(Ordering::Acquire));
                    progress.total_bytes = Some(input_size.saturating_mul(2));
                    progress.partial = completed > 0;
                },
                None,
                None,
                false,
            );
        }
        Ok(())
    };
    let execution_result = execution.await;
    if execution_result.is_err() {
        read_cancel.cancel();
    }
    drop(receiver);
    let (_file, second_size, second_count) = reader
        .await
        .app_error("database.file_reader_failed", "SQL 文件读取任务失败")??;
    execution_result?;
    if second_size != input_size || second_count != statement_count {
        return Err(AppErrorDto::new(
            "database.file_changed",
            "SQL 文件在预检后发生变化，执行已停止",
        ));
    }
    if connection.in_transaction() {
        sqlx::query("ROLLBACK")
            .execute(&mut *connection)
            .await
            .map_err(super::query::query_error)?;
        return Err(AppErrorDto::new(
            "database.file_uncommitted_transaction",
            "SQL 文件结束时仍有未提交事务；该事务已回滚，之前已提交的语句无法撤销",
        ));
    }
    Ok(())
}

enum FileOperation {
    Import { database: String },
    Export { request: StartDatabaseExportRequest },
}

#[derive(Clone)]
enum FileConnection {
    MySql(Arc<Connection>),
    PostgreSql(Arc<super::postgres::PostgresConnection>),
    Sqlite(Arc<super::sqlite::SqliteConnection>),
}

struct FileTaskStart {
    owner: String,
    connection: FileConnection,
    connection_id: String,
    path: PathBuf,
    operation: FileOperation,
    file_slot: OwnedSemaphorePermit,
    sink: FileSink,
}

impl ManagedDatabaseService {
    async fn connected_file(&self, owner: &str, id: &str) -> AppResult<FileConnection> {
        let config = self.0.repository.get(id).await?.config;
        match config.engine {
            DatabaseEngine::MySql => self.connected(owner, id).map(FileConnection::MySql),
            DatabaseEngine::PostgreSql => self
                .connected_postgres(owner, id)
                .map(FileConnection::PostgreSql),
            DatabaseEngine::Sqlite => self.connected_sqlite(owner, id).map(FileConnection::Sqlite),
            DatabaseEngine::Redis | DatabaseEngine::MongoDb => Err(AppErrorDto::new(
                "database.unsupported_operation",
                "Redis 与 MongoDB 不支持关系数据库 SQL 文件导入或导出",
            )),
        }
    }

    #[cfg(feature = "desktop")]
    pub fn set_app_handle(&self, app: tauri::AppHandle) {
        self.0.files.set_app_handle(app.clone());
        self.0.sqlite.set_app_handle(app);
    }

    #[cfg(feature = "desktop")]
    pub async fn start_database_script(
        &self,
        owner: &str,
        request: StartDatabaseScriptRequest,
        sink: impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<Option<String>> {
        self.accepting()?;
        validate_database_name(&request.database)?;
        let connection = self.connected_file(owner, &request.connection_id).await?;
        if matches!(&connection, FileConnection::Sqlite(connection) if connection.read_only) {
            return Err(AppErrorDto::new(
                "database.permission_denied",
                "SQLite 连接处于只读模式，不能导入 SQL 文件",
            ));
        }
        let file_slot = self
            .0
            .files
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let path = self.pick_script_file().await?;
        let Some(path) = path else { return Ok(None) };
        self.spawn_file_task(FileTaskStart {
            owner: owner.to_owned(),
            connection,
            connection_id: request.connection_id,
            path,
            operation: FileOperation::Import {
                database: request.database,
            },
            file_slot,
            sink: Arc::new(sink),
        })
        .await
        .map(Some)
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn start_database_script(
        &self,
        _owner: &str,
        _request: StartDatabaseScriptRequest,
        _sink: impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<Option<String>> {
        Err(dialog_unavailable())
    }

    #[cfg(feature = "desktop")]
    pub async fn start_database_export(
        &self,
        owner: &str,
        request: StartDatabaseExportRequest,
        sink: impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<Option<String>> {
        self.accepting()?;
        validate_export_request(&request)?;
        let connection = self.connected_file(owner, &request.connection_id).await?;
        let file_slot = self
            .0
            .files
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let path = self.pick_export_file(&request).await?;
        let Some(path) = path else { return Ok(None) };
        self.spawn_file_task(FileTaskStart {
            owner: owner.to_owned(),
            connection,
            connection_id: request.connection_id.clone(),
            path,
            operation: FileOperation::Export { request },
            file_slot,
            sink: Arc::new(sink),
        })
        .await
        .map(Some)
    }

    #[cfg(not(feature = "desktop"))]
    pub async fn start_database_export(
        &self,
        _owner: &str,
        _request: StartDatabaseExportRequest,
        _sink: impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<Option<String>> {
        Err(dialog_unavailable())
    }

    pub fn detach_file_progress(&self, owner: &str, id: &str, subscription: &str) -> AppResult<()> {
        self.0.files.progress.lock().detach(owner, id, subscription)
    }

    pub fn resume_file_progress(
        &self,
        owner: &str,
        id: &str,
        subscription: String,
        sink: impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<Option<DatabaseFileTaskFrame>> {
        self.0
            .files
            .progress
            .lock()
            .attach(owner, id, subscription, Arc::new(sink))
    }

    pub async fn cancel_database_file_task(&self, owner: &str, id: &str) -> AppResult<()> {
        validate_id(id)?;
        let task = self
            .0
            .files
            .tasks
            .read()
            .get(id)
            .cloned()
            .ok_or_else(stale_file_task)?;
        if task.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "文件任务属于其他窗口",
            ));
        }
        self.0.tasks.cancel(id);
        task.cancellation.cancel();
        tokio::time::timeout(Duration::from_secs(3), task.finished.cancelled())
            .await
            .map_err(|_| cancel_unconfirmed())?;
        Ok(())
    }

    async fn pick_script_file(&self) -> AppResult<Option<PathBuf>> {
        #[cfg(feature = "desktop")]
        {
            use tauri_plugin_dialog::DialogExt;
            let app = self
                .0
                .files
                .dialog_app
                .lock()
                .clone()
                .ok_or_else(dialog_unavailable)?;
            let permit = self
                .0
                .blocking_slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| busy())?;
            let selected = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                app.dialog()
                    .file()
                    .add_filter("SQL 文件", &["sql", "txt"])
                    .blocking_pick_file()
            })
            .await
            .app_error("database.file_dialog_failed", "无法打开 SQL 文件选择窗口")?;
            selected
                .map(|path| {
                    path.into_path().map_err(|_| {
                        AppErrorDto::new("database.file_invalid_path", "所选 SQL 文件路径无效")
                    })
                })
                .transpose()
        }
        #[cfg(not(feature = "desktop"))]
        Err(dialog_unavailable())
    }

    async fn pick_export_file(
        &self,
        request: &StartDatabaseExportRequest,
    ) -> AppResult<Option<PathBuf>> {
        #[cfg(feature = "desktop")]
        {
            use tauri_plugin_dialog::DialogExt;
            let app = self
                .0
                .files
                .dialog_app
                .lock()
                .clone()
                .ok_or_else(dialog_unavailable)?;
            let file_name = request
                .table
                .as_deref()
                .unwrap_or(&request.database)
                .to_owned();
            let permit = self
                .0
                .blocking_slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| busy())?;
            let selected = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                app.dialog()
                    .file()
                    .set_file_name(format!("{file_name}.sql"))
                    .add_filter("SQL 文件", &["sql"])
                    .blocking_save_file()
            })
            .await
            .app_error("database.file_dialog_failed", "无法打开 SQL 文件保存窗口")?;
            selected
                .map(|path| {
                    path.into_path().map_err(|_| {
                        AppErrorDto::new("database.file_invalid_path", "保存 SQL 文件路径无效")
                    })
                })
                .transpose()
        }
        #[cfg(not(feature = "desktop"))]
        {
            let _ = request;
            Err(dialog_unavailable())
        }
    }

    async fn spawn_file_task(&self, start: FileTaskStart) -> AppResult<String> {
        let FileTaskStart {
            owner,
            connection,
            connection_id,
            path,
            operation,
            file_slot,
            sink,
        } = start;
        let atomic_sqlite_import = matches!(
            (&connection, &operation),
            (FileConnection::Sqlite(_), FileOperation::Import { .. })
        );
        self.accepting()?;
        let database = match &operation {
            FileOperation::Import { database } => database,
            FileOperation::Export { request } => &request.database,
        };
        validate_database_name(database)?;
        let schema_guard = self.reserve_database_schema_change(&connection_id, database)?;
        let metadata_slot = match &connection {
            FileConnection::MySql(connection) => Some(
                connection
                    .metadata_slot
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| busy())?,
            ),
            FileConnection::PostgreSql(_) | FileConnection::Sqlite(_) => None,
        };
        let physical_slot = match &connection {
            FileConnection::PostgreSql(_) | FileConnection::Sqlite(_) => Some(
                self.0
                    .physical_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| {
                        AppErrorDto::new(
                            "database.limit_exceeded",
                            "数据库物理连接已达到 16 个上限",
                        )
                    })?,
            ),
            FileConnection::MySql(_) => None,
        };
        let blocking_slot = self
            .0
            .files
            .blocking_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let registration = self.0.tasks.register_hosted(
            format!("database_file:{owner}:{connection_id}"),
            "database_file",
        );
        let task = Arc::new(FileTask {
            owner,
            id: registration.id.clone(),
            cancellation: registration.cancellation.clone(),
            finished: CancellationToken::new(),
        });
        let progress = self.0.files.progress.clone();
        *progress.lock() = FileProgress {
            owner: task.owner.clone(),
            task_id: task.id.clone(),
            subscription_id: task.id.clone(),
            sink: Some(sink),
            latest: None,
        };
        let reporter = Arc::new(Reporter::new(
            task.id.clone(),
            task.cancellation.clone(),
            Arc::new(move |frame| FileProgress::publish(&progress, frame)),
        ));
        self.0
            .files
            .tasks
            .write()
            .insert(task.id.clone(), task.clone());
        let inner = self.0.clone();
        let task_for_worker = task.clone();
        let task_id = task.id.clone();
        self.0.tracker.spawn(async move {
            inner.tasks.set_state(&task_id, TaskState::Running);
            let started = Instant::now();
            let result = run_file_operation(
                inner.clone(),
                connection.clone(),
                physical_slot,
                path,
                operation,
                task_for_worker.cancellation.clone(),
                reporter.clone(),
            )
            .await;
            let error = result.as_ref().err().cloned();
            let partial = error.is_some();
            let phase = if result.is_ok() {
                DatabaseFileTaskPhase::Completed
            } else {
                reporter
                    .progress
                    .lock()
                    .phase
                    .unwrap_or(DatabaseFileTaskPhase::Executing)
            };
            let outcome = match error.as_ref() {
                Some(error) if is_cancelled(error) => DatabaseFileTaskOutcome::Cancelled,
                Some(_) => DatabaseFileTaskOutcome::Failed,
                None => DatabaseFileTaskOutcome::Completed,
            };
            reporter.report(
                phase,
                |progress| {
                    progress.partial =
                        partial && progress.statements_completed > 0 && !atomic_sqlite_import;
                },
                Some(outcome),
                error,
                true,
            );
            tracing::info!(
                target: "managed_database::file_task",
                task_id = %task_id,
                elapsed_ms = started.elapsed().as_millis(),
                successful = result.is_ok(),
                "database file task finished"
            );
            inner.tasks.set_state(
                &task_id,
                match outcome {
                    DatabaseFileTaskOutcome::Completed => TaskState::Completed,
                    DatabaseFileTaskOutcome::Failed => TaskState::Failed,
                    DatabaseFileTaskOutcome::Cancelled => TaskState::Cancelled,
                },
            );
            inner.tasks.remove(&task_id);
            inner.files.tasks.write().remove(&task_id);
            task_for_worker.finished.cancel();
            drop(schema_guard);
            drop(metadata_slot);
            drop(blocking_slot);
            drop(file_slot);
        });
        Ok(task.id.clone())
    }

    #[cfg(test)]
    async fn start_script_path(
        &self,
        owner: &str,
        connection_id: &str,
        database: &str,
        path: PathBuf,
        sink: impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        let connection = self.connected_file(owner, connection_id).await?;
        let file_slot = self
            .0
            .files
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        self.spawn_file_task(FileTaskStart {
            owner: owner.to_owned(),
            connection,
            connection_id: connection_id.to_owned(),
            path,
            operation: FileOperation::Import {
                database: database.into(),
            },
            file_slot,
            sink: Arc::new(sink),
        })
        .await
    }

    #[cfg(test)]
    async fn start_export_path(
        &self,
        owner: &str,
        connection_id: &str,
        request: StartDatabaseExportRequest,
        path: PathBuf,
        sink: impl Fn(DatabaseFileTaskFrame) -> bool + Send + Sync + 'static,
    ) -> AppResult<String> {
        let connection = self.connected_file(owner, connection_id).await?;
        let file_slot = self
            .0
            .files
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        self.spawn_file_task(FileTaskStart {
            owner: owner.to_owned(),
            connection,
            connection_id: connection_id.to_owned(),
            path,
            operation: FileOperation::Export { request },
            file_slot,
            sink: Arc::new(sink),
        })
        .await
    }
}

async fn run_file_operation(
    inner: Arc<Inner>,
    connection: FileConnection,
    physical_slot: Option<OwnedSemaphorePermit>,
    path: PathBuf,
    operation: FileOperation,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    match connection {
        FileConnection::MySql(connection) => {
            run_mysql_file_operation(inner, connection, path, operation, cancellation, reporter)
                .await
        }
        FileConnection::PostgreSql(connection) => {
            let physical_slot = physical_slot.ok_or_else(|| {
                AppErrorDto::new(
                    "database.limit_exceeded",
                    "PostgreSQL 文件连接未取得物理连接预算",
                )
            })?;
            run_postgres_file_operation(
                inner,
                connection,
                physical_slot,
                path,
                operation,
                cancellation,
                reporter,
            )
            .await
        }
        FileConnection::Sqlite(connection) => {
            let physical_slot = physical_slot.ok_or_else(|| {
                AppErrorDto::new(
                    "database.limit_exceeded",
                    "SQLite 文件任务未取得物理连接预算",
                )
            })?;
            run_sqlite_file_operation(
                connection,
                physical_slot,
                path,
                operation,
                cancellation,
                reporter,
            )
            .await
        }
    }
}

async fn run_sqlite_file_operation(
    managed: Arc<super::sqlite::SqliteConnection>,
    _physical: OwnedSemaphorePermit,
    path: PathBuf,
    operation: FileOperation,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    if cancellation.is_cancelled() || managed.cancellation.is_cancelled() {
        return Err(AppErrorDto::new(
            "database.cancelled",
            "SQLite 文件任务已取消",
        ));
    }
    let importing = matches!(operation, FileOperation::Import { .. });
    if importing && managed.read_only {
        return Err(AppErrorDto::new(
            "database.permission_denied",
            "SQLite 连接处于只读模式，不能导入 SQL 文件",
        ));
    }
    let options = SqliteConnectOptions::new()
        .filename(&managed.path)
        .create_if_missing(false)
        .read_only(!importing || managed.read_only)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .disable_statement_logging();
    let connect = SqliteClient::connect_with(&options);
    let mut client = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(AppErrorDto::new("database.cancelled", "SQLite 文件任务已取消")),
        _ = managed.cancellation.cancelled() => return Err(AppErrorDto::new("database.cancelled", "SQLite 连接正在关闭")),
        result = tokio::time::timeout(Duration::from_secs(10), connect) => result
            .map_err(|_| AppErrorDto::new("database.timeout", "SQLite 文件任务连接超时").retryable())?
            .map_err(super::sqlite::driver_error)?,
    };
    let result = match operation {
        FileOperation::Import { database } => {
            if database != managed.file_name {
                Err(AppErrorDto::new(
                    "database.invalid_input",
                    "SQL 文件目标与当前 SQLite 文件不匹配",
                ))
            } else {
                run_sqlite_script_file(path, &mut client, cancellation, reporter).await
            }
        }
        FileOperation::Export { request } => {
            if request.database != managed.file_name || request.schema.is_some() {
                Err(AppErrorDto::new(
                    "database.invalid_input",
                    "SQLite 导出目标与当前文件不匹配",
                ))
            } else {
                run_sqlite_export_file(path, request, &mut client, cancellation, reporter).await
            }
        }
    };
    let close = tokio::time::timeout(Duration::from_secs(2), client.close()).await;
    if close.is_err() && result.is_ok() {
        return Err(
            AppErrorDto::new("database.timeout", "SQLite 文件任务连接仍在释放").retryable(),
        );
    }
    result
}

async fn run_sqlite_script_file(
    path: PathBuf,
    connection: &mut SqliteClient,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    let path_for_worker = path.clone();
    let preflight_cancel = cancellation.child_token();
    let worker_cancel = preflight_cancel.clone();
    let preflight = tokio::task::spawn_blocking(move || {
        let (file, size) = open_script(&path_for_worker)?;
        let progress = AtomicU64::new(0);
        scan_sql_file(file, true, &worker_cancel, &progress, |statement| {
            super::query_plan::sqlite_plan_query(&statement.sql, false).map(|_| ())
        })
        .map(|(file, _, count)| (file, size, count))
    });
    let (file, size, count) = tokio::select! {
        biased;
        _ = cancellation.cancelled() => { preflight_cancel.cancel(); return Err(AppErrorDto::new("database.cancelled", "SQLite SQL 文件预检已取消")); },
        result = preflight => result.map_err(|_| AppErrorDto::new("database.file_reader_failed", "SQLite SQL 文件预检失败"))??,
    };
    if count == 0 {
        return Err(AppErrorDto::new(
            "database.file_empty",
            "SQL 文件不包含可执行语句",
        ));
    }
    reporter.set_total_bytes(size);
    reporter.report(
        DatabaseFileTaskPhase::Validating,
        |progress| {
            progress.bytes_processed = size;
            progress.total_bytes = Some(size);
            progress.statements_total = Some(count);
        },
        None,
        None,
        false,
    );

    sqlx::query("PRAGMA foreign_keys=OFF")
        .execute(&mut *connection)
        .await
        .map_err(super::sqlite::driver_error)?;
    if let Err(error) = sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await
        .map_err(super::sqlite::driver_error)
    {
        let _ = sqlx::query("PRAGMA foreign_keys=ON")
            .execute(&mut *connection)
            .await;
        return Err(error);
    }
    let second_cancel = cancellation.child_token();
    let worker_cancel = second_cancel.clone();
    let progress_bytes = Arc::new(AtomicU64::new(0));
    let worker_progress = progress_bytes.clone();
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    let reader = tokio::task::spawn_blocking(move || {
        scan_sql_file(file, true, &worker_cancel, &worker_progress, |statement| {
            super::query_plan::sqlite_plan_query(&statement.sql, false)?;
            sender
                .blocking_send(statement)
                .map_err(|_| AppErrorDto::new("database.cancelled", "SQLite SQL 文件读取已停止"))
        })
    });
    let mut completed = 0_u32;
    let execution = async {
        loop {
            let statement = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(AppErrorDto::new("database.cancelled", "SQLite SQL 文件导入已取消")),
                statement = receiver.recv() => statement,
            };
            let Some(statement) = statement else { break };
            let line = statement.line;
            if let Err(error) = sqlx::raw_sql(sqlx::AssertSqlSafe(statement.sql.as_str()))
                .execute(&mut *connection).await.map_err(super::sqlite::driver_error) {
                reporter.report(DatabaseFileTaskPhase::Executing, |progress| {
                    progress.failed_line = Some(line);
                    progress.statements_completed = completed;
                    progress.partial = completed > 0;
                }, None, Some(error.clone()), false);
                return Err(error);
            }
            completed = completed.saturating_add(1);
            reporter.report(DatabaseFileTaskPhase::Executing, |progress| {
                progress.statements_completed = completed;
                progress.bytes_processed = size.saturating_add(progress_bytes.load(Ordering::Acquire));
                progress.total_bytes = Some(size.saturating_mul(2));
                progress.partial = completed > 0;
            }, None, None, false);
        }
        Ok::<(), AppErrorDto>(())
    }.await;
    if execution.is_err() {
        second_cancel.cancel();
    }
    let scan = reader
        .await
        .map_err(|_| AppErrorDto::new("database.file_reader_failed", "SQLite SQL 文件读取失败"))?;
    let result = match (execution, scan) {
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok((_, _, scanned))) if scanned != count || completed != count => {
            Err(AppErrorDto::new(
                "database.file_read_failed",
                "SQLite SQL 文件在预检后发生变化，导入已回滚",
            ))
        }
        (Ok(()), Ok(_)) => {
            let violations = sqlx::query("PRAGMA foreign_key_check")
                .fetch_optional(&mut *connection)
                .await
                .map_err(super::sqlite::driver_error)?;
            if violations.is_some() {
                Err(AppErrorDto::new(
                    "database.conflict",
                    "导入数据违反 SQLite 外键约束，全部变更已回滚",
                ))
            } else {
                Ok(())
            }
        }
    };
    match result {
        Ok(()) => {
            sqlx::query("COMMIT")
                .execute(&mut *connection)
                .await
                .map_err(super::sqlite::driver_error)?;
            sqlx::query("PRAGMA foreign_keys=ON")
                .execute(&mut *connection)
                .await
                .map_err(super::sqlite::driver_error)?;
            reporter.report(
                DatabaseFileTaskPhase::Completed,
                |progress| {
                    progress.bytes_processed = size.saturating_mul(2);
                    progress.total_bytes = Some(size.saturating_mul(2));
                    progress.statements_completed = completed;
                    progress.statements_total = Some(count);
                },
                None,
                None,
                false,
            );
            Ok(())
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
            let _ = sqlx::query("PRAGMA foreign_keys=ON")
                .execute(&mut *connection)
                .await;
            Err(error)
        }
    }
}

async fn run_sqlite_export_file(
    path: PathBuf,
    request: StartDatabaseExportRequest,
    connection: &mut SqliteClient,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    validate_export_request(&request)?;
    if request.schema.is_some() {
        return Err(AppErrorDto::new(
            "database.invalid_input",
            "SQLite 导出不包含 Schema",
        ));
    }
    sqlx::query("BEGIN")
        .execute(&mut *connection)
        .await
        .map_err(super::sqlite::driver_error)?;
    let result = async {
        let tables = if let Some(table) = &request.table {
            let exists: Option<String> = sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type='table' AND name=? COLLATE BINARY LIMIT 1")
                .bind(table).fetch_optional(&mut *connection).await.map_err(super::sqlite::driver_error)?;
            exists.into_iter().collect::<Vec<_>>()
        } else {
            sqlx::query_scalar::<_, String>("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name COLLATE BINARY LIMIT 2001")
                .fetch_all(&mut *connection).await.map_err(super::sqlite::driver_error)?
        };
        if tables.is_empty() { return Err(AppErrorDto::new("database.not_found", "SQLite 文件中没有匹配的表")); }
        if tables.len() > MAX_FILE_TABLES { return Err(AppErrorDto::new("database.limit_exceeded", "SQLite 表数量超过 2000 项导出上限")); }
        let (temporary, file) = create_export_file(path.clone(), reporter.id.clone()).await?;
        let mut writer = BufWriter::with_capacity(FILE_BUFFER_BYTES, file);
        let mut output_bytes = 0_u64;
        let export = async {
            write_export_bytes(&mut writer, b"-- Aier SQLite export (UTF-8)\n", &mut output_bytes, &cancellation, &reporter).await?;
            if request.include_structure {
                for table in &tables {
                    let create: Option<String> = sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE type='table' AND name=? COLLATE BINARY")
                        .bind(table).fetch_optional(&mut *connection).await.map_err(super::sqlite::driver_error)?;
                    let create = create.ok_or_else(|| AppErrorDto::new("database.not_found", "SQLite 表定义已变化"))?;
                    if create.len() > 1024 * 1024 { return Err(AppErrorDto::new("database.limit_exceeded", "SQLite 单表定义超过 1 MiB 导出上限")); }
                    write_export_bytes(&mut writer, format!("\n{create};\n").as_bytes(), &mut output_bytes, &cancellation, &reporter).await?;
                }
            }
            if request.include_data {
                for (table_index, table) in tables.iter().enumerate() {
                    let columns = sqlx::query("SELECT name FROM pragma_table_xinfo(?) ORDER BY cid LIMIT 257")
                        .bind(table).fetch_all(&mut *connection).await.map_err(super::sqlite::driver_error)?;
                    if columns.is_empty() || columns.len() > 256 { return Err(AppErrorDto::new("database.limit_exceeded", "SQLite 表字段数量超过 256 项导出上限")); }
                    let names = columns.iter().map(|row| row.try_get::<String, _>("name").map_err(super::sqlite::driver_error)).collect::<AppResult<Vec<_>>>()?;
                    let sql = format!("SELECT {} FROM {}", names.iter().map(|name| quote_sqlite_identifier(name)).collect::<Vec<_>>().join(","), quote_sqlite_identifier(table));
                    let mut rows = sqlx::query(sqlx::AssertSqlSafe(sql.as_str())).fetch(&mut *connection);
                    while let Some(row) = rows.try_next().await.map_err(super::sqlite::driver_error)? {
                        if cancellation.is_cancelled() { return Err(AppErrorDto::new("database.cancelled", "SQLite 导出已取消")); }
                        let values = sqlite_row_sql_literals(&row)?;
                        let statement = format!("INSERT INTO {} ({}) VALUES ({});\n", quote_sqlite_identifier(table), names.iter().map(|name| quote_sqlite_identifier(name)).collect::<Vec<_>>().join(","), values.join(","));
                        if statement.len() > MAX_EXPORT_ROW_SQL_BYTES { return Err(AppErrorDto::new("database.limit_exceeded", "SQLite 单行 SQL 超过导出预算")); }
                        write_export_bytes(&mut writer, statement.as_bytes(), &mut output_bytes, &cancellation, &reporter).await?;
                        reporter.report(DatabaseFileTaskPhase::Exporting, |progress| { progress.rows_exported = progress.rows_exported.saturating_add(1); progress.statements_completed = (table_index as u32).saturating_add(1); progress.statements_total = Some(tables.len() as u32); }, None, None, false);
                    }
                    drop(rows);
                }
            }
            if request.include_structure {
                let trigger_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_schema WHERE type='trigger'")
                    .fetch_one(&mut *connection).await.map_err(super::sqlite::driver_error)?;
                if trigger_count > 0 {
                    write_export_bytes(&mut writer, b"\n-- Triggers are omitted; the SQL importer accepts table, index, and view definitions only.\n", &mut output_bytes, &cancellation, &reporter).await?;
                }
                let extras = sqlx::query("SELECT sql FROM sqlite_schema WHERE type IN ('index','view') AND sql IS NOT NULL ORDER BY CASE type WHEN 'index' THEN 1 ELSE 2 END,name COLLATE BINARY")
                    .fetch_all(&mut *connection).await.map_err(super::sqlite::driver_error)?;
                for row in extras {
                    let sql: String = row.try_get("sql").map_err(super::sqlite::driver_error)?;
                    if sql.len() > 1024 * 1024 { return Err(AppErrorDto::new("database.limit_exceeded", "SQLite 索引、触发器或视图定义超过导出预算")); }
                    write_export_bytes(&mut writer, format!("\n{sql};\n").as_bytes(), &mut output_bytes, &cancellation, &reporter).await?;
                }
            }
            writer.flush().await.map_err(|_| AppErrorDto::new("database.file_write_failed", "无法完成 SQLite 导出文件写入"))?;
            writer.get_ref().sync_all().await.map_err(|_| AppErrorDto::new("database.file_write_failed", "无法同步 SQLite 导出文件"))?;
            Ok::<(), AppErrorDto>(())
        }.await;
        drop(writer);
        match export {
            Ok(()) => {
                sqlx::query("COMMIT").execute(&mut *connection).await.map_err(super::sqlite::driver_error)?;
                if cancellation.is_cancelled() { cleanup_export_file(temporary).await; return Err(AppErrorDto::new("database.cancelled", "SQLite 导出已取消")); }
                if let Err(error) = replace_export_file(path, temporary.clone(), reporter.id.clone()).await { cleanup_export_file(temporary).await; return Err(error); }
                reporter.report(DatabaseFileTaskPhase::Completed, |progress| { progress.bytes_processed = output_bytes; progress.total_bytes = Some(output_bytes); }, None, None, false);
                Ok(())
            }
            Err(error) => {
                let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
                cleanup_export_file(temporary).await;
                Err(error)
            }
        }
    }.await;
    if result.is_err() {
        let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
    }
    result
}

fn quote_sqlite_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn sqlite_row_sql_literals(row: &sqlx::sqlite::SqliteRow) -> AppResult<Vec<String>> {
    let mut values = Vec::with_capacity(row.columns().len());
    for index in 0..row.columns().len() {
        let raw = row
            .try_get_raw(index)
            .map_err(super::sqlite::driver_error)?;
        if raw.is_null() {
            values.push("NULL".into());
            continue;
        }
        let kind = raw.type_info().name().to_ascii_uppercase();
        let literal = match kind.as_str() {
            "INTEGER" => row
                .try_get::<i64, _>(index)
                .map_err(super::sqlite::driver_error)?
                .to_string(),
            "REAL" => {
                let value = row
                    .try_get::<f64, _>(index)
                    .map_err(super::sqlite::driver_error)?;
                if !value.is_finite() {
                    return Err(AppErrorDto::new(
                        "database.unsupported_operation",
                        "SQLite 导出遇到非有限浮点值，无法保真序列化",
                    ));
                }
                let text = value.to_string();
                if text.contains('.') || text.contains('e') || text.contains('E') {
                    text
                } else {
                    format!("{text}.0")
                }
            }
            "TEXT" => {
                let value = row.try_get::<&str, _>(index).map_err(|_| {
                    AppErrorDto::new(
                        "database.unsupported_operation",
                        "SQLite 文本含有无法保真导出的字节",
                    )
                })?;
                format!("CAST(X'{}' AS TEXT)", encode_hex(value.as_bytes()))
            }
            "BLOB" => {
                let value = row
                    .try_get::<&[u8], _>(index)
                    .map_err(super::sqlite::driver_error)?;
                format!("X'{}'", encode_hex(value))
            }
            _ => {
                return Err(AppErrorDto::new(
                    "database.unsupported_operation",
                    "SQLite 导出遇到不支持的原生值类型",
                ));
            }
        };
        values.push(literal);
    }
    Ok(values)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut output = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

async fn run_mysql_file_operation(
    inner: Arc<Inner>,
    connection: Arc<Connection>,
    path: PathBuf,
    operation: FileOperation,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    if inner.shutdown.is_cancelled()
        || cancellation.is_cancelled()
        || connection.cancellation.is_cancelled()
    {
        return Err(AppErrorDto::new(
            "database.cancelled",
            "数据库文件任务已取消",
        ));
    }
    let mut connections = connect_file_connections(&inner, &connection, &cancellation).await?;
    let identity = FileConnectionIdentity {
        id: connections.identity.id,
        server_uuid: connections.identity.server_uuid,
        lock_name: connections.identity.lock_name.clone(),
    };
    let result = {
        let work = async {
            match operation {
                FileOperation::Import { database } => {
                    run_script_file(
                        path,
                        database,
                        connections.no_backslash_escapes,
                        &mut connections.data,
                        cancellation.clone(),
                        reporter.clone(),
                    )
                    .await
                }
                FileOperation::Export { request } => {
                    run_export_file(
                        path,
                        request,
                        &mut connections.data,
                        cancellation.clone(),
                        reporter.clone(),
                    )
                    .await
                }
            }
        };
        tokio::pin!(work);
        tokio::select! {
            biased;
            _ = inner.shutdown.cancelled() => {
                cancellation.cancel();
                let termination = terminate_file_connection(&mut connections.control, &identity).await;
                let completed = work.await;
                termination?;
                let _ = completed;
                Err(AppErrorDto::new("database.cancelled", "数据库文件任务已取消"))
            }
            _ = connection.cancellation.cancelled() => {
                cancellation.cancel();
                let termination = terminate_file_connection(&mut connections.control, &identity).await;
                let completed = work.await;
                termination?;
                let _ = completed;
                Err(AppErrorDto::new("database.cancelled", "数据库文件任务已取消"))
            }
            _ = cancellation.cancelled() => {
                let termination = terminate_file_connection(&mut connections.control, &identity).await;
                let completed = work.await;
                termination?;
                let _ = completed;
                Err(AppErrorDto::new("database.cancelled", "数据库文件任务已取消"))
            }
            result = tokio::time::timeout(FILE_TASK_TIMEOUT, &mut work) => {
                match result {
                    Ok(result) => result,
                    Err(_) => {
                        cancellation.cancel();
                        let termination = terminate_file_connection(&mut connections.control, &identity).await;
                        let completed = work.await;
                        termination?;
                        let _ = completed;
                        Err(AppErrorDto::new("database.timeout", "SQL 文件任务超过 30 分钟上限"))
                    }
                }
            }
        }
    };
    if !cancellation.is_cancelled() {
        let _ = sqlx::query("SELECT RELEASE_LOCK(?)")
            .bind(&connections.identity.lock_name)
            .fetch_one(&mut connections.data)
            .await;
    }
    let data_close = connections.data.close().await.map_err(driver_error);
    let control_close = connections.control.close().await.map_err(driver_error);
    result?;
    data_close?;
    control_close?;
    Ok(())
}

async fn run_postgres_file_operation(
    inner: Arc<Inner>,
    connection: Arc<super::postgres::PostgresConnection>,
    _physical_slot: OwnedSemaphorePermit,
    path: PathBuf,
    operation: FileOperation,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    if inner.shutdown.is_cancelled()
        || cancellation.is_cancelled()
        || connection.cancellation.is_cancelled()
    {
        return Err(AppErrorDto::new(
            "database.cancelled",
            "PostgreSQL 文件任务已取消",
        ));
    }
    let database = match &operation {
        FileOperation::Import { database } => database,
        FileOperation::Export { request } => &request.database,
    };
    let mut options = connection
        .pool
        .connect_options()
        .as_ref()
        .clone()
        .database(database)
        .application_name("Aier file")
        .disable_statement_logging();
    options = options.statement_cache_capacity(0);
    let mut postgres = tokio::select! {
        biased;
        _ = inner.shutdown.cancelled() => return Err(AppErrorDto::new("database.cancelled", "PostgreSQL 文件任务已取消")),
        _ = connection.cancellation.cancelled() => return Err(AppErrorDto::new("database.cancelled", "PostgreSQL 连接已关闭")),
        _ = cancellation.cancelled() => return Err(AppErrorDto::new("database.cancelled", "PostgreSQL 文件任务已取消")),
        result = tokio::time::timeout(
            Duration::from_secs(60),
            PgConnection::connect_with(&options),
        ) => result
            .map_err(|_| AppErrorDto::new("database.timeout", "PostgreSQL 文件连接超过 60 秒上限").retryable())?
            .map_err(super::postgres::db_error)?,
    };
    let result = {
        let work = async {
            match operation {
                FileOperation::Import { .. } => {
                    run_postgres_script_file(
                        path,
                        &mut postgres,
                        cancellation.clone(),
                        reporter.clone(),
                    )
                    .await
                }
                FileOperation::Export { request } => {
                    run_postgres_export_file(
                        path,
                        request,
                        &mut postgres,
                        cancellation.clone(),
                        reporter.clone(),
                    )
                    .await
                }
            }
        };
        tokio::pin!(work);
        tokio::select! {
            biased;
            _ = inner.shutdown.cancelled() => None,
            _ = connection.cancellation.cancelled() => None,
            _ = cancellation.cancelled() => None,
            result = tokio::time::timeout(FILE_TASK_TIMEOUT, &mut work) => {
                Some(result.unwrap_or_else(|_| Err(AppErrorDto::new("database.timeout", "PostgreSQL 文件任务超过 30 分钟上限").retryable())))
            }
        }
    };
    if result.is_none() {
        cancellation.cancel();
    }
    let closed = tokio::time::timeout(Duration::from_secs(1), postgres.close()).await;
    match result {
        Some(result) => {
            result?;
            closed
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "PostgreSQL 文件连接释放超时").retryable()
                })?
                .map_err(super::postgres::db_error)?;
            Ok(())
        }
        None => {
            closed
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "PostgreSQL 文件连接释放超时").retryable()
                })?
                .map_err(super::postgres::db_error)?;
            Err(AppErrorDto::new(
                "database.cancelled",
                "PostgreSQL 文件任务已取消",
            ))
        }
    }
}

async fn run_postgres_script_file(
    path: PathBuf,
    connection: &mut PgConnection,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    let path_for_worker = path.clone();
    let preflight_cancel = cancellation.child_token();
    let preflight_progress = Arc::new(AtomicU64::new(0));
    let worker_progress = preflight_progress.clone();
    let worker_cancel = preflight_cancel.clone();
    let mut preflight = tokio::task::spawn_blocking(move || {
        let (file, _) = open_script(&path_for_worker)?;
        scan_sql_file(file, true, &worker_cancel, &worker_progress, |statement| {
            validate_postgres_file_statement(&statement)
        })
    });
    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    let mut cancellation_sent = false;
    let (file, size, count) = loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled(), if !cancellation_sent => {
                preflight_cancel.cancel();
                cancellation_sent = true;
            },
            _ = ticker.tick() => reporter.report(DatabaseFileTaskPhase::Validating, |progress| {
                progress.bytes_processed = preflight_progress.load(Ordering::Acquire);
            }, None, None, false),
            result = &mut preflight => break result
                .app_error("database.file_reader_failed", "PostgreSQL SQL 文件预检失败")??,
        }
    };
    if cancellation.is_cancelled() {
        return Err(AppErrorDto::new(
            "database.cancelled",
            "PostgreSQL SQL 文件预检已取消",
        ));
    }
    if count == 0 {
        return Err(AppErrorDto::new(
            "database.file_empty",
            "SQL 文件不包含可执行语句",
        ));
    }
    reporter.set_total_bytes(size);
    reporter.report(
        DatabaseFileTaskPhase::Validating,
        |progress| {
            progress.bytes_processed = size;
            progress.total_bytes = Some(size);
            progress.statements_total = Some(count);
        },
        None,
        None,
        false,
    );
    let progress = Arc::new(AtomicU64::new(0));
    let reader_cancel = cancellation.child_token();
    let worker_cancel = reader_cancel.clone();
    let scan_progress = progress.clone();
    let worker_progress = progress.clone();
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    let reader = tokio::task::spawn_blocking(move || {
        scan_sql_file(file, true, &worker_cancel, &worker_progress, |statement| {
            validate_postgres_file_statement(&statement)?;
            sender.blocking_send(statement).map_err(|_| {
                AppErrorDto::new("database.cancelled", "PostgreSQL SQL 文件读取已停止")
            })
        })
    });
    let mut completed = 0_u32;
    let mut cancelled = false;
    loop {
        let statement = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                reader_cancel.cancel();
                cancelled = true;
                None
            }
            statement = receiver.recv() => statement,
        };
        let Some(statement) = statement else {
            break;
        };
        if cancellation.is_cancelled() {
            reader_cancel.cancel();
            cancelled = true;
            break;
        }
        let line = statement.line;
        if let Err(error) = sqlx::raw_sql(sqlx::AssertSqlSafe(statement.sql))
            .execute(&mut *connection)
            .await
            .map_err(super::postgres::db_error)
        {
            reader_cancel.cancel();
            let _ = reader.await;
            reporter.report(
                DatabaseFileTaskPhase::Executing,
                |progress| {
                    progress.failed_line = Some(line);
                    progress.statements_completed = completed;
                    progress.statements_total = Some(count);
                    progress.bytes_processed =
                        size.saturating_add(scan_progress.load(Ordering::Acquire));
                    progress.total_bytes = Some(size.saturating_mul(2));
                    progress.partial = completed > 0;
                },
                None,
                Some(error.clone()),
                false,
            );
            return Err(error);
        }
        completed = completed.saturating_add(1);
        reporter.report(
            DatabaseFileTaskPhase::Executing,
            |progress| {
                progress.statements_completed = completed;
                progress.statements_total = Some(count);
                progress.bytes_processed =
                    size.saturating_add(scan_progress.load(Ordering::Acquire));
                progress.total_bytes = Some(size.saturating_mul(2));
                progress.partial = completed > 0;
            },
            None,
            None,
            false,
        );
    }
    let second_scan = reader
        .await
        .app_error("database.file_reader_failed", "PostgreSQL SQL 文件读取失败")??;
    if cancelled || cancellation.is_cancelled() {
        return Err(AppErrorDto::new(
            "database.cancelled",
            "PostgreSQL SQL 文件操作已取消",
        ));
    }
    if completed != count || second_scan.2 != count {
        return Err(AppErrorDto::new(
            "database.file_read_failed",
            "PostgreSQL SQL 文件读取未完整结束",
        ));
    }
    Ok(())
}

fn validate_postgres_file_statement(statement: &SqlStatement) -> AppResult<()> {
    let words = super::sql_script::keywords(&statement.sql, 8);
    if words
        .first()
        .is_some_and(|word| matches!(word.as_str(), "COPY" | "DO" | "USE" | "DELIMITER"))
        || words.first().is_some_and(|word| word == "CREATE")
            && words
                .iter()
                .any(|word| matches!(word.as_str(), "FUNCTION" | "PROCEDURE" | "EXTENSION"))
        || statement
            .sql
            .lines()
            .any(|line| line.trim_start().starts_with('\\'))
    {
        return Err(unsupported_file(
            "PostgreSQL 文件仅支持普通 SQL；COPY、DO/存储程序、扩展、USE 与 psql 指令不支持",
        ));
    }
    Ok(())
}

async fn run_postgres_export_file(
    path: PathBuf,
    request: StartDatabaseExportRequest,
    connection: &mut PgConnection,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    validate_export_request(&request)?;
    let schema = request
        .schema
        .as_deref()
        .ok_or_else(|| AppErrorDto::new("database.invalid_input", "请选择 PostgreSQL Schema"))?;
    let schema_identifier = super::postgres_schema::quote(schema)?;
    let table_sql = if request.table.is_some() {
        "SELECT table_name FROM information_schema.tables WHERE table_catalog=$1 AND table_schema=$2 AND table_name=$3 AND table_type='BASE TABLE' ORDER BY table_name LIMIT 1"
    } else {
        "SELECT table_name FROM information_schema.tables WHERE table_catalog=$1 AND table_schema=$2 AND table_type='BASE TABLE' ORDER BY table_name LIMIT 2001"
    };
    sqlx::raw_sql("BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *connection)
        .await
        .map_err(super::postgres::db_error)?;
    let result = async {
        let mut query = sqlx::query_scalar::<_, String>(table_sql)
            .bind(&request.database)
            .bind(schema);
        if let Some(table) = &request.table {
            query = query.bind(table);
        }
        let tables = query
            .fetch_all(&mut *connection)
            .await
            .map_err(super::postgres::db_error)?;
        if tables.is_empty() && request.table.is_some() {
            return Err(AppErrorDto::new("database.not_found", "目标 PostgreSQL 表不存在或不可见"));
        }
        if tables.len() > MAX_FILE_TABLES {
            return Err(AppErrorDto::new("database.limit_exceeded", "Schema 表数量超过 2000 项导出上限"));
        }
        if tables.is_empty() {
            return Err(AppErrorDto::new("database.not_found", "所选 Schema 中没有可导出的表"));
        }
        let mut definitions = Vec::with_capacity(tables.len());
        for table in &tables {
            let definition = super::postgres_schema::load(connection, &request.database, schema, table).await?;
            if request.include_structure {
                let create = super::postgres_schema::export_sql(
                    connection,
                    &request.database,
                    schema,
                    table,
                )
                .await?;
                definitions.push((
                    table.clone(),
                    definition.design,
                    create,
                ));
            } else {
                definitions.push((table.clone(), definition.design, Vec::new()));
            }
        }
        let (temporary, file) = create_export_file(path.clone(), reporter.id.clone()).await?;
        let mut writer = BufWriter::with_capacity(FILE_BUFFER_BYTES, file);
        let mut output_bytes = 0_u64;
        let export = async {
            write_export_bytes(
                &mut writer,
                format!("-- Aier PostgreSQL export (UTF-8)\nCREATE SCHEMA IF NOT EXISTS {schema_identifier};\n").as_bytes(),
                &mut output_bytes,
                &cancellation,
                &reporter,
            )
            .await?;
            if request.include_structure {
                for (_, _, statements) in &definitions {
                    for statement in statements {
                        write_export_bytes(
                            &mut writer,
                            format!("\n{statement};\n").as_bytes(),
                            &mut output_bytes,
                            &cancellation,
                            &reporter,
                        )
                        .await?;
                    }
                }
            }
            if request.include_data {
                let total = definitions.len().min(u32::MAX as usize) as u32;
                let mut completed = 0_u32;
                for (table, design, _) in &definitions {
                    export_postgres_table_data(
                        connection,
                        PostgresTableDataExport {
                            schema,
                            table,
                            design,
                            writer: &mut writer,
                            output_bytes: &mut output_bytes,
                            cancellation: &cancellation,
                            reporter: &reporter,
                        },
                    )
                    .await?;
                    for statement in super::postgres_schema::export_sequence_sql(
                        schema, table, design,
                    )? {
                        write_export_bytes(
                            &mut writer,
                            format!("\n{statement};\n").as_bytes(),
                            &mut output_bytes,
                            &cancellation,
                            &reporter,
                        )
                        .await?;
                    }
                    completed = completed.saturating_add(1);
                    reporter.report(
                        DatabaseFileTaskPhase::Exporting,
                        |progress| {
                            progress.statements_completed = completed;
                            progress.statements_total = Some(total);
                        },
                        None,
                        None,
                        false,
                    );
                }
            }
            writer.flush().await.map_err(|_| AppErrorDto::new("database.file_write_failed", "无法完成 PostgreSQL 导出文件写入"))?;
            writer.get_ref().sync_all().await.map_err(|_| AppErrorDto::new("database.file_write_failed", "无法同步 PostgreSQL 导出文件"))?;
            Ok::<(), AppErrorDto>(())
        }
        .await;
        drop(writer);
        match export {
            Ok(()) => {
                sqlx::raw_sql("COMMIT")
                    .execute(&mut *connection)
                    .await
                    .map_err(super::postgres::db_error)?;
                if cancellation.is_cancelled() {
                    cleanup_export_file(temporary).await;
                    return Err(AppErrorDto::new("database.cancelled", "PostgreSQL 导出已取消"));
                }
                if let Err(error) = replace_export_file(path, temporary.clone(), reporter.id.clone()).await {
                    cleanup_export_file(temporary).await;
                    return Err(error);
                }
                Ok(())
            }
            Err(error) => {
                let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *connection).await;
                cleanup_export_file(temporary).await;
                Err(error)
            }
        }
    }
    .await;
    if result.is_err() {
        let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *connection).await;
    }
    result
}

struct PostgresTableDataExport<'a> {
    schema: &'a str,
    table: &'a str,
    design: &'a super::table_domain::DatabaseTableDesign,
    writer: &'a mut BufWriter<AsyncFile>,
    output_bytes: &'a mut u64,
    cancellation: &'a CancellationToken,
    reporter: &'a Reporter,
}

async fn export_postgres_table_data(
    connection: &mut PgConnection,
    export: PostgresTableDataExport<'_>,
) -> AppResult<()> {
    let PostgresTableDataExport {
        schema,
        table,
        design,
        writer,
        output_bytes,
        cancellation,
        reporter,
    } = export;
    let qualified = format!(
        "{}.{}",
        super::postgres_schema::quote(schema)?,
        super::postgres_schema::quote(table)?
    );
    let columns = design
        .columns
        .iter()
        .map(|column| super::postgres_schema::quote(&column.name))
        .collect::<AppResult<Vec<_>>>()?;
    let expressions = design
        .columns
        .iter()
        .zip(&columns)
        .map(|(column, quoted)| {
            let cast = super::postgres_schema::type_sql(column)?;
            Ok(format!(
                "CASE WHEN {quoted} IS NULL THEN 'N' WHEN octet_length({quoted}::text)>{FILE_CELL_BYTES} THEN 'L' ELSE 'V'||pg_catalog.quote_nullable({quoted}::text) END"
            ))
            .map(|expression: String| (expression, cast))
        })
        .collect::<AppResult<Vec<_>>>()?;
    let projection = expressions
        .iter()
        .map(|(expression, _)| expression.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!("SELECT {projection} FROM {qualified}");
    let mut rows = sqlx::query(sqlx::AssertSqlSafe(sql)).fetch(&mut *connection);
    let target_columns = columns.join(",");
    let identity = design.columns.iter().any(|column| column.auto_increment);
    let mut row_count = reporter.progress.lock().rows_exported;
    while let Some(row) = rows.try_next().await.map_err(super::postgres::db_error)? {
        if cancellation.is_cancelled() {
            return Err(AppErrorDto::new(
                "database.cancelled",
                "PostgreSQL 导出已取消",
            ));
        }
        let mut values = Vec::with_capacity(expressions.len());
        for (index, (_, cast)) in expressions.iter().enumerate() {
            let value: String = row.try_get(index).map_err(super::postgres::db_error)?;
            match value.as_bytes().first() {
                Some(b'N') if value == "N" => values.push(format!("NULL::{cast}")),
                Some(b'L') if value == "L" => {
                    return Err(AppErrorDto::new(
                        "database.result_too_large",
                        "PostgreSQL 单元格文本超过 256 KiB 导出上限",
                    ));
                }
                Some(b'V') => values.push(format!("{}::{cast}", &value[1..])),
                _ => {
                    return Err(AppErrorDto::new(
                        "database.query_failed",
                        "PostgreSQL 导出值编码无效",
                    ));
                }
            }
        }
        let overriding = if identity {
            " OVERRIDING SYSTEM VALUE"
        } else {
            ""
        };
        let statement = format!(
            "INSERT INTO {qualified} ({target_columns}){overriding} VALUES ({});\n",
            values.join(",")
        );
        if statement.len() > MAX_EXPORT_ROW_SQL_BYTES {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "PostgreSQL 单行 SQL 超过 1 MiB 导出上限",
            ));
        }
        write_export_bytes(
            writer,
            statement.as_bytes(),
            output_bytes,
            cancellation,
            reporter,
        )
        .await?;
        row_count = row_count.saturating_add(1);
        reporter.report(
            DatabaseFileTaskPhase::Exporting,
            |progress| progress.rows_exported = row_count,
            None,
            None,
            false,
        );
    }
    Ok(())
}

async fn run_script_file(
    path: PathBuf,
    database: String,
    no_backslash_escapes: bool,
    connection: &mut MySqlConnection,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    let path_for_worker = path.clone();
    let preflight_cancel = cancellation.child_token();
    let preflight_progress = Arc::new(AtomicU64::new(0));
    let worker_progress = preflight_progress.clone();
    let worker_cancel = preflight_cancel.clone();
    let mut preflight = tokio::task::spawn_blocking(move || {
        let (file, _) = open_script(&path_for_worker)?;
        scan_sql_file(
            file,
            no_backslash_escapes,
            &worker_cancel,
            &worker_progress,
            |_| Ok(()),
        )
    });
    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    let mut cancellation_sent = false;
    let (file, size, count) = loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled(), if !cancellation_sent => {
                preflight_cancel.cancel();
                cancellation_sent = true;
            },
            _ = ticker.tick() => reporter.report(DatabaseFileTaskPhase::Validating, |progress| {
                progress.bytes_processed = preflight_progress.load(Ordering::Acquire);
            }, None, None, false),
            result = &mut preflight => break result
                .app_error("database.file_reader_failed", "SQL 文件预检任务失败")??,
        }
    };
    if cancellation.is_cancelled() {
        return Err(AppErrorDto::new("database.cancelled", "SQL 文件预检已取消"));
    }
    if count == 0 {
        return Err(AppErrorDto::new(
            "database.file_empty",
            "SQL 文件不包含可执行语句",
        ));
    }
    reporter.set_total_bytes(size);
    reporter.report(
        DatabaseFileTaskPhase::Validating,
        |progress| {
            progress.bytes_processed = size;
            progress.total_bytes = Some(size);
            progress.statements_total = Some(count);
        },
        None,
        None,
        false,
    );
    let progress = Arc::new(AtomicU64::new(0));
    execute_script(
        file,
        ScriptExecution {
            input_size: size,
            statement_count: count,
            database,
            no_backslash_escapes,
            cancellation,
            reporter,
            progress_bytes: progress,
        },
        connection,
    )
    .await
}

#[derive(Clone)]
struct ExportTable {
    name: String,
    engine: String,
}

struct ExportColumn {
    name: String,
    data_type: String,
    character_set: Option<String>,
    generated: bool,
}

enum ExportValueKind {
    Text(String),
    Binary,
    Utf8,
    Json,
}

fn export_value_kind(column: &ExportColumn) -> AppResult<ExportValueKind> {
    match column.data_type.as_str() {
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set" => {
            let charset = column
                .character_set
                .as_deref()
                .ok_or_else(|| unsupported_file("无法读取文本字段字符集"))?;
            if !charset
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            {
                return Err(unsupported_file("服务器返回了无法安全引用的字符集名称"));
            }
            if charset.eq_ignore_ascii_case("binary") {
                Ok(ExportValueKind::Binary)
            } else {
                Ok(ExportValueKind::Text(charset.to_owned()))
            }
        }
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "bit" => {
            Ok(ExportValueKind::Binary)
        }
        "json" => Ok(ExportValueKind::Json),
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "decimal"
        | "numeric" | "float" | "double" | "year" | "date" | "datetime" | "timestamp" | "time" => {
            Ok(ExportValueKind::Utf8)
        }
        _ => Err(unsupported_file(
            "表含有当前无法保证保真的空间或扩展类型，已停止导出",
        )),
    }
}

fn validate_export_request(request: &StartDatabaseExportRequest) -> AppResult<()> {
    validate_database_name(&request.database)?;
    if !request.include_structure && !request.include_data {
        return Err(AppErrorDto::new(
            "database.invalid_input",
            "至少选择导出结构或数据",
        ));
    }
    if let Some(table) = &request.table {
        validate_database_name(table)?;
    }
    Ok(())
}

fn dialog_unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "database.file_dialog_unavailable",
        "当前环境不支持数据库文件选择窗口",
    )
}

fn stale_file_task() -> AppErrorDto {
    AppErrorDto::new("database.not_found", "数据库文件任务已结束或不存在")
}

fn unsupported_file(message: &str) -> AppErrorDto {
    AppErrorDto::new("database.unsupported_operation", message)
}

async fn list_export_tables(
    connection: &mut MySqlConnection,
    database: &str,
    selected_table: Option<&str>,
) -> AppResult<Vec<ExportTable>> {
    let sql = if selected_table.is_some() {
        "SELECT TABLE_NAME,ENGINE FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? AND TABLE_TYPE='BASE TABLE' LIMIT 1"
    } else {
        "SELECT TABLE_NAME,ENGINE FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND TABLE_TYPE='BASE TABLE' ORDER BY BINARY TABLE_NAME LIMIT 2001"
    };
    let mut query = sqlx::query(sql).bind(database);
    if let Some(table) = selected_table {
        query = query.bind(table);
    }
    let rows = query
        .fetch_all(&mut *connection)
        .await
        .map_err(driver_error)?;
    if rows.is_empty() && selected_table.is_some() {
        return Err(AppErrorDto::new(
            "database.not_found",
            "目标数据表不存在或不可见",
        ));
    }
    if rows.len() > MAX_FILE_TABLES {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "数据库表数量超过 2000 项导出上限",
        ));
    }
    rows.into_iter()
        .map(|row| {
            Ok(ExportTable {
                name: row.try_get("TABLE_NAME").map_err(driver_error)?,
                engine: row
                    .try_get::<Option<String>, _>("ENGINE")
                    .map_err(driver_error)?
                    .unwrap_or_default(),
            })
        })
        .collect()
}

async fn show_create_table(
    connection: &mut MySqlConnection,
    database: &str,
    table: &str,
) -> AppResult<String> {
    let database = quote_mysql_identifier(database)?;
    let table = quote_mysql_identifier(table)?;
    let sql = format!("SHOW CREATE TABLE {database}.{table}");
    let row = sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .fetch_one(&mut *connection)
        .await
        .map_err(driver_error)?;
    let definition: String = row.try_get(1).map_err(driver_error)?;
    if definition.len() > 1024 * 1024 {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "单张表结构定义超过 1 MiB 导出上限",
        ));
    }
    Ok(definition)
}

async fn read_export_columns(
    connection: &mut MySqlConnection,
    database: &str,
    table: &str,
) -> AppResult<Vec<ExportColumn>> {
    let rows = sqlx::query("SELECT COLUMN_NAME,LOWER(DATA_TYPE) DATA_TYPE,CHARACTER_SET_NAME,EXTRA FROM information_schema.COLUMNS WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? ORDER BY ORDINAL_POSITION LIMIT 257")
        .bind(database)
        .bind(table)
        .fetch_all(&mut *connection)
        .await
        .map_err(driver_error)?;
    if rows.is_empty() || rows.len() > 256 {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "表字段数量超过 256 项导出上限",
        ));
    }
    rows.into_iter()
        .map(|row| {
            let column = ExportColumn {
                name: row.try_get("COLUMN_NAME").map_err(driver_error)?,
                data_type: row.try_get("DATA_TYPE").map_err(driver_error)?,
                character_set: row.try_get("CHARACTER_SET_NAME").map_err(driver_error)?,
                generated: row
                    .try_get::<String, _>("EXTRA")
                    .map_err(driver_error)?
                    .to_ascii_lowercase()
                    .contains("generated"),
            };
            let _ = export_value_kind(&column)?;
            Ok(column)
        })
        .collect()
}

async fn create_export_file(path: PathBuf, task_id: String) -> AppResult<(PathBuf, AsyncFile)> {
    let created = tokio::task::spawn_blocking(move || {
        validate_export_target(&path)?;
        let parent = path.parent().ok_or_else(invalid_path)?;
        let temporary = parent.join(format!(".database-export-{task_id}.tmp"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| AppErrorDto::new("database.file_write_failed", "无法创建导出临时文件"))?;
        Ok::<_, AppErrorDto>((temporary, file))
    })
    .await
    .app_error("database.file_worker_failed", "无法启动导出文件任务")??;
    Ok((created.0, AsyncFile::from_std(created.1)))
}

async fn cleanup_export_file(temporary: PathBuf) {
    let _ = tokio::task::spawn_blocking(move || {
        if temporary.exists() {
            std::fs::remove_file(temporary).map_err(|_| {
                AppErrorDto::new("database.file_cleanup_failed", "无法清理导出临时文件")
            })?;
        }
        Ok::<_, AppErrorDto>(())
    })
    .await;
}

async fn replace_export_file(
    target: PathBuf,
    temporary: PathBuf,
    task_id: String,
) -> AppResult<()> {
    tokio::task::spawn_blocking(move || {
        validate_export_target(&target)?;
        let parent = target.parent().ok_or_else(invalid_path)?;
        let backup = parent.join(format!(".database-export-{task_id}.bak"));
        let target_exists = std::fs::symlink_metadata(&target).is_ok();
        if target_exists {
            std::fs::rename(&target, &backup).map_err(|_| {
                AppErrorDto::new("database.file_replace_failed", "无法暂存已有导出目标")
            })?;
        }
        if std::fs::rename(&temporary, &target).is_err() {
            if target_exists {
                let _ = std::fs::rename(&backup, &target);
            }
            return Err(AppErrorDto::new(
                "database.file_replace_failed",
                "导出文件替换失败，已尝试恢复原文件",
            ));
        }
        if target_exists {
            std::fs::remove_file(&backup).map_err(|_| {
                AppErrorDto::new(
                    "database.file_cleanup_failed",
                    "导出成功但旧文件备份清理失败",
                )
            })?;
        }
        if let Ok(directory) = File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })
    .await
    .app_error("database.file_worker_failed", "导出文件替换任务失败")?
}

async fn write_export_bytes(
    writer: &mut BufWriter<AsyncFile>,
    bytes: &[u8],
    output_bytes: &mut u64,
    cancellation: &CancellationToken,
    reporter: &Reporter,
) -> AppResult<()> {
    if cancellation.is_cancelled() {
        return Err(AppErrorDto::new("database.cancelled", "数据库导出已取消"));
    }
    let total = output_bytes.saturating_add(bytes.len() as u64);
    if total > MAX_FILE_OUTPUT_BYTES {
        return Err(AppErrorDto::new(
            "database.limit_exceeded",
            "导出文件超过 2 GiB 上限",
        ));
    }
    writer
        .write_all(bytes)
        .await
        .map_err(|_| AppErrorDto::new("database.file_write_failed", "无法写入导出临时文件"))?;
    *output_bytes = total;
    reporter.report(
        DatabaseFileTaskPhase::Exporting,
        |progress| {
            progress.bytes_processed = total;
            progress.total_bytes = None;
        },
        None,
        None,
        false,
    );
    Ok(())
}

async fn run_export_file(
    path: PathBuf,
    request: StartDatabaseExportRequest,
    connection: &mut MySqlConnection,
    cancellation: CancellationToken,
    reporter: Arc<Reporter>,
) -> AppResult<()> {
    validate_export_request(&request)?;
    let tables =
        list_export_tables(connection, &request.database, request.table.as_deref()).await?;
    if request.include_data
        && tables
            .iter()
            .any(|table| !table.engine.eq_ignore_ascii_case("InnoDB"))
    {
        return Err(unsupported_file(
            "為提供單一一致性快照，資料導出僅支持全部使用 InnoDB 的目標表",
        ));
    }
    let mut schema_hashes = HashMap::with_capacity(tables.len());
    let mut schema_bytes = 0_u64;
    for table in &tables {
        let create = show_create_table(connection, &request.database, &table.name).await?;
        schema_bytes = schema_bytes.saturating_add(create.len() as u64);
        if schema_bytes > 64 * 1024 * 1024 {
            return Err(AppErrorDto::new(
                "database.limit_exceeded",
                "数据库结构元数据超过 64 MiB 预检上限",
            ));
        }
        schema_hashes.insert(
            table.name.clone(),
            <[u8; 32]>::from(Sha256::digest(create.as_bytes())),
        );
        if request.include_data {
            let columns = read_export_columns(connection, &request.database, &table.name).await?;
            if columns.is_empty() {
                return Err(unsupported_file("无法读取数据表字段"));
            }
        }
    }
    if request.include_data {
        sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *connection)
            .await
            .map_err(driver_error)?;
        sqlx::raw_sql("START TRANSACTION WITH CONSISTENT SNAPSHOT")
            .execute(&mut *connection)
            .await
            .map_err(driver_error)?;
    }
    let task_id = reporter.id.clone();
    let (temporary, file) = create_export_file(path.clone(), task_id.clone()).await?;
    let mut writer = BufWriter::with_capacity(FILE_BUFFER_BYTES, file);
    let mut output_bytes = 0_u64;
    let export = async {
        write_export_bytes(
            &mut writer,
            b"-- Aier SQL export (UTF-8)\nSET FOREIGN_KEY_CHECKS=0;\n",
            &mut output_bytes,
            &cancellation,
            &reporter,
        )
        .await?;
        if request.include_data {
            sqlx::raw_sql("SET time_zone = '+00:00'")
                .execute(&mut *connection)
                .await
                .map_err(driver_error)?;
            write_export_bytes(
                &mut writer,
                b"SET time_zone = '+00:00';\n",
                &mut output_bytes,
                &cancellation,
                &reporter,
            )
            .await?;
        }
        for table in &tables {
            if cancellation.is_cancelled() {
                return Err(AppErrorDto::new("database.cancelled", "数据库导出已取消"));
            }
            if request.include_structure {
                let create = show_create_table(connection, &request.database, &table.name).await?;
                write_export_bytes(
                    &mut writer,
                    format!("\n{create};\n").as_bytes(),
                    &mut output_bytes,
                    &cancellation,
                    &reporter,
                )
                .await?;
            }
            if request.include_data {
                let columns =
                    read_export_columns(connection, &request.database, &table.name).await?;
                let mut output = ExportOutput {
                    writer: &mut writer,
                    bytes: &mut output_bytes,
                    cancellation: &cancellation,
                    reporter: &reporter,
                };
                export_table_data(connection, &request.database, table, &columns, &mut output)
                    .await?;
            }
            let create = show_create_table(connection, &request.database, &table.name).await?;
            let actual: [u8; 32] = Sha256::digest(create.as_bytes()).into();
            if schema_hashes.get(&table.name) != Some(&actual) {
                return Err(AppErrorDto::new(
                    "database.schema_changed",
                    "导出期间表结构发生变化，临时文件不会覆盖目标",
                ));
            }
        }
        write_export_bytes(
            &mut writer,
            b"\nSET FOREIGN_KEY_CHECKS=1;\n",
            &mut output_bytes,
            &cancellation,
            &reporter,
        )
        .await?;
        if request.include_data {
            sqlx::raw_sql("COMMIT")
                .execute(&mut *connection)
                .await
                .map_err(driver_error)?;
        }
        writer
            .flush()
            .await
            .map_err(|_| AppErrorDto::new("database.file_write_failed", "无法完成导出文件写入"))?;
        writer
            .get_ref()
            .sync_all()
            .await
            .map_err(|_| AppErrorDto::new("database.file_write_failed", "无法同步导出文件"))?;
        Ok(())
    }
    .await;
    drop(writer);
    if let Err(error) = export {
        if connection.in_transaction() {
            let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *connection).await;
        }
        cleanup_export_file(temporary).await;
        return Err(error);
    }
    if cancellation.is_cancelled() {
        cleanup_export_file(temporary).await;
        return Err(AppErrorDto::new("database.cancelled", "数据库导出已取消"));
    }
    if let Err(error) = replace_export_file(path, temporary.clone(), task_id).await {
        cleanup_export_file(temporary).await;
        return Err(error);
    }
    Ok(())
}

struct ExportOutput<'a> {
    writer: &'a mut BufWriter<AsyncFile>,
    bytes: &'a mut u64,
    cancellation: &'a CancellationToken,
    reporter: &'a Reporter,
}

impl ExportOutput<'_> {
    async fn write(&mut self, bytes: &[u8]) -> AppResult<()> {
        write_export_bytes(
            self.writer,
            bytes,
            self.bytes,
            self.cancellation,
            self.reporter,
        )
        .await
    }
}

async fn export_table_data(
    connection: &mut MySqlConnection,
    database: &str,
    table: &ExportTable,
    columns: &[ExportColumn],
    output: &mut ExportOutput<'_>,
) -> AppResult<()> {
    let table_identifier = quote_mysql_identifier(&table.name)?;
    let database_identifier = quote_mysql_identifier(database)?;
    let included: Vec<_> = columns.iter().filter(|column| !column.generated).collect();
    let target_columns = if included.is_empty() {
        String::new()
    } else {
        format!(
            " ({})",
            included
                .iter()
                .map(|column| quote_mysql_identifier(&column.name))
                .collect::<AppResult<Vec<_>>>()?
                .join(", ")
        )
    };
    let prefix =
        format!("INSERT INTO {database_identifier}.{table_identifier}{target_columns} VALUES ");
    let expressions = if included.is_empty() {
        "1 AS `toolbox_row`".to_owned()
    } else {
        included
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let identifier = quote_mysql_identifier(&column.name)?;
                let value = match export_value_kind(column)? {
                    ExportValueKind::Text(_) | ExportValueKind::Binary => {
                        format!("HEX({identifier})")
                    }
                    ExportValueKind::Utf8 | ExportValueKind::Json => {
                        format!("HEX(CAST({identifier} AS CHAR CHARACTER SET utf8mb4))")
                    }
                };
                Ok(format!(
                    "IF({identifier} IS NULL,NULL,{value}) AS `c{index}`"
                ))
            })
            .collect::<AppResult<Vec<_>>>()?
            .join(", ")
    };
    let sql = format!("SELECT {expressions} FROM {database_identifier}.{table_identifier}");
    let mut rows = sqlx::query(sqlx::AssertSqlSafe(sql)).fetch(&mut *connection);
    let mut batch = String::new();
    let mut row_count = output.reporter.progress.lock().rows_exported;
    while let Some(row) = rows.try_next().await.map_err(super::query::query_error)? {
        if output.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("database.cancelled", "数据库导出已取消"));
        }
        let mut values = Vec::with_capacity(included.len());
        let mut source_bytes = 0usize;
        for (index, column) in included.iter().enumerate() {
            let hex: Option<String> = row.try_get(index).map_err(driver_error)?;
            let Some(hex) = hex else {
                values.push("NULL".to_owned());
                continue;
            };
            if hex.len() % 2 != 0
                || hex.len() > FILE_CELL_BYTES.saturating_mul(2)
                || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "单元格超过 256 KiB 或服务器返回的 HEX 编码无效",
                ));
            }
            source_bytes = source_bytes.saturating_add(hex.len() / 2);
            if source_bytes > MAX_EXPORT_ROW_SQL_BYTES {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "单行数据超过导出资源预算",
                ));
            }
            let expression = match export_value_kind(column)? {
                ExportValueKind::Text(charset) => format!("CONVERT(X'{hex}' USING {charset})"),
                ExportValueKind::Binary => format!("X'{hex}'"),
                ExportValueKind::Utf8 => format!("CONVERT(X'{hex}' USING utf8mb4)"),
                ExportValueKind::Json => format!("CAST(CONVERT(X'{hex}' USING utf8mb4) AS JSON)"),
            };
            values.push(expression);
        }
        let tuple = format!("({})", values.join(", "));
        if prefix.len().saturating_add(tuple.len()) > MAX_EXPORT_ROW_SQL_BYTES {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "单行 SQL 导出内容超过 1 MiB",
            ));
        }
        if !batch.is_empty()
            && prefix
                .len()
                .saturating_add(batch.len())
                .saturating_add(tuple.len())
                .saturating_add(2)
                > FILE_BUFFER_BYTES
        {
            let statement = format!("{prefix}{batch};\n");
            output.write(statement.as_bytes()).await?;
            batch.clear();
        }
        if !batch.is_empty() {
            batch.push_str(",\n");
        }
        batch.push_str(&tuple);
        if prefix.len().saturating_add(batch.len()) > MAX_EXPORT_ROW_SQL_BYTES {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "单条 INSERT 超过 1 MiB 导出上限",
            ));
        }
        row_count = row_count.saturating_add(1);
        output.reporter.report(
            DatabaseFileTaskPhase::Exporting,
            |progress| {
                progress.rows_exported = row_count;
            },
            None,
            None,
            false,
        );
    }
    if !batch.is_empty() {
        let statement = format!("{prefix}{batch};\n");
        output.write(statement.as_bytes()).await?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "file_transfer_tests.rs"]
mod tests;
