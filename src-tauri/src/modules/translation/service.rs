use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{SecondsFormat, Utc};
use hmac::{Hmac, Mac};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, TryAcquireError};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::translation_repository::{
    TranslationCredentialBundle, TranslationProviderCredentials, TranslationRepository,
};
use crate::modules::translation::domain::{
    DEFAULT_TARGET_LANGUAGE, TestTranslationProviderRequest, TranslateTextRequest,
    TranslationCredentialField, TranslationProviderKind, TranslationProviderTestResult,
    TranslationProviderTestStatus, TranslationResult, TranslationSettings,
    UpdateTranslationPreferencesRequest, UpdateTranslationProviderRequest, provider_capabilities,
};

const TENCENT_ENDPOINT: &str = "https://tmt.tencentcloudapi.com/";
const BAIDU_ENDPOINT: &str = "https://fanyi-api.baidu.com/api/trans/vip/translate";
const YOUDAO_ENDPOINT: &str = "https://openapi.youdao.com/api";
const TRANSLATION_TEST_TEXT: &str = "Hello.";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_ACTIVE_TRANSLATIONS: usize = 2;

type AdapterFuture<'a> =
    Pin<Box<dyn Future<Output = Result<AdapterTranslation, AdapterError>> + Send + 'a>>;

struct TranslationCall<'a> {
    credentials: &'a TranslationCredentialBundle,
    text: &'a str,
    source_language: &'a str,
    target_language: &'a str,
    timeout: Duration,
    cancellation: &'a CancellationToken,
}

#[derive(Debug)]
struct AdapterTranslation {
    source_language: String,
    translated_text: String,
}

#[derive(Debug, Clone)]
struct AdapterError {
    status: TranslationProviderTestStatus,
    message: String,
    retryable: bool,
}

impl AdapterError {
    fn new(status: TranslationProviderTestStatus, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            retryable: matches!(
                status,
                TranslationProviderTestStatus::Timeout | TranslationProviderTestStatus::Unavailable
            ),
        }
    }

    fn to_app_error(&self) -> AppErrorDto {
        let code = match self.status {
            TranslationProviderTestStatus::AuthenticationFailed => {
                "translation.authentication_failed"
            }
            TranslationProviderTestStatus::QuotaExceeded => "translation.quota_exceeded",
            TranslationProviderTestStatus::Timeout => "translation.timeout",
            TranslationProviderTestStatus::UnsupportedLanguage => {
                "translation.unsupported_language"
            }
            TranslationProviderTestStatus::Unavailable
            | TranslationProviderTestStatus::Untested
            | TranslationProviderTestStatus::Success => "translation.service_unavailable",
        };
        let error = AppErrorDto::new(code, self.message.clone());
        if self.retryable {
            error.retryable()
        } else {
            error
        }
    }
}

impl From<AppErrorDto> for AdapterError {
    fn from(error: AppErrorDto) -> Self {
        Self::new(
            TranslationProviderTestStatus::AuthenticationFailed,
            error.message,
        )
    }
}

trait TranslationProviderAdapter: Send + Sync {
    fn provider(&self) -> TranslationProviderKind;
    fn translate<'a>(&'a self, call: TranslationCall<'a>) -> AdapterFuture<'a>;
}

struct TencentAdapter {
    client: Client,
}

struct BaiduAdapter {
    client: Client,
}

struct YoudaoAdapter {
    client: Client,
}

struct AliyunAdapter {
    client: Client,
}

impl TranslationProviderAdapter for TencentAdapter {
    fn provider(&self) -> TranslationProviderKind {
        TranslationProviderKind::Tencent
    }

    fn translate<'a>(&'a self, call: TranslationCall<'a>) -> AdapterFuture<'a> {
        Box::pin(async move {
            let secret_id = call
                .credentials
                .value(TranslationCredentialField::SecretId)?;
            let secret_key = call
                .credentials
                .value(TranslationCredentialField::SecretKey)?;
            let region = call.credentials.value(TranslationCredentialField::Region)?;
            let source = provider_language(self.provider(), call.source_language)?;
            let target = provider_language(self.provider(), call.target_language)?;
            let payload = serde_json::to_string(&json!({
                "SourceText": call.text,
                "Source": source,
                "Target": target,
                "ProjectId": 0
            }))
            .map_err(|_| unavailable("无法构造腾讯翻译请求"))?;
            let timestamp = Utc::now().timestamp();
            let authorization = tencent_authorization(secret_id, secret_key, timestamp, &payload)?;
            let request = self
                .client
                .post(TENCENT_ENDPOINT)
                .header("Authorization", authorization)
                .header("Content-Type", "application/json; charset=utf-8")
                .header("Host", "tmt.tencentcloudapi.com")
                .header("X-TC-Action", "TextTranslate")
                .header("X-TC-Timestamp", timestamp.to_string())
                .header("X-TC-Version", "2018-03-21")
                .header("X-TC-Region", region)
                .body(payload);
            let (status, body) = request_json(request, call.timeout, call.cancellation).await?;
            if !status.is_success() {
                return Err(http_error(status));
            }
            if let Some(error) = body.pointer("/Response/Error") {
                let code = error
                    .get("Code")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let message = error
                    .get("Message")
                    .and_then(Value::as_str)
                    .unwrap_or("腾讯翻译调用失败");
                return Err(classify_tencent_error(code, message));
            }
            let translated_text = body
                .pointer("/Response/TargetText")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| unavailable("腾讯翻译返回格式无效"))?;
            let detected_source = body
                .pointer("/Response/Source")
                .and_then(Value::as_str)
                .and_then(|value| canonical_language(self.provider(), value))
                .unwrap_or_else(|| call.source_language.to_string());
            Ok(AdapterTranslation {
                source_language: detected_source,
                translated_text: translated_text.to_string(),
            })
        })
    }
}

