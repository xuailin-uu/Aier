use tauri::{Runtime, State, WebviewWindow};

use crate::{
    app::AppState,
    error::AppResult,
    modules::managed_databases::{
        MongoAggregateRequest, MongoCollectionMutationRequest, MongoCollectionRequest,
        MongoCollectionView, MongoDocumentMutationRequest, MongoDocumentMutationResult,
        MongoDocumentPage, MongoDocumentPageRequest, MongoIndexListRequest,
        MongoIndexMutationRequest, MongoIndexView, RedisCommandRequest, RedisCommandResult,
        RedisKeyPage, RedisKeyPageRequest, domain::*,
    },
};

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
    let existing_id = request.id.clone();
    if let Some(id) = &request.id {
        state
            .terminal
            .close_database_sessions(window.label(), id)
            .await?;
    }
    let saved = state
        .managed_databases
        .save(window.label(), request)
        .await?;
    if let Some(id) = existing_id {
        state
            .terminal
            .close_database_sessions(window.label(), &id)
            .await?;
    }
    Ok(saved)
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
    state
        .terminal
        .close_database_sessions(window.label(), &id)
        .await?;
    state.managed_databases.delete(window.label(), &id).await?;
    state
        .terminal
        .close_database_sessions(window.label(), &id)
        .await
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
    state
        .terminal
        .close_database_sessions(window.label(), &id)
        .await?;
    state.managed_databases.close(window.label(), &id).await?;
    state
        .terminal
        .close_database_sessions(window.label(), &id)
        .await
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
pub async fn pick_sqlite_file<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: PickSqliteFileRequest,
) -> AppResult<Option<SqliteFileSelection>> {
    state
        .managed_databases
        .pick_sqlite_file(window.label(), request)
        .await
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
pub async fn load_database_operation_options<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: LoadDatabaseOperationOptionsRequest,
) -> AppResult<DatabaseOperationOptions> {
    state
        .managed_databases
        .load_operation_options(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_database_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: DatabaseOperationRequest,
) -> AppResult<DatabaseOperationPreview> {
    state
        .managed_databases
        .preview_operation(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn execute_database_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: ExecuteDatabaseOperationRequest,
) -> AppResult<DatabaseOperationResult> {
    state
        .managed_databases
        .execute_operation(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn load_database_table_schema<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: LoadDatabaseTableSchemaRequest,
) -> AppResult<DatabaseTableSchema> {
    state
        .managed_databases
        .load_table_schema(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_database_table_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: DatabaseTableOperationRequest,
) -> AppResult<DatabaseTableOperationPreview> {
    state
        .managed_databases
        .preview_table_operation(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn execute_database_table_operation<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: ExecuteDatabaseTableOperationRequest,
) -> AppResult<DatabaseTableOperationResult> {
    state
        .managed_databases
        .execute_table_operation(window.label(), request)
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
pub async fn start_database_script<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: StartDatabaseScriptRequest,
    on_event: tauri::ipc::Channel<DatabaseFileTaskFrame>,
) -> AppResult<Option<String>> {
    state
        .managed_databases
        .start_database_script(window.label(), request, move |frame| {
            on_event.send(frame).is_ok()
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn start_database_export<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: StartDatabaseExportRequest,
    on_event: tauri::ipc::Channel<DatabaseFileTaskFrame>,
) -> AppResult<Option<String>> {
    state
        .managed_databases
        .start_database_export(window.label(), request, move |frame| {
            on_event.send(frame).is_ok()
        })
        .await
}

#[tauri::command]
#[specta::specta]
pub fn detach_database_file_task<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    task_id: String,
    subscription_id: String,
) -> AppResult<()> {
    state
        .managed_databases
        .detach_file_progress(window.label(), &task_id, &subscription_id)
}

#[tauri::command]
#[specta::specta]
pub fn resume_database_file_task<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    task_id: String,
    subscription_id: String,
    on_event: tauri::ipc::Channel<DatabaseFileTaskFrame>,
) -> AppResult<Option<DatabaseFileTaskFrame>> {
    state.managed_databases.resume_file_progress(
        window.label(),
        &task_id,
        subscription_id,
        move |frame| on_event.send(frame).is_ok(),
    )
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_database_file_task<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    task_id: String,
) -> AppResult<()> {
    state
        .managed_databases
        .cancel_database_file_task(window.label(), &task_id)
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

#[tauri::command]
#[specta::specta]
pub async fn list_redis_keys<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: RedisKeyPageRequest,
) -> AppResult<RedisKeyPage> {
    state
        .managed_databases
        .list_redis_keys(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn execute_redis_command<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: RedisCommandRequest,
) -> AppResult<RedisCommandResult> {
    state
        .managed_databases
        .execute_redis_command(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_mongo_collections<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: MongoCollectionRequest,
) -> AppResult<Vec<MongoCollectionView>> {
    state
        .managed_databases
        .mongo_collections(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn mutate_mongo_collection<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: MongoCollectionMutationRequest,
) -> AppResult<()> {
    state
        .managed_databases
        .mutate_mongo_collection(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_mongo_documents<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: MongoDocumentPageRequest,
) -> AppResult<MongoDocumentPage> {
    state
        .managed_databases
        .mongo_find(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn aggregate_mongo_documents<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: MongoAggregateRequest,
) -> AppResult<MongoDocumentPage> {
    state
        .managed_databases
        .mongo_aggregate(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn mutate_mongo_document<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: MongoDocumentMutationRequest,
) -> AppResult<MongoDocumentMutationResult> {
    state
        .managed_databases
        .mutate_mongo_document(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_mongo_indexes<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: MongoIndexListRequest,
) -> AppResult<Vec<MongoIndexView>> {
    state
        .managed_databases
        .mongo_indexes(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn mutate_mongo_index<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: MongoIndexMutationRequest,
) -> AppResult<()> {
    state
        .managed_databases
        .mutate_mongo_index(window.label(), request)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn reveal_database_password<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<String> {
    state
        .managed_databases
        .reveal_password(window.label(), &id)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn probe_database_ssh<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    request: TestDatabaseConnectionRequest,
) -> AppResult<crate::modules::terminal_connections::ConnectionTestResult> {
    state
        .managed_databases
        .probe_ssh(window.label(), request)
        .await
}
