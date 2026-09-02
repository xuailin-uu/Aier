use tauri::State;

use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::translation::domain::{
    TestTranslationProviderRequest, TranslateTextRequest, TranslationProviderTestResult,
    TranslationResult, TranslationSettings, UpdateTranslationPreferencesRequest,
    UpdateTranslationProviderRequest,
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
