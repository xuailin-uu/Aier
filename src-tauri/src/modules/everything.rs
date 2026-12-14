use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle as ThreadJoinHandle;
use std::time::{Duration, Instant};

use parking_lot::{Mutex as ParkingMutex, RwLock};
use tauri::async_runtime::JoinHandle;
use tokio::sync::{Mutex, oneshot};

#[cfg(feature = "desktop")]
use crate::contracts::EverythingStatusChanged;
use crate::contracts::{
    EverythingAvailability, EverythingFileType, EverythingServiceState, EverythingStatus,
    EverythingTransport, FileSearchResponse, FileSearchResult, SearchEverythingFilesRequest,
};
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::platform::windows::everything::{
    self, Inspection, Installation, RawSearchResponse, SearchOptions,
};

const MAX_QUERY_UTF16_UNITS: usize = 1_024;
const MAX_SEARCH_PAGE_SIZE: u16 = 256;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const STARTUP_RETRY_DELAYS: &[Duration] = &[
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];
const LAUNCH_COOLDOWN: Duration = Duration::from_secs(30);
const OWNER_QUEUE_CAPACITY: usize = 8;

enum OwnerRequest {
    Inspect(oneshot::Sender<Inspection>),
    Launch {
        path: std::path::PathBuf,
        reply: oneshot::Sender<Result<(), String>>,
    },
    OpenDownloadPage(oneshot::Sender<Result<(), String>>),
    Search {
        query: String,
        offset: u32,
        limit: u32,
        options: SearchOptions,
        reply: oneshot::Sender<Result<RawSearchResponse, String>>,
    },
    Shutdown,
}

/// Every native Everything interaction runs on this owner thread. The queue
/// capacity is intentionally small: front-end sequence numbers discard stale
/// query responses and `try_send` refuses excess work instead of growing a
/// latent search backlog.
struct EverythingOwner {
    sender: ParkingMutex<Option<SyncSender<OwnerRequest>>>,
    thread: ParkingMutex<Option<ThreadJoinHandle<()>>>,
}

impl EverythingOwner {
    fn new() -> Result<Self, String> {
        let (sender, receiver) = sync_channel(OWNER_QUEUE_CAPACITY);
        let thread = std::thread::Builder::new()
            .name("everything-ipc-owner".to_string())
            .spawn(move || {
                while let Ok(request) = receiver.recv() {
                    match request {
                        OwnerRequest::Inspect(reply) => {
                            let _ = reply.send(everything::inspect());
                        }
                        OwnerRequest::Launch { path, reply } => {
                            let _ = reply.send(everything::launch(&path));
                        }
                        OwnerRequest::OpenDownloadPage(reply) => {
                            let _ = reply.send(everything::open_download_page());
                        }
                        OwnerRequest::Search {
                            query,
                            offset,
                            limit,
                            options,
                            reply,
                        } => {
                            let _ = reply.send(everything::search(&query, offset, limit, options));
                        }
                        OwnerRequest::Shutdown => break,
                    }
                }
            })
            .map_err(|_| "无法创建 Everything IPC owner 线程".to_string())?;
        Ok(Self {
            sender: ParkingMutex::new(Some(sender)),
            thread: ParkingMutex::new(Some(thread)),
        })
    }

    async fn inspect(&self) -> Result<Inspection, String> {
        let (reply, response) = oneshot::channel();
        self.enqueue(OwnerRequest::Inspect(reply))?;
        response
            .await
            .map_err(|_| "Everything IPC owner 已停止".to_string())
    }

    async fn launch(&self, path: std::path::PathBuf) -> Result<(), String> {
        let (reply, response) = oneshot::channel();
        self.enqueue(OwnerRequest::Launch { path, reply })?;
        response
            .await
            .map_err(|_| "Everything IPC owner 已停止".to_string())?
    }

    async fn open_download_page(&self) -> Result<(), String> {
        let (reply, response) = oneshot::channel();
        self.enqueue(OwnerRequest::OpenDownloadPage(reply))?;
        response
            .await
            .map_err(|_| "Everything IPC owner 已停止".to_string())?
    }

