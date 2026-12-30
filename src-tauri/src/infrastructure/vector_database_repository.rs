use std::sync::Arc;

use chrono::Utc;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::infrastructure::protection::DataProtector;
use crate::modules::vector_databases::domain::{
    VectorDatabaseConfig, VectorDatabaseConnection, VectorDatabaseEngine, VectorDatabaseSettings,
    VectorDatabaseTestDetails, VectorDatabaseTestResult, VectorDatabaseTestStatus,
};

const CONFIG_SCHEMA_VERSION: i64 = 1;

#[derive(Clone)]
pub struct VectorDatabaseRepository {
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
}

#[derive(Clone)]
struct StoredTestState {
    status: VectorDatabaseTestStatus,
    tested_at: Option<String>,
    latency_ms: Option<i64>,
    code: Option<String>,
    message: Option<String>,
    details_json: String,
}

impl StoredTestState {
    fn untested() -> Self {
        Self {
            status: VectorDatabaseTestStatus::Untested,
            tested_at: None,
            latency_ms: None,
            code: None,
            message: None,
            details_json: "{}".into(),
        }
    }

    fn from_result(result: &VectorDatabaseTestResult) -> AppResult<Self> {
        Ok(Self {
            status: result.status,
            tested_at: Some(result.tested_at.clone()),
            latency_ms: Some(i64::try_from(result.latency_ms).map_err(|_| {
                AppErrorDto::new(
                    "vector_database.invalid_test_result",
                    "向量数据库测试结果无效",
                )
            })?),
            code: Some(result.code.clone()),
            message: Some(result.message.clone()),
            details_json: serde_json::to_string(&result.details()).app_error(
                "vector_database.serialize_failed",
                "无法保存向量数据库测试结果",
            )?,
        })
    }
}

impl VectorDatabaseRepository {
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

