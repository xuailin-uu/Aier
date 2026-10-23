use super::domain::{
    DatabaseConnectionConfig, DatabaseEngine, DatabaseObject, DatabaseObjectKind,
    DatabaseObjectPage, LoadDatabaseObjectsRequest, PickSqliteFileRequest, SqliteFileSelection,
    invalid, validate_id,
};
use crate::error::{AppErrorDto, AppResult};
use parking_lot::{Mutex, RwLock};
use sqlx::{
    ConnectOptions, Row, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

const FILE_AUTHORIZATION_TTL: Duration = Duration::from_secs(5 * 60);

pub(super) struct SqliteConnection {
    pub(super) owner: String,
    pub(super) file_name: String,
    pub(super) read_only: bool,
    pub(super) path: PathBuf,
    pub(super) pool: SqlitePool,
    pub(super) cancellation: CancellationToken,
    pub(super) finished: CancellationToken,
    pub(super) _logical: OwnedSemaphorePermit,
    pub(super) _physical: OwnedSemaphorePermit,
}

struct FileAuthorization {
    owner: String,
    path: PathBuf,
    expires: Instant,
}

pub(super) struct SqliteRuntime {
    pub(super) connections: RwLock<HashMap<String, Arc<SqliteConnection>>>,
    authorizations: Mutex<HashMap<String, FileAuthorization>>,
    protected_database: RwLock<Option<PathBuf>>,
    picker: Arc<Semaphore>,
    #[cfg(feature = "desktop")]
    dialog_app: Mutex<Option<tauri::AppHandle>>,
}

impl Default for SqliteRuntime {
    fn default() -> Self {
        Self {
            connections: RwLock::new(HashMap::new()),
            authorizations: Mutex::new(HashMap::new()),
            protected_database: RwLock::new(None),
            picker: Arc::new(Semaphore::new(1)),
            #[cfg(feature = "desktop")]
            dialog_app: Mutex::new(None),
        }
    }
}

impl SqliteRuntime {
    #[cfg(feature = "desktop")]
    pub(super) fn set_app_handle(&self, app: tauri::AppHandle) {
        use tauri::Manager;
        *self.protected_database.write() = app
            .path()
            .app_data_dir()
            .ok()
            .map(|directory| directory.join("tools-desktop.sqlite3"));
        *self.dialog_app.lock() = Some(app);
    }

    pub(super) fn authorized_path(&self, owner: &str, token: &str) -> AppResult<Option<PathBuf>> {
        let mut authorizations = self.authorizations.lock();
        authorizations.retain(|_, authorization| authorization.expires > Instant::now());
        let Some(authorization) = authorizations.get(token) else {
            return Ok(None);
        };
        if authorization.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "SQLite 文件选择属于其他窗口",
            ));
        }
        self.validate_path(&authorization.path, false)?;
        Ok(Some(authorization.path.clone()))
    }

    pub(super) fn authorize_path(
        &self,
        owner: &str,
        path: PathBuf,
    ) -> AppResult<SqliteFileSelection> {
        let path = self.validate_path(&path, false)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("sqliteFileName", "SQLite 文件名无法编码"))?
            .to_owned();
        let file_path = path.to_string_lossy().into_owned();
        let token = uuid::Uuid::new_v4().to_string();
        let mut authorizations = self.authorizations.lock();
        authorizations.retain(|_, authorization| authorization.expires > Instant::now());
        if authorizations.len() >= 16 {
            return Err(AppErrorDto::new(
                "database.limit_exceeded",
                "未使用的 SQLite 文件选择已达到 16 项上限，请先保存或重新选择",
            ));
        }
        authorizations.insert(
            token.clone(),
            FileAuthorization {
                owner: owner.into(),
                path,
                expires: Instant::now() + FILE_AUTHORIZATION_TTL,
            },
        );
        Ok(SqliteFileSelection {
            token,
            file_name,
            file_path,
        })
    }

    pub(super) fn consume_authorization(&self, token: &str) {
        self.authorizations.lock().remove(token);
    }

    fn validate_path(&self, path: &Path, allow_missing: bool) -> AppResult<PathBuf> {
        if !path.is_absolute() {
            return Err(invalid("sqliteFileToken", "SQLite 文件选择不是绝对路径"));
        }
        let normalized = match std::fs::symlink_metadata(path) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink()
                    || is_reparse_point(&metadata)
                    || !metadata.is_file()
                {
                    return Err(invalid(
                        "sqliteFileToken",
                        "SQLite 目标必须是普通文件，不能是目录或重解析点",
                    ));
                }
                path.canonicalize()
                    .map_err(|_| invalid("sqliteFileToken", "无法解析 SQLite 文件路径"))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && allow_missing => {
                let parent = path
                    .parent()
                    .ok_or_else(|| invalid("sqliteFileToken", "SQLite 文件目录无效"))?
                    .canonicalize()
                    .map_err(|_| invalid("sqliteFileToken", "SQLite 文件所在目录不存在"))?;
                parent.join(
                    path.file_name()
                        .ok_or_else(|| invalid("sqliteFileName", "SQLite 文件名无效"))?,
                )
            }
            Err(_) => return Err(invalid("sqliteFileToken", "SQLite 文件不存在或不可访问")),
        };
        if self.is_protected_path(&normalized) {
            return Err(AppErrorDto::new(
                "database.permission_denied",
                "不能将应用内部数据库、日志侧车或备份作为受管 SQLite 文件",
            ));
        }
        Ok(normalized)
    }

    fn is_protected_path(&self, candidate: &Path) -> bool {
        let Some(protected) = self.protected_database.read().as_ref().cloned() else {
            return false;
        };
        let protected = protected.canonicalize().unwrap_or(protected);
        if candidate == protected {
            return true;
        }
        let (Some(parent), Some(candidate_name), Some(protected_name)) = (
            candidate.parent(),
            candidate.file_name().and_then(|name| name.to_str()),
            protected.file_name().and_then(|name| name.to_str()),
        ) else {
            return false;
        };
        if parent != protected.parent().unwrap_or(parent) {
            return false;
        }
        let suffix = candidate_name.strip_prefix(protected_name);
        suffix.is_some_and(|suffix| {
            matches!(suffix, "-wal" | "-shm" | "-journal" | ".bak" | ".backup")
                || suffix.starts_with(".backup-")
                || suffix.starts_with("-backup-")
        })
    }

    pub(super) fn validate_config_path(
        &self,
        config: &DatabaseConnectionConfig,
        path: &Path,
    ) -> AppResult<PathBuf> {
        if config.engine != DatabaseEngine::Sqlite {
            return Err(invalid("engine", "连接不是 SQLite"));
        }
        let normalized = self.validate_path(path, false)?;
        let expected = config
            .sqlite_file_name
            .as_deref()
            .ok_or_else(|| invalid("sqliteFileName", "SQLite 文件名缺失"))?;
        let actual = normalized
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("sqliteFileName", "SQLite 文件名无法编码"))?;
        if expected != actual {
            return Err(invalid(
                "sqliteFileName",
                "SQLite 文件名与已授权文件不匹配，请重新选择文件",
            ));
        }
        Ok(normalized)
    }

    pub(super) async fn pick_file(
        &self,
        owner: &str,
        request: PickSqliteFileRequest,
        shutdown: CancellationToken,
    ) -> AppResult<Option<SqliteFileSelection>> {
        let _picker =
            self.picker.clone().try_acquire_owned().map_err(|_| {
                AppErrorDto::new("database.busy", "已有文件选择窗口打开").retryable()
            })?;
        let path = self.show_file_dialog(request.create_new, shutdown).await?;
        let Some(path) = path else { return Ok(None) };
        if request.create_new {
            self.create_new_database_file(&path).await?;
        } else {
            self.validate_path(&path, false)?;
        }
        self.authorize_path(owner, path).map(Some)
    }

    #[cfg(feature = "desktop")]
    async fn show_file_dialog(
        &self,
        create_new: bool,
        shutdown: CancellationToken,
    ) -> AppResult<Option<PathBuf>> {
        use tauri_plugin_dialog::DialogExt;
        let app = self.dialog_app.lock().clone().ok_or_else(|| {
            AppErrorDto::new("database.dialog_unavailable", "文件选择窗口尚未就绪")
        })?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let dialog = app
            .dialog()
            .file()
            .set_title(if create_new {
                "新建 SQLite 数据库文件"
            } else {
                "选择 SQLite 数据库文件"
            })
            .add_filter("SQLite 数据库", &["db", "sqlite", "sqlite3"]);
        if create_new {
            dialog
                .set_file_name("database.sqlite")
                .save_file(move |path| {
                    let _ = sender.send(path);
                });
        } else {
            dialog.pick_file(move |path| {
                let _ = sender.send(path);
            });
        }
        let selected = tokio::select! {
            biased;
            _ = shutdown.cancelled() => return Err(AppErrorDto::new("database.cancelled", "应用退出，SQLite 文件选择已取消")),
            selected = receiver => selected.map_err(|_| AppErrorDto::new("database.dialog_failed", "SQLite 文件选择窗口已关闭"))?,
        };
        selected
            .map(|path| {
                path.into_path()
                    .map_err(|_| invalid("sqliteFileToken", "所选 SQLite 文件路径无效"))
            })
            .transpose()
    }

    #[cfg(not(feature = "desktop"))]
    async fn show_file_dialog(
        &self,
        _create_new: bool,
        _shutdown: CancellationToken,
    ) -> AppResult<Option<PathBuf>> {
        Err(AppErrorDto::new(
            "database.dialog_unavailable",
            "当前环境不支持文件选择窗口",
        ))
    }

    async fn create_new_database_file(&self, path: &Path) -> AppResult<()> {
        if !path.is_absolute() || path.exists() {
            return Err(AppErrorDto::new(
                "database.conflict",
                "新 SQLite 数据库文件已存在，请选择另一个文件名",
            ));
        }
        let path = self.validate_path(path, true)?;
        let parent = path
            .parent()
            .ok_or_else(|| invalid("sqliteFileToken", "SQLite 文件目录无效"))?;
        if !parent.is_dir() {
            return Err(invalid("sqliteFileToken", "SQLite 文件所在目录不存在"));
        }
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        let file = options.open(&path).await.map_err(|_| {
            AppErrorDto::new(
                "database.storage_failed",
                "无法创建 SQLite 文件，请检查目录权限",
            )
        })?;
        drop(file);
        match self.open_pool(&path, false, Duration::from_secs(10)).await {
            Ok(pool) => {
                pool.close().await;
                Ok(())
            }
            Err(error) => {
                let _ = tokio::fs::remove_file(&path).await;
                Err(error)
            }
        }
    }

    pub(super) async fn open_pool(
        &self,
        path: &Path,
        read_only: bool,
        timeout: Duration,
    ) -> AppResult<SqlitePool> {
        let path = self.validate_path(path, false)?;
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .read_only(read_only)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            .disable_statement_logging();
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(timeout)
            .connect_with(options)
            .await
            .map_err(driver_error)?;
        let result = sqlx::query_scalar::<_, i64>("PRAGMA schema_version")
            .fetch_one(&pool)
            .await
            .map_err(driver_error);
        if let Err(error) = result {
            pool.close().await;
            return Err(error);
        }
        Ok(pool)
    }
}