    async fn search(
        &self,
        query: String,
        offset: u32,
        limit: u32,
        options: SearchOptions,
    ) -> Result<RawSearchResponse, String> {
        let (reply, response) = oneshot::channel();
        self.enqueue(OwnerRequest::Search {
            query,
            offset,
            limit,
            options,
            reply,
        })?;
        tokio::time::timeout(Duration::from_secs(6), response)
            .await
            .map_err(|_| "Everything 查询超时".to_string())?
            .map_err(|_| "Everything IPC owner 已停止".to_string())?
    }

    fn shutdown(&self) {
        let sender = self.sender.lock().take();
        if let Some(sender) = sender {
            // The producer side is singular after shutdown begins. If a full
            // queue races with shutdown, dropping it makes `recv` drain the
            // bounded work and then terminate without an orphan thread.
            let _ = sender.try_send(OwnerRequest::Shutdown);
        }
    }

    async fn wait_for_shutdown(&self) {
        let thread = self.thread.lock().take();
        if let Some(thread) = thread {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }

    fn enqueue(&self, request: OwnerRequest) -> Result<(), String> {
        let sender = self
            .sender
            .lock()
            .clone()
            .ok_or_else(|| "Everything IPC owner 已停止".to_string())?;
        sender.try_send(request).map_err(|error| match error {
            TrySendError::Full(_) => "Everything 查询队列繁忙，请重试".to_string(),
            TrySendError::Disconnected(_) => "Everything IPC owner 已停止".to_string(),
        })
    }
}

#[derive(Clone)]
pub struct EverythingSearchService {
    owner: Arc<EverythingOwner>,
    operation_lock: Arc<Mutex<()>>,
    state: Arc<RwLock<EverythingStatus>>,
    cleanup_warning: Arc<Option<String>>,
    sequence: Arc<AtomicU64>,
    initialized: Arc<AtomicBool>,
    last_launch_attempt: Arc<ParkingMutex<Option<Instant>>>,
    initialization_task: Arc<ParkingMutex<Option<JoinHandle<()>>>>,
    #[cfg(feature = "desktop")]
    status_app: Arc<ParkingMutex<Option<tauri::AppHandle>>>,
}

impl EverythingSearchService {
    pub fn new(app_data: &Path) -> AppResult<Self> {
        let cleanup_warning = cleanup_legacy_index_data(app_data).err();
        let status = default_status(cleanup_warning.clone());
        Ok(Self {
            owner: Arc::new(EverythingOwner::new().map_err(|_| {
                AppErrorDto::new("everything.owner_start_failed", "无法初始化 Everything IPC")
            })?),
            operation_lock: Arc::new(Mutex::new(())),
            state: Arc::new(RwLock::new(status)),
            cleanup_warning: Arc::new(cleanup_warning),
            sequence: Arc::new(AtomicU64::new(0)),
            initialized: Arc::new(AtomicBool::new(false)),
            last_launch_attempt: Arc::new(ParkingMutex::new(None)),
            initialization_task: Arc::new(ParkingMutex::new(None)),
            #[cfg(feature = "desktop")]
            status_app: Arc::new(ParkingMutex::new(None)),
        })
    }

    #[cfg(feature = "desktop")]
    pub fn set_app_handle(&self, app: tauri::AppHandle) {
        *self.status_app.lock() = Some(app);
    }

    pub fn start_initialization(&self) {
        if self.initialized.swap(true, Ordering::AcqRel) {
            return;
        }
        let service = self.clone();
        let task = tauri::async_runtime::spawn(async move {
            let _ = service.refresh(true).await;
        });
        *self.initialization_task.lock() = Some(task);
    }

    pub async fn status(&self) -> EverythingStatus {
        self.state.read().clone()
    }

    /// Re-probe the client without creating a new Everything process. This is
    /// used after the window regains focus so an externally stopped client is
    /// surfaced promptly, while the user retains control over a retry.
    pub async fn recheck(&self) -> AppResult<EverythingStatus> {
        // Focus/status reads must not queue behind a 30-second initialization
        // or an active search. The owner already emits the resulting snapshot.
        match self.operation_lock.try_lock() {
            Ok(operation) => self.refresh_locked(false, operation).await,
            Err(_) => Ok(self.status().await),
        }
    }

