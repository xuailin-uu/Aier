use std::sync::Arc;

use tauri::State;
use tokio::sync::Semaphore;

use crate::app::AppState;
use crate::contracts::{
    DirectoryScope, EverythingStatus, FileDrive, FilePreview, FileSearchResponse,
    OpenFileManagerScopeRequest, ReadFilePreviewRequest, SearchEverythingFilesRequest,
};
use crate::error::{AppErrorDto, AppResult};

async fn blocking<T, F>(slots: Arc<Semaphore>, message: &'static str, operation: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    let permit = slots
        .acquire_owned()
        .await
        .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        operation()
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "file manager worker failed");
        AppErrorDto::new("file.worker_failed", message)
    })?
}

#[tauri::command]
#[specta::specta]
pub async fn list_file_drives(state: State<'_, AppState>) -> AppResult<Vec<FileDrive>> {
    // The file page's first drive request is also a valid readiness handshake.
    // It covers cached/hot-reloaded webviews that miss the one-shot
    // `frontend_ready` command while keeping startup idempotent.
    state.mark_frontend_ready();
    Ok(state.files.list_file_drives())
}

#[tauri::command]
#[specta::specta]
pub async fn open_file_manager_scope(
    state: State<'_, AppState>,
    request: OpenFileManagerScopeRequest,
) -> AppResult<DirectoryScope> {
    let files = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法打开磁盘目录",
        move || files.open_computer_scope(&request.drive_id),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn read_file_preview(
    state: State<'_, AppState>,
    request: ReadFilePreviewRequest,
) -> AppResult<FilePreview> {
    let files = state.files.clone();
    blocking(
        Arc::clone(&state.blocking_slots),
        "无法读取文件预览",
        move || files.read_preview(&request.entry_ref),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_everything_status(
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> AppResult<EverythingStatus> {
    state.mark_frontend_ready();
    if refresh.unwrap_or(false) {
        state.everything.recheck().await
    } else {
        Ok(state.everything.status().await)
    }
}

#[tauri::command]
#[specta::specta]
pub async fn retry_everything_connection(
    state: State<'_, AppState>,
) -> AppResult<EverythingStatus> {
    state.mark_frontend_ready();
    state.everything.retry().await
}

#[tauri::command]
#[specta::specta]
pub async fn open_everything_download_page(state: State<'_, AppState>) -> AppResult<()> {
    state.everything.open_download_page().await
}

#[tauri::command]
#[specta::specta]
pub async fn search_everything_files(
    state: State<'_, AppState>,
    request: SearchEverythingFilesRequest,
) -> AppResult<FileSearchResponse> {
    let drives = state
        .files
        .list_computer_drives()
        .into_iter()
        .map(|drive| drive.id)
        .collect();
    state.everything.search(request, drives).await
}
