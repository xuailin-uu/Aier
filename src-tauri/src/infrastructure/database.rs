use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{ConnectOptions, Row, SqlitePool};

use crate::contracts::{
    CommandBlock, CommandBlockState, FileProviderKind, FileRecoveryEntry, RecentTerminalCommand,
    ShellKind, TerminalWorkspaceSnapshot,
};
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::protection::{DataProtector, UserDataProtector};
use crate::modules::file_browser::FileRecoveryRecord;

mod pre_migration;

#[cfg(all(windows, feature = "desktop"))]
pub(crate) use pre_migration::archive_restore;

#[cfg(all(windows, feature = "desktop"))]
pub(crate) use pre_migration::materialize_recovery_copy;

const MAX_BLOCK_BYTES: usize = 128 * 1024;
const MAX_PANE_BLOCKS: i64 = 100;
const MAX_GLOBAL_BYTES: i64 = 50 * 1024 * 1024;
const MAX_RECENT_COMMANDS: i64 = 20;

#[derive(Clone)]
pub struct Persistence {
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandBlockPayload {
    command: Option<String>,
    cwd: Option<String>,
    snapshot: Option<String>,
    request_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileRecoveryPayload {
    root: std::path::PathBuf,
    original: std::path::PathBuf,
    stored: std::path::PathBuf,
    #[serde(default)]
    size_bytes: Option<i64>,
    #[serde(default)]
    is_directory: bool,
}

fn startup_database_error(error: sqlx::Error) -> AppErrorDto {
    let sqlite_code = error
        .as_database_error()
        .and_then(|database| database.code())
        .and_then(|code| code.parse::<u32>().ok())
        .map(|code| code & 0xff);
    match sqlite_code {
        Some(5 | 6) => AppErrorDto::new("storage.database_busy", "本地数据库被占用").retryable(),
        Some(8 | 14) => AppErrorDto::new(
            "storage.database_access",
            "无法打开本地数据库，请检查文件权限和位置",
        ),
        Some(11 | 26) => AppErrorDto::new(
            "storage.database_corrupt",
            "本地数据库无法读取，请保留文件并从备份恢复",
        ),
        Some(13) => {
            AppErrorDto::new("storage.database_full", "本地数据库的存储空间不足").retryable()
        }
        _ => AppErrorDto::new("storage.database_open_failed", "无法打开本地数据库"),
    }
}

fn backup_path_error() -> AppErrorDto {
    AppErrorDto::new(
        "storage.pre_migration_backup_failed",
        "无法创建并验证数据库升级备份，已停止迁移",
    )
    .retryable()
}

impl Persistence {
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn verify_update_backup(root: &Path, id: uuid::Uuid) -> AppResult<()> {
        pre_migration::verify_before_update(root, id)
    }

    #[cfg(any(all(windows, feature = "desktop"), test))]
    pub(crate) async fn create_stopped_update_backup(database: &Path, id: uuid::Uuid) -> AppResult<()> {
        let pool = SqlitePoolOptions::new().max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(database).read_only(true)
                .busy_timeout(std::time::Duration::from_secs(5)).disable_statement_logging())
            .await.map_err(|_| pre_migration::update_backup_error())?;
        let result = pre_migration::before_update(&pool, database, id).await;
        pool.close().await;
        result
    }

    #[cfg(any(all(windows, feature = "desktop"), test))]
    pub(crate) async fn create_prompt_import_backup(&self, database: &Path, id: uuid::Uuid) -> AppResult<()> {
        pre_migration::before_prompt_import(self.pool()?, database, id).await
    }

    #[cfg(any(all(windows, feature = "desktop"), test))]
    pub(crate) async fn create_connection_import_backup(&self, database: &Path, id: uuid::Uuid) -> AppResult<()> {
        pre_migration::before_connection_import(self.pool()?, database, id).await
    }

    #[cfg(feature = "desktop")]
    pub(crate) async fn create_manual_backup(&self, database: &Path, id: uuid::Uuid) -> AppResult<()> {
        pre_migration::manual_backup(self.pool()?, database, id).await
    }

    pub(crate) async fn initialize(
        database_path: &Path,
        create_if_missing: bool,
    ) -> AppResult<Self> {
        let protector: Arc<dyn DataProtector> = Arc::new(UserDataProtector);
        if !protector.is_available() {
            return Err(AppErrorDto::new(
                "storage.protection_unavailable",
                "当前环境无法使用本地安全存储",
            ));
        }
        let options = SqliteConnectOptions::new()
            .filename(database_path)
            .create_if_missing(create_if_missing)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(std::time::Duration::from_secs(5))
            .disable_statement_logging();

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .map_err(startup_database_error)?;
        let migrator = sqlx::migrate!("./migrations");
        if !create_if_missing
            && let Err(error) =
                pre_migration::protect_upgrade(&pool, database_path, &migrator).await
        {
            pool.close().await;
            return Err(error);
        }
        if let Err(error) = migrator.run(&pool).await {
            use sqlx::migrate::MigrateError;
            pool.close().await;
            return Err(match error {
                MigrateError::VersionMissing(_) => AppErrorDto::new(
                    "storage.database_version_unsupported",
                    "数据库包含本版不支持的迁移记录，请安装兼容版本或从备份恢复",
                ),
                MigrateError::VersionMismatch(_) | MigrateError::Dirty(_) => AppErrorDto::new(
                    "storage.migration_history_invalid",
                    "数据库迁移历史无法验证，请保留原库并从有效备份恢复",
                ),
                _ => AppErrorDto::new(
                    "storage.migration_failed",
                    "本地数据库迁移失败，请保留原库并查看维护日志",
                ),
            });
        }
        tracing::info!(
            target: "app::storage",
            created = create_if_missing,
            database_version = migrator.iter().last().map_or(0, |migration| migration.version),
            "application database ready"
        );
        Ok(Self {
            pool: Some(pool),
            protector,
        })
    }

    #[cfg(test)]
    pub async fn for_test(database_path: &Path, protector: Arc<dyn DataProtector>) -> Self {
        let options = SqliteConnectOptions::new()
            .filename(database_path)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .ok();
        if let Some(pool) = &pool
            && sqlx::migrate!("./migrations").run(pool).await.is_err()
        {
            return Self {
                pool: None,
                protector,
            };
        }
        Self { pool, protector }
    }

    pub fn is_available(&self) -> bool {
        self.pool.is_some()
    }

    pub(crate) fn pool_handle(&self) -> Option<SqlitePool> {
        self.pool.clone()
    }

    pub(crate) fn data_protector(&self) -> Arc<dyn DataProtector> {
        self.protector.clone()
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地安全存储不可用"))
    }

    pub async fn save_workspace(&self, snapshot: &TerminalWorkspaceSnapshot) -> AppResult<()> {
        validate_workspace(snapshot)?;
        let json = serde_json::to_vec(snapshot)
            .app_error("storage.serialize_failed", "无法保存终端工作台")?;
        let compressed = zstd::stream::encode_all(json.as_slice(), 3)
            .app_error("storage.compress_failed", "无法压缩终端工作台")?;
        let protected = self.protector.protect(&compressed)?;
        sqlx::query(
            "INSERT INTO terminal_workspace (singleton_id, schema_version, protected_snapshot, updated_at) \
             VALUES (1, ?, ?, ?) \
             ON CONFLICT(singleton_id) DO UPDATE SET \
             schema_version = excluded.schema_version, \
             protected_snapshot = excluded.protected_snapshot, updated_at = excluded.updated_at",
        )
        .bind(i64::from(snapshot.schema_version))
        .bind(protected)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool()?)
        .await
        .app_error("storage.write_failed", "无法保存终端工作台")?;
        Ok(())
    }