    pub async fn retry(&self) -> AppResult<EverythingStatus> {
        self.refresh(true).await
    }

    pub async fn open_download_page(&self) -> AppResult<()> {
        self.owner.open_download_page().await.map_err(|_| {
            AppErrorDto::new(
                "everything.download_open_failed",
                "无法打开 Everything 官方下载页",
            )
        })
    }

    pub async fn search(
        &self,
        request: SearchEverythingFilesRequest,
        available_drive_ids: Vec<String>,
    ) -> AppResult<FileSearchResponse> {
        validate_search_request(&request, &available_drive_ids)?;
        if !self.status().await.can_search {
            self.refresh(true).await?;
        }
        if !self.status().await.can_search {
            return Err(AppErrorDto::new(
                "EVERYTHING_NOT_READY",
                "Everything 尚未就绪，请完成安装或稍后重试",
            )
            .retryable());
        }

        let _operation = self.operation_lock.lock().await;
        // An empty UI selection means all local drives known by the backend;
        // it must not expand to arbitrary Everything locations such as ETP or
        // network entries. The filter is query scoping only, never an access
        // control decision.
        let effective_drive_ids = if request.drive_ids.is_empty() {
            available_drive_ids
        } else {
            request.drive_ids.clone()
        };
        let query = scoped_query(&request.query, &effective_drive_ids);
        let query = with_file_type_filter(query, request.file_type.as_ref());
        let started = Instant::now();
        let page_size = request.limit.min(MAX_SEARCH_PAGE_SIZE) as u32;
        let offset = u32::try_from(request.offset).map_err(|_| {
            AppErrorDto::new(
                "everything.offset_invalid",
                "搜索位置超出 Everything 支持范围",
            )
            .with_field("offset")
        })?;
        let response = self
            .owner
            .search(
                query,
                offset,
                page_size,
                SearchOptions {
                    regex: request.regex,
                    match_case: request.match_case,
                },
            )
            .await
            .map_err(|error| {
                self.mark_ipc_lost(&error);
                if error.contains("超时") {
                    AppErrorDto::new("EVERYTHING_QUERY_TIMEOUT", "Everything 查询超时，请重试")
                        .retryable()
                } else {
                    AppErrorDto::new("EVERYTHING_IPC_LOST", "Everything IPC 连接已断开").retryable()
                }
            })?;
        Ok(to_search_response(response, started.elapsed()))
    }

    pub fn shutdown(&self) {
        // Everything is an external user-installed service.  We intentionally
        // do not send an exit command; only this app's initialization task is
        // awaited by AppState during shutdown.
        self.owner.shutdown();
    }

    pub async fn wait_for_shutdown(&self) {
        let task = self.initialization_task.lock().take();
        if let Some(task) = task {
            let _ = task.await;
        }
        self.owner.wait_for_shutdown().await;
    }

    async fn refresh(&self, allow_launch: bool) -> AppResult<EverythingStatus> {
        let operation = self.operation_lock.lock().await;
        self.refresh_locked(allow_launch, operation).await
    }

