use crate::app::AppState;
use crate::contracts::DirectoryEntry;
use crate::error::AppResult;
use crate::modules::view_handoffs::{
    ExplorerEntryHandoff, ViewHandoff, require_main, resolve_entries,
};
use tauri::{Runtime, State, WebviewWindow};

#[tauri::command]
#[specta::specta]
pub async fn store_view_handoff<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
    generation: String,
    revision: u32,
    value: ViewHandoff,
) -> AppResult<String> {
    require_main(window.label())?;
    state
        .view_handoffs
        .store(generation.clone(), revision, &value, &state.files, || {
            state.window_close_guard.owns(&id) && state.window_close_guard.hiding(&generation)
        })
}

#[tauri::command]
#[specta::specta]
pub async fn read_view_handoff<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    generation: String,
    token: String,
) -> AppResult<ViewHandoff> {
    require_main(window.label())?;
    state.view_handoffs.read(&generation, &token)
}

#[tauri::command]
#[specta::specta]
pub fn release_view_handoff<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    generation: String,
    token: String,
) -> AppResult<bool> {
    require_main(window.label())?;
    Ok(state.view_handoffs.release(&generation, &token))
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_view_entries<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    entries: Vec<ExplorerEntryHandoff>,
) -> AppResult<Vec<DirectoryEntry>> {
    require_main(window.label())?;
    let files = state.files.clone();
    super::file_manager::blocking(
        state.blocking_slots.clone(),
        "无法重新核对文件",
        move || resolve_entries(&files, &entries),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_cloud_view<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    library_id: String,
    id: String,
) -> AppResult<crate::modules::cloud_documents::domain::CloudDocument> {
    require_main(window.label())?;
    state.cloud_documents.resolve_view(library_id, id).await
}