    pub async fn restore_workspace(&self) -> AppResult<Option<TerminalWorkspaceSnapshot>> {
        let row =
            sqlx::query("SELECT protected_snapshot FROM terminal_workspace WHERE singleton_id = 1")
                .fetch_optional(self.pool()?)
                .await
                .app_error("storage.read_failed", "无法读取终端工作台")?;
        let Some(row) = row else {
            return Ok(None);
        };
        let protected: Vec<u8> = row
            .try_get("protected_snapshot")
            .app_error("storage.invalid_data", "终端工作台数据无效")?;
        let compressed = self.protector.unprotect(&protected)?;
        let json = zstd::stream::decode_all(compressed.as_slice())
            .app_error("storage.decompress_failed", "无法解压终端工作台")?;
        let snapshot = serde_json::from_slice(&json)
            .app_error("storage.invalid_data", "终端工作台数据无效")?;
        validate_workspace(&snapshot)?;
        Ok(Some(snapshot))
    }

    pub async fn save_command_block(&self, block: &CommandBlock) -> AppResult<CommandBlock> {
        validate_block(block)?;
        let mut stored = block.clone();
        stored.snapshot = None;
        stored.truncated = false;

        let payload = CommandBlockPayload {
            command: stored.command.clone(),
            cwd: stored.cwd.clone(),
            snapshot: stored.snapshot.clone(),
            request_id: stored.request_id.clone(),
        };
        let json =
            serde_json::to_vec(&payload).app_error("storage.serialize_failed", "无法保存命令块")?;
        let compressed = zstd::stream::encode_all(json.as_slice(), 3)
            .app_error("storage.compress_failed", "无法压缩命令块")?;
        let protected = self.protector.protect(&compressed)?;
        let stored_bytes = i64::try_from(protected.len())
            .map_err(|_| AppErrorDto::new("storage.payload_too_large", "命令块超过允许大小"))?;

        sqlx::query(
            "INSERT INTO terminal_command_blocks \
             (id, pane_id, sequence, shell_kind, state, exit_code, started_at, finished_at, \
              duration_ms, protected_payload, stored_bytes, truncated, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET state = excluded.state, exit_code = excluded.exit_code, \
              finished_at = excluded.finished_at, duration_ms = excluded.duration_ms, \
              protected_payload = excluded.protected_payload, stored_bytes = excluded.stored_bytes, \
              truncated = excluded.truncated",
        )
        .bind(&stored.id)
        .bind(&stored.pane_id)
        .bind(i64::from(stored.sequence))
        .bind(stored.shell_kind.as_storage_key())
        .bind(stored.state.as_storage_key())
        .bind(stored.exit_code)
        .bind(&stored.started_at)
        .bind(&stored.finished_at)
        .bind(stored.duration_ms)
        .bind(protected)
        .bind(stored_bytes)
        .bind(if stored.truncated { 1_i64 } else { 0_i64 })
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool()?)
        .await
        .app_error("storage.write_failed", "无法保存命令块")?;

