mod entry_transfers;
mod remote_projects;
mod transfers;
pub use entry_transfers::*;
pub use remote_projects::*;
pub use transfers::TerminalTransferSnapshot;

use super::{
    ConnectionTestResult, PrivateKeyMutation, ProbeTerminalAssetLatenciesRequest,
    SelectedPrivateKeyFile, TerminalAssetLatency, TestTerminalConnectionRequest,
};
use crate::{
    contracts::{
        AcknowledgeTerminalOutputRequest, DirectoryListing, DirectoryLocation, DirectoryScope,
        EmptyResponse, FileProviderKind, ListSshProcessesRequest, RemoteArchiveRequest,
        RemoteCreateEntryRequest, RemoteEntryOperationRequest, RemoteFileOperationResult,
        RemoteReadTextFileRequest, RemoteRenameEntryRequest, RemoteSaveTextFileRequest,
        RemoteTransferEntryRequest, RemoteUploadRequest, ResizeTerminalSessionRequest,
        SaveTextFileResponse, ShellCapabilities, SshProcessInfo, SshProcessSortBy,
        SshSessionMetrics, StartTerminalSessionRequest, StartTerminalSessionResponse,
        StopSshProcessRequest, TerminalRendererTraits, TerminalSessionRequest, TerminalStreamEvent,
        TerminalStreamPayload, TextFileContent, WriteTerminalInputRequest,
    },
    error::{AppErrorDto, AppResult},
    infrastructure::{ssh, terminal_asset_repository::TerminalAssetRepository},
    modules::{
        terminal::{
            IntegrationParser, ParsedTerminalItem, RemoteCommandCapture,
            output_flow::{OutputFlowControl, validate_acknowledgement},
            profiles,
        },
        terminal_assets::{
            SshPrivateKey, TerminalAssetLibrary, TerminalAssetTarget, validate_input,
        },
    },
    tasks::{TaskRegistry, TaskState},
};
use parking_lot::{Mutex, RwLock};
use std::{
    collections::HashMap,
    future::Future,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::ipc::Channel;
use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore, TryAcquireError, mpsc},
    task::JoinSet,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use zeroize::Zeroizing;

const MAX_CONCURRENT_ASSET_LATENCY_PROBES: usize = 4;
const ASSET_LATENCY_PROBE_TIMEOUT: Duration = Duration::from_millis(1_500);
const REMOTE_FILE_OPERATION_TIMEOUT: Duration = Duration::from_secs(8);
const REMOTE_TRANSFER_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const REMOTE_ARCHIVE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_CONCURRENT_REMOTE_FILE_OPERATIONS: usize = 2;
const MAX_CONCURRENT_REMOTE_COMMANDS: usize = 2;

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
    latency_active: Mutex<HashMap<String, CancellationToken>>,
    latency_slots: Arc<Semaphore>,
    remote_file_slots: Arc<Semaphore>,
    remote_command_slots: Arc<Semaphore>,
    remote_project_tasks: TaskTracker,
    transfer_tasks: TaskTracker,
    remote_project_jobs: remote_projects::RemoteProjectJobs,
    sessions: Mutex<HashMap<String, Arc<SshTerminalSession>>>,
    terminal_slots: Arc<Semaphore>,
    stopped: CancellationToken,
    released: Notify,
    files: Mutex<HashMap<String, (PathBuf, Instant)>>,
    #[cfg(feature = "desktop")]
    dialog_app: Mutex<Option<tauri::AppHandle>>,
}
struct SshTerminalSession {
    id: String,
    pane_id: String,
    asset_id: String,
    host_key_fingerprint: String,
    verified_host_key: Option<String>,
    task_id: String,
    cancellation: CancellationToken,
    commands: mpsc::Sender<SshTerminalCommand>,
    channel: Channel<TerminalStreamEvent>,
    sequence: AtomicU32,
    channel_connected: AtomicBool,
    output_flow: OutputFlowControl,
    ssh_session: ssh::SharedSshSession,
    username: String,
    host: String,
    port: u16,
    remote_files: tokio::sync::Mutex<Option<ssh::SharedSshRemoteFiles>>,
    transfer: Mutex<Option<Arc<transfers::Transfer>>>,
    entry_transfer: Mutex<Option<Arc<entry_transfers::EntryTransfer>>>,
    cwd: RwLock<Option<String>>,
    cwd_synchronized: AtomicBool,
    finished: AtomicBool,
    finished_notify: Notify,
    _session_slot: OwnedSemaphorePermit,
}
enum SshTerminalCommand {
    Transfer(ssh::modem::Job),
    Input(String),
    Write(Vec<u8>),
    Resize { columns: u16, rows: u16 },
}
#[derive(Default)]
struct SshOutputDecoder {
    pending: Vec<u8>,
}
struct TestGuard {
    service: TerminalConnectionService,
    owner: String,
    task_id: String,
}
struct LatencyProbeGuard {
    service: TerminalConnectionService,
    owner: String,
    task_id: String,
}
struct AssetLatencyTarget {
    index: usize,
    asset_id: String,
    host: String,
    port: u16,
}
impl Drop for TestGuard {
    fn drop(&mut self) {
        self.service.0.active.lock().remove(&self.owner);
        self.service.0.tasks.remove(&self.task_id);
        self.service.0.released.notify_one();
    }
}
impl Drop for LatencyProbeGuard {
    fn drop(&mut self) {
        self.service.0.latency_active.lock().remove(&self.owner);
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
        Self::with_session_slots(repository, blocking, tasks, Arc::new(Semaphore::new(8)))
    }

