use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use chrono::Utc;
use parking_lot::Mutex;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use super::classifier::{classify_process, is_http_candidate, preferred_scheme};
use super::domain::{
    ApplicationIcon, ConflictOwner, ListPortProcessesRequest, OpenLocalServiceRequest,
    OpenProcessLocationRequest, PortConflict, PortProcessRow, PortProcessSnapshot,
    PortProcessSummary, ProbeState, ProcessActions, ProcessStopPreview, ProcessStopPreviewRequest,
    ServiceProbe, SetPortDevelopmentMarkerRequest, SourceHealth, SourceHealthState, StopMode,
    StopProcessRequest, SystemSourceKind, TransportProtocol,
};
use super::model::{CachedSource, ListenerRecord, ProcessRecord, SourceCollection};
use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::platform::windows::port_processes as windows_platform;
use crate::infrastructure::port_marker_repository::PortMarkerRepository;
use crate::modules::terminal::TerminalService;
use crate::tasks::{TaskRegistry, TaskState};

const WINDOWS_REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const EXTERNAL_REFRESH_INTERVAL: Duration = Duration::from_secs(10);
const STALE_SOURCE_RETENTION: Duration = Duration::from_secs(30);
#[cfg(windows)]
const EXTERNAL_COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
const EXTERNAL_SOURCE_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_millis(800);
const PROBE_TARGET_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_SUCCESS_CACHE_TTL: Duration = Duration::from_secs(5);
const PROBE_FAILURE_CACHE_TTL: Duration = Duration::from_secs(30);
const PROBE_QUEUE_CAPACITY: usize = 64;
const PROBE_CONCURRENCY: usize = 4;
const MAX_PROBE_CACHE_ENTRIES: usize = MAX_ROWS;
const MAX_CACHED_PROCESSES: usize = 16_384;
const MAX_ROWS: usize = 4_096;
#[cfg(windows)]
const MAX_WSL_DISTROS: usize = 8;
#[cfg(any(windows, test))]
const MAX_DOCKER_CONTAINERS: usize = 512;
#[cfg(windows)]
const MAX_WSL_OUTPUT: usize = 2 * 1024 * 1024;
#[cfg(windows)]
const MAX_DOCKER_OUTPUT: usize = 1024 * 1024;
#[cfg(any(windows, test))]
const MAX_COMMAND_BYTES: usize = 8 * 1024;

#[derive(Clone)]
pub struct PortProcessService {
    inner: Arc<PortProcessServiceInner>,
}

struct PortProcessServiceInner {
    cache: Mutex<ServiceCache>,
    process_sample_cache: Mutex<windows_platform::ProcessSampleCache>,
    previous_push: tokio::sync::Mutex<Option<PortProcessSnapshot>>,
    refresh_lock: tokio::sync::Mutex<()>,
    terminal: TerminalService,
    markers: PortMarkerRepository,
    blocking_slots: Arc<tokio::sync::Semaphore>,
    external_slots: Arc<tokio::sync::Semaphore>,
    active_external_operations: AtomicUsize,
    external_idle: Notify,
    probes: ProbeCoordinator,
    cancellation: CancellationToken,
    shutting_down: AtomicBool,
    startup_snapshot: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

struct ServiceCache {
    windows: CachedSource,
    wsl: CachedSource,
    docker: CachedSource,
    revision: u64,
    rows_by_id: HashMap<String, PortProcessRow>,
}

impl Default for ServiceCache {
    fn default() -> Self {
        Self {
            windows: CachedSource::empty(SystemSourceKind::Windows, "Windows"),
            wsl: CachedSource::empty(SystemSourceKind::Wsl, "WSL"),
            docker: CachedSource::empty(SystemSourceKind::Docker, "Docker"),
            revision: 0,
            rows_by_id: HashMap::new(),
        }
    }
}

impl PortProcessService {
    pub fn new(
        terminal: TerminalService,
        blocking_slots: Arc<tokio::sync::Semaphore>,
        markers: PortMarkerRepository,
    ) -> AppResult<Self> {
        let cancellation = CancellationToken::new();
        let probes = ProbeCoordinator::new(cancellation.child_token())?;
        #[cfg(windows)]
        let process_sample_cache = windows_platform::ProcessSampleCache::default();
        #[cfg(not(windows))]
        let process_sample_cache = windows_platform::ProcessSampleCache;
        Ok(Self {
            inner: Arc::new(PortProcessServiceInner {
                cache: Mutex::new(ServiceCache::default()),
                process_sample_cache: Mutex::new(process_sample_cache),
                previous_push: Default::default(),
                refresh_lock: tokio::sync::Mutex::new(()),
                terminal,
                markers,
                blocking_slots,
                external_slots: Arc::new(tokio::sync::Semaphore::new(2)),
                active_external_operations: AtomicUsize::new(0),
                external_idle: Notify::new(),
                probes,
                cancellation,
                shutting_down: AtomicBool::new(false),
                startup_snapshot: Mutex::new(None),
            }),
        })
    }

    fn start_initial_snapshot(
        &self,
        tasks: &TaskRegistry,
    ) -> Option<tokio::sync::oneshot::Receiver<AppResult<PortProcessSnapshot>>> {
        let mut startup = self.inner.startup_snapshot.lock();
        if startup.is_some() || self.inner.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        let (publish, snapshot) = tokio::sync::oneshot::channel();
        let service = self.clone();
        let tasks = tasks.clone();
        let registration = tasks.register("main", "port-processes-startup");
        *startup = Some(tauri::async_runtime::spawn(async move {
            let started = Instant::now();
            tasks.set_state(&registration.id, TaskState::Running);
            let result = service.collect_snapshot(false, true).await;
            let cancelled = service.inner.cancellation.is_cancelled()
                || registration.cancellation.is_cancelled();
            let succeeded = result.is_ok();
            tracing::info!(target: "app::performance", stage = "port_process_startup_snapshot",
                task_id = %registration.id, duration_ms = started.elapsed().as_millis() as u64,
                succeeded = succeeded && !cancelled, "initial port/process snapshot");
            let _ = publish.send(result);
            #[cfg(windows)]
            if !cancelled {
                service.prime_gpu().await;
            }
            let state = if service.inner.cancellation.is_cancelled()
                || registration.cancellation.is_cancelled()
            {
                TaskState::Cancelled
            } else if succeeded {
                TaskState::Completed
            } else {
                TaskState::Failed
            };
            tasks.set_state(&registration.id, state);
            tasks.remove(&registration.id);
        }));
        Some(snapshot)
    }