        if let Some(command) = stored.command.as_deref() {
            self.save_recent_command(stored.shell_kind, command).await?;
        }
        self.prune_blocks(&stored.pane_id).await?;
        Ok(stored)
    }

    pub async fn list_command_blocks(
        &self,
        pane_id: &str,
        limit: u16,
    ) -> AppResult<Vec<CommandBlock>> {
        let limit = i64::from(limit.clamp(1, 200));
        let rows = sqlx::query(
            "SELECT id, pane_id, sequence, shell_kind, state, exit_code, started_at, finished_at, \
             duration_ms, protected_payload, truncated FROM terminal_command_blocks \
             WHERE pane_id = ? ORDER BY sequence DESC LIMIT ?",
        )
        .bind(pane_id)
        .bind(limit)
        .fetch_all(self.pool()?)
        .await
        .app_error("storage.read_failed", "无法读取命令块历史")?;

        let mut blocks = Vec::with_capacity(rows.len());
        for row in rows.into_iter().rev() {
            let protected: Vec<u8> = row
                .try_get("protected_payload")
                .app_error("storage.invalid_data", "命令块数据无效")?;
            let compressed = self.protector.unprotect(&protected)?;
            let json = zstd::stream::decode_all(compressed.as_slice())
                .app_error("storage.decompress_failed", "无法解压命令块")?;
            let payload: CommandBlockPayload = serde_json::from_slice(&json)
                .app_error("storage.invalid_data", "命令块数据无效")?;
            let (snapshot, response_truncated) = payload
                .snapshot
                .as_deref()
                .map(truncate_snapshot)
                .map_or((None, false), |(snapshot, truncated)| {
                    (Some(snapshot), truncated)
                });
            let shell_key: String = row.try_get("shell_kind").map_err(invalid_row)?;
            let state_key: String = row.try_get("state").map_err(invalid_row)?;
            blocks.push(CommandBlock {
                id: row.try_get("id").map_err(invalid_row)?,
                pane_id: row.try_get("pane_id").map_err(invalid_row)?,
                sequence: u32::try_from(row.try_get::<i64, _>("sequence").map_err(invalid_row)?)
                    .map_err(|_| AppErrorDto::new("storage.invalid_data", "命令块序号无效"))?,
                shell_kind: parse_shell_kind(&shell_key)?,
                state: CommandBlockState::from_storage_key(&state_key)
                    .ok_or_else(|| AppErrorDto::new("storage.invalid_data", "命令块状态无效"))?,
                command: payload.command,
                cwd: payload.cwd,
                started_at: row.try_get("started_at").map_err(invalid_row)?,
                finished_at: row.try_get("finished_at").map_err(invalid_row)?,
                duration_ms: row.try_get("duration_ms").map_err(invalid_row)?,
                exit_code: row.try_get("exit_code").map_err(invalid_row)?,
                snapshot,
                truncated: response_truncated
                    || row.try_get::<i64, _>("truncated").map_err(invalid_row)? != 0,
                request_id: payload.request_id,
            });
        }
        Ok(blocks)
    }

    pub async fn list_recent_commands(&self) -> AppResult<Vec<RecentTerminalCommand>> {
        let rows = sqlx::query(
            "SELECT id, shell_kind, protected_command, used_at FROM (\
               SELECT id, shell_kind, protected_command, used_at, \
                 ROW_NUMBER() OVER (\
                   PARTITION BY CASE \
                     WHEN shell_kind IN ('powerShell7', 'windowsPowerShell') THEN 'powershell' \
                     ELSE shell_kind END \
                   ORDER BY used_at DESC\
                 ) AS history_rank \
               FROM terminal_recent_commands\
             ) WHERE history_rank <= ? ORDER BY used_at DESC",
        )
        .bind(MAX_RECENT_COMMANDS)
        .fetch_all(self.pool()?)
        .await
        .app_error("storage.read_failed", "无法读取最近命令")?;
        let mut commands = Vec::with_capacity(rows.len());
        for row in rows {
            let shell_key: String = row.try_get("shell_kind").map_err(invalid_row)?;
            let protected: Vec<u8> = row.try_get("protected_command").map_err(invalid_row)?;
            let plaintext = self.protector.unprotect(&protected)?;
            let command = String::from_utf8(plaintext)
                .app_error("storage.invalid_data", "最近命令数据无效")?;
            commands.push(RecentTerminalCommand {
                id: row.try_get("id").map_err(invalid_row)?,
                shell_kind: parse_shell_kind(&shell_key)?,
                command,
                used_at: row.try_get("used_at").map_err(invalid_row)?,
            });
        }
        Ok(commands)
    }

    pub(crate) async fn save_file_recovery(&self, record: &FileRecoveryRecord) -> AppResult<()> {
        let payload = FileRecoveryPayload {
            root: record.root.clone(),
            original: record.original.clone(),
            stored: record.stored.clone(),
            size_bytes: record.size_bytes,
            is_directory: record.is_directory,
        };
        let json = serde_json::to_vec(&payload)
            .app_error("storage.serialize_failed", "无法保存文件恢复记录")?;
        let compressed = zstd::stream::encode_all(json.as_slice(), 3)
            .app_error("storage.compress_failed", "无法压缩文件恢复记录")?;
        let protected = self.protector.protect(&compressed)?;
        sqlx::query(
            "INSERT INTO file_recovery_entries (id, provider_kind, protected_metadata, created_at) \
             VALUES (?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET \
             protected_metadata = excluded.protected_metadata, created_at = excluded.created_at",
        )
        .bind(&record.id)
        .bind(provider_storage_key(record.provider))
        .bind(protected)
        .bind(&record.created_at)
        .execute(self.pool()?)
        .await
        .app_error("storage.write_failed", "无法保存文件恢复记录")?;
        Ok(())
    }

    pub async fn list_file_recoveries(&self) -> AppResult<Vec<FileRecoveryEntry>> {
        let records = self.load_file_recoveries(None).await?;
        Ok(records
            .into_iter()
            .map(|record| FileRecoveryEntry {
                id: record.id,
                provider_kind: record.provider,
                display_path: record.original.to_string_lossy().into_owned(),
                created_at: record.created_at,
            })
            .collect())
    }

    pub(crate) async fn load_file_recovery(
        &self,
        recovery_id: &str,
    ) -> AppResult<Option<FileRecoveryRecord>> {
        Ok(self
            .load_file_recoveries(Some(recovery_id))
            .await?
            .into_iter()
            .next())
    }

    pub(crate) async fn load_file_recoveries(
        &self,
        recovery_id: Option<&str>,
    ) -> AppResult<Vec<FileRecoveryRecord>> {
        let rows = match recovery_id {
            Some(recovery_id) => {
                sqlx::query(
                    "SELECT id, provider_kind, protected_metadata, created_at \
                     FROM file_recovery_entries WHERE id = ?",
                )
                .bind(recovery_id)
                .fetch_all(self.pool()?)
                .await
            }
            None => {
                sqlx::query(
                    "SELECT id, provider_kind, protected_metadata, created_at \
                     FROM file_recovery_entries ORDER BY created_at DESC",
                )
                .fetch_all(self.pool()?)
                .await
            }
        }
        .app_error("storage.read_failed", "无法读取文件恢复记录")?;

        let mut records = Vec::with_capacity(rows.len());
        for row in rows {
            let provider: String = row.try_get("provider_kind").map_err(invalid_row)?;
            let protected: Vec<u8> = row.try_get("protected_metadata").map_err(invalid_row)?;
            let compressed = self.protector.unprotect(&protected)?;
            let json = zstd::stream::decode_all(compressed.as_slice())
                .app_error("storage.decompress_failed", "无法解压文件恢复记录")?;
            let payload: FileRecoveryPayload = serde_json::from_slice(&json)
                .app_error("storage.invalid_data", "文件恢复记录无效")?;
            records.push(FileRecoveryRecord {
                id: row.try_get("id").map_err(invalid_row)?,
                provider: parse_provider_kind(&provider)?,
                root: payload.root,
                original: payload.original,
                stored: payload.stored,
                size_bytes: payload.size_bytes,
                is_directory: payload.is_directory,
                created_at: row.try_get("created_at").map_err(invalid_row)?,
            });
        }
        Ok(records)
    }

    pub(crate) async fn delete_file_recovery(&self, recovery_id: &str) -> AppResult<()> {
        sqlx::query("DELETE FROM file_recovery_entries WHERE id = ?")
            .bind(recovery_id)
            .execute(self.pool()?)
            .await
            .app_error("storage.write_failed", "无法清理文件恢复记录")?;
        Ok(())
    }

    pub async fn save_recent_command(&self, shell_kind: ShellKind, command: &str) -> AppResult<()> {
        let normalized = normalize_command(command);
        if normalized.is_empty() {
            return Ok(());
        }
        if normalized.len() > 32 * 1024 {
            return Err(AppErrorDto::new(
                "terminal.command_too_long",
                "命令文本超过允许大小",
            ));
        }
        let existing = self.list_recent_commands().await.unwrap_or_default();
        for item in existing {
            if same_history_group(item.shell_kind, shell_kind)
                && normalize_command(&item.command) == normalized
            {
                sqlx::query("DELETE FROM terminal_recent_commands WHERE id = ?")
                    .bind(item.id)
                    .execute(self.pool()?)
                    .await
                    .app_error("storage.write_failed", "无法更新最近命令")?;
            }
        }
        let protected = self.protector.protect(normalized.as_bytes())?;
        sqlx::query(
            "INSERT INTO terminal_recent_commands (id, shell_kind, protected_command, used_at) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(shell_kind.as_storage_key())
        .bind(protected)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool()?)
        .await
        .app_error("storage.write_failed", "无法保存最近命令")?;
        sqlx::query(
            "DELETE FROM terminal_recent_commands WHERE id IN (\
             SELECT id FROM terminal_recent_commands \
             WHERE CASE \
               WHEN shell_kind IN ('powerShell7', 'windowsPowerShell') THEN 'powershell' \
               ELSE shell_kind END = ? \
             ORDER BY used_at DESC LIMIT -1 OFFSET ?)",
        )
        .bind(history_group_storage_key(shell_kind))
        .bind(MAX_RECENT_COMMANDS)
        .execute(self.pool()?)
        .await
        .app_error("storage.write_failed", "无法清理最近命令")?;
        Ok(())
    }

    async fn prune_blocks(&self, pane_id: &str) -> AppResult<()> {
        sqlx::query(
            "DELETE FROM terminal_command_blocks WHERE pane_id = ? AND id IN (\
             SELECT id FROM terminal_command_blocks WHERE pane_id = ? \
             ORDER BY sequence DESC LIMIT -1 OFFSET ?)",
        )
        .bind(pane_id)
        .bind(pane_id)
        .bind(MAX_PANE_BLOCKS)
        .execute(self.pool()?)
        .await
        .app_error("storage.write_failed", "无法清理命令块历史")?;

        loop {
            let total: i64 = sqlx::query_scalar(
                "SELECT COALESCE(SUM(stored_bytes), 0) FROM terminal_command_blocks",
            )
            .fetch_one(self.pool()?)
            .await
            .app_error("storage.read_failed", "无法统计命令块存储")?;
            if total <= MAX_GLOBAL_BYTES {
                break;
            }
            let affected = sqlx::query(
                "DELETE FROM terminal_command_blocks WHERE id = (\
                 SELECT id FROM terminal_command_blocks ORDER BY created_at ASC LIMIT 1)",
            )
            .execute(self.pool()?)
            .await
            .app_error("storage.write_failed", "无法清理命令块存储")?
            .rows_affected();
            if affected == 0 {
                break;
            }
        }
        Ok(())
    }

    pub async fn close(&self) {
        if let Some(pool) = &self.pool {
            pool.close().await;
        }
    }
}