    async fn refresh_locked(
        &self,
        allow_launch: bool,
        _operation: tokio::sync::MutexGuard<'_, ()>,
    ) -> AppResult<EverythingStatus> {
        self.set_status(status_with(
            EverythingAvailability::Checking,
            EverythingServiceState::Unknown,
            EverythingTransport::None,
            None,
            true,
            None,
            self.cleanup_warning.as_ref().clone(),
        ));
        let mut inspection = self.inspect().await?;
        if let Some(status) = self.status_from_inspection(&inspection)?
            && (status.availability != EverythingAvailability::DatabaseLoading || !allow_launch)
        {
            return Ok(status);
        }
        let Installation::Trusted(path) = inspection.installation else {
            unreachable!("non-launchable installations return a status")
        };
        if !allow_launch {
            let status = status_with(
                EverythingAvailability::ClientStopped,
                inspection.service_state,
                EverythingTransport::None,
                None,
                true,
                Some("已检测到 Everything，但客户端未运行".to_string()),
                self.cleanup_warning.as_ref().clone(),
            );
            self.set_status(status.clone());
            return Ok(status);
        }
        {
            let last_attempt = self.last_launch_attempt.lock();
            if last_attempt.is_some_and(|time| time.elapsed() < LAUNCH_COOLDOWN) {
                let status = status_with(
                    EverythingAvailability::Starting,
                    inspection.service_state,
                    EverythingTransport::None,
                    None,
                    true,
                    Some("Everything 正在启动，请稍候".to_string()),
                    self.cleanup_warning.as_ref().clone(),
                );
                self.set_status(status.clone());
                return Ok(status);
            }
        }
        self.set_status(status_with(
            EverythingAvailability::Starting,
            inspection.service_state,
            EverythingTransport::None,
            None,
            true,
            Some("正在启动已安装的 Everything".to_string()),
            self.cleanup_warning.as_ref().clone(),
        ));
        self.owner.launch(path).await.map_err(|_| {
            AppErrorDto::new("everything.start_failed", "无法启动受信任的 Everything").retryable()
        })?;
        *self.last_launch_attempt.lock() = Some(Instant::now());

        let deadline = Instant::now() + STARTUP_TIMEOUT;
        let mut delay_index = 0usize;
        loop {
            let delay = STARTUP_RETRY_DELAYS[delay_index.min(STARTUP_RETRY_DELAYS.len() - 1)];
            delay_index = delay_index.saturating_add(1);
            tokio::time::sleep(delay).await;
            inspection = self.inspect().await?;
            if let Some(status) = self.status_from_inspection(&inspection)?
                && status.availability != EverythingAvailability::DatabaseLoading
            {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                let status = status_with(
                    EverythingAvailability::UnsupportedEdition,
                    inspection.service_state,
                    EverythingTransport::None,
                    None,
                    true,
                    Some(
                        "Everything 未提供可用 IPC；请安装正式版 Everything（Lite 版不受支持）"
                            .to_string(),
                    ),
                    self.cleanup_warning.as_ref().clone(),
                );
                self.set_status(status.clone());
                return Ok(status);
            }
        }
    }

    async fn inspect(&self) -> AppResult<Inspection> {
        self.owner.inspect().await.map_err(|_| {
            AppErrorDto::new("everything.inspect_failed", "无法检测 Everything 状态").retryable()
        })
    }

    fn status_from_inspection(
        &self,
        inspection: &Inspection,
    ) -> AppResult<Option<EverythingStatus>> {
        if inspection
            .client_error
            .as_deref()
            .is_some_and(|error| error.contains("签名") || error.contains("受信任"))
        {
            let status = status_with(
                EverythingAvailability::UntrustedInstallation,
                inspection.service_state,
                EverythingTransport::None,
                None,
                true,
                Some("检测到的 Everything IPC 进程未通过签名验证".to_string()),
                self.cleanup_warning.as_ref().clone(),
            );
            self.set_status(status.clone());
            return Ok(Some(status));
        }
        if let Some(client) = &inspection.client {
            if !is_supported_version(&client.version) {
                let status = status_with(
                    EverythingAvailability::UnsupportedVersion,
                    inspection.service_state,
                    client.transport,
                    Some(client.version.clone()),
                    true,
                    Some("需要正式版 Everything 1.4.1 或更高版本".to_string()),
                    self.cleanup_warning.as_ref().clone(),
                );
                self.set_status(status.clone());
                return Ok(Some(status));
            }
            let availability = if client.database_loaded {
                EverythingAvailability::Ready
            } else {
                EverythingAvailability::DatabaseLoading
            };
            let status = status_with(
                availability,
                inspection.service_state,
                client.transport,
                Some(client.version.clone()),
                !client.database_loaded,
                (!client.database_loaded).then(|| "Everything 正在载入数据库".to_string()),
                self.cleanup_warning.as_ref().clone(),
            );
            self.set_status(status.clone());
            return Ok(Some(status));
        }
        match &inspection.installation {
            Installation::Missing => {
                let status = status_with(
                    EverythingAvailability::NotInstalled,
                    inspection.service_state,
                    EverythingTransport::None,
                    None,
                    true,
                    Some("未检测到受支持的 Everything 安装".to_string()),
                    self.cleanup_warning.as_ref().clone(),
                );
                self.set_status(status.clone());
                Ok(Some(status))
            }
            Installation::Untrusted => {
                let status = status_with(
                    EverythingAvailability::UntrustedInstallation,
                    inspection.service_state,
                    EverythingTransport::None,
                    None,
                    true,
                    Some("已检测到 Everything，但签名或发布者验证失败".to_string()),
                    self.cleanup_warning.as_ref().clone(),
                );
                self.set_status(status.clone());
                Ok(Some(status))
            }
            Installation::Trusted(_) => Ok(None),
        }
    }

