use std::sync::Arc;

use crate::modules::ai::{
    domain::OAuthService,
    service::provider_oauth::{native::Grant, oauth_client},
};
use chrono::Utc;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::infrastructure::protection::DataProtector;
use crate::modules::ai::domain::{
    AiApiFormat, AiGeneralSettings, AiIcon, AiModel, AiModelCategory, AiModelConfig,
    AiModelPurpose, AiProvider, MAX_AI_MODELS, MAX_AI_PROVIDERS, UpdateAiGeneralSettingsRequest,
    validate_ai_general_settings,
};

#[derive(Clone)]
pub struct AiRepository {
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
}

pub struct AiProviderCredentials {
    pub provider: AiProvider,
    pub api_key: Zeroizing<String>,
    pub project: Option<String>,
}

pub struct AiModelInput<'a> {
    pub provider_id: &'a str,
    pub model_id: &'a str,
    pub display_name: &'a str,
    pub icon: Option<&'a AiIcon>,
    pub category: AiModelCategory,
    pub is_default: bool,
    pub config: &'a AiModelConfig,
}

impl AiRepository {
    pub fn from_persistence(persistence: &Persistence) -> Self {
        Self {
            pool: persistence.pool_handle(),
            protector: persistence.data_protector(),
        }
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地安全存储不可用"))
    }

    pub async fn get_general_settings(&self) -> AppResult<AiGeneralSettings> {
        let row = sqlx::query(
            "SELECT context_compression_max_tokens, updated_at FROM ai_general_settings WHERE id=1",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法读取 AI 通用设置")?;
        let max_tokens: i64 = row
            .try_get("context_compression_max_tokens")
            .app_error("ai.invalid_stored_config", "AI 通用设置无效")?;
        Ok(AiGeneralSettings {
            context_compression_max_tokens: u32::try_from(max_tokens)
                .map_err(|_| AppErrorDto::new("ai.invalid_stored_config", "AI 通用设置无效"))?,
            updated_at: row
                .try_get("updated_at")
                .app_error("ai.invalid_stored_config", "AI 通用设置无效")?,
        })
    }

    pub async fn update_general_settings(
        &self,
        request: &UpdateAiGeneralSettingsRequest,
    ) -> AppResult<AiGeneralSettings> {
        validate_ai_general_settings(request)?;
        sqlx::query(
            "UPDATE ai_general_settings SET context_compression_max_tokens=?, updated_at=? WHERE id=1",
        )
        .bind(request.context_compression_max_tokens)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool()?)
        .await
        .app_error("ai.storage_write_failed", "无法更新 AI 通用设置")?;
        self.get_general_settings().await
    }

