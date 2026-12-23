use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{SqlitePool, migrate::Migrator};
use uuid::Uuid;

use super::{backup_path_error, startup_database_error};
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::cloud_document_files::{atomic_json, ensure_safe_path};

const ROOT: &str = "database-recovery";
const DATABASE: &str = "tools-desktop.sqlite3";
const MANIFEST: &str = "manifest.json";
const PROFILE_DEPTH: usize = 8;
#[cfg(any(all(windows, feature = "desktop"), test))]
pub(crate) mod archive_restore;
// App-owned data. An externally selected library remains a reference.
const PROFILE_ENTRIES: &[&str] = &[
    "ai-chat-attachments",
    "ai-agent-settings.json",
    "ai-memory",
    "api-environments.dpapi",
    "capture-history.dpapi",
    "cloud-library.json",
    "cloud-sync.json",
    "network",
    "port-processes",
    "terminal-assets",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    PreMigration,
    Manual,
    BeforePromptImport,
    BeforeConnectionImport,
    BeforeUpdate,
}

impl Purpose {
    fn is_database_only(self) -> bool {
        matches!(self, Self::BeforePromptImport | Self::BeforeConnectionImport)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u8,
    backup_id: Uuid,
    purpose: Purpose,
    application_version: String,
    created_at: chrono::DateTime<chrono::Utc>,
    from_database_version: i64,
    target_database_version: i64,
    profile_entries: Vec<String>,
    files: Vec<FileDigest>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileDigest {
    path: PathBuf,
    size_bytes: u64,
    sha256: String,
}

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
    let backup_id = Uuid::new_v4();
    publish_snapshot(pool, database, backup_id, Purpose::PreMigration, from, to).await
}

pub(super) async fn manual_backup(pool: &SqlitePool, database: &Path, id: Uuid) -> AppResult<()> {
    let result = async {
        let version: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
            .fetch_one(pool)
            .await
            .map_err(|_| backup_path_error())?;
        publish_snapshot(pool, database, id, Purpose::Manual, version, version).await
    }
    .await;
    result.map_err(|_| {
        AppErrorDto::new(
            "storage.manual_backup_failed",
            "未能创建或验证手动备份，原有数据仍可使用。请检查存储空间或已有恢复点。",
        )
        .retryable()
    })
}

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(super) async fn before_prompt_import(
    pool: &SqlitePool,
    database: &Path,
    id: Uuid,
) -> AppResult<()> {
    before_import(pool, database, id, Purpose::BeforePromptImport).await
}

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(super) async fn before_connection_import(
    pool: &SqlitePool,
    database: &Path,
    id: Uuid,
) -> AppResult<()> {
    before_import(pool, database, id, Purpose::BeforeConnectionImport).await
}

#[cfg(any(all(windows, feature = "desktop"), test))]
async fn before_import(pool: &SqlitePool, database: &Path, id: Uuid, purpose: Purpose) -> AppResult<()> {
    let version: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await
        .map_err(|_| import_backup_error(purpose))?;
    publish_snapshot(pool, database, id, purpose, version, version)
        .await
        .map_err(|_| import_backup_error(purpose))
}

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(super) async fn before_update(pool: &SqlitePool, database: &Path, id: Uuid) -> AppResult<()> {
    let version: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await
        .map_err(|_| update_backup_error())?;
    publish_snapshot(pool, database, id, Purpose::BeforeUpdate, version, version)
        .await
        .map_err(|_| update_backup_error())
}

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(super) fn update_backup_error() -> AppErrorDto {
    AppErrorDto::new(
        "storage.update_backup_failed",
        "安装前的本地恢复点未能通过校验，已停止更新",
    )
    .retryable()
}

#[cfg(all(windows, feature = "desktop"))]
pub(super) fn verify_before_update(root: &Path, id: Uuid) -> AppResult<()> {
    verify_published_snapshot(
        &root.join(ROOT).join(format!("pre-update-{id}")),
        id,
        Purpose::BeforeUpdate,
    )
    .map_err(|_| update_backup_error())
}

#[cfg(any(all(windows, feature = "desktop"), test))]
fn import_backup_error(purpose: Purpose) -> AppErrorDto {
    AppErrorDto::new(
        if purpose == Purpose::BeforePromptImport {
            "storage.prompt_import_backup_failed"
        } else {
            "storage.connection_import_backup_failed"
        },
        "无法验证导入前数据库备份，已停止导入",
    )
    .retryable()
}

async fn publish_snapshot(
    pool: &SqlitePool,
    database: &Path,
    backup_id: Uuid,
    purpose: Purpose,
    from: i64,
    to: i64,
) -> AppResult<()> {
    let started = std::time::Instant::now();
    let parent = database.parent().ok_or_else(backup_path_error)?;
    let backup_root = parent.join(ROOT);
    let target = match purpose {
        Purpose::PreMigration => backup_root.join(format!("pre-migration-{from}-{to}-{backup_id}")),
        Purpose::Manual => backup_root.join(format!("manual-{backup_id}")),
        Purpose::BeforePromptImport => backup_root.join(format!("pre-prompt-import-{backup_id}")),
        Purpose::BeforeConnectionImport => backup_root.join(format!("pre-connection-import-{backup_id}")),
        Purpose::BeforeUpdate => backup_root.join(format!("pre-update-{backup_id}")),
    };
    ensure_safe_path(&target).map_err(|_| backup_path_error())?;

    if purpose == Purpose::Manual {
        let previous = target.clone();
        let published =
            tokio::task::spawn_blocking(move || match fs::symlink_metadata(&previous) {
                Ok(metadata) if metadata.is_dir() => {
                    verify_published_snapshot(&previous, backup_id, purpose)?;
                    Ok(true)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
                _ => Err(backup_path_error()),
            })
            .await
            .map_err(|_| backup_path_error())??;
        if published {
            validate_snapshot(&target.join(DATABASE)).await?;
            tracing::info!(target: "app::storage", %backup_id, "previously published manual backup verified");
            return Ok(());
        }
    }

    let staging = tokio::task::spawn_blocking(move || {
        fs::create_dir_all(&backup_root).map_err(|_| backup_path_error())?;
        tempfile::Builder::new()
            .prefix(".pending-backup-")
            .tempdir_in(&backup_root)
            .map_err(|_| backup_path_error())
    })
    .await
    .map_err(|_| backup_path_error())??;
    let database_snapshot = staging.path().join(DATABASE);
    let file = database_snapshot.to_str().ok_or_else(backup_path_error)?;
    sqlx::query("VACUUM INTO ?")
        .bind(file)
        .execute(pool)
        .await
        .map_err(|_| backup_path_error())?;
    validate_snapshot(&database_snapshot).await?;

    let profile = parent.to_owned();
    tokio::task::spawn_blocking(move || {
        fs::File::options()
            .write(true)
            .open(database_snapshot)
            .map_err(|_| backup_path_error())?
            .sync_all()
            .map_err(|_| backup_path_error())?;
        let staged_profile = staging.path().join("profile");
        let entries = if purpose.is_database_only() {
            fs::create_dir(staged_profile).map_err(|_| backup_path_error())?;
            Vec::new()
        } else {
            copy_profile_data(&profile, &staged_profile)?
        };
        let (profile_entries, files) = inventory(staging.path())?;
        if entries != profile_entries {
            return Err(backup_path_error());
        }
        let manifest = Manifest {
            schema_version: 2,
            backup_id,
            purpose,
            application_version: env!("CARGO_PKG_VERSION").to_owned(),
            created_at: chrono::Utc::now(),
            from_database_version: from,
            target_database_version: to,
            profile_entries,
            files,
        };
        atomic_json(&staging.path().join(MANIFEST), &manifest).map_err(|_| backup_path_error())?;
        // The database and the companion files become visible as a single recovery point.
        ensure_safe_path(&target).map_err(|_| backup_path_error())?;
        if !matches!(fs::symlink_metadata(&target), Err(error) if error.kind() == io::ErrorKind::NotFound) {
            return Err(backup_path_error());
        }
        fs::rename(staging.path(), &target).map_err(|_| backup_path_error())?;
        Ok::<_, AppErrorDto>(())
    })
    .await
    .map_err(|_| backup_path_error())??;
    tracing::info!(
        target: "app::storage",
        %backup_id,
        ?purpose,
        from_version = from,
        target_version = to,
        duration_ms = started.elapsed().as_millis() as u64,
        "database recovery point verified and published"
    );
    Ok(())
}

fn copy_profile_data(profile: &Path, destination: &Path) -> AppResult<Vec<&'static str>> {
    std::fs::create_dir(destination).map_err(|_| backup_path_error())?;
    let mut included = Vec::new();
    for &entry in PROFILE_ENTRIES {
        let source = profile.join(entry);
        match std::fs::symlink_metadata(&source) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(backup_path_error()),
            Ok(_) => {}
        }
        copy_profile_entry(&source, &destination.join(entry), 0)?;
        included.push(entry);
    }
    included.sort_unstable();
    Ok(included)
}