impl TranslationProviderAdapter for BaiduAdapter {
    fn provider(&self) -> TranslationProviderKind {
        TranslationProviderKind::Baidu
    }

    fn translate<'a>(&'a self, call: TranslationCall<'a>) -> AdapterFuture<'a> {
        Box::pin(async move {
            let app_id = call.credentials.value(TranslationCredentialField::AppId)?;
            let secret_key = call
                .credentials
                .value(TranslationCredentialField::SecretKey)?;
            let source = provider_language(self.provider(), call.source_language)?;
            let target = provider_language(self.provider(), call.target_language)?;
            let salt = Uuid::new_v4().simple().to_string();
            let sign = format!(
                "{:x}",
                md5::compute(format!("{app_id}{}{salt}{secret_key}", call.text))
            );
            let request = self.client.post(BAIDU_ENDPOINT).form(&[
                ("q", call.text),
                ("from", source),
                ("to", target),
                ("appid", app_id),
                ("salt", salt.as_str()),
                ("sign", sign.as_str()),
            ]);
            let (status, body) = request_json(request, call.timeout, call.cancellation).await?;
            if !status.is_success() {
                return Err(http_error(status));
            }
            if let Some(code) = body.get("error_code").and_then(Value::as_str) {
                let message = body
                    .get("error_msg")
                    .and_then(Value::as_str)
                    .unwrap_or("百度翻译调用失败");
                return Err(classify_baidu_error(code, message));
            }
            let translated_text = body
                .get("trans_result")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("dst").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| unavailable("百度翻译返回格式无效"))?;
            let detected_source = body
                .get("from")
                .and_then(Value::as_str)
                .and_then(|value| canonical_language(self.provider(), value))
                .unwrap_or_else(|| call.source_language.to_string());
            Ok(AdapterTranslation {
                source_language: detected_source,
                translated_text,
            })
        })
    }
}

impl TranslationProviderAdapter for YoudaoAdapter {
    fn provider(&self) -> TranslationProviderKind {
        TranslationProviderKind::Youdao
    }

    fn translate<'a>(&'a self, call: TranslationCall<'a>) -> AdapterFuture<'a> {
        Box::pin(async move {
            let app_id = call.credentials.value(TranslationCredentialField::AppId)?;
            let app_key = call.credentials.value(TranslationCredentialField::AppKey)?;
            let source = provider_language(self.provider(), call.source_language)?;
            let target = provider_language(self.provider(), call.target_language)?;
            let salt = Uuid::new_v4().simple().to_string();
            let curtime = Utc::now().timestamp().to_string();
            let sign_input = youdao_sign_input(call.text);
            let sign =
                sha256_hex(format!("{app_id}{sign_input}{salt}{curtime}{app_key}").as_bytes());
            let request = self.client.post(YOUDAO_ENDPOINT).form(&[
                ("q", call.text),
                ("from", source),
                ("to", target),
                ("appKey", app_id),
                ("salt", salt.as_str()),
                ("sign", sign.as_str()),
                ("signType", "v3"),
                ("curtime", curtime.as_str()),
            ]);
            let (status, body) = request_json(request, call.timeout, call.cancellation).await?;
            if !status.is_success() {
                return Err(http_error(status));
            }
            let error_code = body
                .get("errorCode")
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| value.to_string())
                })
                .unwrap_or_else(|| "0".to_string());
            if error_code != "0" {
                return Err(classify_youdao_error(&error_code));
            }
            let translated_text = body
                .get("translation")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| unavailable("有道翻译返回格式无效"))?;
            let detected_source = body
                .get("l")
                .and_then(Value::as_str)
                .and_then(|value| value.split('2').next())
                .and_then(|value| canonical_language(self.provider(), value))
                .unwrap_or_else(|| call.source_language.to_string());
            Ok(AdapterTranslation {
                source_language: detected_source,
                translated_text,
            })
        })
    }
}

impl TranslationProviderAdapter for AliyunAdapter {
    fn provider(&self) -> TranslationProviderKind {
        TranslationProviderKind::Aliyun
    }

