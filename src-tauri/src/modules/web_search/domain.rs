use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const DEFAULT_RESULT_LIMIT: u8 = 10;
pub const DEFAULT_SEARCH_TIMEOUT_MS: u32 = 10_000;
pub const DEFAULT_MAX_SOURCES_FOR_LLM: u8 = 6;
pub const DEFAULT_FIRECRAWL_CONCURRENCY: u8 = 5;
pub const DEFAULT_SCRAPE_TIMEOUT_MS: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WebSearchProviderKind {
    Tavily,
    SerpApi,
    Exa,
    DuckDuckGo,
}

impl WebSearchProviderKind {
    pub const ALL: [Self; 4] = [Self::Tavily, Self::SerpApi, Self::Exa, Self::DuckDuckGo];

    pub fn requires_api_key(self) -> bool {
        self != Self::DuckDuckGo
    }

    pub fn can_enable(self, has_key: bool, status: WebSearchTestStatus) -> bool {
        !self.requires_api_key() || (has_key && status == WebSearchTestStatus::Success)
    }

    pub fn validate_api_key(self, supplied: bool) -> AppResult<()> {
        if supplied && !self.requires_api_key() {
            return Err(field_error(
                "web_search.api_key_unsupported",
                "DuckDuckGo 无需 API Key",
                "apiKey",
            ));
        }
        Ok(())
    }

    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Tavily => "tavily",
            Self::SerpApi => "serpApi",
            Self::Exa => "exa",
            Self::DuckDuckGo => "duckDuckGo",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "tavily" => Some(Self::Tavily),
            "serpApi" => Some(Self::SerpApi),
            "exa" => Some(Self::Exa),
            "duckDuckGo" => Some(Self::DuckDuckGo),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tavily => "Tavily",
            Self::SerpApi => "SerpApi",
            Self::Exa => "Exa",
            Self::DuckDuckGo => "DuckDuckGo",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WebSearchTestStatus {
    Untested,
    Success,
    Failed,
}

impl WebSearchTestStatus {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Untested => "untested",
            Self::Success => "success",
            Self::Failed => "failed",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "untested" => Some(Self::Untested),
            "success" => Some(Self::Success),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchProviderConfig {
    pub provider: WebSearchProviderKind,
    pub has_api_key: bool,
    pub enabled: bool,
    pub test_status: WebSearchTestStatus,
    pub last_tested_at: Option<String>,
    pub updated_at: String,
}

impl WebSearchProviderConfig {
    pub fn is_eligible(&self) -> bool {
        self.enabled && self.provider.can_enable(self.has_api_key, self.test_status)
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FirecrawlConfig {
    pub has_api_key: bool,
    pub enabled: bool,
    pub test_status: WebSearchTestStatus,
    pub last_tested_at: Option<String>,
    pub concurrency: u8,
    pub scrape_timeout_ms: u32,
}

impl FirecrawlConfig {
    pub fn is_ready(&self) -> bool {
        self.has_api_key && self.enabled && self.test_status == WebSearchTestStatus::Success
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchSettings {
    pub providers: Vec<WebSearchProviderConfig>,
    pub default_provider: Option<WebSearchProviderKind>,
    pub result_limit: u8,
    pub search_timeout_ms: u32,
    pub max_sources_for_llm: u8,
    pub firecrawl: FirecrawlConfig,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WebSearchApiKeyChange {
    Unchanged,
    Replace { value: String },
    Clear,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateWebSearchProviderRequest {
    pub provider: WebSearchProviderKind,
    pub enabled: bool,
    pub api_key_change: WebSearchApiKeyChange,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestWebSearchProviderRequest {
    pub provider: WebSearchProviderKind,
    pub api_key: Option<String>,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestFirecrawlRequest {
    pub api_key: Option<String>,
    pub scrape_timeout_ms: u32,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateWebSearchPreferencesRequest {
    pub default_provider: Option<WebSearchProviderKind>,
    pub result_limit: u8,
    pub search_timeout_ms: u32,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateFirecrawlConfigRequest {
    pub enabled: bool,
    pub api_key_change: WebSearchApiKeyChange,
    pub concurrency: u8,
    pub scrape_timeout_ms: u32,
    pub max_sources_for_llm: u8,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedWebSearchResult {
    pub provider: WebSearchProviderKind,
    pub position: u16,
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub published_at: Option<String>,
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchProviderTestResult {
    pub provider: WebSearchProviderKind,
    pub latency_ms: u64,
    pub sample: UnifiedWebSearchResult,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FirecrawlTestResult {
    pub latency_ms: u64,
    pub content_excerpt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WebSourceContentOrigin {
    SearchSnippet,
    FirecrawlMarkdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WebSourceParseStatus {
    NotRequested,
    Success,
    Failed,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchSource {
    pub result: UnifiedWebSearchResult,
    pub content: String,
    pub content_origin: WebSourceContentOrigin,
    pub parse_status: WebSourceParseStatus,
    pub parse_error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchOutput {
    pub results: Vec<UnifiedWebSearchResult>,
    pub sources: Vec<WebSearchSource>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebSearchOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<WebSearchProviderKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_limit: Option<u8>,
}

pub fn validate_result_limit(limit: u8) -> AppResult<()> {
    if !(1..=20).contains(&limit) {
        return Err(field_error(
            "web_search.invalid_result_limit",
            "保留结果数必须在 1 到 20 之间",
            "resultLimit",
        ));
    }
    Ok(())
}

pub fn validate_preferences(request: &UpdateWebSearchPreferencesRequest) -> AppResult<()> {
    validate_result_limit(request.result_limit)?;
    if !(1_000..=60_000).contains(&request.search_timeout_ms) {
        return Err(field_error(
            "web_search.invalid_search_timeout",
            "搜索超时必须在 1000 到 60000 毫秒之间",
            "searchTimeoutMs",
        ));
    }
    Ok(())
}

pub fn validate_firecrawl_config(request: &UpdateFirecrawlConfigRequest) -> AppResult<()> {
    if !(1..=10).contains(&request.concurrency) {
        return Err(field_error(
            "web_search.invalid_scrape_concurrency",
            "正文解析并发数必须在 1 到 10 之间",
            "concurrency",
        ));
    }
    validate_scrape_timeout(request.scrape_timeout_ms)?;
    if !(1..=20).contains(&request.max_sources_for_llm) {
        return Err(field_error(
            "web_search.invalid_max_sources",
            "大模型来源数必须在 1 到 20 之间",
            "maxSourcesForLlm",
        ));
    }
    Ok(())
}

pub fn validate_scrape_timeout(timeout_ms: u32) -> AppResult<()> {
    if !(1_000..=60_000).contains(&timeout_ms) {
        return Err(field_error(
            "web_search.invalid_scrape_timeout",
            "正文解析超时必须在 1000 到 60000 毫秒之间",
            "scrapeTimeoutMs",
        ));
    }
    Ok(())
}

pub fn normalized_api_key(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 4_096 || value.chars().any(char::is_control) {
        return Err(field_error(
            "web_search.invalid_api_key",
            "API Key 格式无效",
            "apiKey",
        ));
    }
    Ok(value.to_owned())
}

fn field_error(code: &'static str, message: &'static str, field: &'static str) -> AppErrorDto {
    AppErrorDto::new(code, message).with_field(field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_all_configured_ranges() {
        assert!(
            validate_preferences(&UpdateWebSearchPreferencesRequest {
                default_provider: None,
                result_limit: DEFAULT_RESULT_LIMIT,
                search_timeout_ms: DEFAULT_SEARCH_TIMEOUT_MS,
            })
            .is_ok()
        );
        assert!(
            validate_firecrawl_config(&UpdateFirecrawlConfigRequest {
                enabled: false,
                api_key_change: WebSearchApiKeyChange::Unchanged,
                concurrency: DEFAULT_FIRECRAWL_CONCURRENCY,
                scrape_timeout_ms: DEFAULT_SCRAPE_TIMEOUT_MS,
                max_sources_for_llm: DEFAULT_MAX_SOURCES_FOR_LLM,
            })
            .is_ok()
        );
    }

    #[test]
    fn rejects_out_of_range_config() {
        let error = validate_preferences(&UpdateWebSearchPreferencesRequest {
            default_provider: None,
            result_limit: 0,
            search_timeout_ms: DEFAULT_SEARCH_TIMEOUT_MS,
        })
        .expect_err("zero result limit must fail");
        assert_eq!(error.field.as_deref(), Some("resultLimit"));
    }
}
