use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    modules::terminal_assets::{MutateTerminalAssetRequest, TerminalAssetLibrary},
};
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn list_terminal_assets(state: State<'_, AppState>) -> AppResult<TerminalAssetLibrary> {
    let repository = state.terminal_assets.clone();
    let permit = state
        .blocking_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        repository.list()
    })
    .await
    .map_err(|_| AppErrorDto::new("terminal.assets_worker", "读取资产失败"))?
}

#[tauri::command]
#[specta::specta]
pub async fn mutate_terminal_asset(
    state: State<'_, AppState>,
    request: MutateTerminalAssetRequest,
) -> AppResult<TerminalAssetLibrary> {
    let repository = state.terminal_assets.clone();
    let permit = state
        .blocking_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        repository.mutate(request)
    })
    .await
    .map_err(|_| AppErrorDto::new("terminal.assets_worker", "保存资产失败"))?
}