    fn translate<'a>(&'a self, call: TranslationCall<'a>) -> AdapterFuture<'a> {
        Box::pin(async move {
            let access_key_id = call
                .credentials
                .value(TranslationCredentialField::AccessKeyId)?;
            let access_key_secret = call
                .credentials
                .value(TranslationCredentialField::AccessKeySecret)?;
            let region = call.credentials.value(TranslationCredentialField::Region)?;
            let source = provider_language(self.provider(), call.source_language)?;
            let target = provider_language(self.provider(), call.target_language)?;
            let mut parameters = BTreeMap::from([
                ("AccessKeyId".to_string(), access_key_id.to_string()),
                ("Action".to_string(), "TranslateGeneral".to_string()),
                ("Format".to_string(), "JSON".to_string()),
                ("FormatType".to_string(), "text".to_string()),
                ("Scene".to_string(), "general".to_string()),
                ("SignatureMethod".to_string(), "HMAC-SHA1".to_string()),
                ("SignatureNonce".to_string(), Uuid::new_v4().to_string()),
                ("SignatureVersion".to_string(), "1.0".to_string()),
                ("SourceLanguage".to_string(), source.to_string()),
                ("SourceText".to_string(), call.text.to_string()),
                ("TargetLanguage".to_string(), target.to_string()),
                (
                    "Timestamp".to_string(),
                    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
                ),
                ("Version".to_string(), "2018-10-12".to_string()),
            ]);
            let signature = aliyun_signature(&parameters, access_key_secret)?;
            parameters.insert("Signature".to_string(), signature);
            let endpoint = format!("https://mt.{region}.aliyuncs.com/");
            let request = self.client.post(endpoint).form(&parameters);
            let (status, body) = request_json(request, call.timeout, call.cancellation).await?;
            if !status.is_success() {
                return Err(http_error(status));
            }
            let response_body = body.get("TranslateGeneralResponse").unwrap_or(&body);
            let code = response_body
                .get("Code")
                .and_then(|value| {
                    value
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| value.as_i64().map(|v| v.to_string()))
                })
                .unwrap_or_else(|| "200".to_string());
            if code != "200" {
                let message = response_body
                    .get("Message")
                    .and_then(Value::as_str)
                    .unwrap_or("阿里云翻译调用失败");
                return Err(classify_aliyun_error(&code, message));
            }
            let translated_text = response_body
                .pointer("/Data/Translated")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| unavailable("阿里云翻译返回格式无效"))?;
            let detected_source = response_body
                .pointer("/Data/DetectedLanguage")
                .and_then(Value::as_str)
                .and_then(|value| canonical_language(self.provider(), value))
                .unwrap_or_else(|| call.source_language.to_string());
            Ok(AdapterTranslation {
                source_language: detected_source,
                translated_text: translated_text.to_string(),
            })
        })
    }
}

pub struct TranslationService {
    repository: TranslationRepository,
    adapters: HashMap<TranslationProviderKind, Arc<dyn TranslationProviderAdapter>>,
    slots: Arc<Semaphore>,
    cancellation: CancellationToken,
}

