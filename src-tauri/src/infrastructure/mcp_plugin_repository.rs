use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::{
    error::{AppErrorDto, AppResult, ResultExt},
    infrastructure::{database::Persistence, protection::DataProtector},
    modules::mcp_plugins::domain::{
        McpCapabilitySnapshot, McpInstallKind, McpPluginListFilter, McpPluginPage, McpPluginSource,
        McpPluginSummary, McpPluginTestResult, McpPluginTestStatus, McpTransportKind,
        StoredInstallSpec, invalid_stored_data, validate_plugin_id,
    },
};

const MAX_STORED_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_PROTECTED_SECRETS_BYTES: usize = 512 * 1024;
const MAX_PLAINTEXT_SECRETS_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub struct McpPluginRepository {
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
    blocking_slots: Arc<Semaphore>,
}

#[derive(Clone)]
pub(crate) struct McpPluginRecord {
    pub id: String,
    pub market_identifier: String,
    pub canonical_name: String,
    pub display_name: String,
    pub description: String,
    pub icon: Option<String>,
    pub source: McpPluginSource,
    pub repository_url: Option<String>,
    pub version: String,
    pub install_kind: McpInstallKind,
    pub transport: McpTransportKind,
    pub install_spec: StoredInstallSpec,
    pub config: BTreeMap<String, String>,
    pub secrets: BTreeMap<String, String>,
    pub artifact_path: Option<String>,
    pub enabled: bool,
    pub test_status: McpPluginTestStatus,
    pub last_tested_at: Option<String>,
    pub last_latency_ms: Option<u64>,
    pub last_error_code: Option<String>,
    pub last_error_message: Option<String>,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub protocol_version: Option<String>,
    pub capabilities: McpCapabilitySnapshot,
    pub created_at: String,
    pub updated_at: String,
}

pub(crate) struct NewMcpPluginRecord {
    pub id: String,
    pub market_identifier: String,
    pub canonical_name: String,
    pub display_name: String,
    pub description: String,
    pub icon: Option<String>,
    pub source: McpPluginSource,
    pub repository_url: Option<String>,
    pub version: String,
    pub install_kind: McpInstallKind,
    pub transport: McpTransportKind,
    pub install_spec: StoredInstallSpec,
    pub config: BTreeMap<String, String>,
    pub secrets: BTreeMap<String, String>,
    pub artifact_path: Option<String>,
}