    pub async fn get_settings(&self) -> AppResult<VectorDatabaseSettings> {
        let default_key: Option<String> = sqlx::query_scalar(
            "SELECT default_engine FROM vector_database_preferences WHERE singleton_id = 1",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error(
            "vector_database.storage_read_failed",
            "无法读取默认向量数据库引擎",
        )?;
        let default_engine = default_key.as_deref().map(parse_engine).transpose()?;
        let rows = sqlx::query(
            "SELECT engine, name, schema_version, config_json, protected_secret IS NOT NULL AS has_secret, \
             test_status, last_tested_at, last_latency_ms, last_result_code, last_result_message, \
             test_details_json, created_at, updated_at FROM vector_database_configs \
             ORDER BY CASE engine WHEN 'postgresql' THEN 0 WHEN 'qdrant' THEN 1 \
             WHEN 'milvus' THEN 2 WHEN 'weaviate' THEN 3 ELSE 4 END",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error(
            "vector_database.storage_read_failed",
            "无法读取向量数据库配置",
        )?;
        let configs = rows
            .iter()
            .map(config_from_row)
            .collect::<AppResult<Vec<_>>>()?;
        Ok(VectorDatabaseSettings {
            default_engine,
            configs,
        })
    }

    pub async fn get_config(
        &self,
        engine: VectorDatabaseEngine,
    ) -> AppResult<Option<VectorDatabaseConfig>> {
        let row = sqlx::query(
            "SELECT engine, name, schema_version, config_json, protected_secret IS NOT NULL AS has_secret, \
             test_status, last_tested_at, last_latency_ms, last_result_code, last_result_message, \
             test_details_json, created_at, updated_at FROM vector_database_configs WHERE engine = ?",
        )
        .bind(engine.as_storage_key())
        .fetch_optional(self.pool()?)
        .await
        .app_error(
            "vector_database.storage_read_failed",
            "无法读取向量数据库配置",
        )?;
        row.as_ref().map(config_from_row).transpose()
    }

    pub async fn secret(
        &self,
        engine: VectorDatabaseEngine,
    ) -> AppResult<Option<Zeroizing<String>>> {
        let protected: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT protected_secret FROM vector_database_configs WHERE engine = ?",
        )
        .bind(engine.as_storage_key())
        .fetch_optional(self.pool()?)
        .await
        .app_error(
            "vector_database.storage_read_failed",
            "无法读取向量数据库凭证",
        )?
        .flatten();
        protected
            .map(|value| {
                let plaintext = Zeroizing::new(self.protector.unprotect(&value)?);
                String::from_utf8(plaintext.to_vec())
                    .map(Zeroizing::new)
                    .map_err(|_| {
                        AppErrorDto::new(
                            "vector_database.invalid_stored_secret",
                            "已保存的向量数据库凭证无效",
                        )
                    })
            })
            .transpose()
    }

    #[cfg(test)]
    pub async fn save_config(
        &self,
        name: &str,
        connection: &VectorDatabaseConnection,
        secret: Option<&str>,
        test_result: Option<&VectorDatabaseTestResult>,
    ) -> AppResult<VectorDatabaseConfig> {
        self.save_config_with_default(name, connection, secret, test_result, false)
            .await
    }

    pub async fn save_config_with_default(
        &self,
        name: &str,
        connection: &VectorDatabaseConnection,
        secret: Option<&str>,
        test_result: Option<&VectorDatabaseTestResult>,
        make_default: bool,
    ) -> AppResult<VectorDatabaseConfig> {
        let engine = connection.engine();
        let config_json = serde_json::to_string(connection)
            .app_error("vector_database.serialize_failed", "无法保存向量数据库配置")?;
        let old_secret = self.secret(engine).await?;
        let existing = sqlx::query(
            "SELECT config_json, test_status, last_tested_at, last_latency_ms, last_result_code, \
             last_result_message, test_details_json FROM vector_database_configs WHERE engine = ?",
        )
        .bind(engine.as_storage_key())
        .fetch_optional(self.pool()?)
        .await
        .app_error(
            "vector_database.storage_read_failed",
            "无法读取向量数据库配置",
        )?;
        let secret_matches = match (old_secret.as_deref(), secret) {
            (None, None) => true,
            (Some(left), Some(right)) => left == right,
            _ => false,
        };
        let unchanged = existing
            .as_ref()
            .and_then(|row| row.try_get::<String, _>("config_json").ok())
            .is_some_and(|stored| stored == config_json)
            && secret_matches;
        let test_state = if let Some(result) = test_result {
            StoredTestState::from_result(result)?
        } else if unchanged {
            existing
                .as_ref()
                .map(stored_test_from_row)
                .transpose()?
                .unwrap_or_else(StoredTestState::untested)
        } else {
            StoredTestState::untested()
        };
        let protected_secret = secret
            .map(|value| self.protector.protect(value.as_bytes()))
            .transpose()?;
        let now = Utc::now().to_rfc3339();
        let pool = self.pool()?;
        let mut transaction = pool.begin().await.app_error(
            "vector_database.storage_write_failed",
            "无法保存向量数据库配置",
        )?;
        sqlx::query(
            "INSERT INTO vector_database_configs \
             (engine, name, schema_version, config_json, protected_secret, test_status, \
              last_tested_at, last_latency_ms, last_result_code, last_result_message, \
              test_details_json, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(engine) DO UPDATE SET name = excluded.name, \
              schema_version = excluded.schema_version, config_json = excluded.config_json, \
              protected_secret = excluded.protected_secret, test_status = excluded.test_status, \
              last_tested_at = excluded.last_tested_at, last_latency_ms = excluded.last_latency_ms, \
              last_result_code = excluded.last_result_code, \
              last_result_message = excluded.last_result_message, \
              test_details_json = excluded.test_details_json, updated_at = excluded.updated_at",
        )
        .bind(engine.as_storage_key())
        .bind(name)
        .bind(CONFIG_SCHEMA_VERSION)
        .bind(config_json)
        .bind(protected_secret)
        .bind(test_state.status.as_storage_key())
        .bind(test_state.tested_at)
        .bind(test_state.latency_ms)
        .bind(test_state.code)
        .bind(test_state.message)
        .bind(test_state.details_json)
        .bind(&now)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .app_error(
            "vector_database.storage_write_failed",
            "无法保存向量数据库配置",
        )?;
        sqlx::query(
            "UPDATE vector_database_preferences SET default_engine = ?, updated_at = ? \
             WHERE singleton_id = 1 AND (default_engine IS NULL OR ?)",
        )
        .bind(engine.as_storage_key())
        .bind(&now)
        .bind(make_default)
        .execute(&mut *transaction)
        .await
        .app_error(
            "vector_database.storage_write_failed",
            "无法保存默认向量数据库引擎",
        )?;
        transaction.commit().await.app_error(
            "vector_database.storage_write_failed",
            "无法提交向量数据库配置",
        )?;
        self.get_config(engine).await?.ok_or_else(|| {
            AppErrorDto::new(
                "vector_database.storage_read_failed",
                "保存后无法读取向量数据库配置",
            )
        })
    }

    pub async fn record_test_if_matching(
        &self,
        connection: &VectorDatabaseConnection,
        secret: Option<&str>,
        result: &VectorDatabaseTestResult,
    ) -> AppResult<bool> {
        let engine = connection.engine();
        let Some(config) = self.get_config(engine).await? else {
            return Ok(false);
        };
        if config.connection != *connection {
            return Ok(false);
        }
        let stored_secret = self.secret(engine).await?;
        let secret_matches = match (stored_secret.as_deref(), secret) {
            (None, None) => true,
            (Some(left), Some(right)) => left == right,
            _ => false,
        };
        if !secret_matches {
            return Ok(false);
        }
        let state = StoredTestState::from_result(result)?;
        sqlx::query(
            "UPDATE vector_database_configs SET test_status = ?, last_tested_at = ?, \
             last_latency_ms = ?, last_result_code = ?, last_result_message = ?, \
             test_details_json = ?, updated_at = ? WHERE engine = ?",
        )
        .bind(state.status.as_storage_key())
        .bind(state.tested_at)
        .bind(state.latency_ms)
        .bind(state.code)
        .bind(state.message)
        .bind(state.details_json)
        .bind(Utc::now().to_rfc3339())
        .bind(engine.as_storage_key())
        .execute(self.pool()?)
        .await
        .app_error(
            "vector_database.storage_write_failed",
            "无法保存向量数据库测试结果",
        )?;
        Ok(true)
    }

    pub async fn set_default(
        &self,
        engine: VectorDatabaseEngine,
    ) -> AppResult<VectorDatabaseSettings> {
        if self.get_config(engine).await?.is_none() {
            return Err(AppErrorDto::new(
                "vector_database.config_not_found",
                "请先保存该向量数据库配置",
            ));
        }
        sqlx::query(
            "UPDATE vector_database_preferences SET default_engine = ?, updated_at = ? \
             WHERE singleton_id = 1",
        )
        .bind(engine.as_storage_key())
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool()?)
        .await
        .app_error(
            "vector_database.storage_write_failed",
            "无法设置默认向量数据库引擎",
        )?;
        self.get_settings().await
    }