impl TranslationService {
    pub fn new(repository: TranslationRepository) -> AppResult<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("tools-desktop/0.1")
            .build()
            .map_err(|_| {
                AppErrorDto::new(
                    "translation.client_initialization_failed",
                    "无法初始化翻译客户端",
                )
            })?;
        let adapters: [Arc<dyn TranslationProviderAdapter>; 4] = [
            Arc::new(TencentAdapter {
                client: client.clone(),
            }),
            Arc::new(BaiduAdapter {
                client: client.clone(),
            }),
            Arc::new(YoudaoAdapter {
                client: client.clone(),
            }),
            Arc::new(AliyunAdapter { client }),
        ];
        Ok(Self {
            repository,
            adapters: adapters
                .into_iter()
                .map(|adapter| (adapter.provider(), adapter))
                .collect(),
            slots: Arc::new(Semaphore::new(MAX_ACTIVE_TRANSLATIONS)),
            cancellation: CancellationToken::new(),
        })
    }

    pub(crate) async fn editor_credential(
        &self,
        provider: TranslationProviderKind,
        field: TranslationCredentialField,
    ) -> AppResult<String> {
        self.repository.editor_credential(provider, field).await
    }

    pub async fn get_settings(&self) -> AppResult<TranslationSettings> {
        self.repository.get_settings().await
    }

    pub async fn update_provider(
        &self,
        request: UpdateTranslationProviderRequest,
    ) -> AppResult<TranslationSettings> {
        self.repository.update_provider(&request).await
    }

    pub async fn update_preferences(
        &self,
        request: UpdateTranslationPreferencesRequest,
    ) -> AppResult<TranslationSettings> {
        self.repository.update_preferences(&request).await
    }

    pub async fn test_provider(
        &self,
        request: TestTranslationProviderRequest,
    ) -> AppResult<TranslationProviderTestResult> {
        self.repository.drafts.clear(request.provider);
        let settings = self.repository.get_settings().await?;
        let credentials = self
            .repository
            .credentials_with_changes(request.provider, false, &request.credential_changes)
            .await?;
        let started = Instant::now();
        let result = self
            .call_adapter(
                &credentials,
                TRANSLATION_TEST_TEXT,
                "en",
                DEFAULT_TARGET_LANGUAGE,
                Duration::from_millis(u64::from(settings.request_timeout_ms)),
            )
            .await;
        let latency_ms = elapsed_millis(started);
        let (status, error_message) = match result {
            Ok(_) => (TranslationProviderTestStatus::Success, None),
            Err(error) => (error.status, Some(error.message)),
        };
        if request.credential_changes.is_empty() {
            self.repository
                .record_provider_test(
                    request.provider,
                    status,
                    latency_ms,
                    error_message.as_deref(),
                )
                .await?;
        } else if status == TranslationProviderTestStatus::Success {
            self.repository.drafts.success(
                request.provider,
                &credentials.bundle.serialized()?,
                latency_ms,
            );
        }
        Ok(TranslationProviderTestResult {
            provider: request.provider,
            status,
            latency_ms,
            error_message,
        })
    }

    pub async fn translate(&self, request: TranslateTextRequest) -> AppResult<TranslationResult> {
        let text = request.text.trim();
        if text.is_empty() {
            return Err(
                AppErrorDto::new("translation.text_required", "请输入需要翻译的原文")
                    .with_field("text"),
            );
        }
        let settings = self.repository.get_settings().await?;
        let requested_config = settings
            .providers
            .iter()
            .find(|provider| provider.provider == request.provider)
            .ok_or_else(|| AppErrorDto::new("translation.provider_missing", "翻译供应商不存在"))?;
        if !requested_config.is_eligible() {
            return Err(AppErrorDto::new(
                "translation.provider_not_ready",
                "所选翻译供应商尚未启用或未通过测试",
            ));
        }

        let mut candidates = vec![request.provider];
        if settings.fallback_enabled {
            candidates.extend(
                settings
                    .providers
                    .iter()
                    .filter(|provider| {
                        provider.provider != request.provider && provider.is_eligible()
                    })
                    .map(|provider| provider.provider),
            );
        }
        let request_timeout = Duration::from_millis(u64::from(settings.request_timeout_ms));
        let deadline = Instant::now() + request_timeout;
        let mut primary_error: Option<AdapterError> = None;
        for (index, provider) in candidates.into_iter().enumerate() {
            let capabilities = provider_capabilities(provider);
            let text_length = text.chars().count();
            if !capabilities.supports_target(request.target_language.trim()) {
                let error = AdapterError::new(
                    TranslationProviderTestStatus::UnsupportedLanguage,
                    format!("{}不支持所选目标语言", provider.label()),
                );
                if index == 0 {
                    primary_error = Some(error.clone());
                }
                continue;
            }
            if text_length > capabilities.max_text_length as usize {
                let error = AdapterError::new(
                    TranslationProviderTestStatus::UnsupportedLanguage,
                    format!(
                        "原文超过{}的单次最大长度 {} 个字符",
                        provider.label(),
                        capabilities.max_text_length
                    ),
                );
                if index == 0 {
                    primary_error = Some(error.clone());
                }
                continue;
            }
            let source = if settings.auto_detect_source && capabilities.supports_auto_detect {
                "auto"
            } else {
                inferred_source_language(text)
            };
            let credentials = match self.repository.provider_credentials(provider, true).await {
                Ok(credentials) => credentials,
                Err(error) => {
                    let adapter_error = AdapterError::new(
                        TranslationProviderTestStatus::AuthenticationFailed,
                        error.message,
                    );
                    if index == 0 {
                        primary_error = Some(adapter_error.clone());
                    }
                    continue;
                }
            };
            let started = Instant::now();
            let remaining = deadline.saturating_duration_since(started);
            if remaining.is_zero() {
                let error =
                    AdapterError::new(TranslationProviderTestStatus::Timeout, "翻译接口请求超时");
                if index == 0 {
                    primary_error = Some(error);
                }
                break;
            }
            match self
                .call_adapter(
                    &credentials,
                    text,
                    source,
                    request.target_language.trim(),
                    remaining,
                )
                .await
            {
                Ok(output) => {
                    return Ok(TranslationResult {
                        provider,
                        source_language: output.source_language,
                        target_language: request.target_language.trim().to_string(),
                        translated_text: output.translated_text,
                        latency_ms: elapsed_millis(started),
                        fallback_used: index > 0,
                    });
                }
                Err(error) => {
                    if index == 0 {
                        primary_error = Some(error);
                    }
                }
            }
        }
        Err(primary_error
            .unwrap_or_else(|| unavailable("没有可用的翻译供应商"))
            .to_app_error())
    }

    async fn call_adapter(
        &self,
        credentials: &TranslationProviderCredentials,
        text: &str,
        source_language: &str,
        target_language: &str,
        timeout: Duration,
    ) -> Result<AdapterTranslation, AdapterError> {
        let _permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(capacity_error)?;
        let adapter = self
            .adapters
            .get(&credentials.provider)
            .ok_or_else(|| unavailable("翻译供应商适配器不可用"))?;
        adapter
            .translate(TranslationCall {
                credentials: &credentials.bundle,
                text,
                source_language,
                target_language,
                timeout,
                cancellation: &self.cancellation,
            })
            .await
    }

    pub fn shutdown(&self) {
        self.cancellation.cancel();
        self.slots.close();
    }
}

