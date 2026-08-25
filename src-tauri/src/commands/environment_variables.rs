use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::environment_variables::domain::{
    DeleteEnvironmentVariableRequest, EnvironmentVariableSnapshot, OpenEnvironmentDirectoryRequest,
    SaveEnvironmentVariableRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn list_environment_variables(
    state: State<'_, AppState>,
) -> AppResult<EnvironmentVariableSnapshot> {
    state.environment_variables.list().await
}

#[tauri::command]
#[specta::specta]
pub async fn save_environment_variable(
    state: State<'_, AppState>,
    request: SaveEnvironmentVariableRequest,
) -> AppResult<EnvironmentVariableSnapshot> {
    state.environment_variables.save(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_environment_variable(
    state: State<'_, AppState>,
    request: DeleteEnvironmentVariableRequest,
) -> AppResult<EnvironmentVariableSnapshot> {
    state.environment_variables.delete(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn open_environment_directory(
    state: State<'_, AppState>,
    request: OpenEnvironmentDirectoryRequest,
) -> AppResult<EmptyResponse> {
    state.environment_variables.open_directory(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn open_environment_settings(state: State<'_, AppState>) -> AppResult<EmptyResponse> {
    state.environment_variables.open_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn restore_environment_variable_change(
    state: State<'_, AppState>,
) -> AppResult<EnvironmentVariableSnapshot> {
    state.environment_variables.restore_last_change().await
}
