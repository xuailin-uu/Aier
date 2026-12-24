use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const MAX_PARSER_SECRET_BYTES: usize = 16 * 1024;
const MAX_EXECUTABLE_PATH_CHARS: usize = 1_024;
const MIN_TIMEOUT_SECONDS: u16 = 5;
const MAX_TIMEOUT_SECONDS: u16 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ParserEngineKind {
    #[serde(rename = "markitdown")]
    MarkItDown,
    #[serde(rename = "mineru")]
    MinerU,
}

impl ParserEngineKind {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::MarkItDown => "markitdown",
            Self::MinerU => "mineru",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "markitdown" => Some(Self::MarkItDown),
            "mineru" => Some(Self::MinerU),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ParserEngineTestStatus {
    Untested,
    Healthy,
    Failed,
}

impl ParserEngineTestStatus {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Untested => "untested",
            Self::Healthy => "healthy",
            Self::Failed => "failed",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "untested" => Some(Self::Untested),
            "healthy" => Some(Self::Healthy),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MinerUInvocationMode {
    Local,
    Api,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MinerUTier {
    Flash,
    Basic,
    Standard,
    Advanced,
}

impl MinerUTier {
    pub fn v4_model_version(self) -> &'static str {
        match self {
            Self::Flash | Self::Basic => "pipeline",
            Self::Standard | Self::Advanced => "vlm",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MarkItDownConfig {
    pub executable_path: String,
    pub timeout_seconds: u16,
}

impl Default for MarkItDownConfig {
    fn default() -> Self {
        Self {
            executable_path: "markitdown".into(),
            timeout_seconds: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MinerUConfig {
    pub mode: MinerUInvocationMode,
    pub executable_path: String,
    pub api_base_url: String,
    pub tier: MinerUTier,
    pub timeout_seconds: u16,
}

impl Default for MinerUConfig {
    fn default() -> Self {
        Self {
            mode: MinerUInvocationMode::Local,
            executable_path: "mineru".into(),
            api_base_url: "http://127.0.0.1:8000".into(),
            tier: MinerUTier::Standard,
            timeout_seconds: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ParserEngineTestSnapshot {
    pub status: ParserEngineTestStatus,
    pub last_tested_at: Option<String>,
    pub last_latency_ms: Option<u64>,
    pub last_result_code: Option<String>,
    pub last_result_message: Option<String>,
    pub last_result_details: Option<String>,
}

impl Default for ParserEngineTestSnapshot {
    fn default() -> Self {
        Self {
            status: ParserEngineTestStatus::Untested,
            last_tested_at: None,
            last_latency_ms: None,
            last_result_code: None,
            last_result_message: None,
            last_result_details: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MarkItDownSettings {
    pub config: MarkItDownConfig,
    pub test: ParserEngineTestSnapshot,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MinerUSettings {
    pub config: MinerUConfig,
    pub has_api_key: bool,
    pub test: ParserEngineTestSnapshot,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ParserEngineSettings {
    pub mark_it_down: MarkItDownSettings,
    pub miner_u: MinerUSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ParserSecretChange {
    Unchanged,
    Replace { value: String },
    Clear,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveMarkItDownConfigRequest {
    pub config: MarkItDownConfig,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveMinerUConfigRequest {
    pub config: MinerUConfig,
    pub api_key_change: ParserSecretChange,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestMarkItDownRequest {
    pub config: MarkItDownConfig,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestMinerURequest {
    pub config: MinerUConfig,
    pub api_key_change: ParserSecretChange,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunMarkItDownSamplesRequest {
    pub config: MarkItDownConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ParserEngineTestResult {
    pub engine: ParserEngineKind,
    pub status: ParserEngineTestStatus,
    pub latency_ms: u64,
    pub tested_at: String,
    pub code: String,
    pub message: String,
    pub details: Option<String>,
}

impl ParserEngineTestResult {
    pub fn snapshot(&self) -> ParserEngineTestSnapshot {
        ParserEngineTestSnapshot {
            status: self.status,
            last_tested_at: Some(self.tested_at.clone()),
            last_latency_ms: Some(self.latency_ms),
            last_result_code: Some(self.code.clone()),
            last_result_message: Some(self.message.clone()),
            last_result_details: self.details.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MarkItDownSampleResult {
    pub file_name: String,
    pub format: String,
    pub success: bool,
    pub latency_ms: u64,
    pub output_path: Option<String>,
    pub preview: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MarkItDownSampleSuiteResult {
    pub output_directory: String,
    pub succeeded: u16,
    pub failed: u16,
    pub results: Vec<MarkItDownSampleResult>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MinerUSampleStage {
    Preparing,
    RequestingUpload,
    Uploading,
    Parsing,
    Downloading,
    Extracting,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MinerUSampleProgressEvent {
    pub stage: MinerUSampleStage,
    pub percent: u8,
    pub message: String,
    pub loaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub extracted_pages: Option<u64>,
    pub total_pages: Option<u64>,
    pub reused_cache: bool,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestMinerUSampleRequest {
    pub config: MinerUConfig,
    pub api_key_change: ParserSecretChange,
    #[serde(default)]
    pub prefer_cache: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MinerUSampleTestResult {
    pub status: ParserEngineTestStatus,
    pub file_name: String,
    pub model_version: Option<String>,
    pub batch_id: Option<String>,
    pub task_state: Option<String>,
    pub trace_id: Option<String>,
    pub latency_ms: u64,
    pub tested_at: String,
    pub code: String,
    pub message: String,
    pub details: Option<String>,
    pub preview: Option<String>,
    pub saved_input_path: Option<String>,
    pub saved_output_path: Option<String>,
    pub reused_cache: bool,
}

impl MinerUSampleTestResult {
    pub fn test_result(&self) -> ParserEngineTestResult {
        ParserEngineTestResult {
            engine: ParserEngineKind::MinerU,
            status: self.status,
            latency_ms: self.latency_ms,
            tested_at: self.tested_at.clone(),
            code: self.code.clone(),
            message: self.message.clone(),
            details: self.details.clone(),
        }
    }
}

pub fn normalize_markitdown_config(mut config: MarkItDownConfig) -> AppResult<MarkItDownConfig> {
    config.executable_path = normalize_executable(
        &config.executable_path,
        &["markitdown", "markitdown.exe"],
        "config.executablePath",
        "MarkItDown",
    )?;
    validate_timeout(config.timeout_seconds)?;
    Ok(config)
}

pub fn normalize_mineru_config(mut config: MinerUConfig) -> AppResult<MinerUConfig> {
    match config.mode {
        MinerUInvocationMode::Local => {
            config.executable_path = normalize_executable(
                &config.executable_path,
                &["mineru", "mineru.exe", "mineru-kit", "mineru-kit.exe"],
                "config.executablePath",
                "MinerU",
            )?;
            config.api_base_url = normalize_api_base_url(&config.api_base_url)
                .unwrap_or_else(|_| MinerUConfig::default().api_base_url);
        }
        MinerUInvocationMode::Api => {
            config.executable_path = normalize_executable(
                &config.executable_path,
                &["mineru", "mineru.exe", "mineru-kit", "mineru-kit.exe"],
                "config.executablePath",
                "MinerU",
            )
            .unwrap_or_else(|_| MinerUConfig::default().executable_path);
            config.api_base_url = normalize_api_base_url(&config.api_base_url)?;
        }
    }
    validate_timeout(config.timeout_seconds)?;
    Ok(config)
}

pub fn validate_api_key(value: &str) -> AppResult<()> {
    if value.len() > MAX_PARSER_SECRET_BYTES || value.chars().any(char::is_control) {
        return Err(field_error(
            "parser_engine.invalid_api_key",
            "MinerU API Token 格式无效",
            "apiKey",
        ));
    }
    Ok(())
}

fn normalize_executable(
    value: &str,
    allowed_names: &[&str],
    field: &'static str,
    label: &'static str,
) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MAX_EXECUTABLE_PATH_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(field_error(
            "parser_engine.invalid_executable",
            format!("{label} 可执行文件路径无效"),
            field,
        ));
    }
    let file_name = value
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !allowed_names.contains(&file_name.as_str()) {
        return Err(field_error(
            "parser_engine.invalid_executable",
            format!("{label} 可执行文件名必须为 {}", allowed_names.join(" 或 ")),
            field,
        ));
    }
    Ok(value.to_owned())
}

pub const MINERU_V4_MAX_BATCH_SIZE: usize = 50;
pub const MINERU_V4_LANGUAGES: &[&str] = &[
    "ch",
    "ch_server",
    "en",
    "japan",
    "korean",
    "chinese_cht",
    "ta",
    "te",
    "ka",
    "el",
    "th",
    "latin",
    "arabic",
    "cyrillic",
    "east_slavic",
    "devanagari",
];

const MINERU_V4_SUFFIXES: &[&str] = &[
    "/api/v4/extract/task/batch",
    "/api/v4/extract/task",
    "/api/v4/extract-results/batch",
    "/api/v4/file-urls/batch",
    "/api/v4",
];

pub fn is_explicit_mineru_v4_url(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value.trim()) else {
        return false;
    };
    if url.host_str().is_some_and(|host| {
        let host = host.to_ascii_lowercase();
        host == "mineru.net" || host.ends_with(".mineru.net")
    }) {
        return true;
    }
    let path = url.path().trim_end_matches('/');
    MINERU_V4_SUFFIXES
        .iter()
        .any(|suffix| path.ends_with(suffix))
}

pub fn validate_mineru_transfer_url(value: &str) -> AppResult<reqwest::Url> {
    let url = reqwest::Url::parse(value.trim()).map_err(|_| {
        AppErrorDto::new(
            "parser_engine.mineru_api_invalid_response",
            "MinerU API 返回的文件地址无效",
        )
    })?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(AppErrorDto::new(
            "parser_engine.mineru_api_invalid_response",
            "MinerU API 返回的文件地址不受信任",
        ));
    }
    Ok(url)
}

fn normalize_api_base_url(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.chars().any(char::is_control) {
        return Err(field_error(
            "parser_engine.invalid_api_url",
            "MinerU API 地址包含非法控制字符",
            "config.apiBaseUrl",
        ));
    }
    let mut url = reqwest::Url::parse(value).map_err(|_| {
        field_error(
            "parser_engine.invalid_api_url",
            "MinerU API 地址必须是有效的 HTTP 或 HTTPS 地址",
            "config.apiBaseUrl",
        )
    })?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(field_error(
            "parser_engine.invalid_api_url",
            "MinerU API 地址必须是有效的 HTTP(S) 地址，且不能包含凭证、查询或片段",
            "config.apiBaseUrl",
        ));
    }
    let mut path = url.path().trim_end_matches('/').to_owned();
    for suffix in MINERU_V4_SUFFIXES {
        if let Some(prefix) = path.strip_suffix(suffix) {
            path = prefix.trim_end_matches('/').to_owned();
            break;
        }
    }
    url.set_path(&path);
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn validate_timeout(value: u16) -> AppResult<()> {
    if !(MIN_TIMEOUT_SECONDS..=MAX_TIMEOUT_SECONDS).contains(&value) {
        return Err(field_error(
            "parser_engine.invalid_timeout",
            "超时时间必须在 5 到 120 秒之间",
            "config.timeoutSeconds",
        ));
    }
    Ok(())
}

fn field_error(code: &'static str, message: impl Into<String>, field: &'static str) -> AppErrorDto {
    AppErrorDto::new(code, message).with_field(field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_validation_allows_only_expected_binary_names() {
        let config = normalize_markitdown_config(MarkItDownConfig {
            executable_path: r"C:\Tools\markitdown.exe".into(),
            timeout_seconds: 30,
        })
        .expect("valid path");
        assert_eq!(config.executable_path, r"C:\Tools\markitdown.exe");

        let error = normalize_markitdown_config(MarkItDownConfig {
            executable_path: "powershell.exe".into(),
            timeout_seconds: 30,
        })
        .expect_err("arbitrary process must be rejected");
        assert_eq!(error.code, "parser_engine.invalid_executable");

        let mineru_kit = normalize_mineru_config(MinerUConfig {
            mode: MinerUInvocationMode::Local,
            executable_path: r"C:\Tools\mineru-kit.exe".into(),
            api_base_url: MinerUConfig::default().api_base_url,
            tier: MinerUTier::Basic,
            timeout_seconds: 30,
        })
        .expect("valid MinerU kit path");
        assert_eq!(mineru_kit.executable_path, r"C:\Tools\mineru-kit.exe");
    }

    #[test]
    fn mineru_api_url_normalizes_v4_endpoints_and_rejects_unsafe_urls() {
        for (input, expected) in [
            ("https://mineru.example.com/", "https://mineru.example.com"),
            ("https://mineru.net", "https://mineru.net"),
            ("https://mineru.net/api/v4", "https://mineru.net"),
            ("https://mineru.net/api/v4/", "https://mineru.net"),
            (
                "https://mineru.net/api/v4/extract/task",
                "https://mineru.net",
            ),
            (
                "https://mineru.net/api/v4/extract/task/",
                "https://mineru.net",
            ),
            (
                "https://mineru.net/api/v4/extract/task/batch",
                "https://mineru.net",
            ),
            (
                "https://mineru.net/api/v4/file-urls/batch",
                "https://mineru.net",
            ),
            (
                "https://mineru.net/api/v4/extract-results/batch",
                "https://mineru.net",
            ),
            (
                "https://proxy.example.com/mineru/api/v4/extract/task",
                "https://proxy.example.com/mineru",
            ),
        ] {
            let config = normalize_mineru_config(MinerUConfig {
                mode: MinerUInvocationMode::Api,
                executable_path: "mineru".into(),
                api_base_url: input.into(),
                tier: MinerUTier::Standard,
                timeout_seconds: 30,
            })
            .unwrap_or_else(|error| panic!("{input} should be valid: {}", error.message));
            assert_eq!(config.api_base_url, expected, "for input {input}");
        }

        assert!(is_explicit_mineru_v4_url("https://mineru.net"));
        assert!(is_explicit_mineru_v4_url(
            "https://proxy.example.com/api/v4/extract/task"
        ));
        assert!(!is_explicit_mineru_v4_url("http://127.0.0.1:8000"));

        for invalid in [
            "ftp://mineru.example.com",
            "https://key@mineru.example.com",
            "https://mineru.example.com?key=value",
            "https://mineru.example.com/api/v4#frag",
        ] {
            assert!(
                normalize_mineru_config(MinerUConfig {
                    mode: MinerUInvocationMode::Api,
                    executable_path: "mineru".into(),
                    api_base_url: invalid.into(),
                    tier: MinerUTier::Standard,
                    timeout_seconds: 30,
                })
                .is_err(),
                "{invalid} should be rejected"
            );
        }
    }

    #[test]
    fn timeout_and_api_key_have_hard_bounds() {
        assert!(
            normalize_markitdown_config(MarkItDownConfig {
                executable_path: "markitdown".into(),
                timeout_seconds: 4,
            })
            .is_err()
        );
        assert!(validate_api_key(&"a".repeat(MAX_PARSER_SECRET_BYTES + 1)).is_err());
        assert!(validate_api_key("valid-api-key").is_ok());
    }
}