fn copy_profile_entry(source: &Path, destination: &Path, depth: usize) -> AppResult<()> {
    // App-owned profile trees contain metadata and their directly referenced files.
    // Reject unexpectedly deep layouts before recursing through arbitrary folder contents.
    if depth > PROFILE_DEPTH {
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

fn inventory(root: &Path) -> AppResult<(Vec<String>, Vec<FileDigest>)> {
    let mut files = Vec::new();
    let database = root.join(DATABASE);
    if !fs::symlink_metadata(&database)
        .map_err(|_| backup_path_error())?
        .is_file()
    {
        return Err(backup_path_error());
    }
    collect_digests(root, &database, 0, &mut files)?;
    let profile = root.join("profile");
    ensure_safe_path(&profile).map_err(|_| backup_path_error())?;
    let mut profile_entries = Vec::new();
    for entry in fs::read_dir(profile).map_err(|_| backup_path_error())? {
        let entry = entry.map_err(|_| backup_path_error())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| backup_path_error())?;
        collect_digests(root, &entry.path(), 0, &mut files)?;
        profile_entries.push(name);
    }
    files.sort_unstable_by(|first, second| first.path.cmp(&second.path));
    profile_entries.sort_unstable();
    Ok((profile_entries, files))
}

fn collect_digests(
    root: &Path,
    path: &Path,
    depth: usize,
    files: &mut Vec<FileDigest>,
) -> AppResult<()> {
    if depth > PROFILE_DEPTH {
        return Err(backup_path_error());
    }
    ensure_safe_path(path).map_err(|_| backup_path_error())?;
    let metadata = fs::symlink_metadata(path).map_err(|_| backup_path_error())?;
    if metadata.is_file() {
        let mut file = fs::File::open(path).map_err(|_| backup_path_error())?;
        let mut digest = Sha256::new();
        let mut buffer = [0; 32 * 1024];
        let mut size_bytes = 0;
        loop {
            let bytes = file.read(&mut buffer).map_err(|_| backup_path_error())?;
            if bytes == 0 {
                break;
            }
            digest.update(&buffer[..bytes]);
            size_bytes += bytes as u64;
        }
        if size_bytes != metadata.len() {
            return Err(backup_path_error());
        }
        files.push(FileDigest {
            path: path
                .strip_prefix(root)
                .map_err(|_| backup_path_error())?
                .to_owned(),
            size_bytes,
            sha256: format!("{:x}", digest.finalize()),
        });
        return Ok(());
    }
    if !metadata.is_dir() {
        return Err(backup_path_error());
    }
    for entry in fs::read_dir(path).map_err(|_| backup_path_error())? {
        let entry = entry.map_err(|_| backup_path_error())?;
        collect_digests(root, &entry.path(), depth + 1, files)?;
    }
    Ok(())
}

fn verify_published_snapshot(root: &Path, id: Uuid, purpose: Purpose) -> AppResult<()> {
    let manifest = read_verified_manifest(root)?;
    if manifest.backup_id != id || manifest.purpose != purpose {
        return Err(backup_path_error());
    }
    Ok(())
}

fn read_verified_manifest(root: &Path) -> AppResult<Manifest> {
    let manifest_file = root.join(MANIFEST);
    ensure_safe_path(&manifest_file).map_err(|_| backup_path_error())?;
    if !fs::metadata(&manifest_file)
        .map_err(|_| backup_path_error())?
        .is_file()
    {
        return Err(backup_path_error());
    }
    let (profile_entries, files) = inventory(root)?;
    // Bound parsing by the size of the inventory we actually discovered on disk.
    let inventory_size = serde_json::to_vec(&(&profile_entries, &files))
        .map_err(|_| backup_path_error())?
        .len();
    let file = fs::File::open(manifest_file).map_err(|_| backup_path_error())?;
    let overhead = 1024; // Schema fields other than the inventory are fixed-size metadata.
    if file.metadata().map_err(|_| backup_path_error())?.len() > (inventory_size + overhead) as u64
    {
        return Err(backup_path_error());
    }
    let bounded = file.take((inventory_size + overhead + 1) as u64);
    let manifest: Manifest =
        serde_json::from_reader(io::BufReader::new(bounded)).map_err(|_| backup_path_error())?;
    if manifest.schema_version != 2
        || manifest.profile_entries != profile_entries
        || manifest.files != files
        || profile_entries
            .iter()
            .any(|entry| !PROFILE_ENTRIES.contains(&entry.as_str()))
    {
        return Err(backup_path_error());
    }
    Ok(manifest)
}

/// Materialize a verified snapshot in a separate directory. A recovery copy has
/// no authority to replace a live profile, start jobs, or access referenced paths.
#[cfg(any(all(windows, feature = "desktop"), test))]
pub(crate) async fn materialize_recovery_copy(
    profile: PathBuf,
    source: PathBuf,
    destination: PathBuf,
    cancellation: tokio_util::sync::CancellationToken,
) -> AppResult<PathBuf> {
    let started = std::time::Instant::now();
    let prepare_token = cancellation.clone();
    let (staging, target, manifest) = tokio::task::spawn_blocking(move || {
        check_recovery_cancelled(&prepare_token)?;
        let stage_error = || {
            AppErrorDto::new(
                "storage.recovery_copy_failed",
                "无法创建恢复副本，请检查选定目录及可用空间",
            )
        };
        for path in [&profile, &source, &destination] {
            ensure_safe_path(path).map_err(|_| stage_error())?;
        }
        let profile_identity = fs::canonicalize(&profile).map_err(|_| stage_error())?;
        let source_identity = fs::canonicalize(&source).map_err(|_| stage_error())?;
        let destination_identity = fs::canonicalize(&destination).map_err(|_| stage_error())?;
        if !destination_identity.is_dir() || destination_identity.starts_with(&profile_identity) {
            return Err(AppErrorDto::new(
                "storage.recovery_destination_invalid",
                "请选择本机应用数据目录以外的文件夹",
            ));
        }
        if source_identity.parent() != Some(profile_identity.join(ROOT).as_path())
            || source
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| name.starts_with('.'))
        {
            return Err(AppErrorDto::new(
                "storage.recovery_source_invalid",
                "请选择本机已发布的恢复点文件夹",
            ));
        }
        let manifest = read_verified_manifest(&source).map_err(|_| {
            AppErrorDto::new(
                "storage.recovery_snapshot_invalid",
                "恢复点格式不受支持或文件校验失败",
            )
        })?;
        let target = destination.join(format!("DeveloperToolbox-Recovery-{}", manifest.backup_id));
        check_recovery_destination(&target)?;
        let staging = tempfile::Builder::new()
            .prefix(".toolbox-recovery-")
            .tempdir_in(destination)
            .map_err(|_| stage_error())?;
        let stage = staging.path();
        let staged_profile = stage.join("profile");
        fs::create_dir(&staged_profile).map_err(|_| stage_error())?;
        copy_profile_entry(&source.join(DATABASE), &stage.join(DATABASE), 0)
            .map_err(|_| stage_error())?;
        for entry in &manifest.profile_entries {
            check_recovery_cancelled(&prepare_token)?;
            copy_profile_entry(
                &source.join("profile").join(entry),
                &staged_profile.join(entry),
                0,
            )
            .map_err(|_| stage_error())?;
        }
        let (profile_entries, files) = inventory(stage).map_err(|_| stage_error())?;
        if profile_entries != manifest.profile_entries || files != manifest.files {
            return Err(AppErrorDto::new(
                "storage.recovery_copy_mismatch",
                "恢复副本与来源清单不一致",
            ));
        }
        atomic_json(&stage.join(MANIFEST), &manifest).map_err(|_| stage_error())?;
        Ok::<_, AppErrorDto>((staging, target, manifest))
    })
    .await
    .map_err(|_| AppErrorDto::new("storage.recovery_worker_failed", "恢复副本任务未能完成"))??;

    check_recovery_cancelled(&cancellation)?;
    validate_snapshot(&staging.path().join(DATABASE))
        .await
        .map_err(|_| {
            AppErrorDto::new(
                "storage.recovery_database_invalid",
                "恢复点数据库未通过完整性或引用校验",
            )
        })?;
    tokio::task::spawn_blocking(move || {
        check_recovery_cancelled(&cancellation)?;
        check_recovery_destination(&target)?;
        fs::rename(staging.path(), &target)
            .map_err(|_| AppErrorDto::new("storage.recovery_copy_failed", "无法发布恢复副本"))?;
        tracing::info!(target: "app::storage", backup_id = %manifest.backup_id,
            duration_ms = started.elapsed().as_millis() as u64, "verified recovery copy published");
        Ok(target)
    })
    .await
    .map_err(|_| AppErrorDto::new("storage.recovery_worker_failed", "恢复副本任务未能完成"))?
}

