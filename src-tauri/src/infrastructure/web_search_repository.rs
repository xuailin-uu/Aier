use std::sync::Arc;

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::credential_tests::CredentialTests;
use crate::infrastructure::database::Persistence;
use crate::infrastructure::protection::DataProtector;
use crate::modules::web_search::domain::{
    FirecrawlConfig, UpdateFirecrawlConfigRequest, UpdateWebSearchPreferencesRequest,
    UpdateWebSearchProviderRequest, WebSearchApiKeyChange, WebSearchProviderConfig,
    WebSearchProviderKind, WebSearchSettings, WebSearchTestStatus, normalized_api_key,
    validate_firecrawl_config, validate_preferences,
};

#[derive(Clone)]
pub struct WebSearchRepository {
    pub(crate) drafts: CredentialTests<Option<WebSearchProviderKind>>,
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
}

pub struct WebSearchProviderCredentials {
    pub provider: WebSearchProviderKind,
    pub api_key: Option<Zeroizing<String>>,
}

impl WebSearchProviderCredentials {
    pub fn required_api_key(&self) -> AppResult<&str> {
        self.api_key
            .as_ref()
            .map(|key| key.as_str())
            .ok_or_else(|| {
                AppErrorDto::new("web_search.api_key_missing", "请先配置该供应商的 API Key")
            })
    }
}

pub struct FirecrawlCredentials {
    pub api_key: Zeroizing<String>,
    pub concurrency: u8,
    pub scrape_timeout_ms: u32,
}

pub(crate) fn firecrawl_input(key: &str, timeout: u32) -> Zeroizing<Vec<u8>> {
    Zeroizing::new([timeout.to_le_bytes().as_slice(), key.as_bytes()].concat())
}

impl WebSearchRepository {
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