impl McpPluginRepository {
    pub fn from_persistence(persistence: &Persistence, blocking_slots: Arc<Semaphore>) -> Self {
        Self {
            pool: persistence.pool_handle(),
            protector: persistence.data_protector(),
            blocking_slots,
        }
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool.as_ref().ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.storage_unavailable", "MCP 插件安全存储不可用")
        })
    }

    pub(crate) async fn market_installations(
        &self,
        ids: Vec<String>,
    ) -> AppResult<std::collections::BTreeMap<String, String>> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT market_identifier,id FROM mcp_plugins WHERE market_identifier IN (",
        );
        let mut values = query.separated(",");
        for id in ids {
            values.push_bind(id);
        }
        query.push(")");
        let rows = query
            .build_query_as::<(String, String)>()
            .fetch_all(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_read_failed", "读取安装状态失败")?;
        Ok(rows.into_iter().collect())
    }

    pub(crate) async fn count(&self) -> AppResult<usize> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mcp_plugins")
            .fetch_one(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?;
        usize::try_from(count).map_err(|_| invalid_stored_data())
    }

    pub(crate) async fn find_by_market_identifier(
        &self,
        market_identifier: &str,
    ) -> AppResult<Option<McpPluginRecord>> {
        let row = sqlx::query("SELECT * FROM mcp_plugins WHERE market_identifier = ?")
            .bind(market_identifier)
            .fetch_optional(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?;
        match row {
            Some(row) => self.decode_row(row).await.map(Some),
            None => Ok(None),
        }
    }

    pub(crate) async fn find_registry_service(
        &self,
        name: &str,
    ) -> AppResult<Option<McpPluginRecord>> {
        let row = sqlx::query("SELECT * FROM mcp_plugins WHERE canonical_name = ? AND source IN ('officialRegistry', 'curated') ORDER BY created_at, id LIMIT 1")
            .bind(name).fetch_optional(self.pool()?).await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?;
        match row {
            Some(row) => self.decode_row(row).await.map(Some),
            None => Ok(None),
        }
    }

    pub(crate) async fn display_name(&self, id: &str) -> AppResult<Option<String>> {
        sqlx::query_scalar("SELECT display_name FROM mcp_plugins WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件名称")
    }

    pub(crate) async fn get(&self, id: &str) -> AppResult<McpPluginRecord> {
        let row = sqlx::query("SELECT * FROM mcp_plugins WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?
            .ok_or_else(|| AppErrorDto::new("mcp_plugin.not_found", "MCP 插件不存在"))?;
        self.decode_row(row).await
    }

    pub(crate) async fn enabled_ids(&self) -> AppResult<Vec<String>> {
        sqlx::query_scalar("SELECT id FROM mcp_plugins WHERE enabled=1 ORDER BY id")
            .fetch_all(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取已启用的 MCP 服务")
    }

    pub(crate) async fn list_page(
        &self,
        query: &str,
        filter: McpPluginListFilter,
        page: u16,
        page_size: u16,
    ) -> AppResult<McpPluginPage> {
        const COUNT_SQL: &str = "SELECT COUNT(*) FROM mcp_plugins \
             WHERE (?1 = '' OR instr(lower(display_name), ?1) > 0 \
             OR instr(lower(canonical_name), ?1) > 0 OR instr(lower(description), ?1) > 0) \
             AND (?2 = 'all' \
             OR (?2 = 'enabled' AND enabled = 1) \
             OR (?2 = 'disabled' AND enabled = 0) \
             OR (?2 = 'failed' AND test_status IN ('failed', 'authRequired')) \
             OR (?2 = 'local' AND install_kind != 'remote') \
             OR (?2 = 'remote' AND install_kind = 'remote'))";
        const SELECT_SQL: &str = "SELECT id, market_identifier, canonical_name, display_name, description, icon, \
             source, version, install_kind, transport, enabled, test_status, last_tested_at, \
             last_latency_ms, created_at AS installed_at, updated_at, \
             COALESCE(json_array_length(capability_snapshot_json, '$.tools'), -1) AS tool_count, \
             COALESCE(json_array_length(capability_snapshot_json, '$.prompts'), -1) AS prompt_count, \
             COALESCE(json_array_length(capability_snapshot_json, '$.resources'), -1) AS resource_count, \
             COALESCE(json_array_length(capability_snapshot_json, '$.resourceTemplates'), 0) AS resource_template_count \
             FROM mcp_plugins \
             WHERE (?1 = '' OR instr(lower(display_name), ?1) > 0 \
             OR instr(lower(canonical_name), ?1) > 0 OR instr(lower(description), ?1) > 0) \
             AND (?2 = 'all' \
             OR (?2 = 'enabled' AND enabled = 1) \
             OR (?2 = 'disabled' AND enabled = 0) \
             OR (?2 = 'failed' AND test_status IN ('failed', 'authRequired')) \
             OR (?2 = 'local' AND install_kind != 'remote') \
             OR (?2 = 'remote' AND install_kind = 'remote')) \
             ORDER BY created_at DESC, id ASC LIMIT ?3 OFFSET ?4";
        let filter = match filter {
            McpPluginListFilter::All => "all",
            McpPluginListFilter::Enabled => "enabled",
            McpPluginListFilter::Disabled => "disabled",
            McpPluginListFilter::Failed => "failed",
            McpPluginListFilter::Local => "local",
            McpPluginListFilter::Remote => "remote",
        };
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?;
        let total: i64 = sqlx::query_scalar(COUNT_SQL)
            .bind(query)
            .bind(filter)
            .fetch_one(&mut *transaction)
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?;
        let total_count = u16::try_from(total).map_err(|_| invalid_stored_data())?;
        let total_pages = total_count.div_ceil(page_size).max(1);
        let current_page = page.min(total_pages);
        let offset = i64::from(current_page.saturating_sub(1)) * i64::from(page_size);
        let rows = sqlx::query(SELECT_SQL)
            .bind(query)
            .bind(filter)
            .bind(i64::from(page_size))
            .bind(offset)
            .fetch_all(&mut *transaction)
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?;
        transaction
            .commit()
            .await
            .app_error("mcp_plugin.storage_read_failed", "无法读取 MCP 插件")?;
        let items = rows
            .into_iter()
            .map(decode_summary_row)
            .collect::<AppResult<Vec<_>>>()?;
        Ok(McpPluginPage {
            items,
            current_page,
            page_size,
            total_count,
            total_pages,
        })
    }

    pub(crate) async fn insert(&self, record: NewMcpPluginRecord) -> AppResult<McpPluginRecord> {
        validate_new_record(&record)?;
        let now = Utc::now().to_rfc3339();
        let spec = serde_json::to_string(&record.install_spec)
            .app_error("mcp_plugin.storage_serialize_failed", "无法保存 MCP 插件")?;
        let config = serde_json::to_string(&record.config)
            .app_error("mcp_plugin.storage_serialize_failed", "无法保存 MCP 插件")?;
        let protected_secrets = self.protect_secrets(&record.secrets).await?;
        sqlx::query(
            "INSERT INTO mcp_plugins (id, market_identifier, canonical_name, display_name, \
             description, icon, source, repository_url, version, install_kind, transport, \
             install_spec_json, config_json, protected_secrets, artifact_path, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&record.id)
        .bind(&record.market_identifier)
        .bind(&record.canonical_name)
        .bind(&record.display_name)
        .bind(&record.description)
        .bind(&record.icon)
        .bind(record.source.storage_key())
        .bind(&record.repository_url)
        .bind(&record.version)
        .bind(record.install_kind.storage_key())
        .bind(record.transport.storage_key())
        .bind(spec)
        .bind(config)
        .bind(protected_secrets)
        .bind(&record.artifact_path)
        .bind(&now)
        .bind(&now)
        .execute(self.pool()?)
        .await
        .map_err(|error| {
            tracing::error!(%error, "failed to insert MCP plugin");
            if error.to_string().contains("UNIQUE constraint failed") {
                AppErrorDto::new("mcp_plugin.already_installed", "该 MCP 服务已经安装")
            } else if error.to_string().contains("mcp_plugins_limit") {
                AppErrorDto::new(
                    "mcp_plugin.install_limit",
                    "已安装的 MCP 插件达到数量上限",
                )
            } else {
                AppErrorDto::new("mcp_plugin.storage_write_failed", "无法保存 MCP 插件")
            }
        })?;
        self.get(&record.id).await
    }

    pub(crate) async fn replace_agent_timeouts(
        &self,
        id: &str,
        spec: &StoredInstallSpec,
    ) -> AppResult<McpPluginRecord> {
        let encoded = serde_json::to_string(spec)
            .app_error("mcp_plugin.storage_serialize_failed", "无法保存 MCP 时限")?;
        sqlx::query("UPDATE mcp_plugins SET install_spec_json=?, updated_at=? WHERE id=?")
            .bind(encoded)
            .bind(Utc::now().to_rfc3339())
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_write_failed", "无法保存 MCP 时限")?;
        self.get(id).await
    }

    pub(crate) async fn replace_configuration(
        &self,
        id: &str,
        spec: &StoredInstallSpec,
        config: &BTreeMap<String, String>,
        secrets: &BTreeMap<String, String>,
        result: &McpPluginTestResult,
    ) -> AppResult<McpPluginRecord> {
        validate_test_result(result)?;
        let encoded_spec = serde_json::to_string(spec)
            .app_error("mcp_plugin.storage_serialize_failed", "无法保存 MCP 插件")?;
        let config = serde_json::to_string(config)
            .app_error("mcp_plugin.storage_serialize_failed", "无法保存 MCP 插件")?;
        let protected_secrets = self.protect_secrets(secrets).await?;
        let capabilities = serde_json::to_string(&result.capabilities)
            .app_error("mcp_plugin.storage_serialize_failed", "无法保存 MCP 插件")?;
        sqlx::query(
            "UPDATE mcp_plugins SET install_spec_json = ?, config_json = ?, protected_secrets = ?, test_status = ?, \
             last_tested_at = ?, last_latency_ms = ?, last_error_code = ?, last_error_message = ?, \
             server_name = ?, server_version = ?, protocol_version = ?, capability_snapshot_json = ?, \
             updated_at = ? WHERE id = ?",
        )
        .bind(encoded_spec)
        .bind(config)
        .bind(protected_secrets)
        .bind(result.status.storage_key())
        .bind(&result.tested_at)
        .bind(i64::try_from(result.latency_ms).unwrap_or(i64::MAX))
        .bind(&result.error_code)
        .bind(&result.error_message)
        .bind(&result.server_name)
        .bind(&result.server_version)
        .bind(&result.protocol_version)
        .bind(capabilities)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(self.pool()?)
        .await
        .app_error("mcp_plugin.storage_write_failed", "无法保存 MCP 插件")?;
        self.get(id).await
    }

    pub(crate) async fn save_test_result(
        &self,
        id: &str,
        result: &McpPluginTestResult,
    ) -> AppResult<McpPluginRecord> {
        validate_test_result(result)?;
        let capabilities = serde_json::to_string(&result.capabilities).app_error(
            "mcp_plugin.storage_serialize_failed",
            "无法保存 MCP 测试结果",
        )?;
        sqlx::query(
            "UPDATE mcp_plugins SET test_status = ?, last_tested_at = ?, last_latency_ms = ?, \
             last_error_code = ?, last_error_message = ?, server_name = ?, server_version = ?, \
             protocol_version = ?, capability_snapshot_json = ?, updated_at = ? WHERE id = ?",
        )
        .bind(result.status.storage_key())
        .bind(&result.tested_at)
        .bind(i64::try_from(result.latency_ms).unwrap_or(i64::MAX))
        .bind(&result.error_code)
        .bind(&result.error_message)
        .bind(&result.server_name)
        .bind(&result.server_version)
        .bind(&result.protocol_version)
        .bind(capabilities)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(self.pool()?)
        .await
        .app_error("mcp_plugin.storage_write_failed", "无法保存 MCP 测试结果")?;
        self.get(id).await
    }

    pub(crate) async fn set_enabled(&self, id: &str, enabled: bool) -> AppResult<McpPluginRecord> {
        let changed =
            sqlx::query("UPDATE mcp_plugins SET enabled = ?, updated_at = ? WHERE id = ?")
                .bind(if enabled { 1_i64 } else { 0_i64 })
                .bind(Utc::now().to_rfc3339())
                .bind(id)
                .execute(self.pool()?)
                .await
                .app_error("mcp_plugin.storage_write_failed", "无法更新 MCP 插件状态")?
                .rows_affected();
        if changed == 0 {
            return Err(AppErrorDto::new("mcp_plugin.not_found", "MCP 插件不存在"));
        }
        self.get(id).await
    }

    pub(crate) async fn replace_secrets(
        &self,
        id: &str,
        secrets: &BTreeMap<String, String>,
    ) -> AppResult<McpPluginRecord> {
        let protected = self.protect_secrets(secrets).await?;
        let changed = sqlx::query(
            "UPDATE mcp_plugins SET protected_secrets = ?, updated_at = ? WHERE id = ?",
        )
        .bind(protected)
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(self.pool()?)
        .await
        .app_error("mcp_plugin.storage_write_failed", "无法保存 MCP 凭据")?
        .rows_affected();
        if changed == 0 {
            return Err(AppErrorDto::new("mcp_plugin.not_found", "MCP 插件不存在"));
        }
        self.get(id).await
    }

    pub(crate) async fn delete(&self, id: &str) -> AppResult<()> {
        let changed = sqlx::query("DELETE FROM mcp_plugins WHERE id = ?")
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("mcp_plugin.storage_write_failed", "无法卸载 MCP 插件")?
            .rows_affected();
        if changed == 0 {
            return Err(AppErrorDto::new("mcp_plugin.not_found", "MCP 插件不存在"));
        }
        Ok(())
    }

    async fn protect_secrets(&self, secrets: &BTreeMap<String, String>) -> AppResult<Vec<u8>> {
        let plaintext = Zeroizing::new(
            serde_json::to_vec(secrets)
                .app_error("mcp_plugin.storage_serialize_failed", "无法保护 MCP 凭据")?,
        );
        if plaintext.len() > MAX_PLAINTEXT_SECRETS_BYTES {
            return Err(AppErrorDto::new(
                "mcp_plugin.credential_limit",
                "MCP 凭据超过安全上限",
            ));
        }
        let permit = self.blocking_permit().await?;
        let protector = Arc::clone(&self.protector);
        let protected = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            protector.protect(&plaintext)
        })
        .await
        .map_err(|_| {
            AppErrorDto::new(
                "mcp_plugin.credential_protection_failed",
                "无法保护 MCP 凭据",
            )
        })?
        .map_err(|error| {
            tracing::error!(error_code = %error.code, "failed to protect MCP credentials");
            AppErrorDto::new(
                "mcp_plugin.credential_protection_failed",
                "无法保护 MCP 凭据",
            )
        })?;
        if protected.len() > MAX_PROTECTED_SECRETS_BYTES {
            return Err(AppErrorDto::new(
                "mcp_plugin.credential_limit",
                "MCP 凭据超过安全上限",
            ));
        }
        Ok(protected)
    }

    async fn blocking_permit(&self) -> AppResult<tokio::sync::OwnedSemaphorePermit> {
        self.blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| {
                AppErrorDto::new("mcp_plugin.storage_unavailable", "MCP 插件安全存储不可用")
            })
    }

    async fn decode_row(&self, row: sqlx::sqlite::SqliteRow) -> AppResult<McpPluginRecord> {
        let protected: Vec<u8> = row
            .try_get("protected_secrets")
            .map_err(|_| invalid_stored_data())?;
        if protected.len() > MAX_PROTECTED_SECRETS_BYTES {
            return Err(invalid_stored_data());
        }
        let permit = self.blocking_permit().await?;
        let protector = Arc::clone(&self.protector);
        let plaintext = Zeroizing::new(
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                protector.unprotect(&protected)
            })
            .await
            .map_err(|_| invalid_stored_data())?
            .map_err(|_| invalid_stored_data())?,
        );
        if plaintext.len() > MAX_PLAINTEXT_SECRETS_BYTES {
            return Err(invalid_stored_data());
        }
        let secrets = serde_json::from_slice(&plaintext).map_err(|_| invalid_stored_data())?;
        let install_spec_json = row
            .try_get::<&str, _>("install_spec_json")
            .map_err(|_| invalid_stored_data())?;
        let config_json = row
            .try_get::<&str, _>("config_json")
            .map_err(|_| invalid_stored_data())?;
        let capabilities_json = row
            .try_get::<&str, _>("capability_snapshot_json")
            .map_err(|_| invalid_stored_data())?;
        if [install_spec_json, config_json, capabilities_json]
            .iter()
            .any(|value| value.len() > MAX_STORED_JSON_BYTES)
        {
            return Err(invalid_stored_data());
        }
        let install_spec =
            serde_json::from_str(install_spec_json).map_err(|_| invalid_stored_data())?;
        let config = serde_json::from_str(config_json).map_err(|_| invalid_stored_data())?;
        let capabilities =
            serde_json::from_str(capabilities_json).map_err(|_| invalid_stored_data())?;
        let latency: Option<i64> = row
            .try_get("last_latency_ms")
            .map_err(|_| invalid_stored_data())?;
        let record = McpPluginRecord {
            id: row.try_get("id").map_err(|_| invalid_stored_data())?,
            market_identifier: row
                .try_get("market_identifier")
                .map_err(|_| invalid_stored_data())?,
            canonical_name: row
                .try_get("canonical_name")
                .map_err(|_| invalid_stored_data())?,
            display_name: row
                .try_get("display_name")
                .map_err(|_| invalid_stored_data())?,
            description: row
                .try_get("description")
                .map_err(|_| invalid_stored_data())?,
            icon: row.try_get("icon").map_err(|_| invalid_stored_data())?,
            source: McpPluginSource::from_storage(
                row.try_get("source").map_err(|_| invalid_stored_data())?,
            )?,
            repository_url: row
                .try_get("repository_url")
                .map_err(|_| invalid_stored_data())?,
            version: row.try_get("version").map_err(|_| invalid_stored_data())?,
            install_kind: McpInstallKind::from_storage(
                row.try_get("install_kind")
                    .map_err(|_| invalid_stored_data())?,
            )?,
            transport: McpTransportKind::from_storage(
                row.try_get("transport")
                    .map_err(|_| invalid_stored_data())?,
            )?,
            install_spec,
            config,
            secrets,
            artifact_path: row
                .try_get("artifact_path")
                .map_err(|_| invalid_stored_data())?,
            enabled: row
                .try_get::<i64, _>("enabled")
                .map_err(|_| invalid_stored_data())?
                == 1,
            test_status: McpPluginTestStatus::from_storage(
                row.try_get("test_status")
                    .map_err(|_| invalid_stored_data())?,
            )?,
            last_tested_at: row
                .try_get("last_tested_at")
                .map_err(|_| invalid_stored_data())?,
            last_latency_ms: latency
                .map(u64::try_from)
                .transpose()
                .map_err(|_| invalid_stored_data())?,
            last_error_code: row
                .try_get("last_error_code")
                .map_err(|_| invalid_stored_data())?,
            last_error_message: row
                .try_get("last_error_message")
                .map_err(|_| invalid_stored_data())?,
            server_name: row
                .try_get("server_name")
                .map_err(|_| invalid_stored_data())?,
            server_version: row
                .try_get("server_version")
                .map_err(|_| invalid_stored_data())?,
            protocol_version: row
                .try_get("protocol_version")
                .map_err(|_| invalid_stored_data())?,
            capabilities,
            created_at: row
                .try_get("created_at")
                .map_err(|_| invalid_stored_data())?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|_| invalid_stored_data())?,
        };
        validate_decoded_record(&record)?;
        Ok(record)
    }
}