    pub async fn delete_config(
        &self,
        engine: VectorDatabaseEngine,
    ) -> AppResult<VectorDatabaseSettings> {
        let pool = self.pool()?;
        let mut transaction = pool.begin().await.app_error(
            "vector_database.storage_write_failed",
            "无法删除向量数据库配置",
        )?;
        let result = sqlx::query("DELETE FROM vector_database_configs WHERE engine = ?")
            .bind(engine.as_storage_key())
            .execute(&mut *transaction)
            .await
            .app_error(
                "vector_database.storage_write_failed",
                "无法删除向量数据库配置",
            )?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new(
                "vector_database.config_not_found",
                "向量数据库配置不存在",
            ));
        }
        let default_engine: Option<String> = sqlx::query_scalar(
            "SELECT default_engine FROM vector_database_preferences WHERE singleton_id = 1",
        )
        .fetch_one(&mut *transaction)
        .await
        .app_error(
            "vector_database.storage_read_failed",
            "无法读取默认向量数据库引擎",
        )?;
        if default_engine.is_none() {
            let replacement: Option<String> = sqlx::query_scalar(
                "SELECT engine FROM vector_database_configs ORDER BY \
                 CASE engine WHEN 'postgresql' THEN 0 WHEN 'qdrant' THEN 1 \
                 WHEN 'milvus' THEN 2 WHEN 'weaviate' THEN 3 ELSE 4 END LIMIT 1",
            )
            .fetch_optional(&mut *transaction)
            .await
            .app_error(
                "vector_database.storage_read_failed",
                "无法选择默认向量数据库引擎",
            )?;
            sqlx::query(
                "UPDATE vector_database_preferences SET default_engine = ?, updated_at = ? \
                 WHERE singleton_id = 1",
            )
            .bind(replacement)
            .bind(Utc::now().to_rfc3339())
            .execute(&mut *transaction)
            .await
            .app_error(
                "vector_database.storage_write_failed",
                "无法更新默认向量数据库引擎",
            )?;
        }
        transaction.commit().await.app_error(
            "vector_database.storage_write_failed",
            "无法提交向量数据库配置删除操作",
        )?;
        self.get_settings().await
    }
}

