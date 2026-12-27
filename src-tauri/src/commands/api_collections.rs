use crate::modules::api_collections::websocket::*;
use tauri::State;

use crate::modules::api_collections::configuration::*;
use crate::modules::api_collections::http_domain::*;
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
    state.collection_http.mutate_navigation(request).await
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

#[tauri::command]
#[specta::specta]
pub async fn stage_api_collection_secret(
    state: State<'_, AppState>,
    request: StageCollectionSecretRequest,
) -> AppResult<String> {
    state.api_collections.stage_secret(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn release_api_collection_secrets(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> AppResult<()> {
    state.api_collections.release_secrets(ids).await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_api_collection_configuration(
    state: State<'_, AppState>,
    request: PreviewCollectionConfigurationRequest,
) -> AppResult<EffectiveCollectionConfiguration> {
    state.api_collections.preview_configuration(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn subscribe_api_collection_requests(
    state: State<'_, AppState>,
    channel: tauri::ipc::Channel<CollectionHttpNotice>,
) -> AppResult<String> {
    state.collection_http.subscribe(channel).await
}

#[tauri::command]
#[specta::specta]
pub async fn detach_collection_observer(
    state: State<'_, AppState>,
    owner_id: String,
    observer_id: String,
) -> AppResult<()> {
    state.collection_http.change_observer(&owner_id, &observer_id, None).await
}

#[tauri::command]
#[specta::specta]
pub async fn resume_collection_observer(
    state: State<'_, AppState>,
    owner_id: String,
    previous_id: String,
    observer_id: String,
    channel: tauri::ipc::Channel<CollectionHttpNotice>,
) -> AppResult<()> {
    state.collection_http.change_observer(&owner_id, &previous_id, Some((observer_id, channel))).await
}

#[tauri::command]
#[specta::specta]
pub async fn acknowledge_api_collection_requests(
    state: State<'_, AppState>,
    owner_id: String,
    sequence: u32,
) -> AppResult<()> {
    state.collection_http.acknowledge(&owner_id, sequence).await
}

#[tauri::command]
#[specta::specta]
pub async fn disconnect_api_collection_requests(
    state: State<'_, AppState>,
    owner_id: String,
) -> AppResult<()> {
    state.collection_http.disconnect(&owner_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn start_api_collection_request(
    state: State<'_, AppState>,
    request: StartCollectionHttpRequest,
) -> AppResult<CollectionHttpExecution> {
    state.collection_http.start(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn stop_api_collection_request(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
) -> AppResult<()> {
    state.collection_http.stop_node(&owner_id, &node_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn close_api_collection_request(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
) -> AppResult<()> {
    state.collection_http.close_node(&owner_id, &node_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_api_collection_response(
    state: State<'_, AppState>,
    owner_id: String,
    execution_id: String,
) -> AppResult<CollectionHttpResponse> {
    state.collection_http.response(&owner_id, &execution_id)
}

#[tauri::command]
#[specta::specta]
pub async fn pick_api_collection_body_file(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
) -> AppResult<Option<crate::modules::api_collections::body::CollectionBodyFile>> {
    state
        .collection_http
        .pick_body_file(owner_id, node_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_api_collection_history(
    state: State<'_, AppState>,
    request: crate::modules::api_collections::history::ListCollectionHistoryRequest,
) -> AppResult<crate::modules::api_collections::history::CollectionHistoryPage> {
    state.api_collections.history_page(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn list_api_collection_request_history(
    state: State<'_, AppState>,
    offset: u32,
    limit: u16,
) -> AppResult<crate::modules::api_collections::history::CollectionRequestHistoryPage> {
    state.api_collections.all_history_page(offset, limit).await
}
#[tauri::command]
#[specta::specta]
pub async fn delete_api_collection_history(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> AppResult<()> {
    state.api_collections.delete_history(ids).await
}
#[tauri::command]
#[specta::specta]
pub async fn get_api_collection_history(
    state: State<'_, AppState>,
    collection_id: String,
    id: String,
) -> AppResult<crate::modules::api_collections::history::CollectionHistoryDetail> {
    state
        .api_collections
        .history_detail(collection_id, id)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn list_api_collection_url_suggestions(
    state: State<'_, AppState>,
    collection_id: String,
    prefix: String,
) -> AppResult<Vec<crate::modules::api_collections::history::CollectionUrlSuggestion>> {
    state
        .api_collections
        .history_urls(collection_id, prefix)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn clear_api_collection_cookies(
    state: State<'_, AppState>,
    collection_id: String,
) -> AppResult<()> {
    state.api_collections.clear_cookies(collection_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn discover_api_collection_python(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
    refresh: bool,
) -> AppResult<crate::modules::api_collections::python::CollectionPythonDiscovery> {
    state
        .collection_http
        .discover_python(owner_id, node_id, refresh)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn get_api_collection_python(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
) -> AppResult<Option<crate::modules::api_collections::python::CollectionPythonEnvironment>> {
    state
        .collection_http
        .python_environment(owner_id, node_id)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn prepare_api_collection_python(
    state: State<'_, AppState>,
    request: crate::modules::api_collections::python::PrepareCollectionPythonRequest,
) -> AppResult<crate::modules::api_collections::python::CollectionPythonEnvironment> {
    state.collection_http.prepare_python(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn clear_api_collection_python(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
) -> AppResult<()> {
    state.collection_http.clear_python(owner_id, node_id).await
}
#[tauri::command]
#[specta::specta]
pub async fn cancel_api_collection_python(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
) -> AppResult<()> {
    state.collection_http.cancel_python(owner_id, node_id).await
}
#[tauri::command]
#[specta::specta]
pub async fn edit_api_collection_script_file(
    state: State<'_, AppState>,
    request: crate::modules::api_collections::python::CollectionScriptFileRequest,
) -> AppResult<Option<crate::modules::api_collections::python::CollectionScriptFileResult>> {
    state.collection_http.script_file(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn start_api_collection_websocket(
    state: State<'_, AppState>,
    request: StartCollectionWsRequest,
) -> AppResult<CollectionWsSession> {
    state.collection_http.start_websocket(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn disconnect_api_collection_websocket(
    state: State<'_, AppState>,
    owner_id: String,
    session_id: String,
) -> AppResult<()> {
    state
        .collection_http
        .disconnect_websocket(owner_id, session_id)
        .await
}
#[tauri::command]
#[specta::specta]
pub async fn send_api_collection_websocket(
    state: State<'_, AppState>,
    request: SendCollectionWsRequest,
) -> AppResult<CollectionWsSendReceipt> {
    state.collection_http.send_websocket(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn list_api_collection_ws_messages(
    state: State<'_, AppState>,
    request: ListCollectionWsMessagesRequest,
) -> AppResult<CollectionWsMessagePage> {
    state.collection_http.websocket_messages(request)
}
#[tauri::command]
#[specta::specta]
pub async fn get_api_collection_ws_content(
    state: State<'_, AppState>,
    request: GetCollectionWsContentRequest,
) -> AppResult<CollectionWsMessageContent> {
    state.collection_http.websocket_content(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn get_api_collection_ws_handshake(
    state: State<'_, AppState>,
    owner_id: String,
    session_id: String,
) -> AppResult<CollectionWsHandshake> {
    state
        .collection_http
        .websocket_handshake(owner_id, session_id)
}
#[tauri::command]
#[specta::specta]
pub async fn pick_api_collection_ws_file(
    state: State<'_, AppState>,
    owner_id: String,
    node_id: String,
) -> AppResult<Option<crate::modules::api_collections::body::CollectionBodyFile>> {
    state
        .collection_http
        .pick_websocket_file(owner_id, node_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_api_collection_environments(
    state: State<'_, AppState>,
) -> AppResult<crate::modules::api_collections::environment::CollectionEnvironmentCatalog> {
    state.api_collections.list_environments().await
}
#[tauri::command]
#[specta::specta]
pub async fn mutate_api_collection_environment(
    state: State<'_, AppState>,
    request: crate::modules::api_collections::environment::MutateCollectionEnvironmentRequest,
) -> AppResult<crate::modules::api_collections::environment::CollectionEnvironmentCatalog> {
    state.api_collections.mutate_environment(request).await
}
