use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use parking_lot::RwLock;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, serde::Serialize, specta::Type, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TaskCompletionTarget {
    Agent {
        conversation_id: String,
    },
    Team {
        room_id: String,
        generation: u32,
        message_id: String,
        task_id: Option<String>,
    },
    CloudDocuments,
    KnowledgeDocument {
        knowledge_base_id: String,
        document_id: String,
    },
}

#[derive(Clone, Debug, serde::Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskCompletion {
    pub task_id: String,
    pub target: TaskCompletionTarget,
}

mod navigation;
pub(crate) use navigation::TaskCompletionNavigation;
pub use navigation::{TrayActivation, TrayDestination};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskNotificationSettings {
    pub agent: bool,
    pub cloud_documents: bool,
    pub knowledge_document: bool,
}

impl Default for TaskNotificationSettings {
    fn default() -> Self {
        Self {
            agent: true,
            cloud_documents: true,
            knowledge_document: true,
        }
    }
}

impl TaskNotificationSettings {
    pub(crate) fn enabled(self, target: &TaskCompletionTarget) -> bool {
        match target {
            TaskCompletionTarget::Agent { .. } | TaskCompletionTarget::Team { .. } => self.agent,
            TaskCompletionTarget::CloudDocuments => self.cloud_documents,
            TaskCompletionTarget::KnowledgeDocument { .. } => self.knowledge_document,
        }
    }
}

type CompletionSink = Arc<dyn Fn(TaskCompletion) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Starting,
    Running,
    Pausing,
    Paused,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}

