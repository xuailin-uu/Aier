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
    Uploaded,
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
    #[serde(default = "process_by_default")]
    #[specta(optional)]
    pub process_after_upload: bool,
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

// Existing clients enqueue on upload when they omit the option.
fn process_by_default() -> bool {
    true
}

pub struct ValidatedDocumentUpload {
    pub process_after_upload: bool,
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

pub const KNOWLEDGE_CODE_EXTENSIONS: &[&str] = &[
    "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "py", "pyw", "rs", "go", "java", "kt",
    "kts", "scala", "c", "h", "cc", "cpp", "cxx", "hh", "hpp", "hxx", "cs", "swift", "m", "mm",
    "rb", "php", "lua", "pl", "r", "dart", "sh", "bash", "zsh", "fish", "ps1", "bat", "cmd", "sql",
    "css", "scss", "sass", "less", "vue", "svelte", "groovy", "gradle", "ex", "exs", "erl", "hrl",
    "hs", "clj", "fs", "fsx", "vb", "zig", "sol", "asm", "proto", "graphql",
];

pub fn file_type(path: &str) -> AppResult<String> {
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "webp" => Ok("image".into()),
        ext if KNOWLEDGE_CODE_EXTENSIONS.contains(&ext) => Ok("code".into()),
        "docx" | "doc" | "pptx" | "xlsx" | "xls" | "csv" | "pdf" | "html" | "htm" | "txt"
        | "md" | "json" | "jsonl" | "xml" => Ok(extension),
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
    if !super::settings::supports_parser(&kind, request.engine) {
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
        process_after_upload: request.process_after_upload,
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
            process_after_upload: true,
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
    fn default_parsers_match_upload_types_and_reject_unsupported_overrides() {
        use super::super::settings::KnowledgeSettings;
        let rules = KnowledgeSettings::default().parsing.rules;
        for (extension, expected_type) in [
            ("DOCX", "docx"),
            ("doc", "doc"),
            ("pptx", "pptx"),
            ("XLSX", "xlsx"),
            ("xls", "xls"),
            ("csv", "csv"),
            ("png", "image"),
            ("JPG", "image"),
            ("jpeg", "image"),
            ("webp", "image"),
            ("py", "code"),
            ("rs", "code"),
            ("TSX", "code"),
            ("c", "code"),
            ("java", "code"),
            ("html", "html"),
            ("htm", "htm"),
            ("json", "json"),
            ("JSONL", "jsonl"),
            ("xml", "xml"),
            ("md", "md"),
            ("txt", "txt"),
            ("PDF", "pdf"),
        ] {
            let path = format!("docs/file.{extension}");
            assert_eq!(file_type(&path).unwrap(), expected_type);
            let engine = rules
                .iter()
                .find(|rule| rule.file_type == expected_type)
                .unwrap()
                .engine;
            let mut request = upload(&path);
            request.engine = engine;
            assert!(validate_upload(request.clone()).is_ok(), "{path}");
            if matches!(expected_type, "image" | "pdf") {
                assert_eq!(engine, ParserEngineKind::MinerU);
                request.engine = ParserEngineKind::MarkItDown;
            } else {
                assert_eq!(engine, ParserEngineKind::MarkItDown);
                request.engine = ParserEngineKind::MinerU;
            }
            assert_eq!(
                validate_upload(request).is_ok(),
                expected_type == "pdf",
                "{path}"
            );
        }
        for special in ["scannedPdf", "complexPdf"] {
            assert_eq!(
                rules
                    .iter()
                    .find(|rule| rule.file_type == special)
                    .unwrap()
                    .engine,
                ParserEngineKind::MinerU
            );
        }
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

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListKnowledgeDocumentTracesRequest {
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentTraceSummary {
    pub id: String,
    pub knowledge_base_id: String,
    pub knowledge_base_name: String,
    pub document_id: String,
    pub document_name: String,
    pub attempt: u32,
    pub status: KnowledgeDocumentStatus,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeDocumentTracePage {
    pub total: u32,
    pub items: Vec<KnowledgeDocumentTraceSummary>,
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
