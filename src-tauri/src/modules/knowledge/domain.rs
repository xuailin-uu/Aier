use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

// Metadata stays bounded; cover payloads are loaded only for the visible page.
pub const MAX_KNOWLEDGE_BASES: i64 = 256;
pub const MAX_NAME_CHARS: usize = 120;
pub const MAX_DESCRIPTION_CHARS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeCoverKind {
    None,
    Remote,
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeBase {
    pub id: String,
    pub name: String,
    pub description: String,
    pub favorite: bool,
    pub cover_kind: KnowledgeCoverKind,
    pub cover_url: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeBaseIdRequest {
    pub knowledge_base_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveKnowledgeBaseRequest {
    /// Client-created UUID makes retrying a create request idempotent.
    pub knowledge_base_id: String,
    pub name: String,
    pub description: String,
    /// None preserves an existing cover; an empty string removes it.
    pub cover: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenameKnowledgeBaseRequest {
    pub knowledge_base_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetKnowledgeBaseFavoriteRequest {
    pub knowledge_base_id: String,
    pub favorite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DuplicateKnowledgeBaseRequest {
    pub knowledge_base_id: String,
    /// A distinct client UUID keeps retries idempotent.
    pub copy_id: String,
}

pub struct ValidatedKnowledgeInput {
    pub id: String,
    pub name: String,
    pub description: String,
    pub cover: Option<ValidatedCover>,
}

pub struct ValidatedCover {
    pub kind: &'static str,
    pub value: String,
}

pub fn validate_id(id: String) -> AppResult<String> {
    uuid::Uuid::parse_str(&id)
        .map(|value| value.to_string())
        .map_err(|_| invalid("invalid_id", "知识库标识无效", "knowledgeBaseId"))
}

pub fn validate_name(name: String) -> AppResult<String> {
    let name = name.trim().to_owned();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(invalid(
            "invalid_name",
            "知识库名称需为 1–120 个字符，且不能包含控制字符",
            "name",
        ));
    }
    Ok(name)
}

pub fn validate_input(request: SaveKnowledgeBaseRequest) -> AppResult<ValidatedKnowledgeInput> {
    let description = request.description.trim().to_owned();
    if description.chars().count() > MAX_DESCRIPTION_CHARS || description.contains('\0') {
        return Err(invalid(
            "invalid_description",
            "知识库描述不能超过 2000 个字符或包含空字符",
            "description",
        ));
    }
    Ok(ValidatedKnowledgeInput {
        id: validate_id(request.knowledge_base_id)?,
        name: validate_name(request.name)?,
        description,
        cover: request.cover.map(validate_cover).transpose()?,
    })
}

fn validate_cover(value: String) -> AppResult<ValidatedCover> {
    let value = value.trim().to_owned();
    let error = || {
        invalid(
            "invalid_cover",
            "请选择 PNG/JPEG/WebP 图片，或填写有效 HTTPS 图片链接",
            "cover",
        )
    };
    if value.is_empty() {
        return Ok(ValidatedCover {
            kind: "none",
            value,
        });
    }
    if value.starts_with("data:") {
        // Reject active formats (SVG/HTML); the user explicitly allows large covers.
        let (header, encoded) = value.split_once(',').ok_or_else(error)?;
        // Validate base64 with a fixed buffer instead of allocating a second full image.
        let mut buffer = [0_u8; 6144];
        let mut bytes = Vec::with_capacity(12);
        for (index, chunk) in encoded.as_bytes().chunks(8192).enumerate() {
            if (index + 1) * 8192 < encoded.len() && chunk.contains(&b'=') {
                return Err(error());
            }
            let count = STANDARD
                .decode_slice(chunk, &mut buffer)
                .map_err(|_| error())?;
            if index == 0 {
                bytes.extend_from_slice(&buffer[..count.min(12)]);
            }
        }
        let valid = match header {
            "data:image/png;base64" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "data:image/jpeg;base64" => bytes.starts_with(b"\xff\xd8\xff"),
            "data:image/webp;base64" => {
                bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
            }
            _ => false,
        };
        if !valid {
            return Err(error());
        }
        return Ok(ValidatedCover {
            kind: "local",
            value,
        });
    }
    if value.len() > 2048 || value.chars().any(char::is_control) {
        return Err(error());
    }
    let url = reqwest::Url::parse(&value).map_err(|_| error())?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(error());
    }
    Ok(ValidatedCover {
        kind: "remote",
        value: url.to_string(),
    })
}

fn invalid(code: &str, message: &str, field: &str) -> AppErrorDto {
    AppErrorDto::new(format!("knowledge.{code}"), message).with_field(field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_ids_are_validated() {
        assert_eq!(validate_name("  使用指南  ".into()).unwrap(), "使用指南");
        for name in [
            " ".to_string(),
            "长".repeat(121),
            "标题\n".replace("\n", "\n坏"),
        ] {
            assert!(validate_name(name).is_err());
        }
        assert!(validate_id("../other".into()).is_err());
        assert!(validate_id(uuid::Uuid::new_v4().to_string()).is_ok());
    }

    #[test]
    fn covers_reject_active_formats_and_credentials() {
        for cover in [
            "javascript:alert(1)",
            "file:///C:/secret.png",
            "http://example.com/image.png",
            "https://user:password@example.com/image.png",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/png;base64,aGVsbG8=",
        ] {
            assert!(validate_cover(cover.into()).is_err(), "{cover}");
        }
        assert!(validate_cover("https://example.com/cover.png".into()).is_ok());
        assert!(validate_cover("".into()).is_ok());
        assert!(
            validate_cover(format!(
                "data:image/png;base64,{}",
                STANDARD.encode(b"\x89PNG\r\n\x1a\n")
            ))
            .is_ok()
        );
    }

    #[test]
    fn description_and_unknown_fields_are_rejected() {
        let request = SaveKnowledgeBaseRequest {
            knowledge_base_id: uuid::Uuid::new_v4().to_string(),
            name: "知识库".into(),
            description: "文".repeat(2001),
            cover: None,
        };
        assert!(validate_input(request).is_err());
        assert!(
            serde_json::from_value::<KnowledgeBaseIdRequest>(serde_json::json!({
                "knowledgeBaseId": "id", "sql": "DROP TABLE knowledge_bases"
            }))
            .is_err()
        );
    }
}
