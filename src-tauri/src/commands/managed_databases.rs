use tauri::{Runtime, State, WebviewWindow};

use crate::{app::AppState, error::AppResult, modules::managed_databases::domain::*};

#[tauri::command]
#[specta::specta]
pub async fn list_database_connections(
    state: State<'_, AppState>,
) -> AppResult<Vec<DatabaseConnectionView>> {
    state.managed_databases.list().await
}

#[tauri::command]
#[specta::specta]
pub async fn save_database_connection<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: SaveDatabaseConnectionRequest,
) -> AppResult<DatabaseConnectionView> {
    state.managed_databases.save(window.label(), request).await
}

#[tauri::command]
#[specta::specta]
pub async fn copy_database_connection(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<DatabaseConnectionView> {
    state.managed_databases.copy(&id).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_database_connection<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state.managed_databases.delete(window.label(), &id).await
}

#[tauri::command]
#[specta::specta]
pub async fn connect_database<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state.managed_databases.connect(window.label(), &id).await
}

#[tauri::command]
#[specta::specta]
pub async fn close_database_connection<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state.managed_databases.close(window.label(), &id).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_connection_databases<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<Vec<String>> {
    state.managed_databases.databases(window.label(), &id).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_database_connection<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: TestDatabaseConnectionRequest,
) -> AppResult<DatabaseConnectionTestResult> {
    state.managed_databases.test(window.label(), request).await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_database_connection_test<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state
        .managed_databases
        .cancel_test(window.label(), &id)
        .await
}
