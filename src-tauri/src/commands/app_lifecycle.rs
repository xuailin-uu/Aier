use crate::{app::AppState, error::AppResult};
use tauri::{Manager, Runtime, State, WebviewWindow};

#[tauri::command]
#[specta::specta]
pub fn record_frontend_performance<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    samples: Vec<crate::modules::ui_performance::UiPerformanceSample>,
) -> AppResult<()> {
    state.ui_performance.record(window.label(), &samples)
}

#[tauri::command]
#[specta::specta]
pub fn register_window_close_guard<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
) -> AppResult<String> {
    state.window_close_guard.register(window.label())
}
#[tauri::command]
#[specta::specta]
pub fn release_window_close_guard<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state.window_close_guard.release(window.label(), &id)
}
#[tauri::command]
#[specta::specta]
pub fn request_application_close<R: Runtime>(
    window: WebviewWindow<R>,
    id: String,
) -> AppResult<()> {
    crate::app_lifecycle::request_close(window.app_handle(), window.label(), &id)
}
