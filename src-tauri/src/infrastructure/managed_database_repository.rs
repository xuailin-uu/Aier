use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use sqlx::{Row, SqlitePool};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::{database::Persistence, protection::DataProtector};
use crate::modules::managed_databases::domain::*;

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(crate) mod portable;

#[derive(Clone)]
pub struct ManagedDatabaseRepository {
    pool: Option<SqlitePool>,
    protector: Arc<dyn DataProtector>,
    blocking: Arc<Semaphore>,
}

pub(crate) fn storage_error(_: impl std::fmt::Display) -> AppErrorDto {
    // Driver errors can contain bound values. Keep them out of logs and IPC.
    AppErrorDto::new(
        "database.storage_failed",
        "无法读写数据库连接配置；请检查名称是否重复或已达到连接数量上限",
    )
}

impl ManagedDatabaseRepository {
    pub fn new(persistence: &Persistence, blocking: Arc<Semaphore>) -> Self {
        Self {
            pool: persistence.pool_handle(),
            protector: persistence.data_protector(),
            blocking,
        }
    }

    pub(crate) fn blocking_slots(&self) -> Arc<Semaphore> {
        self.blocking.clone()
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地安全存储不可用"))
    }

    pub async fn list(&self) -> AppResult<Vec<DatabaseConnectionView>> {
        let rows = sqlx::query("SELECT id, schema_version, config_json, sqlite_file_path, created_at, updated_at, protected_password IS NOT NULL AS has_password FROM managed_database_connections ORDER BY name COLLATE NOCASE LIMIT 65")
            .fetch_all(self.pool()?).await.map_err(storage_error)?;
        if rows.len() > MAX_CONNECTIONS {
            return Err(storage_error("capacity"));
        }
        rows.iter()
            .map(|row| {
                let version: i64 = row.try_get("schema_version").map_err(storage_error)?;
                let config: String = row.try_get("config_json").map_err(storage_error)?;
                let config: DatabaseConnectionConfig = decode_config(&config)?;
                config.validate().map_err(storage_error)?;
                if version != i64::from(config.schema_version) {
                    return Err(storage_error("version"));
                }
                let id: String = row.try_get("id").map_err(storage_error)?;
                validate_id(&id).map_err(storage_error)?;
                Ok(DatabaseConnectionView {
                    created_at: row.try_get("created_at").map_err(storage_error)?,
                    updated_at: row.try_get("updated_at").map_err(storage_error)?,
                    latency_ms: None,
                    sqlite_file_path: if config.engine == DatabaseEngine::Sqlite {
                        row.try_get("sqlite_file_path").map_err(storage_error)?
                    } else {
                        None
                    },
                    id,
                    config,
                    has_password: row.try_get("has_password").map_err(storage_error)?,
                    state: DatabaseConnectionState::Disconnected,
                    last_error_code: None,
                })
            })
            .collect()
    }

    pub async fn get(&self, id: &str) -> AppResult<DatabaseConnectionView> {
        validate_id(id)?;
        self.list()
            .await?
            .into_iter()
            .find(|view| view.id == id)
            .ok_or_else(|| AppErrorDto::new("database.not_found", "连接不存在"))
    }

