use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sqlx::{
    Connection, SqliteConnection,
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
};
use uuid::Uuid;

use super::{
    DATABASE, FileDigest, PROFILE_ENTRIES, Purpose, ROOT, collect_digests, copy_profile_entry, inventory,
    read_verified_manifest, validate_snapshot,
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::{
        cloud_document_files::{atomic_json, ensure_safe_path},
        desktop_profile::DesktopProfile,
    },
};

const REQUEST: &str = "restore-request.v1";
const REVIEW: &str = "restore-review.v1";
const LAYOUT: &str = "restore-layout.json";
const PLAN: &str = "restore-plan.json";
const DONE: &str = "restored.json";
const ROLLBACK: &str = "rollback-request.json";
const SIDE_FILES: &[&str] = &[
    "tools-desktop.sqlite3-wal",
    "tools-desktop.sqlite3-shm",
    "tools-desktop.sqlite3-journal",
];

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Layout {
    id: Uuid,
    backup_id: Uuid,
    profile_entries: Vec<String>,
    files: Vec<FileDigest>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Absent,
    File,
    Directory,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    name: String,
    previous: Kind,
    replacement: Kind,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    id: Uuid,
    entries: Vec<Entry>,
}

pub(crate) async fn prepare(
    profile: PathBuf,
    source: PathBuf,
    cancellation: tokio_util::sync::CancellationToken,
) -> AppResult<Uuid> {
    let id = Uuid::new_v4();
    let root = profile.clone();
    let selection = cancellation.clone();
    let (stage, backup_id) = tokio::task::spawn_blocking(move || {
        check_cancelled(&selection)?;
        if has_request(&root)? {
            return Err(restore_error(
                "storage.restore_pending",
                "已有一个待执行的恢复任务",
            ));
        }
        ensure_safe_path(&root).map_err(restore_io)?;
        ensure_safe_path(&source).map_err(restore_io)?;
        let recovery_root = root.join(ROOT);
        let recovery_identity = fs::canonicalize(&recovery_root).map_err(restore_io)?;
        let canonical = fs::canonicalize(&source).map_err(restore_io)?;
        if canonical.parent() != Some(recovery_identity.as_path())
            || source
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| name.starts_with('.'))
        {
            return Err(restore_error(
                "storage.restore_source_invalid",
                "请选择本机档案下已发布的恢复点文件夹",
            ));
        }
        let source_manifest = read_verified_manifest(&source).map_err(|_| {
            restore_error(
                "storage.restore_snapshot_invalid",
                "恢复点格式或文件摘要无法验证",
            )
        })?;
        if source_manifest.purpose == Purpose::BeforePromptImport {
            return Err(restore_error(
                "storage.restore_snapshot_scope",
                "导入前保护点只包括数据库，无法恢复完整档案",
            ));
        }
        let stage = tempfile::Builder::new()
            .prefix(".restoring-")
            .tempdir_in(recovery_root)
            .map_err(restore_io)?;
        let incoming = stage.path().join("incoming");
        fs::create_dir(&incoming).map_err(restore_io)?;
        copy_profile_entry(&source.join(DATABASE), &incoming.join(DATABASE), 0)
            .map_err(restore_io)?;
        fs::create_dir(incoming.join("profile")).map_err(restore_io)?;
        for name in &source_manifest.profile_entries {
            check_cancelled(&selection)?;
            copy_profile_entry(
                &source.join("profile").join(name),
                &incoming.join("profile").join(name),
                0,
            )
            .map_err(restore_io)?;
        }
        let (entries, files) = inventory(&incoming).map_err(restore_io)?;
        if entries != source_manifest.profile_entries || files != source_manifest.files {
            return Err(restore_error(
                "storage.restore_snapshot_changed",
                "恢复点在复制期间发生变化，请重新选择",
            ));
        }
        Ok::<_, AppErrorDto>((stage, source_manifest.backup_id))
    })
    .await
    .map_err(restore_io)??;
    let incoming = stage.path().join("incoming");
    let database = incoming.join(DATABASE);
    check_cancelled(&cancellation)?;
    prepare_database(&database, &sqlx::migrate!("./migrations")).await?;
    tokio::task::spawn_blocking(move || {
        check_cancelled(&cancellation)?;
        let (profile_entries, files) = inventory(&incoming).map_err(restore_io)?;
        let layout = Layout { id, backup_id, profile_entries, files };
        atomic_json(&stage.path().join(LAYOUT), &layout).map_err(restore_io)?;
        fs::create_dir(stage.path().join("original")).map_err(restore_io)?;
        let job = profile.join(ROOT).join(format!("restore-{id}"));
        if inspect(&job)? != Kind::Absent { return Err(restore_conflict()); }
        fs::rename(stage.path(), &job).map_err(restore_io)?;

        let pending = profile.join(REQUEST);
        ensure_safe_path(&pending).map_err(restore_io)?;
        let mut draft = tempfile::NamedTempFile::new_in(&profile).map_err(restore_io)?;
        draft.write_all(id.to_string().as_bytes()).map_err(restore_io)?;
        draft.as_file().sync_all().map_err(restore_io)?;
        check_cancelled(&cancellation)?;
        draft.persist_noclobber(pending).map_err(|error| restore_io(error.error))?;
        tracing::info!(target: "app::storage", %id, %backup_id, "profile restore prepared for next startup");
        Ok(id)
    }).await.map_err(restore_io)?
}