fn valid_splits(tab: &crate::contracts::TerminalTabSnapshot) -> bool {
    let Some(splits) = &tab.splits else {
        return tab.panes.len() <= 2;
    };
    if splits.len() + 1 != tab.panes.len() {
        return false;
    }
    let mut ids = std::collections::HashSet::new();
    if let Some(first) = splits.first() {
        ids.insert(&first.source_id);
    } else {
        return true;
    }
    for split in splits {
        if !ids.contains(&split.source_id)
            || !ids.insert(&split.pane_id)
            || !(25..=75).contains(&split.ratio)
        {
            return false;
        }
    }
    tab.panes.iter().all(|pane| ids.remove(&pane.id))
}

fn validate_workspace(snapshot: &TerminalWorkspaceSnapshot) -> AppResult<()> {
    if snapshot.schema_version != 1 {
        return Err(AppErrorDto::new(
            "terminal.workspace_version_unsupported",
            "终端工作台版本不受支持",
        ));
    }
    for tab in &snapshot.tabs {
        if tab.id.len() > 80
            || tab.title.chars().count() > 80
            || tab.panes.is_empty()
            || tab.panes.len() > 8
            || !valid_splits(tab)
        {
            return Err(AppErrorDto::new(
                "terminal.workspace_invalid",
                "终端工作台布局无效",
            ));
        }
    }
    Ok(())
}

