use std::path::Path;

use sqlx::{SqlitePool, migrate::Migrator};

use super::{backup_path_error, startup_database_error};
use crate::error::{AppErrorDto, AppResult};

pub(super) async fn protect_upgrade(
    pool: &SqlitePool,
    database: &Path,
    migrator: &Migrator,
) -> AppResult<()> {
    // An empty file can be left behind by SQLite before a first migration starts.
    let has_ledger: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await
    .map_err(startup_database_error)?;
    if !has_ledger {
        let has_tables: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%')",
        )
        .fetch_one(pool)
        .await
        .map_err(startup_database_error)?;
        return if has_tables {
            Err(AppErrorDto::new(
                "storage.migration_history_missing",
                "已有数据库缺少迁移记录，无法安全升级",
            ))
        } else {
            Ok(())
        };
    }

    let applied: Vec<(i64, Vec<u8>, bool)> =
        sqlx::query_as("SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .map_err(startup_database_error)?;
    for (version, checksum, success) in &applied {
        let Some(migration) = migrator
            .iter()
            .find(|migration| migration.version == *version)
        else {
            return Err(AppErrorDto::new(
                "storage.database_version_unsupported",
                "数据库包含本版不支持的迁移记录，请安装兼容版本或从备份恢复",
            ));
        };
        if !success || migration.checksum.as_ref() != checksum {
            return Err(AppErrorDto::new(
                "storage.migration_history_invalid",
                "数据库迁移历史无法验证，请保留原库并从有效备份恢复",
            ));
        }
    }
    if applied.is_empty() || applied.len() == migrator.iter().count() {
        return Ok(());
    }

    let from = applied.last().map_or(0, |record| record.0);
    let to = migrator
        .iter()
        .last()
        .map_or(0, |migration| migration.version);
    let parent = database.parent().ok_or_else(backup_path_error)?;
    let backup_root = parent.join("database-recovery");
    crate::infrastructure::cloud_document_files::ensure_safe_path(&backup_root)
        .map_err(|_| backup_path_error())?;

    let stage_root = backup_root.clone();
    let staging = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&stage_root).map_err(|_| backup_path_error())?;
        tempfile::Builder::new()
            .prefix(".pre-migration-")
            .tempdir_in(&stage_root)
            .map_err(|_| backup_path_error())
    })
    .await
    .map_err(|_| backup_path_error())??;
    let database_snapshot = staging.path().join("tools-desktop.sqlite3");
    let file = database_snapshot.to_str().ok_or_else(backup_path_error)?;
    sqlx::query("VACUUM INTO ?")
        .bind(file)
        .execute(pool)
        .await
        .map_err(|_| backup_path_error())?;
    validate_snapshot(&database_snapshot).await?;

    let backup_id = uuid::Uuid::new_v4();
    let target = backup_root.join(format!("pre-migration-{from}-{to}-{backup_id}"));
    let profile = parent.to_owned();
    tokio::task::spawn_blocking(move || {
        std::fs::File::options()
            .write(true)
            .open(database_snapshot)
            .map_err(|_| backup_path_error())?
            .sync_all()
            .map_err(|_| backup_path_error())?;
        let entries = copy_profile_data(&profile, &staging.path().join("profile"))?;
        crate::infrastructure::cloud_document_files::atomic_json(
            &staging.path().join("manifest.json"),
            &serde_json::json!({
                "schemaVersion": 1,
                "backupId": backup_id,
                "purpose": "pre_migration",
                "fromDatabaseVersion": from,
                "targetDatabaseVersion": to,
                "profileEntries": entries,
            }),
        )
        .map_err(|_| backup_path_error())?;
        // The database and the companion files become visible as a single recovery point.
        std::fs::rename(staging.path(), &target).map_err(|_| backup_path_error())?;
        Ok::<_, AppErrorDto>(())
    })
    .await
    .map_err(|_| backup_path_error())??;
    tracing::info!(
        target: "app::storage",
        %backup_id,
        from_version = from,
        target_version = to,
        "database upgrade recovery point verified"
    );
    Ok(())
}

fn copy_profile_data(profile: &Path, destination: &Path) -> AppResult<Vec<&'static str>> {
    // These files are app-owned. Externally selected libraries and paths remain references.
    const ENTRIES: &[&str] = &[
        "ai-chat-attachments",
        "ai-memory",
        "ai-agent-settings.json",
        "api-environments.dpapi",
        "capture-history.dpapi",
        "cloud-library.json",
        "cloud-sync.json",
        "network",
        "port-processes",
        "terminal-assets",
    ];
    std::fs::create_dir(destination).map_err(|_| backup_path_error())?;
    let mut included = Vec::new();
    for &entry in ENTRIES {
        let source = profile.join(entry);
        match std::fs::symlink_metadata(&source) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(backup_path_error()),
            Ok(_) => {}
        }
        copy_profile_entry(&source, &destination.join(entry), 0)?;
        included.push(entry);
    }
    Ok(included)
}

