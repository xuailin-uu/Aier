use tauri::State;

use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::vector_databases::domain::{
    RevealedVectorDatabaseSecret, SaveVectorDatabaseConfigRequest,
    TestVectorDatabaseConnectionRequest, VectorDatabaseConfig, VectorDatabaseEngineRequest,
    VectorDatabaseSettings, VectorDatabaseTestResult,
};

#[tauri::command]
#[specta::specta]
pub async fn get_vector_database_settings(
    state: State<'_, AppState>,
) -> AppResult<VectorDatabaseSettings> {
    state.vector_databases.get_settings().await
}

#[tauri::command]
#[specta::specta]
pub async fn save_vector_database_config(
    state: State<'_, AppState>,
    request: SaveVectorDatabaseConfigRequest,
) -> AppResult<VectorDatabaseConfig> {
    state.vector_databases.save_config(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn test_vector_database_connection(
    state: State<'_, AppState>,
    request: TestVectorDatabaseConnectionRequest,
) -> AppResult<VectorDatabaseTestResult> {
    state.vector_databases.test_connection(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn reveal_vector_database_secret(
    state: State<'_, AppState>,
    request: VectorDatabaseEngineRequest,
) -> AppResult<RevealedVectorDatabaseSecret> {
    state.vector_databases.reveal_secret(request.engine).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_default_vector_database_engine(
    state: State<'_, AppState>,
    request: VectorDatabaseEngineRequest,
) -> AppResult<VectorDatabaseSettings> {
    state.vector_databases.set_default(request.engine).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_vector_database_config(
    state: State<'_, AppState>,
    request: VectorDatabaseEngineRequest,
) -> AppResult<VectorDatabaseSettings> {
    state.vector_databases.delete_config(request.engine).await
}