fn validate_block(block: &CommandBlock) -> AppResult<()> {
    if block.id.len() > 80 || block.pane_id.len() > 80 {
        return Err(AppErrorDto::new("terminal.block_invalid", "命令块标识无效"));
    }
    if block
        .command
        .as_ref()
        .is_some_and(|command| command.len() > 32 * 1024)
    {
        return Err(AppErrorDto::new(
            "terminal.command_too_long",
            "命令文本超过允许大小",
        ));
    }
    Ok(())
}

fn truncate_snapshot(snapshot: &str) -> (String, bool) {
    if snapshot.len() <= MAX_BLOCK_BYTES {
        return (snapshot.to_string(), false);
    }
    let marker = "\r\n\x1b[2m… 输出已截断 …\x1b[0m\r\n";
    let budget = (MAX_BLOCK_BYTES - marker.len()) / 2;
    let head_end = floor_char_boundary(snapshot, budget);
    let tail_start = ceil_char_boundary(snapshot, snapshot.len().saturating_sub(budget));
    (
        format!(
            "{}{}{}",
            &snapshot[..head_end],
            marker,
            &snapshot[tail_start..]
        ),
        true,
    )
}

fn floor_char_boundary(value: &str, mut index: usize) -> usize {
    while index > 0 && !value.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_char_boundary(value: &str, mut index: usize) -> usize {
    while index < value.len() && !value.is_char_boundary(index) {
        index += 1;
    }
    index
}

fn normalize_command(command: &str) -> String {
    command
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim_matches('\n')
        .to_string()
}

fn history_group_storage_key(shell_kind: ShellKind) -> &'static str {
    match shell_kind {
        ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => "powershell",
        ShellKind::Cmd => "cmd",
        ShellKind::Bash => "bash",
        ShellKind::WslDefault => "wslDefault",
    }
}

