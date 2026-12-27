use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::port_processes::domain::{
    ListPortProcessesRequest, OpenLocalServiceRequest, OpenProcessLocationRequest,
    PortProcessSnapshot, ProcessStopPreview, ProcessStopPreviewRequest,
    SetPortDevelopmentMarkerRequest, StopProcessRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn port_process_changes(
    state: State<'_, AppState>,
    revision: Option<u64>,
) -> AppResult<crate::modules::port_processes::domain::PortProcessChanges> {
    state.port_processes.changes(revision, &state.tasks).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_port_processes(
    state: State<'_, AppState>,
    request: ListPortProcessesRequest,
) -> AppResult<PortProcessSnapshot> {
    state.port_processes.list(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_port_development_marker(
    state: State<'_, AppState>,
    request: SetPortDevelopmentMarkerRequest,
) -> AppResult<PortProcessSnapshot> {
    state.port_processes.set_development_marker(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_process_stop(
    state: State<'_, AppState>,
    request: ProcessStopPreviewRequest,
) -> AppResult<ProcessStopPreview> {
    state.port_processes.preview_stop(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn stop_process(
    state: State<'_, AppState>,
    request: StopProcessRequest,
) -> AppResult<EmptyResponse> {
    state.port_processes.stop(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn open_local_service(
    state: State<'_, AppState>,
    request: OpenLocalServiceRequest,
) -> AppResult<EmptyResponse> {
    state.port_processes.open_local_service(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn open_process_location(
    state: State<'_, AppState>,
    request: OpenProcessLocationRequest,
) -> AppResult<EmptyResponse> {
    state.port_processes.open_process_location(request).await
}
