use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::quick_drafts::domain::QuickDraftEncoding;

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_SNAPSHOT_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_ENTITIES: usize = 10_000;
pub const MAX_LIBRARY_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_DEPTH: usize = 32;
pub const PAGE_SIZE: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CloudDocumentKind {
    Folder,
    Text,
    Markdown,
    Board,
    Sheet,
    // Arbitrary file bytes; IPC/envelopes use base64, immutable payloads use raw bytes.
    Binary,
    // Retained only to deserialize and export existing library records.
    Document,
    Slides,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudLibrary {
    pub schema_version: u32,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudDocumentMeta {
    pub schema_version: u32,
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub kind: CloudDocumentKind,
    pub revision: String,
    pub base_revision: Option<String>,
    pub content_hash: String,
    pub content_bytes: u32,
    #[serde(default = "default_encoding")]
    pub encoding: QuickDraftEncoding,
    #[serde(default)]
    pub copied_from: Option<CloudCopySource>,
    #[serde(default)]
    pub last_operation: Option<String>,
    pub pinned: bool,
    #[serde(default)]
    pub folder_color: Option<CloudFolderColor>,
    pub deleted: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudDocument {
    pub meta: CloudDocumentMeta,
    pub content: String,
    /// A complete previous revision is readable while sync is still arriving.
    /// Such a document is read-only until the head is complete or resolved.
    pub waiting_for_sync: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudListRequest {
    #[serde(default)]
    pub all_documents: bool,
    #[serde(default)]
    pub kind: Option<CloudDocumentKind>,
    /// Some enables preorder tree pagination; None lists one folder/search.
    #[serde(default)]
    pub expanded_ids: Option<Vec<String>>,
    #[serde(default)]
    pub reveal_id: Option<String>,
    #[serde(default)]
    pub folders_only: bool,
    pub parent_id: Option<String>,
    pub search: String,
    pub deleted: bool,
    pub offset: u32,
    #[serde(default)]
    pub pinned_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudDocumentPage {
    pub activity: std::collections::BTreeMap<String, CloudDocumentActivity>,
    pub ancestors: std::collections::BTreeMap<String, Vec<String>>,
    pub offset: u32,
    pub entries: Vec<CloudDocumentMeta>,
    pub folders_with_children: Vec<String>,
    pub paths: std::collections::BTreeMap<String, String>,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudCopySource {
    pub id: String,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyCloudDocumentRequest {
    pub id: String,
    pub expected_revision: String,
    pub copy_id: String,
    pub parent_id: Option<String>,
}

/// Nearest ancestor rule wins. Rules include revisions to reject stale selections.
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudSelectionRule {
    pub id: String,
    pub expected_revision: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum CloudBatchAction {
    Copy,
    Move(Option<String>),
    Trash,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudBatchRequest {
    pub operation_id: String,
    pub rules: Vec<CloudSelectionRule>,
    pub action: CloudBatchAction,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudBatchItem {
    pub id: String,
    pub name: String,
    pub revision: String,
    pub ancestors: Vec<String>,
    pub result_id: Option<String>,
    pub error: Option<AppErrorDto>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudBatchReport {
    pub items: Vec<CloudBatchItem>,
}

fn default_encoding() -> QuickDraftEncoding {
    QuickDraftEncoding::Utf8
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudMigrationFailure {
    pub draft_id: String,
    pub name: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudMigrationReport {
    pub imported: u32,
    pub existing: u32,
    pub failures: Vec<CloudMigrationFailure>,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateCloudDocumentRequest {
    pub parent_id: Option<String>,
    pub name: String,
    pub kind: CloudDocumentKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportCloudDocumentRequest {
    pub parent_id: Option<String>,
    /// Explicit opt-in for inspecting a damaged native snapshot as plain text.
    pub as_text: bool,
    #[serde(default)]
    pub spreadsheet: Option<ImportedCloudSpreadsheet>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadCloudDocumentsRequest {
    pub parent_id: Option<String>,
    pub directory: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CloudUploadItem {
    pub index: u32,
    pub name: String,
    pub bytes: u64,
    pub document: Option<CloudDocumentMeta>,
    pub error: Option<AppErrorDto>,
}

#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CloudUploadProgress {
    pub total: u32,
    pub completed: u32,
    pub uploaded: u32,
    pub failed: u32,
    pub total_bytes: u64,
    pub uploaded_bytes: u64,
    pub item: Option<CloudUploadItem>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CloudUploadReport {
    pub progress: CloudUploadProgress,
    /// Bounded final snapshot makes IPC reply/channel delivery ordering irrelevant.
    pub items: Vec<CloudUploadItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportedCloudSpreadsheet {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum CloudDocumentImport {
    Document(Box<CloudDocument>),
    Spreadsheet { name: String, bytes: Vec<u8> },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum CloudSpreadsheetFormat {
    Xls,
    Xlsx,
    Csv,
}

impl CloudSpreadsheetFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Xls => ".xls",
            Self::Xlsx => ".xlsx",
            Self::Csv => ".csv",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudSpreadsheetExport {
    pub format: CloudSpreadsheetFormat,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportCloudDocumentRequest {
    pub id: String,
    pub expected_revision: String,
    #[serde(default)]
    pub converted: Option<CloudSpreadsheetExport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveCloudDocumentRequest {
    pub id: String,
    pub expected_revision: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangeCloudDocumentRequest {
    pub id: String,
    pub expected_revision: String,
    pub change: CloudDocumentChange,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum CloudDocumentChange {
    Rename(String),
    Move(Option<String>),
    Pin(bool),
    FolderColor(Option<CloudFolderColor>),
    Trash,
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CloudFolderColor {
    Amber,
    Blue,
    Cyan,
    Green,
    Purple,
    Rose,
}

pub fn cloud_error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(format!("cloud_document.{code}"), message)
}

pub fn validate_id(id: &str) -> AppResult<()> {
    if !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        return Err(cloud_error("invalid_id", "文档标识无效"));
    }
    Ok(())
}

pub fn validate_name(name: &str) -> AppResult<()> {
    let reserved = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > 160
        || name.ends_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        || matches!(reserved.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (reserved.len() == 4
            && (reserved.starts_with("COM") || reserved.starts_with("LPT"))
            && reserved.as_bytes()[3].is_ascii_digit())
    {
        return Err(cloud_error(
            "invalid_name",
            "名称为空、过长或包含 Windows 不支持的字符",
        ));
    }
    Ok(())
}

pub fn content_limit(kind: CloudDocumentKind) -> usize {
    match kind {
        CloudDocumentKind::Board
        | CloudDocumentKind::Sheet
        | CloudDocumentKind::Document
        | CloudDocumentKind::Slides
        | CloudDocumentKind::Binary => MAX_SNAPSHOT_BYTES,
        _ => MAX_TEXT_BYTES,
    }
}

pub fn initial_content(kind: CloudDocumentKind, id: &str, name: &str) -> AppResult<String> {
    match kind {
        CloudDocumentKind::Board => Ok(
            r#"{"type":"drawnix","version":1,"source":"web","elements":[],"viewport":{"zoom":1}}"#
                .to_owned(),
        ),
        CloudDocumentKind::Sheet => Ok(serde_json::json!({"id":id,"name":name,"sheetOrder":["sheet1"],"sheets":{"sheet1":{"id":"sheet1","name":"工作表1","rowCount":1000,"columnCount":26,"cellData":{}}},"styles":{}}).to_string()),
        CloudDocumentKind::Document | CloudDocumentKind::Slides => Err(cloud_error("unsupported_kind", "已移除 Word 和演示文稿支持")),
        CloudDocumentKind::Binary => Err(cloud_error("unsupported_kind", "通用文件请通过本地上传添加")),
        _ => Ok(String::new()),
    }
}

pub fn validate_document_content(
    kind: CloudDocumentKind,
    id: &str,
    content: &str,
) -> AppResult<()> {
    validate_content(kind, content)?;
    if matches!(
        kind,
        CloudDocumentKind::Sheet | CloudDocumentKind::Document | CloudDocumentKind::Slides
    ) {
        let value: serde_json::Value = serde_json::from_str(content)
            .map_err(|_| cloud_error("invalid_snapshot", "表格快照无效"))?;
        if value.get("id").and_then(serde_json::Value::as_str) != Some(id) {
            return Err(cloud_error("invalid_snapshot", "工作簿身份与文档不匹配"));
        }
    }
    Ok(())
}

pub fn copy_content(kind: CloudDocumentKind, id: &str, content: &str) -> AppResult<String> {
    if kind == CloudDocumentKind::Sheet {
        super::snapshots::rekey_workbook(content, id)
    } else if matches!(
        kind,
        CloudDocumentKind::Document | CloudDocumentKind::Slides
    ) {
        let mut value: serde_json::Value = serde_json::from_str(content)
            .map_err(|_| cloud_error("invalid_snapshot", "文档快照无效"))?;
        value["id"] = id.into();
        Ok(value.to_string())
    } else {
        Ok(content.to_owned())
    }
}

pub fn validate_content(kind: CloudDocumentKind, content: &str) -> AppResult<()> {
    if kind == CloudDocumentKind::Binary {
        return stored_content_bytes(kind, content).map(|_| ());
    }
    if content.len() > content_limit(kind) {
        return Err(cloud_error(
            "content_too_large",
            "内容超过文档大小限制（文本 2 MiB、画板/表格 10 MiB）",
        ));
    }
    if kind == CloudDocumentKind::Board {
        return super::snapshots::validate_board(content);
    }
    if kind == CloudDocumentKind::Sheet {
        return super::snapshots::validate_workbook(content);
    }
    if matches!(
        kind,
        CloudDocumentKind::Document | CloudDocumentKind::Slides
    ) {
        // No editor mounts these snapshots; keep existing records readable for backup.
        let value: serde_json::Value = serde_json::from_str(content)
            .map_err(|_| cloud_error("invalid_snapshot", "历史文档快照无效"))?;
        if !value.is_object() {
            return Err(cloud_error("invalid_snapshot", "历史文档快照必须为对象"));
        }
        return Ok(());
    }
    if content.contains('\0') || (kind == CloudDocumentKind::Folder && !content.is_empty()) {
        return Err(cloud_error("invalid_content", "内容不是有效的文本文档"));
    }
    Ok(())
}

/// Disk hashes and sizes always describe the immutable payload, not IPC base64.
pub fn stored_content_bytes(
    kind: CloudDocumentKind,
    content: &str,
) -> AppResult<std::borrow::Cow<'_, [u8]>> {
    if kind != CloudDocumentKind::Binary {
        return Ok(std::borrow::Cow::Borrowed(content.as_bytes()));
    }
    if content.len() > MAX_SNAPSHOT_BYTES.div_ceil(3) * 4 {
        return Err(cloud_error("content_too_large", "文件不能超过 10 MiB"));
    }
    let bytes = STANDARD
        .decode(content)
        .map_err(|_| cloud_error("invalid_content", "文件编码无效"))?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(cloud_error("content_too_large", "文件不能超过 10 MiB"));
    }
    Ok(std::borrow::Cow::Owned(bytes))
}

pub fn binary_content(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn transfer_content_bytes(document: &CloudDocument) -> AppResult<Vec<u8>> {
    if document.meta.kind == CloudDocumentKind::Binary {
        return stored_content_bytes(document.meta.kind, &document.content)
            .map(|bytes| bytes.into_owned());
    }
    Ok(crate::modules::quick_drafts::service::encode_text(
        &document.content,
        document.meta.encoding,
    ))
}

impl CloudDocumentMeta {
    pub fn validate(&self) -> AppResult<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(cloud_error(
                "unsupported_version",
                "文档格式版本不受支持，未修改原文件",
            ));
        }
        validate_id(&self.id)?;
        validate_id(&self.revision)?;
        if let Some(id) = &self.parent_id {
            validate_id(id)?;
        }
        if let Some(id) = &self.base_revision {
            validate_id(id)?;
        }
        if let Some(id) = &self.last_operation {
            validate_id(id)?;
        }
        validate_name(&self.name)?;
        if self.kind != CloudDocumentKind::Folder && self.folder_color.is_some() {
            return Err(cloud_error(
                "invalid_manifest",
                "只有文件夹可以设置图标颜色",
            ));
        }
        if let Some(source) = &self.copied_from {
            validate_id(&source.id)?;
            validate_id(&source.revision)?;
        }
        if self.content_bytes as usize > content_limit(self.kind)
            || self.content_hash.len() != 64
            || !self.content_hash.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(cloud_error("invalid_manifest", "文档修订清单无效"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_allow_arbitrary_or_no_extension_but_not_windows_paths() {
        for name in ["README", "file.unknown", "中文文档", ".env", "script.rs"] {
            assert!(validate_name(name).is_ok());
        }
        for name in [
            "",
            "..",
            "a/b",
            "C:\\a",
            "foo:stream",
            "CON.txt",
            "NUL",
            "file.",
            "file ",
        ] {
            assert!(validate_name(name).is_err(), "{name}");
        }
    }
    #[test]
    fn canonical_ids_and_byte_limits_are_enforced() {
        assert!(validate_id("../../outside").is_err());
        assert!(validate_id(&uuid::Uuid::new_v4().to_string()).is_ok());
        assert!(
            validate_content(
                CloudDocumentKind::Text,
                &"中".repeat(MAX_TEXT_BYTES / 3 + 1)
            )
            .is_err()
        );
        assert!(validate_content(CloudDocumentKind::Text, "binary\0").is_err());
    }
}

/// Local activity never enters the synchronized document revision.
#[derive(Debug, Default, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudDocumentActivity {
    pub last_accessed_at: Option<String>,
    pub synced_revision: Option<String>,
}
