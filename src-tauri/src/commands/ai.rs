use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::ai::domain::{
    AiGeneralSettings, AiModel, AiModelIdRequest, AiProvider, AiProviderIdRequest,
    AiProviderTestResult, CreateAiModelRequest, CreateAiProviderRequest, DeleteAiProviderPreview,
    DeleteAiProviderRequest, FetchAiModelsResponse, ReorderAiModelsRequest,
    RevealedAiProviderApiKey, UpdateAiGeneralSettingsRequest, UpdateAiModelRequest,
    UpdateAiProviderRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn get_ai_general_settings(state: State<'_, AppState>) -> AppResult<AiGeneralSettings> {
    state.ai.get_general_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn update_ai_general_settings(
    state: State<'_, AppState>,
    request: UpdateAiGeneralSettingsRequest,
) -> AppResult<AiGeneralSettings> {
    state.ai.update_general_settings(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_providers(state: State<'_, AppState>) -> AppResult<Vec<AiProvider>> {
    state.ai.list_providers().await
}

#[tauri::command]
#[specta::specta]
pub async fn create_ai_provider(
    state: State<'_, AppState>,
    request: CreateAiProviderRequest,
) -> AppResult<AiProvider> {
    state.ai.create_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_ai_provider(
    state: State<'_, AppState>,
    request: UpdateAiProviderRequest,
) -> AppResult<AiProvider> {
    state.ai.update_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn reveal_ai_provider_api_key(
    state: State<'_, AppState>,
    request: AiProviderIdRequest,
) -> AppResult<RevealedAiProviderApiKey> {
    state.ai.reveal_provider_api_key(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_delete_ai_provider(
    state: State<'_, AppState>,
    request: AiProviderIdRequest,
) -> AppResult<DeleteAiProviderPreview> {
    state.ai.preview_delete_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_ai_provider(
    state: State<'_, AppState>,
    request: DeleteAiProviderRequest,
) -> AppResult<EmptyResponse> {
    state.ai.delete_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_ai_provider_models(
    state: State<'_, AppState>,
    request: AiProviderIdRequest,
) -> AppResult<FetchAiModelsResponse> {
    state.ai.fetch_provider_models(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_ai_model(
    state: State<'_, AppState>,
    request: AiModelIdRequest,
) -> AppResult<AiProviderTestResult> {
    state.ai.test_model(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_models(state: State<'_, AppState>) -> AppResult<Vec<AiModel>> {
    state.ai.list_models().await
}

#[tauri::command]
#[specta::specta]
pub async fn create_ai_model(
    state: State<'_, AppState>,
    request: CreateAiModelRequest,
) -> AppResult<AiModel> {
    state.ai.create_model(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_ai_model(
    state: State<'_, AppState>,
    request: UpdateAiModelRequest,
) -> AppResult<AiModel> {
    state.ai.update_model(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_ai_model(
    state: State<'_, AppState>,
    request: AiModelIdRequest,
) -> AppResult<EmptyResponse> {
    state.ai.delete_model(&request.model_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn reorder_ai_models(
    state: State<'_, AppState>,
    request: ReorderAiModelsRequest,
) -> AppResult<EmptyResponse> {
    state.ai.reorder_models(request).await
}
