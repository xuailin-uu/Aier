//! Typed document contract. File bytes cross IPC only after upload confirmation.
use super::domain::validate_id;
use crate::error::{AppErrorDto, AppResult};
use crate::modules::parser_engines::domain::ParserEngineKind;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use specta::Type;

pub const MAX_DOCUMENT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_UPLOAD_FILES: usize = 256;
pub const MAX_KNOWLEDGE_DOCUMENTS: i64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeDocumentStatus {
    Waiting,
    Processing,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocument {
    pub id: String,
    pub knowledge_base_id: String,
    pub name: String,
    pub relative_path: String,
    pub file_type: String,
    pub tags: Vec<String>,
    pub size: u32,
    pub status: KnowledgeDocumentStatus,
    pub stage: String,
    pub engine: ParserEngineKind,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub chunk_count: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadKnowledgeDocumentRequest {
    /// Only an explicit update may replace a completed document.
    #[serde(default)]
    #[specta(optional)]
    pub expected_revision: Option<String>,
    pub knowledge_base_id: String,
    pub document_id: String,
    pub relative_path: String,
    pub tags: Vec<String>,
    pub engine: ParserEngineKind,
    pub content_base64: String,
}

pub struct ValidatedDocumentUpload {
    pub knowledge_base_id: String,
    pub document_id: String,
    pub relative_path: String,
    pub tags: Vec<String>,
    pub engine: ParserEngineKind,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeDocumentRequest {
    pub knowledge_base_id: String,
    pub document_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeDocumentTagsRequest {
    pub knowledge_base_id: String,
    pub document_ids: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentPreview {
    pub content: String,
    pub truncated: bool,
    pub format: String,
}

pub fn document_error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(format!("knowledge.document.{code}"), message)
}

pub fn revision_conflict() -> AppErrorDto {
    document_error(
        "revision_conflict",
        "文档已变化或尚未完成，请刷新后再确认更新",
    )
}

pub fn validate_tags(tags: Vec<String>) -> AppResult<Vec<String>> {
    if tags.len() > 32 {
        return Err(document_error("invalid_tags", "每份文档最多 32 个标签"));
    }
    let mut result = Vec::new();
    for tag in tags {
        let tag = tag.trim().to_owned();
        if tag.is_empty() || tag.chars().count() > 40 || tag.chars().any(char::is_control) {
            return Err(document_error(
                "invalid_tags",
                "标签需为 1–40 个字符，且不含控制字符",
            ));
        }
        if !result.contains(&tag) {
            result.push(tag);
        }
    }
    Ok(result)
}

pub fn file_type(path: &str) -> AppResult<String> {
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match extension.as_str() {
        "docx" | "pptx" | "pdf" | "html" | "htm" | "txt" | "md" | "csv" | "json" | "xml" => {
            Ok(extension)
        }
        "png" | "jpg" | "jpeg" | "webp" => Ok("image".into()),
        _ => Err(document_error("unsupported_type", "不支持此文件类型")),
    }
}

pub fn validate_upload(
    mut request: UploadKnowledgeDocumentRequest,
) -> AppResult<ValidatedDocumentUpload> {
    request.knowledge_base_id = validate_id(request.knowledge_base_id)?;
    request.document_id = validate_id(request.document_id)?;
    let path = &request.relative_path;
    if path.len() > 1024
        || path.starts_with('/')
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|part| part.is_empty() || matches!(part, "." | "..") || part.ends_with(['.', ' ']))
    {
        return Err(document_error("invalid_path", "文档相对路径无效"));
    }
    let kind = file_type(path)?;
    if (kind == "image" && request.engine != ParserEngineKind::MinerU)
        || (kind != "image" && kind != "pdf" && request.engine != ParserEngineKind::MarkItDown)
    {
        return Err(document_error(
            "invalid_parser",
            "所选解析引擎不支持该文件类型",
        ));
    }
    if request.content_base64.is_empty()
        || request.content_base64.len() > MAX_DOCUMENT_BYTES.div_ceil(3) * 4
    {
        return Err(document_error("invalid_size", "文件需非空且不超过 32 MiB"));
    }
    let bytes = STANDARD
        .decode(&request.content_base64)
        .map_err(|_| document_error("invalid_encoding", "文档传输编码无效"))?;
    if bytes.is_empty() || bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(document_error("invalid_size", "文件需非空且不超过 32 MiB"));
    }
    request.tags = validate_tags(request.tags)?;
    Ok(ValidatedDocumentUpload {
        knowledge_base_id: request.knowledge_base_id,
        document_id: request.document_id,
        relative_path: request.relative_path,
        tags: request.tags,
        engine: request.engine,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn upload(path: &str) -> UploadKnowledgeDocumentRequest {
        UploadKnowledgeDocumentRequest {
            expected_revision: None,
            knowledge_base_id: uuid::Uuid::new_v4().to_string(),
            document_id: uuid::Uuid::new_v4().to_string(),
            relative_path: path.into(),
            tags: vec!["规范".into()],
            engine: ParserEngineKind::MarkItDown,
            content_base64: "QQ==".into(),
        }
    }
    #[test]
    fn rejects_escaping_and_ambiguous_paths() {
        for path in [
            "../secret.txt",
            "/a.txt",
            "C:/a.txt",
            "a\\b.txt",
            "a//b.txt",
            "a/./b.txt",
            "a. /b.txt",
        ] {
            assert!(validate_upload(upload(path)).is_err(), "{path}");
        }
        assert!(validate_upload(upload("我的目录/子目录/规范.md")).is_ok());
    }
    #[test]
    fn rejects_empty_unsupported_and_invalid_tags() {
        let mut value = upload("a.txt");
        value.content_base64.clear();
        assert!(validate_upload(value).is_err());
        assert!(validate_upload(upload("a.exe")).is_err());
        assert!(validate_tags(vec!["\n".into()]).is_err());
        assert_eq!(
            validate_tags(vec![" a ".into(), "a".into()]).unwrap(),
            vec!["a"]
        );
    }
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveKnowledgeDocumentRequest {
    pub knowledge_base_id: String,
    pub document_id: String,
    pub target_knowledge_base_id: String,
    pub folder: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeTraceStage {
    Queue,
    Prepare,
    Parsing,
    Chunking,
    Storage,
    Embedding,
    Write,
    Finalize,
    Cleanup,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeTraceStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
    Skipped,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeTraceDetail {
    pub label: String,
    pub value: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeTraceSpan {
    pub stage: KnowledgeTraceStage,
    pub status: KnowledgeTraceStatus,
    pub start_ms: u32,
    pub end_ms: u32,
    pub duration_ms: u32,
    pub runs: u32,
    pub details: Vec<KnowledgeTraceDetail>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub request_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeDocumentTrace {
    pub schema_version: u32,
    pub id: String,
    pub document_id: String,
    pub attempt: u32,
    pub status: KnowledgeDocumentStatus,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: u32,
    pub spans: Vec<KnowledgeTraceSpan>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub request_id: Option<String>,
}

pub fn validate_document_folder(folder: &str) -> AppResult<()> {
    if folder.is_empty() {
        return Ok(());
    }
    if folder.len() > 800
        || folder.starts_with('/')
        || folder.contains(['\\', ':'])
        || folder.chars().any(char::is_control)
        || folder
            .split('/')
            .any(|part| part.is_empty() || matches!(part, "." | "..") || part.ends_with(['.', ' ']))
    {
        return Err(document_error(
            "invalid_path",
            "目标目录需为知识库内的相对路径",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeDocumentsRequest {
    pub knowledge_base_id: String,
    pub document_ids: Vec<String>,
}
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveKnowledgeDocumentsRequest {
    pub knowledge_base_id: String,
    pub document_ids: Vec<String>,
    pub folder: String,
}
pub fn validate_document_ids(ids: Vec<String>) -> AppResult<Vec<String>> {
    if ids.is_empty() || ids.len() > 256 {
        return Err(document_error("invalid_selection", "请选择 1–256 份文档"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::with_capacity(ids.len());
    for id in ids {
        let id = super::domain::validate_id(id)?;
        if !seen.insert(id.clone()) {
            return Err(document_error("invalid_selection", "选择中包含重复文档"));
        }
        result.push(id);
    }
    Ok(result)
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    #[test]
    fn selection_rejects_duplicates_empty_oversized_and_invalid_ids() {
        let id = uuid::Uuid::new_v4().to_string();
        assert!(validate_document_ids(vec![id.clone()]).is_ok());
        assert!(validate_document_ids(vec![]).is_err());
        assert!(validate_document_ids(vec![id.clone(), id.clone()]).is_err());
        assert!(validate_document_ids(vec![id; 257]).is_err());
        assert!(validate_document_ids(vec!["../invalid".into()]).is_err());
    }
}

/// Global processing tasks submitted during this application session, across all knowledge bases.
/// Historical document rows and archive downloads are excluded.
#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentQueueProgress {
    pub total: u32,
    pub waiting: u32,
    pub processing: u32,
    pub completed: u32,
    pub failed: u32,
    pub cancelled: u32,
}
impl KnowledgeDocumentQueueProgress {
    pub fn enqueue(&mut self) {
        self.total = self.total.saturating_add(1);
        self.waiting = self.waiting.saturating_add(1);
    }
    pub fn start(&mut self) {
        self.waiting = self.waiting.saturating_sub(1);
        self.processing = self.processing.saturating_add(1);
    }
    pub fn finish(&mut self, started: bool, status: KnowledgeDocumentStatus) {
        if started {
            self.processing = self.processing.saturating_sub(1);
        } else {
            self.waiting = self.waiting.saturating_sub(1);
        }
        match status {
            KnowledgeDocumentStatus::Completed => self.completed = self.completed.saturating_add(1),
            KnowledgeDocumentStatus::Failed => self.failed = self.failed.saturating_add(1),
            _ => self.cancelled = self.cancelled.saturating_add(1),
        }
    }
}

#[cfg(test)]
mod queue_progress_tests {
    use super::*;
    #[test]
    fn counts_attempts_and_retains_completion_after_the_queue_becomes_idle() {
        let mut progress = KnowledgeDocumentQueueProgress::default();
        progress.enqueue();
        progress.enqueue();
        progress.start();
        progress.start();
        progress.finish(true, KnowledgeDocumentStatus::Completed);
        progress.finish(true, KnowledgeDocumentStatus::Failed);
        assert_eq!(progress.total, 2);
        assert_eq!(progress.completed, 1);
        assert_eq!(progress.failed, 1);
        assert_eq!(progress.waiting + progress.processing, 0);
        progress.enqueue();
        progress.finish(false, KnowledgeDocumentStatus::Cancelled);
        assert_eq!(progress.total, 3);
        assert_eq!(progress.completed, 1);
        assert_eq!(progress.cancelled, 1);
        assert_eq!(progress.waiting + progress.processing, 0);
    }
}
