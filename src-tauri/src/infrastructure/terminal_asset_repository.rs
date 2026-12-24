use super::protection::{DataProtector, UserDataProtector};
use crate::modules::terminal_assets::{
    SshAuthentication, SshPrivateKey, TerminalAssetMutation, TerminalAssetTarget,
};
use crate::modules::terminal_connections::{
    PreparedAuthentication, PreparedSshAsset, PrivateKeyMutation,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zeroize::Zeroizing;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredAssets {
    library: TerminalAssetLibrary,
    // Ciphertext only. References are immutable and shared by cloned assets.
    secrets: HashMap<String, Vec<u8>>,
}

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
    protector: Arc<dyn DataProtector>,
}

impl TerminalAssetRepository {
    pub fn new(app_data: &Path) -> Self {
        Self {
            directory: Arc::new(app_data.join("terminal-assets")),
            lock: Arc::new(Mutex::new(())),
            protector: Arc::new(UserDataProtector),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_test_protection(app_data: &Path) -> Self {
        let mut repository = Self::new(app_data);
        repository.protector = Arc::new(super::protection::TestDataProtector);
        repository
    }

    pub(crate) fn remote_project_runtime_directory(&self) -> PathBuf {
        self.directory.join("remote-project-runtime")
    }

    pub fn list(&self) -> AppResult<TerminalAssetLibrary> {
        let _guard = self.lock.lock();
        Ok(self.load()?.library)
    }

    pub fn mutate(
        &self,
        mut request: MutateTerminalAssetRequest,
    ) -> AppResult<TerminalAssetLibrary> {
        let _guard = self.lock.lock();
        let mut stored = self.load()?;
        let password = request.password.take().map(Zeroizing::new);
        if let Some(password) = password {
            if password.is_empty() || password.len() > 4096 {
                return Err(AppErrorDto::new(
                    "ssh.password_invalid",
                    "密码需为 1–4096 字节",
                ));
            }
            let input = match &mut request.mutation {
                TerminalAssetMutation::Create { input }
                | TerminalAssetMutation::Update { input, .. } => input,
                _ => {
                    return Err(AppErrorDto::new(
                        "ssh.password_invalid",
                        "此操作不能修改密码",
                    ));
                }
            };
            let TerminalAssetTarget::Ssh {
                authentication: SshAuthentication::Password { credential_id },
                ..
            } = &mut input.target
            else {
                return Err(AppErrorDto::new("ssh.password_invalid", "请先选择密码认证"));
            };
            let id = uuid::Uuid::new_v4().to_string();
            stored
                .secrets
                .insert(id.clone(), self.protector.protect(password.as_bytes())?);
            *credential_id = Some(id);
        }
        stored.library = apply_mutation(&stored.library, request)?;
        for asset in &stored.library.assets {
            if let TerminalAssetTarget::Ssh {
                authentication: SshAuthentication::Password { credential_id },
                ..
            } = &asset.input.target
                && credential_id
                    .as_ref()
                    .is_none_or(|id| !stored.secrets.contains_key(id))
            {
                return Err(AppErrorDto::new("ssh.password_required", "请输入 SSH 密码"));
            }
        }
        self.commit(stored)
    }

    pub fn mutate_key(
        &self,
        request: PrivateKeyMutation,
        imported: Option<(SshPrivateKey, Zeroizing<Vec<u8>>)>,
    ) -> AppResult<TerminalAssetLibrary> {
        let _guard = self.lock.lock();
        let mut stored = self.load()?;
        if stored.library.revision != request.expected_revision {
            return Err(AppErrorDto::new(
                "terminal.assets_conflict",
                "私钥列表已更新，请刷新后重试",
            ));
        }
        match request.operation.as_str() {
            "save" => {
                if let Some((key, plaintext)) = imported {
                    stored
                        .secrets
                        .insert(key.id.clone(), self.protector.protect(&plaintext)?);
                    if let Some(old) = stored
                        .library
                        .private_keys
                        .iter_mut()
                        .find(|old| old.id == key.id)
                    {
                        *old = key;
                    } else {
                        stored.library.private_keys.push(key);
                    }
                } else {
                    let key = stored
                        .library
                        .private_keys
                        .iter_mut()
                        .find(|key| Some(&key.id) == request.id.as_ref())
                        .ok_or_else(|| AppErrorDto::new("ssh.key_not_found", "私钥不存在"))?;
                    key.name = request.name.trim().to_owned();
                    key.updated_at = chrono::Utc::now().to_rfc3339();
                }
            }
            "delete" => {
                let id = request
                    .id
                    .as_ref()
                    .ok_or_else(|| AppErrorDto::new("ssh.key_not_found", "私钥不存在"))?;
                if stored.library.assets.iter().any(|asset| matches!(&asset.input.target, TerminalAssetTarget::Ssh { authentication: SshAuthentication::PrivateKey { key_id }, .. } if key_id == id)) {
                    return Err(AppErrorDto::new("ssh.key_in_use", "私钥正被 SSH 资产使用，请先更换资产的认证方式"));
                }
                if !stored.library.private_keys.iter().any(|key| &key.id == id) {
                    return Err(AppErrorDto::new("ssh.key_not_found", "私钥不存在"));
                }
                stored.library.private_keys.retain(|key| &key.id != id);
            }
            _ => return Err(AppErrorDto::new("ssh.key_invalid", "不支持的私钥操作")),
        }
        stored.library.revision = stored
            .library
            .revision
            .checked_add(1)
            .ok_or_else(storage_error)?;
        validate_library(&stored.library)?;
        self.commit(stored)
    }

    pub fn authentication(
        &self,
        authentication: &SshAuthentication,
        password: Option<Zeroizing<String>>,
    ) -> AppResult<PreparedAuthentication> {
        let _guard = self.lock.lock();
        let stored = self.load()?;
        self.authentication_from_stored(&stored, authentication, password)
    }

    pub(crate) fn editor_password(&self, asset_id: &str) -> AppResult<String> {
        let _guard = self.lock.lock();
        let stored = self.load()?;
        let authentication = stored
            .library
            .assets
            .iter()
            .find(|asset| asset.id == asset_id)
            .and_then(|asset| match &asset.input.target {
                TerminalAssetTarget::Ssh {
                    authentication: auth @ SshAuthentication::Password { .. },
                    ..
                } => Some(auth),
                _ => None,
            })
            .ok_or_else(|| AppErrorDto::new("ssh.password_required", "此资产未保存 SSH 密码"))?;
        match self.authentication_from_stored(&stored, authentication, None)? {
            PreparedAuthentication::Password(password) => Ok(password.to_string()),
            _ => Err(storage_error()),
        }
    }

    pub fn prepare_ssh_asset(&self, asset_id: &str) -> AppResult<PreparedSshAsset> {
        let _guard = self.lock.lock();
        let stored = self.load()?;
        let asset = stored
            .library
            .assets
            .iter()
            .find(|asset| asset.id == asset_id)
            .ok_or_else(|| AppErrorDto::new("terminal.asset_not_found", "SSH 资产不存在"))?;
        if asset.input.expires_at.as_ref().is_some_and(|value| {
            chrono::DateTime::parse_from_rfc3339(value)
                .is_ok_and(|expires| expires <= chrono::Utc::now())
        }) {
            return Err(AppErrorDto::new(
                "terminal.asset_expired",
                "SSH 资产已过期，请先更新到期时间",
            ));
        }
        let TerminalAssetTarget::Ssh {
            host,
            port,
            username,
            authentication,
            host_key_fingerprint,
        } = &asset.input.target
        else {
            return Err(AppErrorDto::new(
                "terminal.asset_not_ssh",
                "所选资产不是 SSH 连接",
            ));
        };
        let fingerprint = host_key_fingerprint.clone().ok_or_else(|| {
            AppErrorDto::new(
                "ssh.host_key_untrusted",
                "请先编辑资产并测试连接，确认服务器主机指纹",
            )
        })?;
        Ok(PreparedSshAsset {
            host: host.clone(),
            port: *port,
            username: username.clone(),
            host_key_fingerprint: fingerprint,
            authentication: self.authentication_from_stored(&stored, authentication, None)?,
        })
    }

    fn authentication_from_stored(
        &self,
        stored: &StoredAssets,
        authentication: &SshAuthentication,
        password: Option<Zeroizing<String>>,
    ) -> AppResult<PreparedAuthentication> {
        match authentication {
            SshAuthentication::None => Ok(PreparedAuthentication::None),
            SshAuthentication::Password { credential_id } => {
                let password = if let Some(password) = password.filter(|value| !value.is_empty()) {
                    password
                } else {
                    let bytes = self.protector.unprotect(
                        stored
                            .secrets
                            .get(credential_id.as_deref().unwrap_or_default())
                            .ok_or_else(|| {
                                AppErrorDto::new("ssh.password_required", "请输入 SSH 密码")
                            })?,
                    )?;
                    Zeroizing::new(String::from_utf8(bytes).map_err(|_| storage_error())?)
                };
                if password.len() > 4096 {
                    return Err(AppErrorDto::new("ssh.password_invalid", "密码超过长度限制"));
                }
                Ok(PreparedAuthentication::Password(password))
            }
            SshAuthentication::PrivateKey { key_id } => {
                if !stored
                    .library
                    .private_keys
                    .iter()
                    .any(|key| &key.id == key_id)
                {
                    return Err(AppErrorDto::new("ssh.key_not_found", "所选私钥不存在"));
                }
                let raw = Zeroizing::new(
                    self.protector
                        .unprotect(stored.secrets.get(key_id).ok_or_else(storage_error)?)?,
                );
                let text = std::str::from_utf8(&raw).map_err(|_| storage_error())?;
                let key = russh::keys::decode_secret_key(text, None).map_err(|_| {
                    AppErrorDto::new("ssh.key_invalid", "无法读取已保存私钥，请重新导入")
                })?;
                Ok(PreparedAuthentication::PrivateKey(Arc::new(key)))
            }
        }
    }

    fn commit(&self, mut stored: StoredAssets) -> AppResult<TerminalAssetLibrary> {
        stored.secrets.retain(|id, _| stored.library.private_keys.iter().any(|key| &key.id == id) || stored.library.assets.iter().any(|asset| matches!(&asset.input.target, TerminalAssetTarget::Ssh { authentication: SshAuthentication::Password { credential_id: Some(reference) }, .. } if reference == id)));
        let next = &stored.library;
        let payload = serde_json::to_vec(&stored).map_err(|_| storage_error())?;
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
        Ok(stored.library)
    }

    fn load(&self) -> AppResult<StoredAssets> {
        let mut best: Option<StoredAssets> = None;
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
            let Ok(value) = serde_json::from_slice::<StoredAssets>(&payload).or_else(|_| {
                serde_json::from_slice::<TerminalAssetLibrary>(&payload).map(|library| {
                    StoredAssets {
                        library,
                        ..StoredAssets::default()
                    }
                })
            }) else {
                continue;
            };
            if value.library.revision % 2 != slot || validate_library(&value.library).is_err() {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|old| value.library.revision > old.library.revision)
            {
                best = Some(value);
            }
        }
        match best {
            Some(value) => Ok(value),
            None if !present => Ok(StoredAssets::default()),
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
        TerminalAssetIconColor, TerminalAssetInput, TerminalAssetMutation, TerminalAssetTarget,
    };

    fn create(
        repository: &TerminalAssetRepository,
        revision: u32,
        name: &str,
    ) -> AppResult<TerminalAssetLibrary> {
        repository.mutate(MutateTerminalAssetRequest {
            password: None,
            expected_revision: revision,
            mutation: TerminalAssetMutation::Create {
                input: TerminalAssetInput {
                    icon_color: Some(TerminalAssetIconColor::Purple),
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
        assert_eq!(
            recovered.assets[0].input.icon_color,
            Some(TerminalAssetIconColor::Purple)
        );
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

    #[test]
    fn ssh_terminal_preparation_requires_trust_and_rejects_expired_assets() {
        let directory = tempfile::tempdir().unwrap();
        let repository = TerminalAssetRepository::with_test_protection(directory.path());
        let create_ssh = |revision, name: &str, fingerprint, expires_at| {
            repository
                .mutate(MutateTerminalAssetRequest {
                    password: None,
                    expected_revision: revision,
                    mutation: TerminalAssetMutation::Create {
                        input: TerminalAssetInput {
                            icon_color: None,
                            parent_id: None,
                            name: name.into(),
                            notes: String::new(),
                            expires_at,
                            target: TerminalAssetTarget::Ssh {
                                host: "127.0.0.1".into(),
                                port: 22,
                                username: "tester".into(),
                                authentication: SshAuthentication::None,
                                host_key_fingerprint: fingerprint,
                            },
                        },
                    },
                })
                .unwrap()
                .assets
                .into_iter()
                .find(|asset| asset.input.name == name)
                .unwrap()
        };
        let untrusted = create_ssh(0, "untrusted", None, None);
        assert_eq!(
            repository
                .prepare_ssh_asset(&untrusted.id)
                .err()
                .unwrap()
                .code,
            "ssh.host_key_untrusted"
        );
        let fingerprint = "SHA256:abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ".to_string();
        let trusted = create_ssh(1, "trusted", Some(fingerprint.clone()), None);
        let prepared = repository.prepare_ssh_asset(&trusted.id).unwrap();
        assert_eq!(prepared.host, "127.0.0.1");
        assert_eq!(prepared.host_key_fingerprint, fingerprint);
        let expired = create_ssh(
            2,
            "expired",
            Some("SHA256:abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ".into()),
            Some((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339()),
        );
        assert_eq!(
            repository
                .prepare_ssh_asset(&expired.id)
                .err()
                .unwrap()
                .code,
            "terminal.asset_expired"
        );
    }
}
