use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::settings_operations::{
    SettingsOperationKey, SettingsOperationRequest, SettingsOperationSnapshot,
};
use crate::modules::view_handoffs::require_main;
use tauri::{Runtime, State, WebviewWindow};

#[tauri::command]
#[specta::specta]
pub async fn start_settings_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    key: SettingsOperationKey,
    request: SettingsOperationRequest,
) -> AppResult<()> {
    require_main(window.label())?;
    state.settings_operations.start(&state, key, request)
}

#[tauri::command]
#[specta::specta]
pub async fn read_settings_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    key: SettingsOperationKey,
    after: Option<u32>,
) -> AppResult<SettingsOperationSnapshot> {
    require_main(window.label())?;
    drop(window);
    state.settings_operations.read(key, after).await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_settings_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    key: SettingsOperationKey,
) -> AppResult<()> {
    require_main(window.label())?;
    state.settings_operations.cancel(key)
}

#[tauri::command]
#[specta::specta]
pub async fn release_settings_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    key: SettingsOperationKey,
    revision: u32,
) -> AppResult<bool> {
    require_main(window.label())?;
    Ok(state.settings_operations.release(key, revision))
}