fn same_history_group(left: ShellKind, right: ShellKind) -> bool {
    history_group_storage_key(left) == history_group_storage_key(right)
}

fn parse_shell_kind(value: &str) -> AppResult<ShellKind> {
    match value {
        "powerShell7" => Ok(ShellKind::PowerShell7),
        "windowsPowerShell" => Ok(ShellKind::WindowsPowerShell),
        "cmd" => Ok(ShellKind::Cmd),
        "bash" => Ok(ShellKind::Bash),
        "wslDefault" => Ok(ShellKind::WslDefault),
        _ => Err(AppErrorDto::new("storage.invalid_data", "Shell 类型无效")),
    }
}

fn provider_storage_key(provider: FileProviderKind) -> &'static str {
    match provider {
        FileProviderKind::Windows => "windows",
        FileProviderKind::Wsl => "wsl",
        FileProviderKind::Ssh => "ssh",
    }
}

fn parse_provider_kind(value: &str) -> AppResult<FileProviderKind> {
    match value {
        "windows" => Ok(FileProviderKind::Windows),
        "wsl" => Ok(FileProviderKind::Wsl),
        "ssh" => Ok(FileProviderKind::Ssh),
        _ => Err(AppErrorDto::new("storage.invalid_data", "文件系统类型无效")),
    }
}