async fn prepare_database(path: &Path, migrate: &sqlx::migrate::Migrator) -> AppResult<()> {
    validate_snapshot(path).await.map_err(restore_io)?;
    let mut connection = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .journal_mode(SqliteJournalMode::Delete)
            .foreign_keys(true),
    )
    .await
    .map_err(restore_io)?;
    migrate
        .run_direct(None, &mut connection, false)
        .await
        .map_err(|_| {
            restore_error(
                "storage.restore_database_version",
                "恢复点中的数据库版本无法由当前程序安全打开",
            )
        })?;
    // The existing startup recovery only replays Agent work whose message is streaming.
    // Convert all interrupted messages in the staged copy before they become live history.
    sqlx::query(
        "UPDATE ai_chat_messages SET status = 'failed', updated_at = ? WHERE status = 'streaming'",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(&mut connection)
    .await
    .map_err(restore_io)?;
    connection.close().await.map_err(restore_io)?;
    validate_snapshot(path).await.map_err(restore_io)
}

pub(crate) fn apply_pending(profile: &DesktopProfile) -> AppResult<Option<Uuid>> {
    let root = profile.root();
    let pending = root.join(REQUEST);
    let Some(id) = requested_id(root)? else {
        return Ok(None);
    };
    let job = root.join(ROOT).join(format!("restore-{id}"));
    ensure_safe_path(&job).map_err(restore_io)?;
    let incoming = job.join("incoming");
    let layout: Layout = read_json(&job.join(LAYOUT), 64 * 1024 * 1024)?;
    if layout.id != id
        || layout
            .profile_entries
            .iter()
            .any(|name| !PROFILE_ENTRIES.contains(&name.as_str()))
    {
        return Err(restore_conflict());
    }
    let plan_file = job.join(PLAN);
    let plan = if inspect(&plan_file)? == Kind::Absent {
        let plan = make_plan(root, &incoming, &layout)?;
        atomic_json(&plan_file, &plan).map_err(restore_io)?;
        plan
    } else {
        read_json(&plan_file, 8 * 1024)?
    };
    if plan.id != id
        || !plan
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .eq(candidate_names())
    {
        return Err(restore_conflict());
    }
    // A crash after any individual rename leaves the journal and the review gate in place.
    atomic_json(&root.join(REVIEW), &id).map_err(restore_io)?;
    let rollback = job.join(ROLLBACK);
    if inspect(&rollback)? != Kind::Absent {
        let rollback_id: Uuid = read_json(&rollback, 128)?;
        if rollback_id != id {
            return Err(restore_conflict());
        }
        for entry in plan.entries.iter().rev() {
            rollback_entry(entry, root, &job, &incoming)?;
        }
        atomic_json(
            &job.join("rolled-back.json"),
            &serde_json::json!({"id": id, "phase": "rolled_back", "timestampUtc": chrono::Utc::now()}),
        )
        .map_err(restore_io)?;
        fs::remove_file(pending).map_err(restore_io)?;
        tracing::info!(target: "app::storage", %id, "profile restore rolled back; restore input preserved");
        return Ok(None);
    }
    for entry in &plan.entries {
        switch_entry(entry, root, &job, &incoming)?;
    }
    verify_live(root, &layout)?;
    atomic_json(
        &job.join(DONE),
        &serde_json::json!({"id": id, "backupId": layout.backup_id,
        "phase": "restored", "timestampUtc": chrono::Utc::now()}),
    )
    .map_err(restore_io)?;
    fs::remove_file(pending).map_err(restore_io)?;
    tracing::info!(target: "app::storage", %id, backup_id = %layout.backup_id, "restored profile verified; original files preserved");
    Ok(Some(id))
}

