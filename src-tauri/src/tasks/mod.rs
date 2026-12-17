use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;
use tokio_util::sync::CancellationToken;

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

#[derive(Clone)]
pub struct TaskRegistration {
    pub id: String,
    pub owner: String,
    pub task_type: &'static str,
    pub state: TaskState,
    pub cancellation: CancellationToken,
}

#[derive(Clone, Default)]
pub struct TaskRegistry {
    tasks: Arc<RwLock<HashMap<String, TaskRegistration>>>,
}

impl TaskRegistry {
    pub fn register(&self, owner: impl Into<String>, task_type: &'static str) -> TaskRegistration {
        self.register_id(uuid::Uuid::new_v4().to_string(), owner, task_type)
    }

    pub(crate) fn register_id(
        &self,
        id: String,
        owner: impl Into<String>,
        task_type: &'static str,
    ) -> TaskRegistration {
        let registration = TaskRegistration {
            id,
            owner: owner.into(),
            task_type,
            state: TaskState::Starting,
            cancellation: CancellationToken::new(),
        };
        self.tasks
            .write()
            .insert(registration.id.clone(), registration.clone());
        registration
    }

    pub fn set_state(&self, task_id: &str, state: TaskState) {
        if let Some(task) = self.tasks.write().get_mut(task_id) {
            task.state = state;
        }
    }

    pub fn cancel(&self, task_id: &str) {
        if let Some(task) = self.tasks.write().get_mut(task_id) {
            if matches!(
                task.state,
                TaskState::Completed | TaskState::Failed | TaskState::Cancelled
            ) {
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
            if !matches!(
                task.state,
                TaskState::Completed | TaskState::Cancelled | TaskState::Failed
            ) {
                *counts.entry(task.task_type).or_default() += 1;
            }
        }
        counts
    }

    pub fn cancel_all(&self) {
        let mut tasks = self.tasks.write();
        for task in tasks.values_mut() {
            if !matches!(
                task.state,
                TaskState::Completed | TaskState::Failed | TaskState::Cancelled
            ) {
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
