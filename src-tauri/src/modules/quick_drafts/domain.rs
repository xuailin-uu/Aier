use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_DRAFT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TOTAL_DRAFT_BYTES: i64 = 32 * 1024 * 1024;
const MAX_DRAFT_NAME_CHARS: usize = 160;
const MAX_ENTITY_ID_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum QuickDraftEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl QuickDraftEncoding {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Utf8 => "utf8",
            Self::Utf8Bom => "utf8Bom",
            Self::Utf16Le => "utf16Le",
            Self::Utf16Be => "utf16Be",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "utf8" => Some(Self::Utf8),
            "utf8Bom" => Some(Self::Utf8Bom),
            "utf16Le" => Some(Self::Utf16Le),
            "utf16Be" => Some(Self::Utf16Be),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum QuickDraftFileState {
    Unbound,
    Dirty,
    Saved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum QuickDraftLineEnding {
    None,
    Lf,
    CrLf,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct QuickDraft {
    pub id: String,
    pub name: String,
    pub content: String,
    pub file_path: Option<String>,
    pub encoding: QuickDraftEncoding,
    pub file_state: QuickDraftFileState,
    pub line_ending: QuickDraftLineEnding,
    pub created_at: String,
    pub updated_at: String,
    pub saved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuickDraftIdRequest {
    pub draft_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateQuickDraftRequest {
    pub draft_id: String,
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveQuickDraftFileRequest {
    pub draft_id: String,
    #[serde(default)]
    pub save_as: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedQuickDraftInput {
    pub id: String,
    pub name: String,
    pub content: String,
}

pub fn validate_quick_draft_input(
    draft_id: String,
    name: String,
    content: String,
) -> AppResult<ValidatedQuickDraftInput> {
    let id = validate_quick_draft_id(draft_id)?;
    let name = normalize_draft_name(name)?;
    if content.len() > MAX_DRAFT_BYTES {
        return Err(
            AppErrorDto::new("quick_draft.content_too_large", "单个草稿不能超过 2 MiB")
                .with_field("content"),
        );
    }
    Ok(ValidatedQuickDraftInput { id, name, content })
}

pub fn validate_quick_draft_id(value: String) -> AppResult<String> {
    if value.is_empty() || value.chars().count() > MAX_ENTITY_ID_CHARS {
        return Err(
            AppErrorDto::new("quick_draft.invalid_id", "草稿标识无效").with_field("draftId")
        );
    }
    Ok(value)
}

pub fn normalize_draft_name(value: String) -> AppResult<String> {
    let value = value.trim().to_owned();
    if value.is_empty() {
        return Err(
            AppErrorDto::new("quick_draft.name_required", "请输入文件名").with_field("name"),
        );
    }
    if value.chars().count() > MAX_DRAFT_NAME_CHARS {
        return Err(
            AppErrorDto::new("quick_draft.name_too_long", "文件名不能超过 160 个字符")
                .with_field("name"),
        );
    }
    if value
        .chars()
        .any(|character| character == '\0' || character == '/' || character == '\\')
    {
        return Err(AppErrorDto::new(
            "quick_draft.invalid_name",
            "文件名不能包含路径分隔符或空字符",
        )
        .with_field("name"));
    }
    Ok(value)
}

pub fn detect_line_ending(content: &str) -> QuickDraftLineEnding {
    let crlf = content.matches("\r\n").count();
    let lf = content
        .as_bytes()
        .windows(1)
        .enumerate()
        .filter(|(index, byte)| {
            byte[0] == b'\n' && (*index == 0 || content.as_bytes()[index - 1] != b'\r')
        })
        .count();
    match (crlf, lf) {
        (0, 0) => QuickDraftLineEnding::None,
        (0, _) => QuickDraftLineEnding::Lf,
        (_, 0) => QuickDraftLineEnding::CrLf,
        _ => QuickDraftLineEnding::Mixed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_are_classified() {
        assert_eq!(
            detect_line_ending("one\r\ntwo\r\n"),
            QuickDraftLineEnding::CrLf
        );
        assert_eq!(detect_line_ending("one\ntwo\n"), QuickDraftLineEnding::Lf);
        assert_eq!(
            detect_line_ending("one\r\ntwo\n"),
            QuickDraftLineEnding::Mixed
        );
        assert_eq!(detect_line_ending("one"), QuickDraftLineEnding::None);
    }

    #[test]
    fn draft_name_rejects_paths() {
        let error = normalize_draft_name("folder/file.txt".to_owned()).expect_err("path rejected");
        assert_eq!(error.code, "quick_draft.invalid_name");
    }
}
