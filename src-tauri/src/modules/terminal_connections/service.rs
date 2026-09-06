use super::{
    ConnectionTestResult, PrivateKeyMutation, SelectedPrivateKeyFile, TestTerminalConnectionRequest,
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::{ssh, terminal_asset_repository::TerminalAssetRepository},
    modules::{
        terminal::profiles,
        terminal_assets::{
            SshPrivateKey, TerminalAssetLibrary, TerminalAssetTarget, validate_input,
        },
    },
    tasks::{TaskRegistry, TaskState},
};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    io::Read,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct TerminalConnectionService(Arc<Inner>);
struct Inner {
    repository: TerminalAssetRepository,
    blocking: Arc<Semaphore>,
    slots: Arc<Semaphore>,
    #[cfg(feature = "desktop")]
    picker: Arc<Semaphore>,
    tasks: TaskRegistry,
    active: Mutex<HashMap<String, CancellationToken>>,
    stopped: CancellationToken,
    released: Notify,
    files: Mutex<HashMap<String, (PathBuf, Instant)>>,
    #[cfg(feature = "desktop")]
    dialog_app: Mutex<Option<tauri::AppHandle>>,
}
struct TestGuard {
    service: TerminalConnectionService,
    owner: String,
    task_id: String,
}
impl Drop for TestGuard {
    fn drop(&mut self) {
        self.service.0.active.lock().remove(&self.owner);
        self.service.0.tasks.remove(&self.task_id);
        self.service.0.released.notify_one();
    }
}
impl TerminalConnectionService {
    pub fn new(
        repository: TerminalAssetRepository,
        blocking: Arc<Semaphore>,
        tasks: TaskRegistry,
    ) -> Self {
        Self(Arc::new(Inner {
            repository,
            blocking,
            tasks,
            slots: Arc::new(Semaphore::new(2)),
            #[cfg(feature = "desktop")]
            picker: Arc::new(Semaphore::new(1)),
            active: Mutex::new(HashMap::new()),
            stopped: CancellationToken::new(),
            released: Notify::new(),
            files: Mutex::new(HashMap::new()),
            #[cfg(feature = "desktop")]
            dialog_app: Mutex::new(None),
        }))
    }
    #[cfg(feature = "desktop")]
    pub fn set_dialog_app(&self, app: tauri::AppHandle) {
        *self.0.dialog_app.lock() = Some(app);
    }

