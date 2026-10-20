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

#[tauri::command]
#[specta::specta]
pub async fn load_database_objects<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: LoadDatabaseObjectsRequest,
) -> AppResult<DatabaseObjectPage> {
    state
        .managed_databases
        .load_objects(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn open_database_session<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: OpenDatabaseSessionRequest,
) -> AppResult<DatabaseSessionView> {
    state
        .managed_databases
        .open_session(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub fn start_database_query<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: StartDatabaseQueryRequest,
    on_event: tauri::ipc::Channel<DatabaseQueryFrame>,
) -> AppResult<String> {
    state
        .managed_databases
        .start_query(window.label(), request, move |frame| {
            on_event.send(frame).is_ok()
        })
}

#[tauri::command]
#[specta::specta]
pub fn ack_database_query<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    task_id: String,
    sequence: u32,
) -> AppResult<()> {
    state
        .managed_databases
        .ack_query(window.label(), &task_id, sequence)
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_database_query<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    task_id: String,
) -> AppResult<()> {
    state
        .managed_databases
        .cancel_query(window.label(), &task_id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn close_database_session<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    state
        .managed_databases
        .close_session(window.label(), &id)
        .await
}

#[tauri::command]
#[specta::specta]
pub fn get_database_session_status<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<DatabaseTransactionStatus> {
    state.managed_databases.session_status(window.label(), &id)
}

#[tauri::command]
#[specta::specta]
pub fn control_database_transaction<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: ControlDatabaseTransactionRequest,
    on_event: tauri::ipc::Channel<DatabaseQueryFrame>,
) -> AppResult<String> {
    state
        .managed_databases
        .control_transaction(window.label(), request, move |frame| {
            on_event.send(frame).is_ok()
        })
}

#[tauri::command]
#[specta::specta]
pub fn browse_database_table<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: BrowseDatabaseTableRequest,
    on_event: tauri::ipc::Channel<DatabaseQueryFrame>,
) -> AppResult<String> {
    state
        .managed_databases
        .browse_table(window.label(), request, move |frame| {
            on_event.send(frame).is_ok()
        })
}

#[tauri::command]
#[specta::specta]
pub fn save_database_table<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: SaveDatabaseTableRequest,
    on_event: tauri::ipc::Channel<DatabaseQueryFrame>,
) -> AppResult<String> {
    state
        .managed_databases
        .save_table(window.label(), request, move |frame| {
            on_event.send(frame).is_ok()
        })
}

#[tauri::command]
#[specta::specta]
pub fn preview_database_cell<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: PreviewDatabaseCellRequest,
    on_event: tauri::ipc::Channel<DatabaseQueryFrame>,
) -> AppResult<String> {
    state
        .managed_databases
        .preview_cell(window.label(), request, move |frame| {
            on_event.send(frame).is_ok()
        })
}
