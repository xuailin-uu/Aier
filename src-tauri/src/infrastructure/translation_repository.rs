use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::credential_tests::CredentialTests;
use crate::infrastructure::database::Persistence;
use crate::infrastructure::protection::DataProtector;
use crate::modules::translation::domain::{
    TranslationCredentialChange, TranslationCredentialField, TranslationCredentialFieldConfig,
    TranslationCredentialValueChange, TranslationProviderConfig, TranslationProviderKind,
    TranslationProviderTestStatus, TranslationSettings, UpdateTranslationPreferencesRequest,
    UpdateTranslationProviderRequest, configuration_status, provider_capabilities,
    required_credential_fields, validate_credential_value, validate_preferences,
};

const CREDENTIAL_BUNDLE_VERSION: u8 = 1;
const MAX_TEST_ERROR_BYTES: usize = 512;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TranslationCredentialBundle {
    version: u8,
    values: BTreeMap<String, String>,
}

impl Drop for TranslationCredentialBundle {
    fn drop(&mut self) {
        for value in self.values.values_mut() {
            value.zeroize();
        }
    }
}

impl TranslationCredentialBundle {
    fn empty() -> Self {
        Self {
            version: CREDENTIAL_BUNDLE_VERSION,
            values: BTreeMap::new(),
        }
    }

    pub fn value(&self, field: TranslationCredentialField) -> AppResult<&str> {
        self.values
            .get(field.as_storage_key())
            .map(String::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppErrorDto::new("translation.credentials_missing", "翻译供应商凭证不完整")
            })
    }

    fn is_complete(&self, provider: TranslationProviderKind) -> bool {
        required_credential_fields(provider).iter().all(|field| {
            self.values
                .get(field.as_storage_key())
                .is_some_and(|value| !value.is_empty())
        })
    }

    fn insert(&mut self, field: TranslationCredentialField, value: String) {
        self.values
            .insert(field.as_storage_key().to_string(), value);
    }

    fn remove(&mut self, field: TranslationCredentialField) {
        if let Some(mut value) = self.values.remove(field.as_storage_key()) {
            value.zeroize();
        }
    }

    fn apply(
        &mut self,
        provider: TranslationProviderKind,
        changes: &[TranslationCredentialChange],
    ) -> AppResult<()> {
        let mut seen = HashSet::new();
        for change in changes {
            if !seen.insert(change.field) {
                return Err(AppErrorDto::new(
                    "translation.duplicate_credential_field",
                    "同一凭证字段不能重复提交",
                )
                .with_field(change.field.as_storage_key()));
            }
            if !required_credential_fields(provider).contains(&change.field) {
                return Err(AppErrorDto::new(
                    "translation.invalid_credential_field",
                    "该供应商不支持此凭证字段",
                )
                .with_field(change.field.as_storage_key()));
            }
        }

        for change in changes {
            match &change.value_change {
                TranslationCredentialValueChange::Replace { value } => self.insert(
                    change.field,
                    validate_credential_value(provider, change.field, value)?,
                ),
                TranslationCredentialValueChange::Clear => self.remove(change.field),
            }
        }
        Ok(())
    }

    pub(crate) fn serialized(&self) -> AppResult<Zeroizing<Vec<u8>>> {
        serde_json::to_vec(self).map(Zeroizing::new).app_error(
            "translation.credential_serialization_failed",
            "无法序列化翻译供应商凭证",
        )
    }

    fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

pub struct TranslationProviderCredentials {
    pub provider: TranslationProviderKind,
    pub bundle: TranslationCredentialBundle,
}

#[derive(Clone)]
pub struct TranslationRepository {
    pub(crate) drafts: CredentialTests<TranslationProviderKind>,
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
}

impl TranslationRepository {
    pub fn from_persistence(persistence: &Persistence) -> Self {
        Self {
            drafts: CredentialTests::new(),
            pool: persistence.pool_handle(),
            protector: persistence.data_protector(),
        }
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地安全存储不可用"))
    }

