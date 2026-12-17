use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    modules::mcp_market::domain::*,
};
use tauri::{State, Window};

fn authorize<R: tauri::Runtime>(window: &Window<R>) -> AppResult<()> {
    authorize_label(window.label())
}

fn authorize_label(label: &str) -> AppResult<()> {
    if label != "main" {
        return Err(AppErrorDto::new(
            "mcp_market.forbidden",
            "当前窗口无权访问 MCP 市场",
        ));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn get_mcp_market_category_counts<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: McpMarketCategoryCountsRequest,
) -> AppResult<McpMarketCategoryCounts> {
    authorize(&window)?;
    state.mcp_market.category_counts(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn open_mcp_market_repository<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    url: String,
) -> AppResult<()> {
    authorize(&window)?;
    crate::modules::mcp_market::browser::open_repository(url, state.blocking_slots.clone()).await
}

#[tauri::command]
#[specta::specta]
pub async fn cached_market_page<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
) -> AppResult<Option<(McpMarketPage, u32)>> {
    authorize(&window)?;
    state.mcp_market.cached_page().await
}

#[tauri::command]
#[specta::specta]
pub async fn market_icon<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    owner_id: String,
    identifier: String,
) -> AppResult<Option<String>> {
    authorize(&window)?;
    state.mcp_market.icon(owner_id, identifier).await
}

#[tauri::command]
#[specta::specta]
pub async fn search_mcp_market<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: McpMarketSearchRequest,
) -> AppResult<McpMarketPage> {
    authorize(&window)?;
    state.mcp_market.search(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn view_mcp_market_service<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: McpMarketDetailRequest,
) -> AppResult<McpMarketDetail> {
    authorize(&window)?;
    state.mcp_market.detail(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn fetch_all_mcp_market<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    request: McpMarketSearchRequest,
) -> AppResult<McpMarketCollection> {
    authorize(&window)?;
    state.mcp_market.fetch_all(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn authenticate_mcp_market<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    owner_id: String,
) -> AppResult<()> {
    authorize(&window)?;
    state.mcp_market.authenticate(&owner_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_mcp_market<R: tauri::Runtime>(
    window: Window<R>,
    state: State<'_, AppState>,
    owner_id: String,
) -> AppResult<()> {
    authorize(&window)?;
    state.mcp_market.cancel(&owner_id).await
}

#[cfg(all(test, feature = "binding-export"))]
mod tests {
    use super::authorize_label;

    #[test]
    fn only_the_main_window_can_access_market_commands() {
        assert!(authorize_label("main").is_ok());
        assert_eq!(
            authorize_label("untrusted")
                .expect_err("deny other window")
                .code,
            "mcp_market.forbidden"
        );
    }
}