fn decode_summary_row(row: sqlx::sqlite::SqliteRow) -> AppResult<McpPluginSummary> {
    let id: String = row.try_get("id").map_err(|_| invalid_stored_data())?;
    let market_identifier: String = row
        .try_get("market_identifier")
        .map_err(|_| invalid_stored_data())?;
    let canonical_name: String = row
        .try_get("canonical_name")
        .map_err(|_| invalid_stored_data())?;
    let name: String = row
        .try_get("display_name")
        .map_err(|_| invalid_stored_data())?;
    let description: String = row
        .try_get("description")
        .map_err(|_| invalid_stored_data())?;
    let icon: Option<String> = row.try_get("icon").map_err(|_| invalid_stored_data())?;
    let version: String = row.try_get("version").map_err(|_| invalid_stored_data())?;
    let enabled = match row
        .try_get::<i64, _>("enabled")
        .map_err(|_| invalid_stored_data())?
    {
        0 => false,
        1 => true,
        _ => return Err(invalid_stored_data()),
    };
    let last_tested_at: Option<String> = row
        .try_get("last_tested_at")
        .map_err(|_| invalid_stored_data())?;
    let latency: Option<i64> = row
        .try_get("last_latency_ms")
        .map_err(|_| invalid_stored_data())?;
    let updated_at: String = row
        .try_get("updated_at")
        .map_err(|_| invalid_stored_data())?;
    let installed_at: String = row
        .try_get("installed_at")
        .map_err(|_| invalid_stored_data())?;
    if validate_plugin_id(&id).is_err()
        || market_identifier.is_empty()
        || market_identifier.len() > 256
        || !market_identifier.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
        || !bounded_required(&canonical_name, 512)
        || !bounded_required(&name, 512)
        || description.len() > 16 * 1024
        || description.contains('\0')
        || !bounded_optional(&icon, 4096)
        || !bounded_required(&version, 128)
        || last_tested_at
            .as_deref()
            .is_some_and(|value| chrono::DateTime::parse_from_rfc3339(value).is_err())
        || chrono::DateTime::parse_from_rfc3339(&installed_at).is_err()
        || chrono::DateTime::parse_from_rfc3339(&updated_at).is_err()
    {
        return Err(invalid_stored_data());
    }
    Ok(McpPluginSummary {
        id,
        market_identifier,
        canonical_name,
        name,
        description,
        icon,
        source: McpPluginSource::from_storage(
            row.try_get("source").map_err(|_| invalid_stored_data())?,
        )?,
        version,
        install_kind: McpInstallKind::from_storage(
            row.try_get("install_kind")
                .map_err(|_| invalid_stored_data())?,
        )?,
        transport: McpTransportKind::from_storage(
            row.try_get("transport")
                .map_err(|_| invalid_stored_data())?,
        )?,
        enabled,
        test_status: McpPluginTestStatus::from_storage(
            row.try_get("test_status")
                .map_err(|_| invalid_stored_data())?,
        )?,
        last_tested_at,
        last_latency_ms: latency
            .map(u64::try_from)
            .transpose()
            .map_err(|_| invalid_stored_data())?,
        tool_count: u16::try_from(
            row.try_get::<i64, _>("tool_count")
                .map_err(|_| invalid_stored_data())?,
        )
        .map_err(|_| invalid_stored_data())?,
        installed_at,
        prompt_count: u16::try_from(
            row.try_get::<i64, _>("prompt_count")
                .map_err(|_| invalid_stored_data())?,
        )
        .map_err(|_| invalid_stored_data())?,
        resource_count: u16::try_from(
            row.try_get::<i64, _>("resource_count")
                .map_err(|_| invalid_stored_data())?,
        )
        .map_err(|_| invalid_stored_data())?,
        resource_template_count: u16::try_from(
            row.try_get::<i64, _>("resource_template_count")
                .map_err(|_| invalid_stored_data())?,
        )
        .map_err(|_| invalid_stored_data())?,
        updated_at,
    })
}

