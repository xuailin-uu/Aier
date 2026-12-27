use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use futures::FutureExt;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tauri::ipc::Channel;
use tokio::{
    sync::{
        Mutex as AsyncMutex, Notify, OwnedRwLockWriteGuard, OwnedSemaphorePermit, RwLock,
        Semaphore, mpsc,
    },
    task::JoinHandle,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use super::{
    domain::{
        CollectionNavigationAction, CollectionNavigationResult, MutateCollectionNavigationRequest,
        error, validate_id,
    },
    http_domain::*,
    http_transport,
};
use crate::{
    error::AppResult,
    infrastructure::api_collection_repository::ApiCollectionRepository,
    tasks::{TaskRegistry, TaskState},
};

const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);

mod file_picker;
mod navigation;
mod python;
#[cfg(test)]
mod tests;
mod websocket;

pub(super) struct RunContext {
    pub(super) websocket: bool,
    pub cancel: CancellationToken,
    pub cleanup: CancellationToken,
    pub started: Instant,
    pub timeout: Duration,
    pub(super) blocking_slots: Arc<Semaphore>,
    pub(super) setup_jobs: TaskTracker,
    pub(super) upload_released: Mutex<Option<CancellationToken>>,
    pub(super) connection: Mutex<Option<JoinHandle<()>>>,
    pub(super) quic: Mutex<Option<super::http3::QuicOwner>>,
    pub(super) auxiliary: super::http_drivers::Drivers,
    pub(super) route: Mutex<Option<crate::modules::api_capture::collections::CollectionRoute>>,
    pub(super) follow_registrations:
        Mutex<Vec<crate::modules::api_capture::collections::FollowRegistration>>,
    #[cfg(test)]
    pub(super) test_roots: Vec<rustls::pki_types::CertificateDer<'static>>,
    pub(super) history: Mutex<Option<super::history::HistoryDraft>>,
    pub(super) script_output: Mutex<Option<String>>,
    pub(super) network_started: std::sync::atomic::AtomicBool,
    pub(super) warning: Mutex<Option<crate::error::AppErrorDto>>,
    pub(super) service: CollectionHttpService,
    execution_id: String,
}

impl RunContext {
    pub(super) async fn file_io<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let permit = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(error("request_cancelled", "请求已取消")),
            _ = self.cleanup.cancelled() => return Err(error("request_cancelled", "请求已结束")),
            permit = self.blocking_slots.clone().acquire_owned() => permit.map_err(|_|error("closing", "后台操作正在关闭"))?,
        };
        let io = super::files::FileIoCancellation::default();
        let cancel_io = io.clone();
        let finished = CancellationToken::new();
        let complete = finished.clone();
        let cancel = self.cancel.clone();
        let cleanup = self.cleanup.clone();
        self.setup_jobs.spawn(async move {
            tokio::select! { biased; _ = complete.cancelled() => {}, _ = cancel.cancelled() => cancel_io.cancel(), _ = cleanup.cancelled() => cancel_io.cancel() }
        });
        self.setup_jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let _finished = finished.drop_guard();
                let _io = io.bind_current_thread()?;
                if io.is_cancelled() {
                    return Err(error("request_cancelled", "文件读取已取消"));
                }
                job()
            })
            .await
            .map_err(|_| error("file_read_failed", "文件读取线程异常结束"))?
    }

    pub(super) fn update(&self, change: impl FnOnce(&mut CollectionHttpExecution)) {
        let mut state = self.service.inner.state.lock();
        if let Some(active) = state.active.get_mut(&self.execution_id) {
            change(&mut active.meta);
            if self.cancel.is_cancelled() {
                active.meta.state = CollectionHttpState::Cancelling;
            }
            active.meta.duration_ms =
                self.started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
            active.meta.version = active.meta.version.saturating_add(1);
        }
        drop(state);
        self.service.inner.changed.notify_one();
    }
    pub(super) async fn blocking<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        if self.cancel.is_cancelled() {
            return Err(error("request_cancelled", "请求已取消"));
        }
        let permit = tokio::select! { biased;
            _ = self.cancel.cancelled() => return Err(error("request_cancelled", "请求已取消")),
            permit = self.blocking_slots.clone().acquire_owned() => permit.map_err(|_|error("closing", "后台操作正在关闭"))?,
        };
        self.setup_jobs
            .spawn_blocking(move || {
                let _permit = permit;
                job()
            })
            .await
            .map_err(|_| error("worker_failed", "请求后台操作异常结束"))?
    }
}