fn invalid_row(error: sqlx::Error) -> AppErrorDto {
    tracing::error!(%error, "invalid database row");
    AppErrorDto::new("storage.invalid_data", "本地存储数据无效")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use tempfile::tempdir;

    use super::{Persistence, normalize_command, truncate_snapshot};
    use crate::contracts::{
        CommandBlock, CommandBlockState, SessionColor, ShellKind, TerminalPaneSnapshot,
        TerminalTabSnapshot, TerminalWorkspaceSnapshot,
    };
    use crate::infrastructure::protection::TestDataProtector;
    use crate::modules::file_browser::FileRecoveryRecord;

    #[test]
    fn truncation_preserves_utf8_boundaries() {
        let value = "终端".repeat(400_000);
        let (truncated, did_truncate) = truncate_snapshot(&value);
        assert!(did_truncate);
        assert!(truncated.len() <= 128 * 1024);
        assert!(truncated.contains("输出已截断"));
    }

    #[test]
    fn command_normalization_only_changes_line_endings() {
        assert_eq!(normalize_command("  Get-Item\r\n"), "  Get-Item");
        assert_eq!(normalize_command("A  B"), "A  B");
    }

    #[tokio::test]
    async fn workspace_and_block_round_trip() {
        let directory = tempdir().expect("test directory");
        let persistence = Persistence::for_test(
            &directory.path().join("test.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        assert!(persistence.is_available());

        let mut snapshot = TerminalWorkspaceSnapshot {
            schema_version: 1,
            active_tab_id: "tab-1".into(),
            file_tree_width: 320,
            tabs: vec![TerminalTabSnapshot {
                id: "tab-1".into(),
                title: "PowerShell".into(),
                custom_title: false,
                color: SessionColor::None,
                active_pane_id: "pane-1".into(),
                splits: None,
                split_ratio: 50,
                panes: vec![TerminalPaneSnapshot {
                    id: "pane-1".into(),
                    shell_kind: ShellKind::PowerShell7,
                    last_known_cwd: None,
                    local_asset_id: None,
                    terminal_asset_id: None,
                }],
            }],
        };
        for index in 2..=70 {
            let mut tab = snapshot.tabs[0].clone();
            tab.id = format!("tab-{index}");
            tab.active_pane_id = format!("extra-pane-{index}");
            tab.panes[0].id = tab.active_pane_id.clone();
            snapshot.tabs.push(tab);
        }
        snapshot.active_tab_id = "tab-70".into();
        persistence
            .save_workspace(&snapshot)
            .await
            .expect("save workspace");
        let restored = persistence
            .restore_workspace()
            .await
            .expect("restore workspace")
            .expect("workspace exists");
        assert_eq!(restored.active_tab_id, "tab-70");
        assert_eq!(restored.tabs.len(), 70);
        assert_eq!(restored.tabs[69].id, restored.active_tab_id);

        let mut mixed = restored;
        let tab = &mut mixed.tabs[0];
        for id in ["pane-2", "pane-3"] {
            tab.panes.push(TerminalPaneSnapshot {
                id: id.into(),
                ..tab.panes[0].clone()
            });
        }
        tab.splits = Some(vec![
            crate::contracts::TerminalSplit {
                source_id: "pane-1".into(),
                pane_id: "pane-2".into(),
                down: false,
                ratio: 40,
            },
            crate::contracts::TerminalSplit {
                source_id: "pane-2".into(),
                pane_id: "pane-3".into(),
                down: true,
                ratio: 65,
            },
        ]);
        persistence
            .save_workspace(&mixed)
            .await
            .expect("save mixed");
        let saved = persistence
            .restore_workspace()
            .await
            .expect("restore mixed")
            .expect("mixed layout");
        let splits = saved.tabs[0].splits.as_ref().expect("two dividers");
        assert_eq!(splits[0].ratio, 40);
        assert!(splits[1].down);
        mixed.tabs[0].splits.as_mut().unwrap()[1].source_id = "missing".into();
        assert!(persistence.save_workspace(&mixed).await.is_err());

        let block = CommandBlock {
            id: "block-1".into(),
            pane_id: "pane-1".into(),
            sequence: 1,
            shell_kind: ShellKind::PowerShell7,
            state: CommandBlockState::Succeeded,
            command: Some("Get-Location".into()),
            cwd: Some("C:\\Users\\Test".into()),
            started_at: "2026-01-01T00:00:00Z".into(),
            finished_at: Some("2026-01-01T00:00:01Z".into()),
            duration_ms: Some(1000),
            exit_code: Some(0),
            snapshot: Some("output".into()),
            truncated: false,
            request_id: "request-1".into(),
        };
        persistence
            .save_command_block(&block)
            .await
            .expect("save block");
        let blocks = persistence
            .list_command_blocks("pane-1", 200)
            .await
            .expect("list blocks");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].command.as_deref(), Some("Get-Location"));
        assert_eq!(blocks[0].snapshot, None);
        assert!(!blocks[0].truncated);

        persistence
            .save_recent_command(ShellKind::PowerShell7, "Get-Item")
            .await
            .expect("save PowerShell 7 command");
        persistence
            .save_recent_command(ShellKind::WindowsPowerShell, "Get-Item")
            .await
            .expect("share Windows PowerShell command");
        persistence
            .save_recent_command(ShellKind::Cmd, "Get-Item")
            .await
            .expect("keep CMD history separate");
        let recent = persistence
            .list_recent_commands()
            .await
            .expect("recent commands");
        assert_eq!(
            recent
                .iter()
                .filter(|item| item.command == "Get-Item")
                .count(),
            2
        );
        for index in 0..25 {
            persistence
                .save_recent_command(ShellKind::WslDefault, &format!("echo {index}"))
                .await
                .expect("save bounded WSL history");
        }
        let bounded_recent = persistence
            .list_recent_commands()
            .await
            .expect("list bounded history");
        assert_eq!(
            bounded_recent
                .iter()
                .filter(|item| item.shell_kind == ShellKind::WslDefault)
                .count(),
            20
        );

        let empty_workspace = TerminalWorkspaceSnapshot {
            schema_version: 1,
            active_tab_id: String::new(),
            file_tree_width: 320,
            tabs: Vec::new(),
        };
        persistence
            .save_workspace(&empty_workspace)
            .await
            .expect("save empty workspace");

        let recovery = FileRecoveryRecord {
            id: "recovery-1".into(),
            size_bytes: Some(42),
            is_directory: false,
            provider: crate::contracts::FileProviderKind::Wsl,
            root: PathBuf::from(r"\\wsl.localhost\Ubuntu\home\user"),
            original: PathBuf::from(r"\\wsl.localhost\Ubuntu\home\user\file.txt"),
            stored: PathBuf::from(
                r"\\wsl.localhost\Ubuntu\home\user\.tools-desktop-recovery\recovery-1-file.txt",
            ),
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        persistence
            .save_file_recovery(&recovery)
            .await
            .expect("save recovery");
        let recoveries = persistence
            .list_file_recoveries()
            .await
            .expect("list recoveries");
        assert_eq!(recoveries.len(), 1);
        assert_eq!(
            recoveries[0].display_path,
            recovery.original.to_string_lossy()
        );
        let restored = persistence
            .load_file_recovery(&recovery.id)
            .await
            .expect("load recovery")
            .expect("recovery exists");
        assert_eq!(restored.stored, recovery.stored);
        assert_eq!(restored.size_bytes, Some(42));
        assert!(!restored.is_directory);
        persistence
            .delete_file_recovery(&recovery.id)
            .await
            .expect("delete recovery");
        assert!(
            persistence
                .list_file_recoveries()
                .await
                .expect("list empty recoveries")
                .is_empty()
        );
    }
}
