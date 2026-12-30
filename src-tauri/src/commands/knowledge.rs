use tauri::State;

use crate::app::AppState;
use crate::contracts::EmptyResponse;
use crate::error::AppResult;
use crate::modules::knowledge::domain::{
    KnowledgeBase, KnowledgeBaseIdRequest, RenameKnowledgeBaseRequest, SaveKnowledgeBaseRequest,
    SetKnowledgeBaseFavoriteRequest,
};
use crate::modules::knowledge::settings::{KnowledgeSettings, SaveKnowledgeSettingsRequest};

#[tauri::command]
#[specta::specta]
pub async fn get_knowledge_base_settings(
    state: State<'_, AppState>,
    request: KnowledgeBaseIdRequest,
) -> AppResult<KnowledgeSettings> {
    state.knowledge.get_settings(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn save_knowledge_base_settings(
    state: State<'_, AppState>,
    request: SaveKnowledgeSettingsRequest,
) -> AppResult<KnowledgeSettings> {
    state.knowledge.save_settings(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn list_knowledge_bases(state: State<'_, AppState>) -> AppResult<Vec<KnowledgeBase>> {
    state.knowledge.list().await
}

#[tauri::command]
#[specta::specta]
pub async fn create_knowledge_base(
    state: State<'_, AppState>,
    request: SaveKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.create(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_knowledge_base(
    state: State<'_, AppState>,
    request: SaveKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.update(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn rename_knowledge_base(
    state: State<'_, AppState>,
    request: RenameKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.rename(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_knowledge_base_favorite(
    state: State<'_, AppState>,
    request: SetKnowledgeBaseFavoriteRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.set_favorite(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn read_knowledge_cover(
    state: State<'_, AppState>,
    request: KnowledgeBaseIdRequest,
) -> AppResult<Option<String>> {
    state.knowledge.read_cover(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_knowledge_base(
    state: State<'_, AppState>,
    request: KnowledgeBaseIdRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge_documents.delete_base(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn duplicate_knowledge_base(
    state: State<'_, AppState>,
    request: crate::modules::knowledge::domain::DuplicateKnowledgeBaseRequest,
) -> AppResult<KnowledgeBase> {
    state.knowledge.duplicate(request).await
}

use crate::modules::knowledge::documents::{
    KnowledgeDocument, KnowledgeDocumentPreview, KnowledgeDocumentRequest,
    KnowledgeDocumentTagsRequest, KnowledgeDocumentTracePage, ListKnowledgeDocumentTracesRequest,
    UploadKnowledgeDocumentRequest,
};

#[tauri::command]
#[specta::specta]
pub async fn list_knowledge_documents(
    state: State<'_, AppState>,
    request: KnowledgeBaseIdRequest,
) -> AppResult<Vec<KnowledgeDocument>> {
    state.knowledge_documents.list(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn upload_knowledge_document(
    state: State<'_, AppState>,
    request: UploadKnowledgeDocumentRequest,
) -> AppResult<KnowledgeDocument> {
    state.knowledge_documents.upload(request).await
}
#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadKnowledgeEvidenceRequest {
    knowledge_base_id: String,
    document_id: String,
    version: String,
    #[serde(default)]
    #[specta(optional)]
    start_offset: Option<u32>,
    #[serde(default)]
    #[specta(optional)]
    end_offset: Option<u32>,
}

#[tauri::command]
#[specta::specta]
pub async fn read_knowledge_evidence(
    state: State<'_, AppState>,
    request: ReadKnowledgeEvidenceRequest,
) -> AppResult<KnowledgeDocumentPreview> {
    state.knowledge_documents.read_evidence_at(
        &request.knowledge_base_id, &request.document_id, &request.version,
        request.start_offset, request.end_offset,
    ).await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_knowledge_document(
    state: State<'_, AppState>,
    request: KnowledgeDocumentRequest,
) -> AppResult<KnowledgeDocumentPreview> {
    state.knowledge_documents.preview(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn delete_knowledge_document(
    state: State<'_, AppState>,
    request: KnowledgeDocumentRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge_documents.delete(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn cancel_knowledge_document(
    state: State<'_, AppState>,
    request: KnowledgeDocumentRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge_documents.cancel(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn retry_knowledge_document(
    state: State<'_, AppState>,
    request: KnowledgeDocumentRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge_documents.retry(request).await
}
#[tauri::command]
#[specta::specta]
pub async fn set_knowledge_document_tags(
    state: State<'_, AppState>,
    request: KnowledgeDocumentTagsRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge_documents.set_tags(request).await
}

#[cfg(test)]
mod permission_tests {
    #[test]
    fn document_commands_are_granted_to_the_main_window() {
        let permissions = include_str!("../../permissions/default.toml");
        let capability = include_str!("../../capabilities/main-window.json");
        assert!(capability.contains("\"default\""));
        for command in [
            "get-knowledge-document-traces",
            "list-knowledge-document-traces",
            "move-knowledge-document",
            "download-knowledge-document",
            "move-knowledge-documents",
            "download-knowledge-documents",
            "get-knowledge-document-queue-progress",
            "list-knowledge-documents",
            "upload-knowledge-document",
            "preview-knowledge-document",
            "read-knowledge-evidence",
            "delete-knowledge-document",
            "cancel-knowledge-document",
            "retry-knowledge-document",
            "set-knowledge-document-tags",
        ] {
            assert!(
                permissions.contains(&format!("\"allow-{command}\"")),
                "main window cannot invoke {command}"
            );
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn list_knowledge_document_traces(
    state: State<'_, AppState>,
    request: ListKnowledgeDocumentTracesRequest,
) -> AppResult<KnowledgeDocumentTracePage> {
    state.knowledge_documents.list_traces(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_knowledge_document_traces(
    state: State<'_, AppState>,
    request: KnowledgeDocumentRequest,
) -> AppResult<Vec<crate::modules::knowledge::documents::KnowledgeDocumentTrace>> {
    state.knowledge_documents.traces(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn move_knowledge_document(
    state: State<'_, AppState>,
    request: crate::modules::knowledge::documents::MoveKnowledgeDocumentRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge_documents.move_document(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn download_knowledge_document(
    state: State<'_, AppState>,
    request: KnowledgeDocumentRequest,
) -> AppResult<bool> {
    state.knowledge_documents.download(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn move_knowledge_documents(
    state: State<'_, AppState>,
    request: crate::modules::knowledge::documents::MoveKnowledgeDocumentsRequest,
) -> AppResult<EmptyResponse> {
    state.knowledge_documents.move_many(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn download_knowledge_documents(
    state: State<'_, AppState>,
    request: crate::modules::knowledge::documents::KnowledgeDocumentsRequest,
) -> AppResult<bool> {
    state.knowledge_documents.download_many(request).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_knowledge_document_queue_progress(
    state: State<'_, AppState>,
) -> AppResult<crate::modules::knowledge::documents::KnowledgeDocumentQueueProgress> {
    state.knowledge_documents.queue_progress().await
}