async fn request_json(
    request: RequestBuilder,
    timeout: Duration,
    cancellation: &CancellationToken,
) -> Result<(StatusCode, Value), AdapterError> {
    let operation = async move {
        let mut response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                AdapterError::new(TranslationProviderTestStatus::Timeout, "翻译接口请求超时")
            } else {
                unavailable("无法连接翻译服务")
            }
        })?;
        let status = response.status();
        if response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
        {
            return Err(unavailable("翻译服务响应超过大小限制"));
        }
        let mut raw = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| unavailable("无法读取翻译服务响应"))?
        {
            if raw.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(unavailable("翻译服务响应超过大小限制"));
            }
            raw.extend_from_slice(&chunk);
        }
        let body =
            serde_json::from_slice(&raw).map_err(|_| unavailable("翻译服务返回了无效 JSON"))?;
        Ok((status, body))
    };
    tokio::select! {
        _ = cancellation.cancelled() => Err(unavailable("翻译请求已取消")),
        result = tokio::time::timeout(timeout, operation) => result.map_err(|_| {
            AdapterError::new(TranslationProviderTestStatus::Timeout, "翻译接口请求超时")
        })?,
    }
}

fn provider_language(
    provider: TranslationProviderKind,
    canonical: &str,
) -> Result<&'static str, AdapterError> {
    let code = match (provider, canonical) {
        (_, "auto") => "auto",
        (TranslationProviderKind::Tencent, "zh-Hans") => "zh",
        (TranslationProviderKind::Tencent, "zh-Hant") => "zh-TW",
        (TranslationProviderKind::Baidu, "zh-Hans") => "zh",
        (TranslationProviderKind::Baidu, "zh-Hant") => "cht",
        (TranslationProviderKind::Baidu, "ja") => "jp",
        (TranslationProviderKind::Baidu, "ko") => "kor",
        (TranslationProviderKind::Baidu, "fr") => "fra",
        (TranslationProviderKind::Baidu, "es") => "spa",
        (TranslationProviderKind::Baidu, "vi") => "vie",
        (TranslationProviderKind::Baidu, "ar") => "ara",
        (TranslationProviderKind::Youdao, "zh-Hans") => "zh-CHS",
        (TranslationProviderKind::Youdao, "zh-Hant") => "zh-CHT",
        (TranslationProviderKind::Aliyun, "zh-Hans") => "zh",
        (TranslationProviderKind::Aliyun, "zh-Hant") => "zh-tw",
        (_, "en") => "en",
        (_, "ja") => "ja",
        (_, "ko") => "ko",
        (_, "fr") => "fr",
        (_, "de") => "de",
        (_, "es") => "es",
        (_, "ru") => "ru",
        (_, "pt") => "pt",
        (_, "it") => "it",
        (_, "tr") => "tr",
        (_, "vi") => "vi",
        (_, "id") => "id",
        (_, "ms") => "ms",
        (_, "th") => "th",
        (_, "ar") => "ar",
        _ => {
            return Err(AdapterError::new(
                TranslationProviderTestStatus::UnsupportedLanguage,
                "翻译供应商不支持所选语言",
            ));
        }
    };
    Ok(code)
}

fn canonical_language(provider: TranslationProviderKind, value: &str) -> Option<String> {
    let canonical = match (provider, value) {
        (_, "auto") => "auto",
        (TranslationProviderKind::Tencent, "zh")
        | (TranslationProviderKind::Baidu, "zh")
        | (TranslationProviderKind::Aliyun, "zh")
        | (TranslationProviderKind::Youdao, "zh-CHS") => "zh-Hans",
        (TranslationProviderKind::Tencent, "zh-TW")
        | (TranslationProviderKind::Baidu, "cht")
        | (TranslationProviderKind::Aliyun, "zh-tw")
        | (TranslationProviderKind::Youdao, "zh-CHT") => "zh-Hant",
        (TranslationProviderKind::Baidu, "jp") => "ja",
        (TranslationProviderKind::Baidu, "kor") => "ko",
        (TranslationProviderKind::Baidu, "fra") => "fr",
        (TranslationProviderKind::Baidu, "spa") => "es",
        (TranslationProviderKind::Baidu, "vie") => "vi",
        (TranslationProviderKind::Baidu, "ara") => "ar",
        (
            _,
            code @ ("en" | "ja" | "ko" | "fr" | "de" | "es" | "ru" | "pt" | "it" | "tr" | "vi"
            | "id" | "ms" | "th" | "ar"),
        ) => code,
        _ => return None,
    };
    Some(canonical.to_string())
}