    async fn blocking<T: Send + 'static>(
        &self,
        operation: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let permit = self
            .0
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("connection.busy", "后台操作繁忙，请稍后重试"))?;
        if self.0.stopped.is_cancelled() {
            return Err(ssh::cancelled());
        }
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation()
        })
        .await
        .map_err(|_| AppErrorDto::new("connection.worker_failed", "连接配置操作失败"))?
    }

    pub fn cancel(&self, owner: &str) {
        if let Some(token) = self.0.active.lock().get(owner) {
            token.cancel();
        }
    }
    pub fn shutdown(&self) {
        self.0.stopped.cancel();
        self.0.slots.close();
        for token in self.0.active.lock().values() {
            token.cancel();
        }
        self.0.files.lock().clear();
    }
    pub async fn wait_for_shutdown(&self) {
        loop {
            let notified = self.0.released.notified();
            if self.0.active.lock().is_empty() {
                break;
            }
            notified.await;
        }
    }

    pub async fn test(
        &self,
        mut request: TestTerminalConnectionRequest,
    ) -> AppResult<ConnectionTestResult> {
        let password = request.password.take().map(Zeroizing::new);
        validate_input(&request.input)?;
        if uuid::Uuid::parse_str(&request.owner_id).is_err() {
            return Err(AppErrorDto::new(
                "connection.owner_invalid",
                "连接测试标识无效",
            ));
        }
        let _slot = self.0.slots.clone().try_acquire_owned().map_err(|_| {
            AppErrorDto::new(
                "connection.busy",
                "最多同时测试两个连接，请等待当前测试完成",
            )
        })?;
        let registration = {
            let mut active = self.0.active.lock();
            if self.0.stopped.is_cancelled() {
                return Err(ssh::cancelled());
            }
            if active.contains_key(&request.owner_id) {
                return Err(AppErrorDto::new(
                    "connection.busy",
                    "此窗口已有连接测试正在运行",
                ));
            }
            let task = self
                .0
                .tasks
                .register(&request.owner_id, "terminal-connection-test");
            active.insert(request.owner_id.clone(), task.cancellation.clone());
            task
        };
        let _guard = TestGuard {
            service: self.clone(),
            owner: request.owner_id,
            task_id: registration.id.clone(),
        };
        self.0.tasks.set_state(&registration.id, TaskState::Running);
        let result = match request.input.target {
            TerminalAssetTarget::Directory => Err(AppErrorDto::new(
                "connection.invalid_target",
                "目录不支持连接测试",
            )),
            TerminalAssetTarget::Ssh {
                host,
                port,
                username,
                authentication,
                host_key_fingerprint,
            } => {
                let repository = self.0.repository.clone();
                let prepared = self
                    .blocking(move || repository.authentication(&authentication, password))
                    .await?;
                ssh::test_ssh(
                    &host,
                    port,
                    &username,
                    host_key_fingerprint,
                    prepared,
                    registration.cancellation.clone(),
                )
                .await
            }
            TerminalAssetTarget::LocalTerminal {
                shell_kind,
                starting_directory,
            } => {
                let command = self
                    .blocking(move || local_test_command(shell_kind, starting_directory))
                    .await?;
                test_local(command, registration.cancellation.clone()).await
            }
        };
        if result.as_ref().is_err_and(|error| {
            error.code == "ssh.cleanup_failed" || error.code == "terminal.test_cleanup_failed"
        }) {
            self.0.slots.close();
        }
        self.0.tasks.set_state(
            &registration.id,
            if registration.cancellation.is_cancelled() {
                TaskState::Cancelled
            } else if result.is_ok() {
                TaskState::Completed
            } else {
                TaskState::Failed
            },
        );
        result
    }

    #[cfg(feature = "desktop")]
    pub async fn pick_file(&self) -> AppResult<Option<SelectedPrivateKeyFile>> {
        use tauri_plugin_dialog::DialogExt;
        let _picker = self
            .0
            .picker
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ssh.dialog_busy", "已有私钥文件选择窗口打开"))?;
        let app =
            self.0.dialog_app.lock().clone().ok_or_else(|| {
                AppErrorDto::new("ssh.dialog_unavailable", "文件选择窗口尚未就绪")
            })?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .set_title("选择 SSH 私钥文件")
            .pick_file(move |path| {
                let _ = sender.send(path);
            });
        let path = tokio::select! { biased; _ = self.0.stopped.cancelled() => return Err(ssh::cancelled()), path = receiver => path.map_err(|_| AppErrorDto::new("ssh.dialog_failed", "文件选择窗口已关闭"))? };
        let Some(path) = path else {
            return Ok(None);
        };
        let path = path
            .into_path()
            .map_err(|_| AppErrorDto::new("ssh.key_path_invalid", "私钥文件路径无效"))?;
        let service = self.clone();
        self.blocking(move || service.approve_file(path))
            .await
            .map(Some)
    }
    #[cfg(not(feature = "desktop"))]
    pub async fn pick_file(&self) -> AppResult<Option<SelectedPrivateKeyFile>> {
        Err(AppErrorDto::new(
            "ssh.dialog_unavailable",
            "当前环境不支持系统文件选择器",
        ))
    }

    #[cfg(any(feature = "desktop", test))]
    fn approve_file(&self, path: PathBuf) -> AppResult<SelectedPrivateKeyFile> {
        let path = validate_key_path(path)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| AppErrorDto::new("ssh.key_path_invalid", "私钥文件名无效"))?
            .to_owned();
        let mut files = self.0.files.lock();
        files.retain(|_, (_, created)| created.elapsed() < Duration::from_secs(300));
        if files.len() >= 8 {
            return Err(AppErrorDto::new(
                "ssh.selection_limit",
                "待导入文件达到上限，请关闭其他私钥编辑窗口",
            ));
        }
        let token = uuid::Uuid::new_v4().to_string();
        files.insert(token.clone(), (path, Instant::now()));
        Ok(SelectedPrivateKeyFile { token, file_name })
    }
    pub fn discard_file(&self, token: &str) {
        self.0.files.lock().remove(token);
    }

    pub async fn mutate_key(
        &self,
        mut request: PrivateKeyMutation,
    ) -> AppResult<TerminalAssetLibrary> {
        let passphrase = request.passphrase.take().map(Zeroizing::new);
        let selected = if let Some(token) = &request.file_token {
            let files = self.0.files.lock();
            Some(
                files
                    .get(token)
                    .filter(|(_, created)| created.elapsed() < Duration::from_secs(300))
                    .map(|(path, _)| path.clone())
                    .ok_or_else(|| {
                        AppErrorDto::new("ssh.selection_expired", "所选文件已过期，请重新选择")
                    })?,
            )
        } else {
            None
        };
        let repository = self.0.repository.clone();
        let token = request.file_token.clone();
        let result = self
            .blocking(move || {
                let imported = if let Some(path) = selected {
                    let path = validate_key_path(path)?;
                    let mut raw = Zeroizing::new(String::new());
                    std::fs::File::open(&path)
                        .and_then(|file| file.take(256 * 1024 + 1).read_to_string(&mut raw))
                        .map_err(|_| AppErrorDto::new("ssh.key_read_failed", "无法读取私钥文件"))?;
                    let key =
                        ssh::decode_private_key(&raw, passphrase.as_deref().map(String::as_str))?;
                    let plaintext = key
                        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
                        .map_err(|_| AppErrorDto::new("ssh.key_invalid", "无法保存此私钥格式"))?;
                    let id = request
                        .id
                        .clone()
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                    if request.id.is_some()
                        && !repository
                            .list()?
                            .private_keys
                            .iter()
                            .any(|key| key.id == id)
                    {
                        return Err(AppErrorDto::new(
                            "ssh.key_not_found",
                            "正在编辑的私钥已不存在",
                        ));
                    }
                    Some((
                        SshPrivateKey {
                            id,
                            name: request.name.trim().to_owned(),
                            file_name: path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                            algorithm: key.algorithm().to_string(),
                            fingerprint: key
                                .public_key()
                                .fingerprint(russh::keys::HashAlg::Sha256)
                                .to_string(),
                            updated_at: chrono::Utc::now().to_rfc3339(),
                        },
                        Zeroizing::new(plaintext.as_bytes().to_vec()),
                    ))
                } else {
                    None
                };
                repository.mutate_key(request, imported)
            })
            .await;
        if result.is_ok()
            && let Some(token) = token
        {
            self.discard_file(&token);
        }
        result
    }
}

