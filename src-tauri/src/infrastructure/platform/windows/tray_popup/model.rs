use crate::modules::ai::chat::{AiChatTaskStatus as Status, TrayChatTask};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Settings,
    New,
    Conversation(String),
    Open,
    Exit { confirmed: bool },
}

pub(super) type Dispatch = Box<dyn Fn(Action) -> Result<(), &'static str>>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct TaskId {
    pub conversation: String,
    pub run: String,
}

impl From<&TrayChatTask> for TaskId {
    fn from(row: &TrayChatTask) -> Self {
        Self {
            conversation: row.conversation_id.clone(),
            run: row.task_id.clone(),
        }
    }
}

impl TaskId {
    pub fn matches(&self, row: &TrayChatTask) -> bool {
        self.run == row.task_id && self.conversation == row.conversation_id
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Operation {
    Pause,
    Resume,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Key {
    Settings,
    New,
    Retry,
    Task(TaskId),
    Pause(TaskId),
    Resume(TaskId),
    Stop(TaskId),
    Open,
    Exit,
    Cancel,
    Confirm,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    None,
    Dismiss,
    Refresh,
    Control(TaskId, Operation),
    Dispatch(Action),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Confirm {
    Exit,
    Stop(TaskId, String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Read {
    #[default]
    Loading,
    Ready,
    Failed,
}

#[derive(Default)]
pub(super) struct Menu {
    pub rows: Vec<TrayChatTask>,
    pub read: Read,
    pub confirm: Option<Confirm>,
    pub pending: HashSet<TaskId>,
    pub error: Option<String>,
}

pub(super) fn title(row: &TrayChatTask) -> String {
    let text = row.title.replace("$user/", "");
    if text.is_empty() {
        "未命名会话".into()
    } else {
        text
    }
}

pub(super) fn detail(row: &TrayChatTask) -> String {
    match row.status {
        Status::Cancelling => "正在停止".into(),
        _ if row.approval => "需要手动授权".into(),
        _ if row.waiting_for_input => "需要人工输入".into(),
        Status::Paused => "已暂停".into(),
        Status::Pausing => "正在暂停".into(),
        _ if row.compressing => "正在压缩上下文".into(),
        _ => row
            .step
            .as_deref()
            .unwrap_or_default()
            .replace("$user/", ""),
    }
}

pub(super) fn elapsed(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub(super) fn moving(row: &TrayChatTask) -> bool {
    row.status == Status::Running && !row.waiting_for_input && !row.approval
}

pub(super) fn can_control(row: &TrayChatTask, action: Operation) -> bool {
    match action {
        Operation::Pause => row.agent && moving(row),
        Operation::Resume => {
            row.agent && row.status == Status::Paused && !row.waiting_for_input && !row.approval
        }
        Operation::Stop => matches!(
            row.status,
            Status::Running | Status::Pausing | Status::Paused
        ),
    }
}

pub(super) fn summary(rows: &[TrayChatTask], read: Read) -> String {
    match read {
        Read::Loading => return "正在读取任务".into(),
        Read::Failed => return "任务读取失败".into(),
        Read::Ready if rows.is_empty() => return "后台空闲".into(),
        Read::Ready => {}
    }
    let approvals = rows.iter().filter(|r| r.approval).count();
    let questions = rows
        .iter()
        .filter(|r| r.waiting_for_input && !r.approval)
        .count();
    match (approvals, questions) {
        (0, 0) if rows.iter().all(|r| r.status == Status::Paused) => {
            format!("{} 个任务已暂停", rows.len())
        }
        (0, 0) => format!("{} 个任务进行中", rows.len()),
        (a, 0) => format!("{a} 待授权"),
        (0, b) => format!("{b} 待输入"),
        (a, b) => format!("{a} 待授权 · {b} 待输入"),
    }
}

impl Menu {
    // Admission is synchronous on the UI thread. Leave the existing menu
    // and its command available if the host has no room for this intent.
    pub fn dispatch(&mut self, action: Action, callback: &mut Option<Dispatch>) -> bool {
        let Some(send) = callback.take() else {
            return false;
        };
        if let Err(message) = send(action) {
            self.error = Some(message.into());
            *callback = Some(send);
            return false;
        }
        true
    }

    pub fn snapshot(&mut self, result: Result<Vec<TrayChatTask>, ()>) {
        let Ok(rows) = result else {
            self.read = Read::Failed;
            return;
        };
        self.read = Read::Ready;
        self.rows = rows;
        if let Some(Confirm::Stop(id, _)) = &self.confirm
            && !self.pending.contains(id)
            && !self
                .rows
                .iter()
                .any(|r| id.matches(r) && can_control(r, Operation::Stop))
        {
            self.confirm = None;
            self.error = Some("该任务已结束或正在停止".into());
        }
    }

    pub fn complete(&mut self, id: &TaskId, error: Option<String>) {
        if !self.pending.remove(id) {
            return;
        }
        if matches!(&self.confirm, Some(Confirm::Stop(target, _)) if target == id) {
            self.confirm = None;
        }
        if error.is_some() {
            self.error = error;
        }
    }

    pub fn confirming(&self) -> bool {
        matches!(&self.confirm, Some(Confirm::Stop(id, _)) if self.pending.contains(id))
    }

    pub fn escape(&mut self) -> Effect {
        // Once accepted, the host owns the stop operation. Esc may still close
        // the viewer, without cancelling or replaying the user's decision.
        if self.confirming() {
            return Effect::Dismiss;
        }
        if self.confirm.is_some() {
            self.press(Key::Cancel)
        } else {
            Effect::Dismiss
        }
    }

    pub fn press(&mut self, key: Key) -> Effect {
        if let Some(confirm) = self.confirm.clone() {
            if self.confirming() {
                return Effect::None;
            }
            return match (key, confirm) {
                (Key::Cancel, _) => {
                    self.confirm = None;
                    Effect::None
                }
                (Key::Confirm, Confirm::Exit) => Effect::Dispatch(Action::Exit { confirmed: true }),
                (Key::Confirm, Confirm::Stop(id, _)) => self.control(id, Operation::Stop),
                _ => Effect::None,
            };
        }
        match key {
            Key::Settings => Effect::Dispatch(Action::Settings),
            Key::New => Effect::Dispatch(Action::New),
            Key::Open => Effect::Dispatch(Action::Open),
            Key::Exit if self.rows.is_empty() && self.read == Read::Ready => {
                Effect::Dispatch(Action::Exit { confirmed: false })
            }
            Key::Exit => {
                self.confirm = Some(Confirm::Exit);
                Effect::None
            }
            Key::Retry if self.read == Read::Failed => Effect::Refresh,
            Key::Task(id) if self.rows.iter().any(|r| id.matches(r)) => {
                Effect::Dispatch(Action::Conversation(id.conversation))
            }
            Key::Pause(id) => self.control(id, Operation::Pause),
            Key::Resume(id) => self.control(id, Operation::Resume),
            Key::Stop(id) => {
                if !self.pending.contains(&id)
                    && let Some(row) = self
                        .rows
                        .iter()
                        .find(|r| id.matches(r) && can_control(r, Operation::Stop))
                {
                    self.confirm = Some(Confirm::Stop(id, title(row)));
                }
                Effect::None
            }
            Key::Cancel | Key::Confirm | Key::Task(_) | Key::Retry => Effect::None,
        }
    }

    fn control(&mut self, id: TaskId, op: Operation) -> Effect {
        if self
            .rows
            .iter()
            .any(|r| id.matches(r) && can_control(r, op))
            && self.pending.insert(id.clone())
        {
            self.error = None;
            return Effect::Control(id, op);
        }
        Effect::None
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
