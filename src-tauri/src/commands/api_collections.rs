use tauri::State;

use crate::{app::AppState, error::AppResult, modules::api_collections::domain::*};

#[tauri::command]
#[specta::specta]
pub async fn list_api_collection_nodes(
    state: State<'_, AppState>,
    request: ListCollectionNodesRequest,
) -> AppResult<CollectionNodePage> {
    state.api_collections.list(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn create_api_collection_node(
    state: State<'_, AppState>,
    request: CreateCollectionNodeRequest,
) -> AppResult<CollectionNode> {
    state.api_collections.create(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_api_collection_definition(
    state: State<'_, AppState>,
    node_id: String,
) -> AppResult<CollectionDefinition> {
    state.api_collections.get(&node_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn save_api_collection_definition(
    state: State<'_, AppState>,
    request: SaveCollectionDefinitionRequest,
) -> AppResult<CollectionDefinition> {
    state.api_collections.save(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn mutate_api_collection_navigation(
    state: State<'_, AppState>,
    request: MutateCollectionNavigationRequest,
) -> AppResult<CollectionNavigationResult> {
    state.api_collections.mutate_navigation(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_api_collection_paths(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> AppResult<Vec<CollectionNodePath>> {
    state.api_collections.paths(ids).await
}

#[tauri::command]
#[specta::specta]
pub async fn search_api_collection_nodes(
    state: State<'_, AppState>,
    request: SearchCollectionNodesRequest,
) -> AppResult<CollectionSearchPage> {
    state.api_collections.search(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_api_collection_deletion(
    state: State<'_, AppState>,
    node_id: String,
) -> AppResult<CollectionDeletionPreview> {
    state.api_collections.deletion_preview(&node_id).await
}