fn candidate_names() -> impl Iterator<Item = &'static str> {
    PROFILE_ENTRIES
        .iter()
        .copied()
        .chain(SIDE_FILES.iter().copied())
        .chain([DATABASE])
}

fn make_plan(root: &Path, incoming: &Path, layout: &Layout) -> AppResult<Plan> {
    let (entries, files) = inventory(incoming).map_err(restore_io)?;
    if entries != layout.profile_entries || files != layout.files {
        return Err(restore_conflict());
    }
    let entries = candidate_names()
        .map(|name| {
            let previous = inspect(&root.join(name))?;
            let replacement = inspect(&source_path(incoming, name))?;
            if SIDE_FILES.contains(&name) && replacement != Kind::Absent {
                return Err(restore_conflict());
            }
            Ok(Entry {
                name: name.to_owned(),
                previous,
                replacement,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(Plan {
        id: layout.id,
        entries,
    })
}

fn switch_entry(entry: &Entry, root: &Path, job: &Path, incoming: &Path) -> AppResult<()> {
    let live = root.join(&entry.name);
    let preserved = job.join("original").join(&entry.name);
    let staged = source_path(incoming, &entry.name);
    let mut states = (inspect(&live)?, inspect(&preserved)?, inspect(&staged)?);

    // Finishing a previous rename is identified from the three physical locations.
    if states.1 == Kind::Absent
        && entry.previous != Kind::Absent
        && states.0 == entry.previous
        && states.2 == entry.replacement
    {
        fs::rename(&live, &preserved).map_err(restore_io)?;
        states.0 = Kind::Absent;
        states.1 = entry.previous;
    }
    if states.1 != entry.previous {
        return Err(restore_conflict());
    }
    if entry.replacement != Kind::Absent
        && states.0 == Kind::Absent
        && states.2 == entry.replacement
    {
        fs::rename(&staged, &live).map_err(restore_io)?;
        return Ok(());
    }
    if states.2 != Kind::Absent || states.0 != entry.replacement {
        return Err(restore_conflict());
    }
    Ok(())
}

fn rollback_entry(entry: &Entry, root: &Path, job: &Path, incoming: &Path) -> AppResult<()> {
    let live = root.join(&entry.name);
    let preserved = job.join("original").join(&entry.name);
    let staged = source_path(incoming, &entry.name);
    let (mut current, mut original, mut replacement) =
        (inspect(&live)?, inspect(&preserved)?, inspect(&staged)?);
    if entry.replacement != Kind::Absent
        && current == entry.replacement
        && original == entry.previous
        && replacement == Kind::Absent
    {
        fs::rename(&live, &staged).map_err(restore_io)?;
        current = Kind::Absent;
        replacement = entry.replacement;
    }
    if entry.previous != Kind::Absent
        && current == Kind::Absent
        && original == entry.previous
        && replacement == entry.replacement
    {
        fs::rename(&preserved, &live).map_err(restore_io)?;
        current = entry.previous;
        original = Kind::Absent;
    }
    if (current, original, replacement) != (entry.previous, Kind::Absent, entry.replacement) {
        return Err(restore_conflict());
    }
    Ok(())
}

fn verify_live(root: &Path, layout: &Layout) -> AppResult<()> {
    let mut actual = Vec::new();
    collect_digests(root, &root.join(DATABASE), 0, &mut actual).map_err(restore_io)?;
    for &name in PROFILE_ENTRIES {
        match (
            layout.profile_entries.iter().any(|entry| entry == name),
            inspect(&root.join(name))?,
        ) {
            (false, Kind::Absent) => {}
            (true, Kind::File | Kind::Directory) => {
                let mut files = Vec::new();
                collect_digests(root, &root.join(name), 0, &mut files).map_err(restore_io)?;
                for mut file in files {
                    file.path = Path::new("profile").join(file.path);
                    actual.push(file);
                }
            }
            _ => return Err(restore_conflict()),
        }
    }
    for name in SIDE_FILES {
        if inspect(&root.join(name))? != Kind::Absent {
            return Err(restore_conflict());
        }
    }
    actual.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    if actual != layout.files {
        return Err(restore_conflict());
    }
    Ok(())
}

fn source_path(incoming: &Path, name: &str) -> PathBuf {
    if PROFILE_ENTRIES.contains(&name) {
        incoming.join("profile").join(name)
    } else {
        incoming.join(name)
    }
}

fn inspect(path: &Path) -> AppResult<Kind> {
    ensure_safe_path(path).map_err(restore_io)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Kind::File),
        Ok(meta) if meta.is_dir() => Ok(Kind::Directory),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Kind::Absent),
        _ => Err(restore_conflict()),
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, limit: u64) -> AppResult<T> {
    if inspect(path)? != Kind::File {
        return Err(restore_conflict());
    }
    let file = fs::File::open(path).map_err(restore_io)?;
    if file.metadata().map_err(restore_io)?.len() > limit {
        return Err(restore_conflict());
    }
    serde_json::from_reader(io::BufReader::new(file.take(limit + 1))).map_err(restore_io)
}

pub(crate) fn has_request(root: &Path) -> AppResult<bool> {
    match inspect(&root.join(REQUEST))? {
        Kind::Absent => Ok(false),
        Kind::File => Ok(true),
        Kind::Directory => Err(restore_conflict()),
    }
}

fn requested_id(root: &Path) -> AppResult<Option<Uuid>> {
    if !has_request(root)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    fs::File::open(root.join(REQUEST))
        .map_err(restore_io)?
        .take(37)
        .read_to_end(&mut bytes)
        .map_err(restore_io)?;
    if bytes.len() != 36 {
        return Err(restore_conflict());
    }
    Uuid::try_parse_ascii(&bytes).map(Some).map_err(restore_io)
}

pub(crate) fn cancel_request(root: &Path) -> AppResult<bool> {
    let Some(id) = requested_id(root)? else {
        return Ok(false);
    };
    let job = root.join(ROOT).join(format!("restore-{id}"));
    if inspect(&job.join(PLAN))? != Kind::Absent {
        return Err(restore_conflict());
    }
    fs::remove_file(root.join(REQUEST)).map_err(restore_io)?;
    Ok(true)
}

#[cfg(windows)]
pub(crate) fn interrupted(root: &Path) -> AppResult<bool> {
    let Some(id) = requested_id(root)? else {
        return Ok(false);
    };
    let job = root.join(ROOT).join(format!("restore-{id}"));
    Ok(inspect(&job.join(PLAN))? == Kind::File)
}

#[cfg(any(windows, test))]
pub(crate) fn request_rollback(profile: &DesktopProfile) -> AppResult<Uuid> {
    let root = profile.root();
    let id = requested_id(root)?.ok_or_else(restore_conflict)?;
    let job = root.join(ROOT).join(format!("restore-{id}"));
    let plan: Plan = read_json(&job.join(PLAN), 8 * 1024)?;
    if plan.id != id
        || !plan
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .eq(candidate_names())
    {
        return Err(restore_conflict());
    }
    atomic_json(&job.join(ROLLBACK), &id).map_err(restore_io)?;
    Ok(id)
}

pub(crate) fn review_needed(root: &Path) -> AppResult<bool> {
    match inspect(&root.join(REVIEW))? {
        Kind::Absent => Ok(false),
        Kind::File => Ok(true),
        Kind::Directory => Err(restore_conflict()),
    }
}

#[cfg(windows)]
pub(crate) fn finish_review(root: &Path) -> AppResult<()> {
    if has_request(root)? {
        return Err(restore_conflict());
    }
    if review_needed(root)? {
        fs::remove_file(root.join(REVIEW)).map_err(restore_io)?;
    }
    Ok(())
}

fn restore_conflict() -> AppErrorDto {
    restore_error(
        "storage.restore_reconcile_failed",
        "恢复记录与文件现状不一致，已保留原档案和恢复现场",
    )
}

fn restore_io(_: impl std::fmt::Display) -> AppErrorDto {
    restore_error(
        "storage.restore_failed",
        "无法读取或恢复档案，请检查权限、空间及恢复点状态",
    )
}

fn restore_error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(code, message)
}

fn check_cancelled(token: &tokio_util::sync::CancellationToken) -> AppResult<()> {
    if token.is_cancelled() {
        Err(restore_error(
            "storage.restore_cancelled",
            "已取消安排档案恢复",
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::{database::Persistence, protection::TestDataProtector};
    use tokio_util::sync::CancellationToken;

    #[test]
    fn preparation_can_run_under_the_desktop_task_owner() {
        fn assert_send<F: std::future::Future + Send>(_: F) {}
        assert_send(prepare(PathBuf::new(), PathBuf::new(), Default::default()));
    }

    #[test]
    fn interrupted_rollback_recovers_original_and_keeps_the_input() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let profile = DesktopProfile::open(root).unwrap();
        let id = Uuid::new_v4();
        let job = root.join(ROOT).join(format!("restore-{id}"));
        let incoming = job.join("incoming");
        fs::create_dir_all(incoming.join("profile")).unwrap();
        fs::create_dir(job.join("original")).unwrap();
        let settings = "api-environments.dpapi";
        fs::write(root.join(settings), b"old configuration").unwrap();
        fs::write(root.join(DATABASE), b"old database fixture").unwrap();
        fs::write(incoming.join(DATABASE), b"restore database fixture").unwrap();
        fs::write(source_path(&incoming, settings), b"restore configuration").unwrap();
        let (profile_entries, files) = inventory(&incoming).unwrap();
        let layout = Layout {
            id,
            backup_id: Uuid::new_v4(),
            profile_entries,
            files,
        };
        let plan = make_plan(root, &incoming, &layout).unwrap();
        atomic_json(&job.join(LAYOUT), &layout).unwrap();
        atomic_json(&job.join(PLAN), &plan).unwrap();
        fs::write(root.join(REQUEST), id.to_string()).unwrap();
        for entry in plan
            .entries
            .iter()
            .filter(|entry| [DATABASE, settings].contains(&entry.name.as_str()))
        {
            switch_entry(entry, root, &job, &incoming).unwrap();
        }
        assert_eq!(request_rollback(&profile).unwrap(), id);
        fs::rename(root.join(settings), source_path(&incoming, settings)).unwrap();
        assert!(apply_pending(&profile).unwrap().is_none());
        assert!(!has_request(root).unwrap());
        assert!(review_needed(root).unwrap());
        assert!(job.join("rolled-back.json").is_file());
        assert_eq!(
            fs::read(root.join(DATABASE)).unwrap(),
            b"old database fixture"
        );
        assert_eq!(fs::read(root.join(settings)).unwrap(), b"old configuration");
        assert_eq!(
            fs::read(incoming.join(DATABASE)).unwrap(),
            b"restore database fixture"
        );
        assert_eq!(
            fs::read(source_path(&incoming, settings)).unwrap(),
            b"restore configuration"
        );
    }

    #[tokio::test]
    async fn restart_resumes_a_partly_switched_restore_and_preserves_old_data() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let profile = DesktopProfile::open(root).unwrap();
        let database = root.join(DATABASE);
        let store = Persistence::for_test(&database, std::sync::Arc::new(TestDataProtector)).await;
        let pool = store.pool_handle().unwrap();
        sqlx::raw_sql("INSERT INTO ai_chat_conversations (id,title,created_at,updated_at) VALUES ('restore-case','Original','2026-01-01','2026-01-01');
            INSERT INTO ai_chat_messages (id,conversation_id,sequence,role,status,content,created_at,updated_at)
            VALUES ('restore-message','restore-case',0,'assistant','streaming','Saved snapshot','2026-01-01','2026-01-01');")
            .execute(&pool).await.unwrap();
        store.close().await;
        fs::write(root.join("api-environments.dpapi"), b"snapshot config").unwrap();
        let backup_id = Uuid::new_v4();
        Persistence::create_stopped_update_backup(&database, backup_id)
            .await
            .unwrap();
        let backup = root.join(ROOT).join(format!("pre-update-{backup_id}"));

        fs::write(root.join("api-environments.dpapi"), b"live config").unwrap();
        fs::create_dir(root.join("terminal-assets")).unwrap();
        fs::write(root.join("terminal-assets/current.txt"), b"live only").unwrap();
        let store = Persistence::for_test(&database, std::sync::Arc::new(TestDataProtector)).await;
        sqlx::query(
            "UPDATE ai_chat_messages SET content='Current data' WHERE id='restore-message'",
        )
        .execute(&store.pool_handle().unwrap())
        .await
        .unwrap();
        store.close().await;

        let never_run = prepare(root.to_owned(), backup.clone(), CancellationToken::new())
            .await
            .unwrap();
        assert!(cancel_request(root).unwrap());
        assert!(apply_pending(&profile).unwrap().is_none());
        assert!(
            root.join(ROOT)
                .join(format!("restore-{never_run}"))
                .exists()
        );

        let id = prepare(root.to_owned(), backup, CancellationToken::new())
            .await
            .unwrap();
        let job = root.join(ROOT).join(format!("restore-{id}"));
        let staged = job.join("incoming");
        let layout: Layout = read_json(&job.join(LAYOUT), 64 * 1024 * 1024).unwrap();
        let plan = make_plan(root, &staged, &layout).unwrap();
        atomic_json(&job.join(PLAN), &plan).unwrap();
        let file = plan
            .entries
            .iter()
            .find(|entry| entry.name == "api-environments.dpapi")
            .unwrap();
        fs::rename(root.join(&file.name), job.join("original").join(&file.name)).unwrap();
        assert_eq!(
            cancel_request(root).unwrap_err().code,
            "storage.restore_reconcile_failed"
        );

        assert_eq!(apply_pending(&profile).unwrap(), Some(id));
        assert!(review_needed(root).unwrap());
        assert!(apply_pending(&profile).unwrap().is_none());
        assert_eq!(
            fs::read(root.join("api-environments.dpapi")).unwrap(),
            b"snapshot config"
        );
        assert_eq!(
            fs::read(job.join("original/api-environments.dpapi")).unwrap(),
            b"live config"
        );
        assert_eq!(
            fs::read(job.join("original/terminal-assets/current.txt")).unwrap(),
            b"live only"
        );
        assert!(!root.join("terminal-assets").exists());

        async fn message(path: &Path) -> (String, String) {
            let mut connection = SqliteConnection::connect_with(
                &SqliteConnectOptions::new().filename(path).read_only(true),
            )
            .await
            .unwrap();
            let answer = sqlx::query_as(
                "SELECT content,status FROM ai_chat_messages WHERE id='restore-message'",
            )
            .fetch_one(&mut connection)
            .await
            .unwrap();
            connection.close().await.unwrap();
            answer
        }
        assert_eq!(
            message(&database).await,
            ("Saved snapshot".into(), "failed".into())
        );
        assert_eq!(
            message(&job.join("original").join(DATABASE)).await,
            ("Current data".into(), "streaming".into())
        );
    }
}
