use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const DEFAULT_TRANSLATION_TIMEOUT_MS: u32 = 10_000;
pub const MIN_TRANSLATION_TIMEOUT_MS: u32 = 1_000;
pub const MAX_TRANSLATION_TIMEOUT_MS: u32 = 60_000;
pub const DEFAULT_TARGET_LANGUAGE: &str = "zh-Hans";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TranslationProviderKind {
    Tencent,
    Baidu,
    Youdao,
    Aliyun,
}

impl TranslationProviderKind {
    pub const ALL: [Self; 4] = [Self::Tencent, Self::Baidu, Self::Youdao, Self::Aliyun];

    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Tencent => "tencent",
            Self::Baidu => "baidu",
            Self::Youdao => "youdao",
            Self::Aliyun => "aliyun",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "tencent" => Some(Self::Tencent),
            "baidu" => Some(Self::Baidu),
            "youdao" => Some(Self::Youdao),
            "aliyun" => Some(Self::Aliyun),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tencent => "腾讯翻译",
            Self::Baidu => "百度翻译",
            Self::Youdao => "有道翻译",
            Self::Aliyun => "阿里云翻译",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TranslationCredentialField {
    SecretId,
    SecretKey,
    AppId,
    AppKey,
    AccessKeyId,
    AccessKeySecret,
    Region,
}

impl TranslationCredentialField {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::SecretId => "secretId",
            Self::SecretKey => "secretKey",
            Self::AppId => "appId",
            Self::AppKey => "appKey",
            Self::AccessKeyId => "accessKeyId",
            Self::AccessKeySecret => "accessKeySecret",
            Self::Region => "region",
        }
    }

    pub fn label(self, provider: TranslationProviderKind) -> &'static str {
        match (provider, self) {
            (TranslationProviderKind::Tencent, Self::SecretId) => "SecretId",
            (TranslationProviderKind::Tencent, Self::SecretKey) => "SecretKey",
            (TranslationProviderKind::Tencent, Self::Region) => "Region",
            (TranslationProviderKind::Baidu, Self::AppId) => "APP ID",
            (TranslationProviderKind::Baidu, Self::SecretKey) => "Secret Key",
            (TranslationProviderKind::Youdao, Self::AppId) => "应用 ID",
            (TranslationProviderKind::Youdao, Self::AppKey) => "应用密钥",
            (TranslationProviderKind::Aliyun, Self::AccessKeyId) => "AccessKey ID",
            (TranslationProviderKind::Aliyun, Self::AccessKeySecret) => "AccessKey Secret",
            (TranslationProviderKind::Aliyun, Self::Region) => "Region",
            _ => "凭证",
        }
    }
}