    #[cfg(windows)]
    async fn prime_gpu(&self) {
        let inner = self.inner.clone();
        let Ok(permit) = (tokio::select! {
            _ = inner.cancellation.cancelled() => return,
            permit = inner.blocking_slots.clone().acquire_owned() => permit,
        }) else {
            return;
        };
        if let Err(error) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut cache = inner.process_sample_cache.lock();
            let started = Instant::now();
            if !inner.shutting_down.load(Ordering::Acquire) && cache.prime_gpu() {
                tracing::info!(target: "app::performance", stage = "port_gpu_baseline",
                    duration_ms = started.elapsed().as_millis() as u64, "GPU baseline");
            }
            if inner.shutting_down.load(Ordering::Acquire) {
                cache.clear();
            }
        })
        .await
        {
            tracing::warn!(%error, "GPU baseline worker failed");
        }
    }

    pub async fn changes(
        &self,
        revision: Option<u64>,
        tasks: &TaskRegistry,
    ) -> AppResult<super::domain::PortProcessChanges> {
        let mut previous = self.inner.previous_push.lock().await;
        let mut snapshot = if let Some(initial) = self.start_initial_snapshot(tasks) {
            initial.await.map_err(|_| {
                AppErrorDto::new(
                    "system.snapshot_interrupted",
                    "进程快照采集中断，请刷新重试",
                )
                .retryable()
            })??
        } else {
            self.list(ListPortProcessesRequest {
                force_refresh: false,
            })
            .await?
        };
        let mut usage = HashMap::new();
        let mut order = Vec::new();
        let mut icon_keys = Vec::new();
        let mut base = None;
        let last = previous.replace(snapshot.clone());
        if let Some(last) = last.filter(|v| Some(v.revision) == revision) {
            base = revision;
            let mut rows: HashMap<_, _> = last
                .rows
                .into_iter()
                .map(|row| (row.row_id.clone(), row))
                .collect();
            snapshot.rows.retain(|row| {
                order.push(row.row_id.clone());
                if let Some(old) = rows.get_mut(&row.row_id) {
                    let changed = old.usage != row.usage;
                    old.usage = row.usage;
                    if *old == *row {
                        if changed {
                            usage.insert(row.row_id.clone(), row.usage);
                        }
                        return false;
                    }
                }
                true
            });
            let icons: HashMap<_, _> = last
                .application_icons
                .into_iter()
                .map(|i| (i.key, i.data_url))
                .collect();
            snapshot.application_icons.retain(|icon| {
                icon_keys.push(icon.key.clone());
                icons.get(&icon.key) != Some(&icon.data_url)
            });
        }
        Ok(super::domain::PortProcessChanges {
            base,
            order,
            usage,
            icon_keys,
            snapshot,
        })
    }

    pub async fn list(&self, request: ListPortProcessesRequest) -> AppResult<PortProcessSnapshot> {
        self.collect_snapshot(request.force_refresh, false).await
    }

    async fn collect_snapshot(
        &self,
        force: bool,
        defer_gpu_baseline: bool,
    ) -> AppResult<PortProcessSnapshot> {
        self.ensure_running()?;
        let now = Instant::now();
        let (refresh_windows, refresh_external) = {
            let cache = self.inner.cache.lock();
            (
                force || source_expired(&cache.windows, now, WINDOWS_REFRESH_INTERVAL),
                force
                    || source_expired(&cache.wsl, now, EXTERNAL_REFRESH_INTERVAL)
                    || source_expired(&cache.docker, now, EXTERNAL_REFRESH_INTERVAL),
            )
        };
        if refresh_windows || refresh_external {
            let _refresh_guard = self.inner.refresh_lock.lock().await;
            self.ensure_running()?;
            self.refresh_if_needed(force, defer_gpu_baseline).await;
        }
        Ok(self.build_snapshot())
    }

    pub async fn set_development_marker(
        &self,
        request: SetPortDevelopmentMarkerRequest,
    ) -> AppResult<PortProcessSnapshot> {
        self.ensure_running()?;
        let repository = self.inner.markers.clone();
        let permit = self
            .inner
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("system.shutting_down", "应用正在退出"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            repository.set_marked(request.port, request.marked)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "development port marker worker failed");
            AppErrorDto::new("storage.write_failed", "开发端口标记线程异常退出")
        })??;
        Ok(self.build_snapshot())
    }

    pub async fn preview_stop(
        &self,
        request: ProcessStopPreviewRequest,
    ) -> AppResult<ProcessStopPreview> {
        self.ensure_running()?;
        let row = self.cached_row(&request.row_id)?;
        ensure_action_supported(&row, request.mode)?;
        let descendant_count = match row.source_kind {
            SystemSourceKind::Windows => {
                let pid = row.pid.ok_or_else(|| {
                    AppErrorDto::new("system.target_stale", "目标进程没有可用 PID")
                })?;
                let fingerprint = row.process_fingerprint.clone();
                let tree = matches!(request.mode, StopMode::ForceTree);
                let permit = self
                    .inner
                    .blocking_slots
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| AppErrorDto::new("system.shutting_down", "应用正在退出"))?;
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    windows_platform::validate_target(pid, &fingerprint)?;
                    Ok::<u32, AppErrorDto>(if tree {
                        windows_platform::descendant_count(pid)
                    } else {
                        0
                    })
                })
                .await
                .map_err(|error| {
                    tracing::error!(%error, "process stop preview worker failed");
                    AppErrorDto::new("system.preview_failed", "停止预检线程异常退出")
                })??
            }
            SystemSourceKind::Wsl => self.preview_wsl(&row).await?,
            SystemSourceKind::Docker => {
                self.validate_docker_target(&row).await?;
                0
            }
        };
        let strategy = strategy_label(&row, request.mode);
        let warning = stop_warning(&row, request.mode, descendant_count);
        Ok(ProcessStopPreview {
            row_id: row.row_id,
            process_fingerprint: row.process_fingerprint,
            mode: request.mode,
            process_name: row.process_name,
            source_label: row.source_label,
            project_path: row.project_path,
            affected_ports: row.related_ports,
            descendant_count,
            strategy,
            warning,
        })
    }

    pub async fn stop(&self, request: StopProcessRequest) -> AppResult<EmptyResponse> {
        self.ensure_running()?;
        let row = self.cached_row(&request.row_id)?;
        if row.process_fingerprint != request.process_fingerprint {
            return Err(AppErrorDto::new(
                "system.target_stale",
                "进程信息已经变化，请刷新后重试",
            ));
        }
        ensure_action_supported(&row, request.mode)?;
        match row.source_kind {
            SystemSourceKind::Windows => {
                let pid = row.pid.ok_or_else(|| {
                    AppErrorDto::new("system.target_stale", "目标进程没有可用 PID")
                })?;
                let fingerprint = row.process_fingerprint.clone();
                let mode = request.mode;
                let terminal = self.inner.terminal.clone();
                let permit = self
                    .inner
                    .blocking_slots
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| AppErrorDto::new("system.shutting_down", "应用正在退出"))?;
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    match mode {
                        StopMode::Graceful => {
                            windows_platform::validate_target(pid, &fingerprint)?;
                            if !terminal.interrupt_process(pid)? {
                                windows_platform::request_close(pid, &fingerprint)?;
                            }
                        }
                        StopMode::Force => windows_platform::terminate(pid, &fingerprint, false)?,
                        StopMode::ForceTree => {
                            windows_platform::terminate(pid, &fingerprint, true)?
                        }
                    }
                    Ok::<(), AppErrorDto>(())
                })
                .await
                .map_err(|error| {
                    tracing::error!(%error, "process stop worker failed");
                    AppErrorDto::new("system.stop_failed", "停止进程线程异常退出")
                })??;
            }
            SystemSourceKind::Wsl => {
                self.stop_wsl(&row, request.mode).await?;
            }
            SystemSourceKind::Docker => {
                self.stop_docker(&row, request.mode).await?;
            }
        }
        self.expire_source(row.source_kind);
        Ok(EmptyResponse { ok: true })
    }

    pub async fn open_process_location(
        &self,
        request: OpenProcessLocationRequest,
    ) -> AppResult<EmptyResponse> {
        self.ensure_running()?;
        let row = self.cached_row(&request.row_id)?;
        if row.process_fingerprint != request.process_fingerprint {
            return Err(AppErrorDto::new(
                "system.target_stale",
                "进程已变化，请刷新后重试",
            ));
        }
        let (SystemSourceKind::Windows, Some(pid), Some(path)) =
            (row.source_kind, row.pid, row.executable_path)
        else {
            return Err(AppErrorDto::new(
                "system.location_unavailable",
                "此进程没有可访问的本机文件位置",
            ));
        };
        let permit = self
            .inner
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("system.shutting_down", "应用正在退出"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            windows_platform::reveal_executable(pid, &row.process_fingerprint, &path)
        })
        .await
        .map_err(|_| AppErrorDto::new("system.location_failed", "打开文件位置失败"))??;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn open_local_service(
        &self,
        request: OpenLocalServiceRequest,
    ) -> AppResult<EmptyResponse> {
        self.ensure_running()?;
        let row = self.cached_row(&request.row_id)?;
        let url = row.local_url.ok_or_else(|| {
            AppErrorDto::new("system.url_unavailable", "该项目没有可打开的本地地址")
        })?;
        validate_cached_local_url(&url)?;
        let permit = self
            .inner
            .blocking_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("system.shutting_down", "应用正在退出"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            windows_platform::open_url(&url)
        })
        .await
        .map_err(|error| {
            tracing::error!(%error, "open local service worker failed");
            AppErrorDto::new("system.open_failed", "打开本地服务线程异常退出")
        })??;
        Ok(EmptyResponse { ok: true })
    }

    pub fn shutdown(&self) {
        if self.inner.shutting_down.swap(true, Ordering::AcqRel) {
            return;
        }
        self.inner.cancellation.cancel();
        self.inner.external_slots.close();
        self.inner.probes.shutdown();
        if let Some(mut cache) = self.inner.process_sample_cache.try_lock() {
            cache.clear();
        }
    }

    pub async fn wait_for_shutdown(&self) {
        let startup = self.inner.startup_snapshot.lock().take();
        if let Some(startup) = startup
            && let Err(error) = startup.await
        {
            tracing::warn!(%error, "initial port/process snapshot worker failed");
        }
        self.inner.probes.wait_for_shutdown().await;
        loop {
            let notified = self.inner.external_idle.notified();
            if self
                .inner
                .active_external_operations
                .load(Ordering::Acquire)
                == 0
            {
                break;
            }
            notified.await;
        }
    }

    fn ensure_running(&self) -> AppResult<()> {
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(AppErrorDto::new("system.shutting_down", "应用正在退出"));
        }
        Ok(())
    }

    async fn refresh_if_needed(&self, force: bool, defer_gpu_baseline: bool) {
        let started = Instant::now();
        let now = Instant::now();
        let (refresh_windows, refresh_wsl, refresh_docker) = {
            let cache = self.inner.cache.lock();
            (
                force || source_expired(&cache.windows, now, WINDOWS_REFRESH_INTERVAL),
                force || source_expired(&cache.wsl, now, EXTERNAL_REFRESH_INTERVAL),
                force || source_expired(&cache.docker, now, EXTERNAL_REFRESH_INTERVAL),
            )
        };

        // Sources are independent. Waiting for Windows before starting WSL and
        // Docker adds their latency to every cold page load. Existing global
        // blocking slots and external slots still bound all three collectors.
        let windows_future = async {
            if !refresh_windows {
                return None;
            }
            let permit = self.inner.blocking_slots.clone().acquire_owned().await;
            let inner = self.inner.clone();
            let result = match permit {
                Ok(permit) => tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    let mut cache = inner.process_sample_cache.lock();
                    if inner.shutting_down.load(Ordering::Acquire) {
                        return Err(AppErrorDto::new("system.shutting_down", "应用正在退出"));
                    }
                    let result = windows_platform::collect_windows(&mut cache, defer_gpu_baseline);
                    // shutdown() cannot wait on a Win32 sample. If it could not take
                    // this lock, release the PDH query on its owning worker instead.
                    if inner.shutting_down.load(Ordering::Acquire) {
                        cache.clear();
                    }
                    result
                })
                .await
                .unwrap_or_else(|error| {
                    tracing::error!(%error, "Windows port/process collector failed");
                    Err(AppErrorDto::new(
                        "system.collector_failed",
                        "Windows 采集线程异常退出",
                    ))
                }),
                Err(_) => Err(AppErrorDto::new("system.shutting_down", "应用正在退出")),
            };
            Some(result)
        };

        let wsl_future = async {
            if refresh_wsl {
                match tokio::time::timeout(EXTERNAL_SOURCE_TIMEOUT, self.collect_wsl()).await {
                    Ok(result) => Some(result),
                    Err(_) => Some(Err(AppErrorDto::new(
                        "system.wsl_timeout",
                        "WSL 采集超过五秒",
                    ))),
                }
            } else {
                None
            }
        };
        let docker_future = async {
            if refresh_docker {
                match tokio::time::timeout(EXTERNAL_SOURCE_TIMEOUT, self.collect_docker()).await {
                    Ok(result) => Some(result),
                    Err(_) => Some(Err(AppErrorDto::new(
                        "system.docker_timeout",
                        "Docker 采集超过五秒",
                    ))),
                }
            } else {
                None
            }
        };
        let (windows, wsl, docker) = tokio::join!(windows_future, wsl_future, docker_future);
        if let Some(result) = windows {
            self.apply_source_result(SystemSourceKind::Windows, result, None);
        }
        if let Some(result) = wsl {
            match result {
                Ok((collection, message)) => {
                    self.apply_source_result(SystemSourceKind::Wsl, Ok(collection), message)
                }
                Err(error) => self.apply_source_result(SystemSourceKind::Wsl, Err(error), None),
            }
        }
        if let Some(result) = docker {
            match result {
                Ok((collection, message)) => {
                    self.apply_source_result(SystemSourceKind::Docker, Ok(collection), message)
                }
                Err(error) => self.apply_source_result(SystemSourceKind::Docker, Err(error), None),
            }
        }
        tracing::info!(target: "app::performance", stage = "port_process_collection",
            duration_ms = started.elapsed().as_millis() as u64,
            refresh_windows, refresh_wsl, refresh_docker, "port/process collection");
    }

    fn apply_source_result(
        &self,
        kind: SystemSourceKind,
        result: AppResult<SourceCollection>,
        message: Option<String>,
    ) {
        let mut cache = self.inner.cache.lock();
        let source = source_mut(&mut cache, kind);
        source.attempted_instant = Some(Instant::now());
        match result {
            Ok(collection) => {
                source.collection = collection;
                source.state = SourceHealthState::Available;
                source.captured_at = Some(Utc::now().to_rfc3339());
                source.captured_instant = Some(Instant::now());
                source.message = message;
            }
            Err(error) => {
                let can_retain = source
                    .captured_instant
                    .is_some_and(|captured| captured.elapsed() <= STALE_SOURCE_RETENTION);
                source.message = Some(error.message);
                if can_retain {
                    source.state = SourceHealthState::Stale;
                } else {
                    source.state = SourceHealthState::Unavailable;
                    source.collection = SourceCollection::default();
                }
            }
        }
        enforce_cache_limits(&mut cache);
    }

    fn build_snapshot(&self) -> PortProcessSnapshot {
        let marked_ports = self.inner.markers.marked_ports();
        let (sources, mut processes, mut listeners, application_icons, truncated) = {
            let cache = self.inner.cache.lock();
            let sources = [&cache.windows, &cache.wsl, &cache.docker]
                .into_iter()
                .map(|source| SourceHealth {
                    kind: source.kind,
                    label: source.label.clone(),
                    state: source.state,
                    captured_at: source.captured_at.clone(),
                    message: source.message.clone(),
                })
                .collect::<Vec<_>>();
            let processes = [&cache.windows, &cache.wsl, &cache.docker]
                .into_iter()
                .flat_map(|source| source.collection.processes.iter().cloned())
                .collect::<Vec<_>>();
            let listeners = [&cache.windows, &cache.wsl, &cache.docker]
                .into_iter()
                .flat_map(|source| source.collection.listeners.iter().cloned())
                .collect::<Vec<_>>();
            let mut application_icons = [&cache.windows, &cache.wsl, &cache.docker]
                .into_iter()
                .flat_map(|source| source.collection.application_icons.iter())
                .map(|(key, data_url)| ApplicationIcon {
                    key: key.clone(),
                    data_url: data_url.clone(),
                })
                .collect::<Vec<_>>();
            application_icons.sort_by(|left, right| left.key.cmp(&right.key));
            let truncated = [&cache.windows, &cache.wsl, &cache.docker]
                .into_iter()
                .any(|source| source.collection.truncated);
            (sources, processes, listeners, application_icons, truncated)
        };

        suppress_forwarding_aliases(&processes, &mut listeners);
        for process in &mut processes {
            populate_project_path(process);
        }
        let process_map = processes
            .drain(..)
            .map(|process| (process.key.clone(), process))
            .collect::<HashMap<_, _>>();
        let related_ports = related_ports(&listeners);
        let mut grouped_listeners: HashMap<ListenerGroupKey, Vec<ListenerRecord>> = HashMap::new();
        for listener in listeners {
            grouped_listeners
                .entry(ListenerGroupKey {
                    owner_key: listener.owner_key.clone(),
                    protocol: listener.protocol,
                    port: listener.port,
                })
                .or_default()
                .push(listener);
        }

        let mut rows = Vec::new();
        let mut owners_with_listener = HashSet::new();
        let mut listener_groups = grouped_listeners.into_iter().collect::<Vec<_>>();
        listener_groups.sort_by_key(|(key, _)| {
            (
                !marked_ports.contains(&key.port),
                !matches!(key.protocol, TransportProtocol::Tcp),
                key.port,
            )
        });
        for (key, items) in listener_groups {
            let process = process_map
                .get(&key.owner_key)
                .cloned()
                .unwrap_or_else(|| unknown_process(&key.owner_key));
            owners_with_listener.insert(process.key.clone());
            let addresses = unique_sorted(items.iter().map(|item| item.bind_address.clone()));
            let mut classification = classify_process(&process, Some(key.port));
            let development_marked = marked_ports.contains(&key.port);
            if development_marked {
                classification.is_development = true;
                classification.development_marked = true;
                classification
                    .evidence
                    .push(format!("手动标记的开发端口：{}", key.port));
            }
            rows.push(self.row_for(
                &process,
                Some(key.port),
                Some(key.protocol),
                addresses,
                related_ports.get(&process.key).cloned().unwrap_or_default(),
                classification,
            ));
        }

        for process in process_map.values() {
            if owners_with_listener.contains(&process.key) {
                continue;
            }
            let classification = classify_process(process, None);
            rows.push(self.row_for(process, None, None, Vec::new(), Vec::new(), classification));
        }

        rows.sort_by(|left, right| {
            left.port
                .is_none()
                .cmp(&right.port.is_none())
                .then_with(|| left.port.cmp(&right.port))
                .then_with(|| left.process_name.cmp(&right.process_name))
                .then_with(|| left.row_id.cmp(&right.row_id))
        });
        apply_conflicts(&mut rows);
        let mut was_truncated = truncated;
        if rows.len() > MAX_ROWS {
            rows.truncate(MAX_ROWS);
            was_truncated = true;
        }
        let summary = summarize(&rows);

        let mut cache = self.inner.cache.lock();
        cache.revision = cache.revision.wrapping_add(1);
        cache.rows_by_id = rows
            .iter()
            .cloned()
            .map(|row| (row.row_id.clone(), row))
            .collect();
        PortProcessSnapshot {
            memory_load_percent: cache.windows.collection.memory_load_percent,
            tcp_endpoints: cache.windows.collection.tcp_endpoints.clone(),
            revision: cache.revision,
            captured_at: Utc::now().to_rfc3339(),
            sources,
            summary,
            truncated: was_truncated,
            application_icons,
            rows,
        }
    }

    fn row_for(
        &self,
        process: &ProcessRecord,
        port: Option<u16>,
        protocol: Option<TransportProtocol>,
        bind_addresses: Vec<String>,
        related_ports: Vec<u16>,
        classification: super::classifier::Classification,
    ) -> PortProcessRow {
        let row_id = row_id(process, port, protocol);
        let probe_urls = match (port, protocol) {
            (Some(port), Some(TransportProtocol::Tcp)) => local_probe_urls(port, &bind_addresses),
            _ => Vec::new(),
        };
        let probe = if probe_urls.is_empty() {
            ServiceProbe::not_applicable()
        } else {
            self.inner.probes.get_or_schedule(&probe_urls)
        };
        let local_url = probe.resolved_url.clone().or_else(|| {
            let port = port?;
            (classification.development_marked || is_http_candidate(&classification, port))
                .then(|| probe_urls.first().cloned())
                .flatten()
        });
        PortProcessRow {
            application_name: process.application_name.clone(),
            usage: process.usage,
            row_id,
            source_kind: process.source_kind,
            source_label: process.source_label.clone(),
            process_fingerprint: process.fingerprint.clone(),
            pid: process.pid,
            parent_pid: process.parent_pid,
            container_id: process.container_id.clone(),
            process_name: process.name.clone(),
            // Keep the original command search scope. Enumerating every desktop
            // process must not make unrelated launch arguments visible to WebView.
            command: public_command(
                process.command.as_deref(),
                port.is_some() || classification.is_development,
            ),
            executable_path: process.executable_path.clone(),
            application_icon_key: process.application_icon_key.clone(),
            project_path: process.project_path.clone(),
            project_path_source: process.project_path_source.clone(),
            access_limited: process.access_limited,
            is_development: classification.is_development,
            development_marked: classification.development_marked,
            development_evidence: classification.evidence,
            port,
            protocol,
            bind_addresses,
            related_ports,
            service_category: classification.category,
            service_name: classification.service_name,
            service_inferred: classification.inferred,
            local_url,
            probe,
            conflict: None,
            actions: self.actions_for(process),
        }
    }

    fn actions_for(&self, process: &ProcessRecord) -> ProcessActions {
        match process.source_kind {
            SystemSourceKind::Windows => {
                let pid = process.pid;
                let protected = pid.is_none_or(|pid| pid <= 4 || pid == std::process::id())
                    || process.fingerprint.ends_with(":0");
                let app_owned = pid.is_some_and(|pid| self.inner.terminal.owns_process(pid));
                let has_window = process.has_top_level_window;
                ProcessActions {
                    graceful_supported: !protected && (app_owned || has_window),
                    force_supported: !protected,
                    force_tree_supported: !protected,
                    graceful_unavailable_reason: (!app_owned && !has_window)
                        .then(|| "外部 Windows 控制台进程没有通用且安全的优雅停止信号".to_string()),
                    force_unavailable_reason: protected
                        .then(|| "系统关键进程、本应用及无法验证身份的进程不能被结束".to_string()),
                }
            }
            SystemSourceKind::Wsl => {
                let protected = process.pid.is_none_or(|pid| pid <= 1);
                ProcessActions {
                    graceful_supported: !protected,
                    force_supported: !protected,
                    force_tree_supported: !protected,
                    graceful_unavailable_reason: protected
                        .then(|| "WSL PID 1 或未知进程不能被结束".to_string()),
                    force_unavailable_reason: protected
                        .then(|| "WSL PID 1 或未知进程不能被结束".to_string()),
                }
            }
            SystemSourceKind::Docker => {
                let supported = process.container_id.is_some();
                ProcessActions {
                    graceful_supported: supported,
                    force_supported: supported,
                    force_tree_supported: supported,
                    graceful_unavailable_reason: (!supported)
                        .then(|| "缺少完整容器标识".to_string()),
                    force_unavailable_reason: (!supported).then(|| "缺少完整容器标识".to_string()),
                }
            }
        }
    }

    fn cached_row(&self, row_id: &str) -> AppResult<PortProcessRow> {
        if row_id.is_empty() || row_id.len() > 512 {
            return Err(AppErrorDto::new("system.row_id_invalid", "目标标识无效"));
        }
        self.inner
            .cache
            .lock()
            .rows_by_id
            .get(row_id)
            .cloned()
            .ok_or_else(|| AppErrorDto::new("system.target_stale", "目标已经结束或端口已经释放"))
    }

    fn expire_source(&self, kind: SystemSourceKind) {
        let mut cache = self.inner.cache.lock();
        let source = source_mut(&mut cache, kind);
        source.captured_instant = None;
        source.attempted_instant = None;
    }

    #[cfg(windows)]
    pub(crate) async fn running_wsl_distributions(&self) -> AppResult<Vec<String>> {
        let executable = wsl_executable()?;
        let output = self
            .run_external(
                &executable,
                &["--list", "--running", "--quiet"],
                MAX_WSL_OUTPUT,
            )
            .await?;
        let distros = decode_windows_output(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        Ok(distros)
    }

    #[cfg(windows)]
    async fn collect_wsl(&self) -> AppResult<(SourceCollection, Option<String>)> {
        let executable = wsl_executable()?;
        let mut distros = self.running_wsl_distributions().await?;
        let mut truncated = false;
        if distros.len() > MAX_WSL_DISTROS {
            distros.truncate(MAX_WSL_DISTROS);
            truncated = true;
        }
        let mut combined = SourceCollection {
            truncated,
            ..Default::default()
        };
        let mut failures = Vec::new();
        for distro in distros {
            let args = [
                "--distribution".to_string(),
                distro.clone(),
                "--exec".to_string(),
                "sh".to_string(),
                "-c".to_string(),
                WSL_SNAPSHOT_SCRIPT.to_string(),
            ];
            match self
                .run_external_owned(&executable, &args, MAX_WSL_OUTPUT)
                .await
            {
                Ok(output) => {
                    let collection = parse_wsl_snapshot(&distro, &output.stdout);
                    combined.processes.extend(collection.processes);
                    combined.listeners.extend(collection.listeners);
                    combined.truncated |= collection.truncated;
                }
                Err(error) => failures.push(format!("{distro}: {}", error.message)),
            }
        }
        let message =
            (!failures.is_empty()).then(|| format!("部分发行版不可用：{}", failures.join("；")));
        Ok((combined, message))
    }

    #[cfg(not(windows))]
    async fn collect_wsl(&self) -> AppResult<(SourceCollection, Option<String>)> {
        Err(AppErrorDto::new(
            "platform.windows_required",
            "WSL 采集仅支持 Windows",
        ))
    }

    #[cfg(windows)]
    async fn collect_docker(&self) -> AppResult<(SourceCollection, Option<String>)> {
        let executable = docker_executable()?;
        let output = self
            .run_external(
                &executable,
                &["ps", "--no-trunc", "--format", "{{json .}}"],
                MAX_DOCKER_OUTPUT,
            )
            .await?;
        let mut collection = parse_docker_snapshot(&output.stdout);
        let container_ids = collection
            .processes
            .iter()
            .filter_map(|process| process.container_id.as_deref())
            .map(|id| id.chars().take(12).collect::<String>())
            .collect::<Vec<_>>();
        if container_ids.is_empty() {
            return Ok((collection, None));
        }
        let mut args = vec![
            "inspect".to_string(),
            "--format".to_string(),
            r#"{"Id":{{json .Id}},"WorkingDir":{{json .Config.WorkingDir}},"Mounts":{{json .Mounts}}}"#
                .to_string(),
        ];
        args.extend(container_ids);
        let message = match self
            .run_external_owned(&executable, &args, MAX_DOCKER_OUTPUT)
            .await
        {
            Ok(inspect) => {
                apply_docker_inspect(&mut collection, &inspect.stdout);
                None
            }
            Err(error) => Some(format!("容器工作目录与挂载信息不可用：{}", error.message)),
        };
        Ok((collection, message))
    }

    #[cfg(not(windows))]
    async fn collect_docker(&self) -> AppResult<(SourceCollection, Option<String>)> {
        Err(AppErrorDto::new(
            "platform.windows_required",
            "Docker Desktop 采集仅支持 Windows",
        ))
    }

    #[cfg(windows)]
    async fn preview_wsl(&self, row: &PortProcessRow) -> AppResult<u32> {
        let output = self
            .run_wsl_target_script(row, WSL_PREVIEW_SCRIPT, 16 * 1024)
            .await?;
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u32>()
            .map_err(|_| AppErrorDto::new("system.preview_failed", "无法读取 WSL 子进程数量"))
    }

    #[cfg(not(windows))]
    async fn preview_wsl(&self, _row: &PortProcessRow) -> AppResult<u32> {
        Err(AppErrorDto::new(
            "platform.windows_required",
            "WSL 停止预检仅支持 Windows",
        ))
    }

    #[cfg(windows)]
    async fn stop_wsl(&self, row: &PortProcessRow, mode: StopMode) -> AppResult<()> {
        let script = match mode {
            StopMode::Graceful => WSL_TERM_SCRIPT,
            StopMode::Force => WSL_KILL_SCRIPT,
            StopMode::ForceTree => WSL_KILL_TREE_SCRIPT,
        };
        self.run_wsl_target_script(row, script, 16 * 1024).await?;
        Ok(())
    }

    #[cfg(windows)]
    async fn run_wsl_target_script(
        &self,
        row: &PortProcessRow,
        script: &str,
        output_limit: usize,
    ) -> AppResult<CommandOutput> {
        let executable = wsl_executable()?;
        let pid = row
            .pid
            .ok_or_else(|| AppErrorDto::new("system.target_stale", "WSL PID 无效"))?;
        let distro = row
            .source_label
            .strip_prefix("WSL · ")
            .ok_or_else(|| AppErrorDto::new("system.target_stale", "WSL 发行版标识无效"))?;
        let args = [
            "--distribution".to_string(),
            distro.to_string(),
            "--exec".to_string(),
            "sh".to_string(),
            "-c".to_string(),
            script.to_string(),
            "port-process-stop".to_string(),
            pid.to_string(),
            row.process_fingerprint.clone(),
        ];
        self.run_external_owned(&executable, &args, output_limit)
            .await
    }

    #[cfg(not(windows))]
    async fn stop_wsl(&self, _row: &PortProcessRow, _mode: StopMode) -> AppResult<()> {
        Err(AppErrorDto::new(
            "platform.windows_required",
            "WSL 停止仅支持 Windows",
        ))
    }

    #[cfg(windows)]
    async fn stop_docker(&self, row: &PortProcessRow, mode: StopMode) -> AppResult<()> {
        self.validate_docker_target(row).await?;
        let executable = docker_executable()?;
        let container = row
            .container_id
            .as_deref()
            .ok_or_else(|| AppErrorDto::new("system.target_stale", "Docker 容器标识无效"))?;
        let args = match mode {
            StopMode::Graceful => vec!["stop", "--time", "5", container],
            StopMode::Force | StopMode::ForceTree => vec!["kill", container],
        };
        self.run_external_with_timeout(&executable, &args, 16 * 1024, Duration::from_secs(7))
            .await?;
        Ok(())
    }

    #[cfg(windows)]
    async fn validate_docker_target(&self, row: &PortProcessRow) -> AppResult<()> {
        let executable = docker_executable()?;
        let container = row
            .container_id
            .as_deref()
            .ok_or_else(|| AppErrorDto::new("system.target_stale", "Docker 容器标识无效"))?;
        let output = self
            .run_external(
                &executable,
                &["inspect", "--format", "{{.Id}}", container],
                1024,
            )
            .await?;
        if String::from_utf8_lossy(&output.stdout).trim() != container {
            return Err(AppErrorDto::new(
                "system.target_stale",
                "Docker 容器标识已经变化，请刷新后重试",
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    async fn validate_docker_target(&self, _row: &PortProcessRow) -> AppResult<()> {
        Err(AppErrorDto::new(
            "platform.windows_required",
            "Docker 停止预检仅支持 Windows",
        ))
    }

    #[cfg(not(windows))]
    async fn stop_docker(&self, _row: &PortProcessRow, _mode: StopMode) -> AppResult<()> {
        Err(AppErrorDto::new(
            "platform.windows_required",
            "Docker 停止仅支持 Windows",
        ))
    }

    #[cfg(windows)]
    async fn run_external(
        &self,
        executable: &std::path::Path,
        args: &[&str],
        output_limit: usize,
    ) -> AppResult<CommandOutput> {
        let owned = args
            .iter()
            .map(|value| (*value).to_string())
            .collect::<Vec<_>>();
        self.run_external_owned(executable, &owned, output_limit)
            .await
    }

    #[cfg(windows)]
    async fn run_external_with_timeout(
        &self,
        executable: &std::path::Path,
        args: &[&str],
        output_limit: usize,
        timeout: Duration,
    ) -> AppResult<CommandOutput> {
        let owned = args
            .iter()
            .map(|value| (*value).to_string())
            .collect::<Vec<_>>();
        self.run_external_owned_with_timeout(executable, &owned, output_limit, timeout)
            .await
    }

    #[cfg(windows)]
    async fn run_external_owned(
        &self,
        executable: &std::path::Path,
        args: &[String],
        output_limit: usize,
    ) -> AppResult<CommandOutput> {
        self.run_external_owned_with_timeout(
            executable,
            args,
            output_limit,
            EXTERNAL_COMMAND_TIMEOUT,
        )
        .await
    }

    #[cfg(windows)]
    async fn run_external_owned_with_timeout(
        &self,
        executable: &std::path::Path,
        args: &[String],
        output_limit: usize,
        timeout: Duration,
    ) -> AppResult<CommandOutput> {
        use std::process::Stdio;

        use tokio::io::AsyncReadExt;

        let _permit = self
            .inner
            .external_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("system.shutting_down", "应用正在退出"))?;
        let _active_operation = ExternalOperationGuard::new(&self.inner);
        let mut command = tokio::process::Command::new(executable);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .creation_flags(0x0800_0000);
        let mut child = command.spawn().map_err(|error| {
            tracing::debug!(%error, executable = %executable.display(), "external collector unavailable");
            AppErrorDto::new("system.source_unavailable", "外部数据源不可用")
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppErrorDto::new("system.source_failed", "无法读取外部数据源输出"))?;
        let stderr = child.stderr.take().ok_or_else(|| {
            AppErrorDto::new("system.source_failed", "无法读取外部数据源错误输出")
        })?;
        let operation = async {
            let stdout_future = async {
                let mut bytes = Vec::new();
                stdout
                    .take((output_limit + 1) as u64)
                    .read_to_end(&mut bytes)
                    .await
                    .map(|_| bytes)
            };
            let stderr_future = async {
                let mut bytes = Vec::new();
                stderr
                    .take(64 * 1024)
                    .read_to_end(&mut bytes)
                    .await
                    .map(|_| bytes)
            };
            let (stdout_result, stderr_result, status_result) =
                tokio::join!(stdout_future, stderr_future, child.wait());
            let stdout = stdout_result
                .map_err(|_| AppErrorDto::new("system.source_failed", "无法读取外部数据源输出"))?;
            let stderr = stderr_result.unwrap_or_default();
            let status = status_result
                .map_err(|_| AppErrorDto::new("system.source_failed", "外部数据源异常退出"))?;
            if stdout.len() > output_limit {
                return Err(AppErrorDto::new(
                    "system.source_output_limit",
                    "外部数据源输出超过资源上限",
                ));
            }
            if !status.success() {
                let message = String::from_utf8_lossy(&stderr);
                tracing::debug!(status = ?status.code(), stderr = %message, "external collector failed");
                return Err(AppErrorDto::new(
                    "system.source_failed",
                    "外部数据源返回失败",
                ));
            }
            Ok(CommandOutput { stdout })
        };
        tokio::select! {
            _ = self.inner.cancellation.cancelled() => {
                Err(AppErrorDto::new("system.shutting_down", "应用正在退出"))
            }
            result = tokio::time::timeout(timeout, operation) => {
                result.map_err(|_| AppErrorDto::new("system.source_timeout", "外部数据源响应超时"))?
            }
        }
    }
}

#[cfg(windows)]
struct ExternalOperationGuard<'a> {
    inner: &'a PortProcessServiceInner,
}

#[cfg(windows)]
impl<'a> ExternalOperationGuard<'a> {
    fn new(inner: &'a PortProcessServiceInner) -> Self {
        inner
            .active_external_operations
            .fetch_add(1, Ordering::AcqRel);
        Self { inner }
    }
}

#[cfg(windows)]
impl Drop for ExternalOperationGuard<'_> {
    fn drop(&mut self) {
        if self
            .inner
            .active_external_operations
            .fetch_sub(1, Ordering::AcqRel)
            == 1
        {
            self.inner.external_idle.notify_waiters();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ListenerGroupKey {
    owner_key: String,
    protocol: TransportProtocol,
    port: u16,
}

fn source_expired(source: &CachedSource, now: Instant, interval: Duration) -> bool {
    source
        .attempted_instant
        .is_none_or(|attempted| now.saturating_duration_since(attempted) >= interval)
}

fn enforce_cache_limits(cache: &mut ServiceCache) {
    let mut remaining_processes = MAX_CACHED_PROCESSES;
    let mut remaining_listeners = MAX_ROWS;
    for source in [&mut cache.windows, &mut cache.wsl, &mut cache.docker] {
        if source.collection.processes.len() > remaining_processes {
            source.collection.processes.truncate(remaining_processes);
            source.collection.truncated = true;
        }
        remaining_processes = remaining_processes.saturating_sub(source.collection.processes.len());
        if source.collection.listeners.len() > remaining_listeners {
            source.collection.listeners.truncate(remaining_listeners);
            source.collection.truncated = true;
        }
        remaining_listeners = remaining_listeners.saturating_sub(source.collection.listeners.len());
    }
}

fn source_mut(cache: &mut ServiceCache, kind: SystemSourceKind) -> &mut CachedSource {
    match kind {
        SystemSourceKind::Windows => &mut cache.windows,
        SystemSourceKind::Wsl => &mut cache.wsl,
        SystemSourceKind::Docker => &mut cache.docker,
    }
}

fn row_id(
    process: &ProcessRecord,
    port: Option<u16>,
    protocol: Option<TransportProtocol>,
) -> String {
    let protocol = match protocol {
        Some(TransportProtocol::Tcp) => "tcp",
        Some(TransportProtocol::Udp) => "udp",
        None => "process",
    };
    format!(
        "{}:{protocol}:{}:{}",
        process.fingerprint,
        port.map(|value| value.to_string())
            .unwrap_or_else(|| "none".to_string()),
        stable_hash(&process.key)
    )
}

fn stable_hash(value: &str) -> u64 {
    value
        .as_bytes()
        .iter()
        .fold(14_695_981_039_346_656_037u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(1_099_511_628_211)
        })
}

fn related_ports(listeners: &[ListenerRecord]) -> HashMap<String, Vec<u16>> {
    let mut result: HashMap<String, Vec<u16>> = HashMap::new();
    for listener in listeners {
        result
            .entry(listener.owner_key.clone())
            .or_default()
            .push(listener.port);
    }
    for ports in result.values_mut() {
        ports.sort_unstable();
        ports.dedup();
    }
    result
}

fn unique_sorted(values: impl Iterator<Item = String>) -> Vec<String> {
    let mut result = values.collect::<Vec<_>>();
    result.sort();
    result.dedup();
    result
}

fn unknown_process(owner_key: &str) -> ProcessRecord {
    let (kind, label) = if owner_key.starts_with("wsl:") {
        (SystemSourceKind::Wsl, "WSL")
    } else if owner_key.starts_with("docker:") {
        (SystemSourceKind::Docker, "Docker")
    } else {
        (SystemSourceKind::Windows, "Windows")
    };
    ProcessRecord {
        application_name: None,
        usage: Default::default(),
        key: owner_key.to_string(),
        source_kind: kind,
        source_label: label.to_string(),
        fingerprint: format!("unknown:{}", stable_hash(owner_key)),
        pid: None,
        parent_pid: None,
        container_id: None,
        name: "未知进程".to_string(),
        command: None,
        executable_path: None,
        application_icon_key: None,
        project_path: None,
        project_path_source: None,
        access_limited: true,
        has_top_level_window: false,
    }
}

fn populate_project_path(process: &mut ProcessRecord) {
    if process.project_path.is_some() {
        return;
    }
    let Some(command) = process.command.as_deref() else {
        return;
    };
    let tokens = command_tokens(command);
    for (index, token) in tokens.iter().enumerate() {
        let value = ["--cwd=", "--app-dir=", "--chdir=", "--project="]
            .iter()
            .find_map(|prefix| token.strip_prefix(prefix))
            .or_else(|| {
                matches!(
                    token.as_str(),
                    "--cwd" | "--app-dir" | "--chdir" | "--project" | "-C"
                )
                .then(|| tokens.get(index + 1).map(String::as_str))
                .flatten()
            });
        if let Some(value) = value.filter(|value| looks_like_path(value)) {
            process.project_path = Some(value.to_string());
            process.project_path_source = Some("命令中的项目目录参数（推断）".to_string());
            return;
        }
    }
    if let Some(parent) = tokens
        .iter()
        .find(|token| is_entry_script(token))
        .and_then(|token| path_parent(token))
    {
        process.project_path = Some(parent);
        process.project_path_source = Some("入口脚本目录（推断）".to_string());
    }
}

fn public_command(command: Option<&str>, searchable: bool) -> Option<String> {
    if !searchable {
        return None;
    }
    let text = command?;
    let lower = text.to_ascii_lowercase();
    let sensitive = [
        "password",
        "passwd",
        "token",
        "secret",
        "api_key",
        "api-key",
        "apikey",
        "authorization",
        "private_key",
        "pwd=",
        "bearer ",
    ];
    if sensitive.iter().any(|flag| lower.contains(flag))
        || lower
            .split_whitespace()
            .any(|token| token.contains("://") && token.contains('@'))
    {
        return None;
    }
    Some(text.to_owned())
}

fn command_tokens(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for character in command.chars() {
        match (quote, character) {
            (Some(expected), value) if value == expected => quote = None,
            (None, '\'' | '"') => quote = Some(character),
            (None, value) if value.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn looks_like_path(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && (value.contains('/') || value.contains('\\') || value.get(1..2) == Some(":"))
}

fn is_entry_script(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    looks_like_path(value)
        && [".js", ".mjs", ".cjs", ".ts", ".tsx", ".py", ".jar"]
            .iter()
            .any(|extension| lowered.ends_with(extension))
}

fn path_parent(value: &str) -> Option<String> {
    value
        .rfind(['/', '\\'])
        .filter(|index| *index > 0)
        .map(|index| value[..index].to_string())
}

fn suppress_forwarding_aliases(processes: &[ProcessRecord], listeners: &mut Vec<ListenerRecord>) {
    let process_names = processes
        .iter()
        .map(|process| (process.key.as_str(), process.name.to_ascii_lowercase()))
        .collect::<HashMap<_, _>>();
    let forwarded = listeners
        .iter()
        .filter(|listener| listener.forwarded)
        .map(|listener| (listener.protocol, listener.port))
        .collect::<HashSet<_>>();
    let docker_published = listeners
        .iter()
        .filter(|listener| listener.owner_key.starts_with("docker:"))
        .map(|listener| (listener.protocol, listener.port))
        .collect::<HashSet<_>>();
    listeners.retain(|listener| {
        let name = process_names
            .get(listener.owner_key.as_str())
            .map(String::as_str)
            .unwrap_or_default();
        if listener.owner_key.starts_with("windows:")
            && forwarded.contains(&(listener.protocol, listener.port))
            && (name.contains("docker") || name.contains("wslhost") || name.contains("wslrelay"))
        {
            return false;
        }
        if listener.owner_key.starts_with("wsl:")
            && docker_published.contains(&(listener.protocol, listener.port))
        {
            let docker_chain = listener
                .owner_key
                .to_ascii_lowercase()
                .contains("docker-desktop")
                || name.contains("docker-proxy")
                || name.contains("com.docker");
            if docker_chain {
                return false;
            }
        }
        true
    });
}

fn local_url(scheme: &str, port: u16, addresses: &[String]) -> Option<String> {
    let address = addresses
        .iter()
        .find(|value| value.as_str() == "127.0.0.1")
        .or_else(|| addresses.iter().find(|value| value.as_str() == "0.0.0.0"))
        .or_else(|| addresses.iter().find(|value| value.as_str() == "::1"))
        .or_else(|| addresses.iter().find(|value| value.as_str() == "::"))
        .or_else(|| addresses.first())?;
    let host = match address.as_str() {
        "0.0.0.0" => "127.0.0.1".to_string(),
        "::" => "[::1]".to_string(),
        value if value.contains(':') => format!("[{value}]"),
        value => value.to_string(),
    };
    Some(format!("{scheme}://{host}:{port}/"))
}

fn local_probe_urls(port: u16, addresses: &[String]) -> Vec<String> {
    let preferred = preferred_scheme(port);
    let fallback = if preferred == "https" {
        "http"
    } else {
        "https"
    };
    [preferred, fallback]
        .into_iter()
        .filter_map(|scheme| local_url(scheme, port, addresses))
        .collect()
}

fn validate_cached_local_url(value: &str) -> AppResult<()> {
    let url = reqwest::Url::parse(value)
        .map_err(|_| AppErrorDto::new("system.url_invalid", "本地地址无效"))?;
    if !matches!(url.scheme(), "http" | "https") || url.username() != "" || url.password().is_some()
    {
        return Err(AppErrorDto::new(
            "system.url_invalid",
            "只允许打开本地 HTTP/HTTPS 地址",
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| AppErrorDto::new("system.url_invalid", "本地地址缺少主机"))?;
    let local = host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|address| {
            address.is_loopback() || address.is_unspecified() || !address.is_multicast()
        });
    if !local {
        return Err(AppErrorDto::new(
            "system.url_invalid",
            "地址不属于本机监听范围",
        ));
    }
    Ok(())
}

fn apply_conflicts(rows: &mut [PortProcessRow]) {
    let mut groups: HashMap<(TransportProtocol, u16), Vec<usize>> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let (Some(protocol), Some(port)) = (row.protocol, row.port) {
            groups.entry((protocol, port)).or_default().push(index);
        }
    }
    for ((protocol, port), indexes) in groups {
        let conflicting = indexes
            .iter()
            .copied()
            .filter(|left| {
                indexes.iter().copied().any(|right| {
                    left != &right
                        && rows[*left].process_fingerprint != rows[right].process_fingerprint
                        && address_sets_overlap(
                            &rows[*left].bind_addresses,
                            &rows[right].bind_addresses,
                        )
                })
            })
            .collect::<Vec<_>>();
        if conflicting.len() < 2 {
            continue;
        }
        let owners = conflicting
            .iter()
            .map(|index| ConflictOwner {
                row_id: rows[*index].row_id.clone(),
                process_name: rows[*index].process_name.clone(),
                pid: rows[*index].pid,
                source_label: rows[*index].source_label.clone(),
                project_path: rows[*index].project_path.clone(),
            })
            .collect::<Vec<_>>();
        let protocol_label = match protocol {
            TransportProtocol::Tcp => "tcp",
            TransportProtocol::Udp => "udp",
        };
        let conflict = PortConflict {
            group_id: format!("{protocol_label}:{port}"),
            reason: "同协议、同端口存在绑定范围重叠的独立所有者".to_string(),
            owners,
        };
        for index in conflicting {
            rows[index].conflict = Some(conflict.clone());
        }
    }
}

fn address_sets_overlap(left: &[String], right: &[String]) -> bool {
    left.iter().any(|left| {
        right.iter().any(|right| {
            let (Ok(left), Ok(right)) = (left.parse::<IpAddr>(), right.parse::<IpAddr>()) else {
                return left == right;
            };
            std::mem::discriminant(&left) == std::mem::discriminant(&right)
                && (left == right || left.is_unspecified() || right.is_unspecified())
        })
    })
}

fn summarize(rows: &[PortProcessRow]) -> PortProcessSummary {
    let listening_ports = rows
        .iter()
        .filter_map(|row| row.port.zip(row.protocol))
        .collect::<HashSet<_>>()
        .len() as u32;
    let development_processes = rows
        .iter()
        .filter(|row| row.is_development)
        .map(|row| row.process_fingerprint.as_str())
        .collect::<HashSet<_>>()
        .len() as u32;
    let reachable_services = rows
        .iter()
        .filter(|row| row.probe.state == ProbeState::Reachable)
        .filter_map(|row| row.local_url.as_deref())
        .collect::<HashSet<_>>()
        .len() as u32;
    let suspected_conflicts = rows
        .iter()
        .filter_map(|row| row.conflict.as_ref().map(|value| value.group_id.as_str()))
        .collect::<HashSet<_>>()
        .len() as u32;
    PortProcessSummary {
        listening_ports,
        development_processes,
        reachable_services,
        suspected_conflicts,
    }
}

fn ensure_action_supported(row: &PortProcessRow, mode: StopMode) -> AppResult<()> {
    let supported = match mode {
        StopMode::Graceful => row.actions.graceful_supported,
        StopMode::Force => row.actions.force_supported,
        StopMode::ForceTree => row.actions.force_tree_supported,
    };
    if supported {
        return Ok(());
    }
    Err(AppErrorDto::new(
        "system.stop_unsupported",
        row.actions
            .graceful_unavailable_reason
            .as_deref()
            .or(row.actions.force_unavailable_reason.as_deref())
            .unwrap_or("当前目标不支持该停止方式"),
    ))
}

fn strategy_label(row: &PortProcessRow, mode: StopMode) -> String {
    match (row.source_kind, mode) {
        (SystemSourceKind::Windows, StopMode::Graceful) => {
            "向应用终端发送 Ctrl+C，或向顶层窗口发送 WM_CLOSE".to_string()
        }
        (SystemSourceKind::Windows, StopMode::Force) => "强制结束选中 Windows 进程".to_string(),
        (SystemSourceKind::Windows, StopMode::ForceTree) => {
            "从叶子节点开始强制结束 Windows 进程树".to_string()
        }
        (SystemSourceKind::Wsl, StopMode::Graceful) => "向 WSL 进程发送 SIGTERM".to_string(),
        (SystemSourceKind::Wsl, StopMode::Force) => "向 WSL 进程发送 SIGKILL".to_string(),
        (SystemSourceKind::Wsl, StopMode::ForceTree) => {
            "从叶子节点开始向 WSL 进程树发送 SIGKILL".to_string()
        }
        (SystemSourceKind::Docker, StopMode::Graceful) => {
            "执行 docker stop，等待最多 5 秒".to_string()
        }
        (SystemSourceKind::Docker, StopMode::Force | StopMode::ForceTree) => {
            "执行 docker kill，结束整个容器".to_string()
        }
    }
}

fn stop_warning(row: &PortProcessRow, mode: StopMode, descendant_count: u32) -> String {
    let ports = if row.related_ports.is_empty() {
        "不会释放已识别端口".to_string()
    } else {
        format!(
            "会影响端口 {}",
            row.related_ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join("、")
        )
    };
    if row.source_kind == SystemSourceKind::Docker && mode == StopMode::ForceTree {
        return format!("{ports}；Docker 不区分宿主进程树，此操作会结束整个容器。");
    }
    match mode {
        StopMode::Graceful => format!("{ports}；进程可以自行保存状态并退出。"),
        StopMode::Force => format!("{ports}；未保存的数据可能丢失。"),
        StopMode::ForceTree => {
            format!("{ports}；还会结束 {descendant_count} 个子进程，未保存的数据可能丢失。")
        }
    }
}

struct ProbeRequest {
    key: String,
    urls: Vec<String>,
}

struct ProbeCacheEntry {
    probe: ServiceProbe,
    completed_at: Instant,
}

#[derive(Default)]
struct ProbeStateCache {
    entries: HashMap<String, ProbeCacheEntry>,
    in_flight: HashSet<String>,
}

struct ProbeCoordinator {
    sender: mpsc::Sender<ProbeRequest>,
    state: Arc<Mutex<ProbeStateCache>>,
    cancellation: CancellationToken,
    worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

impl ProbeCoordinator {
    fn new(cancellation: CancellationToken) -> AppResult<Self> {
        let strict = probe_client(false)?;
        let insecure = probe_client(true)?;
        let (sender, mut receiver) = mpsc::channel::<ProbeRequest>(PROBE_QUEUE_CAPACITY);
        let state = Arc::new(Mutex::new(ProbeStateCache::default()));
        let worker_state = Arc::clone(&state);
        let worker_cancellation = cancellation.clone();
        // AppState is created from Tauri's synchronous setup hook, which has no
        // entered Tokio reactor even though Tauri's global runtime is available.
        let worker = tauri::async_runtime::spawn(async move {
            let mut tasks = JoinSet::new();
            loop {
                tokio::select! {
                    _ = worker_cancellation.cancelled() => {
                        tasks.abort_all();
                        while tasks.join_next().await.is_some() {}
                        break;
                    }
                    request = receiver.recv(), if tasks.len() < PROBE_CONCURRENCY => {
                        let Some(request) = request else { break; };
                        let strict = strict.clone();
                        let insecure = insecure.clone();
                        tasks.spawn(async move {
                            let probe = match tokio::time::timeout(
                                PROBE_TARGET_TIMEOUT,
                                probe_urls(&strict, &insecure, &request.urls),
                            )
                            .await
                            {
                                Ok(probe) => probe,
                                Err(_) => ServiceProbe {
                                    state: ProbeState::Unreachable,
                                    resolved_url: None,
                                    status_code: None,
                                    latency_ms: Some(
                                        PROBE_TARGET_TIMEOUT.as_millis().min(u128::from(u32::MAX))
                                            as u32,
                                    ),
                                    content_type: None,
                                    certificate_untrusted: false,
                                    message: Some("HTTP/HTTPS 探测超时".to_string()),
                                },
                            };
                            (request.key, probe)
                        });
                    }
                    result = tasks.join_next(), if !tasks.is_empty() => {
                        if let Some(Ok((url, probe))) = result {
                            let mut state = worker_state.lock();
                            state.in_flight.remove(&url);
                            if state.entries.len() >= MAX_PROBE_CACHE_ENTRIES
                                && !state.entries.contains_key(&url)
                                && let Some(oldest) = state
                                    .entries
                                    .iter()
                                    .max_by_key(|(_, entry)| entry.completed_at.elapsed())
                                    .map(|(key, _)| key.clone())
                            {
                                state.entries.remove(&oldest);
                            }
                            state.entries.insert(url, ProbeCacheEntry {
                                probe,
                                completed_at: Instant::now(),
                            });
                        }
                    }
                }
            }
        });
        Ok(Self {
            sender,
            state,
            cancellation,
            worker: Mutex::new(Some(worker)),
        })
    }

    fn get_or_schedule(&self, urls: &[String]) -> ServiceProbe {
        let Some(key) = urls.first() else {
            return ServiceProbe::not_applicable();
        };
        let mut state = self.state.lock();
        if let Some(entry) = state.entries.get(key)
            && entry.completed_at.elapsed()
                < if entry.probe.state == ProbeState::Reachable {
                    PROBE_SUCCESS_CACHE_TTL
                } else {
                    PROBE_FAILURE_CACHE_TTL
                }
        {
            return entry.probe.clone();
        }
        if state.in_flight.contains(key) {
            return ServiceProbe::pending();
        }
        state.in_flight.insert(key.clone());
        match self.sender.try_send(ProbeRequest {
            key: key.clone(),
            urls: urls.to_vec(),
        }) {
            Ok(()) => ServiceProbe::pending(),
            Err(_) => {
                state.in_flight.remove(key);
                ServiceProbe {
                    message: Some("探测队列繁忙，稍后重试".to_string()),
                    ..ServiceProbe::pending()
                }
            }
        }
    }

    fn shutdown(&self) {
        self.cancellation.cancel();
    }

    async fn wait_for_shutdown(&self) {
        let worker = self.worker.lock().take();
        if let Some(worker) = worker {
            let _ = tokio::time::timeout(Duration::from_secs(2), worker).await;
        }
    }
}

fn probe_client(accept_invalid_certificates: bool) -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .danger_accept_invalid_certs(accept_invalid_certificates)
        .connect_timeout(PROBE_TIMEOUT)
        .timeout(PROBE_TIMEOUT)
        .user_agent("Aier/port-probe")
        .build()
        .map_err(|error| {
            tracing::error!(%error, "failed to build local service probe client");
            AppErrorDto::new("system.probe_client_failed", "无法初始化本地服务探测器")
        })
}

async fn probe_url(
    strict: &reqwest::Client,
    insecure: &reqwest::Client,
    url: &str,
) -> ServiceProbe {
    let started = Instant::now();
    let mut certificate_untrusted = false;
    let response = match strict.get(url).send().await {
        Ok(response) => Ok(response),
        Err(strict_error) if url.starts_with("https://") => match insecure.get(url).send().await {
            Ok(response) => {
                certificate_untrusted = true;
                Ok(response)
            }
            Err(_) => Err(strict_error),
        },
        Err(error) => Err(error),
    };
    match response {
        Ok(response) => ServiceProbe {
            state: ProbeState::Reachable,
            resolved_url: Some(url.to_string()),
            status_code: Some(response.status().as_u16()),
            latency_ms: Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
            content_type: response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.chars().take(128).collect()),
            certificate_untrusted,
            message: None,
        },
        Err(error) => ServiceProbe {
            state: ProbeState::Unreachable,
            resolved_url: None,
            status_code: None,
            latency_ms: Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
            content_type: None,
            certificate_untrusted: false,
            message: Some(if error.is_timeout() {
                "连接超时".to_string()
            } else {
                "未收到 HTTP 响应".to_string()
            }),
        },
    }
}

async fn probe_urls(
    strict: &reqwest::Client,
    insecure: &reqwest::Client,
    urls: &[String],
) -> ServiceProbe {
    let mut last_result = ServiceProbe::not_applicable();
    for url in urls {
        let probe = probe_url(strict, insecure, url).await;
        if probe.state == ProbeState::Reachable {
            return probe;
        }
        last_result = probe;
    }
    last_result
}

#[cfg(windows)]
struct CommandOutput {
    stdout: Vec<u8>,
}

#[cfg(windows)]
const WSL_SNAPSHOT_SCRIPT: &str = include_str!("wsl_snapshot.sh");

#[cfg(windows)]
const WSL_PREVIEW_SCRIPT: &str = r#"pid=$1; expected=$2
[ "$pid" -gt 1 ] 2>/dev/null || exit 40
[ -r "/proc/$pid/stat" ] || exit 41
statline=$(cat "/proc/$pid/stat"); rest=${statline##*) }; start='0'; i=1
for field in $rest; do if [ "$i" -eq 20 ]; then start=$field; break; fi; i=$((i + 1)); done
case "$expected" in *":$pid:$start") ;; *) exit 42 ;; esac
count=0
count_tree() { for child in $(pgrep -P "$1" 2>/dev/null); do count=$((count + 1)); count_tree "$child"; done; }
count_tree "$pid"
printf '%s' "$count"
"#;

#[cfg(windows)]
const WSL_TERM_SCRIPT: &str = r#"pid=$1; expected=$2
[ "$pid" -gt 1 ] 2>/dev/null || exit 40
target_state() {
  statline=$(cat "/proc/$pid/stat" 2>/dev/null) || {
    [ ! -d "/proc/$pid" ] && return 1
    return 41
  }
  rest=${statline##*) }
  set -- $rest
  state=$1
  shift 19 || return 41
  case "$expected" in *":$pid:$1") ;; *) return 42 ;; esac
  case "$state" in Z|X) return 1 ;; esac
  return 0
}
target_state
case "$?" in 0) ;; 1) exit 0 ;; *) exit "$?" ;; esac
sent=0
kill -TERM "$pid" && sent=1
i=0
while :; do
  target_state
  case "$?" in 0) ;; 1|42) exit 0 ;; *) exit "$?" ;; esac
  [ "$sent" -eq 1 ] || exit 44
  [ "$i" -lt 15 ] || exit 43
  sleep 0.1
  i=$((i + 1))
