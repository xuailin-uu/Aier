use tauri::State;

use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::web_search::domain::{
    FirecrawlTestResult, TestFirecrawlRequest, TestWebSearchProviderRequest,
    UpdateFirecrawlConfigRequest, UpdateWebSearchPreferencesRequest,
    UpdateWebSearchProviderRequest, WebSearchProviderTestResult, WebSearchSettings,
};

#[tauri::command]
#[specta::specta]
pub async fn get_web_search_settings(state: State<'_, AppState>) -> AppResult<WebSearchSettings> {
    state.web_search.get_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn update_web_search_provider(
    state: State<'_, AppState>,
    request: UpdateWebSearchProviderRequest,
) -> AppResult<WebSearchSettings> {
    state.web_search.update_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_web_search_provider(
    state: State<'_, AppState>,
    request: TestWebSearchProviderRequest,
) -> AppResult<WebSearchProviderTestResult> {
    state.web_search.test_provider(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_web_search_preferences(
    state: State<'_, AppState>,
    request: UpdateWebSearchPreferencesRequest,
) -> AppResult<WebSearchSettings> {
    state.web_search.update_preferences(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_firecrawl_config(
    state: State<'_, AppState>,
    request: UpdateFirecrawlConfigRequest,
) -> AppResult<WebSearchSettings> {
    state.web_search.update_firecrawl(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_firecrawl(
    state: State<'_, AppState>,
    request: Option<TestFirecrawlRequest>,
) -> AppResult<FirecrawlTestResult> {
    state.web_search.test_firecrawl(request).await
}