    pub fn with_session_slots(
        repository: TerminalAssetRepository,
        blocking: Arc<Semaphore>,
        tasks: TaskRegistry,
        terminal_slots: Arc<Semaphore>,
    ) -> Self {
        Self(Arc::new(Inner {
            repository,
            blocking,
            tasks,
            slots: Arc::new(Semaphore::new(2)),
            #[cfg(feature = "desktop")]
            picker: Arc::new(Semaphore::new(1)),
            active: Mutex::new(HashMap::new()),
            latency_active: Mutex::new(HashMap::new()),
            latency_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_ASSET_LATENCY_PROBES)),
            remote_file_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_REMOTE_FILE_OPERATIONS)),
            remote_command_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_REMOTE_COMMANDS)),
            remote_project_tasks: TaskTracker::new(),
            transfer_tasks: TaskTracker::new(),
            remote_project_jobs: remote_projects::RemoteProjectJobs::default(),
            sessions: Mutex::new(HashMap::new()),
            terminal_slots,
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
    pub fn cancel_latency_probe(&self, owner: &str) {
        if let Some(token) = self.0.latency_active.lock().get(owner) {
            token.cancel();
        }
    }
    pub fn shutdown(&self) {
        self.0.stopped.cancel();
        self.0.slots.close();
        self.0.latency_slots.close();
        self.0.remote_file_slots.close();
        self.0.remote_command_slots.close();
        self.0.remote_project_tasks.close();
        self.0.transfer_tasks.close();
        self.0.terminal_slots.close();
        for token in self.0.active.lock().values() {
            token.cancel();
        }
        for token in self.0.latency_active.lock().values() {
            token.cancel();
        }
        for session in self.0.sessions.lock().values() {
            session.output_flow.cancel();
        }
        self.0.files.lock().clear();
    }
    pub async fn wait_for_shutdown(&self) {
        self.0.remote_project_tasks.wait().await;
        self.0.transfer_tasks.wait().await;
        loop {
            let notified = self.0.released.notified();
            if self.0.active.lock().is_empty() && self.0.latency_active.lock().is_empty() {
                break;
            }
            notified.await;
        }
    }

    pub fn owns_terminal_session(&self, session_id: &str) -> bool {
        self.0.sessions.lock().contains_key(session_id)
    }

    fn remote_session(&self, session_id: &str) -> AppResult<Arc<SshTerminalSession>> {
        self.0
            .sessions
            .lock()
            .get(session_id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("terminal.not_found", "SSH 终端会话不存在"))
    }

    pub async fn ssh_session_metrics(&self, session_id: &str) -> AppResult<SshSessionMetrics> {
        let session = self.remote_session(session_id)?;
        let cancellation = session.cancellation.clone();
        if cancellation.is_cancelled() {
            return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
        }
        let parsed = match self.0.remote_command_slots.clone().try_acquire_owned() {
            Ok(_permit) => {
                match ssh::collect_remote_system_metrics(&session.ssh_session, &cancellation).await
                {
                    Ok(metrics) => metrics,
                    Err(error) if error.code == "terminal.closed" => return Err(error),
                    Err(error) => {
                        tracing::debug!(
                            code = %error.code,
                            session_id = %session.id,
                            "SSH system metrics are unavailable"
                        );
                        ssh::RemoteSystemMetrics::default()
                    }
                }
            }
            Err(TryAcquireError::NoPermits) => ssh::RemoteSystemMetrics::default(),
            Err(TryAcquireError::Closed) => {
                return Err(AppErrorDto::new("terminal.shutting_down", "应用正在退出"));
            }
        };
        let metrics_available = parsed.uptime_seconds.is_some()
            || parsed.system_version.is_some()
            || parsed.cpu_cores.is_some()
            || parsed.cpu_usage_percent.is_some()
            || parsed.memory.is_some()
            || parsed.disk.is_some();
        Ok(SshSessionMetrics {
            username: session.username.clone(),
            host: session.host.clone(),
            port: session.port,
            metrics_available,
            uptime_seconds: parsed.uptime_seconds,
            system_version: parsed.system_version,
            cpu_cores: parsed.cpu_cores,
            cpu_usage_percent: parsed.cpu_usage_percent,
            memory_used_bytes: parsed.memory.map(|value| value.0),
            memory_total_bytes: parsed.memory.map(|value| value.1),
            disk_used_bytes: parsed.disk.map(|value| value.0),
            disk_total_bytes: parsed.disk.map(|value| value.1),
        })
    }

    async fn remote_command_context(
        &self,
        session_id: &str,
    ) -> AppResult<(Arc<SshTerminalSession>, OwnedSemaphorePermit)> {
        let session = self.remote_session(session_id)?;
        let cancellation = session.cancellation.clone();
        let permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
            }
            permit = self.0.remote_command_slots.clone().acquire_owned() => {
                permit.map_err(|_| AppErrorDto::new("terminal.shutting_down", "应用正在退出"))?
            }
        };
        Ok((session, permit))
    }

    pub async fn list_ssh_processes(
        &self,
        request: ListSshProcessesRequest,
    ) -> AppResult<Vec<SshProcessInfo>> {
        if !(1..=50).contains(&request.limit) {
            return Err(AppErrorDto::new(
                "ssh.process_limit_invalid",
                "进程显示数量必须在 1 到 50 之间",
            ));
        }
        let (session, _permit) = self.remote_command_context(&request.session_id).await?;
        let cancellation = session.cancellation.clone();
        let mut processes = ssh::collect_remote_processes(&session.ssh_session, &cancellation)
            .await?
            .into_iter()
            .map(|process| SshProcessInfo {
                pid: process.pid,
                name: process.name,
                cpu_usage_percent: process.cpu_usage_percent,
                memory_bytes: process.memory_bytes,
            })
            .collect::<Vec<_>>();
        processes.sort_by(|left, right| {
            let ordering = match request.sort_by {
                SshProcessSortBy::Cpu => match (left.cpu_usage_percent, right.cpu_usage_percent) {
                    (Some(left_cpu), Some(right_cpu)) => {
                        let ordering = left_cpu.total_cmp(&right_cpu);
                        if request.descending {
                            ordering.reverse()
                        } else {
                            ordering
                        }
                    }
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                },
                SshProcessSortBy::Memory => {
                    let ordering = left.memory_bytes.cmp(&right.memory_bytes);
                    if request.descending {
                        ordering.reverse()
                    } else {
                        ordering
                    }
                }
            };
            ordering.then_with(|| left.pid.cmp(&right.pid))
        });
        processes.truncate(usize::from(request.limit));
        Ok(processes)
    }

    pub async fn stop_ssh_process(&self, request: StopSshProcessRequest) -> AppResult<()> {
        if request.pid <= 1 {
            return Err(AppErrorDto::new(
                "ssh.process_pid_invalid",
                "不允许终止系统初始进程",
            ));
        }
        let (session, _permit) = self.remote_command_context(&request.session_id).await?;
        let cancellation = session.cancellation.clone();
        ssh::terminate_remote_process(
            &session.ssh_session,
            request.pid,
            &request.expected_name,
            &cancellation,
        )
        .await
    }

    async fn remote_file_context(
        &self,
        session_id: &str,
    ) -> AppResult<(
        Arc<SshTerminalSession>,
        ssh::SharedSshRemoteFiles,
        OwnedSemaphorePermit,
    )> {
        let session = self.remote_session(session_id)?;
        let cancellation = session.cancellation.clone();
        let permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
            }
            permit = self.0.remote_file_slots.clone().acquire_owned() => {
                permit.map_err(|_| AppErrorDto::new("terminal.shutting_down", "应用正在退出"))?
            }
        };
        let acquire = async {
            let mut slot = session.remote_files.lock().await;
            if let Some(files) = slot.as_ref() {
                return Ok::<_, AppErrorDto>(Arc::clone(files));
            }
            let client = ssh::SshRemoteFiles::connect(&session.ssh_session).await?;
            let files = Arc::new(tokio::sync::Mutex::new(client));
            *slot = Some(Arc::clone(&files));
            Ok(files)
        };
        let remote_files = tokio::select! {
            _ = cancellation.cancelled() => return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭")),
            result = tokio::time::timeout(REMOTE_FILE_OPERATION_TIMEOUT, acquire) =>
                result.map_err(|_| AppErrorDto::new("ssh.sftp_timeout", "初始化远程文件通道超时"))??,
        };
        Ok((session, remote_files, permit))
    }

    pub async fn open_remote_directory_scope(&self, session_id: &str) -> AppResult<DirectoryScope> {
        let started = Instant::now();
        let (session, remote_files, _permit) = self.remote_file_context(session_id).await?;
        let context_ms = elapsed_millis(started);
        let synchronized = session.cwd_synchronized.load(Ordering::Acquire);
        let current = session.cwd.read().clone();
        let cancellation = session.cancellation.clone();
        let operation = async {
            let mut remote_files = remote_files.lock().await;
            let first = remote_files
                .canonical_directory(current.as_deref().unwrap_or("."))
                .await;
            if matches!(&first, Err(error) if error.code == "ssh.sftp_failed") {
                *remote_files = ssh::SshRemoteFiles::connect(&session.ssh_session).await?;
                remote_files
                    .canonical_directory(current.as_deref().unwrap_or("."))
                    .await
            } else {
                first
            }
        };
        let operation_started = Instant::now();
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"))
            }
            result = tokio::time::timeout(REMOTE_FILE_OPERATION_TIMEOUT, operation) => {
                match result {
                    Ok(result) => result,
                    Err(_) => Err(AppErrorDto::new("ssh.sftp_timeout", "读取远程目录超时")),
                }
            }
        };
        tracing::info!(
            target: "file_browser::performance",
            operation = "open_remote_scope",
            context_ms,
            sftp_ms = elapsed_millis(operation_started),
            total_ms = elapsed_millis(started),
            success = result.is_ok(),
            error_code = result.as_ref().err().map(|error| error.code.as_str()).unwrap_or(""),
            "remote directory scope completed"
        );
        let display_path = result?;
        Ok(DirectoryScope {
            id: session.id.clone(),
            root_ref: "/".to_string(),
            initial_ref: display_path.clone(),
            display_path,
            provider_kind: FileProviderKind::Ssh,
            synchronized,
        })
    }

    pub async fn list_remote_directory(
        &self,
        session_id: &str,
        path: &str,
        accelerated: bool,
    ) -> AppResult<DirectoryListing> {
        let started = Instant::now();
        let (session, remote_files, _permit) = self.remote_file_context(session_id).await?;
        let context_ms = elapsed_millis(started);
        let cancellation = session.cancellation.clone();
        let path = path.to_string();
        let operation = async {
            let mut remote_files = remote_files.lock().await;
            if accelerated {
                return remote_files
                    .list_accelerated(&session.ssh_session, &path)
                    .await;
            }
            remote_files.stop_reader().await;
            let first = remote_files.list_directory(&path).await;
            if matches!(&first, Err(error) if error.code == "ssh.sftp_failed") {
                *remote_files = ssh::SshRemoteFiles::connect(&session.ssh_session).await?;
                remote_files.list_directory(&path).await
            } else {
                first
            }
        };
        let operation_started = Instant::now();
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"))
            }
            result = tokio::time::timeout(REMOTE_FILE_OPERATION_TIMEOUT, operation) => {
                result.map_err(|_| AppErrorDto::new("ssh.sftp_timeout", "读取远程目录超时"))?
            }
        };
        tracing::info!(
            target: "file_browser::performance",
            operation = "list_remote_directory",
            accelerated,
            entries = result.as_ref().map(|listing| listing.entries.len()).unwrap_or(0),
            context_ms,
            sftp_ms = elapsed_millis(operation_started),
            total_ms = elapsed_millis(started),
            success = result.is_ok(),
            error_code = result.as_ref().err().map(|error| error.code.as_str()).unwrap_or(""),
            "remote directory listing completed"
        );
        result
    }

    pub async fn resolve_remote_directory(
        &self,
        session_id: &str,
        current: &str,
        requested: &str,
    ) -> AppResult<DirectoryLocation> {
        let (session, remote_files, _permit) = self.remote_file_context(session_id).await?;
        let cancellation = session.cancellation.clone();
        let current = current.to_string();
        let requested = requested.to_string();
        let operation = async {
            let mut remote_files = remote_files.lock().await;
            let first = remote_files.resolve_directory(&current, &requested).await;
            if matches!(&first, Err(error) if error.code == "ssh.sftp_failed") {
                *remote_files = ssh::SshRemoteFiles::connect(&session.ssh_session).await?;
                remote_files.resolve_directory(&current, &requested).await
            } else {
                first
            }
        };
        let display_path = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                return Err(AppErrorDto::new("terminal.closed", "SSH 终端会话已关闭"));
            }
            result = tokio::time::timeout(REMOTE_FILE_OPERATION_TIMEOUT, operation) => {
                result
                    .map_err(|_| AppErrorDto::new("ssh.sftp_timeout", "解析远程目录超时"))??
            }
        };
        Ok(DirectoryLocation {
            directory_ref: display_path.clone(),
            display_path,
        })
    }

    pub async fn change_remote_directory(
        &self,
        session_id: &str,
        path: &str,
    ) -> AppResult<EmptyResponse> {
        let location = self
            .resolve_remote_directory(session_id, path, path)
            .await?;
        let input = ssh::bash_change_directory_input(&location.display_path)?;
        self.send_terminal_command(session_id, SshTerminalCommand::Write(input))?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn download_remote_entry(
        &self,
        request: RemoteEntryOperationRequest,
        scp: bool,
    ) -> AppResult<Option<RemoteFileOperationResult>> {
        let session = self.remote_session(&request.session_id)?;
        let Some(local_parent) = self.pick_local_folder("选择下载保存位置").await? else {
            return Ok(None);
        };
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        let ssh_session = Arc::clone(&session.ssh_session);
        let entry_path = request.entry_path;
        let expected_directory = request.is_directory;
        let result = self
            .run_remote_task(
                &session,
                if scp { "scp-download" } else { "sftp-download" },
                REMOTE_TRANSFER_TIMEOUT,
                move |cancellation| async move {
                    let _permit = permit;
                    if scp {
                        {
                            let mut files = remote_files.lock().await;
                            files
                                .validate_download_tree(
                                    &entry_path,
                                    expected_directory,
                                    &cancellation,
                                )
                                .await?;
                        }
                        let output = ssh::scp_download_entry(
                            &ssh_session,
                            &entry_path,
                            expected_directory,
                            &local_parent,
                            &cancellation,
                        )
                        .await?;
                        Ok(RemoteFileOperationResult {
                            changed_entries: 1,
                            output_path: Some(output.to_string_lossy().into_owned()),
                        })
                    } else {
                        let (changed_entries, output) = remote_files
                            .lock()
                            .await
                            .download_entry(
                                &entry_path,
                                expected_directory,
                                &local_parent,
                                &cancellation,
                            )
                            .await?;
                        Ok(RemoteFileOperationResult {
                            changed_entries,
                            output_path: Some(output.to_string_lossy().into_owned()),
                        })
                    }
                },
            )
            .await?;
        Ok(Some(result))
    }

    pub async fn upload_remote_entries(
        &self,
        request: RemoteUploadRequest,
        directory: bool,
        scp: bool,
    ) -> AppResult<Option<RemoteFileOperationResult>> {
        let session = self.remote_session(&request.session_id)?;
        let local_paths = if directory {
            self.pick_local_folder("选择要上传的文件夹")
                .await?
                .into_iter()
                .collect::<Vec<_>>()
        } else if scp {
            self.pick_local_file("选择要通过 SCP 上传的文件")
                .await?
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            self.pick_local_files("选择要上传的文件").await?
        };
        if local_paths.is_empty() {
            return Ok(None);
        }
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        let ssh_session = Arc::clone(&session.ssh_session);
        let target_directory = request.target_directory;
        let result = self
            .run_remote_task(
                &session,
                if scp { "scp-upload" } else { "sftp-upload" },
                REMOTE_TRANSFER_TIMEOUT,
                move |cancellation| async move {
                    let _permit = permit;
                    if scp {
                        let local_path = local_paths.first().ok_or_else(|| {
                            AppErrorDto::new("ssh.local_path_invalid", "未选择上传文件")
                        })?;
                        let name = selected_file_name(local_path)?;
                        let remote_path = {
                            let mut files = remote_files.lock().await;
                            let directory = files.canonical_directory(&target_directory).await?;
                            files.available_remote_path(&directory, name).await?
                        };
                        ssh::scp_upload_file(&ssh_session, local_path, &remote_path, &cancellation)
                            .await?;
                        Ok(RemoteFileOperationResult {
                            changed_entries: 1,
                            output_path: Some(remote_path),
                        })
                    } else {
                        let changed_entries = remote_files
                            .lock()
                            .await
                            .upload_paths(&target_directory, &local_paths, &cancellation)
                            .await?;
                        Ok(RemoteFileOperationResult {
                            changed_entries,
                            output_path: Some(target_directory),
                        })
                    }
                },
            )
            .await?;
        Ok(Some(result))
    }

    pub async fn archive_remote_entry(
        &self,
        request: RemoteArchiveRequest,
        extract: bool,
    ) -> AppResult<RemoteFileOperationResult> {
        let session = self.remote_session(&request.session_id)?;
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        let ssh_session = Arc::clone(&session.ssh_session);
        let result = self
            .run_remote_task(
                &session,
                if extract {
                    "remote-extract"
                } else {
                    "remote-compress"
                },
                REMOTE_ARCHIVE_TIMEOUT,
                move |cancellation| async move {
                    let _permit = permit;
                    let (command, output_path) = {
                        let mut files = remote_files.lock().await;
                        if extract {
                            files
                                .prepare_extract_command(&request.entry_path, request.is_directory)
                                .await?
                        } else {
                            files
                                .prepare_compress_command(&request.entry_path, request.is_directory)
                                .await?
                        }
                    };
                    ssh::execute_remote_command(&ssh_session, &command, &cancellation).await?;
                    Ok(RemoteFileOperationResult {
                        changed_entries: 1,
                        output_path: Some(output_path),
                    })
                },
            )
            .await?;
        Ok(result)
    }

    pub async fn create_remote_entry(
        &self,
        request: RemoteCreateEntryRequest,
    ) -> AppResult<RemoteFileOperationResult> {
        let session = self.remote_session(&request.session_id)?;
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        self.run_remote_task(
            &session,
            "remote-create-entry",
            REMOTE_FILE_OPERATION_TIMEOUT,
            move |_cancellation| async move {
                let _permit = permit;
                let output_path = remote_files
                    .lock()
                    .await
                    .create_entry(
                        &request.target_directory,
                        &request.name,
                        request.is_directory,
                    )
                    .await?;
                Ok(RemoteFileOperationResult {
                    changed_entries: 1,
                    output_path: Some(output_path),
                })
            },
        )
        .await
    }

    pub async fn rename_remote_entry(
        &self,
        request: RemoteRenameEntryRequest,
    ) -> AppResult<RemoteFileOperationResult> {
        let session = self.remote_session(&request.session_id)?;
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        self.run_remote_task(
            &session,
            "remote-rename-entry",
            REMOTE_FILE_OPERATION_TIMEOUT,
            move |_cancellation| async move {
                let _permit = permit;
                let output_path = remote_files
                    .lock()
                    .await
                    .rename_entry(&request.entry_path, &request.new_name)
                    .await?;
                Ok(RemoteFileOperationResult {
                    changed_entries: 1,
                    output_path: Some(output_path),
                })
            },
        )
        .await
    }

    pub async fn delete_remote_entry(
        &self,
        request: RemoteEntryOperationRequest,
    ) -> AppResult<RemoteFileOperationResult> {
        let session = self.remote_session(&request.session_id)?;
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        self.run_remote_task(
            &session,
            "remote-delete-entry",
            REMOTE_TRANSFER_TIMEOUT,
            move |cancellation| async move {
                let _permit = permit;
                let changed_entries = remote_files
                    .lock()
                    .await
                    .delete_entry(&request.entry_path, request.is_directory, &cancellation)
                    .await?;
                Ok(RemoteFileOperationResult {
                    changed_entries,
                    output_path: None,
                })
            },
        )
        .await
    }

    pub async fn transfer_remote_entry(
        &self,
        request: RemoteTransferEntryRequest,
        move_entry: bool,
    ) -> AppResult<RemoteFileOperationResult> {
        let session = self.remote_session(&request.session_id)?;
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        self.run_remote_task(
            &session,
            if move_entry {
                "remote-move-entry"
            } else {
                "remote-copy-entry"
            },
            REMOTE_TRANSFER_TIMEOUT,
            move |cancellation| async move {
                let _permit = permit;
                let (changed_entries, output_path) = remote_files
                    .lock()
                    .await
                    .transfer_entry(
                        &request.entry_path,
                        request.is_directory,
                        &request.target_directory,
                        move_entry,
                        &cancellation,
                    )
                    .await?;
                Ok(RemoteFileOperationResult {
                    changed_entries,
                    output_path: Some(output_path),
                })
            },
        )
        .await
    }

    pub async fn read_remote_text_file(
        &self,
        request: RemoteReadTextFileRequest,
    ) -> AppResult<TextFileContent> {
        let session = self.remote_session(&request.session_id)?;
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        self.run_remote_task(
            &session,
            "remote-read-text-file",
            REMOTE_TRANSFER_TIMEOUT,
            move |cancellation| async move {
                let _permit = permit;
                remote_files
                    .lock()
                    .await
                    .open_text_file(&request.entry_path, &cancellation)
                    .await
            },
        )
        .await
    }

    pub async fn save_remote_text_file(
        &self,
        request: RemoteSaveTextFileRequest,
    ) -> AppResult<SaveTextFileResponse> {
        let session = self.remote_session(&request.session_id)?;
        let (_, remote_files, permit) = self.remote_file_context(&request.session_id).await?;
        self.run_remote_task(
            &session,
            "remote-save-text-file",
            REMOTE_TRANSFER_TIMEOUT,
            move |cancellation| async move {
                let _permit = permit;
                remote_files
                    .lock()
                    .await
                    .save_text_file(
                        &request.entry_path,
                        &request.content,
                        request.encoding,
                        &request.expected_revision,
                        &cancellation,
                    )
                    .await
            },
        )
        .await
    }

    async fn run_remote_task<T, F, Fut>(
        &self,
        session: &Arc<SshTerminalSession>,
        task_type: &'static str,
        timeout: Duration,
        operation: F,
    ) -> AppResult<T>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = AppResult<T>>,
    {
        let task = self.0.tasks.register(&session.id, task_type);
        self.0.tasks.set_state(&task.id, TaskState::Running);
        let cancellation = CancellationToken::new();
        let relay_cancellation = cancellation.clone();
        let session_cancellation = session.cancellation.clone();
        let task_cancellation = task.cancellation.clone();
        let relay = tokio::spawn(async move {
            tokio::select! {
                _ = session_cancellation.cancelled() => relay_cancellation.cancel(),
                _ = task_cancellation.cancelled() => relay_cancellation.cancel(),
            }
        });
        let result = tokio::time::timeout(timeout, operation(cancellation))
            .await
            .map_err(|_| AppErrorDto::new("ssh.transfer_timeout", "远程文件操作超时"))
            .and_then(|result| result);
        relay.abort();
        let _ = relay.await;
        self.0.tasks.set_state(
            &task.id,
            match &result {
                Ok(_) => TaskState::Completed,
                Err(error) if error.code == "ssh.transfer_cancelled" => TaskState::Cancelled,
                Err(_) => TaskState::Failed,
            },
        );
        self.0.tasks.remove(&task.id);
        result
    }

    #[cfg(feature = "desktop")]
    async fn pick_local_folder(&self, title: &'static str) -> AppResult<Option<PathBuf>> {
        use tauri_plugin_dialog::DialogExt;
        let _picker = self
            .0
            .picker
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ssh.dialog_busy", "已有文件选择窗口打开"))?;
        let app = self.dialog_app()?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .set_title(title)
            .pick_folder(move |path| {
                let _ = sender.send(path);
            });
        let selected = tokio::select! {
            biased;
            _ = self.0.stopped.cancelled() => {
                return Err(AppErrorDto::new("ssh.dialog_cancelled", "应用退出，文件选择已取消"));
            }
            selected = receiver => selected
                .map_err(|_| AppErrorDto::new("ssh.dialog_failed", "文件选择窗口已关闭"))?,
        };
        selected
            .map(|path| {
                path.into_path()
                    .map_err(|_| AppErrorDto::new("ssh.local_path_invalid", "所选本地目录无效"))
            })
            .transpose()
    }

    #[cfg(not(feature = "desktop"))]
    async fn pick_local_folder(&self, _title: &'static str) -> AppResult<Option<PathBuf>> {
        Err(AppErrorDto::new(
            "ssh.dialog_unavailable",
            "当前环境不支持文件选择窗口",
        ))
    }

    #[cfg(feature = "desktop")]
    async fn pick_local_file(&self, title: &'static str) -> AppResult<Option<PathBuf>> {
        use tauri_plugin_dialog::DialogExt;
        let _picker = self
            .0
            .picker
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ssh.dialog_busy", "已有文件选择窗口打开"))?;
        let app = self.dialog_app()?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        app.dialog().file().set_title(title).pick_file(move |path| {
            let _ = sender.send(path);
        });
        let selected = tokio::select! {
            biased;
            _ = self.0.stopped.cancelled() => {
                return Err(AppErrorDto::new("ssh.dialog_cancelled", "应用退出，文件选择已取消"));
            }
            selected = receiver => selected
                .map_err(|_| AppErrorDto::new("ssh.dialog_failed", "文件选择窗口已关闭"))?,
        };
        selected
            .map(|path| {
                path.into_path()
                    .map_err(|_| AppErrorDto::new("ssh.local_path_invalid", "所选本地文件无效"))
            })
            .transpose()
    }

    #[cfg(not(feature = "desktop"))]
    async fn pick_local_file(&self, _title: &'static str) -> AppResult<Option<PathBuf>> {
        Err(AppErrorDto::new(
            "ssh.dialog_unavailable",
            "当前环境不支持文件选择窗口",
        ))
    }

    #[cfg(feature = "desktop")]
    async fn pick_local_files(&self, title: &'static str) -> AppResult<Vec<PathBuf>> {
        use tauri_plugin_dialog::DialogExt;
        let _picker = self
            .0
            .picker
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("ssh.dialog_busy", "已有文件选择窗口打开"))?;
        let app = self.dialog_app()?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        app.dialog()
            .file()
            .set_title(title)
            .pick_files(move |paths| {
                let _ = sender.send(paths);
            });
        let selected = tokio::select! {
            biased;
            _ = self.0.stopped.cancelled() => {
                return Err(AppErrorDto::new("ssh.dialog_cancelled", "应用退出，文件选择已取消"));
            }
            selected = receiver => selected
                .map_err(|_| AppErrorDto::new("ssh.dialog_failed", "文件选择窗口已关闭"))?,
        };
        selected
            .unwrap_or_default()
            .into_iter()
            .map(|path| {
                path.into_path()
                    .map_err(|_| AppErrorDto::new("ssh.local_path_invalid", "所选本地文件无效"))
            })
            .collect()
    }

    #[cfg(not(feature = "desktop"))]
    async fn pick_local_files(&self, _title: &'static str) -> AppResult<Vec<PathBuf>> {
        Err(AppErrorDto::new(
            "ssh.dialog_unavailable",
            "当前环境不支持文件选择窗口",
        ))
    }

    #[cfg(feature = "desktop")]
    fn dialog_app(&self) -> AppResult<tauri::AppHandle> {
        self.0
            .dialog_app
            .lock()
            .clone()
            .ok_or_else(|| AppErrorDto::new("ssh.dialog_unavailable", "文件选择窗口尚未就绪"))
    }

    pub async fn start_terminal(
        &self,
        request: StartTerminalSessionRequest,
        channel: Channel<TerminalStreamEvent>,
    ) -> AppResult<StartTerminalSessionResponse> {
        if request.pane_id.is_empty() || request.pane_id.len() > 80 {
            return Err(AppErrorDto::new(
                "terminal.pane_invalid",
                "终端窗格标识无效",
            ));
        }
        if !(2..=500).contains(&request.columns) || !(2..=300).contains(&request.rows) {
            return Err(AppErrorDto::new("terminal.size_invalid", "终端尺寸无效"));
        }
        let asset_id = request
            .terminal_asset_id
            .ok_or_else(|| AppErrorDto::new("terminal.asset_not_found", "未指定 SSH 资产"))?;
        if uuid::Uuid::parse_str(&asset_id).is_err() {
            return Err(AppErrorDto::new(
                "terminal.asset_not_found",
                "SSH 资产标识无效",
            ));
        }
        let session_slot = self
            .0
            .terminal_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("terminal.session_limit", "同时运行的终端会话已达到上限")
            })?;
        let registration = {
            let mut active = self.0.active.lock();
            if self.0.stopped.is_cancelled() {
                return Err(AppErrorDto::new("terminal.shutting_down", "应用正在退出"));
            }
            if active.contains_key(&request.pane_id) {
                return Err(
                    AppErrorDto::new("terminal.pane_busy", "该终端窗格已有活动会话").retryable(),
                );
            }
            let task = self.0.tasks.register(&request.pane_id, "ssh-terminal");
            active.insert(request.pane_id.clone(), task.cancellation.clone());
            task
        };
        let repository = self.0.repository.clone();
        let asset_lookup_id = asset_id.clone();
        let prepared = match self
            .blocking(move || repository.prepare_ssh_asset(&asset_lookup_id))
            .await
        {
            Ok(prepared) => prepared,
            Err(error) => {
                self.release_active(&request.pane_id, &registration.id);
                return Err(error);
            }
        };
        let username = prepared.username.clone();
        let host_key_fingerprint = prepared.host_key_fingerprint.clone();
        let host = prepared.host.clone();
        let port = prepared.port;
        let shell = match ssh::open_ssh_shell(
            prepared,
            request.starting_directory.clone(),
            request.columns,
            request.rows,
            registration.cancellation.clone(),
        )
        .await
        {
            Ok(shell) => shell,
            Err(error) => {
                self.release_active(&request.pane_id, &registration.id);
                return Err(error);
            }
        };
        if registration.cancellation.is_cancelled() {
            let _ = shell.close().await;
            self.release_active(&request.pane_id, &registration.id);
            return Err(AppErrorDto::new(
                "terminal.shutting_down",
                "SSH 终端启动已取消",
            ));
        }
        let session_id = uuid::Uuid::new_v4().to_string();
        let initial_cwd = shell.initial_cwd();
        let ssh_session = shell.session_handle();
        let remote_files = shell.remote_files();
        let cwd_tracking = shell.integration_nonce().is_some();
        let (sender, receiver) = mpsc::channel(64);
        let session = Arc::new(SshTerminalSession {
            id: session_id.clone(),
            pane_id: request.pane_id,
            asset_id,
            host_key_fingerprint,
            verified_host_key: shell.verified_host_key().map(str::to_owned),
            task_id: registration.id.clone(),
            cancellation: registration.cancellation,
            commands: sender,
            channel,
            sequence: AtomicU32::new(0),
            channel_connected: AtomicBool::new(true),
            output_flow: OutputFlowControl::default(),
            ssh_session,
            username,
            host,
            port,
            remote_files: tokio::sync::Mutex::new(remote_files),
            transfer: Mutex::new(None),
            entry_transfer: Mutex::new(None),
            cwd: RwLock::new(initial_cwd.clone()),
            cwd_synchronized: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            finished_notify: Notify::new(),
            _session_slot: session_slot,
        });
        self.0
            .sessions
            .lock()
            .insert(session_id.clone(), Arc::clone(&session));
        self.0.tasks.set_state(&registration.id, TaskState::Running);
        let service = self.clone();
        tokio::spawn(async move {
            run_ssh_terminal(service, session, receiver, shell).await;
        });
        Ok(StartTerminalSessionResponse {
            session_id,
            task_id: registration.id,
            initial_cwd,
            capabilities: ShellCapabilities {
                command_blocks: false,
                cwd_tracking,
                exit_code: false,
                bracketed_paste: false,
            },
        })
    }

    pub fn write_terminal(&self, request: WriteTerminalInputRequest) -> AppResult<EmptyResponse> {
        if request.data.len() > 64 * 1024 {
            return Err(AppErrorDto::new(
                "terminal.input_too_large",
                "单次终端输入超过允许大小",
            ));
        }
        self.send_terminal_command(&request.session_id, SshTerminalCommand::Input(request.data))?;
        Ok(EmptyResponse { ok: true })
    }

    pub fn acknowledge_terminal_output(
        &self,
        request: AcknowledgeTerminalOutputRequest,
    ) -> AppResult<EmptyResponse> {
        let char_count = validate_acknowledgement(request.char_count)?;
        if let Some(session) = self.0.sessions.lock().get(&request.session_id).cloned() {
            session.output_flow.acknowledge(char_count);
        }
        Ok(EmptyResponse { ok: true })
    }

    pub fn resize_terminal(
        &self,
        request: ResizeTerminalSessionRequest,
    ) -> AppResult<EmptyResponse> {
        if !(2..=500).contains(&request.columns) || !(2..=300).contains(&request.rows) {
            return Err(AppErrorDto::new("terminal.size_invalid", "终端尺寸无效"));
        }
        self.send_terminal_command(
            &request.session_id,
            SshTerminalCommand::Resize {
                columns: request.columns,
                rows: request.rows,
            },
        )?;
        Ok(EmptyResponse { ok: true })
    }

    pub fn interrupt_terminal(&self, request: TerminalSessionRequest) -> AppResult<EmptyResponse> {
        self.send_terminal_command(&request.session_id, SshTerminalCommand::Write(vec![0x03]))?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn close_terminal(
        &self,
        request: TerminalSessionRequest,
    ) -> AppResult<EmptyResponse> {
        let Some(session) = self.0.sessions.lock().get(&request.session_id).cloned() else {
            return Ok(EmptyResponse { ok: true });
        };
        session.cancellation.cancel();
        session.output_flow.cancel();
        tokio::time::timeout(Duration::from_secs(3), wait_for_session(&session))
            .await
            .map_err(|_| {
                AppErrorDto::new(
                    "terminal.shutdown_timeout",
                    "SSH 终端资源未在规定时间内完成释放",
                )
            })?;
        Ok(EmptyResponse { ok: true })
    }

    fn send_terminal_command(
        &self,
        session_id: &str,
        command: SshTerminalCommand,
    ) -> AppResult<()> {
        let session = self
            .0
            .sessions
            .lock()
            .get(session_id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("terminal.not_found", "终端会话不存在"))?;
        if session.cancellation.is_cancelled() || session.finished.load(Ordering::Acquire) {
            return Err(AppErrorDto::new("terminal.closed", "终端会话已关闭"));
        }
        if matches!(
            command,
            SshTerminalCommand::Input(_) | SshTerminalCommand::Write(_)
        ) && session
            .transfer
            .lock()
            .as_ref()
            .is_some_and(|job| job.active())
        {
            return Err(AppErrorDto::new(
                "ssh.transfer_busy",
                "文件传输期间暂停终端输入",
            ));
        }
        session
            .commands
            .try_send(command)
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => {
                    AppErrorDto::new("terminal.input_busy", "SSH 终端输入队列繁忙，请稍后重试")
                        .retryable()
                }
                mpsc::error::TrySendError::Closed(_) => {
                    AppErrorDto::new("terminal.closed", "终端会话已关闭")
                }
            })
    }

    fn release_active(&self, owner: &str, task_id: &str) {
        self.0.active.lock().remove(owner);
        self.0.tasks.remove(task_id);
        self.0.released.notify_one();
    }

    pub async fn probe_asset_latencies(
        &self,
        request: ProbeTerminalAssetLatenciesRequest,
    ) -> AppResult<Vec<TerminalAssetLatency>> {
        if uuid::Uuid::parse_str(&request.owner_id).is_err() {
            return Err(AppErrorDto::new(
                "terminal.latency_owner_invalid",
                "资产延迟检测标识无效",
            ));
        }
        let registration = {
            let mut active = self.0.latency_active.lock();
            if self.0.stopped.is_cancelled() {
                return Err(ssh::cancelled());
            }
            if active.contains_key(&request.owner_id) {
                return Err(
                    AppErrorDto::new("terminal.latency_busy", "资产延迟检测仍在进行").retryable(),
                );
            }
            let task = self
                .0
                .tasks
                .register(&request.owner_id, "terminal-asset-latency-probe");
            active.insert(request.owner_id.clone(), task.cancellation.clone());
            task
        };
        let _guard = LatencyProbeGuard {
            service: self.clone(),
            owner: request.owner_id,
            task_id: registration.id.clone(),
        };
        self.0.tasks.set_state(&registration.id, TaskState::Running);

        let cancellation = registration.cancellation.clone();
        let repository = self.0.repository.clone();
        let library = self.blocking(move || repository.list()).await?;
        let targets = library
            .assets
            .into_iter()
            .enumerate()
            .filter_map(|(index, asset)| match asset.input.target {
                TerminalAssetTarget::Ssh { host, port, .. } => Some(AssetLatencyTarget {
                    index,
                    asset_id: asset.id,
                    host,
                    port,
                }),
                TerminalAssetTarget::Directory | TerminalAssetTarget::LocalTerminal { .. } => None,
            })
            .collect::<Vec<_>>();
        if targets.is_empty() || cancellation.is_cancelled() {
            self.0.tasks.set_state(
                &registration.id,
                if cancellation.is_cancelled() {
                    TaskState::Cancelled
                } else {
                    TaskState::Completed
                },
            );
            return Ok(Vec::new());
        }
        let mut pending = targets.into_iter();
        let mut tasks = JoinSet::new();
        for _ in 0..MAX_CONCURRENT_ASSET_LATENCY_PROBES {
            let Some(target) = pending.next() else { break };
            spawn_asset_latency_probe(&mut tasks, self.clone(), target, cancellation.clone());
        }
        let mut results = Vec::new();
        while let Some(task) = tasks.join_next().await {
            match task {
                Ok(result) => results.push(result),
                Err(error) => {
                    tracing::error!(%error, "SSH asset latency probe task failed");
                    tasks.abort_all();
                    while tasks.join_next().await.is_some() {}
                    self.0.tasks.set_state(&registration.id, TaskState::Failed);
                    return Err(AppErrorDto::new(
                        "terminal.latency_worker_failed",
                        "SSH 资产延迟检测任务异常退出",
                    ));
                }
            }
            if cancellation.is_cancelled() {
                tasks.abort_all();
                while tasks.join_next().await.is_some() {}
                break;
            }
            if let Some(target) = pending.next() {
                spawn_asset_latency_probe(&mut tasks, self.clone(), target, cancellation.clone());
            }
        }
        results.sort_unstable_by_key(|result| result.0);
        self.0.tasks.set_state(
            &registration.id,
            if cancellation.is_cancelled() {
                TaskState::Cancelled
            } else {
                TaskState::Completed
            },
        );
        Ok(results.into_iter().map(|result| result.1).collect())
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

fn spawn_asset_latency_probe(
    tasks: &mut JoinSet<(usize, TerminalAssetLatency)>,
    service: TerminalConnectionService,
    target: AssetLatencyTarget,
    cancellation: CancellationToken,
) {
    tasks.spawn(async move {
        let permit = tokio::select! {
            biased;
            _ = cancellation.cancelled() => None,
            permit = service.0.latency_slots.clone().acquire_owned() => permit.ok(),
        };
        let latency_ms = match permit {
            Some(_permit) => ssh::probe_ssh_latency(
                &target.host,
                target.port,
                ASSET_LATENCY_PROBE_TIMEOUT,
                cancellation,
            )
            .await
            .ok(),
            None => None,
        };
        (
            target.index,
            TerminalAssetLatency {
                asset_id: target.asset_id,
                latency_ms,
            },
        )
    });
}

impl SshTerminalSession {
    fn send(self: &Arc<Self>, payload: TerminalStreamPayload) -> bool {
        if let TerminalStreamPayload::ShellState { cwd: Some(cwd), .. } = &payload {
            *self.cwd.write() = Some(cwd.clone());
            self.cwd_synchronized.store(true, Ordering::Release);
        }
        if !self.channel_connected.load(Ordering::Acquire) {
            return false;
        }
        let sequence = self
            .sequence
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                Some(current.saturating_add(1))
            })
            .map_or(u32::MAX, |previous| previous.saturating_add(1));
        let delivered = self
            .channel
            .send(TerminalStreamEvent {
                task_id: self.task_id.clone(),
                session_id: self.id.clone(),
                sequence,
                payload,
            })
            .is_ok();
        if !delivered && self.channel_connected.swap(false, Ordering::AcqRel) {
            self.cancellation.cancel();
            self.output_flow.cancel();
        }
        delivered
    }
}