done
"#;

#[cfg(windows)]
const WSL_KILL_SCRIPT: &str = r#"pid=$1; expected=$2
[ "$pid" -gt 1 ] 2>/dev/null || exit 40
statline=$(cat "/proc/$pid/stat" 2>/dev/null) || {
  [ ! -d "/proc/$pid" ] && exit 0
  exit 41
}
rest=${statline##*) }; start='0'; i=1
for field in $rest; do if [ "$i" -eq 20 ]; then start=$field; break; fi; i=$((i + 1)); done
case "$expected" in *":$pid:$start") ;; *) exit 42 ;; esac
case "$rest" in Z\ *|X\ *) exit 0 ;; esac
kill -KILL "$pid" && exit 0
[ ! -d "/proc/$pid" ]
"#;

#[cfg(windows)]
const WSL_KILL_TREE_SCRIPT: &str = r#"pid=$1; expected=$2
[ "$pid" -gt 1 ] 2>/dev/null || exit 40
[ -r "/proc/$pid/stat" ] || exit 41
statline=$(cat "/proc/$pid/stat"); rest=${statline##*) }; start='0'; i=1
for field in $rest; do if [ "$i" -eq 20 ]; then start=$field; break; fi; i=$((i + 1)); done
case "$expected" in *":$pid:$start") ;; *) exit 42 ;; esac
kill_tree() { for child in $(pgrep -P "$1" 2>/dev/null); do kill_tree "$child"; done; kill -KILL "$1" 2>/dev/null || true; }
kill_tree "$pid"
"#;