    fn set_status(&self, status: EverythingStatus) {
        let changed = *self.state.read() != status;
        if !changed {
            return;
        }
        *self.state.write() = status.clone();
        let sequence = self.sequence.fetch_add(1, Ordering::AcqRel) + 1;
        #[cfg(feature = "desktop")]
        if let Some(app) = self.status_app.lock().clone() {
            use tauri_specta::Event;
            let _ = EverythingStatusChanged { sequence, status }.emit(&app);
        }
        #[cfg(not(feature = "desktop"))]
        let _ = (sequence, status);
    }

    fn mark_ipc_lost(&self, detail: &str) {
        self.set_status(status_with(
            EverythingAvailability::ClientStopped,
            self.state.read().service_state,
            EverythingTransport::None,
            None,
            true,
            Some(format!("Everything IPC 已断开：{detail}")),
            self.cleanup_warning.as_ref().clone(),
        ));
    }
}

fn default_status(cleanup_warning: Option<String>) -> EverythingStatus {
    status_with(
        EverythingAvailability::Checking,
        EverythingServiceState::Unknown,
        EverythingTransport::None,
        None,
        true,
        None,
        cleanup_warning,
    )
}

fn status_with(
    availability: EverythingAvailability,
    service_state: EverythingServiceState,
    transport: EverythingTransport,
    version: Option<String>,
    can_retry: bool,
    message: Option<String>,
    cleanup_warning: Option<String>,
) -> EverythingStatus {
    EverythingStatus {
        availability,
        service_state,
        transport,
        version,
        can_search: availability == EverythingAvailability::Ready,
        can_retry,
        cleanup_warning,
        message,
    }
}

fn is_supported_version(version: &str) -> bool {
    let mut parts = version.split('.');
    let major = parts.next().and_then(|part| part.parse::<u32>().ok());
    let minor = parts.next().and_then(|part| part.parse::<u32>().ok());
    let revision = parts.next().and_then(|part| part.parse::<u32>().ok());
    match (major, minor, revision) {
        (Some(major), _, _) if major > 1 => true,
        (Some(1), Some(minor), _) if minor > 4 => true,
        (Some(1), Some(4), Some(revision)) if revision >= 1 => true,
        _ => false,
    }
}

fn validate_search_request(
    request: &SearchEverythingFilesRequest,
    available_drive_ids: &[String],
) -> AppResult<()> {
    if request.query.trim().is_empty() {
        return Err(
            AppErrorDto::new("everything.query_invalid", "请输入至少 1 个字符").with_field("query"),
        );
    }
    if request.query.encode_utf16().count() > MAX_QUERY_UTF16_UNITS || request.query.contains('\0')
    {
        return Err(
            AppErrorDto::new("everything.query_invalid", "搜索关键词无效或过长")
                .with_field("query"),
        );
    }
    if request.regex && request.file_type.is_some() {
        return Err(AppErrorDto::new(
            "everything.filter_conflict",
            "正则表达式不能与文件类型过滤同时启用",
        )
        .with_field("fileType"));
    }
    if request.limit == 0 || request.limit > MAX_SEARCH_PAGE_SIZE {
        return Err(AppErrorDto::new(
            "everything.limit_invalid",
            "单页搜索结果必须在 1 到 256 条之间",
        )
        .with_field("limit"));
    }
    let available = available_drive_ids
        .iter()
        .map(|id| id.to_ascii_uppercase())
        .collect::<HashSet<_>>();
    if request.drive_ids.iter().any(|id| {
        id.len() != 1
            || !id.as_bytes()[0].is_ascii_alphabetic()
            || !available.contains(&id.to_ascii_uppercase())
    }) {
        return Err(
            AppErrorDto::new("everything.drive_invalid", "搜索盘符不存在或当前不可用")
                .with_field("driveIds"),
        );
    }
    Ok(())
}

fn scoped_query(query: &str, drive_ids: &[String]) -> String {
    if drive_ids.is_empty() {
        return query.trim().to_string();
    }
    let drives = drive_ids
        .iter()
        .map(|id| format!("{}:", id.to_ascii_uppercase()))
        .collect::<Vec<_>>()
        .join("|");
    format!("<{drives}> {}", query.trim())
}

fn with_file_type_filter(query: String, file_type: Option<&EverythingFileType>) -> String {
    match file_type {
        None => query,
        Some(kind) => format!("{query} ext:{}", file_extensions(kind)),
    }
}

pub(crate) fn file_extensions(file_type: &EverythingFileType) -> &'static str {
    match file_type {
        EverythingFileType::Document => "doc;docx;odt;pdf;rtf;txt;md;xls;xlsx;ods;csv;ppt;pptx;odp",
        EverythingFileType::Image => "jpg;jpeg;png;gif;bmp;webp;svg;ico;tif;tiff;heic;avif",
        EverythingFileType::Audio => "mp3;wav;flac;aac;m4a;ogg;wma;opus",
        EverythingFileType::Video => "mp4;mkv;avi;mov;wmv;webm;m4v;mpeg;mpg",
        EverythingFileType::Code => {
            "c;h;cpp;hpp;cs;java;kt;kts;go;rs;py;js;jsx;ts;tsx;vue;svelte;html;htm;css;scss;less;json;yaml;yml;toml;xml;sql;sh;ps1;bat;cmd"
        }
        EverythingFileType::Archive => "zip;7z;rar;tar;gz;bz2;xz;tgz",
        EverythingFileType::Executable => "exe;msi;com;scr;appx;msix",
    }
}