fn config_from_row(row: &SqliteRow) -> AppResult<VectorDatabaseConfig> {
    let schema_version: i64 = row.try_get("schema_version").app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    if schema_version != CONFIG_SCHEMA_VERSION {
        return Err(AppErrorDto::new(
            "vector_database.unsupported_schema_version",
            "向量数据库配置版本不受支持",
        ));
    }
    let engine_key: String = row.try_get("engine").app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    let engine = parse_engine(&engine_key)?;
    let config_json: String = row.try_get("config_json").app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    let connection: VectorDatabaseConnection = serde_json::from_str(&config_json).app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    if connection.engine() != engine {
        return Err(AppErrorDto::new(
            "vector_database.invalid_stored_config",
            "向量数据库配置类型无效",
        ));
    }
    let status_key: String = row.try_get("test_status").app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    let test_status = VectorDatabaseTestStatus::from_storage_key(&status_key).ok_or_else(|| {
        AppErrorDto::new(
            "vector_database.invalid_stored_config",
            "向量数据库测试状态无效",
        )
    })?;
    let details_json: String = row.try_get("test_details_json").app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    let test_details = if details_json == "{}" {
        VectorDatabaseTestDetails::default()
    } else {
        serde_json::from_str(&details_json).app_error(
            "vector_database.invalid_stored_config",
            "向量数据库测试详情无效",
        )?
    };
    let latency: Option<i64> = row.try_get("last_latency_ms").app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    Ok(VectorDatabaseConfig {
        engine,
        name: row.try_get("name").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        connection,
        has_secret: row.try_get::<i64, _>("has_secret").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )? != 0,
        test_status,
        last_tested_at: row.try_get("last_tested_at").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        last_latency_ms: latency.map(u64::try_from).transpose().map_err(|_| {
            AppErrorDto::new(
                "vector_database.invalid_stored_config",
                "向量数据库测试延迟无效",
            )
        })?,
        last_result_code: row.try_get("last_result_code").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        last_result_message: row.try_get("last_result_message").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        test_details,
        created_at: row.try_get("created_at").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        updated_at: row.try_get("updated_at").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
    })
}

fn stored_test_from_row(row: &SqliteRow) -> AppResult<StoredTestState> {
    let status_key: String = row.try_get("test_status").app_error(
        "vector_database.invalid_stored_config",
        "向量数据库配置无效",
    )?;
    Ok(StoredTestState {
        status: VectorDatabaseTestStatus::from_storage_key(&status_key).ok_or_else(|| {
            AppErrorDto::new(
                "vector_database.invalid_stored_config",
                "向量数据库测试状态无效",
            )
        })?,
        tested_at: row.try_get("last_tested_at").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        latency_ms: row.try_get("last_latency_ms").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        code: row.try_get("last_result_code").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        message: row.try_get("last_result_message").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
        details_json: row.try_get("test_details_json").app_error(
            "vector_database.invalid_stored_config",
            "向量数据库配置无效",
        )?,
    })
}