fn inferred_source_language(text: &str) -> &'static str {
    if text
        .chars()
        .any(|character| ('\u{3040}'..='\u{30ff}').contains(&character))
    {
        "ja"
    } else if text
        .chars()
        .any(|character| ('\u{ac00}'..='\u{d7af}').contains(&character))
    {
        "ko"
    } else if text
        .chars()
        .any(|character| ('\u{4e00}'..='\u{9fff}').contains(&character))
    {
        "zh-Hans"
    } else if text
        .chars()
        .any(|character| ('\u{0400}'..='\u{04ff}').contains(&character))
    {
        "ru"
    } else if text
        .chars()
        .any(|character| ('\u{0600}'..='\u{06ff}').contains(&character))
    {
        "ar"
    } else if text
        .chars()
        .any(|character| ('\u{0e00}'..='\u{0e7f}').contains(&character))
    {
        "th"
    } else {
        "en"
    }
}

fn tencent_authorization(
    secret_id: &str,
    secret_key: &str,
    timestamp: i64,
    payload: &str,
) -> Result<String, AdapterError> {
    let date = chrono::DateTime::from_timestamp(timestamp, 0)
        .ok_or_else(|| unavailable("无法生成腾讯翻译签名时间"))?
        .format("%Y-%m-%d")
        .to_string();
    let canonical_request = format!(
        "POST\n/\n\ncontent-type:application/json; charset=utf-8\nhost:tmt.tencentcloudapi.com\n\ncontent-type;host\n{}",
        sha256_hex(payload.as_bytes())
    );
    let scope = format!("{date}/tmt/tc3_request");
    let string_to_sign = format!(
        "TC3-HMAC-SHA256\n{timestamp}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let secret_date = hmac_sha256(format!("TC3{secret_key}").as_bytes(), date.as_bytes())?;
    let secret_service = hmac_sha256(&secret_date, b"tmt")?;
    let secret_signing = hmac_sha256(&secret_service, b"tc3_request")?;
    let signature = hex_lower(&hmac_sha256(&secret_signing, string_to_sign.as_bytes())?);
    Ok(format!(
        "TC3-HMAC-SHA256 Credential={secret_id}/{scope}, SignedHeaders=content-type;host, Signature={signature}"
    ))
}

fn aliyun_signature(
    parameters: &BTreeMap<String, String>,
    access_key_secret: &str,
) -> Result<String, AdapterError> {
    let canonical = parameters
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    let string_to_sign = format!("POST&%2F&{}", percent_encode(&canonical));
    let mut mac = Hmac::<Sha1>::new_from_slice(format!("{access_key_secret}&").as_bytes())
        .map_err(|_| unavailable("无法生成阿里云翻译签名"))?;
    mac.update(string_to_sign.as_bytes());
    Ok(BASE64.encode(mac.finalize().into_bytes()))
}

fn youdao_sign_input(text: &str) -> String {
    let characters = text.chars().collect::<Vec<_>>();
    if characters.len() <= 20 {
        return text.to_string();
    }
    format!(
        "{}{}{}",
        characters[..10].iter().collect::<String>(),
        characters.len(),
        characters[characters.len() - 10..]
            .iter()
            .collect::<String>()
    )
}

fn hmac_sha256(key: &[u8], value: &[u8]) -> Result<Vec<u8>, AdapterError> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key).map_err(|_| unavailable("无法生成腾讯翻译签名"))?;
    mac.update(value);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn sha256_hex(value: &[u8]) -> String {
    hex_lower(&Sha256::digest(value))
}

