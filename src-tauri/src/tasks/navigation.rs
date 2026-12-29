//! Notifications and native tray clicks can both precede the main WebView.
//! Reading an intent is not acknowledgement. Keep it until the main router
//! has accepted it or the user has explicitly declined navigation.
use super::TaskCompletion;
#[cfg(any(test, all(windows, feature = "desktop")))]
use super::TaskCompletionTarget;
use parking_lot::Mutex;
use serde::Serialize;
use specta::Type;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TrayDestination {
    Settings,
    New,
    Conversation { conversation_id: String },
    Completion { completion: TaskCompletion },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TrayActivation {
    pub id: String,
    pub destination: TrayDestination,
    pub retry_required: bool,
}

// The previous 512 inline slots cost 104 bytes each, plus up to four
// generated UUID strings (activation, task, knowledge base and document).
// 512 * (104 + 4 * 36) = 126,976 bytes. Budget the actual retained buffers
// instead of imposing a count on clicks or a length on identifiers.
#[cfg(any(test, all(windows, feature = "desktop")))]
const PENDING_BYTES: usize = 128 * 1024;
#[cfg(any(test, all(windows, feature = "desktop")))]
const BUSY: &str = "导航请求较多，请稍后重试";

#[derive(Default)]
struct Queue {
    pending: VecDeque<TrayActivation>,
    retry_required: bool,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
impl TrayActivation {
    fn buffers(&self) -> usize {
        self.id.capacity()
            + match &self.destination {
                TrayDestination::New | TrayDestination::Settings => 0,
                TrayDestination::Conversation { conversation_id } => conversation_id.capacity(),
                TrayDestination::Completion { completion } => {
                    completion.task_id.capacity()
                        + match &completion.target {
                            TaskCompletionTarget::Agent { conversation_id } => {
                                conversation_id.capacity()
                            }
                            TaskCompletionTarget::Team { room_id, message_id, task_id, .. } => {
                                room_id.capacity() + message_id.capacity() + task_id.as_ref().map_or(0, String::capacity)
                            }
                            TaskCompletionTarget::CloudDocuments => 0,
                            TaskCompletionTarget::KnowledgeDocument {
                                knowledge_base_id,
                                document_id,
                            } => knowledge_base_id.capacity() + document_id.capacity(),
                        }
                }
            }
    }
}

impl Queue {
    fn pop(&mut self) {
        self.pending.pop_front();
        if self.pending.is_empty() {
            self.pending = VecDeque::new();
        }
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    fn admit(&mut self, destination: TrayDestination) -> Result<(), &'static str> {
        // A toast represents one terminal result even if the OS reports
        // activation twice. A later deliberate A, B, A tray sequence matters.
        let same = |item: &TrayActivation| item.destination == destination;
        if self.pending.back().is_some_and(same)
            || (matches!(destination, TrayDestination::Completion { .. })
                && self.pending.iter().any(same))
        {
            return Ok(());
        }
        let item = TrayActivation {
            id: uuid::Uuid::new_v4().to_string(),
            destination,
            retry_required: false,
        };
        let slots = self.pending.capacity().max(self.pending.len() + 1);
        let bytes = size_of::<Self>()
            + slots * size_of::<TrayActivation>()
            + self
                .pending
                .iter()
                .map(TrayActivation::buffers)
                .sum::<usize>()
            + item.buffers();
        if bytes > PENDING_BYTES {
            return Err(BUSY);
        }
        self.pending.try_reserve_exact(1).map_err(|_| BUSY)?;
        self.pending.push_back(item);
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct TaskCompletionNavigation(Mutex<Queue>);

impl TaskCompletionNavigation {
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn activate(&self, completion: TaskCompletion) -> Result<(), &'static str> {
        let mut queue = self.0.lock();
        let result = queue.admit(TrayDestination::Completion { completion });
        // The OS has already dismissed the toast. The main window reports
        // the rejection on its next pull, including after a cold wake.
        queue.retry_required |= result.is_err();
        result
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn enqueue(&self, destination: TrayDestination) -> Result<(), &'static str> {
        self.0.lock().admit(destination)
    }

    pub(crate) fn next(&self, acknowledged_id: Option<&str>) -> Option<TrayActivation> {
        let mut queue = self.0.lock();
        if queue
            .pending
            .front()
            .is_some_and(|item| Some(item.id.as_str()) == acknowledged_id)
        {
            queue.pop();
        }
        let retry_required = std::mem::take(&mut queue.retry_required);
        let item = queue.pending.front_mut()?;
        item.retry_required |= retry_required;
        Some(item.clone())
    }

    // Compatibility for the notification-only command. It cannot consume a
    // tray operation or skip past an earlier, unacknowledged navigation.
    pub(crate) fn take(&self) -> Option<TaskCompletion> {
        let mut queue = self.0.lock();
        let TrayDestination::Completion { completion } = &queue.pending.front()?.destination else {
            return None;
        };
        let result = completion.clone();
        queue.pop();
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str) -> TrayDestination {
        TrayDestination::Conversation {
            conversation_id: id.into(),
        }
    }

    #[test]
    fn reading_and_restarting_never_consume_an_unacknowledged_click() {
        let queue = TaskCompletionNavigation::default();
        queue.enqueue(TrayDestination::New).expect("admitted");
        let first = queue.next(None).expect("pending new chat");
        queue.enqueue(TrayDestination::New).expect("admitted");
        assert_eq!(queue.next(None).as_ref(), Some(&first));
        assert_eq!(queue.next(Some("obsolete")).as_ref(), Some(&first));
        assert_eq!(queue.take(), None);
        assert_eq!(queue.next(Some(&first.id)), None);
        queue.enqueue(TrayDestination::New).expect("admitted");
        assert_ne!(queue.next(None).expect("next user click").id, first.id);
    }

    #[test]
    fn notification_and_tray_intents_are_acknowledged_in_order() {
        let queue = TaskCompletionNavigation::default();
        let completion = TaskCompletion {
            task_id: "task-1".into(),
            target: TaskCompletionTarget::CloudDocuments,
        };
        queue.enqueue(chat("a")).expect("admitted");
        queue.activate(completion.clone()).expect("admitted");
        queue.activate(completion.clone()).expect("admitted");
        queue.enqueue(chat("b")).expect("admitted");
        queue
            .activate(completion.clone())
            .expect("same pending notification");
        queue.enqueue(chat("a")).expect("admitted");
        let mut id = None;
        for expected in [
            chat("a"),
            TrayDestination::Completion { completion },
            chat("b"),
            chat("a"),
        ] {
            let current = queue.next(id.as_deref()).expect("intent");
            assert_eq!(current.destination, expected);
            assert_eq!(queue.next(id.as_deref()).as_ref(), Some(&current));
            id = Some(current.id);
        }
        assert!(queue.next(id.as_deref()).is_none());
    }

    #[test]
    fn congestion_rejects_before_dispatch_and_preserves_every_accepted_id() {
        let queue = TaskCompletionNavigation::default();
        let target = |n| chat(&uuid::Uuid::from_u128(n).to_string());
        let mut accepted = 0;
        while queue.enqueue(target(accepted)).is_ok() {
            accepted += 1;
            assert!(accepted <= PENDING_BYTES as u128 / size_of::<TrayActivation>() as u128);
        }
        assert!(accepted > 512);
        assert_eq!(queue.enqueue(target(accepted)), Err(BUSY));
        assert_eq!(queue.enqueue(target(accepted - 1)), Ok(()));
        let first = queue.next(None).expect("pending");
        assert!(
            !first.retry_required,
            "tray shows its own error without dismissing"
        );
        let overflow = TaskCompletion {
            task_id: uuid::Uuid::new_v4().to_string(),
            target: TaskCompletionTarget::Agent {
                conversation_id: uuid::Uuid::new_v4().to_string(),
            },
        };
        assert_eq!(queue.activate(overflow), Err(BUSY));
        let mut id = None;
        for n in 0..accepted {
            let current = queue.next(id.as_deref()).expect("reserved");
            assert_eq!(current.destination, target(n));
            assert_eq!(current.retry_required, n == 0);
            if n == 1 {
                queue.enqueue(target(accepted)).expect("retry fits");
            }
            id = Some(current.id);
        }
        let retried = queue.next(id.as_deref()).expect("retry at back");
        assert_eq!(retried.destination, target(accepted));
        assert!(queue.next(Some(&retried.id)).is_none());
        assert_eq!(queue.0.lock().pending.capacity(), 0);
    }

    #[test]
    fn accounts_for_string_buffers_and_never_shortens_a_destination_to_fit() {
        let queue = TaskCompletionNavigation::default();
        let bytes = PENDING_BYTES - size_of::<Queue>() - size_of::<TrayActivation>() - 36;
        let full = "a".repeat(bytes);
        assert_eq!(queue.enqueue(chat(&format!("{full}x"))), Err(BUSY));
        assert!(queue.next(None).is_none());
        queue.enqueue(chat(&full)).expect("exact fit");
        let current = queue.next(None).expect("whole identifier");
        assert_eq!(current.destination, chat(&full));
        assert_eq!(queue.enqueue(TrayDestination::Settings), Err(BUSY));
        assert!(queue.next(Some(&current.id)).is_none());
        queue
            .enqueue(TrayDestination::Settings)
            .expect("after drain");
    }
}
