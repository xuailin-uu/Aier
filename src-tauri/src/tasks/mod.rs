use std::collections::HashMap;
use std::sync::Arc;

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

#[derive(Default)]
pub(crate) struct TaskCompletionNavigation(parking_lot::Mutex<Option<TaskCompletion>>);

impl TaskCompletionNavigation {
    pub(crate) fn take(&self) -> Option<TaskCompletion> {
        self.0.lock().take()
    }

    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn activate(&self, completion: TaskCompletion) {
        self.0.lock().replace(completion);
    }
}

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
            TaskCompletionTarget::Agent { .. } => self.agent,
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

#[derive(Clone)]
pub struct TaskRegistration {
    pub id: String,
    pub owner: String,
    pub task_type: &'static str,
    pub state: TaskState,
    pub cancellation: CancellationToken,
    blocks_update: bool,
    completion_target: Option<TaskCompletionTarget>,
}

#[derive(Clone, Default)]
pub struct TaskRegistry {
    tasks: Arc<RwLock<HashMap<String, TaskRegistration>>>,
    completion_sink: Arc<RwLock<Option<CompletionSink>>>,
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
        self.register_with_policy(uuid::Uuid::new_v4().to_string(), owner, task_type, false)
    }

    pub(crate) fn register_id(
        &self,
        id: String,
        owner: impl Into<String>,
        task_type: &'static str,
    ) -> TaskRegistration {
        self.register_with_policy(id, owner, task_type, true)
    }

    fn register_with_policy(
        &self,
        id: String,
        owner: impl Into<String>,
        task_type: &'static str,
        blocks_update: bool,
    ) -> TaskRegistration {
        let registration = TaskRegistration {
            id,
            owner: owner.into(),
            task_type,
            state: TaskState::Starting,
            cancellation: CancellationToken::new(),
            blocks_update,
            completion_target: None,
        };
        self.tasks
            .write()
            .insert(registration.id.clone(), registration.clone());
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
            let was_success_eligible = task.state.is_active() && !task.cancellation.is_cancelled();
            task.state = state;
            if state.is_active() {
                None
            } else {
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
            let sink = self.completion_sink.read().clone();
            if let Some(sink) = sink {
                sink(completion);
            }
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
        self.tasks.write().remove(task_id);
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
            .any(|task| task.blocks_update && task.state.is_active())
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

    #[test]
    fn update_blocks_user_work_and_still_drains_background_services() {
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