fn to_search_response(response: RawSearchResponse, elapsed: Duration) -> FileSearchResponse {
    let items = response
        .results
        .into_iter()
        .map(|result| FileSearchResult {
            drive_id: result.drive_id,
            name: result.name,
            display_path: result.display_path,
            parent_path: result.parent_path,
            is_directory: result.is_directory,
            is_symlink: result.is_symlink,
            size_bytes: result.size_bytes,
            modified_at: result.modified_at,
        })
        .collect::<Vec<_>>();
    let has_more = response.offset.saturating_add(items.len() as u64) < response.total_count;
    FileSearchResponse {
        request_id: uuid::Uuid::new_v4().to_string(),
        partial: false,
        total_count: response.total_count,
        offset: response.offset,
        has_more,
        items,
        elapsed_ms: i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
    }
}

fn cleanup_legacy_index_data(app_data: &Path) -> Result<(), String> {
    let targets = [
        app_data.join("file-index-v3"),
        app_data.join("file-search-index.sqlite3"),
        app_data.join("file-search-index.sqlite3-wal"),
        app_data.join("file-search-index.sqlite3-shm"),
    ];
    for target in targets {
        let parent = target
            .parent()
            .ok_or_else(|| "旧索引数据路径无效".to_string())?;
        if parent != app_data {
            return Err("旧索引数据路径超出应用数据目录".to_string());
        }
        let metadata = match std::fs::symlink_metadata(&target) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("无法检查旧文件索引数据".to_string()),
        };
        if is_reparse_or_symlink(&metadata) {
            std::fs::remove_file(&target)
                .or_else(|_| std::fs::remove_dir(&target))
                .map_err(|_| "无法删除旧索引链接".to_string())?;
        } else if metadata.is_dir() {
            std::fs::remove_dir_all(&target).map_err(|_| "无法删除旧文件索引目录".to_string())?;
        } else {
            std::fs::remove_file(&target).map_err(|_| "无法删除旧文件索引数据库".to_string())?;
        }
    }
    Ok(())
}