#[cfg(windows)]
fn wsl_executable() -> AppResult<std::path::PathBuf> {
    let windows = std::env::var_os("WINDIR")
        .ok_or_else(|| AppErrorDto::new("system.wsl_unavailable", "无法定位 Windows 系统目录"))?;
    let executable = std::path::PathBuf::from(windows)
        .join("System32")
        .join("wsl.exe");
    executable
        .is_file()
        .then_some(executable)
        .ok_or_else(|| AppErrorDto::new("system.wsl_unavailable", "当前计算机未安装 WSL"))
}

#[cfg(windows)]
fn docker_executable() -> AppResult<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(
            std::path::PathBuf::from(program_files)
                .join("Docker")
                .join("Docker")
                .join("resources")
                .join("bin")
                .join("docker.exe"),
        );
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(
            std::env::split_paths(&path)
                .filter(|directory| directory.is_absolute())
                .map(|directory| directory.join("docker.exe")),
        );
    }
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            AppErrorDto::new(
                "system.docker_unavailable",
                "未找到可信的 Docker CLI，或 Docker Desktop 未安装",
            )
        })
}

#[cfg(windows)]
fn decode_windows_output(bytes: &[u8]) -> String {
    let likely_utf16 = bytes.len() >= 2
        && bytes
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|byte| **byte == 0)
            .count()
            > bytes.len() / 8;
    if likely_utf16 {
        let words = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .filter(|word| *word != 0xfeff)
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&words).replace('\0', "")
    } else {
        String::from_utf8_lossy(bytes).replace('\0', "")
    }
}