    pub async fn get_settings(&self) -> AppResult<TranslationSettings> {
        let rows = sqlx::query(
            "SELECT provider, protected_credentials, enabled, test_status, last_tested_at, \
             last_test_latency_ms, last_test_error, updated_at FROM translation_providers \
             ORDER BY CASE provider WHEN 'tencent' THEN 0 WHEN 'baidu' THEN 1 \
             WHEN 'youdao' THEN 2 ELSE 3 END",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error("translation.storage_read_failed", "无法读取翻译供应商配置")?;
        let providers = rows
            .iter()
            .map(|row| self.provider_from_row(row))
            .collect::<AppResult<Vec<_>>>()?;

        let row = sqlx::query(
            "SELECT default_provider, default_target_language, request_timeout_ms, \
             auto_detect_source, fallback_enabled, updated_at \
             FROM translation_settings WHERE id = 1",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error("translation.storage_read_failed", "无法读取默认翻译设置")?;
        let default_key: Option<String> = row
            .try_get("default_provider")
            .app_error("translation.invalid_stored_config", "翻译配置无效")?;
        Ok(TranslationSettings {
            providers,
            default_provider: default_key.as_deref().map(provider_kind).transpose()?,
            default_target_language: row
                .try_get("default_target_language")
                .app_error("translation.invalid_stored_config", "翻译配置无效")?,
            request_timeout_ms: integer_field(&row, "request_timeout_ms")?,
            auto_detect_source: boolean_field(&row, "auto_detect_source")?,
            fallback_enabled: boolean_field(&row, "fallback_enabled")?,
            updated_at: row
                .try_get("updated_at")
                .app_error("translation.invalid_stored_config", "翻译配置无效")?,
        })
    }

    pub async fn update_provider(
        &self,
        request: &UpdateTranslationProviderRequest,
    ) -> AppResult<TranslationSettings> {
        let pool = self.pool()?;
        let mut transaction = pool
            .begin()
            .await
            .app_error("translation.storage_write_failed", "无法更新翻译供应商配置")?;
        let row = sqlx::query(
            "SELECT protected_credentials, test_status FROM translation_providers WHERE provider = ?",
        )
        .bind(request.provider.as_storage_key())
        .fetch_one(&mut *transaction)
        .await
        .app_error(
            "translation.storage_read_failed",
            "无法读取翻译供应商凭证",
        )?;
        let protected: Option<Vec<u8>> = row
            .try_get("protected_credentials")
            .app_error("translation.invalid_stored_config", "翻译供应商凭证无效")?;
        let mut bundle = self.bundle_from_protected(protected.as_deref())?;
        bundle.apply(request.provider, &request.credential_changes)?;
        let changed = !request.credential_changes.is_empty();
        let configured = bundle.is_complete(request.provider);
        let stored_status = test_status(&row, "test_status")?;
        if request.enabled
            && (!configured || changed || stored_status != TranslationProviderTestStatus::Success)
        {
            return Err(AppErrorDto::new(
                "translation.provider_not_verified",
                "请先完整保存凭证并通过测试，再启用该翻译供应商",
            ));
        }
        let now = Utc::now().to_rfc3339();
        if changed {
            let bytes = bundle.serialized()?;
            let protected = if bundle.is_empty() {
                None
            } else {
                Some(self.protector.protect(&bytes)?)
            };
            let receipt = self.drafts.take(request.provider, &bytes);
            sqlx::query(
                "UPDATE translation_providers SET protected_credentials = ?, enabled = 0, \
                 test_status = ?, last_tested_at = ?, last_test_latency_ms = ?, \
                 last_test_error = NULL, updated_at = ? WHERE provider = ?",
            )
            .bind(protected)
            .bind(if receipt.is_some() {
                "success"
            } else {
                "untested"
            })
            .bind(receipt.as_ref().map(|r| r.tested_at.as_str()))
            .bind(receipt.as_ref().map(|r| r.latency_ms))
            .bind(&now)
            .bind(request.provider.as_storage_key())
            .execute(&mut *transaction)
            .await
            .app_error("translation.storage_write_failed", "无法保存翻译供应商凭证")?;
            clear_default(&mut transaction, request.provider).await?;
        } else {
            sqlx::query(
                "UPDATE translation_providers SET enabled = ?, updated_at = ? WHERE provider = ?",
            )
            .bind(request.enabled)
            .bind(&now)
            .bind(request.provider.as_storage_key())
            .execute(&mut *transaction)
            .await
            .app_error("translation.storage_write_failed", "无法更新翻译供应商状态")?;
            if !request.enabled {
                clear_default(&mut transaction, request.provider).await?;
            }
        }
        touch_settings(&mut transaction, &now).await?;
        transaction
            .commit()
            .await
            .app_error("translation.storage_write_failed", "无法提交翻译供应商配置")?;
        self.get_settings().await
    }

    pub async fn update_preferences(
        &self,
        request: &UpdateTranslationPreferencesRequest,
    ) -> AppResult<TranslationSettings> {
        validate_preferences(request)?;
        let pool = self.pool()?;
        let mut transaction = pool
            .begin()
            .await
            .app_error("translation.storage_write_failed", "无法更新默认翻译设置")?;
        if let Some(provider) = request.default_provider {
            let row = sqlx::query(
                "SELECT protected_credentials, enabled, test_status \
                 FROM translation_providers WHERE provider = ?",
            )
            .bind(provider.as_storage_key())
            .fetch_one(&mut *transaction)
            .await
            .app_error("translation.storage_read_failed", "无法检查默认翻译供应商")?;
            let protected: Option<Vec<u8>> = row
                .try_get("protected_credentials")
                .app_error("translation.invalid_stored_config", "翻译配置无效")?;
            let bundle = self.bundle_from_protected(protected.as_deref())?;
            if !bundle.is_complete(provider)
                || !boolean_field(&row, "enabled")?
                || test_status(&row, "test_status")? != TranslationProviderTestStatus::Success
            {
                return Err(AppErrorDto::new(
                    "translation.default_provider_not_eligible",
                    "默认翻译供应商必须已配置、测试成功并启用",
                )
                .with_field("defaultProvider"));
            }
            let capabilities = provider_capabilities(provider);
            if !capabilities.supports_target(request.default_target_language.trim()) {
                return Err(AppErrorDto::new(
                    "translation.unsupported_target_language",
                    "默认翻译供应商不支持该目标语言",
                )
                .with_field("defaultTargetLanguage"));
            }
            if request.auto_detect_source && !capabilities.supports_auto_detect {
                return Err(AppErrorDto::new(
                    "translation.auto_detect_unsupported",
                    "默认翻译供应商不支持自动检测原文语言",
                )
                .with_field("autoDetectSource"));
            }
        } else if !TranslationProviderKind::ALL.iter().any(|provider| {
            provider_capabilities(*provider).supports_target(request.default_target_language.trim())
        }) {
            return Err(AppErrorDto::new(
                "translation.unsupported_target_language",
                "没有翻译供应商支持该目标语言",
            )
            .with_field("defaultTargetLanguage"));
        }
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE translation_settings SET default_provider = ?, default_target_language = ?, \
             request_timeout_ms = ?, auto_detect_source = ?, fallback_enabled = ?, updated_at = ? \
             WHERE id = 1",
        )
        .bind(
            request
                .default_provider
                .map(TranslationProviderKind::as_storage_key),
        )
        .bind(request.default_target_language.trim())
        .bind(request.request_timeout_ms)
        .bind(request.auto_detect_source)
        .bind(request.fallback_enabled)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .app_error("translation.storage_write_failed", "无法保存默认翻译设置")?;
        transaction
            .commit()
            .await
            .app_error("translation.storage_write_failed", "无法提交默认翻译设置")?;
        self.get_settings().await
    }

    pub async fn record_provider_test(
        &self,
        provider: TranslationProviderKind,
        status: TranslationProviderTestStatus,
        latency_ms: u64,
        error_message: Option<&str>,
    ) -> AppResult<()> {
        let pool = self.pool()?;
        let mut transaction = pool
            .begin()
            .await
            .app_error("translation.storage_write_failed", "无法保存翻译测试状态")?;
        let now = Utc::now().to_rfc3339();
        let error_message =
            error_message.map(|message| truncate_utf8(message, MAX_TEST_ERROR_BYTES));
        let latency_ms = i64::try_from(latency_ms).unwrap_or(i64::MAX);
        let succeeded = status == TranslationProviderTestStatus::Success;
        sqlx::query(
            "UPDATE translation_providers SET test_status = ?, last_tested_at = ?, \
             last_test_latency_ms = ?, last_test_error = ?, \
             enabled = CASE WHEN ? THEN enabled ELSE 0 END, updated_at = ? WHERE provider = ?",
        )
        .bind(status.as_storage_key())
        .bind(&now)
        .bind(latency_ms)
        .bind(error_message.as_deref())
        .bind(succeeded)
        .bind(&now)
        .bind(provider.as_storage_key())
        .execute(&mut *transaction)
        .await
        .app_error("translation.storage_write_failed", "无法保存翻译测试状态")?;
        if !succeeded {
            clear_default(&mut transaction, provider).await?;
        }
        touch_settings(&mut transaction, &now).await?;
        transaction
            .commit()
            .await
            .app_error("translation.storage_write_failed", "无法提交翻译测试状态")
    }

    // Editing is allowed before all fields have been supplied or tested.
    pub(crate) async fn editor_credential(
        &self,
        provider: TranslationProviderKind,
        field: TranslationCredentialField,
    ) -> AppResult<String> {
        if !required_credential_fields(provider).contains(&field)
            || field == TranslationCredentialField::Region
        {
            return Err(AppErrorDto::new(
                "translation.invalid_field",
                "该服务没有此密钥字段",
            ));
        }
        let protected: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT protected_credentials FROM translation_providers WHERE provider = ?",
        )
        .bind(provider.as_storage_key())
        .fetch_one(self.pool()?)
        .await
        .app_error("translation.storage_read_failed", "无法读取翻译供应商凭证")?;
        let bundle = self.bundle_from_protected(protected.as_deref())?;
        bundle.value(field).map(str::to_owned)
    }

