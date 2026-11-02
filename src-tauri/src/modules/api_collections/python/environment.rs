use super::{process::Context, *};
mod deletion;
mod execution;
mod probe;
mod storage;
mod venv;
use crate::modules::api_collections::domain::{error, validate_id};
use crate::{
    error::AppResult,
    tasks::{TaskRegistry, TaskState},
};
use futures::FutureExt;
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use storage::*;
use tokio::sync::{Semaphore, watch};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Clone)]
enum Outcome {
    Discovery(CollectionPythonDiscovery),
    Environment(CollectionPythonEnvironment),
    Status(Option<CollectionPythonEnvironment>),
    Cleared,
}
struct Active {
    owner: String,
    node: String,
    signature: String,
    cancel: CancellationToken,
    done: CancellationToken,
    result: watch::Receiver<Option<AppResult<Outcome>>>,
}
pub(crate) struct Owner {
    pub id: String,
    pub node: String,
    pub collection: String,
    pub cancel: CancellationToken,
    pub reservation: tokio::sync::OwnedRwLockReadGuard<()>,
}
#[derive(Clone)]
struct Candidate {
    dto: CollectionPythonCandidate,
    #[cfg(windows)]
    path: PathBuf,
    identity: String,
}
#[derive(Clone)]
struct Uv {
    dto: CollectionUvStatus,
    #[cfg(windows)]
    path: Option<PathBuf>,
    #[cfg(windows)]
    identity: Option<String>,
}
#[derive(Clone)]
struct Cache {
    at: Instant,
    candidates: Vec<Candidate>,
    uv: Uv,
}
struct Inner {
    root: PathBuf,
    blocking: Arc<Semaphore>,
    tasks: TaskRegistry,
    jobs: TaskTracker,
    closed: CancellationToken,
    serial: Arc<Semaphore>,
    active: Mutex<HashMap<String, Active>>,
    running: Mutex<HashMap<String, execution::Running>>,
    #[cfg_attr(not(windows), allow(dead_code))]
    script_slots: Arc<Semaphore>,
    cache: Mutex<Option<Cache>>,
    #[cfg(all(windows, test))]
    test_paths: Mutex<Option<super::discovery::Paths>>,
    #[cfg(all(windows, test))]
    test_venv_timeout: Mutex<Option<Duration>>,
}
#[derive(Clone)]
pub struct PythonEnvironmentService {
    inner: Arc<Inner>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    version: u8,
    collection_id: String,
    python_path: PathBuf,
    python_identity: String,
    python_version: String,
    uv_version: String,
    revision: u32,
    runtime: u8,
}
impl PythonEnvironmentService {
    pub fn new(app_data: &Path, tasks: TaskRegistry, blocking: Arc<Semaphore>) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: app_data.join("collection-python"),
                blocking,
                tasks,
                jobs: TaskTracker::new(),
                closed: CancellationToken::new(),
                serial: Arc::new(Semaphore::new(1)),
                active: Mutex::new(HashMap::new()),
                running: Mutex::new(HashMap::new()),
                script_slots: Arc::new(Semaphore::new(2)),
                cache: Mutex::new(None),
                #[cfg(all(windows, test))]
                test_paths: Mutex::new(None),
                #[cfg(all(windows, test))]
                test_venv_timeout: Mutex::new(None),
            }),
        }
    }
    async fn operation<F, Fut>(
        &self,
        key: String,
        signature: String,
        owner: Owner,
        job: F,
    ) -> AppResult<Outcome>
    where
        F: FnOnce(Context) -> Fut + Send + 'static,
        Fut: Future<Output = AppResult<Outcome>> + Send,
    {
        validate_id(&owner.id)?;
        validate_id(&owner.node)?;
        validate_id(&owner.collection)?;
        let mut receiver = {
            let mut active = self.inner.active.lock();
            if self.inner.closed.is_cancelled() {
                return Err(error("closing", "Python 环境正在关闭"));
            }
            if let Some(existing) = active.get(&key) {
                if existing.owner != owner.id || existing.signature != signature {
                    return Err(error("python_busy", "此集合已有其他环境操作，请等待完成"));
                }
                existing.result.clone()
            } else {
                let permit = self.inner.serial.clone().try_acquire_owned().map_err(|_| {
                    error("python_busy", "已有 Python 环境操作，请等待完成").retryable()
                })?;
                if !self.inner.running.lock().is_empty() {
                    return Err(
                        error("python_busy", "脚本正在使用集合环境，请结束执行后操作").retryable(),
                    );
                }
                let task = self
                    .inner
                    .tasks
                    .register(&owner.node, "collection-python-environment");
                self.inner.tasks.set_state(&task.id, TaskState::Running);
                let cancel = task.cancellation.clone();
                let done = CancellationToken::new();
                let context = Context {
                    cancel: cancel.clone(),
                    jobs: TaskTracker::new(),
                    blocking: self.inner.blocking.clone(),
                };
                let (sender, receiver) = watch::channel(None);
                active.insert(
                    key.clone(),
                    Active {
                        owner: owner.id.clone(),
                        node: owner.node.clone(),
                        signature,
                        cancel: cancel.clone(),
                        done: done.clone(),
                        result: receiver.clone(),
                    },
                );
                let service = self.clone();
                let owner_cancel = owner.cancel.clone();
                self.inner.jobs.spawn(async move {
                    let runtime = service.inner.root.clone();
                    let operation = async {
                        let _lease = context.blocking(move || runtime_lease(&runtime)).await?;
                        job(context.clone()).await
                    };
                    let work = std::panic::AssertUnwindSafe(operation).catch_unwind();
                    tokio::pin!(work);
                    let result = tokio::select! { biased;
                        _ = owner_cancel.cancelled() => { cancel.cancel(); work.await },
                        result = &mut work => result,
                    }
                    .unwrap_or_else(|_| {
                        Err(error(
                            "python_worker_failed",
                            "Python 环境任务异常结束，请重试",
                        ))
                    });
                    context.jobs.close();
                    context.jobs.wait().await;
                    service.inner.active.lock().remove(&key);
                    service.inner.tasks.set_state(
                        &task.id,
                        if result.is_ok() {
                            TaskState::Completed
                        } else if cancel.is_cancelled() {
                            TaskState::Cancelled
                        } else {
                            TaskState::Failed
                        },
                    );
                    service.inner.tasks.remove(&task.id);
                    drop(permit);
                    done.cancel();
                    let _ = sender.send(Some(result));
                });
                receiver
            }
        };
        drop(owner.reservation);
        loop {
            if let Some(result) = receiver.borrow_and_update().clone() {
                return result;
            }
            receiver
                .changed()
                .await
                .map_err(|_| error("python_worker_failed", "Python 环境任务已结束"))?;
        }
    }
    pub fn cancel_owner(&self, owner: &str) {
        for run in self
            .inner
            .running
            .lock()
            .values()
            .filter(|run| run.owner == owner)
        {
            run.cancel.cancel();
        }
        for active in self
            .inner
            .active
            .lock()
            .values()
            .filter(|task| task.owner == owner)
        {
            active.cancel.cancel();
        }
    }
    pub async fn wait_owner(&self, owner: &str) {
        let running: Vec<_> = self
            .inner
            .running
            .lock()
            .values()
            .filter(|run| run.owner == owner)
            .map(|run| run.done.clone())
            .collect();
        for done in running {
            done.cancelled().await;
        }
        let done: Vec<_> = self
            .inner
            .active
            .lock()
            .values()
            .filter(|task| task.owner == owner)
            .map(|task| task.done.clone())
            .collect();
        for done in done {
            done.cancelled().await;
        }
    }
    pub async fn stop_nodes(&self, ids: &HashSet<String>) {
        let running: Vec<_> = self
            .inner
            .running
            .lock()
            .values()
            .filter(|run| ids.contains(&run.node))
            .map(|run| {
                run.cancel.cancel();
                run.done.clone()
            })
            .collect();
        for done in running {
            done.cancelled().await;
        }
        let done: Vec<_> = self
            .inner
            .active
            .lock()
            .values()
            .filter(|task| ids.contains(&task.node))
            .map(|task| {
                task.cancel.cancel();
                task.done.clone()
            })
            .collect();
        for done in done {
            done.cancelled().await;
        }
    }
    pub fn shutdown(&self) {
        self.inner.closed.cancel();
        for run in self.inner.running.lock().values() {
            run.cancel.cancel();
        }
        for task in self.inner.active.lock().values() {
            task.cancel.cancel();
        }
        self.inner.jobs.close();
    }
    pub async fn wait_for_shutdown(&self) {
        self.inner.jobs.wait().await;
    }
    pub(crate) async fn discover(
        &self,
        owner: Owner,
        refresh: bool,
    ) -> AppResult<CollectionPythonDiscovery> {
        validate_id(&owner.id)?;
        validate_id(&owner.node)?;
        if !refresh
            && !self.inner.closed.is_cancelled()
            && let Some(cache) = self
                .inner
                .cache
                .lock()
                .as_ref()
                .filter(|cache| cache.at.elapsed() < Duration::from_secs(300))
        {
            return Ok(cache.dto(true));
        }
        let service = self.clone();
        match self
            .operation(
                "probe".into(),
                "probe-v1".into(),
                owner,
                move |context| async move { service.probe(context).await.map(Outcome::Discovery) },
            )
            .await?
        {
            Outcome::Discovery(value) => Ok(value),
            _ => Err(error("python_worker_failed", "Python 检测结果无效")),
        }
    }
}
impl Cache {
    fn dto(&self, cached: bool) -> CollectionPythonDiscovery {
        CollectionPythonDiscovery {
            candidates: self
                .candidates
                .iter()
                .map(|candidate| candidate.dto.clone())
                .collect(),
            uv: self.uv.dto.clone(),
            cached,
        }
    }
}