fn parse_engine(value: &str) -> AppResult<VectorDatabaseEngine> {
    VectorDatabaseEngine::from_storage_key(value).ok_or_else(|| {
        AppErrorDto::new(
            "vector_database.invalid_stored_config",
            "向量数据库引擎无效",
        )
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sqlx::sqlite::SqliteConnectOptions;
    use tempfile::tempdir;

    use super::*;
    use crate::infrastructure::protection::TestDataProtector;
    use crate::modules::vector_databases::domain::{PostgreSqlSslMode, WeaviateSchema};

    async fn repository() -> VectorDatabaseRepository {
        let directory = tempdir().expect("temp directory");
        let path = directory.keep().join("vector-database.sqlite3");
        let persistence = Persistence::for_test(&path, Arc::new(TestDataProtector)).await;
        VectorDatabaseRepository::from_persistence(&persistence)
    }

    fn postgres() -> VectorDatabaseConnection {
        VectorDatabaseConnection::PostgreSql {
            host: "127.0.0.1".into(),
            port: 5432,
            database: "postgres".into(),
            username: "postgres".into(),
            ssl_mode: PostgreSqlSslMode::Prefer,
        }
    }

    fn qdrant() -> VectorDatabaseConnection {
        VectorDatabaseConnection::Qdrant {
            host: "127.0.0.1".into(),
            port: Some(6333),
            use_tls: false,
            collection_prefix: "knowledge".into(),
            shard_number: Some(1),
            replication_factor: Some(1),
        }
    }

    fn milvus() -> VectorDatabaseConnection {
        VectorDatabaseConnection::Milvus {
            address: "http://127.0.0.1:19530".into(),
            database: "_default".into(),
            username: String::new(),
            collection_name: "knowledge_base".into(),
            shards_num: Some(1),
            replica_number: Some(1),
        }
    }

    fn weaviate() -> VectorDatabaseConnection {
        VectorDatabaseConnection::Weaviate {
            host: "127.0.0.1:8080".into(),
            grpc_address: "127.0.0.1:50051".into(),
            schema: Some(WeaviateSchema::Http),
            collection_prefix: "knowledge".into(),
            desire_shard_count: Some(1),
            replication_factor: Some(1),
        }
    }

    fn elasticsearch() -> VectorDatabaseConnection {
        VectorDatabaseConnection::Elasticsearch {
            addr: "http://127.0.0.1:9200".into(),
            username: String::new(),
            index_name: "knowledge_base".into(),
            number_of_shards: Some(1),
            number_of_replicas: Some(0),
        }
    }

    #[tokio::test]
    async fn engine_extension_migration_preserves_existing_data_and_default() {
        let directory = tempdir().expect("temp directory");
        let path = directory.path().join("vector-database-migration.sqlite3");
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePool::connect_with(options)
            .await
            .expect("open migration database");
        sqlx::raw_sql(include_str!(
            "../../migrations/0019_vector_database_engines.sql"
        ))
        .execute(&pool)
        .await
        .expect("apply migration 19 schema");
        sqlx::query(
            "INSERT INTO vector_database_configs \
             (engine, name, config_json, protected_secret, created_at, updated_at) \
             VALUES ('qdrant', 'Existing Qdrant', ?, ?, 'created', 'updated')",
        )
        .bind(
            r#"{"type":"qdrant","host":"127.0.0.1","port":6333,"useTls":false,"collectionPrefix":"knowledge","shardNumber":1,"replicationFactor":1}"#,
        )
        .bind(vec![1_u8, 2, 3, 4])
        .execute(&pool)
        .await
        .expect("insert existing configuration");
        sqlx::query(
            "UPDATE vector_database_preferences SET default_engine = 'qdrant' \
             WHERE singleton_id = 1",
        )
        .execute(&pool)
        .await
        .expect("set existing default");

        let mut migration = pool.begin().await.expect("begin migration transaction");
        sqlx::raw_sql(include_str!(
            "../../migrations/0020_extend_vector_database_engines.sql"
        ))
        .execute(&mut *migration)
        .await
        .expect("apply migration 20 schema");
        migration
            .commit()
            .await
            .expect("commit migration 20 schema");

        let stored: (String, Vec<u8>) = sqlx::query_as(
            "SELECT name, protected_secret FROM vector_database_configs WHERE engine = 'qdrant'",
        )
        .fetch_one(&pool)
        .await
        .expect("existing configuration remains");
        assert_eq!(stored.0, "Existing Qdrant");
        assert_eq!(stored.1, vec![1_u8, 2, 3, 4]);
        let default_engine: Option<String> = sqlx::query_scalar(
            "SELECT default_engine FROM vector_database_preferences WHERE singleton_id = 1",
        )
        .fetch_one(&pool)
        .await
        .expect("read migrated default");
        assert_eq!(default_engine.as_deref(), Some("qdrant"));

        sqlx::query(
            "INSERT INTO vector_database_configs \
             (engine, name, config_json, created_at, updated_at) \
             VALUES ('weaviate', 'Weaviate', '{}', 'created', 'updated'), \
                    ('elasticsearch', 'Elasticsearch', '{}', 'created', 'updated')",
        )
        .execute(&pool)
        .await
        .expect("new engines satisfy the migrated constraint");
        let violations: Vec<(String, i64, String, i64)> =
            sqlx::query_as("PRAGMA foreign_key_check")
                .fetch_all(&pool)
                .await
                .expect("check migrated foreign keys");
        assert!(violations.is_empty());
    }

    #[tokio::test]
    async fn checked_engine_becomes_default_on_save() {
        let repository = repository().await;
        repository
            .save_config("Qdrant", &qdrant(), None, None)
            .await
            .unwrap();
        repository
            .save_config_with_default("PostgreSQL", &postgres(), None, None, true)
            .await
            .unwrap();
        assert_eq!(
            repository.get_settings().await.unwrap().default_engine,
            Some(VectorDatabaseEngine::PostgreSql)
        );
    }

    #[tokio::test]
    async fn first_saved_engine_becomes_default_and_secret_is_not_returned() {
        let repository = repository().await;
        let config = repository
            .save_config("本地 PostgreSQL", &postgres(), Some("secret"), None)
            .await
            .expect("save config");
        assert!(config.has_secret);
        let settings = repository.get_settings().await.expect("settings");
        assert_eq!(
            settings.default_engine,
            Some(VectorDatabaseEngine::PostgreSql)
        );
        let secret = repository
            .secret(VectorDatabaseEngine::PostgreSql)
            .await
            .expect("secret");
        assert_eq!(secret.as_ref().map(|value| value.as_str()), Some("secret"));
        let (config_json, protected): (String, Vec<u8>) = sqlx::query_as(
            "SELECT config_json, protected_secret FROM vector_database_configs WHERE engine = ?",
        )
        .bind("postgresql")
        .fetch_one(repository.pool().expect("pool"))
        .await
        .expect("stored values");
        assert!(!config_json.contains("secret"));
        assert_ne!(protected, b"secret");
    }

    #[tokio::test]
    async fn connection_change_resets_test_status_but_name_change_preserves_it() {
        let repository = repository().await;
        let connection = postgres();
        repository
            .save_config("旧名称", &connection, None, None)
            .await
            .expect("save config");
        let result = VectorDatabaseTestResult {
            engine: VectorDatabaseEngine::PostgreSql,
            status: VectorDatabaseTestStatus::Healthy,
            latency_ms: 4,
            tested_at: Utc::now().to_rfc3339(),
            code: "vector_database.connection_healthy".into(),
            message: "连接成功".into(),
            warnings: Vec::new(),
            pgvector_version: Some("0.8.0".into()),
            receipt_id: "receipt".into(),
        };
        repository
            .record_test_if_matching(&connection, None, &result)
            .await
            .expect("record test");
        let renamed = repository
            .save_config("新名称", &connection, None, None)
            .await
            .expect("rename config");
        assert_eq!(renamed.test_status, VectorDatabaseTestStatus::Healthy);
        let mut changed = connection;
        if let VectorDatabaseConnection::PostgreSql { port, .. } = &mut changed {
            *port = 5433;
        }
        let changed = repository
            .save_config("新名称", &changed, None, None)
            .await
            .expect("change config");
        assert_eq!(changed.test_status, VectorDatabaseTestStatus::Untested);
    }

    #[tokio::test]
    async fn engine_is_unique_and_default_deletion_uses_the_fixed_fallback_order() {
        let repository = repository().await;
        repository
            .save_config("PostgreSQL", &postgres(), None, None)
            .await
            .expect("save postgres");
        repository
            .save_config("PostgreSQL renamed", &postgres(), None, None)
            .await
            .expect("update postgres");
        repository
            .save_config("Qdrant", &qdrant(), None, None)
            .await
            .expect("save qdrant");
        repository
            .save_config("Milvus", &milvus(), None, None)
            .await
            .expect("save milvus");
        repository
            .save_config("Weaviate", &weaviate(), None, None)
            .await
            .expect("save weaviate");
        repository
            .save_config("Elasticsearch", &elasticsearch(), None, None)
            .await
            .expect("save elasticsearch");
        let settings = repository
            .set_default(VectorDatabaseEngine::Qdrant)
            .await
            .expect("set qdrant default");
        assert_eq!(settings.configs.len(), 5);

        let settings = repository
            .delete_config(VectorDatabaseEngine::Qdrant)
            .await
            .expect("delete qdrant");
        assert_eq!(
            settings.default_engine,
            Some(VectorDatabaseEngine::PostgreSql)
        );
        assert_eq!(settings.configs.len(), 4);

        let settings = repository
            .delete_config(VectorDatabaseEngine::PostgreSql)
            .await
            .expect("delete postgres");
        assert_eq!(settings.default_engine, Some(VectorDatabaseEngine::Milvus));
        assert_eq!(settings.configs.len(), 3);
    }
}