    pub async fn provider_credentials(
        &self,
        provider: TranslationProviderKind,
        require_ready: bool,
    ) -> AppResult<TranslationProviderCredentials> {
        self.credentials_with_changes(provider, require_ready, &[])
            .await
    }

    pub(crate) async fn credentials_with_changes(
        &self,
        provider: TranslationProviderKind,
        require_ready: bool,
        changes: &[TranslationCredentialChange],
    ) -> AppResult<TranslationProviderCredentials> {
        let row = sqlx::query(
            "SELECT protected_credentials, enabled, test_status \
             FROM translation_providers WHERE provider = ?",
        )
        .bind(provider.as_storage_key())
        .fetch_one(self.pool()?)
        .await
        .app_error("translation.storage_read_failed", "无法读取翻译供应商凭证")?;
        let protected: Option<Vec<u8>> = row
            .try_get("protected_credentials")
            .app_error("translation.invalid_stored_config", "翻译供应商凭证无效")?;
        let mut bundle = self.bundle_from_protected(protected.as_deref())?;
        bundle.apply(provider, changes)?;
        if !bundle.is_complete(provider) {
            return Err(AppErrorDto::new(
                "translation.credentials_missing",
                "请先完整配置该翻译供应商的凭证",
            ));
        }
        if require_ready
            && (!boolean_field(&row, "enabled")?
                || test_status(&row, "test_status")? != TranslationProviderTestStatus::Success)
        {
            return Err(AppErrorDto::new(
                "translation.provider_not_ready",
                "翻译供应商尚未启用或未通过测试",
            ));
        }
        Ok(TranslationProviderCredentials { provider, bundle })
    }