fn copy_profile_entry(source: &Path, destination: &Path, depth: usize) -> AppResult<()> {
    // App-owned profile trees contain metadata and their directly referenced files.
    // Reject unexpectedly deep layouts before recursing through arbitrary folder contents.
    const MAX_PROFILE_DEPTH: usize = 8;
    if depth > MAX_PROFILE_DEPTH {
        return Err(backup_path_error());
    }
    crate::infrastructure::cloud_document_files::ensure_safe_path(source)
        .map_err(|_| backup_path_error())?;
    let metadata = std::fs::symlink_metadata(source).map_err(|_| backup_path_error())?;
    if metadata.is_file() {
        let mut input = std::fs::File::open(source).map_err(|_| backup_path_error())?;
        let mut output = std::fs::File::create_new(destination).map_err(|_| backup_path_error())?;
        let copied = std::io::copy(&mut input, &mut output).map_err(|_| backup_path_error())?;
        if copied != metadata.len() {
            return Err(backup_path_error());
        }
        return output.sync_all().map_err(|_| backup_path_error());
    }
    if !metadata.is_dir() {
        return Err(backup_path_error());
    }
    std::fs::create_dir(destination).map_err(|_| backup_path_error())?;
    for item in std::fs::read_dir(source).map_err(|_| backup_path_error())? {
        let item = item.map_err(|_| backup_path_error())?;
        copy_profile_entry(&item.path(), &destination.join(item.file_name()), depth + 1)?;
    }
    Ok(())
}

async fn validate_snapshot(path: &Path) -> AppResult<()> {
    use sqlx::{Connection, sqlite::SqliteConnectOptions};
    let mut snapshot = sqlx::SqliteConnection::connect_with(
        &SqliteConnectOptions::new().filename(path).read_only(true),
    )
    .await
    .map_err(|_| backup_path_error())?;
    let check: String = sqlx::query_scalar("PRAGMA integrity_check(1)")
        .fetch_one(&mut snapshot)
        .await
        .map_err(|_| backup_path_error())?;
    let has_broken_reference = sqlx::query("PRAGMA foreign_key_check")
        .fetch_optional(&mut snapshot)
        .await
        .map_err(|_| backup_path_error())?
        .is_some();
    snapshot.close().await.map_err(|_| backup_path_error())?;
    if check == "ok" && !has_broken_reference {
        Ok(())
    } else {
        Err(backup_path_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

    #[tokio::test]
    async fn upgrade_keeps_verified_snapshot_of_committed_wal_data() {
        let root = tempfile::tempdir().unwrap();
        let migrations = root.path().join("migrations");
        std::fs::create_dir(&migrations).unwrap();
        std::fs::write(
            migrations.join("0001_entries.sql"),
            "CREATE TABLE entries (id INTEGER PRIMARY KEY, data TEXT NOT NULL);",
        )
        .unwrap();
        let previous = Migrator::new(migrations.as_path()).await.unwrap();
        let source = root.path().join("application.sqlite3");
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&source)
                    .create_if_missing(true)
                    .journal_mode(SqliteJournalMode::Wal),
            )
            .await
            .unwrap();
        previous.run(&pool).await.unwrap();
        sqlx::query("INSERT INTO entries VALUES (1, 'before-upgrade')")
            .execute(&pool)
            .await
            .unwrap();
        std::fs::write(
            migrations.join("0002_entries_note.sql"),
            "ALTER TABLE entries ADD COLUMN note TEXT;",
        )
        .unwrap();
        let target = Migrator::new(migrations.as_path()).await.unwrap();
        let attachments = root.path().join("ai-chat-attachments");
        std::fs::create_dir(&attachments).unwrap();
        std::fs::write(attachments.join("reference.txt"), b"attached content").unwrap();
        std::fs::write(
            root.path().join("ai-agent-settings.json"),
            b"protected configuration",
        )
        .unwrap();
        protect_upgrade(&pool, &source, &target).await.unwrap();
        target.run(&pool).await.unwrap();
        let mut backups = std::fs::read_dir(root.path().join("database-recovery")).unwrap();
        let backup = backups.next().unwrap().unwrap().path();
        assert!(backups.next().is_none());
        assert!(backup.join("manifest.json").is_file());
        assert_eq!(
            std::fs::read(backup.join("profile/ai-chat-attachments/reference.txt")).unwrap(),
            b"attached content"
        );
        assert_eq!(
            std::fs::read(backup.join("profile/ai-agent-settings.json")).unwrap(),
            b"protected configuration"
        );

        let restored = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(backup.join("tools-desktop.sqlite3"))
                    .read_only(true),
            )
            .await
            .unwrap();
        let value: String = sqlx::query_scalar("SELECT data FROM entries WHERE id = 1")
            .fetch_one(&restored)
            .await
            .unwrap();
        let version: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(&restored)
            .await
            .unwrap();
        assert_eq!(value, "before-upgrade");
        assert_eq!(version, 1);
        restored.close().await;
        pool.close().await;
    }
}