    pub async fn list_providers(&self) -> AppResult<Vec<AiProvider>> {
        let rows = sqlx::query(
            "SELECT p.id, p.name, p.icon_json, p.base_url, p.api_format, p.oauth_service, p.model_prefix, p.created_at, p.updated_at, \
             COUNT(m.id) AS model_count, \
             COALESCE(MAX(CASE WHEN m.category <> 'image' THEN 1 ELSE 0 END), 0) \
               AS has_testable_model \
             FROM ai_providers p LEFT JOIN ai_models m ON m.provider_id = p.id \
             GROUP BY p.id ORDER BY p.name COLLATE NOCASE ASC",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法读取模型供应商")?;
        rows.iter().map(provider_from_row).collect()
    }

    pub async fn get_provider(&self, provider_id: &str) -> AppResult<AiProvider> {
        let row = sqlx::query(
            "SELECT p.id, p.name, p.icon_json, p.base_url, p.api_format, p.oauth_service, p.model_prefix, p.created_at, p.updated_at, \
             COUNT(m.id) AS model_count, \
             COALESCE(MAX(CASE WHEN m.category <> 'image' THEN 1 ELSE 0 END), 0) \
               AS has_testable_model \
             FROM ai_providers p LEFT JOIN ai_models m ON m.provider_id = p.id \
             WHERE p.id = ? GROUP BY p.id",
        )
        .bind(provider_id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法读取模型供应商")?
        .ok_or_else(|| AppErrorDto::new("ai.provider_not_found", "模型供应商不存在"))?;
        provider_from_row(&row)
    }

    pub async fn create_provider(
        &self,
        name: &str,
        icon: Option<&AiIcon>,
        base_url: &str,
        api_format: AiApiFormat,
        api_key: &str,
    ) -> AppResult<AiProvider> {
        self.insert_provider(name, icon, base_url, api_format, api_key, None)
            .await
    }

    pub(crate) async fn insert_provider(
        &self,
        name: &str,
        icon: Option<&AiIcon>,
        base_url: &str,
        api_format: AiApiFormat,
        api_key: &str,
        oauth: Option<(&str, Option<&str>)>,
    ) -> AppResult<AiProvider> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ai_providers")
            .fetch_one(self.pool()?)
            .await
            .app_error("ai.storage_read_failed", "无法检查模型供应商数量")?;
        if count >= MAX_AI_PROVIDERS {
            return Err(AppErrorDto::new(
                "ai.provider_limit",
                "模型供应商数量已达到上限",
            ));
        }
        self.ensure_provider_name_available(name, None).await?;
        let now = Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        let protected_key = self.protector.protect(api_key.as_bytes())?;
        sqlx::query(
            "INSERT INTO ai_providers \
             (id, name, icon_json, base_url, api_format, protected_api_key, oauth_service, model_prefix, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(name)
        .bind(serialize_icon(icon)?)
        .bind(base_url)
        .bind(api_format.as_storage_key())
        .bind(protected_key)
        .bind(oauth.map(|v| v.0))
        .bind(oauth.and_then(|v| v.1))
        .bind(&now)
        .bind(&now)
        .execute(self.pool()?)
        .await
        .app_error("ai.storage_write_failed", "无法创建模型供应商")?;
        self.get_provider(&id).await
    }

    pub async fn update_provider(
        &self,
        provider_id: &str,
        name: &str,
        icon: Option<&AiIcon>,
        base_url: &str,
        api_format: AiApiFormat,
        replacement_key: Option<&str>,
    ) -> AppResult<AiProvider> {
        self.get_provider(provider_id).await?;
        self.ensure_provider_name_available(name, Some(provider_id))
            .await?;
        let now = Utc::now().to_rfc3339();
        let result = if let Some(api_key) = replacement_key {
            let protected_key = self.protector.protect(api_key.as_bytes())?;
            sqlx::query(
                "UPDATE ai_providers SET name = ?, icon_json = ?, base_url = ?, api_format = ?, \
                 protected_api_key = ?, updated_at = ? WHERE id = ?",
            )
            .bind(name)
            .bind(serialize_icon(icon)?)
            .bind(base_url)
            .bind(api_format.as_storage_key())
            .bind(protected_key)
            .bind(&now)
            .bind(provider_id)
            .execute(self.pool()?)
            .await
        } else {
            sqlx::query(
                "UPDATE ai_providers SET name = ?, icon_json = ?, base_url = ?, api_format = ?, \
                 updated_at = ? WHERE id = ?",
            )
            .bind(name)
            .bind(serialize_icon(icon)?)
            .bind(base_url)
            .bind(api_format.as_storage_key())
            .bind(&now)
            .bind(provider_id)
            .execute(self.pool()?)
            .await
        };
        result.app_error("ai.storage_write_failed", "无法更新模型供应商")?;
        self.get_provider(provider_id).await
    }

    async fn ensure_provider_name_available(
        &self,
        name: &str,
        excluding_id: Option<&str>,
    ) -> AppResult<()> {
        let existing: Option<String> = match excluding_id {
            Some(id) => {
                sqlx::query_scalar(
                    "SELECT id FROM ai_providers WHERE name = ? COLLATE NOCASE AND id <> ?",
                )
                .bind(name)
                .bind(id)
                .fetch_optional(self.pool()?)
                .await
            }
            None => {
                sqlx::query_scalar("SELECT id FROM ai_providers WHERE name = ? COLLATE NOCASE")
                    .bind(name)
                    .fetch_optional(self.pool()?)
                    .await
            }
        }
        .app_error("ai.storage_read_failed", "无法检查供应商名称")?;
        if existing.is_some() {
            return Err(
                AppErrorDto::new("ai.provider_name_conflict", "供应商名称已存在")
                    .with_field("name"),
            );
        }
        Ok(())
    }

    pub(crate) async fn oauth_host(&self) -> AppResult<String> {
        sqlx::query("INSERT OR IGNORE INTO ai_oauth_host(singleton,host_id) VALUES(1,?)")
            .bind(format!("urn:uuid:{}", uuid::Uuid::new_v4()))
            .execute(self.pool()?)
            .await
            .app_error("ai.storage_write_failed", "无法登记 OAuth 主机")?;
        sqlx::query_scalar("SELECT host_id FROM ai_oauth_host WHERE singleton=1")
            .fetch_one(self.pool()?)
            .await
            .app_error("ai.storage_read_failed", "无法读取 OAuth 主机")
    }

    pub(crate) async fn save_authorization(
        &self,
        p: &AiProvider,
        name: &str,
        icon: Option<&AiIcon>,
        base: &str,
        format: AiApiFormat,
        secret: &str,
    ) -> AppResult<AiProvider> {
        let encrypted = self.protector.protect(secret.as_bytes())?;
        let mut tx = self
            .pool()?
            .begin()
            .await
            .app_error("ai.storage_write_failed", "无法保存授权")?;
        if let Some(prefix) = p.model_prefix.as_deref() {
            sqlx::query("UPDATE ai_models SET model_id=substr(model_id,length(?)+1) WHERE provider_id=? AND substr(model_id,1,length(?))=?")
                .bind(prefix).bind(&p.id).bind(prefix).bind(prefix).execute(&mut *tx).await.app_error("ai.storage_write_failed","旧模型 ID 转换冲突，未替换原授权")?;
        }
        let changed=sqlx::query("UPDATE ai_providers SET name=?,icon_json=?,base_url=?,api_format=?,protected_api_key=?,model_prefix=NULL,updated_at=? WHERE id=? AND updated_at=? AND oauth_service IS NOT NULL")
            .bind(name).bind(serialize_icon(icon)?).bind(base).bind(format.as_storage_key()).bind(encrypted).bind(Utc::now().to_rfc3339()).bind(&p.id).bind(&p.updated_at)
            .execute(&mut *tx).await.app_error("ai.storage_write_failed","保存授权失败")?;
        if changed.rows_affected() != 1 {
            return Err(AppErrorDto::new(
                "ai.oauth_changed",
                "授权记录已变更，请刷新后重试",
            ));
        }
        tx.commit()
            .await
            .app_error("ai.storage_write_failed", "无法提交授权")?;
        self.get_provider(&p.id).await
    }

    async fn secret(&self, id: &str) -> AppResult<Zeroizing<String>> {
        let encrypted: Vec<u8> =
            sqlx::query_scalar("SELECT protected_api_key FROM ai_providers WHERE id = ?")
                .bind(id)
                .fetch_one(self.pool()?)
                .await
                .app_error("ai.storage_read_failed", "无法读取凭据")?;
        String::from_utf8(self.protector.unprotect(&encrypted)?)
            .map(Zeroizing::new)
            .map_err(|_| AppErrorDto::new("ai.invalid_stored_key", "模型供应商凭据无效"))
    }
    pub(crate) async fn load_grant(&self, p: &AiProvider) -> AppResult<Grant> {
        let service = p
            .oauth_service
            .ok_or_else(|| AppErrorDto::new("ai.oauth_invalid", "授权方式无效"))?;
        if p.model_prefix.is_some() || service.api() != (p.base_url.as_str(), p.api_format) {
            return Err(AppErrorDto::new(
                "ai.oauth_reauth_required",
                "原授权需在供应商菜单重新登录，已停止访问旧地址",
            ));
        }
        Grant::decode(&self.secret(&p.id).await?, service)
    }
    pub async fn provider_credentials(
        &self,
        provider_id: &str,
    ) -> AppResult<AiProviderCredentials> {
        let mut provider = self.get_provider(provider_id).await?;
        if matches!(
            provider.oauth_service,
            None | Some(OAuthService::OpenRouter)
        ) {
            let api_key = self.secret(provider_id).await?;
            return Ok(AiProviderCredentials {
                provider,
                api_key,
                project: None,
            });
        }
        let mut grant = self.load_grant(&provider).await?;
        if grant.due() {
            // Refresh token rotation is single-flight across all repository handles.
            // No SQLite transaction is held across the network.
            static ROTATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
            let _guard = ROTATION.lock().await;
            provider = self.get_provider(provider_id).await?;
            grant = self.load_grant(&provider).await?;
            if grant.due() {
                grant.renew(&oauth_client()?).await?;
                let secret = grant.encode()?;
                provider = self
                    .save_authorization(
                        &provider,
                        &provider.name,
                        provider.icon.as_ref(),
                        &provider.base_url,
                        provider.api_format,
                        &secret,
                    )
                    .await?;
            }
        }
        Ok(AiProviderCredentials {
            provider,
            api_key: grant.token(),
            project: grant.project.clone(),
        })
    }

    pub async fn provider_delete_impact(&self, provider_id: &str) -> AppResult<(String, u32)> {
        let provider = self.get_provider(provider_id).await?;
        Ok((provider.name, provider.model_count))
    }

    pub async fn delete_provider(&self, provider_id: &str) -> AppResult<()> {
        let result = sqlx::query("DELETE FROM ai_providers WHERE id = ?")
            .bind(provider_id)
            .execute(self.pool()?)
            .await
            .app_error("ai.storage_write_failed", "无法删除模型供应商")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new(
                "ai.provider_not_found",
                "模型供应商不存在",
            ));
        }
        Ok(())
    }

