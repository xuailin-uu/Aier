use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::ai::domain::{
    AiGeneralSettings, AiModel, AiModelIdRequest, AiProvider, AiProviderApiKey,
    AiProviderIdRequest, AiProviderTestResult, CreateAiModelRequest,
    CreateAiProviderApiKeyRequest, CreateAiProviderRequest, DeleteAiProviderApiKeyRequest,
    DeleteAiProviderPreview, DeleteAiProviderRequest, FetchAiModelsResponse,
    FetchAiProviderModelsRequest, ReorderAiModelsRequest, RevealedAiProviderApiKey,
    UpdateAiGeneralSettingsRequest, UpdateAiModelRequest, UpdateAiProviderApiKeyRequest,
    UpdateAiProviderRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn get_ai_general_settings(state: State<'_, AppState>) -> AppResult<AiGeneralSettings> {
    state.ai.get_general_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn probe_ai_agent_toolchain()
-> AppResult<crate::modules::ai::task_shell::AgentToolchainStatus> {
    crate::modules::ai::task_shell::probe_toolchain().await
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
pub async fn create_ai_provider_api_key(
    state: State<'_, AppState>,
    request: CreateAiProviderApiKeyRequest,
) -> AppResult<AiProviderApiKey> {
    state.ai.create_provider_api_key(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_ai_provider_api_key(
    state: State<'_, AppState>,
    request: UpdateAiProviderApiKeyRequest,
) -> AppResult<AiProviderApiKey> {
    state.ai.update_provider_api_key(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_ai_provider_api_key(
    state: State<'_, AppState>,
    request: DeleteAiProviderApiKeyRequest,
) -> AppResult<EmptyResponse> {
    state.ai.delete_provider_api_key(request).await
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
pub async fn probe_ai_provider(
    state: State<'_, AppState>,
    request: crate::modules::ai::domain::ProbeAiProviderRequest,
) -> AppResult<FetchAiModelsResponse> {
    state.ai.probe_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_ai_provider_models(
    state: State<'_, AppState>,
    request: FetchAiProviderModelsRequest,
) -> AppResult<FetchAiModelsResponse> {
    state.ai.fetch_provider_models_for_key(request).await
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

#[tauri::command]
#[specta::specta]
pub async fn authorize_ai_provider<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    request: crate::modules::ai::domain::ProviderOAuthRequest,
    device_code: tauri::ipc::Channel<String>,
) -> AppResult<AiProvider> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    state
        .ai
        .authorize_provider(
            request,
            &state.tasks,
            state.blocking_slots.clone(),
            device_code,
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_ai_provider_oauth<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<EmptyResponse> {
    crate::modules::ai::message_links::authorize_window(window.label())?;
    state.ai.cancel_oauth(&session_id);
    Ok(EmptyResponse { ok: true })
}

#[tauri::command]
#[specta::specta]
pub async fn available_ai_oauth_services() -> Vec<crate::modules::ai::domain::OAuthService> {
    use crate::modules::ai::domain::OAuthService::*;
    let mut services = Vec::new();
    for service in [Codex, Claude, Antigravity, Xai, OpenRouter] {
        if service == OpenRouter || service.registration().await.is_ok() {
            services.push(service);
        }
    }
    services
}
