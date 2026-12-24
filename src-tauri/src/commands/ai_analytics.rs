use crate::app::AppState;
use crate::error::{AppErrorDto, AppResult};
use crate::modules::ai::analytics::{
    self, AiUsageAnalyticsResponse, AiUsageLogDetail, AiUsageLogPage, AiUsageLogQuery, AiUsageQuery,
};
use crate::modules::ai::chat::TrayChatTask;
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn get_ai_usage_analytics(
    state: State<'_, AppState>,
    query: AiUsageQuery,
) -> AppResult<AiUsageAnalyticsResponse> {
    let pool = state
        .persistence
        .pool_handle()
        .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地数据库尚未就绪"))?;
    analytics::get_usage_analytics(&pool, query).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_ai_usage_logs(
    state: State<'_, AppState>,
    query: AiUsageLogQuery,
) -> AppResult<AiUsageLogPage> {
    let pool = state
        .persistence
        .pool_handle()
        .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地数据库尚未就绪"))?;
    analytics::list_usage_logs(&pool, query).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_ai_usage_log_detail(
    state: State<'_, AppState>,
    id: String,
    is_legacy: bool,
) -> AppResult<AiUsageLogDetail> {
    let pool = state
        .persistence
        .pool_handle()
        .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地数据库尚未就绪"))?;
    analytics::get_usage_log_detail(&pool, &id, is_legacy).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_tray_chat_tasks(state: State<'_, AppState>) -> AppResult<Vec<TrayChatTask>> {
    state.ai_chat.tray_tasks().await
}