    pub async fn list_models(&self) -> AppResult<Vec<AiModel>> {
        let rows = sqlx::query(
            "SELECT m.id, m.provider_id, p.name AS provider_name, p.icon_json AS provider_icon_json, \
             m.model_id, m.display_name, m.icon_json, \
             m.category, m.default_scope, m.sort_order, m.is_default, m.config_json, \
             m.created_at, m.updated_at FROM ai_models m \
             JOIN ai_providers p ON p.id = m.provider_id \
             ORDER BY m.default_scope ASC, m.sort_order ASC, m.created_at ASC",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法读取模型池")?;
        rows.iter().map(model_from_row).collect()
    }

    pub async fn get_model(&self, id: &str) -> AppResult<AiModel> {
        let row = sqlx::query(
            "SELECT m.id, m.provider_id, p.name AS provider_name, p.icon_json AS provider_icon_json, \
             m.model_id, m.display_name, m.icon_json, \
             m.category, m.default_scope, m.sort_order, m.is_default, m.config_json, \
             m.created_at, m.updated_at FROM ai_models m \
             JOIN ai_providers p ON p.id = m.provider_id WHERE m.id = ?",
        )
        .bind(id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法读取模型配置")?
        .ok_or_else(|| AppErrorDto::new("ai.model_not_found", "模型配置不存在"))?;
        model_from_row(&row)
    }

    pub async fn create_model(&self, input: AiModelInput<'_>) -> AppResult<AiModel> {
        self.get_provider(input.provider_id).await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ai_models")
            .fetch_one(self.pool()?)
            .await
            .app_error("ai.storage_read_failed", "无法检查模型数量")?;
        if count >= MAX_AI_MODELS {
            return Err(AppErrorDto::new("ai.model_limit", "模型池数量已达到上限"));
        }
        self.ensure_model_available(input.provider_id, input.model_id, None)
            .await?;
        let purpose = input.category.purpose();
        let sort_order: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM ai_models WHERE default_scope = ?",
        )
        .bind(purpose.as_storage_key())
        .fetch_one(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法计算模型排序")?;
        let config_json = serde_json::to_string(input.config)
            .app_error("ai.invalid_config", "模型配置无法序列化")?;
        let now = Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("ai.storage_write_failed", "无法创建模型配置")?;
        if input.is_default {
            clear_default(&mut transaction, purpose).await?;
        }
        sqlx::query(
            "INSERT INTO ai_models \
             (id, provider_id, model_id, display_name, icon_json, category, default_scope, sort_order, \
              is_default, config_json, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(input.provider_id)
        .bind(input.model_id)
        .bind(input.display_name)
        .bind(serialize_icon(input.icon)?)
        .bind(input.category.as_storage_key())
        .bind(purpose.as_storage_key())
        .bind(sort_order)
        .bind(i64::from(input.is_default))
        .bind(config_json)
        .bind(&now)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .app_error("ai.storage_write_failed", "无法创建模型配置")?;
        transaction
            .commit()
            .await
            .app_error("ai.storage_write_failed", "无法创建模型配置")?;
        self.get_model(&id).await
    }

    pub async fn update_model(&self, id: &str, update: AiModelInput<'_>) -> AppResult<AiModel> {
        let existing = self.get_model(id).await?;
        self.get_provider(update.provider_id).await?;
        self.ensure_model_available(update.provider_id, update.model_id, Some(id))
            .await?;
        let purpose = update.category.purpose();
        let sort_order = if purpose == existing.purpose {
            i64::from(existing.sort_order)
        } else {
            sqlx::query_scalar(
                "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM ai_models WHERE default_scope = ?",
            )
            .bind(purpose.as_storage_key())
            .fetch_one(self.pool()?)
            .await
            .app_error("ai.storage_read_failed", "无法计算模型排序")?
        };
        let config_json = serde_json::to_string(update.config)
            .app_error("ai.invalid_config", "模型配置无法序列化")?;
        let now = Utc::now().to_rfc3339();
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("ai.storage_write_failed", "无法更新模型配置")?;
        if update.is_default {
            clear_default(&mut transaction, purpose).await?;
        }
        sqlx::query(
            "UPDATE ai_models SET provider_id = ?, model_id = ?, display_name = ?, icon_json = ?, category = ?, \
             default_scope = ?, sort_order = ?, is_default = ?, config_json = ?, updated_at = ? \
             WHERE id = ?",
        )
        .bind(update.provider_id)
        .bind(update.model_id)
        .bind(update.display_name)
        .bind(serialize_icon(update.icon)?)
        .bind(update.category.as_storage_key())
        .bind(purpose.as_storage_key())
        .bind(sort_order)
        .bind(i64::from(update.is_default))
        .bind(config_json)
        .bind(&now)
        .bind(id)
        .execute(&mut *transaction)
        .await
        .app_error("ai.storage_write_failed", "无法更新模型配置")?;
        transaction
            .commit()
            .await
            .app_error("ai.storage_write_failed", "无法更新模型配置")?;
        self.normalize_scope_order(existing.purpose).await?;
        self.get_model(id).await
    }

    async fn ensure_model_available(
        &self,
        provider_id: &str,
        model_id: &str,
        excluding_id: Option<&str>,
    ) -> AppResult<()> {
        let existing: Option<String> =
            match excluding_id {
                Some(id) => sqlx::query_scalar(
                    "SELECT id FROM ai_models WHERE provider_id = ? AND model_id = ? AND id <> ?",
                )
                .bind(provider_id)
                .bind(model_id)
                .bind(id)
                .fetch_optional(self.pool()?)
                .await,
                None => {
                    sqlx::query_scalar(
                        "SELECT id FROM ai_models WHERE provider_id = ? AND model_id = ?",
                    )
                    .bind(provider_id)
                    .bind(model_id)
                    .fetch_optional(self.pool()?)
                    .await
                }
            }
            .app_error("ai.storage_read_failed", "无法检查模型配置")?;
        if existing.is_some() {
            return Err(
                AppErrorDto::new("ai.model_conflict", "该供应商的模型 ID 已存在")
                    .with_field("modelId"),
            );
        }
        Ok(())
    }

    pub async fn delete_model(&self, id: &str) -> AppResult<()> {
        let existing = self.get_model(id).await?;
        sqlx::query("DELETE FROM ai_models WHERE id = ?")
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("ai.storage_write_failed", "无法删除模型配置")?;
        self.normalize_scope_order(existing.purpose).await
    }

    pub async fn reorder_models(
        &self,
        purpose: AiModelPurpose,
        ordered_ids: &[String],
    ) -> AppResult<()> {
        let stored: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM ai_models WHERE default_scope = ? ORDER BY sort_order, created_at",
        )
        .bind(purpose.as_storage_key())
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法读取模型排序")?;
        let mut expected = stored.clone();
        let mut supplied = ordered_ids.to_vec();
        expected.sort();
        supplied.sort();
        supplied.dedup();
        if expected != supplied {
            return Err(AppErrorDto::new(
                "ai.invalid_reorder",
                "模型排序列表与当前场景不一致",
            ));
        }
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("ai.storage_write_failed", "无法更新模型排序")?;
        for (index, id) in ordered_ids.iter().enumerate() {
            let index = i64::try_from(index)
                .map_err(|_| AppErrorDto::new("ai.invalid_reorder", "模型排序数量无效"))?;
            sqlx::query("UPDATE ai_models SET sort_order = ?, updated_at = ? WHERE id = ?")
                .bind(index)
                .bind(Utc::now().to_rfc3339())
                .bind(id)
                .execute(&mut *transaction)
                .await
                .app_error("ai.storage_write_failed", "无法更新模型排序")?;
        }
        transaction
            .commit()
            .await
            .app_error("ai.storage_write_failed", "无法更新模型排序")?;
        Ok(())
    }

    async fn normalize_scope_order(&self, purpose: AiModelPurpose) -> AppResult<()> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM ai_models WHERE default_scope = ? ORDER BY sort_order, created_at",
        )
        .bind(purpose.as_storage_key())
        .fetch_all(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法读取模型排序")?;
        self.reorder_models(purpose, &ids).await
    }

    pub async fn resolve_model(
        &self,
        purpose: AiModelPurpose,
        configured_model_id: Option<&str>,
    ) -> AppResult<AiModel> {
        if let Some(id) = configured_model_id {
            let model = self.get_model(id).await?;
            if model.purpose != purpose {
                return Err(AppErrorDto::new(
                    "ai.model_category_mismatch",
                    "所选模型不能用于当前调用场景",
                ));
            }
            return Ok(model);
        }

        let row = sqlx::query(
            "SELECT m.id, m.provider_id, p.name AS provider_name, p.icon_json AS provider_icon_json, \
             m.model_id, m.display_name, m.icon_json, \
             m.category, m.default_scope, m.sort_order, m.is_default, m.config_json, \
             m.created_at, m.updated_at FROM ai_models m \
             JOIN ai_providers p ON p.id = m.provider_id \
             WHERE m.default_scope = ? \
             ORDER BY m.is_default DESC, m.sort_order ASC, m.created_at ASC LIMIT 1",
        )
        .bind(purpose.as_storage_key())
        .fetch_optional(self.pool()?)
        .await
        .app_error("ai.storage_read_failed", "无法解析场景默认模型")?
        .ok_or_else(|| AppErrorDto::new("ai.no_model_for_purpose", "当前场景没有可用模型"))?;
        model_from_row(&row)
    }
}

async fn clear_default(
    transaction: &mut Transaction<'_, Sqlite>,
    purpose: AiModelPurpose,
) -> AppResult<()> {
    sqlx::query("UPDATE ai_models SET is_default = 0 WHERE default_scope = ?")
        .bind(purpose.as_storage_key())
        .execute(&mut **transaction)
        .await
        .app_error("ai.storage_write_failed", "无法更新默认模型")?;
    Ok(())
}

fn provider_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<AiProvider> {
    let api_format: String = row.try_get("api_format").map_err(invalid_row)?;
    let model_count: i64 = row.try_get("model_count").map_err(invalid_row)?;
    let oauth_service = row
        .try_get::<Option<String>, _>("oauth_service")
        .map_err(invalid_row)?
        .map(|value| {
            serde_json::from_value(serde_json::Value::String(value))
                .map_err(|_| AppErrorDto::new("ai.invalid_stored_provider", "未知授权服务"))
        })
        .transpose()?;
    Ok(AiProvider {
        id: row.try_get("id").map_err(invalid_row)?,
        name: row.try_get("name").map_err(invalid_row)?,
        icon: icon_from_row(row, "icon_json")?,
        base_url: row.try_get("base_url").map_err(invalid_row)?,
        api_format: AiApiFormat::from_storage_key(&api_format)
            .ok_or_else(|| AppErrorDto::new("ai.invalid_stored_provider", "模型供应商协议无效"))?,
        oauth_service,
        model_prefix: row.try_get("model_prefix").map_err(invalid_row)?,
        has_api_key: oauth_service.is_none(),
        model_count: u32::try_from(model_count)
            .map_err(|_| AppErrorDto::new("ai.invalid_stored_provider", "模型供应商统计无效"))?,
        has_testable_model: row
            .try_get::<i64, _>("has_testable_model")
            .map_err(invalid_row)?
            != 0,
        created_at: row.try_get("created_at").map_err(invalid_row)?,
        updated_at: row.try_get("updated_at").map_err(invalid_row)?,
    })
}

fn model_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<AiModel> {
    let category_key: String = row.try_get("category").map_err(invalid_row)?;
    let category = AiModelCategory::from_storage_key(&category_key)
        .ok_or_else(|| AppErrorDto::new("ai.invalid_stored_model", "模型分类无效"))?;
    let stored_scope: String = row.try_get("default_scope").map_err(invalid_row)?;
    if stored_scope != category.purpose().as_storage_key() {
        return Err(AppErrorDto::new(
            "ai.invalid_stored_model",
            "模型使用场景无效",
        ));
    }
    let config_json: String = row.try_get("config_json").map_err(invalid_row)?;
    let config: AiModelConfig =
        serde_json::from_str(&config_json).app_error("ai.invalid_stored_model", "模型配置无效")?;
    let sort_order: i64 = row.try_get("sort_order").map_err(invalid_row)?;
    Ok(AiModel {
        id: row.try_get("id").map_err(invalid_row)?,
        provider_id: row.try_get("provider_id").map_err(invalid_row)?,
        provider_name: row.try_get("provider_name").map_err(invalid_row)?,
        provider_icon: icon_from_row(row, "provider_icon_json")?,
        model_id: row.try_get("model_id").map_err(invalid_row)?,
        display_name: row.try_get("display_name").map_err(invalid_row)?,
        icon: icon_from_row(row, "icon_json")?,
        category,
        purpose: category.purpose(),
        sort_order: u32::try_from(sort_order)
            .map_err(|_| AppErrorDto::new("ai.invalid_stored_model", "模型排序无效"))?,
        is_default: row.try_get::<i64, _>("is_default").map_err(invalid_row)? != 0,
        config,
        created_at: row.try_get("created_at").map_err(invalid_row)?,
        updated_at: row.try_get("updated_at").map_err(invalid_row)?,
    })
}

fn serialize_icon(icon: Option<&AiIcon>) -> AppResult<Option<String>> {
    icon.map(serde_json::to_string)
        .transpose()
        .app_error("ai.invalid_icon", "图标配置无法序列化")
}

fn icon_from_row(row: &sqlx::sqlite::SqliteRow, column: &str) -> AppResult<Option<AiIcon>> {
    let encoded: Option<String> = row.try_get(column).map_err(invalid_row)?;
    encoded
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .app_error("ai.invalid_stored_icon", "图标配置无效")
}

fn invalid_row(error: sqlx::Error) -> AppErrorDto {
    tracing::error!(%error, "invalid AI storage row");
    AppErrorDto::new("ai.invalid_stored_data", "本地 AI 配置数据无效")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tempfile::TempDir;

    use super::*;
    use crate::infrastructure::database::Persistence;
    use crate::infrastructure::protection::{DataProtector, TestDataProtector};

    async fn repository() -> (TempDir, AiRepository) {
        let directory = tempfile::tempdir().expect("tempdir");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("ai.sqlite"), protector).await;
        let repository = AiRepository::from_persistence(&persistence);
        (directory, repository)
    }