fn validate_key_path(path: PathBuf) -> AppResult<PathBuf> {
    let invalid = || {
        AppErrorDto::new(
            "ssh.key_path_invalid",
            "请选择本地普通私钥文件，不能使用网络路径、符号链接或重解析点",
        )
    };
    if !path.is_absolute() || path.to_string_lossy().starts_with("\\\\") {
        return Err(invalid());
    }
    let canonical = dunce::canonicalize(&path).map_err(|_| invalid())?;
    // Check every component, and check again on import after the picker returns.
    for parent in path.ancestors() {
        let meta = std::fs::symlink_metadata(parent).map_err(|_| invalid())?;
        if meta.file_type().is_symlink() {
            return Err(invalid());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(invalid());
            }
        }
    }
    let meta = std::fs::metadata(&canonical).map_err(|_| invalid())?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return Err(AppErrorDto::new(
            "ssh.key_size_invalid",
            "私钥必须是小于 256 KiB 的普通文件",
        ));
    }
    Ok(canonical)
}

fn local_test_command(
    kind: crate::contracts::ShellKind,
    cwd: Option<String>,
) -> AppResult<tokio::process::Command> {
    use crate::contracts::ShellKind;
    let executable = profiles::executable_for(kind).ok_or_else(|| {
        AppErrorDto::new(
            "terminal.profile_unavailable",
            "所选 Shell 尚未安装或不可用",
        )
    })?;
    let mut command = tokio::process::Command::new(executable);
    command.env_remove("BASH_ENV").env_remove("ENV");
    if kind == ShellKind::WslDefault {
        let path = cwd
            .as_deref()
            .map(profiles::path_for_wsl_argument)
            .transpose()?
            .unwrap_or_else(|| "~".into());
        command.args(["--cd", &path, "--exec", "/bin/true"]);
    } else {
        if let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) {
            command.current_dir(profiles::validate_terminal_directory(
                std::path::Path::new(&cwd),
            )?);
        }
        match kind {
            ShellKind::Cmd => {
                command.args(["/D", "/C", "exit 0"]);
            }
            ShellKind::Bash => {
                command.args(["--noprofile", "--norc", "-c", "exit 0"]);
            }
            ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => {
                command.args([
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "exit 0",
                ]);
            }
            ShellKind::WslDefault => {}
        }
    }
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    Ok(command)
}

