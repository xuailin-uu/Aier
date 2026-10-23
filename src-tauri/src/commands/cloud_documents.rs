use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn get_cloud_library(state: State<'_, AppState>) -> AppResult<CloudLibrary> {
    state.cloud_documents.library().await
}
#[tauri::command]
#[specta::specta]
pub async fn choose_cloud_library(state: State<'_, AppState>) -> AppResult<Option<CloudLibrary>> {
    state.cloud_documents.choose_library().await
}
#[tauri::command]
#[specta::specta]
pub async fn list_cloud_documents(
    state: State<'_, AppState>,
    request: CloudListRequest,
) -> AppResult<CloudDocumentPage> {
    state.cloud_documents.list(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn read_cloud_document(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<CloudDocument> {
    state.cloud_documents.read(id).await
}
#[tauri::command]
#[specta::specta]
pub async fn create_cloud_document(
    state: State<'_, AppState>,
    request: CreateCloudDocumentRequest,
) -> AppResult<CloudDocument> {
    state.cloud_documents.create(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn save_cloud_document(
    state: State<'_, AppState>,
    request: SaveCloudDocumentRequest,
) -> AppResult<CloudDocument> {
    state.cloud_documents.save(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn change_cloud_document(
    state: State<'_, AppState>,
    request: ChangeCloudDocumentRequest,
) -> AppResult<CloudDocument> {
    state.cloud_documents.change(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn migrate_cloud_drafts(
    state: State<'_, AppState>,
    offset: u32,
) -> AppResult<CloudMigrationReport> {
    state
        .cloud_documents
        .migrate(
            crate::infrastructure::quick_draft_repository::QuickDraftRepository::from_persistence(
                &state.persistence,
            ),
            offset,
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn copy_cloud_document(
    state: State<'_, AppState>,
    request: CopyCloudDocumentRequest,
) -> AppResult<CloudDocument> {
    state.cloud_documents.copy_document(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn batch_cloud_documents(
    state: State<'_, AppState>,
    request: CloudBatchRequest,
) -> AppResult<CloudBatchReport> {
    state.cloud_documents.batch(request).await
}