    #[tokio::test]
    async fn general_settings_use_default_and_validate_updates() {
        let (_directory, repository) = repository().await;

        let defaults = repository
            .get_general_settings()
            .await
            .expect("default general settings");
        assert_eq!(defaults.context_compression_max_tokens, 8_000);

        let updated = repository
            .update_general_settings(&UpdateAiGeneralSettingsRequest {
                context_compression_max_tokens: 4_096,
            })
            .await
            .expect("update general settings");
        assert_eq!(updated.context_compression_max_tokens, 4_096);
        assert_eq!(
            repository
                .get_general_settings()
                .await
                .expect("persisted general settings")
                .context_compression_max_tokens,
            4_096
        );

        let error = repository
            .update_general_settings(&UpdateAiGeneralSettingsRequest {
                context_compression_max_tokens: 255,
            })
            .await
            .expect_err("out-of-range general setting must be rejected");
        assert_eq!(error.code, "ai.invalid_context_compression_max_tokens");
    }

    #[tokio::test]
    async fn provider_secret_is_protected_and_never_returned() {
        let (_directory, repository) = repository().await;
        let provider = repository
            .create_provider(
                "测试",
                None,
                "https://example.com/v1",
                AiApiFormat::Responses,
                "secret-value",
            )
            .await
            .expect("create provider");
        assert!(provider.has_api_key);
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT protected_api_key FROM ai_providers WHERE id = ?")
                .bind(&provider.id)
                .fetch_one(repository.pool().expect("pool"))
                .await
                .expect("read protected key");
        assert_ne!(raw, b"secret-value");
        assert_eq!(
            &*repository
                .provider_credentials(&provider.id)
                .await
                .expect("credentials")
                .api_key,
            "secret-value"
        );

        let updated = repository
            .update_provider(
                &provider.id,
                "测试更新",
                None,
                "https://example.com/openai/v1",
                AiApiFormat::ChatCompletions,
                Some("replacement-secret"),
            )
            .await
            .expect("update provider");
        assert_eq!(updated.name, "测试更新");
        assert_eq!(updated.api_format, AiApiFormat::ChatCompletions);
        assert_eq!(
            repository.list_providers().await.expect("providers").len(),
            1
        );
        assert_eq!(
            &*repository
                .provider_credentials(&provider.id)
                .await
                .expect("updated credentials")
                .api_key,
            "replacement-secret"
        );
    }