async fn wait_for_session(session: &SshTerminalSession) {
    loop {
        let notified = session.finished_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if session.finished.load(Ordering::Acquire) {
            return;
        }
        notified.await;
    }
}

async fn run_ssh_terminal(
    service: TerminalConnectionService,
    session: Arc<SshTerminalSession>,
    mut commands: mpsc::Receiver<SshTerminalCommand>,
    mut shell: ssh::SshShell,
) {
    let mut failed = false;
    let mut exit_sent = false;
    let mut decoder = SshOutputDecoder::default();
    let mut history = RemoteCommandCapture::default();
    let mut integration = shell.integration_nonce().map(IntegrationParser::new);
    if session.send(TerminalStreamPayload::Started {
        cwd: shell.initial_cwd(),
        renderer_traits: TerminalRendererTraits {
            windows_pty: None,
            reflow_cursor_line: false,
        },
    }) {
        loop {
            let output_paused = session.output_flow.is_paused();
            tokio::select! {
                biased;
                _ = session.cancellation.cancelled() => break,
                command = commands.recv() => {
                    let Some(command) = command else { break };
                    let result = match command {
                        SshTerminalCommand::Transfer(job) => {
                            job.run(&mut shell).await;
                            Ok(())
                        }
                        SshTerminalCommand::Input(data) => {
                            let command = history.input(&data);
                            let result = shell.write(data.into_bytes()).await;
                            if result.is_ok() && let Some(command) = command {
                                session.send(TerminalStreamPayload::ShellState {
                                    phase: crate::contracts::ShellPhase::Running,
                                    command: Some(command),
                                    cwd: None,
                                    exit_code: None,
                                });
                            }
                            result
                        }
                        SshTerminalCommand::Write(data) => {
                            history = RemoteCommandCapture::default();
                            shell.write(data).await
                        }
                        SshTerminalCommand::Resize { columns, rows } => shell.resize(columns, rows).await,
                    };
                    if let Err(error) = result {
                        failed = true;
                        let _ = session.send(TerminalStreamPayload::Failed { error });
                        break;
                    }
                }
                resumed = session.output_flow.wait_for_async_resume(), if output_paused => {
                    if !resumed { break; }
                }
                event = shell.next_event(), if !output_paused => match event {
                    ssh::SshShellEvent::Output(data) => {
                        if let Some(parser) = integration.as_mut() {
                            let mut connected = true;
                            for item in parser.push(&data) {
                                if matches!(&item, ParsedTerminalItem::Payload(TerminalStreamPayload::ShellState {
                                    phase: crate::contracts::ShellPhase::CommandInput, ..
                                })) {
                                    history.prompt();
                                }
                                if !send_ssh_parsed_item(&session, item) {
                                    connected = false;
                                    break;
                                }
                            }
                            if !connected {
                                break;
                            }
                        } else if let Some(data) = decoder.push(data) {
                            session.output_flow.record_output(&data);
                            if !session.send(TerminalStreamPayload::Output { data }) {
                                break;
                            }
                        }
                    }
                    ssh::SshShellEvent::Exited(exit_code) => {
                        exit_sent = session.send(TerminalStreamPayload::Exited { exit_code });
                        break;
                    }
                    ssh::SshShellEvent::Closed => break,
                }
            }
        }
    }
    let cancelled = session.cancellation.is_cancelled();
    // Reject new jobs and release the result sender of any job stranded in
    // the queue before waiting for its owner. No lock spans the await.
    drop(commands);
    let entry_transfer = session.entry_transfer.lock().clone();
    if let Some(entry_transfer) = entry_transfer {
        entry_transfer.stop_and_drain().await;
    }
    let transfer = session.transfer.lock().clone();
    if let Some(transfer) = transfer {
        transfer.drain().await;
    }
    if let Some(parser) = integration.as_mut() {
        for item in parser.finish() {
            let _ = send_ssh_parsed_item(&session, item);
        }
    } else if let Some(data) = decoder.finish() {
        session.output_flow.record_output(&data);
        let _ = session.send(TerminalStreamPayload::Output { data });
    }
    match shell.close().await {
        Ok(()) => {}
        Err(error) => {
            tracing::warn!(code = %error.code, session_id = %session.id, "SSH terminal cleanup failed");
            if !cancelled {
                failed = true;
                let _ = session.send(TerminalStreamPayload::Failed { error });
            }
        }
    }
    if !cancelled && !failed && !exit_sent {
        let _ = session.send(TerminalStreamPayload::Exited { exit_code: None });
    }
    service.0.tasks.set_state(
        &session.task_id,
        if cancelled {
            TaskState::Cancelled
        } else if failed {
            TaskState::Failed
        } else {
            TaskState::Completed
        },
    );
    {
        let mut sessions = service.0.sessions.lock();
        if sessions
            .get(&session.id)
            .is_some_and(|current| Arc::ptr_eq(current, &session))
        {
            sessions.remove(&session.id);
        }
    }
    service.0.active.lock().remove(&session.pane_id);
    service.0.tasks.remove(&session.task_id);
    session.output_flow.cancel();
    session.finished.store(true, Ordering::Release);
    session.finished_notify.notify_waiters();
    service.0.released.notify_one();
}

