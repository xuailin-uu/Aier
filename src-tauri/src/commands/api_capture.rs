use crate::modules::api_capture::history::*;
use crate::{app::AppState, error::AppResult, modules::api_capture::domain::*};
use tauri::{State, ipc::Channel};
#[tauri::command]
#[specta::specta]
pub async fn list_capture_history(
    state: State<'_, AppState>,
) -> AppResult<Vec<CaptureHistoryEntry>> {
    state.api_capture.history.list().await
}
#[tauri::command]
#[specta::specta]
pub async fn get_capture_history(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<CaptureHistorySession> {
    state.api_capture.history.detail(id).await
}
#[tauri::command]
#[specta::specta]
pub async fn mutate_capture_history(
    state: State<'_, AppState>,
    mutation: CaptureHistoryMutation,
) -> AppResult<()> {
    state.api_capture.history.mutate(mutation).await
}
#[tauri::command]
#[specta::specta]
pub async fn get_capture_history_settings(
    state: State<'_, AppState>,
) -> AppResult<CaptureHistorySettings> {
    state.api_capture.history.settings().await
}
#[tauri::command]
#[specta::specta]
pub async fn save_capture_history_settings(
    state: State<'_, AppState>,
    settings: CaptureHistorySettings,
) -> AppResult<CaptureHistorySettings> {
    state.api_capture.history.save_settings(settings).await
}
#[tauri::command]
#[specta::specta]
pub async fn subscribe_api_capture(
    state: State<'_, AppState>,
    channel: Channel<CaptureNotice>,
) -> AppResult<String> {
    state.api_capture.subscribe(channel).await
}
#[tauri::command]
#[specta::specta]
pub async fn acknowledge_api_capture(
    state: State<'_, AppState>,
    session_id: String,
    sequence: u32,
) -> AppResult<()> {
    state.api_capture.acknowledge(&session_id, sequence).await
}
#[tauri::command]
#[specta::specta]
pub async fn detach_api_capture<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<()> {
    super::app_lifecycle::require_main(&window)?;
    state.api_capture.detach(&session_id).await
}
#[tauri::command]
#[specta::specta]
pub async fn close_detached_api_capture<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    super::app_lifecycle::require_main(&window)?;
    if !state.window_close_guard.owns(&id) {
        return Err(crate::error::AppErrorDto::new("app.stale_close_guard", "退出保护已变化，请重试"));
    }
    state.api_capture.close_detached().await
}
#[tauri::command]
#[specta::specta]
pub async fn disconnect_api_capture(
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<()> {
    state.api_capture.disconnect(&session_id).await;
    Ok(())
}
#[tauri::command]
#[specta::specta]
pub async fn start_api_capture(
    state: State<'_, AppState>,
    request: CaptureListenRequest,
) -> AppResult<CaptureStatus> {
    state.api_capture.start(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn stop_api_capture(state: State<'_, AppState>) -> AppResult<CaptureStatus> {
    state.api_capture.stop().await?;
    Ok(state.api_capture.status())
}
#[tauri::command]
#[specta::specta]
pub async fn pause_api_capture(
    state: State<'_, AppState>,
    paused: bool,
) -> AppResult<CaptureStatus> {
    state.api_capture.pause(paused)
}
#[tauri::command]
#[specta::specta]
pub async fn clear_api_capture(state: State<'_, AppState>) -> AppResult<()> {
    state.api_capture.clear();
    Ok(())
}
#[tauri::command]
#[specta::specta]
pub async fn list_api_captures(state: State<'_, AppState>) -> AppResult<Vec<CaptureSummary>> {
    Ok(state.api_capture.list())
}
#[tauri::command]
#[specta::specta]
pub async fn get_api_capture(state: State<'_, AppState>, id: u32) -> AppResult<CaptureRecord> {
    state.api_capture.detail(id)
}
#[tauri::command]
#[specta::specta]
pub async fn favorite_api_capture(
    state: State<'_, AppState>,
    id: u32,
    favorite: bool,
) -> AppResult<()> {
    state.api_capture.favorite(id, favorite)
}
#[tauri::command]
#[specta::specta]
pub async fn get_capture_certificate(
    state: State<'_, AppState>,
) -> AppResult<CaptureCertificateStatus> {
    state.api_capture.certificate_status().await
}
#[tauri::command]
#[specta::specta]
pub async fn trust_capture_certificate(
    state: State<'_, AppState>,
    install: bool,
    confirmed: bool,
) -> AppResult<CaptureCertificateStatus> {
    state
        .api_capture
        .certificate_trust(install, confirmed)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn mutate_api_captures(
    state: State<'_, AppState>,
    request: CaptureMutationRequest,
) -> AppResult<()> {
    state.api_capture.mutate(request)
}
#[tauri::command]
#[specta::specta]
pub async fn export_api_capture_curl(
    state: State<'_, AppState>,
    ids: Vec<u32>,
) -> AppResult<String> {
    state.api_capture.export_curl(ids)
}
#[tauri::command]
#[specta::specta]
pub async fn open_api_capture_browser(state: State<'_, AppState>, id: u32) -> AppResult<()> {
    state.api_capture.open_browser(id).await
}
#[tauri::command]
#[specta::specta]
pub async fn replay_api_captures(
    state: State<'_, AppState>,
    ids: Vec<u32>,
    options: CaptureReplayOptions,
) -> AppResult<u32> {
    state.api_capture.replay(ids, options).await
}
