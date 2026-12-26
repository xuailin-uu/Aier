use tauri::{Runtime, State, WebviewWindow};

use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    tasks::{TaskCompletion, TaskCompletionNavigation, TaskNotificationSettings},
};

#[tauri::command]
#[specta::specta]
pub fn take_task_completion_activation(
    navigation: State<'_, TaskCompletionNavigation>,
) -> AppResult<Option<TaskCompletion>> {
    Ok(navigation.take())
}

fn ensure_main<R: Runtime>(window: &WebviewWindow<R>) -> AppResult<()> {
    if window.label() != "main" {
        return Err(AppErrorDto::new(
            "notifications.window",
            "请在主窗口管理通知",
        ));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_task_notification_settings<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
) -> AppResult<TaskNotificationSettings> {
    ensure_main(&window)?;
    state.notifications.get()
}

#[tauri::command]
#[specta::specta]
pub async fn save_task_notification_settings<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    settings: TaskNotificationSettings,
) -> AppResult<TaskNotificationSettings> {
    ensure_main(&window)?;
    let permit = state
        .blocking_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| AppErrorDto::new("notifications.closing", "应用正在关闭"))?;
    let file = state.notifications.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        file.save(settings)
    })
    .await
    .map_err(|_| AppErrorDto::new("notifications.save_failed", "无法保存通知设置"))?
}