fn send_ssh_parsed_item(session: &Arc<SshTerminalSession>, item: ParsedTerminalItem) -> bool {
    match item {
        ParsedTerminalItem::Output(data) => {
            session.output_flow.record_output(&data);
            session.send(TerminalStreamPayload::Output { data })
        }
        ParsedTerminalItem::Payload(payload) => session.send(payload),
    }
}

impl SshOutputDecoder {
    fn push(&mut self, data: Vec<u8>) -> Option<String> {
        self.pending.extend(data);
        let flush_length = match std::str::from_utf8(&self.pending) {
            Ok(_) => self.pending.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Err(_) => self.pending.len(),
        };
        if flush_length == 0 {
            return None;
        }
        Some(
            String::from_utf8_lossy(&self.pending.drain(..flush_length).collect::<Vec<_>>())
                .into_owned(),
        )
    }

    fn finish(&mut self) -> Option<String> {
        (!self.pending.is_empty())
            .then(|| String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned())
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

fn selected_file_name(path: &Path) -> AppResult<&str> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| AppErrorDto::new("ssh.local_name_invalid", "所选本地文件名无效"))?;
    let valid = !name.is_empty()
        && name != "."
        && name != ".."
        && name.len() <= 1024
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(char::is_control);
    if valid {
        Ok(name)
    } else {
        Err(AppErrorDto::new(
            "ssh.local_name_invalid",
            "所选本地文件名不能用于远程上传",
        ))
    }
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

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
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
    #[test]
    fn ssh_output_decoder_preserves_split_utf8_sequences() {
        let mut decoder = SshOutputDecoder::default();
        let bytes = "远程终端".as_bytes();
        assert_eq!(decoder.push(bytes[..2].to_vec()), None);
        assert_eq!(decoder.push(bytes[2..5].to_vec()).as_deref(), Some("远"));
        assert_eq!(decoder.push(bytes[5..].to_vec()).as_deref(), Some("程终端"));
        assert_eq!(decoder.finish(), None);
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
            icon_color: None,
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
    #[tokio::test]
    async fn asset_latency_probe_uses_stored_ssh_targets_and_returns_asset_ids() {
        let (_, repository, service) = setup();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut asset_input = input(SshAuthentication::None);
        let TerminalAssetTarget::Ssh { port, .. } = &mut asset_input.target else {
            unreachable!()
        };
        *port = address.port();
        let library = repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: 0,
                mutation: TerminalAssetMutation::Create { input: asset_input },
                password: None,
            })
            .unwrap();
        let asset_id = library.assets[0].id.clone();
        let accepted = tokio::spawn(async move { listener.accept().await.unwrap() });