    fn provider_from_row(
        &self,
        row: &sqlx::sqlite::SqliteRow,
    ) -> AppResult<TranslationProviderConfig> {
        let key: String = row
            .try_get("provider")
            .app_error("translation.invalid_stored_config", "翻译供应商配置无效")?;
        let provider = provider_kind(&key)?;
        let protected: Option<Vec<u8>> = row
            .try_get("protected_credentials")
            .app_error("translation.invalid_stored_config", "翻译供应商凭证无效")?;
        let bundle = self.bundle_from_protected(protected.as_deref())?;
        let configured = bundle.is_complete(provider);
        let status = test_status(row, "test_status")?;
        let credential_fields = required_credential_fields(provider)
            .iter()
            .map(|field| {
                let value = bundle.values.get(field.as_storage_key());
                TranslationCredentialFieldConfig {
                    field: *field,
                    label: field.label(provider).to_string(),
                    configured: value.is_some_and(|value| !value.is_empty()),
                    masked_value: value.map(|value| mask_value(value)),
                }
            })
            .collect();
        let latency: Option<i64> = row
            .try_get("last_test_latency_ms")
            .app_error("translation.invalid_stored_config", "翻译测试状态无效")?;
        Ok(TranslationProviderConfig {
            provider,
            enabled: boolean_field(row, "enabled")?,
            configured,
            configuration_status: configuration_status(configured, status),
            credential_fields,
            capabilities: provider_capabilities(provider),
            test_status: status,
            last_tested_at: row
                .try_get("last_tested_at")
                .app_error("translation.invalid_stored_config", "翻译测试状态无效")?,
            last_test_latency_ms: latency.and_then(|value| u64::try_from(value).ok()),
            last_test_error: row
                .try_get("last_test_error")
                .app_error("translation.invalid_stored_config", "翻译测试状态无效")?,
            updated_at: row
                .try_get("updated_at")
                .app_error("translation.invalid_stored_config", "翻译供应商配置无效")?,
        })
    }

