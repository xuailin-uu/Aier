use tauri::State;

use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::ai::chat::AiChatMessage;
use crate::modules::translation::domain::{
    RegenerateAiChatTranslationRequest, TestTranslationProviderRequest, TranslateTextRequest,
    TranslationProviderTestResult, TranslationResult, TranslationSettings,
    UpdateTranslationPreferencesRequest, UpdateTranslationProviderRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn get_translation_settings(
    state: State<'_, AppState>,
) -> AppResult<TranslationSettings> {
    state.translation.get_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn update_translation_provider(
    state: State<'_, AppState>,
    request: UpdateTranslationProviderRequest,
) -> AppResult<TranslationSettings> {
    state.translation.update_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_translation_preferences(
    state: State<'_, AppState>,
    request: UpdateTranslationPreferencesRequest,
) -> AppResult<TranslationSettings> {
    state.translation.update_preferences(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_translation_provider(
    state: State<'_, AppState>,
    request: TestTranslationProviderRequest,
) -> AppResult<TranslationProviderTestResult> {
    state.translation.test_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn translate_text(
    state: State<'_, AppState>,
    request: TranslateTextRequest,
) -> AppResult<TranslationResult> {
    state.translation.translate(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn regenerate_ai_chat_translation(
    state: State<'_, AppState>,
    request: RegenerateAiChatTranslationRequest,
) -> AppResult<AiChatMessage> {
    let text = state
        .ai_chat
        .translation_regeneration_source(&request.conversation_id, &request.assistant_message_id)
        .await?;
    let result = state
        .translation
        .translate(TranslateTextRequest {
            provider: request.provider,
            target_language: request.target_language,
            text,
        })
        .await?;
    state
        .ai_chat
        .complete_translation_regeneration(
            &request.conversation_id,
            &request.assistant_message_id,
            &result.translated_text,
        )
        .await
}