fn validate_new_record(record: &NewMcpPluginRecord) -> AppResult<()> {
    validate_common_record_fields(
        &record.id,
        &record.market_identifier,
        &record.canonical_name,
        &record.display_name,
        &record.description,
        record.icon.as_deref(),
        record.repository_url.as_deref(),
        &record.version,
        record.install_kind,
        record.transport,
        &record.install_spec,
        &record.config,
        &record.secrets,
        record.artifact_path.as_deref(),
    )
}

fn validate_decoded_record(record: &McpPluginRecord) -> AppResult<()> {
    validate_common_record_fields(
        &record.id,
        &record.market_identifier,
        &record.canonical_name,
        &record.display_name,
        &record.description,
        record.icon.as_deref(),
        record.repository_url.as_deref(),
        &record.version,
        record.install_kind,
        record.transport,
        &record.install_spec,
        &record.config,
        &record.secrets,
        record.artifact_path.as_deref(),
    )?;
    record
        .capabilities
        .validate()
        .map_err(|_| invalid_stored_data())?;
    if record
        .last_tested_at
        .as_deref()
        .is_some_and(|value| chrono::DateTime::parse_from_rfc3339(value).is_err())
        || chrono::DateTime::parse_from_rfc3339(&record.created_at).is_err()
        || chrono::DateTime::parse_from_rfc3339(&record.updated_at).is_err()
        || !bounded_optional(&record.last_error_code, 256)
        || !bounded_optional(&record.last_error_message, 4096)
        || !bounded_optional(&record.server_name, 512)
        || !bounded_optional(&record.server_version, 512)
        || !bounded_optional(&record.protocol_version, 128)
    {
        return Err(invalid_stored_data());
    }
    Ok(())
}