    pub async fn get_settings(&self) -> AppResult<WebSearchSettings> {
        let provider_rows = sqlx::query(
            "SELECT provider, protected_api_key IS NOT NULL AS has_api_key, enabled, \
             test_status, last_tested_at, updated_at FROM web_search_providers \
             ORDER BY CASE provider WHEN 'tavily' THEN 0 WHEN 'serpApi' THEN 1 WHEN 'exa' THEN 2 ELSE 3 END",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error(
            "web_search.storage_read_failed",
            "无法读取联网搜索供应商配置",
        )?;
        let providers = provider_rows
            .iter()
            .map(provider_from_row)
            .collect::<AppResult<Vec<_>>>()?;

        let row = sqlx::query(
            "SELECT default_provider, result_limit, search_timeout_ms, max_sources_for_llm, \
             firecrawl_protected_api_key IS NOT NULL AS firecrawl_has_api_key, \
             firecrawl_enabled, firecrawl_test_status, firecrawl_last_tested_at, \
             firecrawl_concurrency, scrape_timeout_ms, updated_at \
             FROM web_search_settings WHERE id = 1",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error("web_search.storage_read_failed", "无法读取联网搜索参数")?;

        let default_key: Option<String> = row
            .try_get("default_provider")
            .app_error("web_search.invalid_stored_config", "联网搜索配置无效")?;
        let default_provider = default_key.as_deref().map(provider_kind).transpose()?;
        Ok(WebSearchSettings {
            providers,
            default_provider,
            result_limit: integer_field(&row, "result_limit")?,
            search_timeout_ms: integer_field(&row, "search_timeout_ms")?,
            max_sources_for_llm: integer_field(&row, "max_sources_for_llm")?,
            firecrawl: FirecrawlConfig {
                has_api_key: boolean_field(&row, "firecrawl_has_api_key")?,
                enabled: boolean_field(&row, "firecrawl_enabled")?,
                test_status: test_status(&row, "firecrawl_test_status")?,
                last_tested_at: row
                    .try_get("firecrawl_last_tested_at")
                    .app_error("web_search.invalid_stored_config", "联网搜索配置无效")?,
                concurrency: integer_field(&row, "firecrawl_concurrency")?,
                scrape_timeout_ms: integer_field(&row, "scrape_timeout_ms")?,
            },
            updated_at: row
                .try_get("updated_at")
                .app_error("web_search.invalid_stored_config", "联网搜索配置无效")?,
        })
    }

    pub async fn update_provider(
        &self,
        request: &UpdateWebSearchProviderRequest,
    ) -> AppResult<WebSearchSettings> {
        request.provider.validate_api_key(!matches!(
            request.api_key_change,
            WebSearchApiKeyChange::Unchanged
        ))?;
        let pool = self.pool()?;
        let mut transaction = pool
            .begin()
            .await
            .app_error("web_search.storage_write_failed", "无法更新联网搜索供应商")?;
        let key = request.provider.as_storage_key();
        let now = Utc::now().to_rfc3339();

        match &request.api_key_change {
            WebSearchApiKeyChange::Unchanged => {
                if request.enabled {
                    let row = sqlx::query(
                        "SELECT protected_api_key IS NOT NULL AS has_api_key, test_status \
                         FROM web_search_providers WHERE provider = ?",
                    )
                    .bind(key)
                    .fetch_one(&mut *transaction)
                    .await
                    .app_error(
                        "web_search.storage_read_failed",
                        "无法检查联网搜索供应商状态",
                    )?;
                    let has_key = boolean_field(&row, "has_api_key")?;
                    let status = test_status(&row, "test_status")?;
                    if !request.provider.can_enable(has_key, status) {
                        return Err(AppErrorDto::new(
                            "web_search.provider_not_verified",
                            "请先保存 API Key 并通过测试，再启用该供应商",
                        ));
                    }
                }
                sqlx::query(
                    "UPDATE web_search_providers SET enabled = ?, updated_at = ? WHERE provider = ?",
                )
                .bind(request.enabled)
                .bind(&now)
                .bind(key)
                .execute(&mut *transaction)
                .await
                .app_error("web_search.storage_write_failed", "无法更新联网搜索供应商")?;
                if !request.enabled {
                    clear_default(&mut transaction, request.provider).await?;
                }
            }
            WebSearchApiKeyChange::Replace { value } => {
                let value = Zeroizing::new(normalized_api_key(value)?);
                let protected = self.protector.protect(value.as_bytes())?;
                let receipt = self.drafts.take(Some(request.provider), value.as_bytes());
                sqlx::query(
                    "UPDATE web_search_providers SET protected_api_key = ?, enabled = 0, \
                     test_status = ?, last_tested_at = ?, updated_at = ? \
                     WHERE provider = ?",
                )
                .bind(protected)
                .bind(if receipt.is_some() {
                    "success"
                } else {
                    "untested"
                })
                .bind(receipt.map(|r| r.tested_at))
                .bind(&now)
                .bind(key)
                .execute(&mut *transaction)
                .await
                .app_error(
                    "web_search.storage_write_failed",
                    "无法保存联网搜索 API Key",
                )?;
                clear_default(&mut transaction, request.provider).await?;
            }
            WebSearchApiKeyChange::Clear => {
                self.drafts.clear(Some(request.provider));
                sqlx::query(
                    "UPDATE web_search_providers SET protected_api_key = NULL, enabled = 0, \
                     test_status = 'untested', last_tested_at = NULL, updated_at = ? \
                     WHERE provider = ?",
                )
                .bind(&now)
                .bind(key)
                .execute(&mut *transaction)
                .await
                .app_error(
                    "web_search.storage_write_failed",
                    "无法清除联网搜索 API Key",
                )?;
                clear_default(&mut transaction, request.provider).await?;
            }
        }
        touch_settings(&mut transaction, &now).await?;
        transaction.commit().await.app_error(
            "web_search.storage_write_failed",
            "无法提交联网搜索供应商配置",
        )?;
        self.get_settings().await
    }

    pub async fn record_provider_test(
        &self,
        provider: WebSearchProviderKind,
        succeeded: bool,
    ) -> AppResult<()> {
        let pool = self.pool()?;
        let mut transaction = pool.begin().await.app_error(
            "web_search.storage_write_failed",
            "无法保存联网搜索测试状态",
        )?;
        let now = Utc::now().to_rfc3339();
        let keep_enabled = succeeded || !provider.requires_api_key();
        let status = if succeeded { "success" } else { "failed" };
        sqlx::query(
            "UPDATE web_search_providers SET test_status = ?, last_tested_at = ?, \
             enabled = CASE WHEN ? THEN enabled ELSE 0 END, updated_at = ? WHERE provider = ?",
        )
        .bind(status)
        .bind(&now)
        .bind(keep_enabled)
        .bind(&now)
        .bind(provider.as_storage_key())
        .execute(&mut *transaction)
        .await
        .app_error(
            "web_search.storage_write_failed",
            "无法保存联网搜索测试状态",
        )?;
        if !keep_enabled {
            clear_default(&mut transaction, provider).await?;
        }
        touch_settings(&mut transaction, &now).await?;
        transaction.commit().await.app_error(
            "web_search.storage_write_failed",
            "无法提交联网搜索测试状态",
        )
    }

    pub async fn update_preferences(
        &self,
        request: &UpdateWebSearchPreferencesRequest,
    ) -> AppResult<WebSearchSettings> {
        validate_preferences(request)?;
        let pool = self.pool()?;
        let mut transaction = pool
            .begin()
            .await
            .app_error("web_search.storage_write_failed", "无法更新联网搜索参数")?;
        if let Some(provider) = request.default_provider {
            let row = sqlx::query(
                "SELECT protected_api_key IS NOT NULL AS has_api_key, enabled, test_status \
                 FROM web_search_providers WHERE provider = ?",
            )
            .bind(provider.as_storage_key())
            .fetch_one(&mut *transaction)
            .await
            .app_error("web_search.storage_read_failed", "无法检查默认搜索引擎")?;
            if !boolean_field(&row, "enabled")?
                || !provider.can_enable(
                    boolean_field(&row, "has_api_key")?,
                    test_status(&row, "test_status")?,
                )
            {
                return Err(AppErrorDto::new(
                    "web_search.default_provider_not_eligible",
                    "请先启用搜索引擎。需要 API Key 的供应商须先通过测试。",
                )
                .with_field("defaultProvider"));
            }
        }
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE web_search_settings SET default_provider = ?, result_limit = ?, \
             search_timeout_ms = ?, updated_at = ? WHERE id = 1",
        )
        .bind(
            request
                .default_provider
                .map(WebSearchProviderKind::as_storage_key),
        )
        .bind(request.result_limit)
        .bind(request.search_timeout_ms)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .app_error("web_search.storage_write_failed", "无法保存联网搜索参数")?;
        transaction
            .commit()
            .await
            .app_error("web_search.storage_write_failed", "无法提交联网搜索参数")?;
        self.get_settings().await
    }

    pub async fn update_firecrawl(
        &self,
        request: &UpdateFirecrawlConfigRequest,
    ) -> AppResult<WebSearchSettings> {
        validate_firecrawl_config(request)?;
        let pool = self.pool()?;
        let mut transaction = pool
            .begin()
            .await
            .app_error("web_search.storage_write_failed", "无法更新 Firecrawl 配置")?;
        let now = Utc::now().to_rfc3339();
        match &request.api_key_change {
            WebSearchApiKeyChange::Unchanged => {
                // A timeout-only test used the saved key. Recheck that key inside the save transaction.
                if self.drafts.contains(None) {
                    let protected: Option<Vec<u8>> = sqlx::query_scalar(
                        "SELECT firecrawl_protected_api_key FROM web_search_settings WHERE id = 1",
                    )
                    .fetch_one(&mut *transaction)
                    .await
                    .app_error("web_search.storage_read_failed", "无法检查 Firecrawl 配置")?;
                    if let Some(protected) = protected {
                        let key = decrypt_key(&*self.protector, &protected)?;
                        if let Some(receipt) = self
                            .drafts
                            .take(None, &firecrawl_input(&key, request.scrape_timeout_ms))
                        {
                            sqlx::query("UPDATE web_search_settings SET firecrawl_test_status = 'success', firecrawl_last_tested_at = ? WHERE id = 1")
                                .bind(receipt.tested_at)
                                .execute(&mut *transaction)
                                .await
                                .app_error("web_search.storage_write_failed", "无法保存 Firecrawl 测试状态")?;
                        }
                    }
                }
                if request.enabled {
                    let row = sqlx::query(
                        "SELECT firecrawl_protected_api_key IS NOT NULL AS has_api_key, \
                         firecrawl_test_status FROM web_search_settings WHERE id = 1",
                    )
                    .fetch_one(&mut *transaction)
                    .await
                    .app_error("web_search.storage_read_failed", "无法检查 Firecrawl 配置")?;
                    if !boolean_field(&row, "has_api_key")?
                        || test_status(&row, "firecrawl_test_status")?
                            != WebSearchTestStatus::Success
                    {
                        return Err(AppErrorDto::new(
                            "web_search.firecrawl_not_verified",
                            "请先保存 Firecrawl API Key 并通过测试，再启用正文解析",
                        ));
                    }
                }
                sqlx::query(
                    "UPDATE web_search_settings SET firecrawl_enabled = ?, \
                     firecrawl_concurrency = ?, scrape_timeout_ms = ?, \
                     max_sources_for_llm = ?, updated_at = ? WHERE id = 1",
                )
                .bind(request.enabled)
                .bind(request.concurrency)
                .bind(request.scrape_timeout_ms)
                .bind(request.max_sources_for_llm)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .app_error("web_search.storage_write_failed", "无法保存 Firecrawl 配置")?;
            }
            WebSearchApiKeyChange::Replace { value } => {
                let value = Zeroizing::new(normalized_api_key(value)?);
                let protected = self.protector.protect(value.as_bytes())?;
                let receipt = self
                    .drafts
                    .take(None, &firecrawl_input(&value, request.scrape_timeout_ms));
                sqlx::query(
                    "UPDATE web_search_settings SET firecrawl_protected_api_key = ?, \
                     firecrawl_enabled = 0, firecrawl_test_status = ?, \
                     firecrawl_last_tested_at = ?, firecrawl_concurrency = ?, \
                     scrape_timeout_ms = ?, max_sources_for_llm = ?, updated_at = ? WHERE id = 1",
                )
                .bind(protected)
                .bind(if receipt.is_some() {
                    "success"
                } else {
                    "untested"
                })
                .bind(receipt.map(|r| r.tested_at))
                .bind(request.concurrency)
                .bind(request.scrape_timeout_ms)
                .bind(request.max_sources_for_llm)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .app_error(
                    "web_search.storage_write_failed",
                    "无法保存 Firecrawl API Key",
                )?;
            }
            WebSearchApiKeyChange::Clear => {
                self.drafts.clear(None);
                sqlx::query(
                    "UPDATE web_search_settings SET firecrawl_protected_api_key = NULL, \
                     firecrawl_enabled = 0, firecrawl_test_status = 'untested', \
                     firecrawl_last_tested_at = NULL, firecrawl_concurrency = ?, \
                     scrape_timeout_ms = ?, max_sources_for_llm = ?, updated_at = ? WHERE id = 1",
                )
                .bind(request.concurrency)
                .bind(request.scrape_timeout_ms)
                .bind(request.max_sources_for_llm)
                .bind(&now)
                .execute(&mut *transaction)
                .await
                .app_error(
                    "web_search.storage_write_failed",
                    "无法清除 Firecrawl API Key",
                )?;
            }
        }
        transaction
            .commit()
            .await
            .app_error("web_search.storage_write_failed", "无法提交 Firecrawl 配置")?;
        self.get_settings().await
    }

    pub async fn record_firecrawl_test(&self, succeeded: bool) -> AppResult<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE web_search_settings SET firecrawl_test_status = ?, \
             firecrawl_last_tested_at = ?, \
             firecrawl_enabled = CASE WHEN ? THEN firecrawl_enabled ELSE 0 END, \
             updated_at = ? WHERE id = 1",
        )
        .bind(if succeeded { "success" } else { "failed" })
        .bind(&now)
        .bind(succeeded)
        .bind(&now)
        .execute(self.pool()?)
        .await
        .app_error(
            "web_search.storage_write_failed",
            "无法保存 Firecrawl 测试状态",
        )?;
        Ok(())
    }

    pub async fn provider_credentials(
        &self,
        provider: WebSearchProviderKind,
        require_ready: bool,
    ) -> AppResult<WebSearchProviderCredentials> {
        let row = sqlx::query(
            "SELECT protected_api_key, enabled, test_status FROM web_search_providers \
             WHERE provider = ?",
        )
        .bind(provider.as_storage_key())
        .fetch_one(self.pool()?)
        .await
        .app_error("web_search.storage_read_failed", "无法读取联网搜索凭据")?;
        let protected: Option<Vec<u8>> = row
            .try_get("protected_api_key")
            .app_error("web_search.invalid_stored_config", "联网搜索凭据无效")?;
        if require_ready
            && (!boolean_field(&row, "enabled")?
                || !provider.can_enable(protected.is_some(), test_status(&row, "test_status")?))
        {
            return Err(AppErrorDto::new(
                "web_search.provider_not_ready",
                "请检查默认搜索引擎是否已启用。需要 API Key 的供应商须先通过测试。",
            ));
        }
        let credentials = WebSearchProviderCredentials {
            provider,
            api_key: protected
                .map(|key| decrypt_key(&*self.protector, &key))
                .transpose()?,
        };
        if provider.requires_api_key() {
            credentials.required_api_key()?;
        }
        Ok(credentials)
    }

    pub async fn firecrawl_credentials(
        &self,
        require_ready: bool,
    ) -> AppResult<Option<FirecrawlCredentials>> {
        let row = sqlx::query(
            "SELECT firecrawl_protected_api_key, firecrawl_enabled, firecrawl_test_status, \
             firecrawl_concurrency, scrape_timeout_ms FROM web_search_settings WHERE id = 1",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error("web_search.storage_read_failed", "无法读取 Firecrawl 凭据")?;
        let protected: Option<Vec<u8>> = row
            .try_get("firecrawl_protected_api_key")
            .app_error("web_search.invalid_stored_config", "Firecrawl 凭据无效")?;
        let Some(protected) = protected else {
            if require_ready {
                return Ok(None);
            }
            return Err(AppErrorDto::new(
                "web_search.firecrawl_api_key_missing",
                "请先配置 Firecrawl API Key",
            ));
        };
        if require_ready
            && (!boolean_field(&row, "firecrawl_enabled")?
                || test_status(&row, "firecrawl_test_status")? != WebSearchTestStatus::Success)
        {
            return Ok(None);
        }
        Ok(Some(FirecrawlCredentials {
            api_key: decrypt_key(&*self.protector, &protected)?,
            concurrency: integer_field(&row, "firecrawl_concurrency")?,
            scrape_timeout_ms: integer_field(&row, "scrape_timeout_ms")?,
        }))
    }
}