pub(super) fn driver_error(error: sqlx::Error) -> AppErrorDto {
    let code = error
        .as_database_error()
        .and_then(|error| error.code())
        .map(|code| code.into_owned());
    match code.as_deref() {
        Some("SQLITE_BUSY" | "SQLITE_LOCKED" | "5" | "6") => {
            AppErrorDto::new("database.busy", "SQLite 文件正被其他写入占用，请稍后重试").retryable()
        }
        Some("SQLITE_READONLY" | "8") => AppErrorDto::new(
            "database.permission_denied",
            "当前 SQLite 文件以只读方式打开或系统权限不足",
        ),
        Some("SQLITE_CORRUPT" | "SQLITE_NOTADB" | "11" | "26") => AppErrorDto::new(
            "database.invalid_file",
            "所选文件不是有效的 SQLite 数据库或文件已损坏",
        ),
        _ if matches!(error, sqlx::Error::PoolTimedOut) => {
            AppErrorDto::new("database.timeout", "SQLite 文件连接超时").retryable()
        }
        _ => AppErrorDto::new(
            "database.connection_failed",
            "无法打开 SQLite 文件，请检查格式、权限和文件锁",
        )
        .retryable(),
    }
}

impl super::service::ManagedDatabaseService {
    pub async fn pick_sqlite_file(
        &self,
        owner: &str,
        request: PickSqliteFileRequest,
    ) -> AppResult<Option<SqliteFileSelection>> {
        self.accepting()?;
        self.0
            .sqlite
            .pick_file(owner, request, self.0.shutdown.clone())
            .await
    }