fn is_reparse_or_symlink(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        metadata.file_attributes() & 0x0000_0400 != 0
    }
    #[cfg(not(windows))]
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn focus_recheck_returns_snapshot_instead_of_queuing_behind_initialization() {
        let directory = tempfile::tempdir().expect("test app data");
        let service = EverythingSearchService::new(directory.path()).expect("service");
        let expected = service.status().await;
        let operation = service.operation_lock.lock().await;
        let snapshot = tokio::time::timeout(Duration::from_millis(50), service.recheck())
            .await
            .expect("nonblocking status")
            .expect("snapshot");
        assert_eq!(snapshot, expected);
        assert_eq!(service.sequence.load(Ordering::Acquire), 0);
        drop(operation);
        service.shutdown();
        service.wait_for_shutdown().await;
    }

    fn search_request(query: &str) -> SearchEverythingFilesRequest {
        SearchEverythingFilesRequest {
            query: query.to_string(),
            drive_ids: vec!["c".to_string()],
            regex: false,
            match_case: false,
            file_type: None,
            limit: 256,
            offset: 0,
        }
    }

    #[test]
    fn accepts_supported_versions() {
        assert!(is_supported_version("1.4.1.1026"));
        assert!(is_supported_version("1.5.0.0"));
        assert!(!is_supported_version("1.4.0.1026"));
        assert!(!is_supported_version("1.3.4.0"));
        assert!(!is_supported_version("not-a-version"));
    }

    #[test]
    fn validates_search_boundaries_and_drives() {
        assert!(validate_search_request(&search_request("报告"), &["C".to_string()]).is_ok());
        assert!(validate_search_request(&search_request("x"), &["D".to_string()]).is_err());

        let mut too_long = search_request(&"a".repeat(MAX_QUERY_UTF16_UNITS + 1));
        assert!(validate_search_request(&too_long, &["C".to_string()]).is_err());
        too_long = search_request("valid");
        too_long.limit = MAX_SEARCH_PAGE_SIZE + 1;
        assert!(validate_search_request(&too_long, &["C".to_string()]).is_err());
    }

    #[test]
    fn scopes_multiple_drives_without_changing_everything_syntax() {
        assert_eq!(scoped_query(" report ", &[]), "report");
        assert_eq!(
            scoped_query("report", &["c".to_string(), "D".to_string()]),
            "<C:|D:> report"
        );
    }

    #[test]
    fn adds_only_trusted_extension_filters() {
        assert_eq!(
            with_file_type_filter("report".to_string(), Some(&EverythingFileType::Document)),
            "report ext:doc;docx;odt;pdf;rtf;txt;md;xls;xlsx;ods;csv;ppt;pptx;odp"
        );
        assert_eq!(with_file_type_filter("report".to_string(), None), "report");
    }

    #[test]
    fn rejects_combined_regex_and_file_type_filter() {
        let mut request = search_request("report.*");
        request.regex = true;
        request.file_type = Some(EverythingFileType::Document);
        assert!(validate_search_request(&request, &["C".to_string()]).is_err());
    }

    #[test]
    fn legacy_cleanup_is_exact_and_idempotent() {
        let temp = tempfile::tempdir().expect("temporary app data");
        let app_data = temp.path();
        std::fs::create_dir(app_data.join("file-index-v3")).expect("legacy directory");
        std::fs::write(app_data.join("file-index-v3").join("index.bin"), b"old")
            .expect("legacy index file");
        for name in [
            "file-search-index.sqlite3",
            "file-search-index.sqlite3-wal",
            "file-search-index.sqlite3-shm",
        ] {
            std::fs::write(app_data.join(name), b"old").expect("legacy database file");
        }
        std::fs::write(app_data.join("tools-desktop.sqlite3"), b"keep")
            .expect("application database");

        cleanup_legacy_index_data(app_data).expect("first cleanup");
        cleanup_legacy_index_data(app_data).expect("idempotent cleanup");

        assert!(!app_data.join("file-index-v3").exists());
        assert!(app_data.join("tools-desktop.sqlite3").exists());
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_unlinks_a_symlink_without_following_it() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().expect("temporary app data");
        let outside = tempfile::tempdir().expect("outside target");
        std::fs::write(outside.path().join("must-remain"), b"keep").expect("outside file");
        symlink(outside.path(), temp.path().join("file-index-v3")).expect("legacy link");

        cleanup_legacy_index_data(temp.path()).expect("cleanup link");

        assert!(outside.path().join("must-remain").exists());
        assert!(!temp.path().join("file-index-v3").exists());
    }
}