struct Active {
    started: Instant,
    owner: String,
    signature: [u8; 32],
    meta: CollectionHttpExecution,
    cancel: CancellationToken,
    done: CancellationToken,
}
struct Finished {
    owner: String,
    signature: [u8; 32],
    meta: CollectionHttpExecution,
    response: Option<CollectionHttpResponse>,
    bytes: usize,
}
#[derive(Default)]
struct HttpState {
    owner: Option<String>,
    active: HashMap<String, Active>,
    finished: VecDeque<Finished>,
    bytes: usize,
}

impl HttpState {
    fn metadata(&self) -> Vec<CollectionHttpExecution> {
        self.active
            .values()
            .map(|run| {
                let mut meta = run.meta.clone();
                meta.duration_ms =
                    run.started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                meta
            })
            .chain(self.finished.iter().map(|run| run.meta.clone()))
            .collect()
    }
    fn trim(&mut self) {
        while self.finished.len() > MAX_HTTP_RESULTS || self.bytes > MAX_HTTP_CACHE_BYTES {
            if let Some(run) = self.finished.pop_front() {
                self.bytes = self.bytes.saturating_sub(run.bytes);
            } else {
                break;
            }
        }
    }
    fn clear_nodes(&mut self, ids: &HashSet<String>) {
        self.finished.retain(|run| !ids.contains(&run.meta.node_id));
        self.bytes = self.finished.iter().map(|run| run.bytes).sum();
    }
}

struct Observer {
    id: String,
    channel: Channel<CollectionHttpNotice>,
}

struct Rebind {
    observer: Option<Observer>,
    ack: tokio::sync::oneshot::Sender<()>,
}

struct Subscriber {
    id: String,
    observation: String,
    attached: bool,
    rebind: mpsc::Sender<Rebind>,
    cancel: CancellationToken,
    acknowledgements: mpsc::Sender<u32>,
    task: JoinHandle<()>,
    registration: String,
}
struct Inner {
    repository: ApiCollectionRepository,
    capture: Option<crate::modules::api_capture::CaptureService>,
    python: Option<super::python::environment::PythonEnvironmentService>,
    tasks: TaskRegistry,
    blocking: Arc<Semaphore>,
    state: Mutex<HttpState>,
    websockets: Mutex<websocket::State>,
    ws_slots: Arc<Semaphore>,
    navigation: Arc<Semaphore>,
    subscriber: AsyncMutex<Option<Subscriber>>,
    changed: Notify,
    admission: Mutex<()>,
    closed: CancellationToken,
    jobs: TaskTracker,
    slots: Arc<Semaphore>,
    structure: Arc<RwLock<()>>,
    timeout: Duration,
    ack_timeout: Duration,
    picker: Mutex<Option<file_picker::Picker>>,
    #[cfg(test)]
    test_roots: Mutex<Vec<rustls::pki_types::CertificateDer<'static>>>,
    #[cfg(feature = "desktop")]
    app: Mutex<Option<tauri::AppHandle>>,
}

#[derive(Clone)]
pub struct CollectionHttpService {
    inner: Arc<Inner>,
}

