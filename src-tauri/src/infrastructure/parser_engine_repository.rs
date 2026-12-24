use std::sync::Arc;

use chrono::Utc;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::infrastructure::protection::DataProtector;
use crate::modules::parser_engines::domain::{
    MarkItDownConfig, MarkItDownSettings, MinerUConfig, MinerUSettings, ParserEngineKind,
    ParserEngineSettings, ParserEngineTestResult, ParserEngineTestSnapshot, ParserEngineTestStatus,
};

const CONFIG_SCHEMA_VERSION: i64 = 1;

#[derive(Clone)]
pub struct ParserEngineRepository {
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
}

impl ParserEngineRepository {
    pub fn from_persistence(persistence: &Persistence) -> Self {
        Self {
            pool: persistence.pool_handle(),
            protector: persistence.data_protector(),
        }
    }

    pub async fn get_settings(&self) -> AppResult<ParserEngineSettings> {
        Ok(ParserEngineSettings {
            mark_it_down: self.get_markitdown().await?,
            miner_u: self.get_mineru().await?,
        })
    }

    pub async fn get_markitdown(&self) -> AppResult<MarkItDownSettings> {
        let row = self.row(ParserEngineKind::MarkItDown).await?;
        Ok(MarkItDownSettings {
            config: parse_config(&row, ParserEngineKind::MarkItDown)?,
            test: test_snapshot(&row)?,
            updated_at: row
                .try_get("updated_at")
                .app_error("parser_engine.invalid_stored_config", "MarkItDown 配置无效")?,
        })
    }

    pub async fn get_mineru(&self) -> AppResult<MinerUSettings> {
        let row = self.row(ParserEngineKind::MinerU).await?;
        Ok(MinerUSettings {
            config: parse_config(&row, ParserEngineKind::MinerU)?,
            has_api_key: row
                .try_get::<i64, _>("has_secret")
                .app_error("parser_engine.invalid_stored_config", "MinerU 配置无效")?
                != 0,
            test: test_snapshot(&row)?,
            updated_at: row
                .try_get("updated_at")
                .app_error("parser_engine.invalid_stored_config", "MinerU 配置无效")?,
        })
    }