    #[tokio::test]
    async fn provider_and_model_icons_round_trip_together() {
        let (_directory, repository) = repository().await;
        let provider_icon = AiIcon {
            source: crate::modules::ai::domain::AiIconSource::Lobe,
            value: "OpenAI".into(),
        };
        let model_icon = AiIcon {
            source: crate::modules::ai::domain::AiIconSource::Svg,
            value: "<svg></svg>".into(),
        };
        let provider = repository
            .create_provider(
                "图标供应商",
                Some(&provider_icon),
                "https://example.com/v1",
                AiApiFormat::Responses,
                "secret-value",
            )
            .await
            .expect("create provider with icon");
        let model = repository
            .create_model(AiModelInput {
                provider_id: &provider.id,
                model_id: "icon-model",
                display_name: "Icon Model",
                icon: Some(&model_icon),
                category: AiModelCategory::Text,
                is_default: false,
                config: &AiModelConfig::default(),
            })
            .await
            .expect("create model with icon");

        assert_eq!(provider.icon, Some(provider_icon.clone()));
        assert_eq!(model.provider_icon, Some(provider_icon));
        assert_eq!(model.icon, Some(model_icon));
    }

    #[tokio::test]
    async fn defaults_are_unique_per_purpose_and_provider_delete_cascades() {
        let (_directory, repository) = repository().await;
        let first = repository
            .create_provider(
                "A",
                None,
                "https://a.example/v1",
                AiApiFormat::Responses,
                "key-a",
            )
            .await
            .expect("provider A");
        let second = repository
            .create_provider(
                "B",
                None,
                "https://b.example/v1",
                AiApiFormat::ChatCompletions,
                "key-b",
            )
            .await
            .expect("provider B");
        let mut config = AiModelConfig::default();
        let a = repository
            .create_model(AiModelInput {
                provider_id: &first.id,
                model_id: "a-text",
                display_name: "A Text",
                icon: None,
                category: AiModelCategory::Text,
                is_default: true,
                config: &config,
            })
            .await
            .expect("model A");
        config.capabilities.supports_vision = true;
        let b = repository
            .create_model(AiModelInput {
                provider_id: &second.id,
                model_id: "b-vision",
                display_name: "B Vision",
                icon: None,
                category: AiModelCategory::Multimodal,
                is_default: true,
                config: &config,
            })
            .await
            .expect("model B");
        assert!(
            !repository
                .get_model(&a.id)
                .await
                .expect("model A refreshed")
                .is_default
        );
        assert!(
            repository
                .get_model(&b.id)
                .await
                .expect("model B refreshed")
                .is_default
        );
        repository
            .delete_provider(&second.id)
            .await
            .expect("delete provider");
        assert!(repository.get_model(&b.id).await.is_err());
    }

