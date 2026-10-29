use crate::app::AppState;
use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;
use crate::modules::cloud_documents::sync_domain::*;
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
    state.cloud_documents.open_document(id).await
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

#[tauri::command]
#[specta::specta]
pub async fn import_cloud_document(
    state: State<'_, AppState>,
    request: ImportCloudDocumentRequest,
) -> AppResult<Option<CloudDocumentImport>> {
    state.cloud_documents.import_file(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn upload_cloud_documents(
    state: State<'_, AppState>,
    request: UploadCloudDocumentsRequest,
    on_progress: tauri::ipc::Channel<CloudUploadProgress>,
) -> AppResult<Option<CloudUploadReport>> {
    // The blocking producer has 16 metadata slots; disconnect releases the receiver
    // and stops production at the next item. At most 1,001 messages per upload.
    let (sender, mut receiver) = tokio::sync::mpsc::channel(16);
    let upload = state
        .cloud_documents
        .upload_documents(request, move |progress| {
            sender.blocking_send(progress).map_err(|_| {
                cloud_error(
                    "upload_disconnected",
                    "上传状态接收端已关闭，已完成项目保留",
                )
            })
        });
    let forward = async move {
        while let Some(progress) = receiver.recv().await {
            on_progress.send(progress).map_err(|_| {
                cloud_error(
                    "upload_disconnected",
                    "上传状态接收端已关闭，已完成项目保留",
                )
            })?;
        }
        Ok::<_, crate::error::AppErrorDto>(())
    };
    let (result, forwarded) = tokio::join!(upload, forward);
    forwarded?;
    result
}

#[tauri::command]
#[specta::specta]
pub async fn export_cloud_document(
    state: State<'_, AppState>,
    request: ExportCloudDocumentRequest,
) -> AppResult<bool> {
    state.cloud_documents.export_file(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_cloud_sync_settings(state: State<'_, AppState>) -> AppResult<CloudSyncSettings> {
    state.cloud_documents.sync_settings().await
}
#[tauri::command]
#[specta::specta]
pub async fn save_cloud_sync_settings(
    state: State<'_, AppState>,
    request: SaveCloudSyncSettingsRequest,
) -> AppResult<CloudSyncSettings> {
    state.cloud_documents.save_sync_settings(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn test_cloud_sync_connection(
    state: State<'_, AppState>,
    request: SaveCloudSyncSettingsRequest,
) -> AppResult<bool> {
    state.cloud_documents.test_sync_connection(request).await?;
    Ok(true)
}
#[tauri::command]
#[specta::specta]
pub async fn sync_cloud_documents(
    state: State<'_, AppState>,
    on_progress: tauri::ipc::Channel<CloudSyncProgress>,
) -> AppResult<CloudSyncReport> {
    state
        .cloud_documents
        .sync_documents_with_progress(Some(std::sync::Arc::new(move |progress| {
            on_progress
                .send(progress)
                .map_err(|_| cloud_error("sync_disconnected", "同步进度接收端已关闭"))
        })))
        .await
}