async fn test_local(
    mut command: tokio::process::Command,
    token: CancellationToken,
) -> AppResult<ConnectionTestResult> {
    if token.is_cancelled() {
        return Err(ssh::cancelled());
    }
    let started = Instant::now();
    let mut child = command.spawn().map_err(|_| {
        AppErrorDto::new(
            "terminal.test_start_failed",
            "Shell 启动失败，请检查安装与工作路径",
        )
    })?;
    let result = tokio::select! { biased; _ = token.cancelled() => Err(ssh::cancelled()), value = tokio::time::timeout(ssh::TEST_TIMEOUT, child.wait()) => value.map_err(|_| ssh::timed_out()).and_then(|value| value.map_err(|_| AppErrorDto::new("terminal.test_failed", "Shell 测试失败"))) };
    if result.is_err() {
        let _ = child.start_kill();
        tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .map_err(|_| AppErrorDto::new("terminal.test_cleanup_failed", "测试进程尚未退出"))?
            .map_err(|_| AppErrorDto::new("terminal.test_cleanup_failed", "无法回收测试进程"))?;
    }
    if !result?.success() {
        return Err(AppErrorDto::new(
            "terminal.test_failed",
            "Shell 返回失败，请检查工作目录和 WSL 默认发行版",
        ));
    }
    Ok(ConnectionTestResult::Connected {
        elapsed_ms: started.elapsed().as_millis().min(u32::MAX as u128) as u32,
        fingerprint: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::terminal_assets::{
        MutateTerminalAssetRequest, SshAuthentication, TerminalAssetInput, TerminalAssetMutation,
    };
    use russh::keys::{
        PrivateKey,
        ssh_key::{LineEnding, private::Ed25519Keypair},
    };
    fn key() -> PrivateKey {
        Ed25519Keypair::from_seed(&[17; 32]).into()
    }
    fn setup() -> (
        tempfile::TempDir,
        TerminalAssetRepository,
        TerminalConnectionService,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let repository = TerminalAssetRepository::with_test_protection(directory.path());
        let service = TerminalConnectionService::new(
            repository.clone(),
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
        );
        (directory, repository, service)
    }
    fn mutation(revision: u32, name: &str, token: Option<String>) -> PrivateKeyMutation {
        PrivateKeyMutation {
            expected_revision: revision,
            operation: "save".into(),
            id: None,
            name: name.into(),
            file_token: token,
            passphrase: None,
        }
    }
    fn input(authentication: SshAuthentication) -> TerminalAssetInput {
        TerminalAssetInput {
            parent_id: None,
            name: "test asset".into(),
            notes: String::new(),
            expires_at: None,
            target: TerminalAssetTarget::Ssh {
                host: "127.0.0.1".into(),
                port: 22,
                username: "tester".into(),
                authentication,
                host_key_fingerprint: None,
            },
        }
    }
    #[tokio::test]
    async fn ssh_keys_import_rename_replace_delete_and_preserve_original_file() {
        let (directory, repository, service) = setup();
        let source = directory.path().join("id_ed25519");
        std::fs::write(
            &source,
            key().to_openssh(LineEnding::LF).unwrap().as_bytes(),
        )
        .unwrap();
        let selected = service.approve_file(source.clone()).unwrap();
        let library = service
            .mutate_key(mutation(0, "开发私钥", Some(selected.token.clone())))
            .await
            .unwrap();
        assert_eq!(library.private_keys[0].algorithm, "ssh-ed25519");
        assert!(!service.0.files.lock().contains_key(&selected.token));
        let id = library.private_keys[0].id.clone();
        assert!(matches!(
            repository
                .authentication(&SshAuthentication::PrivateKey { key_id: id.clone() }, None)
                .unwrap(),
            super::super::PreparedAuthentication::PrivateKey(_)
        ));
        let mut rename = mutation(1, "已重命名", None);
        rename.id = Some(id.clone());
        let library = service.mutate_key(rename).await.unwrap();
        assert_eq!(library.private_keys[0].name, "已重命名");
        let selected = service.approve_file(source.clone()).unwrap();
        let mut replace = mutation(2, "已替换", Some(selected.token));
        replace.id = Some(id.clone());
        let library = service.mutate_key(replace).await.unwrap();
        assert_eq!(library.private_keys.len(), 1);
        let mut delete = mutation(library.revision, "", None);
        delete.id = Some(id);
        delete.operation = "delete".into();
        assert!(
            service
                .mutate_key(delete)
                .await
                .unwrap()
                .private_keys
                .is_empty()
        );
        assert!(source.exists());
    }
    #[tokio::test]
    async fn ssh_keys_reject_invalid_unapproved_expired_and_referenced_files() {
        let (directory, repository, service) = setup();
        assert_eq!(
            service
                .mutate_key(mutation(0, "invalid", Some("arbitrary-path".into())))
                .await
                .err()
                .unwrap()
                .code,
            "ssh.selection_expired"
        );
        let source = directory.path().join("id_ed25519");
        std::fs::write(&source, b"not a private key").unwrap();
        let selected = service.approve_file(source.clone()).unwrap();
        assert_eq!(
            service
                .mutate_key(mutation(0, "invalid", Some(selected.token.clone())))
                .await
                .err()
                .unwrap()
                .code,
            "ssh.key_invalid"
        );
        assert_eq!(repository.list().unwrap().revision, 0);
        service.0.files.lock().get_mut(&selected.token).unwrap().1 =
            Instant::now() - Duration::from_secs(301);
        assert_eq!(
            service
                .mutate_key(mutation(0, "expired", Some(selected.token)))
                .await
                .err()
                .unwrap()
                .code,
            "ssh.selection_expired"
        );
        std::fs::write(
            &source,
            key().to_openssh(LineEnding::LF).unwrap().as_bytes(),
        )
        .unwrap();
        let selected = service.approve_file(source).unwrap();
        let library = service
            .mutate_key(mutation(0, "valid", Some(selected.token)))
            .await
            .unwrap();
        let id = library.private_keys[0].id.clone();
        let library = repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: library.revision,
                mutation: TerminalAssetMutation::Create {
                    input: input(SshAuthentication::PrivateKey { key_id: id.clone() }),
                },
                password: None,
            })
            .unwrap();
        let mut delete = mutation(library.revision, "", None);
        delete.id = Some(id);
        delete.operation = "delete".into();
        assert_eq!(
            service.mutate_key(delete).await.err().unwrap().code,
            "ssh.key_in_use"
        );
    }
    #[test]
    fn ssh_passwords_are_protected_atomically_and_never_returned_in_library() {
        let (directory, repository, _) = setup();
        let library = repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: 0,
                mutation: TerminalAssetMutation::Create {
                    input: input(SshAuthentication::Password {
                        credential_id: None,
                    }),
                },
                password: Some("isolated-secret".into()),
            })
            .unwrap();
        let serialized = serde_json::to_string(&library).unwrap();
        assert!(!serialized.contains("isolated-secret"));
        let stored =
            std::fs::read_to_string(directory.path().join("terminal-assets/assets-1.json"))
                .unwrap();
        assert!(!stored.contains("isolated-secret"));
        let TerminalAssetTarget::Ssh { authentication, .. } = &library.assets[0].input.target
        else {
            unreachable!()
        };
        let prepared = repository.authentication(authentication, None).unwrap();
        let super::super::PreparedAuthentication::Password(password) = prepared else {
            unreachable!()
        };
        assert_eq!(password.as_str(), "isolated-secret");
        let mut invalid = library.assets[0].input.clone();
        invalid.name = "".into();
        assert!(
            repository
                .mutate(MutateTerminalAssetRequest {
                    expected_revision: 1,
                    mutation: TerminalAssetMutation::Update {
                        id: library.assets[0].id.clone(),
                        input: invalid
                    },
                    password: Some("replacement-secret".into())
                })
                .is_err()
        );
        let super::super::PreparedAuthentication::Password(password) =
            repository.authentication(authentication, None).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(password.as_str(), "isolated-secret");
    }
    #[tokio::test]
    async fn ssh_connection_owner_and_parallel_limits_are_enforced() {
        let (_, _, service) = setup();
        let request = || TestTerminalConnectionRequest {
            owner_id: uuid::Uuid::new_v4().to_string(),
            input: input(SshAuthentication::None),
            password: None,
        };
        let _slots = service.0.slots.clone().acquire_many_owned(2).await.unwrap();
        assert_eq!(
            service.test(request()).await.err().unwrap().code,
            "connection.busy"
        );
        drop(_slots);
        let value = request();
        service
            .0
            .active
            .lock()
            .insert(value.owner_id.clone(), CancellationToken::new());
        assert_eq!(
            service.test(value).await.err().unwrap().code,
            "connection.busy"
        );
        service.0.active.lock().clear();
        service.shutdown();
        service.wait_for_shutdown().await;
        assert!(service.test(request()).await.is_err());
    }
    #[cfg(unix)]
    #[test]
    fn ssh_key_picker_denies_symlinks_and_bounds_pending_selections() {
        let (directory, _, service) = setup();
        let source = directory.path().join("private");
        std::fs::write(&source, b"test").unwrap();
        let link = directory.path().join("link");
        std::os::unix::fs::symlink(&source, &link).unwrap();
        assert!(service.approve_file(link).is_err());
        for _ in 0..8 {
            service.approve_file(source.clone()).unwrap();
        }
        assert_eq!(
            service.approve_file(source).err().unwrap().code,
            "ssh.selection_limit"
        );
    }
}