fn validate_test_result(result: &McpPluginTestResult) -> AppResult<()> {
    result.capabilities.validate()?;
    if chrono::DateTime::parse_from_rfc3339(&result.tested_at).is_err()
        || result.latency_ms > i64::MAX as u64
        || !bounded_optional(&result.server_name, 512)
        || !bounded_optional(&result.server_version, 512)
        || !bounded_optional(&result.protocol_version, 128)
        || !bounded_optional(&result.warning, 4096)
        || !bounded_optional(&result.error_code, 256)
        || !bounded_optional(&result.error_message, 4096)
    {
        return Err(AppErrorDto::new(
            "mcp_plugin.test_result_invalid",
            "MCP 服务返回的测试结果无效",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_common_record_fields(
    id: &str,
    market_identifier: &str,
    canonical_name: &str,
    display_name: &str,
    description: &str,
    icon: Option<&str>,
    repository_url: Option<&str>,
    version: &str,
    install_kind: McpInstallKind,
    transport: McpTransportKind,
    install_spec: &StoredInstallSpec,
    config: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
    artifact_path: Option<&str>,
) -> AppResult<()> {
    if validate_plugin_id(id).is_err()
        || market_identifier.is_empty()
        || market_identifier.len() > 256
        || !market_identifier.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
        || !bounded_required(canonical_name, 512)
        || !bounded_required(display_name, 512)
        || description.len() > 16 * 1024
        || !bounded_optional_str(icon, 4096)
        || !bounded_optional_str(repository_url, 4096)
        || !bounded_required(version, 128)
        || artifact_path.is_some_and(|value| value.is_empty() || value.len() > 32 * 1024)
        || matches!(
            install_kind,
            McpInstallKind::Remote | McpInstallKind::Docker
        ) && artifact_path.is_some()
        || matches!(install_kind, McpInstallKind::Npm | McpInstallKind::Mcpb)
            && artifact_path.is_none()
    {
        return Err(invalid_stored_data());
    }
    install_spec
        .validate(install_kind, transport, config, secrets)
        .map_err(|_| invalid_stored_data())
}

fn bounded_required(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn bounded_optional(value: &Option<String>, max: usize) -> bool {
    bounded_optional_str(value.as_deref(), max)
}

fn bounded_optional_str(value: Option<&str>, max: usize) -> bool {
    value.is_none_or(|value| value.len() <= max && !value.chars().any(char::is_control))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::infrastructure::{
        database::Persistence,
        protection::{DataProtector, TestDataProtector},
    };
    use crate::modules::mcp_plugins::domain::{
        McpConfigField, McpConfigFieldKind, StoredLaunchSpec,
    };

    struct CountingProtector {
        unprotects: Arc<AtomicUsize>,
    }

    impl DataProtector for CountingProtector {
        fn protect(&self, plaintext: &[u8]) -> AppResult<Vec<u8>> {
            Ok(plaintext.iter().map(|byte| byte ^ 0xA5).collect())
        }

        fn unprotect(&self, ciphertext: &[u8]) -> AppResult<Vec<u8>> {
            self.unprotects.fetch_add(1, Ordering::Relaxed);
            Ok(ciphertext.iter().map(|byte| byte ^ 0xA5).collect())
        }

        fn is_available(&self) -> bool {
            true
        }
    }

    fn remote_record(id: &str) -> NewMcpPluginRecord {
        NewMcpPluginRecord {
            id: id.into(),
            market_identifier: "example".into(),
            canonical_name: "io.example/server".into(),
            display_name: "Example".into(),
            description: "test".into(),
            icon: None,
            source: McpPluginSource::OfficialRegistry,
            repository_url: Some("https://github.com/example/server".into()),
            version: "1.2.3".into(),
            install_kind: McpInstallKind::Remote,
            transport: McpTransportKind::StreamableHttp,
            install_spec: StoredInstallSpec {
                agent_timeouts: Default::default(),
                schema_version: 1,
                fields: vec![McpConfigField {
                    id: "TOKEN".into(),
                    label: "Token".into(),
                    description: None,
                    kind: McpConfigFieldKind::Secret,
                    path_kind: None,
                    required: true,
                    secret: true,
                    advanced: false,
                    default_value: None,
                    placeholder: None,
                    choices: Vec::new(),
                }],
                transport: McpTransportKind::StreamableHttp,
                launch: StoredLaunchSpec::Remote {
                    url: "https://mcp.example.com/mcp".into(),
                    headers: BTreeMap::new(),
                },
                oauth_supported: false,
            },
            config: BTreeMap::new(),
            secrets: BTreeMap::from([("TOKEN".into(), "not-plaintext".into())]),
            artifact_path: None,
        }
    }

    #[tokio::test]
    async fn mcp_agent_timeouts_save_reopen_and_clear_without_changing_credentials() {
        let (_dir, persistence, repository) = test_repository().await;
        let plugin = repository.insert(remote_record("timeout-fixture")).await.unwrap();
        let mut spec = plugin.install_spec;
        assert_eq!(spec.agent_timeouts.startup().as_secs(), 30);
        assert_eq!(spec.agent_timeouts.call().as_secs(), 60);
        spec.agent_timeouts.startup_seconds = std::num::NonZeroU32::new(91);
        spec.agent_timeouts.call_seconds = std::num::NonZeroU32::new(143);
        repository.replace_agent_timeouts("timeout-fixture", &spec).await.unwrap();
        let reopened = McpPluginRepository::from_persistence(&persistence, Arc::new(Semaphore::new(4)));
        let item = reopened.get("timeout-fixture").await.unwrap();
        assert_eq!(item.install_spec.agent_timeouts.startup().as_secs(), 91);
        assert_eq!(item.install_spec.agent_timeouts.call().as_secs(), 143);
        assert_eq!(item.secrets["TOKEN"], "not-plaintext");
        spec.agent_timeouts = Default::default();
        let restored = reopened.replace_agent_timeouts("timeout-fixture", &spec).await.unwrap();
        assert_eq!(restored.install_spec.agent_timeouts.startup().as_secs(), 30);
        assert_eq!(restored.install_spec.agent_timeouts.call().as_secs(), 60);
    }

    async fn test_repository() -> (tempfile::TempDir, Persistence, McpPluginRepository) {
        let directory = tempfile::tempdir().expect("temporary directory");
        let persistence = Persistence::for_test(
            &directory.path().join("mcp.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let repository =
            McpPluginRepository::from_persistence(&persistence, Arc::new(Semaphore::new(4)));
        (directory, persistence, repository)
    }

    #[tokio::test]
    async fn secrets_are_protected_and_crud_round_trips() {
        let (directory, persistence, repository) = test_repository().await;
        let record = remote_record("plugin-1");
        repository.insert(record).await.expect("insert");
        let loaded = repository.get("plugin-1").await.expect("load");
        assert_eq!(
            loaded.secrets.get("TOKEN").map(String::as_str),
            Some("not-plaintext")
        );
        let database = std::fs::read(directory.path().join("mcp.sqlite3")).expect("database bytes");
        assert!(
            !database
                .windows(b"not-plaintext".len())
                .any(|part| part == b"not-plaintext")
        );
        repository
            .set_enabled("plugin-1", true)
            .await
            .expect("enable test record");
        let tested = repository
            .save_test_result(
                "plugin-1",
                &McpPluginTestResult {
                    status: McpPluginTestStatus::Failed,
                    tested_at: Utc::now().to_rfc3339(),
                    latency_ms: 12,
                    server_name: None,
                    server_version: None,
                    protocol_version: None,
                    warning: None,
                    error_code: Some("mcp_plugin.connection_failed".into()),
                    error_message: Some("无法连接 MCP 服务".into()),
                    capabilities: McpCapabilitySnapshot::default(),
                },
            )
            .await
            .expect("save explicit failed test");
        assert!(
            tested.enabled,
            "explicit tests must not silently disable a plugin"
        );
        repository.delete("plugin-1").await.expect("delete");
        assert!(repository.get("plugin-1").await.is_err());
        persistence.close().await;
    }

    #[tokio::test]
    async fn corrupt_transport_and_duplicate_market_records_are_rejected() {
        let (_directory, persistence, repository) = test_repository().await;
        repository
            .insert(remote_record("plugin-1"))
            .await
            .expect("insert first record");

        let duplicate = match repository.insert(remote_record("plugin-2")).await {
            Ok(_) => panic!("market identifier must be unique"),
            Err(error) => error,
        };
        assert_eq!(duplicate.code, "mcp_plugin.already_installed");

        sqlx::query("UPDATE mcp_plugins SET transport = 'stdio' WHERE id = 'plugin-1'")
            .execute(repository.pool().expect("test pool"))
            .await
            .expect("corrupt stored transport");
        let corrupted = match repository.get("plugin-1").await {
            Ok(_) => panic!("transport mismatch must be rejected"),
            Err(error) => error,
        };
        assert_eq!(corrupted.code, "mcp_plugin.invalid_stored_data");
        persistence.close().await;
    }

    #[tokio::test]
    async fn team_mcp_selection_follows_enabled_services() {
        use crate::{modules::mcp_plugins::McpPluginService, tasks::TaskRegistry};
        let (directory, persistence, repository) = test_repository().await;
        let service = McpPluginService::new(
            repository.clone(),
            TaskRegistry::default(),
            directory.path(),
        )
        .unwrap();
        for id in ["plugin-1", "plugin-2"] {
            let mut record = remote_record(id);
            record.market_identifier = id.to_string();
            repository.insert(record).await.unwrap();
            repository.set_enabled(id, true).await.unwrap();
        }
        assert_eq!(
            service.team_plugin_ids(None).await.unwrap(),
            ["plugin-1", "plugin-2"]
        );
        assert!(service.team_plugin_ids(Some(&[])).await.unwrap().is_empty());
        let selected = ["plugin-1".into(), "unknown".into()];
        assert_eq!(
            service.team_plugin_ids(Some(&selected)).await.unwrap(),
            ["plugin-1"]
        );
        repository.set_enabled("plugin-1", false).await.unwrap();
        assert!(
            service
                .team_plugin_ids(Some(&selected))
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(service.team_plugin_ids(None).await.unwrap(), ["plugin-2"]);
        persistence.close().await;
    }

    #[tokio::test]
    async fn summary_pagination_filters_in_sql_without_decrypting_credentials() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let unprotects = Arc::new(AtomicUsize::new(0));
        let persistence = Persistence::for_test(
            &directory.path().join("mcp.sqlite3"),
            Arc::new(CountingProtector {
                unprotects: Arc::clone(&unprotects),
            }),
        )
        .await;
        let repository =
            McpPluginRepository::from_persistence(&persistence, Arc::new(Semaphore::new(4)));
        repository
            .insert(remote_record("plugin-1"))
            .await
            .expect("insert record");
        unprotects.store(0, Ordering::Relaxed);

        let page = repository
            .list_page("example", McpPluginListFilter::Disabled, 2, 50)
            .await
            .expect("summary page");
        assert_eq!(page.current_page, 1);
        assert_eq!(page.total_count, 1);
        assert_eq!(page.items[0].id, "plugin-1");
        assert_eq!(unprotects.load(Ordering::Relaxed), 0);
        persistence.close().await;
    }

    #[tokio::test]
    async fn summaries_include_all_capability_counts_and_accept_legacy_snapshots() {
        let (_directory, persistence, repository) = test_repository().await;
        repository
            .insert(remote_record("plugin-1"))
            .await
            .expect("insert");
        for include_templates in [false, true] {
            let mut snapshot = serde_json::json!({
                "tools": [{"name": "tool"}],
                "prompts": [{"name": "prompt-1"}, {"name": "prompt-2"}],
                "resources": [{"name": "resource", "uri": "test://resource"}]
            });
            if include_templates {
                snapshot["resourceTemplates"] = serde_json::json!([
                    {"name": "template", "uri": "test://{id}"}
                ]);
            }
            sqlx::query(
                "UPDATE mcp_plugins SET capability_snapshot_json = ? WHERE id = 'plugin-1'",
            )
            .bind(snapshot.to_string())
            .execute(repository.pool().expect("pool"))
            .await
            .expect("store snapshot");
            let page = repository
                .list_page("", McpPluginListFilter::All, 1, 50)
                .await
                .expect("list");
            let summary = &page.items[0];
            assert_eq!(summary.tool_count, 1);
            assert_eq!(summary.prompt_count, 2);
            assert_eq!(summary.resource_count, 1);
            assert_eq!(
                summary.resource_template_count,
                u16::from(include_templates)
            );
            let detail = repository.get("plugin-1").await.expect("read snapshot");
            assert_eq!(
                detail.capabilities.resource_templates.len(),
                usize::from(include_templates)
            );
        }
        persistence.close().await;
    }

    #[tokio::test]
    async fn summary_order_stays_stable_when_a_connection_test_updates_a_plugin() {
        let (_directory, persistence, repository) = test_repository().await;
        let mut older = remote_record("plugin-older");
        older.market_identifier = "example-older".into();
        repository.insert(older).await.expect("insert older record");

        let mut newer = remote_record("plugin-newer");
        newer.market_identifier = "example-newer".into();
        repository.insert(newer).await.expect("insert newer record");

        sqlx::query(
            "UPDATE mcp_plugins SET created_at = CASE id \
             WHEN 'plugin-older' THEN '2026-09-09T00:00:00Z' \
             WHEN 'plugin-newer' THEN '2026-09-10T00:00:00Z' END",
        )
        .execute(repository.pool().expect("test pool"))
        .await
        .expect("set deterministic install times");

        let before = repository
            .list_page("", McpPluginListFilter::All, 1, 50)
            .await
            .expect("list before connection test");
        assert_eq!(
            before
                .items
                .iter()
                .map(|plugin| plugin.id.as_str())
                .collect::<Vec<_>>(),
            vec!["plugin-newer", "plugin-older"]
        );
        assert_eq!(before.items[0].installed_at, "2026-09-10T00:00:00Z");

        repository
            .save_test_result(
                "plugin-older",
                &McpPluginTestResult {
                    status: McpPluginTestStatus::Healthy,
                    tested_at: Utc::now().to_rfc3339(),
                    latency_ms: 8,
                    server_name: Some("Example".into()),
                    server_version: Some("1.0.0".into()),
                    protocol_version: Some("2025-06-18".into()),
                    warning: None,
                    error_code: None,
                    error_message: None,
                    capabilities: McpCapabilitySnapshot::default(),
                },
            )
            .await
            .expect("save connection test");

        let after = repository
            .list_page("", McpPluginListFilter::All, 1, 50)
            .await
            .expect("list after connection test");
        assert_eq!(
            after
                .items
                .iter()
                .map(|plugin| plugin.id.as_str())
                .collect::<Vec<_>>(),
            vec!["plugin-newer", "plugin-older"]
        );
        assert_eq!(after.items[1].installed_at, "2026-09-09T00:00:00Z");
        persistence.close().await;
    }
}