fn hex_lower(value: &[u8]) -> String {
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn classify_tencent_error(code: &str, message: &str) -> AdapterError {
    let normalized = code.to_ascii_lowercase();
    if normalized.contains("auth")
        || normalized.contains("credential")
        || normalized.contains("signature")
        || normalized.contains("unauthorized")
    {
        AdapterError::new(
            TranslationProviderTestStatus::AuthenticationFailed,
            "腾讯翻译鉴权失败，请检查 SecretId 和 SecretKey",
        )
    } else if normalized.contains("limit")
        || normalized.contains("quota")
        || normalized.contains("balance")
        || normalized.contains("nofreeamount")
        || normalized.contains("resourceinsufficient")
    {
        AdapterError::new(
            TranslationProviderTestStatus::QuotaExceeded,
            "腾讯翻译余额或配额不足",
        )
    } else if normalized.contains("language") || normalized.contains("lang") {
        AdapterError::new(
            TranslationProviderTestStatus::UnsupportedLanguage,
            "腾讯翻译不支持该语言方向",
        )
    } else {
        AdapterError::new(
            TranslationProviderTestStatus::Unavailable,
            safe_provider_message("腾讯翻译服务不可用", message),
        )
    }
}

fn classify_baidu_error(code: &str, message: &str) -> AdapterError {
    match code {
        "52001" => AdapterError::new(
            TranslationProviderTestStatus::Timeout,
            "百度翻译接口请求超时",
        ),
        "52003" | "54001" | "58003" | "90107" => AdapterError::new(
            TranslationProviderTestStatus::AuthenticationFailed,
            "百度翻译鉴权失败，请检查 APP ID 和 Secret Key",
        ),
        "54003" | "54004" | "59004" => AdapterError::new(
            TranslationProviderTestStatus::QuotaExceeded,
            "百度翻译余额、配额或请求频率已达上限",
        ),
        "58001" => AdapterError::new(
            TranslationProviderTestStatus::UnsupportedLanguage,
            "百度翻译不支持该语言方向",
        ),
        _ => AdapterError::new(
            TranslationProviderTestStatus::Unavailable,
            safe_provider_message("百度翻译服务不可用", message),
        ),
    }
}

fn classify_youdao_error(code: &str) -> AdapterError {
    match code {
        "108" | "202" | "203" | "301" | "401" => AdapterError::new(
            TranslationProviderTestStatus::AuthenticationFailed,
            "有道翻译鉴权失败，请检查应用 ID 和应用密钥",
        ),
        "207" | "411" | "412" => AdapterError::new(
            TranslationProviderTestStatus::QuotaExceeded,
            "有道翻译余额、配额或请求频率已达上限",
        ),
        "110" => AdapterError::new(
            TranslationProviderTestStatus::UnsupportedLanguage,
            "有道翻译不支持该语言方向",
        ),
        _ => AdapterError::new(
            TranslationProviderTestStatus::Unavailable,
            format!("有道翻译服务不可用（错误码 {code}）"),
        ),
    }
}

fn classify_aliyun_error(code: &str, message: &str) -> AdapterError {
    match code {
        "10001" => {
            return AdapterError::new(
                TranslationProviderTestStatus::Timeout,
                "阿里云翻译接口请求超时",
            );
        }
        "10005" | "10006" => {
            return AdapterError::new(
                TranslationProviderTestStatus::UnsupportedLanguage,
                "阿里云翻译不支持该语言方向",
            );
        }
        "10009" | "10010" | "10011" => {
            return AdapterError::new(
                TranslationProviderTestStatus::AuthenticationFailed,
                "阿里云翻译鉴权失败或账号未开通服务",
            );
        }
        "10013" => {
            return AdapterError::new(
                TranslationProviderTestStatus::QuotaExceeded,
                "阿里云翻译账号欠费或配额不足",
            );
        }
        _ => {}
    }
    let normalized = format!("{code} {message}").to_ascii_lowercase();
    if normalized.contains("accesskey")
        || normalized.contains("signature")
        || normalized.contains("forbidden")
        || normalized.contains("unauthorized")
    {
        AdapterError::new(
            TranslationProviderTestStatus::AuthenticationFailed,
            "阿里云翻译鉴权失败，请检查 AccessKey",
        )
    } else if normalized.contains("quota")
        || normalized.contains("throttl")
        || normalized.contains("flowcontrol")
        || normalized.contains("balance")
    {
        AdapterError::new(
            TranslationProviderTestStatus::QuotaExceeded,
            "阿里云翻译余额、配额或请求频率已达上限",
        )
    } else if normalized.contains("language") {
        AdapterError::new(
            TranslationProviderTestStatus::UnsupportedLanguage,
            "阿里云翻译不支持该语言方向",
        )
    } else {
        AdapterError::new(
            TranslationProviderTestStatus::Unavailable,
            safe_provider_message("阿里云翻译服务不可用", message),
        )
    }
}

fn http_error(status: StatusCode) -> AdapterError {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => AdapterError::new(
            TranslationProviderTestStatus::AuthenticationFailed,
            "翻译接口鉴权失败",
        ),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::PAYMENT_REQUIRED => AdapterError::new(
            TranslationProviderTestStatus::QuotaExceeded,
            "翻译接口余额、配额或请求频率已达上限",
        ),
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => {
            AdapterError::new(TranslationProviderTestStatus::Timeout, "翻译接口请求超时")
        }
        _ => unavailable("翻译服务暂时不可用"),
    }
}

fn unavailable(message: impl Into<String>) -> AdapterError {
    AdapterError::new(TranslationProviderTestStatus::Unavailable, message)
}

fn capacity_error(error: TryAcquireError) -> AdapterError {
    match error {
        TryAcquireError::NoPermits => unavailable("翻译任务繁忙，请稍后重试"),
        TryAcquireError::Closed => unavailable("翻译服务正在关闭"),
    }
}