#[cfg(any(windows, test))]
fn parse_wsl_snapshot(distro: &str, bytes: &[u8]) -> SourceCollection {
    let text = String::from_utf8_lossy(bytes);
    let (records, sockets) = text.split_once("SOCKETS\u{1e}").unwrap_or((&text, ""));
    let mut collection = SourceCollection::default();
    for record in records.split('\u{1e}') {
        let fields = record.split('\u{1f}').collect::<Vec<_>>();
        if fields.len() != 7 || fields[0] != "P" {
            continue;
        }
        let Ok(pid) = fields[1].parse::<u32>() else {
            continue;
        };
        let parent_pid = fields[2].parse::<u32>().ok();
        let start = fields[3];
        let name = fields[4].trim();
        let command = truncate_text(fields[5].trim(), MAX_COMMAND_BYTES);
        let cwd = fields[6].trim();
        collection.processes.push(ProcessRecord {
            application_name: None,
            usage: Default::default(),
            key: format!("wsl:{distro}:{pid}"),
            source_kind: SystemSourceKind::Wsl,
            source_label: format!("WSL · {distro}"),
            fingerprint: format!("wsl:{distro}:{pid}:{start}"),
            pid: Some(pid),
            parent_pid,
            container_id: None,
            name: if name.is_empty() {
                "未知进程"
            } else {
                name
            }
            .to_string(),
            command: (!command.is_empty()).then_some(command),
            executable_path: None,
            application_icon_key: None,
            project_path: (!cwd.is_empty()).then(|| cwd.to_string()),
            project_path_source: (!cwd.is_empty()).then(|| "WSL /proc 进程工作目录".to_string()),
            access_limited: fields[5].trim().is_empty() && cwd.is_empty(),
            has_top_level_window: false,
        });
    }
    let known = collection
        .processes
        .iter()
        .filter_map(|process| process.pid.map(|pid| (pid, process.key.clone())))
        .collect::<HashMap<_, _>>();
    for line in sockets.lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        if fields.len() < 5 {
            continue;
        }
        let protocol = if fields[0].starts_with("tcp") {
            TransportProtocol::Tcp
        } else if fields[0].starts_with("udp") {
            TransportProtocol::Udp
        } else {
            continue;
        };
        let Some((address, port)) = parse_endpoint(fields[4]) else {
            continue;
        };
        let pids = parse_ss_pids(line);
        if pids.is_empty() {
            let key = format!("wsl:{distro}:unknown:{:?}:{port}", protocol);
            collection.processes.push(ProcessRecord {
                application_name: None,
                usage: Default::default(),
                key: key.clone(),
                source_kind: SystemSourceKind::Wsl,
                source_label: format!("WSL · {distro}"),
                fingerprint: format!("unknown:{}", stable_hash(&key)),
                pid: None,
                parent_pid: None,
                container_id: None,
                name: "受限 WSL 进程".to_string(),
                command: None,
                executable_path: None,
                application_icon_key: None,
                project_path: None,
                project_path_source: None,
                access_limited: true,
                has_top_level_window: false,
            });
            collection.listeners.push(ListenerRecord {
                owner_key: key,
                protocol,
                port,
                bind_address: address,
                forwarded: true,
            });
        } else {
            for pid in pids {
                if let Some(key) = known.get(&pid) {
                    collection.listeners.push(ListenerRecord {
                        owner_key: key.clone(),
                        protocol,
                        port,
                        bind_address: address.clone(),
                        forwarded: true,
                    });
                }
            }
        }
    }
    collection
}