async fn clear_default(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    provider: WebSearchProviderKind,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE web_search_settings SET default_provider = NULL WHERE id = 1 AND default_provider = ?",
    )
    .bind(provider.as_storage_key())
    .execute(&mut **transaction)
    .await
    .app_error("web_search.storage_write_failed", "无法更新默认搜索引擎")?;
    Ok(())
}

async fn touch_settings(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    now: &str,
) -> AppResult<()> {
    sqlx::query("UPDATE web_search_settings SET updated_at = ? WHERE id = 1")
        .bind(now)
        .execute(&mut **transaction)
        .await
        .app_error("web_search.storage_write_failed", "无法更新时间戳")?;
    Ok(())
}

fn provider_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<WebSearchProviderConfig> {
    let key: String = row
        .try_get("provider")
        .app_error("web_search.invalid_stored_config", "联网搜索供应商配置无效")?;
    Ok(WebSearchProviderConfig {
        provider: provider_kind(&key)?,
        has_api_key: boolean_field(row, "has_api_key")?,
        enabled: boolean_field(row, "enabled")?,
        test_status: test_status(row, "test_status")?,
        last_tested_at: row
            .try_get("last_tested_at")
            .app_error("web_search.invalid_stored_config", "联网搜索供应商配置无效")?,
        updated_at: row
            .try_get("updated_at")
            .app_error("web_search.invalid_stored_config", "联网搜索供应商配置无效")?,
    })
}