        let results = service
            .probe_asset_latencies(ProbeTerminalAssetLatenciesRequest {
                owner_id: uuid::Uuid::new_v4().to_string(),
            })
            .await
            .unwrap();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].asset_id, asset_id);
        assert!(results[0].latency_ms.is_some());
        accepted.await.unwrap();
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

    #[tokio::test]
    async fn remote_project_lists_saved_ssh_assets_without_sessions_and_checks_trust() {
        let (_data, repository, service) = setup();
        let library = repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: 0,
                mutation: TerminalAssetMutation::Create {
                    input: input(SshAuthentication::None),
                },
                password: None,
            })
            .unwrap();
        let mut folder = input(SshAuthentication::None);
        folder.name = "Group".into();
        folder.target = TerminalAssetTarget::Directory;
        repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: library.revision,
                mutation: TerminalAssetMutation::Create { input: folder },
                password: None,
            })
            .unwrap();
        let choices = service.remote_project_connections().await.unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].asset_id, library.assets[0].id);
        assert_eq!(choices[0].label, "test asset");
        let id = &choices[0].asset_id;
        assert_eq!(
            service
                .bind_remote_project(id, "relative")
                .await
                .unwrap_err()
                .code,
            "ssh.remote_directory_invalid"
        );
        assert_eq!(
            service.bind_remote_project(id, "/").await.unwrap_err().code,
            "ssh.host_key_untrusted"
        );
        assert!(service.0.sessions.lock().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires python3 with asyncssh"]
    async fn entry_transfer_round_trip_through_terminal_service() {
        use crate::modules::{file_browser::FileBrowserService, terminal::TerminalService};
        use tokio::io::{AsyncBufReadExt, BufReader};
        use uuid::Uuid;

        let remote = tempfile::tempdir().unwrap();
        let mut server = tokio::process::Command::new("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/infrastructure/ssh/loopback.py"
            ))
            .arg(remote.path())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let connection = BufReader::new(server.stdout.take().unwrap())
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap();
        let (address, key) = connection.split_once(' ').unwrap();
        let (_data, repository, service) = setup();
        let mut asset = input(SshAuthentication::None);
        let TerminalAssetTarget::Ssh {
            port,
            host_key_fingerprint,
            ..
        } = &mut asset.target
        else {
            unreachable!();
        };
        *port = address.parse().unwrap();
        *host_key_fingerprint = Some(key.into());
        let library = repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: 0,
                mutation: TerminalAssetMutation::Create { input: asset },
                password: None,
            })
            .unwrap();
        let session = service
            .start_terminal(
                StartTerminalSessionRequest {
                    database_connection_id: None,
                    database_cli_database: None,
                    pane_id: Uuid::new_v4().to_string(),
                    shell_kind: crate::contracts::ShellKind::Bash,
                    starting_directory: None,
                    separate_wsl_prompt: false,
                    terminal_asset_id: Some(library.assets[0].id.clone()),
                    columns: 80,
                    rows: 24,
                },
                Channel::new(|_| Ok(())),
            )
            .await
            .unwrap();
        let session_id = session.session_id;
        let remote_dir = service
            .open_remote_directory_scope(&session_id)
            .await
            .unwrap();
        let files = FileBrowserService::new(TerminalService::new(TaskRegistry::default()).unwrap());
        let local = tempfile::tempdir().unwrap();
        let payload = vec![0x52; 1024 * 1024 + 17];
        std::fs::write(local.path().join("sample.bin"), &payload).unwrap();
        let root = files.open_computer_scope("root").unwrap();
        let folder = files
            .resolve_directory_path(&root.root_ref, local.path().to_str().unwrap())
            .unwrap();
        let file = files
            .list_entries(&folder.directory_ref)
            .unwrap()
            .entries
            .remove(0);
        let upload = || TerminalEntryTransferRequest {
            session_id: session_id.clone(),
            transfer_id: Uuid::new_v4().to_string(),
            local_ref: file.entry_ref.clone(),
            remote_path: remote_dir.initial_ref.clone(),
            upload: true,
            is_directory: false,
        };
        let uploaded = service
            .transfer_terminal_entry(files.clone(), upload(), Channel::new(|_| Ok(())))
            .await
            .unwrap();
        assert_eq!(uploaded.done_bytes, payload.len() as u64);
        assert_eq!(
            std::fs::read(remote.path().join("sample.bin")).unwrap(),
            payload
        );
        let listing = service
            .list_remote_directory(&session_id, &remote_dir.initial_ref, false)
            .await
            .unwrap();
        assert_eq!(listing.entries[0].display_path, uploaded.output_path);
        let downloaded = service
            .transfer_terminal_entry(
                files.clone(),
                TerminalEntryTransferRequest {
                    upload: false,
                    local_ref: folder.directory_ref,
                    remote_path: uploaded.output_path,
                    ..upload()
                },
                Channel::new(|_| Ok(())),
            )
            .await
            .unwrap();
        assert_eq!(downloaded.done_bytes, payload.len() as u64);
        assert_ne!(downloaded.output_path, file.display_path);
        assert_eq!(std::fs::read(&downloaded.output_path).unwrap(), payload);

        let request = upload();
        let transfer_id = request.transfer_id.clone();
        let control_session = session_id.clone();
        let paused = Arc::new(Notify::new());
        let signal = paused.clone();
        let controller = service.clone();
        let channel = Channel::new(move |_| {
            controller
                .control_terminal_entry(TerminalEntryControlRequest {
                    session_id: control_session.clone(),
                    transfer_id: transfer_id.clone(),
                    action: TerminalEntryAction::Pause,
                })
                .unwrap();
            signal.notify_one();
            Ok(())
        });
        let running = service.transfer_terminal_entry(files, request, channel);
        tokio::pin!(running);
        tokio::select! {
            _ = &mut running => panic!("paused transfer completed"),
            _ = paused.notified() => {}
        }
        service
            .close_terminal(TerminalSessionRequest { session_id })
            .await
            .unwrap();
        assert_eq!(running.await.err().unwrap().code, "ssh.transfer_cancelled");
        assert!(service.0.tasks.active_counts().is_empty());
        assert_eq!(std::fs::read_dir(remote.path()).unwrap().count(), 1);
        server.kill().await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires an isolated loopback OpenSSH fixture"]
    async fn remote_project_uses_pinned_openssh_and_never_replays_a_disconnected_command() {
        use crate::contracts::ShellKind;
        use std::os::unix::fs::symlink;
        use tokio::net::{TcpListener, TcpStream};
        use tokio::sync::watch;
        use uuid::Uuid;

        let fixture = PathBuf::from(std::env::var_os("AIER_SSH_FIXTURE").unwrap());
        let server_port: u16 = std::fs::read_to_string(fixture.join("port"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let public_key = russh::keys::PublicKey::from_openssh(
            std::fs::read_to_string(fixture.join("host.pub"))
                .unwrap()
                .trim(),
        )
        .unwrap();
        let server_fingerprint = public_key
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay_port = listener.local_addr().unwrap().port();
        let (generation, active_connections) = watch::channel(CancellationToken::new());
        let stop_relay = CancellationToken::new();
        let relay_stop = stop_relay.clone();
        let handshakes = Arc::new(AtomicU32::new(0));
        let accepted = handshakes.clone();
        let relay = tokio::spawn(async move {
            let mut forwarding = JoinSet::new();
            loop {
                tokio::select! {
                    _ = relay_stop.cancelled() => break,
                    joined = forwarding.join_next(), if !forwarding.is_empty() => {
                        joined.unwrap().unwrap();
                    }
                    incoming = listener.accept() => {
                        let (mut incoming, _) = incoming.unwrap();
                        accepted.fetch_add(1, Ordering::Relaxed);
                        let active = active_connections.borrow().clone();
                        forwarding.spawn(async move {
                            let Ok(mut outgoing) = TcpStream::connect(("127.0.0.1", server_port)).await else {
                                return;
                            };
                            tokio::select! {
                                _ = active.cancelled() => {}
                                _ = tokio::io::copy_bidirectional(&mut incoming, &mut outgoing) => {}
                            }
                        });
                    }
                }
            }
            forwarding.shutdown().await;
        });
        let (_data, repository, service) = setup();
        let selected = service.approve_file(fixture.join("client")).unwrap();
        let key = service
            .mutate_key(mutation(0, "fixture", Some(selected.token)))
            .await
            .unwrap();
        let mut ssh = input(SshAuthentication::PrivateKey {
            key_id: key.private_keys[0].id.clone(),
        });
        let TerminalAssetTarget::Ssh {
            port,
            username,
            host_key_fingerprint,
            ..
        } = &mut ssh.target
        else {
            unreachable!();
        };
        *port = relay_port;
        *username = "root".into();
        *host_key_fingerprint = Some(server_fingerprint);
        let library = repository
            .mutate(MutateTerminalAssetRequest {
                expected_revision: key.revision,
                mutation: TerminalAssetMutation::Create { input: ssh },
                password: None,
            })
            .unwrap();
        let asset_id = &library.assets[0].id;
        let remote = tempfile::tempdir_in(&fixture).unwrap();
        let root = remote.path().join("aier project's root");
        let child = root.join("nested dir");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(root.join("README.txt"), "事实".repeat(1400)).unwrap();
        std::fs::write(remote.path().join("private.txt"), "outside").unwrap();
        symlink(remote.path(), root.join("outside")).unwrap();
        symlink(remote.path().join("private.txt"), root.join("linked.txt")).unwrap();
        let root = root.to_str().unwrap();
        // Discovery, browsing, binding and file reads must all work without a terminal.
        assert!(service.0.sessions.lock().is_empty());
        let choices = service.remote_project_connections().await.unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(&choices[0].asset_id, asset_id);
        assert_eq!(choices[0].label, "test asset");
        let home = service
            .remote_project_directories(RemoteProjectDirectoriesRequest {
                asset_id: asset_id.clone(),
                directory: None,
            })
            .await
            .unwrap();
        assert!(home.directory.starts_with('/'));
        let listing = service
            .remote_project_directories(RemoteProjectDirectoriesRequest {
                asset_id: asset_id.clone(),
                directory: Some(root.into()),
            })
            .await
            .unwrap();
        assert_eq!(listing.directory, root);
        assert!(listing.entries.iter().any(|item| item == "nested dir"));
        let binding = service.bind_remote_project(asset_id, root).await.unwrap();
        let cancellation = CancellationToken::new();
        let project_files = service
            .list_remote_reference(&binding, "", None, &cancellation)
            .await
            .unwrap();
        assert_eq!(
            project_files
                .entries
                .iter()
                .map(|entry| (entry.name.as_str(), entry.is_directory))
                .collect::<Vec<_>>(),
            [("README.txt", false), ("nested dir", true)]
        );
        let many = child.join("pages");
        std::fs::create_dir(&many).unwrap();
        for index in 0..70 {
            std::fs::write(many.join(format!("item-{index:02}")), "").unwrap();
        }
        let first = service
            .list_remote_reference(&binding, "nested dir/pages", None, &cancellation)
            .await
            .unwrap();
        assert_eq!(first.entries.len(), 64);
        assert_eq!(first.next_after.as_deref(), Some("item-63"));
        let second = service
            .list_remote_reference(
                &binding,
                "nested dir/pages",
                first.next_after.as_deref(),
                &cancellation,
            )
            .await
            .unwrap();
        assert_eq!(second.entries.len(), 6);
        assert_eq!(second.entries[0].name, "item-64");
        assert_eq!(second.next_after, None);
        let page = service
            .read_remote_reference(&binding, "README.txt", 0, &cancellation)
            .await
            .unwrap();
        let next = page.next_offset.unwrap();
        assert_eq!(next, page.text.len() as u64);
        let page2 = service
            .read_remote_reference(&binding, "README.txt", next, &cancellation)
            .await
            .unwrap();
        let page3 = service
            .read_remote_reference(
                &binding,
                "README.txt",
                page2.next_offset.unwrap(),
                &cancellation,
            )
            .await
            .unwrap();
        assert_eq!(
            format!("{}{}{}", page.text, page2.text, page3.text),
            "事实".repeat(1400)
        );
        assert_eq!(
            service
                .read_remote_reference(&binding, "linked.txt", 0, &cancellation)
                .await
                .unwrap_err()
                .code,
            "ssh.remote_reference_scope_denied"
        );
        assert_eq!(
            service
                .read_remote_reference(&binding, "outside/private.txt", 0, &cancellation)
                .await
                .unwrap_err()
                .code,
            "ssh.remote_reference_scope_denied"
        );

        assert!(service.0.sessions.lock().is_empty());
        service
            .start_terminal(
                StartTerminalSessionRequest {
                    database_connection_id: None,
                    database_cli_database: None,
                    pane_id: Uuid::new_v4().to_string(),
                    shell_kind: ShellKind::Bash,
                    starting_directory: Some(root.into()),
                    separate_wsl_prompt: false,
                    terminal_asset_id: Some(asset_id.clone()),
                    columns: 80,
                    rows: 24,
                },
                Channel::new(|_| Ok(())),
            )
            .await
            .unwrap();
        let run = |operation_id: String,
                   command: &str,
                   directory: &str,
                   group: &str,
                   timeout_ms,
                   background| {
            RemoteProjectCommand::Run {
                operation_id,
                command: command.into(),
                directory: Some(directory.into()),
                username: Some("root".into()),
                group: Some(group.into()),
                permission: Some(RemoteProjectPermission::Account),
                timeout_ms: Some(timeout_ms),
                background,
            }
        };
        let owner = Uuid::new_v4().to_string();
        let execute =
            |command| service.run_remote_project(&owner, &binding, command, cancellation.clone());
        let new_id = || Uuid::new_v4().to_string();
        let before = handshakes.load(Ordering::Relaxed);
        let foreground = execute(run(
            new_id(),
            "id -un; pwd; exit 255",
            "nested dir",
            "root",
            1000,
            false,
        ))
        .await
        .unwrap();
        assert!(
            matches!(foreground, RemoteProjectCommandResult::Completed { exit_code: 255, stdout, .. }
            if stdout == format!("root\n{}\n", child.display()))
        );
        let large = format!(
            "read value || printf 'stdin closed\\n'\n#{}\nprintf 'complete\\n'",
            "x".repeat(220_000)
        );
        let large = execute(run(new_id(), &large, ".", "root", 1000, false))
            .await
            .unwrap();
        assert!(
            matches!(large, RemoteProjectCommandResult::Completed { exit_code: 0, stdout, .. }
            if stdout == "stdin closed\ncomplete\n")
        );
        let denied = execute(run(new_id(), "touch bad", "outside", "root", 1000, false))
            .await
            .unwrap_err();
        assert_eq!(denied.code, "ssh.remote_scope_denied");
        let denied = execute(run(new_id(), "touch bad", ".", "wrong-group", 1000, false))
            .await
            .unwrap_err();
        assert_eq!(denied.code, "ssh.remote_group_denied");
        assert!(!PathBuf::from(root).join("bad").exists());
        let timeout = execute(run(new_id(), "sleep 10", ".", "root", 25, false))
            .await
            .unwrap();
        assert!(matches!(
            timeout,
            RemoteProjectCommandResult::Completed { exit_code: 124, .. }
        ));

        // Cancelling one channel must not tear down the shared terminal or other commands.
        let turn_cancel = CancellationToken::new();
        let running = service.run_remote_project(
            &owner,
            &binding,
            run(
                new_id(),
                "touch cancel-started; sleep 2",
                ".",
                "root",
                5000,
                false,
            ),
            turn_cancel.clone(),
        );
        let cancel_when_started = async {
            let marker = PathBuf::from(root).join("cancel-started");
            tokio::time::timeout(Duration::from_secs(5), async {
                while !marker.exists() {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap();
            turn_cancel.cancel();
        };
        let (cancelled, ()) = tokio::join!(running, cancel_when_started);
        assert!(matches!(
            cancelled.unwrap(),
            RemoteProjectCommandResult::ExecutionUnknown {
                reason: remote_projects::RemoteExecutionUnknownReason::Cancelled,
                ..
            }
        ));
        let streams = execute(run(
            new_id(),
            "printf 'out'; head -c 40000 /dev/zero >&2; exit 7",
            ".",
            "root",
            1000,
            false,
        ))
        .await
        .unwrap();
        assert!(matches!(streams, RemoteProjectCommandResult::Completed {
            exit_code: 7, stdout, stderr, output_truncated: true, ..
        } if stdout == "out" && stderr.len() == 32 * 1024));
        assert_eq!(
            handshakes.load(Ordering::Relaxed),
            before,
            "use the open terminal"
        );

        let operation_id = new_id();
        let started = execute(run(
            operation_id.clone(),
            "printf 'ran\n' >> receipt; while [ ! -f release ]; do sleep 0.1; done",
            ".",
            "root",
            40000,
            true,
        ))
        .await
        .unwrap();
        assert!(matches!(
            started,
            RemoteProjectCommandResult::Running { .. }
        ));
        let receipt_path = PathBuf::from(root).join("receipt");
        tokio::time::timeout(Duration::from_secs(20), async {
            while !receipt_path.exists() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        generation.send_replace(CancellationToken::new()).cancel();
        let no_replay = execute(run(
            operation_id.clone(),
            "printf 'duplicate\n' >> receipt",
            ".",
            "root",
            1000,
            false,
        ))
        .await
        .unwrap();
        assert!(matches!(
            no_replay,
            RemoteProjectCommandResult::ExecutionUnknown {
                reason: remote_projects::RemoteExecutionUnknownReason::ConnectionLost,
                ..
            }
        ));
        std::fs::write(PathBuf::from(root).join("release"), "").unwrap();
        let status = execute(RemoteProjectCommand::Status {
            operation_id: operation_id.clone(),
        })
        .await
        .unwrap();
        assert!(matches!(
            status,
            RemoteProjectCommandResult::ExecutionUnknown { .. }
        ));
        let foreign = service
            .run_remote_project(
                &new_id(),
                &binding,
                RemoteProjectCommand::Status { operation_id },
                cancellation.clone(),
            )
            .await
            .unwrap_err();
        assert_eq!(foreign.code, "ssh.remote_operation_unknown");
        let recovered = execute(run(
            new_id(),
            "cat receipt; printf 'Permission denied' >&2; exit 255",
            ".",
            "root",
            1000,
            false,
        ))
        .await
        .unwrap();
        assert!(
            matches!(recovered, RemoteProjectCommandResult::Completed { exit_code: 255, stdout, stderr, .. }
                if stdout == "ran\n" && stderr == "Permission denied")
        );

        assert_eq!(
            handshakes.load(Ordering::Relaxed),
            before + 1,
            "one cold connection after disconnect"
        );
        service.shutdown();
        service.wait_for_shutdown().await;
        stop_relay.cancel();
        relay.await.unwrap();
    }
}
