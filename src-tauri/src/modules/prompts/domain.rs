use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_PROMPTS: i64 = 1_000;
pub const MAX_PROMPT_CATEGORIES: i64 = 64;
pub const MAX_PROMPT_TAGS: i64 = 256;
pub const MAX_PROMPT_TAGS_PER_PROMPT: usize = 12;
const MAX_PROMPT_TITLE_CHARS: usize = 120;
pub(crate) const MAX_PROMPT_CONTENT_BYTES: usize = 128 * 1024;
const MAX_CATEGORY_NAME_CHARS: usize = 40;
const MAX_TAG_NAME_CHARS: usize = 32;
const MAX_ENTITY_ID_CHARS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromptCategory {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromptTag {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromptEntry {
    pub id: String,
    pub title: String,
    pub content: String,
    pub category: Option<PromptCategory>,
    pub tags: Vec<PromptTag>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromptLibrary {
    pub prompts: Vec<PromptEntry>,
    pub categories: Vec<PromptCategory>,
    pub tags: Vec<PromptTag>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreatePromptRequest {
    pub title: String,
    pub content: String,
    pub category_id: Option<String>,
    #[serde(default)]
    pub tag_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdatePromptRequest {
    pub prompt_id: String,
    pub title: String,
    pub content: String,
    pub category_id: Option<String>,
    #[serde(default)]
    pub tag_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PromptIdRequest {
    pub prompt_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReorderPromptsRequest {
    pub prompt_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreatePromptCategoryRequest {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdatePromptCategoryRequest {
    pub category_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PromptCategoryIdRequest {
    pub category_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreatePromptTagRequest {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdatePromptTagRequest {
    pub tag_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PromptTagIdRequest {
    pub tag_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPromptInput {
    pub title: String,
    pub content: String,
    pub category_id: Option<String>,
    pub tag_ids: Vec<String>,
}

pub fn validate_prompt_input(
    title: String,
    content: String,
    category_id: Option<String>,
    tag_ids: Vec<String>,
) -> AppResult<ValidatedPromptInput> {
    let title = normalize_name(title, MAX_PROMPT_TITLE_CHARS, "title", "提示词标题")?;
    if content.trim().is_empty() {
        return Err(
            AppErrorDto::new("prompt.content_required", "请输入提示词内容").with_field("content"),
        );
    }
    if content.len() > MAX_PROMPT_CONTENT_BYTES {
        return Err(
            AppErrorDto::new("prompt.content_too_long", "提示词内容不能超过 128 KiB")
                .with_field("content"),
        );
    }
    let category_id = category_id
        .map(|id| validate_id(id, "categoryId", "分类标识"))
        .transpose()?;
    if tag_ids.len() > MAX_PROMPT_TAGS_PER_PROMPT {
        return Err(
            AppErrorDto::new("prompt.too_many_tags", "每条提示词最多添加 12 个标签")
                .with_field("tagIds"),
        );
    }
    let mut unique_tag_ids = BTreeSet::new();
    for id in tag_ids {
        unique_tag_ids.insert(validate_id(id, "tagIds", "标签标识")?);
    }

    Ok(ValidatedPromptInput {
        title,
        content,
        category_id,
        tag_ids: unique_tag_ids.into_iter().collect(),
    })
}

pub fn validate_category_name(name: String) -> AppResult<String> {
    normalize_name(name, MAX_CATEGORY_NAME_CHARS, "name", "分类名称")
}

pub fn validate_tag_name(name: String) -> AppResult<String> {
    normalize_name(name, MAX_TAG_NAME_CHARS, "name", "标签名称")
}

pub fn validate_prompt_id(id: String) -> AppResult<String> {
    validate_id(id, "promptId", "提示词标识")
}

pub fn validate_prompt_order(prompt_ids: Vec<String>) -> AppResult<Vec<String>> {
    if prompt_ids.len() > MAX_PROMPTS as usize {
        return Err(
            AppErrorDto::new("prompt.too_many_ids", "提示词排序数量超过上限")
                .with_field("promptIds"),
        );
    }
    let mut unique_ids = BTreeSet::new();
    let mut validated_ids = Vec::with_capacity(prompt_ids.len());
    for id in prompt_ids {
        let id = validate_id(id, "promptIds", "提示词标识")?;
        if !unique_ids.insert(id.clone()) {
            return Err(
                AppErrorDto::new("prompt.duplicate_id", "提示词排序中包含重复项")
                    .with_field("promptIds"),
            );
        }
        validated_ids.push(id);
    }
    Ok(validated_ids)
}

pub fn validate_category_id(id: String) -> AppResult<String> {
    validate_id(id, "categoryId", "分类标识")
}

pub fn validate_tag_id(id: String) -> AppResult<String> {
    validate_id(id, "tagId", "标签标识")
}

pub fn clone_prompt_title(title: &str) -> String {
    const SUFFIX: &str = " 副本";
    let keep = MAX_PROMPT_TITLE_CHARS.saturating_sub(SUFFIX.chars().count());
    let mut result: String = title.chars().take(keep).collect();
    result.push_str(SUFFIX);
    result
}

fn normalize_name(
    value: String,
    max_chars: usize,
    field: &'static str,
    label: &'static str,
) -> AppResult<String> {
    let value = value.trim().to_owned();
    if value.is_empty() {
        return Err(
            AppErrorDto::new("prompt.name_required", format!("请输入{label}")).with_field(field),
        );
    }
    if value.chars().count() > max_chars {
        return Err(AppErrorDto::new(
            "prompt.name_too_long",
            format!("{label}不能超过 {max_chars} 个字符"),
        )
        .with_field(field));
    }
    Ok(value)
}

fn validate_id(value: String, field: &'static str, label: &'static str) -> AppResult<String> {
    if value.is_empty() || value.chars().count() > MAX_ENTITY_ID_CHARS {
        return Err(
            AppErrorDto::new("prompt.invalid_id", format!("{label}无效")).with_field(field),
        );
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_input_trims_names_and_deduplicates_tags() {
        let input = validate_prompt_input(
            "  代码审查  ".into(),
            "# Role\nReview the code.".into(),
            Some("category-1".into()),
            vec!["tag-b".into(), "tag-a".into(), "tag-b".into()],
        )
        .expect("valid prompt");

        assert_eq!(input.title, "代码审查");
        assert_eq!(input.tag_ids, vec!["tag-a", "tag-b"]);
    }

    #[test]
    fn blank_or_oversized_prompt_content_is_rejected() {
        assert!(validate_prompt_input("标题".into(), "   ".into(), None, vec![]).is_err());
        assert!(
            validate_prompt_input(
                "标题".into(),
                "x".repeat(MAX_PROMPT_CONTENT_BYTES + 1),
                None,
                vec![],
            )
            .is_err()
        );
    }

    #[test]
    fn clone_title_stays_inside_storage_limit() {
        let title = "长".repeat(MAX_PROMPT_TITLE_CHARS);
        let cloned = clone_prompt_title(&title);
        assert_eq!(cloned.chars().count(), MAX_PROMPT_TITLE_CHARS);
        assert!(cloned.ends_with(" 副本"));
    }

    #[test]
    fn prompt_order_rejects_duplicates() {
        let error = validate_prompt_order(vec!["prompt-1".into(), "prompt-1".into()])
            .expect_err("duplicate prompt id must fail");
        assert_eq!(error.code, "prompt.duplicate_id");
    }
}
