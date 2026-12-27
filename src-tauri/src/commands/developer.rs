#[cfg(feature = "desktop")]
use tauri::Manager;
use tauri::{Runtime, State, WebviewWindow};

use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    infrastructure::developer_diagnostics::{
        self, DeveloperLogPage, DiagnosticEntry, FrontendDiagnosticFrame, FrontendDiagnosticKind,
    },
};

fn ensure_main<R: Runtime>(window: &WebviewWindow<R>) -> AppResult<()> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err(AppErrorDto::new(
            "developer.window",
            "请在主窗口打开开发者模式",
        ))
    }
}

#[tauri::command]
#[specta::specta]
pub async fn developer_log_page<R: Runtime>(
    window: WebviewWindow<R>,
    before: Option<u32>,
) -> AppResult<DeveloperLogPage> {
    ensure_main(&window)?;
    Ok(developer_diagnostics::page(before))
}

#[tauri::command]
#[specta::specta]
pub async fn developer_log_resolve_stack<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: u32,
) -> AppResult<DiagnosticEntry> {
    use crate::tasks::TaskState;
    ensure_main(&window)?;
    let task = state
        .tasks
        .register(window.label(), "developer_log_resolve_stack");
    state.tasks.set_state(&task.id, TaskState::Running);
    let result =
        developer_diagnostics::resolve_stack(id, &task.cancellation, state.blocking_slots.clone())
            .await;
    let terminal = match &result {
        _ if task.cancellation.is_cancelled() => TaskState::Cancelled,
        Ok(entry) if !entry.stack_failed() => TaskState::Completed,
        _ => TaskState::Failed,
    };
    state.tasks.set_state(&task.id, terminal);
    state.tasks.remove(&task.id);
    result
}

#[tauri::command]
#[specta::specta]
pub async fn developer_log_set_enabled<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    enabled: bool,
) -> AppResult<()> {
    ensure_main(&window)?;
    #[cfg(feature = "desktop")]
    {
        let directory = crate::application_data_dir(window.app_handle())
            .map_err(|_| AppErrorDto::new("developer.profile", "应用数据目录不可用"))?;
        let _permit = state
            .blocking_slots
            .acquire()
            .await
            .map_err(|_| AppErrorDto::new("developer.closing", "应用正在关闭"))?;
        developer_diagnostics::set_enabled(&directory, enabled).await
    }
    #[cfg(not(feature = "desktop"))]
    {
        let _ = (state, enabled);
        Err(AppErrorDto::new(
            "developer.platform",
            "当前环境不支持开发者日志设置",
        ))
    }
}

#[tauri::command]
#[specta::specta]
pub async fn developer_log_frontend_error<R: Runtime>(
    window: WebviewWindow<R>,
    kind: FrontendDiagnosticKind,
    frames: Vec<FrontendDiagnosticFrame>,
) -> AppResult<()> {
    ensure_main(&window)?;
    developer_diagnostics::frontend_error(kind, frames);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn developer_log_export<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    ensure_main(&window)?;
    #[cfg(all(windows, feature = "desktop"))]
    {
        use crate::tasks::TaskState;
        use tauri_plugin_dialog::{DialogExt, FilePath};

        static EXPORT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _export = EXPORT
            .try_lock()
            .map_err(|_| AppErrorDto::new("developer.export_busy", "已有日志导出窗口打开"))?;
        let app = window.app_handle();
        let profile = crate::application_data_dir(app)
            .map_err(|_| AppErrorDto::new("developer.profile", "应用数据目录不可用"))?;
        let task = state.tasks.register(window.label(), "developer_log_export");
        state.tasks.set_state(&task.id, TaskState::Running);
        let result = async {
            let (send, receive) = tokio::sync::oneshot::channel();
            app.dialog()
                .file()
                .set_title("导出运行日志")
                .set_file_name("Aier-Diagnostics.json")
                .add_filter("诊断日志", &["json"])
                .save_file(move |selected| {
                    let _ = send.send(selected);
                });
            let selected = tokio::select! {
                _ = task.cancellation.cancelled() => return Ok(false),
                path = receive => path.ok().flatten(),
            };
            let Some(FilePath::Path(path)) = selected else {
                return Ok(false);
            };
            let slots = state.blocking_slots.clone();
            let snapshot = match developer_diagnostics::resolved_export_snapshot(
                &task.cancellation,
                slots.clone(),
            )
            .await
            {
                Err(_) if task.cancellation.is_cancelled() => return Ok(false),
                result => result?,
            };
            let permit = tokio::select! {
                _ = task.cancellation.cancelled() => return Ok(false),
                permit = slots.acquire_owned() => permit.map_err(|_| {
                    AppErrorDto::new("developer.closing", "应用正在关闭")
                })?,
            };
            let cancellation = task.cancellation.clone();
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                crate::portable_transfers::validate_export_path(&path, &profile)?;
                let failure = || AppErrorDto::new("developer.export", "无法写入诊断日志");
                let parent = path.parent().ok_or_else(failure)?;
                let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|_| failure())?;
                serde_json::to_writer_pretty(temporary.as_file(), &snapshot)
                    .map_err(|_| failure())?;
                temporary.as_file().sync_all().map_err(|_| failure())?;
                if cancellation.is_cancelled() {
                    return Ok(false);
                }
                crate::portable_transfers::validate_export_path(&path, &profile)?;
                temporary.persist(path).map_err(|_| failure())?;
                Ok(true)
            })
            .await
            .map_err(|_| AppErrorDto::new("developer.export", "日志导出任务失败"))?
        }
        .await;
        state.tasks.set_state(
            &task.id,
            match &result {
                Ok(true) => TaskState::Completed,
                Ok(false) => TaskState::Cancelled,
                Err(_) => TaskState::Failed,
            },
        );
        state.tasks.remove(&task.id);
        result
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        let _ = state;
        Err(AppErrorDto::new(
            "developer.platform",
            "当前环境不支持原生诊断日志导出",
        ))
    }
}
