use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::knowledge::domain::{
    KnowledgeBase, KnowledgeBaseIdRequest, RenameKnowledgeBaseRequest, SaveKnowledgeBaseRequest,
    SetKnowledgeBaseFavoriteRequest,
};
use crate::modules::knowledge::settings::{KnowledgeSettings, SaveKnowledgeSettingsRequest};

#[tauri::command]
#[specta::specta]
pub async fn get_knowledge_base_settings(
    state: State<'_, AppState>,
    request: KnowledgeBaseIdRequest,
) -> AppResult<KnowledgeSettings> {
    state.knowledge.get_settings(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn save_knowledge_base_settings(
    state: State<'_, AppState>,
    request: SaveKnowledgeSettingsRequest,
) -> AppResult<KnowledgeSettings> {
    state.knowledge.save_settings(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_knowledge_bases(state: State<'_, AppState>) -> AppResult<Vec<KnowledgeBase>> {
    state.knowledge.list().await
}

#[tauri::command]
#[specta::specta]
pub async fn create_knowledge_base(
    state: State<'_, AppState>,
    request: SaveKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.create(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_knowledge_base(
    state: State<'_, AppState>,
    request: SaveKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.update(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn rename_knowledge_base(
    state: State<'_, AppState>,
    request: RenameKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.rename(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_knowledge_base_favorite(
    state: State<'_, AppState>,
    request: SetKnowledgeBaseFavoriteRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.set_favorite(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn read_knowledge_cover(
    state: State<'_, AppState>,
    request: KnowledgeBaseIdRequest,
) -> AppResult<Option<String>> {
    state.knowledge.read_cover(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_knowledge_base(
    state: State<'_, AppState>,
    request: KnowledgeBaseIdRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge.delete(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn duplicate_knowledge_base(
    state: State<'_, AppState>,
    request: crate::modules::knowledge::domain::DuplicateKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.duplicate(request).await
}