    pub async fn api_key(&self) -> AppResult<Option<Zeroizing<String>>> {
        let protected: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT protected_secret FROM parser_engine_configs WHERE engine = 'mineru'",
        )
        .fetch_optional(self.pool()?)
        .await
        .app_error(
            "parser_engine.storage_read_failed",
            "无法读取 MinerU API 凭证",
        )?
        .flatten();
        protected
            .map(|value| {
                let plaintext = Zeroizing::new(self.protector.unprotect(&value)?);
                String::from_utf8(plaintext.to_vec())
                    .map(Zeroizing::new)
                    .map_err(|_| {
                        AppErrorDto::new(
                            "parser_engine.invalid_stored_secret",
                            "已保存的 MinerU API 凭证无效",
                        )
                    })
            })
            .transpose()
    }

    pub async fn save_markitdown(
        &self,
        config: &MarkItDownConfig,
    ) -> AppResult<MarkItDownSettings> {
        self.save_config(ParserEngineKind::MarkItDown, config, None, None)
            .await?;
        self.get_markitdown().await
    }

    pub async fn save_mineru(
        &self,
        config: &MinerUConfig,
        api_key: Option<&str>,
        tested_draft: Option<&ParserEngineTestResult>,
    ) -> AppResult<MinerUSettings> {
        self.save_config(ParserEngineKind::MinerU, config, api_key, tested_draft)
            .await?;
        self.get_mineru().await
    }

    pub async fn record_markitdown_test_if_matching(
        &self,
        config: &MarkItDownConfig,
        result: &ParserEngineTestResult,
    ) -> AppResult<bool> {
        self.record_test_if_matching(ParserEngineKind::MarkItDown, config, None, result)
            .await
    }

    pub async fn record_mineru_test_if_matching(
        &self,
        config: &MinerUConfig,
        api_key: Option<&str>,
        result: &ParserEngineTestResult,
    ) -> AppResult<bool> {
        self.record_test_if_matching(ParserEngineKind::MinerU, config, api_key, result)
            .await
    }

    async fn row(&self, engine: ParserEngineKind) -> AppResult<SqliteRow> {
        sqlx::query(
            "SELECT engine, schema_version, config_json, protected_secret IS NOT NULL AS has_secret, \
             test_status, last_tested_at, last_latency_ms, last_result_code, last_result_message, \
             last_result_details, updated_at FROM parser_engine_configs WHERE engine = ?",
        )
        .bind(engine.as_storage_key())
        .fetch_optional(self.pool()?)
        .await
        .app_error(
            "parser_engine.storage_read_failed",
            "无法读取解析引擎配置",
        )?
        .ok_or_else(|| {
            AppErrorDto::new(
                "parser_engine.config_not_found",
                "解析引擎默认配置缺失",
            )
        })
    }

    async fn save_config<T: serde::Serialize>(
        &self,
        engine: ParserEngineKind,
        config: &T,
        secret: Option<&str>,
        tested_draft: Option<&ParserEngineTestResult>,
    ) -> AppResult<()> {
        let config_json = serde_json::to_string(config)
            .app_error("parser_engine.serialize_failed", "无法保存解析引擎配置")?;
        let existing = self.row(engine).await?;
        let old_config: String = existing
            .try_get("config_json")
            .app_error("parser_engine.invalid_stored_config", "解析引擎配置无效")?;
        let old_secret = if engine == ParserEngineKind::MinerU {
            self.api_key().await?
        } else {
            None
        };
        let secret_matches = match (old_secret.as_deref(), secret) {
            (None, None) => true,
            (Some(left), Some(right)) => left == right,
            _ => false,
        };
        let snapshot = if let Some(result) = tested_draft {
            result.snapshot()
        } else if old_config == config_json && secret_matches {
            test_snapshot(&existing)?
        } else {
            ParserEngineTestSnapshot::default()
        };
        let protected_secret = secret
            .map(|value| self.protector.protect(value.as_bytes()))
            .transpose()?;
        let latency = stored_latency(snapshot.last_latency_ms)?;
        sqlx::query(
            "UPDATE parser_engine_configs SET schema_version = ?, config_json = ?, \
             protected_secret = ?, test_status = ?, last_tested_at = ?, last_latency_ms = ?, \
             last_result_code = ?, last_result_message = ?, last_result_details = ?, updated_at = ? \
             WHERE engine = ?",
        )
        .bind(CONFIG_SCHEMA_VERSION)
        .bind(config_json)
        .bind(protected_secret)
        .bind(snapshot.status.as_storage_key())
        .bind(snapshot.last_tested_at)
        .bind(latency)
        .bind(snapshot.last_result_code)
        .bind(snapshot.last_result_message)
        .bind(snapshot.last_result_details)
        .bind(Utc::now().to_rfc3339())
        .bind(engine.as_storage_key())
        .execute(self.pool()?)
        .await
        .app_error(
            "parser_engine.storage_write_failed",
            "无法保存解析引擎配置",
        )?;
        Ok(())
    }

    async fn record_test_if_matching<T: serde::Serialize>(
        &self,
        engine: ParserEngineKind,
        config: &T,
        secret: Option<&str>,
        result: &ParserEngineTestResult,
    ) -> AppResult<bool> {
        let row = self.row(engine).await?;
        let stored_config: String = row
            .try_get("config_json")
            .app_error("parser_engine.invalid_stored_config", "解析引擎配置无效")?;
        let config_json = serde_json::to_string(config)
            .app_error("parser_engine.serialize_failed", "无法校验解析引擎配置")?;
        if stored_config != config_json {
            return Ok(false);
        }
        if engine == ParserEngineKind::MinerU {
            let stored_secret = self.api_key().await?;
            let secret_matches = match (stored_secret.as_deref(), secret) {
                (None, None) => true,
                (Some(left), Some(right)) => left == right,
                _ => false,
            };
            if !secret_matches {
                return Ok(false);
            }
        }
        let snapshot = result.snapshot();
        let latency = stored_latency(snapshot.last_latency_ms)?;
        sqlx::query(
            "UPDATE parser_engine_configs SET test_status = ?, last_tested_at = ?, \
             last_latency_ms = ?, last_result_code = ?, last_result_message = ?, \
             last_result_details = ?, updated_at = ? WHERE engine = ?",
        )
        .bind(snapshot.status.as_storage_key())
        .bind(snapshot.last_tested_at)
        .bind(latency)
        .bind(snapshot.last_result_code)
        .bind(snapshot.last_result_message)
        .bind(snapshot.last_result_details)
        .bind(Utc::now().to_rfc3339())
        .bind(engine.as_storage_key())
        .execute(self.pool()?)
        .await
        .app_error(
            "parser_engine.storage_write_failed",
            "无法保存解析引擎测试结果",
        )?;
        Ok(true)
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地安全存储不可用"))
    }
}