    fn bundle_from_protected(
        &self,
        protected: Option<&[u8]>,
    ) -> AppResult<TranslationCredentialBundle> {
        let Some(protected) = protected else {
            return Ok(TranslationCredentialBundle::empty());
        };
        let plaintext = Zeroizing::new(self.protector.unprotect(protected)?);
        let bundle: TranslationCredentialBundle =
            serde_json::from_slice(&plaintext).map_err(|_| {
                AppErrorDto::new(
                    "translation.invalid_stored_credentials",
                    "翻译供应商凭证无效",
                )
            })?;
        if bundle.version != CREDENTIAL_BUNDLE_VERSION {
            return Err(AppErrorDto::new(
                "translation.unsupported_credential_version",
                "翻译供应商凭证版本不受支持",
            ));
        }
        Ok(bundle)
    }
}

async fn clear_default(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    provider: TranslationProviderKind,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE translation_settings SET default_provider = NULL \
         WHERE id = 1 AND default_provider = ?",
    )
    .bind(provider.as_storage_key())
    .execute(&mut **transaction)
    .await
    .app_error("translation.storage_write_failed", "无法更新默认翻译供应商")?;
    Ok(())
}

async fn touch_settings(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    now: &str,
) -> AppResult<()> {
    sqlx::query("UPDATE translation_settings SET updated_at = ? WHERE id = 1")
        .bind(now)
        .execute(&mut **transaction)
        .await
        .app_error("translation.storage_write_failed", "无法更新时间戳")?;
    Ok(())
}

fn provider_kind(value: &str) -> AppResult<TranslationProviderKind> {
    TranslationProviderKind::from_storage_key(value).ok_or_else(|| {
        AppErrorDto::new("translation.invalid_stored_provider", "翻译供应商配置无效")
    })
}

fn test_status(
    row: &sqlx::sqlite::SqliteRow,
    field: &'static str,
) -> AppResult<TranslationProviderTestStatus> {
    let value: String = row
        .try_get(field)
        .app_error("translation.invalid_stored_config", "翻译测试状态无效")?;
    TranslationProviderTestStatus::from_storage_key(&value)
        .ok_or_else(|| AppErrorDto::new("translation.invalid_stored_config", "翻译测试状态无效"))
}

fn boolean_field(row: &sqlx::sqlite::SqliteRow, field: &'static str) -> AppResult<bool> {
    let value: i64 = row
        .try_get(field)
        .app_error("translation.invalid_stored_config", "翻译配置无效")?;
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(AppErrorDto::new(
            "translation.invalid_stored_config",
            "翻译配置无效",
        )),
    }
}