#[cfg(any(windows, test))]
fn parse_ss_pids(line: &str) -> Vec<u32> {
    let mut result = Vec::new();
    let mut rest = line;
    while let Some(index) = rest.find("pid=") {
        rest = &rest[index + 4..];
        let digits = rest
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        if let Ok(pid) = digits.parse() {
            result.push(pid);
        }
    }
    result.sort_unstable();
    result.dedup();
    result
}

#[cfg(any(windows, test))]
fn parse_endpoint(value: &str) -> Option<(String, u16)> {
    let (address, port) = value.rsplit_once(':')?;
    let port = port.parse().ok()?;
    let address = address.trim_matches(['[', ']']);
    let address = match address {
        "*" => "0.0.0.0",
        value => value,
    };
    Some((address.to_string(), port))
}

#[cfg(any(windows, test))]
fn parse_docker_snapshot(bytes: &[u8]) -> SourceCollection {
    let mut collection = SourceCollection::default();
    for line in String::from_utf8_lossy(bytes)
        .lines()
        .take(MAX_DOCKER_CONTAINERS)
    {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let id = json_string(&value, "ID");
        if id.is_empty() {
            continue;
        }
        let name = json_string(&value, "Names");
        let image = json_string(&value, "Image");
        let command = json_string(&value, "Command");
        let labels = json_string(&value, "Labels");
        let project_path = docker_compose_working_dir(&labels);
        let project_path_source = project_path
            .as_ref()
            .map(|_| "Docker Compose 工作目录标签".to_string());
        let key = format!("docker:{id}");
        collection.processes.push(ProcessRecord {
            application_name: None,
            usage: Default::default(),
            key: key.clone(),
            source_kind: SystemSourceKind::Docker,
            source_label: "Docker".to_string(),
            fingerprint: format!("docker:{id}"),
            pid: None,
            parent_pid: None,
            container_id: Some(id.to_string()),
            name: if name.is_empty() { image.clone() } else { name },
            command: Some(truncate_text(
                &format!("{image} {command}"),
                MAX_COMMAND_BYTES,
            )),
            executable_path: None,
            application_icon_key: None,
            project_path,
            project_path_source,
            access_limited: false,
            has_top_level_window: false,
        });
        collection
            .listeners
            .extend(parse_docker_ports(&json_string(&value, "Ports"), &key));
    }
    if String::from_utf8_lossy(bytes).lines().count() > MAX_DOCKER_CONTAINERS {
        collection.truncated = true;
    }
    collection
}