    pub(super) async fn resolve_sqlite_path(
        &self,
        owner: &str,
        config: &DatabaseConnectionConfig,
        saved_id: Option<&str>,
    ) -> AppResult<PathBuf> {
        let token = config
            .sqlite_file_token
            .as_deref()
            .ok_or_else(|| invalid("sqliteFileToken", "请选择 SQLite 数据库文件"))?;
        if let Some(path) = self.0.sqlite.authorized_path(owner, token)? {
            return self.0.sqlite.validate_config_path(config, &path);
        }
        if let Some(id) = saved_id {
            let saved = self.0.repository.get(id).await?;
            if saved.config.engine == DatabaseEngine::Sqlite
                && saved.config.sqlite_file_token.as_deref() == Some(token)
                && saved.config.sqlite_file_name == config.sqlite_file_name
            {
                let path = self.0.repository.sqlite_file_path(id).await?;
                return self.0.sqlite.validate_config_path(config, &path);
            }
        }
        Err(invalid(
            "sqliteFileToken",
            "SQLite 文件授权已过期，请重新选择文件",
        ))
    }

    pub(super) async fn connect_sqlite(&self, owner: &str, id: &str) -> AppResult<()> {
        self.accepting()?;
        validate_id(id)?;
        if let Some(existing) = self.0.sqlite.connections.read().get(id).cloned() {
            if existing.owner != owner {
                return Err(AppErrorDto::new(
                    "database.owner_mismatch",
                    "连接属于其他窗口",
                ));
            }
            if !existing.cancellation.is_cancelled() {
                return Ok(());
            }
            return Err(AppErrorDto::new("database.busy", "SQLite 文件连接仍在关闭").retryable());
        }
        let _mutation = self
            .0
            .mutation
            .try_lock()
            .map_err(|_| super::service::busy())?;
        self.accepting()?;
        let view = self.0.repository.get(id).await?;
        let config = view.config;
        if config.engine != DatabaseEngine::Sqlite {
            return Err(invalid("engine", "连接不是 SQLite 文件连接"));
        }
        let path = self.0.repository.sqlite_file_path(id).await?;
        let path = self.0.sqlite.validate_config_path(&config, &path)?;
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| super::service::busy())?;
        let logical = self
            .0
            .logical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("database.limit_exceeded", "活动数据库连接已达到 8 个上限")
            })?;
        let physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限")
            })?;
        let pool = tokio::time::timeout(
            Duration::from_secs(u64::from(config.connect_timeout_seconds)),
            self.0.sqlite.open_pool(
                &path,
                config.sqlite_read_only,
                Duration::from_secs(u64::from(config.connect_timeout_seconds)),
            ),
        )
        .await
        .map_err(|_| AppErrorDto::new("database.timeout", "打开 SQLite 文件超时").retryable())??;
        let connection = Arc::new(SqliteConnection {
            owner: owner.into(),
            file_name: config.sqlite_file_name.unwrap_or_default(),
            read_only: config.sqlite_read_only,
            path,
            pool,
            cancellation: CancellationToken::new(),
            finished: CancellationToken::new(),
            _logical: logical,
            _physical: physical,
        });
        self.0
            .sqlite
            .connections
            .write()
            .insert(id.into(), connection);
        Ok(())
    }

    pub(super) async fn close_sqlite(&self, owner: &str, id: &str) -> AppResult<()> {
        let Some(connection) = self.0.sqlite.connections.read().get(id).cloned() else {
            return Ok(());
        };
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        connection.cancellation.cancel();
        super::query::wait_connection_sessions(&self.0, id).await;
        tokio::time::timeout(Duration::from_secs(2), connection.pool.close())
            .await
            .map_err(|_| {
                AppErrorDto::new("database.timeout", "SQLite 连接仍在释放，请稍后重试").retryable()
            })?;
        self.0.sqlite.connections.write().remove(id);
        connection.finished.cancel();
        Ok(())
    }

    pub(super) fn sqlite_databases(&self, owner: &str, id: &str) -> AppResult<Vec<String>> {
        let connection = self
            .0
            .sqlite
            .connections
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("database.not_found", "请先连接 SQLite 文件"))?;
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        if connection.cancellation.is_cancelled() {
            return Err(AppErrorDto::new(
                "database.stale_connection",
                "SQLite 连接正在关闭",
            ));
        }
        Ok(vec![connection.file_name.clone()])
    }

    pub(super) fn connected_sqlite(
        &self,
        owner: &str,
        id: &str,
    ) -> AppResult<Arc<SqliteConnection>> {
        validate_id(id)?;
        let connection = self
            .0
            .sqlite
            .connections
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("database.stale_connection", "SQLite 连接已关闭"))?;
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        if connection.cancellation.is_cancelled() {
            return Err(AppErrorDto::new(
                "database.stale_connection",
                "SQLite 连接正在关闭",
            ));
        }
        Ok(connection)
    }

    pub(super) async fn load_sqlite_objects(
        &self,
        owner: &str,
        request: LoadDatabaseObjectsRequest,
    ) -> AppResult<DatabaseObjectPage> {
        let connection = self.connected_sqlite(owner, &request.connection_id)?;
        let _read = self
            .0
            .read_slots
            .try_acquire()
            .map_err(|_| super::service::busy())?;
        tokio::select! {
            biased;
            _ = connection.cancellation.cancelled() => Err(AppErrorDto::new("database.stale_connection", "SQLite 连接正在关闭")),
            result = tokio::time::timeout(Duration::from_secs(10), self.load_sqlite_objects_page(owner, request)) => result
                .map_err(|_| AppErrorDto::new("database.timeout", "读取 SQLite 对象元数据超时").retryable())?,
        }
    }

    async fn load_sqlite_objects_page(
        &self,
        owner: &str,
        request: LoadDatabaseObjectsRequest,
    ) -> AppResult<DatabaseObjectPage> {
        let connection = self.connected_sqlite(owner, &request.connection_id)?;
        if request.database != connection.file_name || request.schema.is_some() {
            return Err(invalid(
                "database",
                "SQLite 对象请求必须匹配所选文件，且不能包含 Schema",
            ));
        }
        if request.offset > 100_000 {
            return Err(invalid("offset", "对象分页范围超过上限"));
        }
        let page = match request.kind {
            DatabaseObjectKind::Tables | DatabaseObjectKind::Views => {
                if request.table.is_some() {
                    return Err(invalid("table", "读取 SQLite 表列表时不能指定表"));
                }
                let rows = sqlx::query("SELECT COUNT(*) OVER() AS object_count,name,sql FROM sqlite_schema WHERE type=? AND name NOT LIKE 'sqlite_%' ORDER BY name COLLATE BINARY LIMIT 201 OFFSET ?")
                    .bind(if request.kind == DatabaseObjectKind::Views { "view" } else { "table" })
                    .bind(i64::from(request.offset))
                    .fetch_all(&connection.pool)
                    .await
                    .map_err(driver_error)?;
                let total = Some(
                    rows.first()
                        .map(|row| row.try_get::<i64, _>("object_count"))
                        .transpose()
                        .map_err(driver_error)?
                        .unwrap_or(0)
                        .max(0)
                        .min(u32::MAX as i64) as u32,
                );
                let has_more = rows.len() > 200;
                let objects = rows
                    .into_iter()
                    .take(200)
                    .map(|row| {
                        Ok(DatabaseObject {
                            name: row.try_get("name").map_err(driver_error)?,
                            details: vec![
                                "表".into(),
                                row.try_get::<Option<String>, _>("sql")
                                    .map_err(driver_error)?
                                    .unwrap_or_default()
                                    .chars()
                                    .take(4096)
                                    .collect(),
                            ],
                        })
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                DatabaseObjectPage {
                    objects,
                    has_more,
                    total,
                }
            }
            DatabaseObjectKind::Columns => {
                let table = request
                    .table
                    .as_deref()
                    .ok_or_else(|| invalid("table", "请选择 SQLite 表"))?;
                let rows = sqlx::query(r#"SELECT name,type,"notnull" AS is_not_null,dflt_value,pk,hidden FROM pragma_table_xinfo(?) ORDER BY cid LIMIT 201 OFFSET ?"#)
                    .bind(table)
                    .bind(i64::from(request.offset))
                    .fetch_all(&connection.pool)
                    .await
                    .map_err(driver_error)?;
                let has_more = rows.len() > 200;
                let objects = rows
                    .into_iter()
                    .take(200)
                    .map(|row| {
                        Ok(DatabaseObject {
                            name: row.try_get("name").map_err(driver_error)?,
                            details: vec![
                                row.try_get::<String, _>("type").map_err(driver_error)?,
                                if row.try_get::<i64, _>("is_not_null").map_err(driver_error)? == 0
                                {
                                    "可空".into()
                                } else {
                                    "非空".into()
                                },
                                row.try_get::<Option<String>, _>("dflt_value")
                                    .map_err(driver_error)?
                                    .unwrap_or_else(|| "无默认值".into()),
                                row.try_get::<i64, _>("pk")
                                    .map_err(driver_error)?
                                    .to_string(),
                                row.try_get::<i64, _>("hidden")
                                    .map_err(driver_error)?
                                    .to_string(),
                            ],
                        })
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                DatabaseObjectPage {
                    objects,
                    has_more,
                    total: None,
                }
            }
            DatabaseObjectKind::Indexes if request.table.is_none() => {
                let rows = sqlx::query("SELECT name,tbl_name,COALESCE(sql,'') AS sql FROM sqlite_schema WHERE type='index' AND name NOT LIKE 'sqlite_%' ORDER BY name COLLATE BINARY LIMIT 201 OFFSET ?")
                    .bind(i64::from(request.offset)).fetch_all(&connection.pool).await.map_err(driver_error)?;
                let has_more = rows.len() > 200;
                let objects = rows
                    .into_iter()
                    .take(200)
                    .map(|row| {
                        Ok(DatabaseObject {
                            name: row.try_get("name").map_err(driver_error)?,
                            details: vec![
                                row.try_get("sql").map_err(driver_error)?,
                                row.try_get("tbl_name").map_err(driver_error)?,
                            ],
                        })
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                DatabaseObjectPage {
                    objects,
                    has_more,
                    total: None,
                }
            }
            DatabaseObjectKind::Indexes => {
                let table = request
                    .table
                    .as_deref()
                    .ok_or_else(|| invalid("table", "请选择 SQLite 表"))?;
                let rows = sqlx::query(r#"SELECT name,"unique" AS is_unique,origin,partial FROM pragma_index_list(?) ORDER BY seq LIMIT 201 OFFSET ?"#)
                    .bind(table)
                    .bind(i64::from(request.offset))
                    .fetch_all(&connection.pool)
                    .await
                    .map_err(driver_error)?;
                let has_more = rows.len() > 200;
                let mut objects = Vec::with_capacity(rows.len().min(200));
                for row in rows.into_iter().take(200) {
                    let name: String = row.try_get("name").map_err(driver_error)?;
                    let columns = sqlx::query_scalar::<_, String>(
                        "SELECT name FROM pragma_index_info(?) ORDER BY seqno LIMIT 16",
                    )
                    .bind(&name)
                    .fetch_all(&connection.pool)
                    .await
                    .map_err(driver_error)?;
                    objects.push(DatabaseObject {
                        name,
                        details: vec![
                            if row.try_get::<i64, _>("is_unique").map_err(driver_error)? == 0 {
                                "非唯一".into()
                            } else {
                                "唯一".into()
                            },
                            row.try_get("origin").map_err(driver_error)?,
                            if row.try_get::<i64, _>("partial").map_err(driver_error)? == 0 {
                                "完整索引".into()
                            } else {
                                "部分索引".into()
                            },
                            columns.join(", "),
                        ],
                    });
                }
                DatabaseObjectPage {
                    objects,
                    has_more,
                    total: None,
                }
            }
            DatabaseObjectKind::ForeignKeys => {
                let table = request
                    .table
                    .as_deref()
                    .ok_or_else(|| invalid("table", "请选择 SQLite 表"))?;
                let rows = sqlx::query(r#"SELECT id,seq,"table" AS target_table,"from" AS source_column,"to" AS target_column,on_update,on_delete FROM pragma_foreign_key_list(?) ORDER BY id,seq LIMIT 201 OFFSET ?"#)
                    .bind(table)
                    .bind(i64::from(request.offset))
                    .fetch_all(&connection.pool)
                    .await
                    .map_err(driver_error)?;
                let has_more = rows.len() > 200;
                let objects = rows
                    .into_iter()
                    .take(200)
                    .map(|row| {
                        Ok(DatabaseObject {
                            name: format!(
                                "外键 {}:{}",
                                row.try_get::<i64, _>("id").map_err(driver_error)?,
                                row.try_get::<i64, _>("seq").map_err(driver_error)?
                            ),
                            details: vec![
                                row.try_get("source_column").map_err(driver_error)?,
                                row.try_get("target_table").map_err(driver_error)?,
                                row.try_get::<Option<String>, _>("target_column")
                                    .map_err(driver_error)?
                                    .unwrap_or_default(),
                                row.try_get("on_update").map_err(driver_error)?,
                                row.try_get("on_delete").map_err(driver_error)?,
                            ],
                        })
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                DatabaseObjectPage {
                    objects,
                    has_more,
                    total: None,
                }
            }
            DatabaseObjectKind::Schemas
            | DatabaseObjectKind::Functions
            | DatabaseObjectKind::Collections => {
                return Err(AppErrorDto::new(
                    "database.unsupported_operation",
                    "SQLite 文件不包含 Schema 层级",
                ));
            }
        };
        let bytes = page
            .objects
            .iter()
            .map(|object| object.name.len() + object.details.iter().map(String::len).sum::<usize>())
            .sum::<usize>();
        if bytes > 2 * 1024 * 1024 {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "SQLite 对象元数据超过 2 MiB 上限",
            ));
        }
        Ok(page)
    }

    pub(super) async fn test_sqlite(
        &self,
        owner: &str,
        request: super::domain::TestDatabaseConnectionRequest,
    ) -> AppResult<super::domain::DatabaseConnectionTestResult> {
        request.config.validate()?;
        request
            .password
            .validate(request.saved_connection_id.is_some())?;
        if !matches!(
            request.password,
            super::domain::DatabasePasswordChange::Clear
        ) {
            return Err(invalid("password", "SQLite 文件连接不使用数据库密码"));
        }
        let path = self
            .resolve_sqlite_path(
                owner,
                &request.config,
                request.saved_connection_id.as_deref(),
            )
            .await?;
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| super::service::busy())?;
        let _physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限")
            })?;
        let started = Instant::now();
        let pool = tokio::time::timeout(
            Duration::from_secs(u64::from(request.config.connect_timeout_seconds)),
            self.0.sqlite.open_pool(
                &path,
                request.config.sqlite_read_only,
                Duration::from_secs(u64::from(request.config.connect_timeout_seconds)),
            ),
        )
        .await
        .map_err(|_| AppErrorDto::new("database.timeout", "测试 SQLite 文件超时").retryable())??;
        pool.close().await;
        let latency = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
        Ok(super::domain::DatabaseConnectionTestResult {
            latency_ms: latency,
            ssh_latency_ms: None,
            database_latency_ms: latency,
            databases: vec![request.config.sqlite_file_name.unwrap_or_default()],
        })
    }
}

#[cfg(windows)]
fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x0400 != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_: &std::fs::Metadata) -> bool {
    false
}

#[cfg(test)]
#[path = "sqlite_tests.rs"]
mod tests;