fn integer_field<T>(row: &sqlx::sqlite::SqliteRow, field: &'static str) -> AppResult<T>
where
    T: TryFrom<i64>,
{
    let value: i64 = row
        .try_get(field)
        .app_error("translation.invalid_stored_config", "翻译配置无效")?;
    T::try_from(value)
        .map_err(|_| AppErrorDto::new("translation.invalid_stored_config", "翻译配置无效"))
}

fn mask_value(value: &str) -> String {
    crate::modules::credential_field::mask_key(value)
}

fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::TestDataProtector;
    use crate::modules::translation::domain::{
        TranslationCredentialChange, TranslationCredentialValueChange,
    };
    use tempfile::tempdir;

    async fn repository() -> (tempfile::TempDir, TranslationRepository) {
        let directory = tempdir().expect("create temp directory");
        let persistence = Persistence::for_test(
            &directory.path().join("translation.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let repository = TranslationRepository::from_persistence(&persistence);
        (directory, repository)
    }

    fn tencent_changes() -> Vec<TranslationCredentialChange> {
        [
            (TranslationCredentialField::SecretId, "secret-id"),
            (TranslationCredentialField::SecretKey, "secret-key"),
            (TranslationCredentialField::Region, "ap-guangzhou"),
        ]
        .into_iter()
        .map(|(field, value)| TranslationCredentialChange {
            field,
            value_change: TranslationCredentialValueChange::Replace {
                value: value.to_string(),
            },
        })
        .collect()
    }

    #[tokio::test]
    async fn editor_credential_checks_provider_and_field_even_for_partial_config() {
        let (_directory, repository) = repository().await;
        let provider = TranslationProviderKind::Tencent;
        repository
            .update_provider(&UpdateTranslationProviderRequest {
                provider,
                enabled: false,
                credential_changes: tencent_changes().into_iter().take(1).collect(),
            })
            .await
            .expect("save one field");
        assert_eq!(
            repository
                .editor_credential(provider, TranslationCredentialField::SecretId)
                .await
                .unwrap(),
            "secret-id"
        );
        for field in [
            TranslationCredentialField::Region,
            TranslationCredentialField::AppKey,
            TranslationCredentialField::SecretKey,
        ] {
            assert!(repository.editor_credential(provider, field).await.is_err());
        }
    }

    #[tokio::test]
    async fn credentials_are_protected_and_never_returned_in_full() {
        let (_directory, repository) = repository().await;
        let settings = repository
            .update_provider(&UpdateTranslationProviderRequest {
                provider: TranslationProviderKind::Tencent,
                enabled: false,
                credential_changes: tencent_changes(),
            })
            .await
            .expect("save credentials");
        let provider = settings
            .providers
            .iter()
            .find(|provider| provider.provider == TranslationProviderKind::Tencent)
            .expect("tencent provider");
        assert!(provider.configured);
        assert!(provider.credential_fields.iter().all(|field| {
            field
                .masked_value
                .as_deref()
                .is_some_and(|value| value.contains("••••••"))
        }));
        let debug = format!("{settings:?}");
        assert!(!debug.contains("secret-key"));

        let row = sqlx::query(
            "SELECT protected_credentials FROM translation_providers WHERE provider = 'tencent'",
        )
        .fetch_one(repository.pool().expect("pool"))
        .await
        .expect("stored row");
        let protected: Vec<u8> = row.try_get("protected_credentials").expect("blob");
        assert!(!String::from_utf8_lossy(&protected).contains("secret-key"));
    }

    #[tokio::test]
    async fn default_provider_requires_enabled_successful_configuration() {
        let (_directory, repository) = repository().await;
        repository
            .update_provider(&UpdateTranslationProviderRequest {
                provider: TranslationProviderKind::Tencent,
                enabled: false,
                credential_changes: tencent_changes(),
            })
            .await
            .expect("save credentials");
        let error = repository
            .update_preferences(&UpdateTranslationPreferencesRequest {
                default_provider: Some(TranslationProviderKind::Tencent),
                default_target_language: "zh-Hans".into(),
                request_timeout_ms: 10_000,
                auto_detect_source: true,
                fallback_enabled: true,
            })
            .await
            .expect_err("untested provider must not be default");
        assert_eq!(error.code, "translation.default_provider_not_eligible");
    }

    #[test]
    fn short_credentials_are_never_returned_in_full() {
        assert_eq!(mask_value("key"), "••••••");
        assert_eq!(mask_value("1234"), "••••••");
        assert_eq!(mask_value("12345"), "••••••");
    }
}