fn provider_kind(value: &str) -> AppResult<WebSearchProviderKind> {
    WebSearchProviderKind::from_storage_key(value).ok_or_else(|| {
        AppErrorDto::new(
            "web_search.invalid_stored_provider",
            "联网搜索供应商配置无效",
        )
    })
}

fn test_status(
    row: &sqlx::sqlite::SqliteRow,
    field: &'static str,
) -> AppResult<WebSearchTestStatus> {
    let value: String = row
        .try_get(field)
        .app_error("web_search.invalid_stored_config", "联网搜索配置无效")?;
    WebSearchTestStatus::from_storage_key(&value)
        .ok_or_else(|| AppErrorDto::new("web_search.invalid_stored_config", "联网搜索配置无效"))
}

fn boolean_field(row: &sqlx::sqlite::SqliteRow, field: &'static str) -> AppResult<bool> {
    let value: i64 = row
        .try_get(field)
        .app_error("web_search.invalid_stored_config", "联网搜索配置无效")?;
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(AppErrorDto::new(
            "web_search.invalid_stored_config",
            "联网搜索配置无效",
        )),
    }
}

fn integer_field<T>(row: &sqlx::sqlite::SqliteRow, field: &'static str) -> AppResult<T>
where
    T: TryFrom<i64>,
{
    let value: i64 = row
        .try_get(field)
        .app_error("web_search.invalid_stored_config", "联网搜索配置无效")?;
    T::try_from(value)
        .map_err(|_| AppErrorDto::new("web_search.invalid_stored_config", "联网搜索配置无效"))
}

fn decrypt_key(protector: &dyn DataProtector, protected: &[u8]) -> AppResult<Zeroizing<String>> {
    let plaintext = Zeroizing::new(protector.unprotect(protected)?);
    String::from_utf8(plaintext.to_vec())
        .map(Zeroizing::new)
        .map_err(|_| AppErrorDto::new("web_search.invalid_stored_key", "联网搜索凭据无效"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::TestDataProtector;
    use tempfile::tempdir;

    async fn repository() -> (tempfile::TempDir, WebSearchRepository) {
        let directory = tempdir().expect("create temp directory");
        let persistence = Persistence::for_test(
            &directory.path().join("web-search.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        let repository = WebSearchRepository::from_persistence(&persistence);
        (directory, repository)
    }

    async fn make_provider_eligible(
        repository: &WebSearchRepository,
        provider: WebSearchProviderKind,
    ) {
        repository
            .update_provider(&UpdateWebSearchProviderRequest {
                provider,
                enabled: false,
                api_key_change: WebSearchApiKeyChange::Replace {
                    value: "test-secret".into(),
                },
            })
            .await
            .expect("save provider key");
        repository
            .record_provider_test(provider, true)
            .await
            .expect("record successful test");
        repository
            .update_provider(&UpdateWebSearchProviderRequest {
                provider,
                enabled: true,
                api_key_change: WebSearchApiKeyChange::Unchanged,
            })
            .await
            .expect("enable provider");
    }

    #[tokio::test]
    async fn migration_seeds_fixed_providers_and_defaults() {
        let (_directory, repository) = repository().await;
        let settings = repository.get_settings().await.expect("read settings");
        assert_eq!(
            settings
                .providers
                .iter()
                .map(|item| item.provider)
                .collect::<Vec<_>>(),
            WebSearchProviderKind::ALL,
        );
        assert_eq!(settings.result_limit, 10);
        assert_eq!(settings.search_timeout_ms, 10_000);
        assert_eq!(settings.firecrawl.concurrency, 5);
        assert_eq!(settings.max_sources_for_llm, 6);
    }

    #[tokio::test]
    async fn replacing_key_resets_enablement_and_default_eligibility() {
        let (_directory, repository) = repository().await;
        repository
            .update_provider(&UpdateWebSearchProviderRequest {
                provider: WebSearchProviderKind::Tavily,
                enabled: true,
                api_key_change: WebSearchApiKeyChange::Replace {
                    value: "test-secret".into(),
                },
            })
            .await
            .expect("save key");
        let settings = repository.get_settings().await.expect("read settings");
        let tavily = &settings.providers[0];
        assert!(tavily.has_api_key);
        assert!(!tavily.enabled);
        assert_eq!(tavily.test_status, WebSearchTestStatus::Untested);

        let stored: Vec<u8> = sqlx::query_scalar(
            "SELECT protected_api_key FROM web_search_providers WHERE provider = 'tavily'",
        )
        .fetch_one(repository.pool().expect("pool"))
        .await
        .expect("read protected key");
        assert_ne!(stored, b"test-secret");
    }

    #[tokio::test]
    async fn default_provider_requires_eligibility_and_is_cleared_when_invalidated() {
        let (_directory, repository) = repository().await;
        let error = repository
            .update_preferences(&UpdateWebSearchPreferencesRequest {
                default_provider: Some(WebSearchProviderKind::Tavily),
                result_limit: 20,
                search_timeout_ms: 20_000,
            })
            .await
            .expect_err("untested provider cannot become default");
        assert_eq!(error.code, "web_search.default_provider_not_eligible");
        let unchanged = repository.get_settings().await.expect("read settings");
        assert_eq!(unchanged.result_limit, 10);

        make_provider_eligible(&repository, WebSearchProviderKind::Tavily).await;
        let settings = repository
            .update_preferences(&UpdateWebSearchPreferencesRequest {
                default_provider: Some(WebSearchProviderKind::Tavily),
                result_limit: 20,
                search_timeout_ms: 20_000,
            })
            .await
            .expect("set eligible default");
        assert_eq!(
            settings.default_provider,
            Some(WebSearchProviderKind::Tavily)
        );

        repository
            .record_provider_test(WebSearchProviderKind::Tavily, false)
            .await
            .expect("record failed test");
        let invalidated = repository
            .get_settings()
            .await
            .expect("read invalidated state");
        assert_eq!(invalidated.default_provider, None);
        assert!(!invalidated.providers[0].enabled);
        assert_eq!(
            invalidated.providers[0].test_status,
            WebSearchTestStatus::Failed
        );
    }

    #[tokio::test]
    async fn firecrawl_values_are_bounded_and_key_replacement_resets_test_state() {
        let (_directory, repository) = repository().await;
        let error = repository
            .update_firecrawl(&UpdateFirecrawlConfigRequest {
                enabled: false,
                api_key_change: WebSearchApiKeyChange::Unchanged,
                concurrency: 11,
                scrape_timeout_ms: 10_000,
                max_sources_for_llm: 6,
            })
            .await
            .expect_err("out of range concurrency must fail");
        assert_eq!(error.field.as_deref(), Some("concurrency"));

        let settings = repository
            .update_firecrawl(&UpdateFirecrawlConfigRequest {
                enabled: true,
                api_key_change: WebSearchApiKeyChange::Replace {
                    value: "firecrawl-secret".into(),
                },
                concurrency: 10,
                scrape_timeout_ms: 60_000,
                max_sources_for_llm: 20,
            })
            .await
            .expect("save Firecrawl key and values");
        assert!(settings.firecrawl.has_api_key);
        assert!(!settings.firecrawl.enabled);
        assert_eq!(
            settings.firecrawl.test_status,
            WebSearchTestStatus::Untested
        );
        assert_eq!(settings.firecrawl.concurrency, 10);
        assert_eq!(settings.firecrawl.scrape_timeout_ms, 60_000);
        assert_eq!(settings.max_sources_for_llm, 20);
    }
}