pub fn required_credential_fields(
    provider: TranslationProviderKind,
) -> &'static [TranslationCredentialField] {
    use TranslationCredentialField::{
        AccessKeyId, AccessKeySecret, AppId, AppKey, Region, SecretId, SecretKey,
    };
    match provider {
        TranslationProviderKind::Tencent => &[SecretId, SecretKey, Region],
        TranslationProviderKind::Baidu => &[AppId, SecretKey],
        TranslationProviderKind::Youdao => &[AppId, AppKey],
        TranslationProviderKind::Aliyun => &[AccessKeyId, AccessKeySecret, Region],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TranslationProviderTestStatus {
    Untested,
    Success,
    AuthenticationFailed,
    QuotaExceeded,
    Timeout,
    UnsupportedLanguage,
    Unavailable,
}

impl TranslationProviderTestStatus {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Untested => "untested",
            Self::Success => "success",
            Self::AuthenticationFailed => "authenticationFailed",
            Self::QuotaExceeded => "quotaExceeded",
            Self::Timeout => "timeout",
            Self::UnsupportedLanguage => "unsupportedLanguage",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "untested" => Some(Self::Untested),
            "success" => Some(Self::Success),
            "authenticationFailed" => Some(Self::AuthenticationFailed),
            "quotaExceeded" => Some(Self::QuotaExceeded),
            "timeout" => Some(Self::Timeout),
            "unsupportedLanguage" => Some(Self::UnsupportedLanguage),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TranslationConfigurationStatus {
    Unconfigured,
    PendingTest,
    Ready,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranslationLanguage {
    pub code: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProviderCapabilities {
    pub supports_auto_detect: bool,
    pub source_languages: Vec<TranslationLanguage>,
    pub target_languages: Vec<TranslationLanguage>,
    pub max_text_length: u32,
}

impl TranslationProviderCapabilities {
    pub fn supports_target(&self, code: &str) -> bool {
        self.target_languages
            .iter()
            .any(|language| language.code == code)
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranslationCredentialFieldConfig {
    pub field: TranslationCredentialField,
    pub label: String,
    pub configured: bool,
    pub masked_value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProviderConfig {
    pub provider: TranslationProviderKind,
    pub enabled: bool,
    pub configured: bool,
    pub configuration_status: TranslationConfigurationStatus,
    pub credential_fields: Vec<TranslationCredentialFieldConfig>,
    pub capabilities: TranslationProviderCapabilities,
    pub test_status: TranslationProviderTestStatus,
    pub last_tested_at: Option<String>,
    pub last_test_latency_ms: Option<u64>,
    pub last_test_error: Option<String>,
    pub updated_at: String,
}

impl TranslationProviderConfig {
    pub fn is_eligible(&self) -> bool {
        self.configured
            && self.enabled
            && self.test_status == TranslationProviderTestStatus::Success
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranslationSettings {
    pub providers: Vec<TranslationProviderConfig>,
    pub default_provider: Option<TranslationProviderKind>,
    pub default_target_language: String,
    pub request_timeout_ms: u32,
    pub auto_detect_source: bool,
    pub fallback_enabled: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TranslationCredentialValueChange {
    Replace { value: String },
    Clear,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TranslationCredentialChange {
    pub field: TranslationCredentialField,
    pub value_change: TranslationCredentialValueChange,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateTranslationProviderRequest {
    pub provider: TranslationProviderKind,
    pub enabled: bool,
    pub credential_changes: Vec<TranslationCredentialChange>,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateTranslationPreferencesRequest {
    pub default_provider: Option<TranslationProviderKind>,
    pub default_target_language: String,
    pub request_timeout_ms: u32,
    pub auto_detect_source: bool,
    pub fallback_enabled: bool,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestTranslationProviderRequest {
    #[serde(default)]
    pub credential_changes: Vec<TranslationCredentialChange>,
    pub provider: TranslationProviderKind,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TranslateTextRequest {
    pub provider: TranslationProviderKind,
    pub target_language: String,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegenerateAiChatTranslationRequest {
    pub conversation_id: String,
    pub assistant_message_id: String,
    pub provider: TranslationProviderKind,
    pub target_language: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProviderTestResult {
    pub provider: TranslationProviderKind,
    pub status: TranslationProviderTestStatus,
    pub latency_ms: u64,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TranslationResult {
    pub provider: TranslationProviderKind,
    pub source_language: String,
    pub target_language: String,
    pub translated_text: String,
    pub latency_ms: u64,
    pub fallback_used: bool,
}

pub fn provider_capabilities(provider: TranslationProviderKind) -> TranslationProviderCapabilities {
    let codes: &[(&str, &str)] = match provider {
        TranslationProviderKind::Tencent => &[
            ("zh-Hans", "简体中文"),
            ("zh-Hant", "繁体中文"),
            ("en", "英语"),
            ("ja", "日语"),
            ("ko", "韩语"),
            ("fr", "法语"),
            ("de", "德语"),
            ("es", "西班牙语"),
            ("ru", "俄语"),
            ("pt", "葡萄牙语"),
            ("it", "意大利语"),
            ("tr", "土耳其语"),
            ("vi", "越南语"),
            ("id", "印度尼西亚语"),
            ("ms", "马来语"),
            ("th", "泰语"),
            ("ar", "阿拉伯语"),
        ],
        TranslationProviderKind::Baidu
        | TranslationProviderKind::Youdao
        | TranslationProviderKind::Aliyun => &[
            ("zh-Hans", "简体中文"),
            ("zh-Hant", "繁体中文"),
            ("en", "英语"),
            ("ja", "日语"),
            ("ko", "韩语"),
            ("fr", "法语"),
            ("de", "德语"),
            ("es", "西班牙语"),
            ("ru", "俄语"),
            ("pt", "葡萄牙语"),
            ("it", "意大利语"),
            ("tr", "土耳其语"),
            ("vi", "越南语"),
            ("id", "印度尼西亚语"),
            ("th", "泰语"),
            ("ar", "阿拉伯语"),
        ],
    };
    let languages = codes
        .iter()
        .map(|(code, label)| TranslationLanguage {
            code: (*code).to_string(),
            label: (*label).to_string(),
        })
        .collect::<Vec<_>>();
    let max_text_length = match provider {
        TranslationProviderKind::Tencent => 2_000,
        TranslationProviderKind::Baidu => 6_000,
        TranslationProviderKind::Youdao | TranslationProviderKind::Aliyun => 5_000,
    };
    TranslationProviderCapabilities {
        supports_auto_detect: true,
        source_languages: languages.clone(),
        target_languages: languages,
        max_text_length,
    }
}

pub fn configuration_status(
    configured: bool,
    status: TranslationProviderTestStatus,
) -> TranslationConfigurationStatus {
    if !configured {
        TranslationConfigurationStatus::Unconfigured
    } else {
        match status {
            TranslationProviderTestStatus::Untested => TranslationConfigurationStatus::PendingTest,
            TranslationProviderTestStatus::Success => TranslationConfigurationStatus::Ready,
            _ => TranslationConfigurationStatus::Error,
        }
    }
}

pub fn validate_preferences(request: &UpdateTranslationPreferencesRequest) -> AppResult<()> {
    if !(MIN_TRANSLATION_TIMEOUT_MS..=MAX_TRANSLATION_TIMEOUT_MS)
        .contains(&request.request_timeout_ms)
    {
        return Err(AppErrorDto::new(
            "translation.invalid_timeout",
            "翻译请求超时必须在 1000 到 60000 毫秒之间",
        )
        .with_field("requestTimeoutMs"));
    }
    let target = request.default_target_language.trim();
    if target.is_empty() || target.len() > 32 {
        return Err(
            AppErrorDto::new("translation.invalid_target_language", "默认目标语言无效")
                .with_field("defaultTargetLanguage"),
        );
    }
    Ok(())
}

pub fn validate_credential_value(
    provider: TranslationProviderKind,
    field: TranslationCredentialField,
    value: &str,
) -> AppResult<String> {
    if !required_credential_fields(provider).contains(&field) {
        return Err(AppErrorDto::new(
            "translation.invalid_credential_field",
            "该供应商不支持此凭证字段",
        )
        .with_field(field.as_storage_key()));
    }
    let value = value.trim();
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(AppErrorDto::new(
            "translation.invalid_credential",
            "凭证不能为空且长度不能超过 512 个字符",
        )
        .with_field(field.as_storage_key()));
    }
    if field == TranslationCredentialField::Region
        && !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(AppErrorDto::new(
            "translation.invalid_region",
            "Region 只能包含英文字母、数字和连字符",
        )
        .with_field(field.as_storage_key()));
    }
    Ok(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_exposes_required_credentials_and_bounded_capabilities() {
        for provider in TranslationProviderKind::ALL {
            assert!(!required_credential_fields(provider).is_empty());
            let capabilities = provider_capabilities(provider);
            assert!(capabilities.supports_auto_detect);
            assert!(capabilities.supports_target(DEFAULT_TARGET_LANGUAGE));
            assert!(capabilities.max_text_length > 0);
        }
    }

    #[test]
    fn invalid_region_is_rejected() {
        let error = validate_credential_value(
            TranslationProviderKind::Tencent,
            TranslationCredentialField::Region,
            "https://example.com",
        )
        .expect_err("URL is not a region");
        assert_eq!(error.code, "translation.invalid_region");
    }
}
