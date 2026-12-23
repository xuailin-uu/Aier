use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use crate::error::{AppErrorDto, AppResult};

const DATABASE: &str = "tools-desktop.sqlite3";
const RECEIPT: &str = "storage-initialized-v1";
const BACKUP_REQUEST: &str = "manual-backup-request.v1";
const EXISTING_PROFILE_FILES: &[&str] = &[
    RECEIPT,
    "tools-desktop.sqlite3-wal",
    "tools-desktop.sqlite3-shm",
    "tools-desktop.sqlite3-journal",
    "ai-agent-settings.json",
    "ai-chat-attachments",
    "ai-memory",
    "api-environments.dpapi",
    "capture-history.dpapi",
    "cloud-documents",
    "cloud-library.json",
    "terminal-assets",
];

pub(crate) struct DesktopProfile {
    root: PathBuf,
    _lease: File,
}

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(crate) fn headless_validation_root(config: &tauri::Config) -> Option<PathBuf> {
    let headless = config
        .plugins
        .0
        .get("aierValidation")
        .and_then(|options| options.get("headless"))
        .and_then(serde_json::Value::as_bool);
    (config.identifier == "com.toolsdesktop.app.validation" && headless == Some(true))
        .then(|| PathBuf::from(r"D:\DeveloperToolbox\release-validation\profile"))
}

