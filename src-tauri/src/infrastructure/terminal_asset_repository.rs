use parking_lot::Mutex;
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::error::{AppErrorDto, AppResult};
use crate::modules::terminal_assets::{
    MutateTerminalAssetRequest, TerminalAssetLibrary, apply_mutation, validate_library,
};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct TerminalAssetRepository {
    directory: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
}

impl TerminalAssetRepository {
    pub fn new(app_data: &Path) -> Self {
        Self {
            directory: Arc::new(app_data.join("terminal-assets")),
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn list(&self) -> AppResult<TerminalAssetLibrary> {
        let _guard = self.lock.lock();
        self.load()
    }

    pub fn mutate(&self, request: MutateTerminalAssetRequest) -> AppResult<TerminalAssetLibrary> {
        let _guard = self.lock.lock();
        let current = self.load()?;
        let next = apply_mutation(&current, request)?;
        let payload = serde_json::to_vec(&next).map_err(|_| storage_error())?;
        if payload.len() as u64 > MAX_BYTES {
            return Err(AppErrorDto::new(
                "terminal.assets_limit",
                "资产配置超过 16 MiB 上限",
            ));
        }
        fs::create_dir_all(self.directory.as_path()).map_err(|_| storage_error())?;
        // Two fixed slots bound disk use. The previous valid slot survives every
        // write/rename failure; an abandoned temporary file is overwritten on retry.
        let slot = self
            .directory
            .join(format!("assets-{}.json", next.revision % 2));
        let temporary = self.directory.join("assets.pending");
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&temporary)?;
            file.write_all(&payload)?;
            file.sync_all()?;
            drop(file);
            if slot.exists() {
                fs::remove_file(&slot)?;
            }
            fs::rename(&temporary, &slot)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
            return Err(storage_error());
        }
        Ok(next)
    }

    fn load(&self) -> AppResult<TerminalAssetLibrary> {
        let mut best: Option<TerminalAssetLibrary> = None;
        let mut present = false;
        for slot in 0..2 {
            let path = self.directory.join(format!("assets-{slot}.json"));
            let file = match fs::File::open(path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(storage_error()),
            };
            present = true;
            let mut payload = Vec::new();
            if file.take(MAX_BYTES + 1).read_to_end(&mut payload).is_err()
                || payload.len() as u64 > MAX_BYTES
            {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<TerminalAssetLibrary>(&payload) else {
                continue;
            };
            if value.revision % 2 != slot || validate_library(&value).is_err() {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|old| value.revision > old.revision)
            {
                best = Some(value);
            }
        }
        match best {
            Some(value) => Ok(value),
            None if !present => Ok(TerminalAssetLibrary::default()),
            None => Err(AppErrorDto::new(
                "terminal.assets_corrupt",
                "资产配置及备份均无法读取，请保留配置文件并恢复备份",
            )),
        }
    }
}

fn storage_error() -> AppErrorDto {
    AppErrorDto::new(
        "terminal.assets_storage",
        "无法读写终端资产配置，请检查本地存储权限和可用空间",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::terminal_assets::{
        TerminalAssetInput, TerminalAssetMutation, TerminalAssetTarget,
    };

    fn create(
        repository: &TerminalAssetRepository,
        revision: u32,
        name: &str,
    ) -> AppResult<TerminalAssetLibrary> {
        repository.mutate(MutateTerminalAssetRequest {
            expected_revision: revision,
            mutation: TerminalAssetMutation::Create {
                input: TerminalAssetInput {
                    parent_id: None,
                    name: name.into(),
                    notes: String::new(),
                    expires_at: None,
                    target: TerminalAssetTarget::Directory,
                },
            },
        })
    }

    #[test]
    fn terminal_assets_persist_and_recover_the_previous_valid_slot() {
        let directory = tempfile::tempdir().unwrap();
        let repository = TerminalAssetRepository::new(directory.path());
        create(&repository, 0, "first").unwrap();
        create(&repository, 1, "second").unwrap();
        assert_eq!(
            TerminalAssetRepository::new(directory.path())
                .list()
                .unwrap()
                .assets
                .len(),
            2
        );
        fs::write(repository.directory.join("assets-0.json"), b"corrupted").unwrap();
        let recovered = repository.list().unwrap();
        assert_eq!(recovered.revision, 1);
        assert_eq!(recovered.assets.len(), 1);
        create(&repository, 1, "recovered").unwrap();
        assert_eq!(repository.list().unwrap().assets.len(), 2);
    }

    #[test]
    fn terminal_assets_storage_stays_bounded_and_conflicts_do_not_overwrite() {
        let directory = tempfile::tempdir().unwrap();
        let repository = TerminalAssetRepository::new(directory.path());
        for index in 0..10 {
            create(&repository, index, &format!("asset {index}")).unwrap();
        }
        assert_eq!(
            fs::read_dir(repository.directory.as_path())
                .unwrap()
                .count(),
            2
        );
        assert!(create(&repository, 2, "stale").is_err());
        assert_eq!(repository.list().unwrap().assets.len(), 10);
    }

    #[test]
    fn terminal_assets_invalid_files_are_not_silently_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let repository = TerminalAssetRepository::new(directory.path());
        create(&repository, 0, "first").unwrap();
        fs::write(repository.directory.join("assets-1.json"), b"invalid").unwrap();
        assert_eq!(
            repository.list().unwrap_err().code,
            "terminal.assets_corrupt"
        );
        assert!(create(&repository, 0, "replacement").is_err());
        assert_eq!(
            fs::read(repository.directory.join("assets-1.json")).unwrap(),
            b"invalid"
        );
    }

    #[test]
    fn terminal_assets_failed_write_retains_last_successful_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let repository = TerminalAssetRepository::new(directory.path());
        create(&repository, 0, "first").unwrap();
        fs::create_dir(repository.directory.join("assets.pending")).unwrap();
        assert!(create(&repository, 1, "failed").is_err());
        let loaded = repository.list().unwrap();
        assert_eq!(loaded.revision, 1);
        assert_eq!(loaded.assets[0].input.name, "first");
    }
}
