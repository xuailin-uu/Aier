use crate::modules::terminal_connections::{
    ConnectionTestResult, PrivateKeyMutation, SelectedPrivateKeyFile, TestTerminalConnectionRequest,
};
use crate::{
    app::AppState,
    error::{AppErrorDto, AppResult},
    modules::terminal_assets::{MutateTerminalAssetRequest, TerminalAssetLibrary},
};
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn test_terminal_connection(
    state: State<'_, AppState>,
    request: TestTerminalConnectionRequest,
) -> AppResult<ConnectionTestResult> {
    state.terminal_connections.test(request).await
}

#[tauri::command]
#[specta::specta]
pub fn cancel_terminal_connection_test(state: State<'_, AppState>, owner_id: String) {
    state.terminal_connections.cancel(&owner_id);
}

#[tauri::command]
#[specta::specta]
pub async fn select_ssh_private_key_file(
    state: State<'_, AppState>,
) -> AppResult<Option<SelectedPrivateKeyFile>> {
    state.terminal_connections.pick_file().await
}

#[tauri::command]
#[specta::specta]
pub fn discard_ssh_private_key_file(state: State<'_, AppState>, token: String) {
    state.terminal_connections.discard_file(&token);
}

#[tauri::command]
#[specta::specta]
pub async fn mutate_ssh_private_key(
    state: State<'_, AppState>,
    request: PrivateKeyMutation,
) -> AppResult<TerminalAssetLibrary> {
    state.terminal_connections.mutate_key(request).await
}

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
