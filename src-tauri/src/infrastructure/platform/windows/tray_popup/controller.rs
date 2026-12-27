//! The HWND lives on Tauri's UI thread. Only typed results cross back to that
//! thread. A late read can never update a newly opened instance, even if Windows
//! has reused its HWND.
use super::{model::*, native};
use crate::{
    app::AppState,
    infrastructure::appearance_package::AppearanceTheme,
    modules::ai::{
        agent::{AgentAction, ControlAgentRequest},
        chat::TrayChatTask,
    },
};
use tauri::{AppHandle, Manager, PhysicalPosition, Runtime};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(super) enum Request {
    Read,
    Control(TaskId, Operation),
    Icon(String),
}

pub(super) enum Reply {
    Read(Result<Vec<TrayChatTask>, ()>),
    Control(TaskId, Option<String>),
    Icon(String, Option<image::RgbaImage>),
}

pub(super) struct Host {
    pub id: Uuid,
    pub send: Box<dyn Fn(Request)>,
    pub dispatch: Option<Dispatch>,
    stop: CancellationToken,
}

impl Drop for Host {
    fn drop(&mut self) {
        // Cancel the consumer's reads only. Explicit controls belong to AiChatService.
        self.stop.cancel();
    }
}

async fn control(state: &AppState, task: &TaskId, op: Operation) -> Option<String> {
    let rows = match state.ai_chat.tray_tasks().await {
        Ok(rows) => rows,
        Err(_) => return Some("任务读取失败，请重试".into()),
    };
    if !rows
        .iter()
        .any(|row| task.matches(row) && can_control(row, op))
    {
        return Some("该任务已结束或状态已变化".into());
    }
    let result = match op {
        Operation::Stop => state.ai_chat.cancel_task(&task.run).await,
        Operation::Pause | Operation::Resume => {
            state
                .ai_chat
                .control_agent(ControlAgentRequest {
                    conversation_id: task.conversation.clone(),
                    task_id: task.run.clone(),
                    action: if op == Operation::Pause {
                        AgentAction::Pause
                    } else {
                        AgentAction::Resume
                    },
                })
                .await
        }
    };
    result.err().map(|e| e.message.replace("$user/", ""))
}

async fn task<R: Runtime>(app: AppHandle<R>, id: Uuid, stop: CancellationToken, request: Request) {
    let state = app.state::<AppState>();
    let reply = match request {
        Request::Control(task, op) => {
            let failure = control(state.inner(), &task, op).await;
            Reply::Control(task, failure)
        }
        Request::Read => tokio::select! {
            biased;
            _ = stop.cancelled() => return,
            rows = state.ai_chat.tray_tasks() => Reply::Read(rows.map_err(|_| ())),
        },
        Request::Icon(url) => tokio::select! {
            biased;
            _ = stop.cancelled() => return,
            icon = state.link_previews.tray_icon(&url,state.blocking_slots.clone()) => Reply::Icon(url,icon),
        },
    };
    if !stop.is_cancelled() {
        let _ = app.run_on_main_thread(move || native::receive(id, reply));
    }
}

pub(crate) fn show<R: Runtime>(
    app: &AppHandle<R>,
    click: PhysicalPosition<f64>,
    theme: AppearanceTheme,
    dispatch: impl Fn(&AppHandle<R>, Action) -> Result<(), &'static str> + Send + 'static,
) -> tauri::Result<()> {
    let send = app.clone();
    let callback = app.clone();
    let started = std::time::Instant::now();
    app.run_on_main_thread(move || {
        let id = Uuid::new_v4();
        let stop = CancellationToken::new();
        let cancel = stop.clone();
        let host = Host {
            id, stop,
            send: Box::new(move |request| {
                tauri::async_runtime::spawn(task(send.clone(), id, cancel.clone(), request));
            }),
            dispatch: Some(Box::new(move |action| dispatch(&callback, action))),
        };
        if let Err(error) = native::open(host, click, theme, started) {
            tracing::warn!(target:"app::performance",code=?error.code(),"native tray unavailable; left-click still restores");
        }
    })
}
