//! One optional idle project worker prepared per active project view.
//! Active Agent tasks are not capped here.
//! A worker receives no chat messages, model credentials or tool calls until claimed.
use super::{agent::RuntimeWorker, project_startup::ProjectAssembly};
use crate::error::{AppErrorDto, AppResult};
use crate::tasks::{TaskRegistration, TaskRegistry, TaskState};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Mutex, Semaphore, oneshot};
use tokio_util::sync::CancellationToken;

const IDLE_TTL: Duration = Duration::from_secs(45);

pub(super) struct AgentTicket {
    pub worker: Option<RuntimeWorker>,
    pub assembly: Option<Arc<ProjectAssembly>>,
}

impl AgentTicket {
    pub async fn stop_unused(&mut self) -> AppResult<()> {
        if let Some(mut child) = self.worker.take() {
            child.stop().await?;
        }
        Ok(())
    }
}

struct Standby {
    project: String,
    view: String,
    assembly: Arc<ProjectAssembly>,
    ready: Arc<AtomicBool>,
    cancel: CancellationToken,
    claim: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Option<RuntimeWorker>>,
}

impl Standby {
    async fn stop(self) {
        self.cancel.cancel();
        if let Ok(Some(mut worker)) = self.task.await {
            let _ = worker.stop().await;
        }
    }
}

#[derive(Default)]
pub(super) struct ProjectPrewarm {
    current: Mutex<Option<Standby>>,
    shutdown: CancellationToken,
}

impl ProjectPrewarm {
    pub async fn offer(
        &self,
        project: String,
        view: String,
        path: PathBuf,
        assembly: Arc<ProjectAssembly>,
        slots: Arc<Semaphore>,
        tasks: TaskRegistry,
    ) {
        let mut current = self.current.lock().await;
        if let Some(old) = current.as_mut()
            && old.project == project
            && !old.task.is_finished()
        {
            old.view = view;
            old.assembly = assembly;
            return;
        }
        if let Some(old) = current.take() {
            old.stop().await;
        }
        if self.shutdown.is_cancelled() {
            return;
        }
        let cancel = self.shutdown.child_token();
        let stopping = cancel.clone();
        let prepared = assembly.clone();
        let ready = Arc::new(AtomicBool::new(false));
        let ready_flag = ready.clone();
        let registration = tasks.register(project.clone(), "ai-project-prewarm");
        let (claim, requested) = oneshot::channel();
        let task = tokio::spawn(async move {
            let assignment = match RuntimeWorker::spawn(Some((&path, &path)), true, slots).await {
                Ok(mut worker) => {
                    if wait_for_assignment(
                        &mut worker,
                        &prepared,
                        &ready_flag,
                        requested,
                        stopping,
                        &tasks,
                        &registration,
                    )
                    .await
                    {
                        Some(worker)
                    } else {
                        if let Err(error) = worker.stop().await {
                            tracing::warn!(code = %error.code, "Agent standby cleanup failed");
                        }
                        None
                    }
                }
                Err(error) => {
                    tracing::debug!(code = %error.code, "Agent standby unavailable");
                    None
                }
            };
            tasks.remove(&registration.id);
            assignment
        });
        *current = Some(Standby {
            project,
            view,
            assembly,
            ready,
            cancel,
            claim,
            task,
        });
    }

    pub async fn acquire(&self, project: Option<&str>) -> AppResult<AgentTicket> {
        let (shutdown, old) = {
            let mut current = self.current.lock().await;
            (self.shutdown.is_cancelled(), current.take())
        };
        if shutdown {
            if let Some(old) = old {
                old.stop().await;
            }
            return Err(AppErrorDto::new("ai.cancelled", "应用正在退出"));
        }
        let mut assembly = None;
        if let Some(old) = old {
            if project == Some(old.project.as_str()) {
                assembly = Some(old.assembly.clone());
                if old.ready.load(Ordering::Acquire) {
                    let _ = old.claim.send(());
                    if let Ok(Some(worker)) = old.task.await {
                        return Ok(AgentTicket {
                            worker: Some(worker),
                            assembly,
                        });
                    }
                } else if old.task.is_finished() {
                    let _ = old.task.await;
                } else {
                    // Standby is still preparing; do not block the first send up to 8s waiting for it.
                    tokio::spawn(old.stop());
                    return Ok(AgentTicket {
                        worker: None,
                        assembly,
                    });
                }
            } else {
                // Stop the superseded standby outside the lock so project switching does not stall TTFT.
                tokio::spawn(old.stop());
                return Ok(AgentTicket {
                    worker: None,
                    assembly: None,
                });
            }
        }
        Ok(AgentTicket {
            worker: None,
            assembly,
        })
    }

    pub async fn release(&self, view: Option<&str>) {
        let mut current = self.current.lock().await;
        if current
            .as_ref()
            .is_some_and(|s| view.is_none_or(|id| s.view == id))
            && let Some(old) = current.take()
        {
            old.stop().await;
        }
    }

    pub fn shutdown(&self) {
        self.shutdown.cancel();
    }
}

async fn wait_for_assignment(
    worker: &mut RuntimeWorker,
    assembly: &ProjectAssembly,
    ready_flag: &AtomicBool,
    requested: oneshot::Receiver<()>,
    stopping: CancellationToken,
    tasks: &TaskRegistry,
    registration: &TaskRegistration,
) -> bool {
    let ready = tokio::select! {
        biased;
        _ = stopping.cancelled() => false,
        _ = registration.cancellation.cancelled() => false,
        result = tokio::time::timeout(Duration::from_secs(8), worker.prepare(assembly)) => result.unwrap_or(false),
    };
    if !ready {
        return false;
    }
    ready_flag.store(true, Ordering::Release);
    tasks.set_state(&registration.id, TaskState::Running);
    tokio::select! {
        biased;
        _ = stopping.cancelled() => false,
        _ = registration.cancellation.cancelled() => false,
        claim = requested => claim.is_ok() && worker.live(),
        _ = tokio::time::sleep(IDLE_TTL) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires the bundled TypeScript Agent runtime; no model or network"]
    async fn project_agent_standby_is_claimed_once_and_reaps_on_exit() {
        let root = tempfile::tempdir().unwrap();
        let pool = ProjectPrewarm::default();
        let assembly = ProjectAssembly::prepare("one", None, None, None).unwrap();
        let offer = |project: &str, view: &str| {
            pool.offer(
                project.to_owned(),
                view.to_owned(),
                root.path().to_owned(),
                assembly.clone(),
                Arc::new(Semaphore::new(4)),
                TaskRegistry::default(),
            )
        };
        offer("one", "view-1").await;
        offer("two", "view-2").await;
        pool.release(Some("view-1")).await;
        let mut ticket = pool.acquire(Some("two")).await.unwrap();
        assert!(ticket.worker.as_mut().is_some_and(RuntimeWorker::live));
        assert!(Arc::ptr_eq(ticket.assembly.as_ref().unwrap(), &assembly));
        ticket.stop_unused().await.unwrap();
        drop(ticket);
        let cold = pool.acquire(Some("two")).await.unwrap();
        assert!(cold.worker.is_none());
        drop(cold);
        offer("three", "view-3").await;
        let mut idle = pool.current.lock().await.take().unwrap();
        let expired = tokio::time::timeout(IDLE_TTL + Duration::from_secs(12), &mut idle.task)
            .await
            .expect("idle deadline")
            .unwrap();
        assert!(expired.is_none());
        drop(idle);
        offer("four", "view-4").await;
        pool.shutdown();
        pool.release(None).await;
        assert!(pool.acquire(Some("three")).await.is_err());
    }
}