impl PythonEnvironmentService {
    pub(crate) async fn status(
        &self,
        owner: Owner,
    ) -> AppResult<Option<CollectionPythonEnvironment>> {
        let collection = owner.collection.clone();
        let service = self.clone();
        match self
            .operation(
                format!("read:{collection}"),
                "read-v1".into(),
                owner,
                move |context| async move {
                    let root = service.inner.root.clone();
                    let value = context
                        .blocking(move || read_environment(&root, &collection))
                        .await?;
                    Ok(Outcome::Status(value.map(|(manifest, bytes)| {
                        service.describe(manifest, bytes)
                    })))
                },
            )
            .await?
        {
            Outcome::Status(value) => Ok(value),
            _ => Err(error("python_worker_failed", "Python 环境状态无效")),
        }
    }
    pub(crate) async fn prepare(
        &self,
        owner: Owner,
        candidate_id: String,
        rebuild: bool,
    ) -> AppResult<CollectionPythonEnvironment> {
        validate_id(&candidate_id)?;
        let cache = self
            .inner
            .cache
            .lock()
            .as_ref()
            .filter(|cache| cache.at.elapsed() < Duration::from_secs(300))
            .cloned()
            .ok_or_else(|| {
                error(
                    "python_discovery_expired",
                    "Python 检测结果已过期，请重新检测",
                )
            })?;
        let candidate = cache
            .candidates
            .iter()
            .find(|candidate| candidate.dto.id == candidate_id && candidate.dto.usable)
            .cloned()
            .ok_or_else(|| {
                error(
                    "python_candidate_invalid",
                    "请选择本轮检测通过的 Python 解释器",
                )
            })?;
        if !cache.uv.dto.usable {
            return Err(error("uv_missing", "uv 尚不可用，请重新检测"));
        }
        let collection = owner.collection.clone();
        let service = self.clone();
        let signature = format!("{candidate_id}:{rebuild}");
        match self
            .operation(
                format!("prepare:{collection}"),
                signature,
                owner,
                move |context| async move {
                    service
                        .create_environment(&collection, candidate, cache.uv, rebuild, context)
                        .await
                        .map(Outcome::Environment)
                },
            )
            .await?
        {
            Outcome::Environment(value) => Ok(value),
            _ => Err(error("python_worker_failed", "Python 环境创建结果无效")),
        }
    }
    pub(crate) async fn clear(&self, owner: Owner) -> AppResult<()> {
        let collection = owner.collection.clone();
        let service = self.clone();
        match self
            .operation(
                format!("clear:{collection}"),
                "clear-v1".into(),
                owner,
                move |context| async move {
                    let root = service.inner.root.clone();
                    context
                        .blocking(move || remove_environment(&root, &collection))
                        .await?;
                    Ok(Outcome::Cleared)
                },
            )
            .await?
        {
            Outcome::Cleared => Ok(()),
            _ => Err(error("python_worker_failed", "Python 环境清理结果无效")),
        }
    }
    pub(crate) async fn remove_deleted(&self, collection: &str) -> AppResult<()> {
        validate_id(collection)?;
        let permit = self
            .inner
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
        let root = self.inner.root.clone();
        let collection = collection.to_owned();
        self.inner
            .jobs
            .spawn_blocking(move || {
                let _permit = permit;
                if !entry_exists(&root)? {
                    return Ok(());
                }
                let _lease = runtime_lease(&root)?;
                remove_environment(&root, &collection)
            })
            .await
            .map_err(|_| error("python_worker_failed", "Python 环境清理线程异常结束"))?
    }
    fn describe(&self, manifest: Manifest, bytes: u64) -> CollectionPythonEnvironment {
        let candidate_id = self.inner.cache.lock().as_ref().and_then(|cache| {
            cache
                .candidates
                .iter()
                .find(|candidate| candidate.identity == manifest.python_identity)
                .map(|candidate| candidate.dto.id.clone())
        });
        CollectionPythonEnvironment {
            collection_id: manifest.collection_id,
            candidate_id,
            python_version: manifest.python_version,
            uv_version: manifest.uv_version,
            revision: manifest.revision,
            bytes: bytes as u32,
            ready: true,
        }
    }
}

#[cfg(test)]
mod tests;