impl TaskState {
    fn is_active(self) -> bool {
        !matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ownership {
    Window,
    Host,
    Service,
}

#[derive(Clone)]
pub struct TaskRegistration {
    pub id: String,
    pub owner: String,
    pub task_type: &'static str,
    pub state: TaskState,
    pub cancellation: CancellationToken,
    ownership: Ownership,
    completion_target: Option<TaskCompletionTarget>,
}

#[derive(Clone, Default)]
pub struct TaskRegistry {
    tasks: Arc<RwLock<HashMap<String, TaskRegistration>>>,
    completion_sink: Arc<RwLock<Option<CompletionSink>>>,
    finished: Arc<AtomicU64>,
    closing: Arc<AtomicBool>,
    shutdown_progress: Arc<tokio::sync::Notify>,
    window_consumer_finished: Arc<tokio::sync::Notify>,
}

impl TaskRegistry {
    pub fn register(&self, owner: impl Into<String>, task_type: &'static str) -> TaskRegistration {
        self.register_id(uuid::Uuid::new_v4().to_string(), owner, task_type)
    }

    /// Use for an application-owned worker that shutdown explicitly stops and joins.
    /// Its user operations still require their own regular registrations.
    pub(crate) fn register_background_service(
        &self,
        owner: impl Into<String>,
        task_type: &'static str,
    ) -> TaskRegistration {
        self.register_with_policy(uuid::Uuid::new_v4().to_string(), owner, task_type, Ownership::Service)
    }

    pub(crate) fn register_id(
        &self,
        id: String,
        owner: impl Into<String>,
        task_type: &'static str,
    ) -> TaskRegistration {
        self.register_with_policy(id, owner, task_type, Ownership::Window)
    }

    /// Work with an authoritative result outside the renderer still blocks installation.
    pub(crate) fn register_hosted(
        &self,
        owner: impl Into<String>,
        task_type: &'static str,
    ) -> TaskRegistration {
        self.register_hosted_id(uuid::Uuid::new_v4().to_string(), owner, task_type)
    }

    pub(crate) fn register_hosted_id(
        &self,
        id: String,
        owner: impl Into<String>,
        task_type: &'static str,
    ) -> TaskRegistration {
        self.register_with_policy(id, owner, task_type, Ownership::Host)
    }

    fn register_with_policy(
        &self,
        id: String,
        owner: impl Into<String>,
        task_type: &'static str,
        ownership: Ownership,
    ) -> TaskRegistration {
        let mut registration = TaskRegistration {
            id,
            owner: owner.into(),
            task_type,
            state: TaskState::Starting,
            cancellation: CancellationToken::new(),
            ownership,
            completion_target: None,
        };
        let mut tasks = self.tasks.write();
        // A request racing shutdown must see cancellation immediately, but
        // stays accounted for until its owner acknowledges completion.
        if self.closing.load(Ordering::Acquire) {
            registration.state = TaskState::Cancelling;
            registration.cancellation.cancel();
        }
        tasks.insert(registration.id.clone(), registration.clone());
        registration
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn set_completion_sink(
        &self,
        sink: impl Fn(TaskCompletion) + Send + Sync + 'static,
    ) {
        *self.completion_sink.write() = Some(Arc::new(sink));
    }

    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn clear_completion_sink(&self) {
        self.completion_sink.write().take();
    }

    pub(crate) fn set_completion_target(&self, task_id: &str, target: TaskCompletionTarget) {
        if let Some(task) = self.tasks.write().get_mut(task_id)
            && task.state.is_active()
            && task.completion_target.is_none()
        {
            task.completion_target = Some(target);
        }
    }

    pub fn set_state(&self, task_id: &str, state: TaskState) {
        let completion = {
            let mut tasks = self.tasks.write();
            let Some(task) = tasks.get_mut(task_id) else {
                return;
            };
            if !task.state.is_active() {
                return;
            }
            let was_success_eligible = !task.cancellation.is_cancelled();
            task.state = state;
            if state.is_active() {
                None
            } else {
                self.record_finished(task);
                let target = task.completion_target.take();
                if state == TaskState::Completed && was_success_eligible {
                    target.map(|target| TaskCompletion {
                        task_id: task.id.clone(),
                        target,
                    })
                } else {
                    None
                }
            }
        };
        if let Some(completion) = completion {
            self.publish_completion(completion);
        }
    }

    pub(crate) fn publish_completion(&self, completion: TaskCompletion) {
        let sink = self.completion_sink.read().clone();
        if let Some(sink) = sink {
            sink(completion);
        }
    }

    pub fn cancel(&self, task_id: &str) {
        if let Some(task) = self.tasks.write().get_mut(task_id) {
            if !task.state.is_active() {
                return;
            }
            task.state = TaskState::Cancelling;
            task.cancellation.cancel();
        }
    }

    pub fn remove(&self, task_id: &str) {
        if let Some(task) = self.tasks.write().remove(task_id)
            && task.state.is_active()
        {
            self.record_finished(&task);
        }
    }

    fn record_finished(&self, task: &TaskRegistration) {
        self.finished.fetch_add(1, Ordering::Relaxed);
        if self.closing.load(Ordering::Acquire) {
            self.shutdown_progress.notify_waiters();
        }
        if task.ownership == Ownership::Window {
            self.window_consumer_finished.notify_waiters();
        }
    }

    // Commit only the phase change under this lock. Native calls can re-enter the registry.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn detach_if_idle(&self, commit: impl FnOnce()) -> bool {
        let tasks = self.tasks.read();
        if tasks.values().any(|task| task.ownership == Ownership::Window && task.state.is_active()) {
            return false;
        }
        commit();
        true
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) async fn wait_for_window_idle(&self) {
        loop {
            let changed = self.window_consumer_finished.notified();
            if self.detach_if_idle(|| {}) {
                return;
            }
            changed.await;
        }
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn finished_count(&self) -> u64 {
        self.finished.load(Ordering::Relaxed)
    }

    pub(crate) fn active_counts(&self) -> std::collections::BTreeMap<&'static str, usize> {
        let mut counts = std::collections::BTreeMap::new();
        for task in self.tasks.read().values() {
            if task.state.is_active() {
                *counts.entry(task.task_type).or_default() += 1;
            }
        }
        counts
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn has_update_blockers(&self) -> bool {
        self.tasks
            .read()
            .values()
            .any(|task| task.ownership != Ownership::Service && task.state.is_active())
    }

    pub(crate) fn begin_shutdown(&self) {
        self.closing.store(true, Ordering::Release);
    }

    // The caller owns the single application deadline. Cancellation itself
    // is not a completion receipt, even for work without a dedicated join.
    pub(crate) async fn wait_for_shutdown(&self) {
        loop {
            let changed = self.shutdown_progress.notified();
            if !self
                .tasks
                .read()
                .values()
                .any(|task| task.state.is_active())
            {
                return;
            }
            changed.await;
        }
    }

    pub fn cancel_all(&self) {
        let mut tasks = self.tasks.write();
        for task in tasks.values_mut() {
            if task.state.is_active() {
                task.state = TaskState::Cancelling;
                task.cancellation.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TaskRegistry, TaskState};

    #[test]
    fn only_successful_registered_tasks_dispatch_once_with_their_target() {
        use super::{TaskCompletion, TaskCompletionTarget};

        let registry = TaskRegistry::default();
        let events = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        let collected = events.clone();
        registry.set_completion_sink(move |event| collected.lock().push(event));
        let targets = [
            TaskCompletionTarget::Agent {
                conversation_id: "conversation-a".into(),
            },
            TaskCompletionTarget::CloudDocuments,
            TaskCompletionTarget::KnowledgeDocument {
                knowledge_base_id: "base-c".into(),
                document_id: "document-c".into(),
            },
        ];

        let mut expected = Vec::new();
        for target in targets {
            let task = registry.register("owner", "test");
            registry.set_completion_target(&task.id, target.clone());
            registry.set_state(&task.id, TaskState::Running);
            registry.set_state(&task.id, TaskState::Completed);
            registry.set_state(&task.id, TaskState::Completed);
            registry.remove(&task.id);
            expected.push(TaskCompletion {
                task_id: task.id,
                target,
            });
        }
        for terminal in [TaskState::Failed, TaskState::Cancelled] {
            let task = registry.register("owner", "test");
            registry.set_completion_target(&task.id, TaskCompletionTarget::CloudDocuments);
            registry.set_state(&task.id, terminal);
            registry.set_state(&task.id, TaskState::Completed);
        }
        let cancelled = registry.register("owner", "test");
        registry.set_completion_target(&cancelled.id, TaskCompletionTarget::CloudDocuments);
        registry.cancel(&cancelled.id);
        registry.set_state(&cancelled.id, TaskState::Completed);
        let unregistered = registry.register("owner", "test");
        registry.set_state(&unregistered.id, TaskState::Completed);
        assert_eq!(*events.lock(), expected);
    }

    #[test]
    fn lifecycle_counts_real_terminal_transitions_once_even_after_late_delivery() {
        let registry = TaskRegistry::default();
        let worker = registry.register_background_service("system", "index");
        let user = registry.register("main", "transfer");
        registry.cancel(&user.id);
        assert_eq!(registry.finished_count(), 0);
        registry.set_state(&user.id, TaskState::Cancelled);
        registry.set_state(&user.id, TaskState::Running);
        registry.set_state(&user.id, TaskState::Completed);
        registry.remove(&user.id);
        assert_eq!(registry.finished_count(), 1);
        assert_eq!(registry.active_counts().get("index"), Some(&1));
        registry.remove(&worker.id);
        registry.remove(&worker.id);
        assert_eq!(registry.finished_count(), 2);
    }

    #[tokio::test]
    async fn consumers_hold_the_window_until_the_last_confirmed_end_without_blocking_hosted_work() {
        use std::{future::Future, task::{Context, Poll, Waker}};

        let registry = TaskRegistry::default();
        let worker = registry.register_background_service("application", "index");
        let host = registry.register_hosted("application", "operation");
        assert!(registry.has_update_blockers());
        assert!(registry.detach_if_idle(|| {}));
        let one = registry.register("main", "unknown");
        let two = registry.register("main", "consumer");
        let mut committed = false;
        assert!(!registry.detach_if_idle(|| committed = true));
        assert!(!committed);
        let wait = registry.wait_for_window_idle();
        tokio::pin!(wait);
        let mut ctx = Context::from_waker(Waker::noop());
        assert_eq!(wait.as_mut().poll(&mut ctx), Poll::Pending);
        registry.cancel(&one.id);
        registry.set_state(&two.id, TaskState::Paused);
        assert_eq!(wait.as_mut().poll(&mut ctx), Poll::Pending);
        registry.set_state(&one.id, TaskState::Cancelled);
        assert_eq!(wait.as_mut().poll(&mut ctx), Poll::Pending);
        registry.remove(&two.id);
        assert_eq!(wait.as_mut().poll(&mut ctx), Poll::Ready(()));
        let late = registry.register("main", "late");
        assert!(!registry.detach_if_idle(|| committed = true));
        registry.set_state(&late.id, TaskState::Failed);
        assert!(registry.detach_if_idle(|| committed = true));
        assert!(committed);
        assert!(registry.has_update_blockers());
        registry.remove(&host.id);
        assert!(!registry.has_update_blockers());
        registry.cancel_all();
        assert!(worker.cancellation.is_cancelled());
    }

    #[test]
    fn cancel_is_idempotent() {
        let registry = TaskRegistry::default();
        let task = registry.register("pane-1", "terminal");
        registry.set_state(&task.id, TaskState::Running);
        registry.cancel(&task.id);
        registry.cancel(&task.id);

        let tasks = registry.tasks.read();
        let state = tasks.get(&task.id).map(|entry| entry.state);
        assert_eq!(state, Some(TaskState::Cancelling));
        assert!(task.cancellation.is_cancelled());
    }

    #[tokio::test]
    async fn update_waits_for_release_including_services_and_late_registrations() {
        let tasks = TaskRegistry::default();
        let worker = tasks.register_background_service("system", "memory-session");
        assert!(!tasks.has_update_blockers());
        let first = tasks.register("private path", "terminal");
        let second = tasks.register_hosted("private host", "ssh-terminal");
        tasks.set_state(&second.id, TaskState::Paused);
        tasks.cancel(&first.id);
        assert!(tasks.has_update_blockers());
        tasks.begin_shutdown();
        tasks.cancel_all();
        let late = tasks.register("private owner", "unrecognized");
        assert!(late.cancellation.is_cancelled());
        assert!(first.cancellation.is_cancelled() && worker.cancellation.is_cancelled());
        assert_eq!(tasks.active_counts().len(), 4);

        let wait = tasks.wait_for_shutdown();
        tokio::pin!(wait);
        tokio::select! {
            biased;
            _ = &mut wait => panic!("cancellation alone cannot allow installation"),
            _ = std::future::ready(()) => {}
        }
        tasks.remove(&first.id);
        tasks.set_state(&second.id, TaskState::Cancelled);
        tasks.remove(&late.id);
        assert!(!tasks.has_update_blockers());
        tokio::select! {
            biased;
            _ = &mut wait => panic!("service still active"),
            _ = std::future::ready(()) => {}
        }
        tasks.remove(&worker.id);
        tokio::time::timeout(std::time::Duration::from_secs(1), wait)
            .await
            .unwrap();
    }

    #[test]
    fn update_identifies_user_work_and_still_drains_background_services() {
        let registry = TaskRegistry::default();
        let scheduler = registry.register_background_service("ai-schedules", "schedule-worker");
        let index = registry.register_background_service("application", "native-file-index");
        registry.set_state(&scheduler.id, TaskState::Running);
        registry.set_state(&index.id, TaskState::Running);
        assert!(!registry.has_update_blockers());
        assert_eq!(registry.active_counts().len(), 2);

        let conversation = registry.register("conversation", "ai-chat");
        assert!(registry.has_update_blockers());
        registry.cancel(&conversation.id);
        assert!(registry.has_update_blockers());
        registry.set_state(&conversation.id, TaskState::Cancelled);
        assert!(!registry.has_update_blockers());

        registry.cancel_all();
        assert!(scheduler.cancellation.is_cancelled());
        assert!(index.cancellation.is_cancelled());
        assert_eq!(registry.active_counts().len(), 2);
        registry.remove(&scheduler.id);
        registry.remove(&index.id);
        assert!(registry.active_counts().is_empty());
    }

    #[test]
    fn cancel_all_only_cancels_active_tasks() {
        let registry = TaskRegistry::default();
        let active = registry.register("pane-1", "terminal");
        let completed = registry.register("pane-2", "terminal");
        registry.set_state(&completed.id, TaskState::Completed);
        registry.cancel_all();

        assert!(active.cancellation.is_cancelled());
        assert!(!completed.cancellation.is_cancelled());
    }
}