    #[tokio::test]
    async fn duplicate_provider_model_is_rejected_and_dimensions_are_normalized() {
        let (_directory, repository) = repository().await;
        let provider = repository
            .create_provider(
                "A",
                None,
                "https://a.example/v1",
                AiApiFormat::Responses,
                "key",
            )
            .await
            .expect("provider");
        let mut config = AiModelConfig {
            embedding_dimensions: vec![1536, 768, 1536],
            ..Default::default()
        };
        crate::modules::ai::domain::validate_model_input(
            "embed",
            "Embed",
            AiModelCategory::Embedding,
            &mut config,
        )
        .expect("valid config");
        let model = repository
            .create_model(AiModelInput {
                provider_id: &provider.id,
                model_id: "embed",
                display_name: "Embed",
                icon: None,
                category: AiModelCategory::Embedding,
                is_default: false,
                config: &config,
            })
            .await
            .expect("model");
        assert_eq!(model.config.embedding_dimensions, vec![768, 1536]);
        assert!(
            repository
                .get_provider(&provider.id)
                .await
                .expect("provider with embedding model")
                .has_testable_model
        );
        assert!(
            repository
                .create_model(AiModelInput {
                    provider_id: &provider.id,
                    model_id: "embed",
                    display_name: "Again",
                    icon: None,
                    category: AiModelCategory::Embedding,
                    is_default: false,
                    config: &config,
                })
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn reorder_is_scope_complete_and_default_fallback_uses_first_model() {
        let (_directory, repository) = repository().await;
        let provider = repository
            .create_provider(
                "A",
                None,
                "https://a.example/v1",
                AiApiFormat::Responses,
                "key",
            )
            .await
            .expect("provider");
        let config = AiModelConfig::default();
        let first = repository
            .create_model(AiModelInput {
                provider_id: &provider.id,
                model_id: "first",
                display_name: "First",
                icon: None,
                category: AiModelCategory::Text,
                is_default: false,
                config: &config,
            })
            .await
            .expect("first model");
        let second = repository
            .create_model(AiModelInput {
                provider_id: &provider.id,
                model_id: "second",
                display_name: "Second",
                icon: None,
                category: AiModelCategory::Text,
                is_default: false,
                config: &config,
            })
            .await
            .expect("second model");

        assert!(
            repository
                .reorder_models(AiModelPurpose::Chat, std::slice::from_ref(&first.id))
                .await
                .is_err()
        );
        repository
            .reorder_models(AiModelPurpose::Chat, &[second.id.clone(), first.id.clone()])
            .await
            .expect("reorder models");
        assert_eq!(
            repository
                .resolve_model(AiModelPurpose::Chat, None)
                .await
                .expect("fallback model")
                .id,
            second.id
        );
    }
}