#[cfg(any(windows, test))]
fn apply_docker_inspect(collection: &mut SourceCollection, bytes: &[u8]) {
    let mut details = HashMap::new();
    for line in String::from_utf8_lossy(bytes).lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let id = value
            .get("Id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let bind_mount = value
            .get("Mounts")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .find(|mount| mount.get("Type").and_then(serde_json::Value::as_str) == Some("bind"))
            .and_then(|mount| mount.get("Source"))
            .and_then(serde_json::Value::as_str)
            .filter(|path| !path.is_empty())
            .map(str::to_string);
        let working_dir = value
            .get("WorkingDir")
            .and_then(serde_json::Value::as_str)
            .filter(|path| !path.is_empty())
            .map(str::to_string);
        details.insert(id.to_string(), (bind_mount, working_dir));
    }
    for process in &mut collection.processes {
        if process.project_path.is_some() {
            continue;
        }
        let Some(container_id) = process.container_id.as_deref() else {
            continue;
        };
        let Some((bind_mount, working_dir)) = details.get(container_id) else {
            continue;
        };
        if let Some(path) = bind_mount {
            process.project_path = Some(path.clone());
            process.project_path_source = Some("Docker bind mount（推断）".to_string());
        } else if let Some(path) = working_dir {
            process.project_path = Some(path.clone());
            process.project_path_source = Some("Docker 容器工作目录".to_string());
        }
    }
}