    async fn protect(
        &self,
        plaintext: Zeroizing<Vec<u8>>,
        decrypt: bool,
    ) -> AppResult<Zeroizing<Vec<u8>>> {
        let slot = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("database.closing", "应用正在关闭"))?;
        let protector = self.protector.clone();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            if decrypt {
                protector.unprotect(&plaintext)
            } else {
                protector.protect(&plaintext)
            }
            .map(Zeroizing::new)
        })
        .await
        .map_err(storage_error)?
    }

    pub async fn password(
        &self,
        id: Option<&str>,
        change: &DatabasePasswordChange,
    ) -> AppResult<Zeroizing<String>> {
        change.validate(id.is_some())?;
        if let Some(id) = id {
            self.get(id).await?;
        }
        match change {
            DatabasePasswordChange::Replace(value) => Ok(Zeroizing::new(value.clone())),
            DatabasePasswordChange::Clear => Ok(Zeroizing::new(String::new())),
            DatabasePasswordChange::Keep => {
                let id = id.ok_or_else(|| invalid("password", "没有可保留的密码"))?;
                self.get(id).await?;
                let bytes: Option<Vec<u8>> = sqlx::query_scalar(
                    "SELECT protected_password FROM managed_database_connections WHERE id = ?",
                )
                .bind(id)
                .fetch_one(self.pool()?)
                .await
                .map_err(storage_error)?;
                match bytes {
                    None => Ok(Zeroizing::new(String::new())),
                    Some(bytes) => {
                        let value = self.protect(Zeroizing::new(bytes), true).await?;
                        let text = std::str::from_utf8(&value).map_err(storage_error)?;
                        Ok(Zeroizing::new(text.to_owned()))
                    }
                }
            }
        }
    }

    pub async fn save(
        &self,
        request: &SaveDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionView> {
        self.save_with_sqlite_path(request, None).await
    }

    pub async fn save_with_sqlite_path(
        &self,
        request: &SaveDatabaseConnectionRequest,
        sqlite_file_path: Option<&Path>,
    ) -> AppResult<DatabaseConnectionView> {
        request.config.validate()?;
        request.password.validate(request.id.is_some())?;
        if request.config.engine == DatabaseEngine::Sqlite && sqlite_file_path.is_none() {
            return Err(invalid(
                "sqliteFileToken",
                "SQLite 文件授权已失效，请重新选择文件",
            ));
        }
        if let Some(id) = &request.id {
            self.get(id).await?;
        }
        let id = request
            .id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let password = match &request.password {
            DatabasePasswordChange::Replace(value) => Some(
                self.protect(Zeroizing::new(value.as_bytes().to_vec()), false)
                    .await?,
            ),
            _ => None,
        };
        let mut config = serde_json::to_value(&request.config).map_err(storage_error)?;
        if request
            .config
            .ssh
            .as_ref()
            .is_some_and(|ssh| ssh.save_password)
        {
            let secret = match &request.ssh_credentials {
                Some(value) => Some(value.clone()),
                None => match request.id.as_deref() {
                    Some(id) => self.ssh_credentials(id).await?,
                    None => None,
                },
            };
            if let Some(secret) = secret {
                if let Some(ssh) = &request.config.ssh {
                    secret.validate(ssh.authentication)?;
                }
                let plain = Zeroizing::new(serde_json::to_vec(&secret).map_err(storage_error)?);
                let protected = self.protect(plain, false).await?;
                config
                    .as_object_mut()
                    .ok_or_else(|| storage_error("config"))?
                    .insert(
                        "protectedSshCredentials".into(),
                        serde_json::to_value(protected.as_slice()).map_err(storage_error)?,
                    );
            }
        }
        let config = serde_json::to_string(&config).map_err(storage_error)?;

        let sqlite_file_path = sqlite_file_path
            .map(|path| {
                path.to_str()
                    .ok_or_else(|| invalid("sqliteFileToken", "SQLite 文件路径无法编码"))
            })
            .transpose()?;
        if request.id.is_some() {
            let keep = matches!(request.password, DatabasePasswordChange::Keep);
            sqlx::query("UPDATE managed_database_connections SET schema_version = 1, name = ?, config_json = ?, protected_password = CASE WHEN ? THEN protected_password ELSE ? END, sqlite_file_path = ?, updated_at = ? WHERE id = ?")
                .bind(&request.config.name).bind(config).bind(keep).bind(password.as_deref().map(|v| v.as_slice())).bind(sqlite_file_path).bind(Utc::now().to_rfc3339()).bind(&id)
                .execute(self.pool()?).await.map_err(storage_error)?;
        } else {
            let created_at = Utc::now().to_rfc3339();
            sqlx::query("INSERT INTO managed_database_connections(id, schema_version, name, config_json, protected_password, sqlite_file_path, created_at, updated_at) VALUES (?, 1, ?, ?, ?, ?, ?, ?)")
                .bind(&id).bind(&request.config.name).bind(config).bind(password.as_deref().map(|v| v.as_slice())).bind(sqlite_file_path).bind(&created_at).bind(&created_at)
                .execute(self.pool()?).await.map_err(storage_error)?;
        }
        self.get(&id).await
    }

    pub async fn ssh_credentials(&self, id: &str) -> AppResult<Option<DatabaseSshCredentials>> {
        self.get(id).await?;
        let raw: String =
            sqlx::query_scalar("SELECT config_json FROM managed_database_connections WHERE id = ?")
                .bind(id)
                .fetch_one(self.pool()?)
                .await
                .map_err(storage_error)?;
        let mut value: serde_json::Value = serde_json::from_str(&raw).map_err(storage_error)?;
        let Some(protected) = value
            .as_object_mut()
            .and_then(|map| map.remove("protectedSshCredentials"))
        else {
            return Ok(None);
        };
        let bytes: Vec<u8> = serde_json::from_value(protected).map_err(storage_error)?;
        if bytes.len() > 128 * 1024 {
            return Err(storage_error("SSH credential size"));
        }
        let plain = self.protect(Zeroizing::new(bytes), true).await?;
        serde_json::from_slice(&plain)
            .map(Some)
            .map_err(storage_error)
    }

    pub async fn sqlite_file_path(&self, id: &str) -> AppResult<PathBuf> {
        validate_id(id)?;
        let view = self.get(id).await?;
        if view.config.engine != DatabaseEngine::Sqlite {
            return Err(invalid("engine", "连接不是 SQLite 文件连接"));
        }
        let path: Option<String> = sqlx::query_scalar(
            "SELECT sqlite_file_path FROM managed_database_connections WHERE id = ?",
        )
        .bind(id)
        .fetch_one(self.pool()?)
        .await
        .map_err(storage_error)?;
        path.map(PathBuf::from)
            .ok_or_else(|| invalid("sqliteFileToken", "SQLite 文件授权已失效，请重新选择文件"))
    }

    pub async fn copy(&self, id: &str) -> AppResult<DatabaseConnectionView> {
        let mut source = self.get(id).await?.config;
        source.auto_connect = false;
        if let Some(ssh) = &mut source.ssh {
            ssh.save_password = false;
        }
        let sqlite_file_path = if source.engine == DatabaseEngine::Sqlite {
            Some(self.sqlite_file_path(id).await?)
        } else {
            None
        };
        let names = self.list().await?;
        let base: String = source.name.chars().take(65).collect();
        for index in 1..=MAX_CONNECTIONS + 1 {
            source.name = format!("{base} 副本 {index}");
            if names
                .iter()
                .all(|view| !view.config.name.eq_ignore_ascii_case(&source.name))
            {
                return self
                    .save_with_sqlite_path(
                        &SaveDatabaseConnectionRequest {
                            ssh_credentials: None,
                            id: None,
                            config: source,
                            password: DatabasePasswordChange::Clear,
                        },
                        sqlite_file_path.as_deref(),
                    )
                    .await;
            }
        }
        Err(storage_error("capacity"))
    }

    pub async fn delete(&self, id: &str) -> AppResult<()> {
        self.get(id).await?;
        sqlx::query("DELETE FROM managed_database_connections WHERE id = ?")
            .bind(id)
            .execute(self.pool()?)
            .await
            .map_err(storage_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::protection::TestDataProtector;

    #[tokio::test]
    async fn migration_upgrades_existing_application_data_without_touching_it() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool");
        for migration in sqlx::migrate!("./migrations")
            .iter()
            .filter(|migration| migration.version < 26)
        {
            sqlx::raw_sql(migration.sql.clone())
                .execute(&pool)
                .await
                .expect("existing schema");
        }
        sqlx::query("INSERT INTO quick_drafts(id, name, content, created_at, updated_at) VALUES ('existing', '保留草稿', 'original content', 'created', 'updated')").execute(&pool).await.expect("seed old data");
        sqlx::raw_sql(include_str!(
            "../../migrations/0026_managed_database_connections.sql"
        ))
        .execute(&pool)
        .await
        .expect("upgrade");
        let content: String =
            sqlx::query_scalar("SELECT content FROM quick_drafts WHERE id = 'existing'")
                .fetch_one(&pool)
                .await
                .expect("preserved");
        assert_eq!(content, "original content");
        let violations: Vec<(String, i64, String, i64)> =
            sqlx::query_as("PRAGMA foreign_key_check")
                .fetch_all(&pool)
                .await
                .expect("foreign keys");
        assert!(violations.is_empty());
        pool.close().await;
    }

    #[tokio::test]
    async fn connection_dates_preserve_unknown_history_and_creation_on_edits() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("pool");
        for migration in sqlx::migrate!("./migrations")
            .iter()
            .filter(|migration| migration.version < 28)
        {
            sqlx::raw_sql(migration.sql.clone())
                .execute(&pool)
                .await
                .expect("old schema");
        }
        let old_id = uuid::Uuid::new_v4().to_string();
        let old_config = config();
        sqlx::query("INSERT INTO managed_database_connections(id,schema_version,name,config_json,updated_at) VALUES (?,1,?,?,?)")
            .bind(&old_id).bind(&old_config.name).bind(serde_json::to_string(&old_config).expect("config")).bind("2020-01-01T00:00:00Z").execute(&pool).await.expect("historical row");
        sqlx::raw_sql(include_str!(
            "../../migrations/0028_managed_database_connection_created_at.sql"
        ))
        .execute(&pool)
        .await
        .expect("creation date migration");
        let repository = ManagedDatabaseRepository {
            pool: Some(pool.clone()),
            protector: Arc::new(TestDataProtector),
            blocking: Arc::new(Semaphore::new(4)),
        };
        let old = repository
            .get(&old_id)
            .await
            .expect("historical connection");
        assert!(old.created_at.is_none());
        assert_eq!(old.updated_at, "2020-01-01T00:00:00Z");
        let mut new_config = config();
        new_config.name = "新建连接日期测试".into();
        let created = repository
            .save(&SaveDatabaseConnectionRequest {
                id: None,
                config: new_config.clone(),
                password: DatabasePasswordChange::Clear,
                ssh_credentials: None,
            })
            .await
            .expect("create");
        assert!(created.created_at.is_some());
        assert_eq!(
            created.created_at.as_deref(),
            Some(created.updated_at.as_str())
        );
        new_config.note = "edited".into();
        let updated = repository
            .save(&SaveDatabaseConnectionRequest {
                id: Some(created.id),
                config: new_config,
                password: DatabasePasswordChange::Keep,
                ssh_credentials: None,
            })
            .await
            .expect("edit");
        assert_eq!(updated.created_at, created.created_at);
        assert_eq!(updated.config.note, "edited");
        let history = repository
            .save(&SaveDatabaseConnectionRequest {
                id: Some(old_id),
                config: old_config,
                password: DatabasePasswordChange::Keep,
                ssh_credentials: None,
            })
            .await
            .expect("edit historical");
        assert!(history.created_at.is_none());
        assert_ne!(history.updated_at, "2020-01-01T00:00:00Z");
        pool.close().await;
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_dpapi_credentials_survive_repository_reopen() {
        use crate::infrastructure::protection::UserDataProtector;
        let dir = tempfile::tempdir().expect("temp");
        let path = dir.path().join("dpapi.db");
        let persistence = Persistence::for_test(&path, Arc::new(UserDataProtector)).await;
        let repository = ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4)));
        let view = repository
            .save(&SaveDatabaseConnectionRequest {
                ssh_credentials: None,
                id: None,
                config: config(),
                password: DatabasePasswordChange::Replace("isolated DPAPI test".into()),
            })
            .await
            .expect("protect");
        persistence.close().await;
        let persistence = Persistence::for_test(&path, Arc::new(UserDataProtector)).await;
        let repository = ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4)));
        assert_eq!(
            &**repository
                .password(Some(&view.id), &DatabasePasswordChange::Keep)
                .await
                .expect("unprotect"),
            "isolated DPAPI test"
        );
        persistence.close().await;
    }

    #[tokio::test]
    async fn persists_protected_password_and_copy_clears_credentials_and_autoconnect() {
        let directory = tempfile::tempdir().expect("temp");
        let path = directory.path().join("test.sqlite3");
        let persistence = Persistence::for_test(&path, Arc::new(TestDataProtector)).await;
        let repository = ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4)));
        let mut config = config();
        config.auto_connect = true;
        let original = repository
            .save(&SaveDatabaseConnectionRequest {
                ssh_credentials: None,
                id: None,
                config,
                password: DatabasePasswordChange::Replace("private password".into()),
            })
            .await
            .expect("save");
        assert!(original.has_password);
        let serialized = serde_json::to_string(&original).expect("serialize");
        assert!(!serialized.contains("private password"));
        let stored: Vec<u8> = sqlx::query_scalar(
            "SELECT protected_password FROM managed_database_connections WHERE id = ?",
        )
        .bind(&original.id)
        .fetch_one(repository.pool().expect("pool"))
        .await
        .expect("stored");
        assert_ne!(stored, b"private password");
        let copy = repository.copy(&original.id).await.expect("copy");
        assert_ne!(copy.id, original.id);
        assert!(!copy.has_password);
        assert!(!copy.config.auto_connect);
        assert_eq!(
            &**repository
                .password(Some(&original.id), &DatabasePasswordChange::Keep)
                .await
                .expect("password"),
            "private password"
        );
        let mut config = original.config.clone();
        config.note = "changed".into();
        repository
            .save(&SaveDatabaseConnectionRequest {
                ssh_credentials: None,
                id: Some(original.id.clone()),
                config,
                password: DatabasePasswordChange::Keep,
            })
            .await
            .expect("keep");
        persistence.close().await;
        let restored = Persistence::for_test(&path, Arc::new(TestDataProtector)).await;
        let restored = ManagedDatabaseRepository::new(&restored, Arc::new(Semaphore::new(4)));
        assert_eq!(
            restored
                .get(&original.id)
                .await
                .expect("restore")
                .config
                .note,
            "changed"
        );
        assert_eq!(
            &**restored
                .password(Some(&original.id), &DatabasePasswordChange::Keep)
                .await
                .expect("restored secret"),
            "private password"
        );
        restored.delete(&original.id).await.expect("delete");
        assert_eq!(
            restored.get(&original.id).await.expect_err("missing").code,
            "database.not_found"
        );
    }

    #[tokio::test]
    async fn rejects_duplicate_names_and_enforces_capacity_without_overwrite() {
        let dir = tempfile::tempdir().expect("temp");
        let persistence =
            Persistence::for_test(&dir.path().join("test.db"), Arc::new(TestDataProtector)).await;
        let repository = ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4)));
        for index in 0..MAX_CONNECTIONS {
            let mut config = config();
            config.name = format!("connection {index}");
            repository
                .save(&SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config,
                    password: DatabasePasswordChange::Clear,
                })
                .await
                .expect("save");
        }
        assert!(
            repository
                .save(&SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config: config(),
                    password: DatabasePasswordChange::Clear
                })
                .await
                .is_err()
        );
        assert_eq!(
            repository.list().await.expect("list").len(),
            MAX_CONNECTIONS
        );
        let original = repository.list().await.expect("list")[0].clone();
        repository
            .save(&SaveDatabaseConnectionRequest {
                ssh_credentials: None,
                id: Some(original.id.clone()),
                config: original.config,
                password: DatabasePasswordChange::Clear,
            })
            .await
            .expect("update at capacity");
        repository.delete(&original.id).await.expect("delete");
        let mut duplicate = config();
        duplicate.name = "connection 1".into();
        assert!(
            repository
                .save(&SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config: duplicate,
                    password: DatabasePasswordChange::Clear
                })
                .await
                .is_err()
        );
        persistence.close().await;
    }
}

fn decode_config(raw: &str) -> AppResult<DatabaseConnectionConfig> {
    let mut value: serde_json::Value = serde_json::from_str(raw).map_err(storage_error)?;
    if let Some(map) = value.as_object_mut() {
        map.remove("protectedSshCredentials");
    }
    serde_json::from_value(value).map_err(storage_error)
}