fn safe_provider_message(fallback: &str, message: &str) -> String {
    let message = message.trim();
    if message.is_empty() || message.len() > 256 {
        fallback.to_string()
    } else {
        format!("{fallback}：{message}")
    }
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tests_unsaved_translation_then_enables_matching_credentials() {
        use crate::infrastructure::{database::Persistence, protection::TestDataProtector};
        struct Fixture;
        impl TranslationProviderAdapter for Fixture {
            fn provider(&self) -> TranslationProviderKind {
                TranslationProviderKind::Tencent
            }
            fn translate<'a>(&'a self, call: TranslationCall<'a>) -> AdapterFuture<'a> {
                Box::pin(async move {
                    assert_eq!(
                        call.credentials
                            .value(TranslationCredentialField::SecretKey)?,
                        "draft-key"
                    );
                    assert_eq!(
                        call.credentials.value(TranslationCredentialField::Region)?,
                        "ap-guangzhou"
                    );
                    if call
                        .credentials
                        .value(TranslationCredentialField::SecretId)?
                        == "invalid"
                    {
                        return Err(unavailable("fixture"));
                    }
                    Ok(AdapterTranslation {
                        source_language: "en".into(),
                        translated_text: "测试".into(),
                    })
                })
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let db = Persistence::for_test(
            &dir.path().join("draft.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let mut service =
            TranslationService::new(TranslationRepository::from_persistence(&db)).unwrap();
        let provider = TranslationProviderKind::Tencent;
        service.adapters.insert(provider, Arc::new(Fixture));
        let draft = json!({"provider":"tencent","credentialChanges":[
            {"field":"secretId","valueChange":{"type":"replace","value":"draft-id"}},
            {"field":"secretKey","valueChange":{"type":"replace","value":"draft-key"}},
            {"field":"region","valueChange":{"type":"replace","value":"ap-guangzhou"}}
        ]});
        let result = service
            .test_provider(serde_json::from_value(draft.clone()).unwrap())
            .await
            .unwrap();
        assert_eq!(result.status, TranslationProviderTestStatus::Success);
        assert!(
            !service
                .get_settings()
                .await
                .unwrap()
                .providers
                .iter()
                .find(|p| p.provider == provider)
                .unwrap()
                .configured
        );
        let mut save = draft.clone();
        save["enabled"] = json!(false);
        service
            .update_provider(serde_json::from_value(save).unwrap())
            .await
            .unwrap();
        service
            .update_provider(UpdateTranslationProviderRequest {
                provider,
                enabled: true,
                credential_changes: vec![],
            })
            .await
            .unwrap();
        // A partial test reuses stored fields without saving the new ID.
        let mut partial = draft;
        partial["credentialChanges"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        partial["credentialChanges"][0]["valueChange"]["value"] = json!("new-id");
        service
            .test_provider(serde_json::from_value(partial.clone()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            service
                .editor_credential(provider, TranslationCredentialField::SecretId)
                .await
                .unwrap(),
            "draft-id"
        );
        let mut invalid = partial.clone();
        invalid["credentialChanges"][0]["valueChange"]["value"] = json!("invalid");
        let failed = service
            .test_provider(serde_json::from_value(invalid).unwrap())
            .await
            .unwrap();
        assert_eq!(failed.status, TranslationProviderTestStatus::Unavailable);
        let previous = service.get_settings().await.unwrap();
        assert!(
            previous
                .providers
                .iter()
                .find(|p| p.provider == provider)
                .unwrap()
                .is_eligible()
        );
        service
            .test_provider(serde_json::from_value(partial.clone()).unwrap())
            .await
            .unwrap();
        partial["credentialChanges"][0]["valueChange"]["value"] = json!("other-id");
        partial["enabled"] = json!(false);
        let changed = service
            .update_provider(serde_json::from_value(partial).unwrap())
            .await
            .unwrap();
        assert_eq!(
            changed
                .providers
                .iter()
                .find(|p| p.provider == provider)
                .unwrap()
                .test_status,
            TranslationProviderTestStatus::Untested
        );
    }

    #[test]
    fn youdao_v3_input_uses_first_and_last_ten_characters() {
        assert_eq!(youdao_sign_input("short text"), "short text");
        assert_eq!(
            youdao_sign_input("1234567890abcdefghijABCDEFGHIJ"),
            "123456789030ABCDEFGHIJ"
        );
    }

    #[test]
    fn aliyun_percent_encoding_uses_rfc3986_rules() {
        assert_eq!(
            percent_encode("a b+c/中文"),
            "a%20b%2Bc%2F%E4%B8%AD%E6%96%87"
        );
    }

    #[test]
    fn provider_error_codes_are_normalized() {
        assert_eq!(
            classify_baidu_error("54001", "Invalid Sign").status,
            TranslationProviderTestStatus::AuthenticationFailed
        );
        assert_eq!(
            classify_youdao_error("207").status,
            TranslationProviderTestStatus::QuotaExceeded
        );
        assert_eq!(
            classify_aliyun_error("UnsupportedLanguage", "language pair",).status,
            TranslationProviderTestStatus::UnsupportedLanguage
        );
    }

    #[test]
    fn tencent_signature_is_deterministic_for_fixed_input() {
        let first = tencent_authorization("id", "key", 1_700_000_000, "{}").expect("sign");
        let second = tencent_authorization("id", "key", 1_700_000_000, "{}").expect("sign");
        assert_eq!(first, second);
        assert!(first.starts_with("TC3-HMAC-SHA256 Credential=id/"));
    }
}