#[cfg(any(windows, test))]
fn json_string(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[cfg(any(windows, test))]
fn docker_compose_working_dir(labels: &str) -> Option<String> {
    labels.split(',').find_map(|label| {
        label
            .strip_prefix("com.docker.compose.project.working_dir=")
            .map(str::to_string)
    })
}

#[cfg(any(windows, test))]
fn parse_docker_ports(value: &str, owner_key: &str) -> Vec<ListenerRecord> {
    let mut result = Vec::new();
    for part in value.split(',').map(str::trim) {
        let Some((host, container)) = part.split_once("->") else {
            continue;
        };
        let protocol = if container.ends_with("/udp") {
            TransportProtocol::Udp
        } else {
            TransportProtocol::Tcp
        };
        let Some((address, port)) = parse_endpoint(host) else {
            continue;
        };
        result.push(ListenerRecord {
            owner_key: owner_key.to_string(),
            protocol,
            port,
            bind_address: address,
            forwarded: true,
        });
    }
    result
}

#[cfg(any(windows, test))]
fn truncate_text(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.to_string();
    }
    let mut boundary = limit;
    while !value.is_char_boundary(boundary) {
        boundary -= 1;
    }
    value[..boundary].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_search_respects_original_scope_and_omits_sensitive_arguments() {
        assert_eq!(public_command(Some("editor launch"), false), None);
        assert_eq!(
            public_command(Some("vite --port 8081"), true).as_deref(),
            Some("vite --port 8081")
        );
        for input in [
            "server --api-key=example",
            "serve --Token example",
            "service db://user:example@host",
        ] {
            assert!(public_command(Some(input), true).is_none());
        }
    }

    #[test]
    fn parses_wsl_process_and_listener() {
        let fixture = b"P\x1f7631\x1f1\x1f99\x1fpython\x1fuvicorn api:app\x1f/mnt/e/api\x1eSOCKETS\x1etcp LISTEN 0 128 0.0.0.0:8000 0.0.0.0:* users:((\"python\",pid=7631,fd=3))\n";
        let result = parse_wsl_snapshot("Ubuntu", fixture);
        assert_eq!(result.processes.len(), 1);
        assert_eq!(result.listeners.len(), 1);
        assert_eq!(result.listeners[0].port, 8000);
        assert_eq!(
            result.processes[0].project_path.as_deref(),
            Some("/mnt/e/api")
        );
    }

    #[test]
    fn parses_docker_published_ports_and_project_path() {
        let fixture = br#"{"ID":"abc123","Names":"web","Image":"node:22","Command":"pnpm dev","Ports":"0.0.0.0:5173->5173/tcp, [::]:5173->5173/tcp","Labels":"com.docker.compose.project.working_dir=E:\\web"}
"#;
        let result = parse_docker_snapshot(fixture);
        assert_eq!(result.processes.len(), 1);
        assert_eq!(result.listeners.len(), 2);
        assert_eq!(result.processes[0].project_path.as_deref(), Some("E:\\web"));
    }

    #[test]
    fn docker_inspect_uses_bind_mount_before_container_working_dir() {
        let fixture = br#"{"ID":"abc123","Names":"web","Image":"node:22","Command":"pnpm dev","Ports":"0.0.0.0:5173->5173/tcp","Labels":""}
"#;
        let inspect = br#"{"Id":"abc123","WorkingDir":"/app","Mounts":[{"Type":"bind","Source":"E:\\projects\\web","Destination":"/app"}]}
"#;
        let mut result = parse_docker_snapshot(fixture);
        apply_docker_inspect(&mut result, inspect);
        assert_eq!(
            result.processes[0].project_path.as_deref(),
            Some("E:\\projects\\web")
        );
        assert_eq!(
            result.processes[0].project_path_source.as_deref(),
            Some("Docker bind mount（推断）")
        );
    }

    #[test]
    fn project_path_falls_back_to_command_arguments_and_entry_scripts() {
        let mut explicit = unknown_process("windows:20");
        explicit.command = Some("uvicorn api:app --app-dir E:\\projects\\api".to_string());
        populate_project_path(&mut explicit);
        assert_eq!(explicit.project_path.as_deref(), Some("E:\\projects\\api"));

        let mut script = unknown_process("windows:21");
        script.command = Some("node E:\\projects\\web\\server.js".to_string());
        populate_project_path(&mut script);
        assert_eq!(script.project_path.as_deref(), Some("E:\\projects\\web"));
    }

    #[test]
    fn probe_coordinator_initializes_without_an_entered_tokio_reactor() {
        let coordinator = ProbeCoordinator::new(CancellationToken::new())
            .expect("probe coordinator should use Tauri's global runtime");
        coordinator.shutdown();
        tauri::async_runtime::block_on(coordinator.wait_for_shutdown());
    }

    #[test]
    fn conflict_requires_overlapping_address_family() {
        assert!(address_sets_overlap(
            &["0.0.0.0".into()],
            &["127.0.0.1".into()]
        ));
        assert!(!address_sets_overlap(&["::".into()], &["127.0.0.1".into()]));
        assert!(!address_sets_overlap(
            &["127.0.0.1".into()],
            &["192.168.1.10".into()]
        ));
    }

    #[test]
    fn local_url_normalizes_wildcard_and_ipv6() {
        assert_eq!(
            local_url("http", 5173, &["0.0.0.0".into()]).as_deref(),
            Some("http://127.0.0.1:5173/")
        );
        assert_eq!(
            local_url("http", 8000, &["::".into()]).as_deref(),
            Some("http://[::1]:8000/")
        );
    }

    #[test]
    fn local_probe_urls_try_both_schemes_in_port_appropriate_order() {
        assert_eq!(
            local_probe_urls(5173, &["0.0.0.0".into()]),
            [
                "http://127.0.0.1:5173/".to_string(),
                "https://127.0.0.1:5173/".to_string(),
            ]
        );
        assert_eq!(
            local_probe_urls(8443, &["::".into()]),
            [
                "https://[::1]:8443/".to_string(),
                "http://[::1]:8443/".to_string(),
            ]
        );
    }
}
