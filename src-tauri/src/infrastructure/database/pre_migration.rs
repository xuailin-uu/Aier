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
    let snapshot = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&stage_root).map_err(|_| backup_path_error())?;
        tempfile::NamedTempFile::new_in(&stage_root).map_err(|_| backup_path_error())
    })
    .await
    .map_err(|_| backup_path_error())??;
    let file = snapshot.path().to_str().ok_or_else(backup_path_error)?;
    sqlx::query("VACUUM INTO ?")
        .bind(file)
        .execute(pool)
        .await
        .map_err(|_| backup_path_error())?;
    validate_snapshot(snapshot.path()).await?;

    let backup_id = uuid::Uuid::new_v4();
    let target = backup_root.join(format!("pre-migration-{from}-{to}-{backup_id}.sqlite3"));
    tokio::task::spawn_blocking(move || {
        snapshot
            .as_file()
            .sync_all()
            .map_err(|_| backup_path_error())?;
        snapshot
            .persist_noclobber(target)
            .map_err(|_| backup_path_error())?;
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
        protect_upgrade(&pool, &source, &target).await.unwrap();
        target.run(&pool).await.unwrap();
        let mut backups = std::fs::read_dir(root.path().join("database-recovery")).unwrap();
        let backup = backups.next().unwrap().unwrap().path();
        assert!(backups.next().is_none());

        let restored = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(backup).read_only(true))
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
