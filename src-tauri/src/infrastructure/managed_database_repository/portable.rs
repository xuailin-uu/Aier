use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{ManagedDatabaseRepository, decode_config, storage_error};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::cloud_document_files::{atomic_json, ensure_safe_path},
    modules::managed_databases::domain::{
        DatabaseConnectionConfig, DatabaseEngine, MAX_CONNECTIONS,
    },
};

const FORMAT: &str = "developer-toolbox.database-connections";
// The repository permits 64 records and a 64 KiB public CA per connection.
// This is a parser budget for that complete collection with JSON escaping.
const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    format: String,
    schema_version: u8,
    library: ConnectionLibrary,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConnectionLibrary {
    profiles: Vec<DatabaseConnectionConfig>,
    excluded_local_sqlite: usize,
    excluded_linked_ssh: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ConnectionPreview {
    pub added: usize,
    pub duplicate: usize,
    pub conflict: usize,
    pub excluded: usize,
    insert: Vec<DatabaseConnectionConfig>,
}

impl ConnectionLibrary {
    pub(crate) fn read(path: &Path) -> AppResult<Self> {
        ensure_safe_path(path).map_err(|_| invalid_package())?;
        let file = fs::File::open(path).map_err(|_| invalid_package())?;
        let metadata = file.metadata().map_err(|_| invalid_package())?;
        if !metadata.is_file() || metadata.len() > MAX_BYTES {
            return Err(invalid_package());
        }
        let envelope: Envelope =
            serde_json::from_reader(std::io::BufReader::new(file.take(MAX_BYTES + 1)))
                .map_err(|_| invalid_package())?;
        if envelope.format != FORMAT
            || envelope.schema_version != 1
            || envelope.sha256 != digest(&envelope.library)?
        {
            return Err(invalid_package());
        }
        envelope.library.validate()?;
        Ok(envelope.library)
    }

    pub(crate) fn write(self, path: &Path) -> AppResult<()> {
        self.validate()?;
        let sha256 = digest(&self)?;
        atomic_json(
            path,
            &Envelope {
                format: FORMAT.into(),
                schema_version: 1,
                library: self,
                sha256,
            },
        )
        .map_err(|_| AppErrorDto::new("database.export_failed", "无法保存数据库连接数据包"))
    }

    pub(crate) fn counts(&self) -> (usize, usize) {
        (
            self.profiles.len(),
            self.excluded_local_sqlite + self.excluded_linked_ssh,
        )
    }

    fn validate(&self) -> AppResult<()> {
        let excluded = self
            .excluded_local_sqlite
            .checked_add(self.excluded_linked_ssh)
            .ok_or_else(invalid_package)?;
        let total = self
            .profiles
            .len()
            .checked_add(excluded)
            .ok_or_else(invalid_package)?;
        if total > MAX_CONNECTIONS {
            return Err(invalid_package());
        }
        let mut names = BTreeSet::new();
        for config in &self.profiles {
            validate_portable(config)?;
            if !names.insert(config.name.to_ascii_lowercase()) {
                return Err(invalid_package());
            }
        }
        Ok(())
    }

    fn preview(&self, existing: Vec<DatabaseConnectionConfig>) -> AppResult<ConnectionPreview> {
        let indices: BTreeMap<_, _> = existing
            .into_iter()
            .map(|config| (config.name.to_ascii_lowercase(), sanitize(config)))
            .collect();
        let mut preview = ConnectionPreview {
            added: 0,
            duplicate: 0,
            conflict: 0,
            excluded: self.counts().1,
            insert: Vec::new(),
        };
        for candidate in &self.profiles {
            match indices.get(&candidate.name.to_ascii_lowercase()) {
                Some(saved) if saved == candidate => preview.duplicate += 1,
                Some(_) => preview.conflict += 1,
                None => preview.insert.push(candidate.clone()),
            }
        }
        preview.added = preview.insert.len();
        if indices.len() + preview.added > MAX_CONNECTIONS {
            return Err(AppErrorDto::new(
                "database.import_capacity",
                "导入将超出本地连接配置的现有容量",
            ));
        }
        Ok(preview)
    }
}

impl ManagedDatabaseRepository {
    pub(crate) async fn portable_library(&self) -> AppResult<ConnectionLibrary> {
        let mut library = ConnectionLibrary {
            profiles: Vec::new(),
            excluded_local_sqlite: 0,
            excluded_linked_ssh: 0,
        };
        for view in self.list().await? {
            if view.config.engine == DatabaseEngine::Sqlite {
                library.excluded_local_sqlite += 1;
            } else if view.config.ssh_asset_id.is_some() {
                library.excluded_linked_ssh += 1;
            } else {
                library.profiles.push(sanitize(view.config));
            }
        }
        library.validate()?;
        Ok(library)
    }

    pub(crate) async fn preview_connections(
        &self,
        source: &ConnectionLibrary,
    ) -> AppResult<ConnectionPreview> {
        let existing = self
            .list()
            .await?
            .into_iter()
            .map(|view| view.config)
            .collect();
        source.preview(existing)
    }

    pub(crate) async fn apply_connections(
        &self,
        source: &ConnectionLibrary,
        approved: &ConnectionPreview,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        check_cancelled(cancel)?;
        let mut transaction = self
            .pool()?
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(storage_error)?;
        let rows = sqlx::query(
            "SELECT config_json FROM managed_database_connections ORDER BY name COLLATE NOCASE",
        )
        .fetch_all(&mut *transaction)
        .await
        .map_err(storage_error)?;
        let existing = rows
            .iter()
            .map(|row| {
                let value: String = row.try_get("config_json").map_err(storage_error)?;
                decode_config(&value)
            })
            .collect::<AppResult<Vec<_>>>()?;
        let plan = source.preview(existing)?;
        if &plan != approved {
            return Err(AppErrorDto::new(
                "database.import_stale",
                "连接配置在预览后发生变化，请重新预览导入",
            ));
        }
        let now = Utc::now().to_rfc3339();
        for config in plan.insert {
            check_cancelled(cancel)?;
            validate_portable(&config)?;
            let ready = serde_json::to_string(&config).map_err(storage_error)?;
            sqlx::query("INSERT INTO managed_database_connections (id, schema_version, name, config_json, protected_password, sqlite_file_path, created_at, updated_at) VALUES (?, 1, ?, ?, NULL, NULL, ?, ?)")
                .bind(Uuid::new_v4().to_string()).bind(config.name).bind(ready).bind(&now).bind(&now)
                .execute(&mut *transaction).await.map_err(storage_error)?;
        }
        check_cancelled(cancel)?;
        transaction.commit().await.map_err(storage_error)
    }
}

fn sanitize(mut config: DatabaseConnectionConfig) -> DatabaseConnectionConfig {
    config.auto_connect = false;
    config.pending_ssh_credentials = None;
    if let Some(ssh) = config.ssh.as_mut() {
        ssh.save_password = false;
    }
    config
}

fn validate_portable(config: &DatabaseConnectionConfig) -> AppResult<()> {
    if config.auto_connect
        || config.engine == DatabaseEngine::Sqlite
        || config.ssh_asset_id.is_some()
        || config.pending_ssh_credentials.is_some()
        || config.ssh.as_ref().is_some_and(|ssh| ssh.save_password)
        || config
            .tls_ca_certificate
            .as_ref()
            .is_some_and(|pem| !certificate_only(pem))
    {
        return Err(invalid_package());
    }
    config.validate().map_err(|_| invalid_package())
}

fn certificate_only(pem: &str) -> bool {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let mut remaining = pem.trim();
    while !remaining.is_empty() {
        let Some((body, rest)) = remaining
            .strip_prefix(BEGIN)
            .and_then(|value| value.split_once(END))
        else {
            return false;
        };
        if body.trim().is_empty()
            || !body.bytes().all(|byte| {
                byte.is_ascii_alphanumeric()
                    || byte.is_ascii_whitespace()
                    || matches!(byte, b'+' | b'/' | b'=')
            })
        {
            return false;
        }
        remaining = rest.trim();
    }
    !pem.trim().is_empty()
}

fn digest(value: &ConnectionLibrary) -> AppResult<String> {
    serde_json::to_vec(value)
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .map_err(|_| invalid_package())
}

fn check_cancelled(cancel: &CancellationToken) -> AppResult<()> {
    if cancel.is_cancelled() {
        Err(AppErrorDto::new(
            "database.import_cancelled",
            "已取消导入数据库连接",
        ))
    } else {
        Ok(())
    }
}

fn invalid_package() -> AppErrorDto {
    AppErrorDto::new(
        "database.portable_invalid",
        "数据库连接数据包的格式、摘要或连接配置无法验证",
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::sync::Semaphore;

    use super::*;
    use crate::{
        infrastructure::{database::Persistence, protection::TestDataProtector},
        modules::managed_databases::domain::{
            DatabaseConnectionView, DatabasePasswordChange, DatabaseSshAuthentication,
            DatabaseSshConfig, DatabaseSshCredentials, SaveDatabaseConnectionRequest, config,
        },
    };

    async fn save(
        repository: &ManagedDatabaseRepository,
        config: DatabaseConnectionConfig,
        with_credentials: bool,
    ) -> DatabaseConnectionView {
        repository
            .save(&SaveDatabaseConnectionRequest {
                id: None,
                config,
                password: if with_credentials {
                    DatabasePasswordChange::Replace("fixture-database-credential".into())
                } else {
                    DatabasePasswordChange::Clear
                },
                ssh_credentials: with_credentials.then(|| DatabaseSshCredentials::Password {
                    password: "fixture-ssh-credential".into(),
                }),
            })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn round_trips_only_safe_configuration_and_preserves_existing_connections() {
        let scratch = tempfile::tempdir().unwrap();
        let from_db = scratch.path().join("source.sqlite3");
        let to_root = scratch.path().join("destination");
        fs::create_dir(&to_root).unwrap();
        let to_db = to_root.join("tools-desktop.sqlite3");
        let from = Persistence::for_test(&from_db, Arc::new(TestDataProtector)).await;
        let to = Persistence::for_test(&to_db, Arc::new(TestDataProtector)).await;
        let from_repo = ManagedDatabaseRepository::new(&from, Arc::new(Semaphore::new(1)));
        let to_repo = ManagedDatabaseRepository::new(&to, Arc::new(Semaphore::new(1)));
        let mut tunneled = config();
        tunneled.name = "Reporting".into();
        tunneled.auto_connect = true;
        tunneled.ssh = Some(DatabaseSshConfig {
            host: "ssh.example.test".into(),
            port: 22,
            username: "reader".into(),
            authentication: DatabaseSshAuthentication::Password,
            save_password: true,
            host_key_fingerprint: None,
        });
        save(&from_repo, tunneled, true).await;
        let mut linked = config();
        linked.name = "Local SSH asset".into();
        linked.ssh_asset_id = Some(Uuid::new_v4().to_string());
        save(&from_repo, linked, false).await;
        save(&from_repo, config(), false).await;
        let mut conflict = config();
        conflict.host = "another.example.test".into();
        let conflict_view = save(&to_repo, conflict.clone(), false).await;
        let path = scratch.path().join("portable.json");
        from_repo
            .portable_library()
            .await
            .unwrap()
            .write(&path)
            .unwrap();
        let exported = fs::read_to_string(&path).unwrap();
        assert!(!exported.contains("fixture-database-credential"));
        assert!(!exported.contains("fixture-ssh-credential"));
        assert!(!exported.contains("protectedSshCredentials"));
        assert!(!exported.contains("Local SSH asset"));
        let library = ConnectionLibrary::read(&path).unwrap();
        let preview = to_repo.preview_connections(&library).await.unwrap();
        assert_eq!(
            (preview.added, preview.conflict, preview.excluded),
            (1, 1, 1)
        );

        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let failure = to_repo
            .apply_connections(&library, &preview, &cancelled)
            .await
            .unwrap_err();
        assert_eq!(failure.code, "database.import_cancelled");
        assert_eq!(to_repo.list().await.unwrap().len(), 1);

        let id = Uuid::new_v4();
        to.create_connection_import_backup(&to_db, id)
            .await
            .unwrap();
        let before = to_root
            .join("database-recovery")
            .join(format!("pre-connection-import-{id}"))
            .join("tools-desktop.sqlite3");
        let before = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(before)
                    .read_only(true),
            )
            .await
            .unwrap();
        let before_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM managed_database_connections")
                .fetch_one(&before)
                .await
                .unwrap();
        assert_eq!(before_count, 1);
        to_repo
            .apply_connections(&library, &preview, &CancellationToken::new())
            .await
            .unwrap();
        let stale = to_repo
            .apply_connections(&library, &preview, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(stale.code, "database.import_stale");
        let existing = to_repo.list().await.unwrap();
        let imported = existing
            .iter()
            .find(|view| view.config.name == "Reporting")
            .unwrap();
        assert!(!imported.config.auto_connect);
        assert!(!imported.has_password);
        assert!(!imported.config.ssh.as_ref().unwrap().save_password);
        assert!(
            to_repo
                .ssh_credentials(&imported.id)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            to_repo.get(&conflict_view.id).await.unwrap().config,
            conflict
        );
        let repeat = to_repo.preview_connections(&library).await.unwrap();
        assert_eq!((repeat.added, repeat.duplicate, repeat.conflict), (0, 1, 1));

        fs::write(&path, exported.replace("Reporting", "Tampered")).unwrap();
        assert_eq!(
            ConnectionLibrary::read(&path).err().unwrap().code,
            "database.portable_invalid"
        );
    }
}