fn parse_config<T: serde::de::DeserializeOwned>(
    row: &SqliteRow,
    expected_engine: ParserEngineKind,
) -> AppResult<T> {
    let schema_version: i64 = row
        .try_get("schema_version")
        .app_error("parser_engine.invalid_stored_config", "解析引擎配置无效")?;
    let engine_key: String = row
        .try_get("engine")
        .app_error("parser_engine.invalid_stored_config", "解析引擎配置无效")?;
    if schema_version != CONFIG_SCHEMA_VERSION
        || ParserEngineKind::from_storage_key(&engine_key) != Some(expected_engine)
    {
        return Err(AppErrorDto::new(
            "parser_engine.unsupported_schema_version",
            "解析引擎配置版本不受支持",
        ));
    }
    let config_json: String = row
        .try_get("config_json")
        .app_error("parser_engine.invalid_stored_config", "解析引擎配置无效")?;
    serde_json::from_str(&config_json)
        .app_error("parser_engine.invalid_stored_config", "解析引擎配置无效")
}

fn test_snapshot(row: &SqliteRow) -> AppResult<ParserEngineTestSnapshot> {
    let status: String = row.try_get("test_status").app_error(
        "parser_engine.invalid_stored_config",
        "解析引擎测试状态无效",
    )?;
    let latency: Option<i64> = row.try_get("last_latency_ms").app_error(
        "parser_engine.invalid_stored_config",
        "解析引擎测试结果无效",
    )?;
    Ok(ParserEngineTestSnapshot {
        status: ParserEngineTestStatus::from_storage_key(&status).ok_or_else(|| {
            AppErrorDto::new(
                "parser_engine.invalid_stored_config",
                "解析引擎测试状态无效",
            )
        })?,
        last_tested_at: row.try_get("last_tested_at").app_error(
            "parser_engine.invalid_stored_config",
            "解析引擎测试结果无效",
        )?,
        last_latency_ms: latency.map(u64::try_from).transpose().map_err(|_| {
            AppErrorDto::new(
                "parser_engine.invalid_stored_config",
                "解析引擎测试延迟无效",
            )
        })?,
        last_result_code: row.try_get("last_result_code").app_error(
            "parser_engine.invalid_stored_config",
            "解析引擎测试结果无效",
        )?,
        last_result_message: row.try_get("last_result_message").app_error(
            "parser_engine.invalid_stored_config",
            "解析引擎测试结果无效",
        )?,
        last_result_details: row.try_get("last_result_details").app_error(
            "parser_engine.invalid_stored_config",
            "解析引擎测试结果无效",
        )?,
    })
}

fn stored_latency(value: Option<u64>) -> AppResult<Option<i64>> {
    value
        .map(i64::try_from)
        .transpose()
        .map_err(|_| AppErrorDto::new("parser_engine.invalid_test_result", "解析引擎测试延迟无效"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::TestDataProtector;
    use crate::modules::parser_engines::domain::{MinerUInvocationMode, MinerUTier};

    async fn repository() -> (tempfile::TempDir, Persistence, ParserEngineRepository) {
        let directory = tempfile::tempdir().expect("tempdir");
        let persistence = Persistence::for_test(
            &directory.path().join("parser-engines.sqlite3"),
            Arc::new(TestDataProtector),
        )
        .await;
        assert!(persistence.is_available());
        let repository = ParserEngineRepository::from_persistence(&persistence);
        (directory, persistence, repository)
    }

    #[tokio::test]
    async fn seeded_defaults_are_available() {
        let (_directory, persistence, repository) = repository().await;
        let settings = repository.get_settings().await.expect("settings");
        assert_eq!(settings.mark_it_down.config, MarkItDownConfig::default());
        assert_eq!(settings.miner_u.config, MinerUConfig::default());
        assert!(!settings.miner_u.has_api_key);
        persistence.close().await;
    }

    #[tokio::test]
    async fn mineru_api_key_is_protected_and_never_returned() {
        let (_directory, persistence, repository) = repository().await;
        let config = MinerUConfig {
            mode: MinerUInvocationMode::Api,
            executable_path: "mineru".into(),
            api_base_url: "https://mineru.example.com".into(),
            tier: MinerUTier::Advanced,
            timeout_seconds: 45,
        };
        let saved = repository
            .save_mineru(&config, Some("secret-key"), None)
            .await
            .expect("save");
        assert!(saved.has_api_key);
        assert_eq!(saved.config, config);
        assert_eq!(
            repository
                .api_key()
                .await
                .expect("key")
                .as_deref()
                .map(|value| value.as_str()),
            Some("secret-key")
        );
        let serialized = serde_json::to_string(&saved).expect("serialize");
        assert!(!serialized.contains("secret-key"));
        persistence.close().await;
    }
}