impl CollectionHttpService {
    pub fn new(
        repository: ApiCollectionRepository,
        tasks: TaskRegistry,
        blocking: Arc<Semaphore>,
        capture: Option<crate::modules::api_capture::CaptureService>,
        python: Option<super::python::environment::PythonEnvironmentService>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                repository,
                capture,
                python,
                tasks,
                blocking,
                state: Mutex::new(HttpState::default()),
                websockets: Mutex::default(),
                ws_slots: Arc::new(Semaphore::new(super::websocket::MAX_WS_SESSIONS)),
                navigation: Arc::new(Semaphore::new(1)),
                subscriber: AsyncMutex::new(None),
                changed: Notify::new(),
                admission: Mutex::new(()),
                closed: CancellationToken::new(),
                jobs: TaskTracker::new(),
                slots: Arc::new(Semaphore::new(MAX_HTTP_REQUESTS)),
                structure: Arc::new(RwLock::new(())),
                timeout: Duration::from_secs(60),
                ack_timeout: Duration::from_secs(10),
                picker: Mutex::new(None),
                #[cfg(test)]
                test_roots: Mutex::new(Vec::new()),
                #[cfg(feature = "desktop")]
                app: Mutex::new(None),
            }),
        }
    }
    pub async fn subscribe(&self, channel: Channel<CollectionHttpNotice>) -> AppResult<String> {
        let mut slot = self.inner.subscriber.lock().await;
        if self.inner.closed.is_cancelled() {
            return Err(error("closing", "请求工作区正在关闭"));
        }
        if let Some(old) = slot.as_mut() {
            old.cancel.cancel();
            self.cancel_owner(&old.id);
            if tokio::time::timeout(CLOSE_TIMEOUT, &mut old.task)
                .await
                .is_err()
            {
                return Err(
                    error("cleanup_pending", "上一个请求通道仍在释放资源，请稍后重试").retryable(),
                );
            }
            self.inner.tasks.remove(&old.registration);
        }
        *slot = None;
        let _admission = self.inner.admission.lock();
        if self.inner.closed.is_cancelled() {
            return Err(error("closing", "请求工作区正在关闭"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.inner.state.lock().owner = Some(id.clone());
        let registration = self
            .inner
            .tasks
            .register_hosted(id.clone(), "collection-http-channel");
        self.inner
            .tasks
            .set_state(&registration.id, TaskState::Running);
        let cancel = registration.cancellation.clone();
        let (acknowledgements, mut received) = mpsc::channel(1);
        let service = self.clone();
        let owner = id.clone();
        let cancelled = cancel.clone();
        let task_id = registration.id.clone();
        let (rebind, mut changes) = mpsc::channel::<Rebind>(1);
        let task = self.inner.jobs.spawn(async move {
            let mut observer = Some(Observer {
                id: owner.clone(),
                channel,
            });
            loop {
                let change = tokio::select! {
                    biased;
                    _ = cancelled.cancelled() => break,
                    _ = service.inner.closed.cancelled() => break,
                    value = changes.recv() => value,
                    _ = service.forward_notices(&owner, observer.as_ref(), &mut received) => break,
                };
                let Some(change) = change else { break };
                observer = change.observer;
                let _ = received.try_recv();
                if change.ack.send(()).is_err() {
                    break;
                }
            }
            service
                .inner
                .tasks
                .set_state(&task_id, TaskState::Cancelling);
            service.cancel_owner(&owner);
            service.wait_owner(&owner).await;
            service.inner.tasks.remove(&task_id);
        });
        *slot = Some(Subscriber {
            id: id.clone(),
            observation: id.clone(),
            attached: true,
            rebind,
            cancel,
            acknowledgements,
            task,
            registration: registration.id,
        });
        Ok(id)
    }
    async fn forward_notices(
        &self,
        owner: &str,
        observer: Option<&Observer>,
        received: &mut mpsc::Receiver<u32>,
    ) {
        let Some(observer) = observer else {
            return std::future::pending().await;
        };
        let mut sequence = 0u32;
        while let Some(next) = sequence.checked_add(1) {
            sequence = next;
            let executions = self.inner.state.lock().metadata();
            let websockets = self.inner.websockets.lock().metadata(owner);
            let notice = CollectionHttpNotice {
                session_id: observer.id.clone(),
                sequence,
                executions,
                websockets,
            };
            if serde_json::to_vec(&notice).map_or(true, |bytes| bytes.len() > 64 * 1024)
                || observer.channel.send(notice).is_err()
            {
                return;
            }
            if !matches!(tokio::time::timeout(self.inner.ack_timeout, received.recv()).await,
                Ok(Some(value)) if value == sequence)
            {
                return;
            }
            tokio::select! {
                _ = self.inner.changed.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(3)) => {},
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub async fn change_observer(
        &self,
        owner: &str,
        previous: &str,
        next: Option<(String, Channel<CollectionHttpNotice>)>,
    ) -> AppResult<()> {
        validate_id(owner)?;
        validate_id(previous)?;
        let mut slot = self.inner.subscriber.lock().await;
        let closed = || error("channel_closed", "请求进度订阅已经更换或关闭");
        let subscriber = slot
            .as_mut()
            .filter(|value| {
                value.id == owner && value.observation == previous && !value.task.is_finished()
            })
            .ok_or_else(closed)?;
        if let Some((token, _)) = &next {
            validate_id(token)?;
            if subscriber.attached || token == owner || token == previous {
                return Err(closed());
            }
        } else if !subscriber.attached {
            return Ok(());
        }
        let observation = next.as_ref().map(|(id, _)| id.clone());
        let (ack, receipt) = tokio::sync::oneshot::channel();
        subscriber
            .rebind
            .send(Rebind {
                observer: next.map(|(id, channel)| Observer { id, channel }),
                ack,
            })
            .await
            .map_err(|_| closed())?;
        // ACK only once the old channel (and its ACK deadline) is gone.
        receipt.await.map_err(|_| closed())?;
        subscriber.attached = observation.is_some();
        if let Some(id) = observation {
            subscriber.observation = id;
        }
        Ok(())
    }

    pub async fn acknowledge(&self, owner: &str, sequence: u32) -> AppResult<()> {
        validate_id(owner)?;
        let slot = self.inner.subscriber.lock().await;
        let subscriber = slot
            .as_ref()
            .filter(|value| {
                value.attached && value.observation == owner && !value.task.is_finished()
            })
            .ok_or_else(|| error("channel_closed", "请求通道已关闭"))?;
        subscriber
            .acknowledgements
            .try_send(sequence)
            .map_err(|_| error("invalid_ack", "请求进度确认序号无效"))
    }
    fn cancel_owner(&self, owner: &str) {
        let mut state = self.inner.state.lock();
        if state.owner.as_deref() == Some(owner) {
            state.owner = None;
        }
        for active in state.active.values_mut().filter(|run| run.owner == owner) {
            active.cancel.cancel();
            active.meta.state = CollectionHttpState::Cancelling;
            active.meta.version = active.meta.version.saturating_add(1);
        }
        state.finished.retain(|run| run.owner != owner);
        state.bytes = state.finished.iter().map(|run| run.bytes).sum();
        drop(state);
        self.inner.websockets.lock().cancel_owner(owner);
        self.cancel_picker_owner(owner);
        if let Some(python) = &self.inner.python {
            python.cancel_owner(owner);
        }
        self.inner.repository.release_owner_files(owner);
        self.inner.changed.notify_one();
    }
    async fn wait_owner(&self, owner: &str) {
        if let Some(python) = &self.inner.python {
            python.wait_owner(owner).await;
        }
        let done: Vec<_> = self
            .inner
            .state
            .lock()
            .active
            .values()
            .filter(|run| run.owner == owner)
            .map(|run| run.done.clone())
            .collect();
        let mut done = done;
        done.extend(self.inner.websockets.lock().owner_done(owner));
        if let Some(picker) = self
            .inner
            .picker
            .lock()
            .as_ref()
            .filter(|p| p.owner == owner)
        {
            done.push(picker.done.clone());
        }
        futures::future::join_all(done.iter().map(CancellationToken::cancelled)).await;
        self.inner.websockets.lock().release_owner(owner);
    }
    pub async fn disconnect(&self, owner: &str) -> AppResult<()> {
        validate_id(owner)?;
        let mut slot = self.inner.subscriber.lock().await;
        if let Some(subscriber) = slot.as_mut().filter(|value| value.observation == owner) {
            subscriber.cancel.cancel();
            self.cancel_owner(&subscriber.id);
            if tokio::time::timeout(CLOSE_TIMEOUT, &mut subscriber.task)
                .await
                .is_err()
            {
                return Err(error("cleanup_pending", "请求仍在释放资源，请稍后重试").retryable());
            }
            self.inner.tasks.remove(&subscriber.registration);
            *slot = None;
        }
        Ok(())
    }
    pub async fn structure_change(&self) -> AppResult<OwnedRwLockWriteGuard<()>> {
        self.inner
            .structure
            .clone()
            .try_write_owned()
            .map_err(|_| error("busy", "请求正在启动或目录正在变更，请稍后重试").retryable())
    }

    pub(super) async fn route(
        &self,
        url: &reqwest::Url,
        settings: &super::settings::CollectionRequestSettings,
        node_id: &str,
        execution_id: &str,
        tunnel_only: bool,
        redactor: Option<Arc<aho_corasick::AhoCorasick>>,
    ) -> AppResult<Option<crate::modules::api_capture::collections::CollectionRoute>> {
        super::protocol::validate_capture_protocol(settings.protocol, settings.follow_debug)?;
        if let Some(capture) = &self.inner.capture {
            let route = capture
                .collection_route(
                    url,
                    settings.follow_debug,
                    crate::modules::api_capture::domain::CollectionCaptureSource {
                        node_id: node_id.into(),
                        execution_id: execution_id.into(),
                    },
                    settings.verify_ssl,
                    tunnel_only,
                    redactor,
                )
                .await?;
            if route.proxy.is_some()
                && !route.following()
                && (settings.protocol == super::protocol::CollectionProtocol::Http3
                    || (settings.protocol == super::protocol::CollectionProtocol::Http2
                        && url.scheme() == "http"))
            {
                return Err(error(
                    "proxy_protocol_incompatible",
                    "当前上游 HTTP 代理不支持此协议组合，请使用 HTTPS HTTP/2 或 HTTP/1.1",
                ));
            }
            return Ok(Some(route));
        }
        if settings.follow_debug {
            return Err(error("capture_unavailable", "调试捕获不可用"));
        }
        Ok(None)
    }

    pub async fn start(
        &self,
        request: StartCollectionHttpRequest,
    ) -> AppResult<CollectionHttpExecution> {
        validate_id(&request.owner_id)?;
        validate_id(&request.execution_id)?;
        validate_id(&request.node_id)?;
        if self.inner.closed.is_cancelled() {
            return Err(error("closing", "请求工作区正在关闭"));
        }
        super::environment::validate_template_target(&request.url, false)?;
        super::configuration::validate_configuration(
            super::domain::CollectionNodeKind::Http,
            &request.configuration,
        )?;
        if let Some(http) = &request.http {
            super::body::validate_http(http)?;
        }
        let signature_request = request.clone();
        let signature_job = {
            let _admission = self.inner.admission.lock();
            if self.inner.closed.is_cancelled() {
                return Err(error("closing", "请求工作区正在关闭"));
            }
            let permit = self
                .inner
                .blocking
                .clone()
                .try_acquire_owned()
                .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
            self.inner.jobs.spawn_blocking(move || {
                let _permit = permit;
                let bytes = super::body::encode_bounded(
                    &signature_request,
                    super::body::MAX_DEFINITION_BYTES,
                )?;
                Ok::<[u8; 32], crate::error::AppErrorDto>(Sha256::digest(&bytes).into())
            })
        };
        let signature = signature_job
            .await
            .map_err(|_| error("worker_failed", "无法冻结请求快照"))??;
        let _structure = self
            .inner
            .structure
            .clone()
            .try_read_owned()
            .map_err(|_| error("busy", "目录正在变更，请稍后重试").retryable())?;
        let _admission = self.inner.admission.lock();
        if self.inner.closed.is_cancelled() {
            return Err(error("closing", "请求工作区正在关闭"));
        }
        let mut state = self.inner.state.lock();
        if state.owner.as_deref() != Some(&request.owner_id) {
            return Err(error("channel_closed", "请求工作区连接已关闭，请重新连接"));
        }
        if let Some(existing) = state.active.get(&request.execution_id) {
            return if existing.signature == signature {
                Ok(existing.meta.clone())
            } else {
                Err(error("mutation_conflict", "执行标识已用于其他请求快照"))
            };
        }
        if let Some(existing) = state
            .finished
            .iter()
            .find(|run| run.meta.execution_id == request.execution_id)
        {
            return if existing.signature == signature {
                Ok(existing.meta.clone())
            } else {
                Err(error("mutation_conflict", "执行标识已用于其他请求快照"))
            };
        }
        if state
            .active
            .values()
            .any(|run| run.meta.node_id == request.node_id)
        {
            return Err(error("request_busy", "此接口已有进行中的请求").retryable());
        }
        let slot = self
            .inner
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("request_limit", "最多同时执行 4 个请求").retryable())?;
        let registration = self
            .inner
            .tasks
            .register_hosted(request.node_id.clone(), "collection-http-request");
        self.inner
            .tasks
            .set_state(&registration.id, TaskState::Running);
        let meta = CollectionHttpExecution {
            execution_id: request.execution_id.clone(),
            node_id: request.node_id.clone(),
            method: request.method,
            state: CollectionHttpState::Preparing,
            started_at: chrono::Utc::now().to_rfc3339(),
            version: 1,
            status: None,
            protocol: None,
            received_bytes: 0,
            duration_ms: 0,
            truncated: false,
            response_available: false,
            error: None,
            warning: None,
        };
        let done = CancellationToken::new();
        let cancel = registration.cancellation.clone();
        state.clear_nodes(&HashSet::from([request.node_id.clone()]));
        state.active.insert(
            request.execution_id.clone(),
            Active {
                started: Instant::now(),
                owner: request.owner_id.clone(),
                signature,
                meta: meta.clone(),
                cancel: cancel.clone(),
                done: done.clone(),
            },
        );
        let service = self.clone();
        let context = self.context(request.execution_id.clone(), cancel, false);
        self.inner.jobs.spawn(async move {
            service
                .run(request, context, signature, registration.id, done, slot)
                .await;
        });
        drop(state);
        self.inner.changed.notify_one();
        Ok(meta)
    }

    pub(super) fn context(
        &self,
        execution_id: String,
        cancel: CancellationToken,
        websocket: bool,
    ) -> Arc<RunContext> {
        let setup_jobs = TaskTracker::new();
        let auxiliary = super::http_drivers::Drivers::new(setup_jobs.clone());
        Arc::new(RunContext {
            websocket,
            cancel,
            cleanup: CancellationToken::new(),
            started: Instant::now(),
            timeout: self.inner.timeout,
            blocking_slots: self.inner.blocking.clone(),
            setup_jobs,
            auxiliary,
            upload_released: Mutex::new(None),
            connection: Mutex::new(None),
            quic: Mutex::new(None),
            route: Mutex::new(None),
            follow_registrations: Mutex::new(Vec::new()),
            #[cfg(test)]
            test_roots: self.inner.test_roots.lock().clone(),
            history: Mutex::new(None),
            script_output: Mutex::new(None),
            network_started: std::sync::atomic::AtomicBool::new(false),
            warning: Mutex::new(None),
            service: self.clone(),
            execution_id,
        })
    }

    async fn finish_history(
        &self,
        context: &Arc<RunContext>,
        outcome: &AppResult<http_transport::ReceivedHttp>,
        cancelled: bool,
    ) -> AppResult<()> {
        let draft = context.history.lock().take();
        let Some(mut draft) = draft else {
            return Ok(());
        };
        if !context
            .network_started
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        let meta = self
            .inner
            .state
            .lock()
            .active
            .get(&context.execution_id)
            .map(|run| run.meta.clone())
            .ok_or_else(|| error("history_unavailable", "请求终态无法读取"))?;
        let state = if cancelled {
            CollectionHttpState::Cancelled
        } else if outcome.is_ok() {
            CollectionHttpState::Completed
        } else {
            CollectionHttpState::Failed
        };
        let mut status = meta.status;
        if let Ok(response) = outcome {
            status = Some(response.status);
            draft.payload.response_headers = response.headers.clone();
            let (body, more) = super::history::preview_text(
                &response.body,
                super::history::MAX_HISTORY_RESPONSE_PREVIEW,
            );
            draft.payload.response_body = body;
            draft.payload.response_encoding = response.encoding;
            draft.payload.response_truncated = response.truncated || more;
        } else if !cancelled {
            draft.payload.failure = outcome.as_ref().err().map(|cause| cause.message.clone());
        }
        let url = reqwest::Url::parse(&draft.payload.request_url)
            .map_err(|_| error("invalid_history", "请求地址无效"))?;
        self.inner
            .repository
            .append_history(
                &draft.collection_id,
                super::history::CollectionHistoryEntry {
                    id: context.execution_id.clone(),
                    node_id: Some(draft.node_id),
                    name: draft.name,
                    method: meta.method,
                    target: url.origin().ascii_serialization(),
                    state,
                    status,
                    started_at: meta.started_at,
                    duration_ms: context
                        .started
                        .elapsed()
                        .as_millis()
                        .min(u128::from(u32::MAX)) as u32,
                    received_bytes: meta.received_bytes,
                },
                draft.payload,
            )
            .await
    }

    async fn run(
        &self,
        request: StartCollectionHttpRequest,
        context: Arc<RunContext>,
        signature: [u8; 32],
        registration: String,
        done: CancellationToken,
        slot: OwnedSemaphorePermit,
    ) {
        let outcome = std::panic::AssertUnwindSafe(async {
            let prepared =
                http_transport::prepare(&self.inner.repository, &request, &context, None).await?;
            http_transport::execute(&request, prepared, &context, &self.inner.repository).await
        })
        .catch_unwind()
        .await
        .unwrap_or_else(|_| Err(error("worker_failed", "请求任务异常结束")));
        context.cleanup.cancel();
        let connection = context.connection.lock().take();
        if let Some(connection) = connection {
            connection.abort();
            let _ = connection.await;
        }
        let quic = context.quic.lock().take();
        if let Some(quic) = quic {
            quic.close().await;
        }
        context.auxiliary.close().await;
        context.setup_jobs.close();
        context.setup_jobs.wait().await;
        let upload_released = context.upload_released.lock().clone();
        if let Some(released) = upload_released {
            // The HTTP connection can retain a backpressured Body after its
            // response future is dropped. Wait for the actual File destructor.
            released.cancelled().await;
        }
        context.follow_registrations.lock().clear();
        context.route.lock().take();
        let cancelled = context.cancel.is_cancelled();
        if let Err(_cause) = self.finish_history(&context, &outcome, cancelled).await {
            *context.warning.lock() = Some(error(
                "history_save_failed",
                "请求已结束，但历史记录保存失败，请稍后重试",
            ));
        }
        let mut state = self.inner.state.lock();
        if let Some(mut active) = state.active.remove(&request.execution_id) {
            active.meta.duration_ms = context
                .started
                .elapsed()
                .as_millis()
                .min(u128::from(u32::MAX)) as u32;
            active.meta.version = active.meta.version.saturating_add(1);
            active.meta.warning = context.warning.lock().clone();
            let response = if cancelled {
                active.meta.state = CollectionHttpState::Cancelled;
                active.meta.error = None;
                None
            } else {
                match outcome {
                    Ok(response) => {
                        active.meta.state = CollectionHttpState::Completed;
                        active.meta.status = Some(response.status);
                        active.meta.protocol = Some(response.protocol);
                        active.meta.truncated = response.truncated;
                        active.meta.response_available = true;
                        Some(CollectionHttpResponse {
                            execution: active.meta.clone(),
                            headers: response.headers,
                            body: response.body,
                            encoding: response.encoding,
                            note: response.note,
                            redacted: response.redacted,
                            script_output: context.script_output.lock().clone(),
                        })
                    }
                    Err(cause) => {
                        active.meta.state = CollectionHttpState::Failed;
                        active.meta.error = Some(cause);
                        None
                    }
                }
            };
            let response = response.or_else(|| {
                let output = context.script_output.lock().clone()?;
                active.meta.response_available = true;
                Some(CollectionHttpResponse {
                    execution: active.meta.clone(),
                    headers: Vec::new(),
                    body: String::new(),
                    encoding: CollectionHttpBodyEncoding::Text,
                    note: active
                        .meta
                        .error
                        .as_ref()
                        .map(|cause| cause.message.clone()),
                    redacted: true,
                    script_output: Some(output),
                })
            });
            self.inner.tasks.set_state(
                &registration,
                match active.meta.state {
                    CollectionHttpState::Completed => TaskState::Completed,
                    CollectionHttpState::Cancelled => TaskState::Cancelled,
                    _ => TaskState::Failed,
                },
            );
            if state.owner.as_deref() == Some(&request.owner_id)
                && !self.inner.closed.is_cancelled()
            {
                let bytes = response.as_ref().map_or(0, |response| {
                    response.body.len()
                        + response.script_output.as_ref().map_or(0, String::len)
                        + response
                            .headers
                            .iter()
                            .map(|header| header.name.len() + header.value.len())
                            .sum::<usize>()
                });
                state.bytes += bytes;
                state.finished.push_back(Finished {
                    owner: request.owner_id,
                    signature,
                    meta: active.meta,
                    response,
                    bytes,
                });
                state.trim();
            }
        }
        drop(state);
        self.inner.tasks.remove(&registration);
        drop(slot);
        done.cancel();
        self.inner.changed.notify_one();
    }

    pub async fn stop_nodes(&self, ids: &HashSet<String>) -> AppResult<()> {
        if ids.len() > 10_000 {
            return Err(error("node_limit", "目录节点数量超过上限"));
        }
        for id in ids {
            validate_id(id)?;
        }
        let mut done = {
            let mut state = self.inner.state.lock();
            state
                .active
                .values_mut()
                .filter(|run| ids.contains(&run.meta.node_id))
                .map(|run| {
                    run.cancel.cancel();
                    run.meta.state = CollectionHttpState::Cancelling;
                    run.meta.version = run.meta.version.saturating_add(1);
                    run.done.clone()
                })
                .collect::<Vec<_>>()
        };
        done.extend(self.inner.websockets.lock().cancel_nodes(ids));
        if let Some(picker) = self
            .inner
            .picker
            .lock()
            .as_ref()
            .filter(|p| ids.contains(&p.node))
        {
            picker.cancel.cancel();
            picker.control.cancel();
            done.push(picker.done.clone());
        }
        if let Some(python) = &self.inner.python {
            python.stop_nodes(ids).await;
        }
        self.inner.changed.notify_one();
        tokio::time::timeout(
            CLOSE_TIMEOUT,
            futures::future::join_all(done.iter().map(CancellationToken::cancelled)),
        )
        .await
        .map_err(|_| error("cleanup_pending", "请求仍在释放资源，请稍后重试").retryable())?;
        Ok(())
    }
    pub async fn close_node(&self, owner: &str, id: &str) -> AppResult<()> {
        self.stop_node(owner, id).await?;
        self.release_nodes(&HashSet::from([id.to_owned()]));
        Ok(())
    }
    pub async fn stop_node(&self, owner: &str, id: &str) -> AppResult<()> {
        validate_id(owner)?;
        validate_id(id)?;
        let _structure = self.structure_change().await?;
        {
            let state = self.inner.state.lock();
            if state.owner.as_deref() != Some(owner) {
                return Err(error("channel_closed", "请求工作区连接已关闭"));
            }
        }
        let ids = HashSet::from([id.to_owned()]);
        self.stop_nodes(&ids).await?;
        Ok(())
    }
    pub fn release_nodes(&self, ids: &HashSet<String>) {
        self.inner.repository.release_file_grants(ids);
        self.inner.state.lock().clear_nodes(ids);
        self.inner.websockets.lock().release_nodes(ids);
        self.inner.changed.notify_one();
    }
    pub fn response(&self, owner: &str, id: &str) -> AppResult<CollectionHttpResponse> {
        validate_id(owner)?;
        validate_id(id)?;
        self.inner
            .state
            .lock()
            .finished
            .iter()
            .find(|run| run.owner == owner && run.meta.execution_id == id)
            .and_then(|run| run.response.clone())
            .ok_or_else(|| {
                error(
                    "response_unavailable",
                    "响应预览已回收或尚未完成，请重新发送",
                )
            })
    }
    pub fn shutdown(&self) {
        let _admission = self.inner.admission.lock();
        self.inner.closed.cancel();
        self.inner.slots.close();
        self.inner.ws_slots.close();
        self.inner.navigation.close();
        let owner = self.inner.state.lock().owner.clone();
        if let Some(owner) = owner {
            self.cancel_owner(&owner);
        }
        if let Some(picker) = self.inner.picker.lock().as_ref() {
            picker.cancel.cancel();
            picker.control.cancel();
        }
        self.inner.jobs.close();
    }
    pub async fn wait_for_shutdown(&self) {
        self.inner.jobs.wait().await;
        self.inner.state.lock().finished.clear();
        self.inner.state.lock().bytes = 0;
        *self.inner.websockets.lock() = websocket::State::default();
    }
}