#[cfg(any(all(windows, feature = "desktop"), test))]
fn check_recovery_destination(path: &Path) -> AppResult<()> {
    ensure_safe_path(path).map_err(|_| {
        AppErrorDto::new("storage.recovery_destination_invalid", "恢复副本的路径无效")
    })?;
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(AppErrorDto::new(
            "storage.recovery_destination_exists",
            "选定文件夹下已有同名恢复副本，请选择其他位置",
        )),
    }
}

#[cfg(any(all(windows, feature = "desktop"), test))]
fn check_recovery_cancelled(cancellation: &tokio_util::sync::CancellationToken) -> AppResult<()> {
    if cancellation.is_cancelled() {
        return Err(AppErrorDto::new(
            "storage.recovery_cancelled",
            "已取消恢复副本任务",
        ));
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
    async fn stopped_update_snapshot_reopens_a_read_only_database_and_includes_profile_files() {
        use crate::infrastructure::{database::Persistence, protection::TestDataProtector};
        let root = tempfile::tempdir().unwrap();
        let database = root.path().join(DATABASE);
        let persistence =
            Persistence::for_test(&database, std::sync::Arc::new(TestDataProtector)).await;
        let pool = persistence.pool_handle().unwrap();
        sqlx::query("CREATE TABLE update_fixture (value TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO update_fixture VALUES ('committed before shutdown')")
            .execute(&pool)
            .await
            .unwrap();
        persistence.close().await;
        fs::write(
            root.path().join("api-environments.dpapi"),
            b"protected fixture",
        )
        .unwrap();

        let id = Uuid::new_v4();
        Persistence::create_stopped_update_backup(&database, id)
            .await
            .unwrap();
        let copy = root.path().join(ROOT).join(format!("pre-update-{id}"));
        verify_published_snapshot(&copy, id, Purpose::BeforeUpdate).unwrap();
        assert_eq!(
            fs::read(copy.join("profile/api-environments.dpapi")).unwrap(),
            b"protected fixture"
        );
        let restored = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(copy.join(DATABASE))
                    .read_only(true),
            )
            .await
            .unwrap();
        let value: String = sqlx::query_scalar("SELECT value FROM update_fixture")
            .fetch_one(&restored)
            .await
            .unwrap();
        assert_eq!(value, "committed before shutdown");
        restored.close().await;
    }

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
        let manifest: Manifest =
            serde_json::from_reader(fs::File::open(backup.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(manifest.from_database_version, 1);
        assert_eq!(manifest.target_database_version, 2);
        assert_eq!(manifest.files.len(), 3);
        verify_published_snapshot(&backup, manifest.backup_id, Purpose::PreMigration).unwrap();
        assert_eq!(
            std::fs::read(backup.join("profile/ai-chat-attachments/reference.txt")).unwrap(),
            b"attached content"
        );
        assert_eq!(
            std::fs::read(backup.join("profile/ai-agent-settings.json")).unwrap(),
            b"protected configuration"
        );

        let destination = tempfile::tempdir().unwrap();
        let copy = materialize_recovery_copy(
            root.path().to_owned(),
            backup.clone(),
            destination.path().to_owned(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            fs::read(copy.join("profile/ai-chat-attachments/reference.txt")).unwrap(),
            b"attached content"
        );
        assert_eq!(
            fs::read(copy.join("profile/ai-agent-settings.json")).unwrap(),
            b"protected configuration"
        );
        let duplicate = materialize_recovery_copy(
            root.path().to_owned(),
            backup.clone(),
            destination.path().to_owned(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap_err();
        assert_eq!(duplicate.code, "storage.recovery_destination_exists");
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);

        let restored = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(copy.join("tools-desktop.sqlite3"))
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
        let changed = backup.join("profile/ai-chat-attachments/reference.txt");
        fs::write(changed, b"modified fixture").unwrap();
        let other_destination = tempfile::tempdir().unwrap();
        let rejected = materialize_recovery_copy(
            root.path().to_owned(),
            backup,
            other_destination.path().to_owned(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap_err();
        assert_eq!(rejected.code, "storage.recovery_snapshot_invalid");
        assert_eq!(fs::read_dir(other_destination.path()).unwrap().count(), 0);
        pool.close().await;
    }

    #[tokio::test]
    async fn manual_backup_reuses_published_result_and_leaves_tampered_backup_in_place() {
        let root = tempfile::tempdir().unwrap();
        let database = root.path().join(DATABASE);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&database)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE _sqlx_migrations (version INTEGER PRIMARY KEY);\
             INSERT INTO _sqlx_migrations VALUES (1);\
             CREATE TABLE business_data (value TEXT);\
             INSERT INTO business_data VALUES ('initial');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let note = root.path().join("ai-agent-settings.json");
        fs::write(&note, b"original").unwrap();
        let id = Uuid::new_v4();
        manual_backup(&pool, &database, id).await.unwrap();
        let directory = root.path().join(ROOT).join(format!("manual-{id}"));
        let copy = directory.join("profile/ai-agent-settings.json");
        fs::write(&note, b"live2000").unwrap();

        manual_backup(&pool, &database, id).await.unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"original");
        assert_eq!(fs::read_dir(root.path().join(ROOT)).unwrap().count(), 1);

        fs::write(&copy, b"tampered").unwrap();
        let failure = manual_backup(&pool, &database, id).await.unwrap_err();
        assert_eq!(failure.code, "storage.manual_backup_failed");
        assert_eq!(fs::read(copy).unwrap(), b"tampered");
        assert_eq!(fs::read(note).unwrap(), b"live2000");
        let value: String = sqlx::query_scalar("SELECT value FROM business_data")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(value, "initial");
        pool.close().await;
    }
}