impl DesktopProfile {
    #[cfg(any(all(windows, feature = "desktop"), test))]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn open(root: &Path) -> AppResult<Self> {
        super::cloud_document_files::ensure_safe_path(root).map_err(|_| unsafe_path())?;
        fs::create_dir_all(root).map_err(profile_io)?;
        let lock_path = root.join("storage.lock");
        super::cloud_document_files::ensure_safe_path(&lock_path).map_err(|_| unsafe_path())?;
        let lease = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(profile_io)?;
        lease.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => AppErrorDto::new(
                "storage.profile_busy",
                "数据目录正由另一个工具箱或维护任务使用",
            )
            .retryable(),
            std::fs::TryLockError::Error(error) => profile_io(error),
        })?;
        Ok(Self {
            root: root.to_owned(),
            _lease: lease,
        })
    }

    pub(crate) fn database(&self) -> AppResult<(PathBuf, bool)> {
        let path = self.root.join(DATABASE);
        super::cloud_document_files::ensure_safe_path(&path).map_err(|_| unsafe_path())?;
        for file in &EXISTING_PROFILE_FILES[1..4] {
            super::cloud_document_files::ensure_safe_path(&self.root.join(file))
                .map_err(|_| unsafe_path())?;
        }
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => return Ok((path, false)),
            Ok(_) => return Err(unsafe_path()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(profile_io(error)),
        }
        for relative in EXISTING_PROFILE_FILES {
            match fs::symlink_metadata(self.root.join(relative)) {
                Ok(_) => {
                    return Err(AppErrorDto::new(
                        "storage.database_missing",
                        "现有数据目录缺少主数据库，请保留当前文件并使用备份恢复",
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(profile_io(error)),
            }
        }
        Ok((path, true))
    }

    pub(crate) fn record_initialized(&self) -> AppResult<()> {
        let receipt = self.root.join(RECEIPT);
        super::cloud_document_files::ensure_safe_path(&receipt).map_err(|_| unsafe_path())?;
        match fs::symlink_metadata(&receipt) {
            Ok(metadata) if metadata.is_file() => return Ok(()),
            Ok(_) => return Err(unsafe_path()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(profile_io(error)),
        }
        let mut pending = tempfile::NamedTempFile::new_in(&self.root).map_err(profile_io)?;
        pending.write_all(b"1\n").map_err(profile_io)?;
        pending.as_file().sync_all().map_err(profile_io)?;
        pending
            .persist_noclobber(&receipt)
            .map_err(|error| profile_io(error.error))?;
        Ok(())
    }

    pub(crate) fn pending_backup(&self) -> AppResult<Option<uuid::Uuid>> {
        use std::io::Read;

        let path = self.root.join(BACKUP_REQUEST);
        super::cloud_document_files::ensure_safe_path(&path).map_err(|_| unsafe_path())?;
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Err(unsafe_path()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(profile_io(error)),
        }
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(profile_io)?
            .take(37)
            .read_to_end(&mut bytes)
            .map_err(profile_io)?;
        if bytes.len() == 36
            && let Ok(id) = uuid::Uuid::try_parse_ascii(&bytes)
        {
            return Ok(Some(id));
        }
        Err(AppErrorDto::new(
            "storage.backup_request_invalid",
            "手动备份请求无法读取，请取消请求后重新创建",
        ))
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn schedule_backup(&self) -> AppResult<uuid::Uuid> {
        if let Some(id) = self.pending_backup()? {
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4();
        let mut request = tempfile::NamedTempFile::new_in(&self.root).map_err(profile_io)?;
        request
            .write_all(id.to_string().as_bytes())
            .map_err(profile_io)?;
        request.as_file().sync_all().map_err(profile_io)?;
        match request.persist_noclobber(self.root.join(BACKUP_REQUEST)) {
            Ok(_) => Ok(id),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => self
                .pending_backup()?
                .ok_or_else(|| profile_io(error.error)),
            Err(error) => Err(profile_io(error.error)),
        }
    }

    pub(crate) fn clear_backup_request(&self) -> AppResult<()> {
        let path = self.root.join(BACKUP_REQUEST);
        super::cloud_document_files::ensure_safe_path(&path).map_err(|_| unsafe_path())?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(profile_io(error)),
        }
    }
}

fn profile_io(error: io::Error) -> AppErrorDto {
    let (code, message) = match error.kind() {
        io::ErrorKind::PermissionDenied => ("storage.profile_denied", "没有数据目录的读写权限"),
        io::ErrorKind::StorageFull => ("storage.profile_full", "数据盘空间不足"),
        _ => ("storage.profile_io", "无法访问应用数据目录"),
    };
    AppErrorDto::new(code, message).retryable()
}

fn unsafe_path() -> AppErrorDto {
    AppErrorDto::new(
        "storage.profile_unsafe",
        "应用数据目录或数据库位置包含链接、重解析点或未知文件类型",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_headless_validation_uses_the_local_fixture_directory() {
        let mut config: tauri::Config = serde_json::from_value(serde_json::json!({
            "identifier": "com.toolsdesktop.app.validation"
        }))
        .unwrap();
        assert!(headless_validation_root(&config).is_none());
        config.plugins.0.insert(
            "aierValidation".into(),
            serde_json::json!({"headless": true}),
        );
        assert_eq!(
            headless_validation_root(&config),
            Some(PathBuf::from(
                r"D:\DeveloperToolbox\release-validation\profile"
            ))
        );
        config.identifier = "com.toolsdesktop.app".into();
        assert!(headless_validation_root(&config).is_none());
    }

    #[test]
    fn profile_has_one_writer_until_lease_drops() {
        let root = tempfile::tempdir().unwrap();
        let held = DesktopProfile::open(root.path()).unwrap();
        let blocked = DesktopProfile::open(root.path()).err().unwrap();
        assert_eq!(blocked.code, "storage.profile_busy");
        drop(held);
        assert!(DesktopProfile::open(root.path()).is_ok());
    }

    #[test]
    fn startup_only_creates_a_database_in_a_fresh_profile() {
        let root = tempfile::tempdir().unwrap();
        let profile = DesktopProfile::open(root.path()).unwrap();
        let (database, create) = profile.database().unwrap();
        assert!(create);
        fs::write(&database, b"fixture").unwrap();
        assert!(!profile.database().unwrap().1);
        profile.record_initialized().unwrap();
        profile.record_initialized().unwrap();
        fs::remove_file(&database).unwrap();
        let missing = profile.database().unwrap_err();
        assert_eq!(missing.code, "storage.database_missing");
        assert!(!database.exists());
    }

    #[test]
    fn surviving_wal_or_configuration_prevents_empty_replacement() {
        for existing in ["tools-desktop.sqlite3-wal", "api-environments.dpapi"] {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join(existing), b"fixture").unwrap();
            let profile = DesktopProfile::open(root.path()).unwrap();
            assert_eq!(
                profile.database().unwrap_err().code,
                "storage.database_missing"
            );
            assert_eq!(fs::read(root.path().join(existing)).unwrap(), b"fixture");
        }
    }

    #[test]
    fn backup_request_is_durable_deduplicated_and_cancellable() {
        let root = tempfile::tempdir().unwrap();
        let profile = DesktopProfile::open(root.path()).unwrap();
        assert!(profile.pending_backup().unwrap().is_none());
        let id = profile.schedule_backup().unwrap();
        assert_eq!(profile.schedule_backup().unwrap(), id);
        drop(profile);

        let profile = DesktopProfile::open(root.path()).unwrap();
        assert_eq!(profile.pending_backup().unwrap(), Some(id));
        profile.clear_backup_request().unwrap();
        profile.clear_backup_request().unwrap();
        assert!(profile.pending_backup().unwrap().is_none());
        fs::write(root.path().join(BACKUP_REQUEST), b"invalid content").unwrap();
        assert_eq!(
            profile.schedule_backup().unwrap_err().code,
            "storage.backup_request_invalid"
        );
        profile.clear_backup_request().unwrap();
        assert_ne!(profile.schedule_backup().unwrap(), id);
    }
}
