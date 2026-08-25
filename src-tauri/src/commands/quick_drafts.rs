use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::quick_drafts::domain::{
    QuickDraft, QuickDraftIdRequest, SaveQuickDraftFileRequest, UpdateQuickDraftRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn list_quick_drafts(state: State<'_, AppState>) -> AppResult<Vec<QuickDraft>> {
    state.quick_drafts.list().await
}

#[tauri::command]
#[specta::specta]
pub async fn create_quick_draft(state: State<'_, AppState>) -> AppResult<QuickDraft> {
    state.quick_drafts.create().await
}

#[tauri::command]
#[specta::specta]
pub async fn update_quick_draft(
    state: State<'_, AppState>,
    request: UpdateQuickDraftRequest,
) -> AppResult<QuickDraft> {
    state.quick_drafts.update(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_quick_draft(
    state: State<'_, AppState>,
    request: QuickDraftIdRequest,
) -> AppResult<EmptyResponse> {
    state.quick_drafts.delete(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn open_quick_draft_file(state: State<'_, AppState>) -> AppResult<Option<QuickDraft>> {
    state.quick_drafts.open_file().await
}

#[tauri::command]
#[specta::specta]
pub async fn save_quick_draft_file(
    state: State<'_, AppState>,
    request: SaveQuickDraftFileRequest,
) -> AppResult<Option<QuickDraft>> {
    state.quick_drafts.save_file(request).await
}
