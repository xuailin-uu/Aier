use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_ITEMS: usize = 200_000;
pub const MAX_COLLECTION_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_PAGES: u32 = 10_000;
pub const MAX_PAGE_SIZE: u32 = 40;
pub const MAX_CATEGORIES: usize = 512;
const MAX_DETAIL_CAPABILITY_ITEMS: usize = 512;
const MAX_DETAIL_VERSIONS: usize = 512;
const MAX_DETAIL_NAME_BYTES: usize = 512;
const MAX_DETAIL_DESCRIPTION_BYTES: usize = 256 * 1024;
const MAX_DETAIL_OVERVIEW_BYTES: usize = 4 * 1024 * 1024;
const MAX_DETAIL_SCHEMA_BYTES: usize = 1024 * 1024;
const MAX_DETAIL_SCHEMA_DEPTH: usize = 32;
const MAX_PROMPT_ARGUMENTS: usize = 128;

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpMarketCategoryCount {
    pub category: String,
    pub count: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpMarketCategoryCounts {
    pub source_total_count: u32,
    pub counts: Vec<McpMarketCategoryCount>,
}

impl McpMarketCategoryCounts {
    pub fn validate(&self) -> AppResult<()> {
        validate_categories(self.counts.iter().map(|entry| entry.category.as_str()))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpMarketCategoryCountsRequest {
    pub owner_id: String,
    pub source_total_count: u32,
    pub categories: Vec<String>,
}

impl McpMarketCategoryCountsRequest {
    pub fn validate(&self) -> AppResult<()> {
        validate_owner(&self.owner_id)?;
        validate_categories(self.categories.iter().map(String::as_str))
    }
}

fn validate_categories<'a>(categories: impl Iterator<Item = &'a str>) -> AppResult<()> {
    let mut seen = std::collections::HashSet::new();
    for category in categories {
        if category.is_empty()
            || category.len() > 256
            || category.chars().any(char::is_control)
            || !seen.insert(category)
            || seen.len() > MAX_CATEGORIES
        {
            return Err(invalid("分类统计包含非法或重复分类"));
        }
    }
    if seen.is_empty() {
        return Err(invalid("分类统计不能为空"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum McpMarketSort {
    InstallCount,
    IsValidated,
    Stars,
    UpdatedAt,
}

impl McpMarketSort {
    fn as_query_value(self) -> &'static str {
        match self {
            Self::InstallCount => "installCount",
            Self::IsValidated => "isValidated",
            Self::Stars => "stars",
            Self::UpdatedAt => "updatedAt",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum McpMarketSortOrder {
    Asc,
    Desc,
}

impl McpMarketSortOrder {
    fn as_query_value(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpMarketSearchRequest {
    pub owner_id: String,
    pub category: Option<String>,
    pub q: Option<String>,
    pub page: u32,
    pub page_size: u32,
    pub sort: Option<McpMarketSort>,
    pub order: Option<McpMarketSortOrder>,
}

impl McpMarketSearchRequest {
    pub fn validate(&self) -> AppResult<()> {
        validate_owner(&self.owner_id)?;
        if self.page == 0 || !(1..=MAX_PAGE_SIZE).contains(&self.page_size) {
            return Err(invalid("页码须大于等于 1，每页数量须为 1–40"));
        }
        for value in [&self.category, &self.q].into_iter().flatten() {
            if value.len() > 256 || value.chars().any(char::is_control) {
                return Err(invalid("分类和关键词最多 256 字节，且不得包含控制字符"));
            }
        }
        Ok(())
    }

    pub fn query_params(&self) -> Vec<(String, String)> {
        let mut query = vec![
            ("page".into(), self.page.to_string()),
            ("pageSize".into(), self.page_size.to_string()),
            ("locale".into(), "zh-CN".into()),
        ];
        // An absent/empty category means all categories. Reqwest encodes values.
        if let Some(category) = self.category.as_ref().filter(|value| !value.is_empty()) {
            query.push(("category".into(), category.clone()));
        }
        if let Some(q) = self.q.as_ref().filter(|value| !value.trim().is_empty()) {
            query.push(("q".into(), q.clone()));
        }
        if let Some(sort) = self.sort {
            query.push(("sort".into(), sort.as_query_value().into()));
        }
        if let Some(order) = self.order {
            query.push(("order".into(), order.as_query_value().into()));
        }
        query
    }
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpMarketDetailRequest {
    pub owner_id: String,
    pub identifier: String,
}

impl McpMarketDetailRequest {
    pub fn validate(&self) -> AppResult<()> {
        validate_owner(&self.owner_id)?;
        if self.identifier.is_empty()
            || self.identifier.len() > 256
            || self.identifier.starts_with('-')
            || self.identifier.chars().any(char::is_control)
        {
            return Err(invalid("服务标识无效"));
        }
        Ok(())
    }
}

// Unknown market metadata may evolve independently; only these discovery fields cross IPC.
#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketItem {
    pub identifier: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, deserialize_with = "deserialize_author")]
    #[specta(type = Option<String>)]
    pub author: Option<String>,
    pub category: Option<String>,
    pub connection_type: Option<String>,
    pub rating_average: Option<f64>,
    pub install_count: Option<u32>,
    pub icon: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub github: Option<McpMarketGithub>,
    pub is_validated: Option<bool>,
    pub tools_count: Option<u32>,
    pub resources_count: Option<u32>,
    pub prompts_count: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketGithub {
    pub url: String,
    pub stars: Option<u32>,
    pub language: Option<String>,
    pub license: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketPage {
    pub items: Vec<McpMarketItem>,
    pub categories: Vec<String>,
    pub current_page: u32,
    pub total_pages: u32,
    pub total_count: u32,
    pub page_size: u32,
}

impl McpMarketPage {
    pub fn validate(&self, request: &McpMarketSearchRequest) -> AppResult<()> {
        if self.current_page != request.page
            || self.page_size != request.page_size
            || self.items.len() > request.page_size as usize
            || self.categories.len() > 512
            || (self.total_count > 0
                && self.total_pages != self.total_count.div_ceil(self.page_size))
            || (self.total_count == 0 && self.total_pages > 1)
            || self
                .categories
                .iter()
                .any(|s| s.is_empty() || s.len() > 256 || s.chars().any(char::is_control))
            || (self.total_count > 0
                && (self.total_pages == 0 || self.current_page > self.total_pages))
            || (self.total_count == 0 && !self.items.is_empty())
            || (self.items.is_empty() && self.total_count > 0)
        {
            return Err(invalid_response());
        }
        for item in &self.items {
            validate_item(item)?;
            if let Some(category) = request.category.as_ref().filter(|value| !value.is_empty())
                && item.category.as_ref() != Some(category)
            {
                return Err(invalid_response());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketDetail {
    #[serde(flatten)]
    pub service: McpMarketItem,
    pub version: Option<String>,
    pub homepage: Option<String>,
    pub overview: Option<McpMarketOverview>,
    #[serde(default)]
    pub versions: Vec<McpMarketVersion>,
    #[serde(default)]
    pub tools: Vec<McpMarketSkill>,
    #[serde(default)]
    pub prompts: Vec<McpMarketPrompt>,
    #[serde(default)]
    pub resources: Vec<McpMarketResource>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketOverview {
    pub summary: Option<String>,
    pub readme: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketVersion {
    pub version: String,
    pub is_latest: bool,
    pub is_validated: bool,
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(untagged)]
pub enum McpMarketJsonValue {
    Null(()),
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<McpMarketJsonValue>),
    Object(BTreeMap<String, McpMarketJsonValue>),
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketSkill {
    pub name: String,
    pub description: Option<String>,
    pub input_schema: Option<McpMarketJsonValue>,
    pub output_schema: Option<McpMarketJsonValue>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketPrompt {
    pub name: String,
    pub description: Option<String>,
    #[serde(default)]
    pub arguments: Vec<McpMarketPromptArgument>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketPromptArgument {
    pub name: String,
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketResource {
    pub uri: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub mime_type: Option<String>,
}

impl McpMarketDetail {
    pub fn validate(&self) -> AppResult<()> {
        validate_item(&self.service)?;
        if invalid_optional_text(&self.version, 256)
            || self.homepage.as_ref().is_some_and(|homepage| {
                homepage.len() > 4096
                    || homepage.chars().any(char::is_control)
                    || !homepage.starts_with("https://")
            })
            || self.overview.as_ref().is_some_and(|overview| {
                invalid_optional_display_text(&overview.summary, MAX_DETAIL_OVERVIEW_BYTES)
                    || invalid_optional_display_text(&overview.readme, MAX_DETAIL_OVERVIEW_BYTES)
            })
            || self.versions.len() > MAX_DETAIL_VERSIONS
            || self.tools.len() > MAX_DETAIL_CAPABILITY_ITEMS
            || self.prompts.len() > MAX_DETAIL_CAPABILITY_ITEMS
            || self.resources.len() > MAX_DETAIL_CAPABILITY_ITEMS
            || !count_matches(self.service.tools_count, self.tools.len())
            || !count_matches(self.service.prompts_count, self.prompts.len())
            || !count_matches(self.service.resources_count, self.resources.len())
        {
            return Err(invalid_response());
        }

        let mut version_names = HashSet::new();
        let mut latest_version = None;
        for version in &self.versions {
            if invalid_required_text(&version.version, 256)
                || invalid_required_text(&version.created_at, 128)
                || !version_names.insert(version.version.as_str())
                || (version.is_latest && latest_version.replace(version.version.as_str()).is_some())
            {
                return Err(invalid_response());
            }
        }
        if !self.versions.is_empty()
            && (latest_version.is_none() || self.version.as_deref() != latest_version)
        {
            return Err(invalid_response());
        }

        let mut skill_names = HashSet::new();
        for skill in &self.tools {
            if invalid_required_text(&skill.name, MAX_DETAIL_NAME_BYTES)
                || !skill_names.insert(skill.name.as_str())
                || invalid_optional_display_text(&skill.description, MAX_DETAIL_DESCRIPTION_BYTES)
                || skill.input_schema.as_ref().is_some_and(invalid_schema)
                || skill.output_schema.as_ref().is_some_and(invalid_schema)
            {
                return Err(invalid_response());
            }
        }

        let mut prompt_names = HashSet::new();
        for prompt in &self.prompts {
            if invalid_required_text(&prompt.name, MAX_DETAIL_NAME_BYTES)
                || !prompt_names.insert(prompt.name.as_str())
                || invalid_optional_display_text(&prompt.description, MAX_DETAIL_DESCRIPTION_BYTES)
                || prompt.arguments.len() > MAX_PROMPT_ARGUMENTS
            {
                return Err(invalid_response());
            }
            let mut argument_names = HashSet::new();
            for argument in &prompt.arguments {
                if invalid_required_text(&argument.name, MAX_DETAIL_NAME_BYTES)
                    || !argument_names.insert(argument.name.as_str())
                    || invalid_optional_display_text(
                        &argument.description,
                        MAX_DETAIL_DESCRIPTION_BYTES,
                    )
                {
                    return Err(invalid_response());
                }
            }
        }

        let mut resource_uris = HashSet::new();
        for resource in &self.resources {
            if invalid_required_text(&resource.uri, 4096)
                || !resource_uris.insert(resource.uri.as_str())
                || resource
                    .name
                    .as_ref()
                    .is_some_and(|name| invalid_required_text(name, MAX_DETAIL_NAME_BYTES))
                || invalid_optional_display_text(
                    &resource.description,
                    MAX_DETAIL_DESCRIPTION_BYTES,
                )
                || invalid_optional_text(&resource.mime_type, 512)
            {
                return Err(invalid_response());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketCollection {
    pub items: Vec<McpMarketItem>,
    pub categories: Vec<String>,
    pub source_total_count: u32,
    pub fetched_pages: u32,
}

pub fn validate_owner(owner: &str) -> AppResult<()> {
    uuid::Uuid::parse_str(owner).map_err(|_| invalid("请求所有者标识无效"))?;
    Ok(())
}

pub fn validate_item(item: &McpMarketItem) -> AppResult<()> {
    if item.identifier.is_empty()
        || item.identifier.len() > 256
        || item.identifier.starts_with('-')
        || item.identifier.chars().any(char::is_control)
        || item.name.is_empty()
        || item.name.len() > 4096
        || item.description.len() > 64 * 1024
        || invalid_optional_text(&item.author, 4096)
        || invalid_optional_text(&item.category, 256)
        || invalid_optional_text(&item.connection_type, 256)
        || invalid_optional_text(&item.icon, 4096)
        || invalid_optional_text(&item.created_at, 128)
        || invalid_optional_text(&item.updated_at, 128)
        || item
            .rating_average
            .is_some_and(|rating| !rating.is_finite() || !(0.0..=5.0).contains(&rating))
        || item.github.as_ref().is_some_and(|github| {
            github.url.len() > 4096
                || github.url.chars().any(char::is_control)
                || !github.url.starts_with("https://")
                || invalid_optional_text(&github.language, 256)
                || invalid_optional_text(&github.license, 256)
        })
    {
        return Err(invalid_response());
    }
    Ok(())
}

fn invalid_optional_text(value: &Option<String>, limit: usize) -> bool {
    value
        .as_ref()
        .is_some_and(|text| text.len() > limit || text.chars().any(char::is_control))
}

fn invalid_optional_display_text(value: &Option<String>, limit: usize) -> bool {
    value.as_ref().is_some_and(|text| {
        text.len() > limit
            || text
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    })
}

fn invalid_required_text(value: &str, limit: usize) -> bool {
    value.is_empty() || value.len() > limit || value.chars().any(char::is_control)
}

fn count_matches(count: Option<u32>, actual: usize) -> bool {
    count.is_none_or(|count| count as usize == actual)
}

fn invalid_schema(schema: &McpMarketJsonValue) -> bool {
    market_json_depth(schema) > MAX_DETAIL_SCHEMA_DEPTH
        || serde_json::to_vec(schema)
            .map(|encoded| encoded.len() > MAX_DETAIL_SCHEMA_BYTES)
            .unwrap_or(true)
}

fn market_json_depth(value: &McpMarketJsonValue) -> usize {
    match value {
        McpMarketJsonValue::Array(values) => {
            1 + values.iter().map(market_json_depth).max().unwrap_or(0)
        }
        McpMarketJsonValue::Object(values) => {
            1 + values.values().map(market_json_depth).max().unwrap_or(0)
        }
        _ => 1,
    }
}

fn deserialize_author<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum AuthorValue {
        Name(String),
        Object { name: Option<String> },
    }

    Ok(
        Option::<AuthorValue>::deserialize(deserializer)?.and_then(|author| match author {
            AuthorValue::Name(name) => Some(name),
            AuthorValue::Object { name } => name,
        }),
    )
}

pub fn invalid_response() -> AppErrorDto {
    AppErrorDto::new(
        "mcp_market.invalid_response",
        "市场返回的数据格式或分页信息无效",
    )
}

fn invalid(message: &str) -> AppErrorDto {
    AppErrorDto::new("mcp_market.invalid_input", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> McpMarketSearchRequest {
        McpMarketSearchRequest {
            owner_id: uuid::Uuid::new_v4().to_string(),
            category: None,
            q: None,
            page: 1,
            page_size: 20,
            sort: Some(McpMarketSort::InstallCount),
            order: Some(McpMarketSortOrder::Desc),
        }
    }

    #[test]
    fn all_omits_category_and_preserves_literal_query_values() {
        let mut req = request();
        assert!(
            !req.query_params()
                .iter()
                .any(|(name, _)| name == "category")
        );
        req.category = Some("Health & Wellness".into());
        req.q = Some("--page=99 & calc.exe".into());
        assert!(req.validate().is_ok());
        assert!(
            req.query_params()
                .contains(&("category".into(), "Health & Wellness".into()))
        );
        assert!(
            req.query_params()
                .contains(&("q".into(), "--page=99 & calc.exe".into()))
        );
        assert!(
            req.query_params()
                .contains(&("sort".into(), "installCount".into()))
        );
        assert!(
            req.query_params()
                .contains(&("order".into(), "desc".into()))
        );
    }

    #[test]
    fn validates_limits_and_unknown_fields() {
        let mut req = request();
        for size in [0, 41, 100, u32::MAX] {
            req.page_size = size;
            assert!(req.validate().is_err());
        }
        req.page_size = MAX_PAGE_SIZE;
        assert!(req.validate().is_ok());
        req.page = 0;
        assert!(req.validate().is_err());
        assert!(
            serde_json::from_str::<McpMarketSearchRequest>(
                r#"{"ownerId":"x","page":1,"pageSize":20,"shell":"cmd"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn whitelists_every_supported_market_sort() {
        for (sort, expected) in [
            (McpMarketSort::InstallCount, "installCount"),
            (McpMarketSort::IsValidated, "isValidated"),
            (McpMarketSort::Stars, "stars"),
            (McpMarketSort::UpdatedAt, "updatedAt"),
        ] {
            let mut req = request();
            req.sort = Some(sort);
            assert!(
                req.query_params()
                    .contains(&("sort".into(), expected.into()))
            );
        }
    }

    #[test]
    fn does_not_accept_empty_success_or_wrong_page() {
        let req = request();
        let mut page = McpMarketPage {
            items: vec![],
            categories: vec![],
            current_page: 1,
            total_pages: 2,
            total_count: 30,
            page_size: 20,
        };
        assert!(page.validate(&req).is_err());
        page.total_count = 0;
        page.total_pages = 0;
        assert!(page.validate(&req).is_ok());
        page.current_page = 2;
        assert!(page.validate(&req).is_err());
    }
    #[test]
    fn page_size_one_supports_the_real_market_page_count() {
        let mut req = request();
        req.page_size = 1;
        req.page = 96038;
        assert!(req.validate().is_ok());
        let page = McpMarketPage {
            items: vec![McpMarketItem {
                identifier: "example".into(),
                name: "Example".into(),
                description: String::new(),
                author: None,
                category: None,
                connection_type: None,
                rating_average: None,
                install_count: None,
                icon: None,
                created_at: None,
                updated_at: None,
                github: None,
                is_validated: None,
                tools_count: None,
                resources_count: None,
                prompts_count: None,
            }],
            categories: vec![],
            current_page: 96038,
            total_pages: 96038,
            total_count: 96038,
            page_size: 1,
        };
        assert!(page.validate(&req).is_ok());
    }

    #[test]
    fn accepts_market_author_shapes_and_rejects_unsafe_github_urls() {
        let from_name: McpMarketItem = serde_json::from_value(serde_json::json!({
            "identifier": "named-author",
            "name": "Named author",
            "author": "Example Studio"
        }))
        .expect("string author");
        assert_eq!(from_name.author.as_deref(), Some("Example Studio"));

        let mut from_object: McpMarketItem = serde_json::from_value(serde_json::json!({
            "identifier": "object-author",
            "name": "Object author",
            "author": { "name": "Example Team" },
            "github": { "url": "https://github.com/example/project", "stars": 42 }
        }))
        .expect("object author");
        assert_eq!(from_object.author.as_deref(), Some("Example Team"));
        assert!(validate_item(&from_object).is_ok());

        from_object.github.as_mut().expect("github").url = "javascript:alert(1)".into();
        assert!(validate_item(&from_object).is_err());
    }

    #[test]
    fn list_items_preserve_capability_counts_and_reject_invalid_counts() {
        let data = serde_json::json!({
            "identifier": "example", "name": "Example",
            "toolsCount": 22, "resourcesCount": 0, "promptsCount": 1
        });
        let item: McpMarketItem = serde_json::from_value(data.clone()).expect("list item");
        assert_eq!(item.tools_count, Some(22));
        assert_eq!(item.resources_count, Some(0));
        assert_eq!(item.prompts_count, Some(1));
        let serialized = serde_json::to_value(item).expect("IPC item");
        assert_eq!(serialized["toolsCount"], 22);
        assert_eq!(serialized["resourcesCount"], 0);
        assert_eq!(serialized["promptsCount"], 1);
        for value in [
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!("22"),
        ] {
            let mut invalid = data.clone();
            invalid["toolsCount"] = value;
            assert!(serde_json::from_value::<McpMarketItem>(invalid).is_err());
        }
    }

    #[test]
    fn detail_preview_validates_capabilities_versions_and_schema_depth() {
        let data = serde_json::json!({
            "identifier": "example",
            "name": "Example",
            "version": "1.0.0",
            "toolsCount": 1,
            "promptsCount": 1,
            "resourcesCount": 1,
            "tools": [{
                "name": "search",
                "description": "Search the web",
                "inputSchema": {"type": "object"}
            }],
            "prompts": [{
                "name": "research",
                "arguments": [{"name": "topic", "required": true}]
            }],
            "resources": [{
                "uri": "docs://guide",
                "name": "Guide",
                "mimeType": "text/markdown"
            }],
            "versions": [{
                "version": "1.0.0",
                "isLatest": true,
                "isValidated": true,
                "createdAt": "2026-09-09T01:02:03Z"
            }]
        });
        let detail: McpMarketDetail =
            serde_json::from_value(data).expect("valid capability detail");
        assert!(detail.validate().is_ok());

        let mut count_drift = detail.clone();
        count_drift.service.tools_count = Some(2);
        assert!(count_drift.validate().is_err());

        let mut duplicate = detail.clone();
        duplicate.tools.push(duplicate.tools[0].clone());
        duplicate.service.tools_count = Some(2);
        assert!(duplicate.validate().is_err());

        let mut duplicate_version = detail.clone();
        duplicate_version
            .versions
            .push(duplicate_version.versions[0].clone());
        duplicate_version.versions[1].is_latest = false;
        assert!(duplicate_version.validate().is_err());

        let mut latest_mismatch = detail.clone();
        latest_mismatch.versions[0].version = "0.9.0".into();
        assert!(latest_mismatch.validate().is_err());

        let mut no_latest = detail.clone();
        no_latest.versions[0].is_latest = false;
        assert!(no_latest.validate().is_err());

        let mut multiple_latest = detail.clone();
        multiple_latest.versions.push(McpMarketVersion {
            version: "0.9.0".into(),
            is_latest: true,
            is_validated: true,
            created_at: "2026-08-09T01:02:03Z".into(),
        });
        assert!(multiple_latest.validate().is_err());

        let mut nested = serde_json::json!(null);
        for _ in 0..=MAX_DETAIL_SCHEMA_DEPTH {
            nested = serde_json::json!([nested]);
        }
        let mut too_deep = detail;
        too_deep.tools[0].input_schema =
            Some(serde_json::from_value(nested).expect("nested schema"));
        assert!(too_deep.validate().is_err());
    }
}
