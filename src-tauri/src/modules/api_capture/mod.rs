mod actions;
mod certificate;
pub(crate) mod collections;
mod connection;
pub mod domain;
pub mod history;
mod proxy;
mod store;
pub(crate) mod system_proxy;
use futures::FutureExt;
#[cfg(test)]
mod latency_tests;
#[cfg(test)]
mod tests;

use crate::{
    error::{AppErrorDto, AppResult},
    tasks::{TaskRegistry, TaskState},
};
use certificate::Authority;
use domain::*;
use parking_lot::Mutex;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use store::CaptureStore;
use tauri::ipc::Channel;
use tokio::{
    sync::{Mutex as AsyncMutex, Notify, Semaphore, mpsc},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

pub(super) struct Inner {
    pub store: Mutex<CaptureStore>,
    pub changed: Notify,
    pub blocking: Arc<Semaphore>,
    pub shutdown: CancellationToken,
    pub tls_jobs: tokio_util::task::TaskTracker,
    follows: Mutex<std::collections::HashMap<std::net::SocketAddr, Arc<collections::FollowInfo>>>,
}
struct Running {
    cancel: CancellationToken,
    task: JoinHandle<AppResult<()>>,
    task_id: String,
    route: collections::SessionRoute,
}
struct Subscriber {
    id: String,
    cancel: CancellationToken,
    ack: mpsc::Sender<u32>,
    detach: CancellationToken,
    task: JoinHandle<bool>,
}
#[derive(Default)]
enum Subscription {
    #[default]
    Closed,
    Attached(Subscriber),
    Detached(String),
}
#[derive(Clone)]
pub struct CaptureService {
    pub history: crate::infrastructure::capture_history_repository::CaptureHistoryRepository,
    inner: Arc<Inner>,
    running: Arc<AsyncMutex<Option<Running>>>,
    subscriber: Arc<AsyncMutex<Subscription>>,
    certificate_lock: Arc<AsyncMutex<()>>,
    replay_gate: Arc<Semaphore>,
    certificate_path: PathBuf,
    proxy_path: PathBuf,
    tasks: TaskRegistry,
    closed: Arc<AtomicBool>,
    certificate_busy: Arc<AtomicBool>,
}
fn error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(format!("capture.{code}"), message)
}
impl CaptureService {
    pub fn new(path: &Path, tasks: TaskRegistry, blocking: Arc<Semaphore>) -> Self {
        Self {
            history:
                crate::infrastructure::capture_history_repository::CaptureHistoryRepository::new(
                    path,
                    blocking.clone(),
                ),
            inner: Arc::new(Inner {
                store: Mutex::new(CaptureStore::default()),
                changed: Notify::new(),
                blocking,
                shutdown: CancellationToken::new(),
                tls_jobs: tokio_util::task::TaskTracker::new(),
                follows: Mutex::new(Default::default()),
            }),
            running: Arc::new(AsyncMutex::new(None)),
            subscriber: Arc::default(),
            certificate_lock: Arc::new(AsyncMutex::new(())),
            replay_gate: Arc::new(Semaphore::new(1)),
            certificate_path: path.join("capture-ca.dpapi"),
            proxy_path: path.join("capture-proxy.dpapi"),
            tasks,
            closed: Arc::new(AtomicBool::new(false)),
            certificate_busy: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn status(&self) -> CaptureStatus {
        self.inner.store.lock().status.clone()
    }
    pub fn list(&self) -> Vec<CaptureSummary> {
        self.inner
            .store
            .lock()
            .records
            .iter()
            .map(|r| r.lock().summary())
            .collect()
    }
    pub fn detail(&self, id: u32) -> AppResult<CaptureRecord> {
        self.inner
            .store
            .lock()
            .records
            .iter()
            .find_map(|r| {
                let r = r.lock();
                (r.data.summary.id == id).then(|| r.snapshot())
            })
            .ok_or_else(|| error("not_found", "此记录已清空或超过保留上限"))
    }
    pub fn favorite(&self, id: u32, value: bool) -> AppResult<()> {
        let mut store = self.inner.store.lock();
        let record = store
            .records
            .iter()
            .find(|r| r.lock().data.summary.id == id)
            .ok_or_else(|| error("not_found", "此记录已不在捕获列表中"))?;
        record.lock().data.summary.favorite = value;
        store.changed();
        self.inner.changed.notify_one();
        Ok(())
    }
    pub fn clear(&self) {
        self.inner.store.lock().clear();
        self.inner.changed.notify_one();
    }
    pub fn pause(&self, paused: bool) -> AppResult<CaptureStatus> {
        let mut store = self.inner.store.lock();
        if !store.status.running {
            return Err(error("not_running", "请先启动捕获"));
        }
        store.status.paused = paused;
        store.changed();
        self.inner.changed.notify_one();
        Ok(store.status.clone())
    }
    pub async fn subscribe(&self, channel: Channel<CaptureNotice>) -> AppResult<String> {
        let mut slot = self.subscriber.lock().await;
        if self.closed.load(Ordering::Acquire) {
            return Err(error("closing", "应用正在退出"));
        }
        if matches!(&*slot, Subscription::Attached(s) if !s.task.is_finished()) {
            return Err(error("already_subscribed", "捕获页面已经连接"));
        }
        if let Subscription::Attached(old) = std::mem::take(&mut *slot) {
            let _ = old.task.await;
        }
        let registration = self.tasks.register("api-capture", "capture-channel");
        self.tasks.set_state(&registration.id, TaskState::Running);
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = registration.cancellation.clone();
        let inner = self.inner.clone();
        let session = id.clone();
        let cancelled = cancel.clone();
        let (ack, mut received) = mpsc::channel::<u32>(1);
        let service = self.clone();
        let detach = CancellationToken::new();
        let handoff = detach.clone();
        let notices = async move {
            let mut sequence = 0u32;
            loop {
                sequence = sequence.wrapping_add(1);
                let status = inner.store.lock().status.clone();
                if channel
                    .send(CaptureNotice {
                        session_id: session.clone(),
                        sequence,
                        status,
                    })
                    .is_err()
                {
                    break;
                }
                let acknowledged = tokio::select! {
                    _ = cancelled.cancelled() => false,
                    _ = inner.shutdown.cancelled() => false,
                    result = tokio::time::timeout(Duration::from_secs(10), received.recv()) => matches!(result, Ok(Some(value)) if value == sequence),
                };
                if !acknowledged {
                    break;
                }
                tokio::select! {
                    _ = cancelled.cancelled() => break,
                    _ = inner.shutdown.cancelled() => break,
                    _ = inner.changed.notified() => {},
                    _ = tokio::time::sleep(Duration::from_secs(3)) => {},
                }
                tokio::select! {
                    _ = cancelled.cancelled() => break,
                    _ = inner.shutdown.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {},
                }
            }
        };
        let task = tokio::spawn(async move {
            // An actual delivery failure, expired ACK or cancellation wins a race
            // with a requested handoff. Only the latter may leave the listener alive.
            let detached = tokio::select! {
                biased;
                () = notices => false,
                () = handoff.cancelled() => !registration.cancellation.is_cancelled()
                    && !service.closed.load(Ordering::Acquire),
            };
            if !detached {
                registration.cancellation.cancel();
                if let Err(e) = service.stop().await {
                    tracing::error!(code = %e.code, "Capture proxy cleanup failed");
                }
            }
            service.tasks.remove(&registration.id);
            detached
        });
        *slot = Subscription::Attached(Subscriber {
            id: id.clone(), cancel, ack, task, detach,
        });
        Ok(id)
    }
    pub async fn acknowledge(&self, id: &str, sequence: u32) -> AppResult<()> {
        let subscriber = self.subscriber.lock().await;
        let s = match &*subscriber {
            Subscription::Attached(s) if s.id == id => s,
            _ => return Err(error("channel_closed", "捕获连接已关闭")),
        };
        s.ack
            .try_send(sequence)
            .map_err(|_| error("invalid_ack", "捕获确认序号无效"))
    }
    pub async fn detach(&self, id: &str) -> AppResult<()> {
        let mut slot = self.subscriber.lock().await;
        match &*slot {
            Subscription::Detached(current) if current == id => return Ok(()),
            Subscription::Attached(s) if s.id == id && !s.task.is_finished() => {},
            _ => return Err(error("channel_closed", "捕获连接已关闭")),
        }
        drop(self.running.lock().await);
        let Subscription::Attached(s) = std::mem::take(&mut *slot) else {
            return Err(error("channel_closed", "捕获连接已关闭"));
        };
        s.detach.cancel();
        let detached = s.task.await.unwrap_or(false);
        if !detached {
            return Err(error("channel_closed", "捕获连接已关闭"));
        }
        *slot = Subscription::Detached(id.to_owned());
        Ok(())
    }

    pub async fn close_detached(&self) -> AppResult<()> {
        let mut slot = self.subscriber.lock().await;
        if matches!(*slot, Subscription::Detached(_)) {
            if self.running.lock().await.is_some() {
                self.stop().await?;
            }
            *slot = Subscription::Closed;
        }
        Ok(())
    }

    pub async fn disconnect(&self, id: &str) {
        let mut slot = self.subscriber.lock().await;
        if matches!(&*slot, Subscription::Attached(s) if s.id == id)
            && let Subscription::Attached(s) = std::mem::take(&mut *slot)
        {
            s.cancel.cancel();
            let _ = s.task.await;
        }
    }
    pub async fn start(&self, request: CaptureListenRequest) -> AppResult<CaptureStatus> {
        let address = proxy::listen_address(&request)?;
        let subscription = self.subscriber.lock().await;
        let consumer = match &*subscription {
            Subscription::Attached(s) if !s.task.is_finished() && !s.cancel.is_cancelled() => s.cancel.clone(),
            _ => return Err(error("channel_closed", "请先连接捕获页面")),
        };
        let mut running = self.running.lock().await;
        drop(subscription);
        if self.certificate_busy.load(Ordering::Acquire) {
            return Err(error("certificate_busy", "请等待证书操作完成"));
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(error("closing", "应用正在退出"));
        }
        if running.as_ref().is_some_and(|r| !r.task.is_finished()) {
            return Err(error("already_running", "请先停止捕获再修改代理地址"));
        }
        if let Some(old) = running.take() {
            let _ = old.task.await;
            self.tasks.remove(&old.task_id);
        }
        // Prepare trust and network state before binding; failures leave no listener.
        let collection_authority = self.load_authority(cfg!(windows)).await?;
        let authority = if let Some(ca) = collection_authority.clone() {
            let check = ca.clone();
            if self.blocking(move || Ok(check.status()?.installed)).await? {
                Some(ca)
            } else {
                None
            }
        } else {
            None
        };
        let path = self.proxy_path.clone();
        self.blocking(move || system_proxy::recover(&path)).await?;
        let plan = if request.system_proxy {
            Some(
                self.blocking(move || system_proxy::Plan::prepare(address))
                    .await?,
            )
        } else {
            None
        };
        let upstream = if let Some(plan) = &plan {
            plan.upstream.clone()
        } else {
            self.blocking(move || system_proxy::read_upstream(Some(address)))
                .await?
        };
        let client = connection::ClientFactory::new(upstream.clone());
        let check = client.clone();
        self.blocking(move || check.build(false).map(drop)).await?;
        let listener = proxy::bind(address).map_err(|_| {
            error(
                "bind_failed",
                "代理地址无法监听，请检查 IP 是否属于本机或端口是否被占用",
            )
        })?;
        if consumer.is_cancelled() {
            return Err(error("channel_closed", "捕获页面已关闭"));
        }
        // Reserve one of the four blocking slots for the lease lifetime. Cleanup
        // still owns its slot when application shutdown closes the semaphore.
        let lease = if let Some(plan) = plan {
            let permit = self
                .inner
                .blocking
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| error("closing", "应用正在退出"))?;
            let path = self.proxy_path.clone();
            Some(
                tokio::task::spawn_blocking(move || {
                    let lease = plan.activate(&path)?;
                    Ok::<_, crate::error::AppErrorDto>((permit, lease))
                })
                .await
                .map_err(|_| error("worker_failed", "系统代理接管失败"))??,
            )
        } else {
            None
        };
        let task = self.tasks.register_hosted("api-capture", "capture-listener");
        self.tasks.set_state(&task.id, TaskState::Running);
        let cancel = task.cancellation.clone();
        let inner = self.inner.clone();
        let stopped = cancel.clone();
        {
            let mut store = inner.store.lock();
            store.status.running = true;
            store.status.system_proxy = request.system_proxy;
            store.status.error = None;
            store.status.paused = false;
            store.status.address = address.to_string();
            store.changed();
        }
        inner.changed.notify_one();
        let proxy_path = self.proxy_path.clone();
        let route = collections::SessionRoute {
            address,
            authority: collection_authority,
            upstream: upstream.clone(),
            cancel: cancel.clone(),
            system_proxy: request.system_proxy,
        };
        let history = self.history.clone();
        let history_started = chrono::Utc::now().to_rfc3339();
        let history_name = format!("捕获 {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
        let history_id = uuid::Uuid::new_v4().to_string();
        let handle = tokio::spawn(async move {
            let outcome = std::panic::AssertUnwindSafe(proxy::run(
                listener,
                client,
                authority,
                upstream,
                inner.clone(),
                stopped,
            ))
            .catch_unwind()
            .await;
            let restored = if let Some((permit, proxy_lease)) = lease {
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    proxy_lease.restore(&proxy_path)
                })
                .await
                .unwrap_or_else(|_| {
                    Err(error(
                        "proxy_restore_failed",
                        "系统代理还原失败，请重试停止捕获",
                    ))
                })
            } else {
                Ok(())
            };
            let result = restored
                .and_then(|()| outcome.map_err(|_| error("worker_failed", "捕获服务异常停止")));
            let snapshot_inner = inner.clone();
            let archived = history
                .append_with(move || {
                    let records = snapshot_inner
                        .store
                        .lock()
                        .records
                        .iter()
                        .filter_map(|r| {
                            let record = r.lock();
                            (record.data.summary.started_at >= history_started)
                                .then(|| record.snapshot())
                        })
                        .collect::<Vec<_>>();
                    history::CaptureHistorySession {
                        entry: history::CaptureHistoryEntry {
                            id: history_id,
                            name: history_name,
                            started_at: history_started,
                            count: records.len() as u32,
                        },
                        records,
                    }
                })
                .await;
            let result = result.and(archived);
            let mut store = inner.store.lock();
            store.status.running = false;
            store.status.system_proxy = false;
            store.status.error = result.as_ref().err().map(|e| e.message.clone());
            store.status.paused = false;
            store.changed();
            inner.changed.notify_one();
            result
        });
        *running = Some(Running {
            cancel,
            task: handle,
            task_id: task.id,
            route,
        });
        Ok(self.status())
    }
    pub async fn recover_proxy(&self) -> AppResult<()> {
        let _guard = self.running.lock().await;
        let path = self.proxy_path.clone();
        let result = self.blocking(move || system_proxy::recover(&path)).await;
        self.inner.store.lock().status.error = result.as_ref().err().map(|e| e.message.clone());
        result
    }
    pub async fn stop(&self) -> AppResult<()> {
        let mut slot = self.running.lock().await;
        if let Some(run) = slot.take() {
            run.cancel.cancel();
            let result = run.task.await;
            self.tasks.set_state(&run.task_id, TaskState::Cancelled);
            self.tasks.remove(&run.task_id);
            result.map_err(|_| error("worker_failed", "捕获停止失败"))?
        } else if !self.closed.load(Ordering::Acquire) {
            let path = self.proxy_path.clone();
            let result = self.blocking(move || system_proxy::recover(&path)).await;
            let mut store = self.inner.store.lock();
            store.status.error = result.as_ref().err().map(|e| e.message.clone());
            store.changed();
            self.inner.changed.notify_one();
            result
        } else {
            Ok(())
        }
    }
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let permit = self
            .inner
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| error("closing", "应用正在退出"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            f()
        })
        .await
        .map_err(|_| error("worker_failed", "证书操作未能完成"))?
    }
    async fn load_authority(&self, create: bool) -> AppResult<Option<Arc<Authority>>> {
        let _guard = self.certificate_lock.lock().await;
        let path = self.certificate_path.clone();
        self.blocking(move || Authority::load(&path, create)).await
    }
    pub async fn certificate_status(&self) -> AppResult<CaptureCertificateStatus> {
        match self.load_authority(false).await? {
            Some(ca) => self.blocking(move || ca.status()).await,
            None => Ok(CaptureCertificateStatus {
                available: cfg!(windows),
                installed: false,
                fingerprint: String::new(),
                subject: certificate::SUBJECT.into(),
            }),
        }
    }
    pub async fn certificate_trust(
        &self,
        install: bool,
        confirmed: bool,
    ) -> AppResult<CaptureCertificateStatus> {
        if !confirmed {
            return Err(error(
                "confirmation_required",
                "请确认当前用户的证书信任变更",
            ));
        }
        if self.certificate_busy.swap(true, Ordering::AcqRel) {
            return Err(error("certificate_busy", "证书操作正在进行"));
        }
        struct Reset(Arc<AtomicBool>);
        impl Drop for Reset {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _reset = Reset(self.certificate_busy.clone());
        self.stop().await?;
        let ca = self.load_authority(install).await?;
        if let Some(ca) = ca {
            self.blocking(move || {
                certificate::trust(&ca.der, Some(install))?;
                ca.status()
            })
            .await
        } else {
            self.certificate_status().await
        }
    }
    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::Release);
        self.history.shutdown();
        self.inner.shutdown.cancel();
    }
    pub async fn wait_for_shutdown(&self) {
        if let Err(e) = self.stop().await {
            tracing::error!(code = %e.code, "Capture proxy shutdown failed");
        }
        let mut slot = self.subscriber.lock().await;
        if let Subscription::Attached(s) = std::mem::take(&mut *slot) {
            s.cancel.cancel();
            let _ = s.task.await;
        }
        self.history.wait().await;
    }
}
