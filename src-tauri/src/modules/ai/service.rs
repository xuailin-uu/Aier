use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::{Client, Method, StatusCode};
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_repository::{AiModelUpdate, AiProviderCredentials, AiRepository};
use crate::modules::ai::domain::{
    AiApiFormat, AiModel, AiModelPurpose, AiProvider, AiProviderIdRequest, AiProviderTestResult,
    ApiKeyChange, CreateAiModelRequest, CreateAiProviderRequest, DeleteAiProviderPreview,
    DeleteAiProviderRequest, FetchAiModelsResponse, RemoteAiModel, ReorderAiModelsRequest,
    TextInvocationOptions, UpdateAiModelRequest, UpdateAiProviderRequest, build_text_request_body,
    normalize_provider_input, validate_model_input,
};

const MAX_CONCURRENT_AI_REQUESTS: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const DELETE_CONFIRMATION_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_MODEL_LIST_BYTES: usize = 2 * 1024 * 1024;
const MAX_TEST_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_REMOTE_MODELS: usize = 2_000;
const MAX_DELETE_CONFIRMATIONS: usize = 256;

struct DeleteConfirmation {
    provider_id: String,
    model_count: u32,
    created_at: Instant,
}

pub struct AiInvocationService {
    repository: AiRepository,
    client: Client,
    request_slots: Arc<Semaphore>,
    shutdown: CancellationToken,
    delete_confirmations: Mutex<HashMap<String, DeleteConfirmation>>,
}

pub type AiService = AiInvocationService;

struct PreparedTextInvocation {
    credentials: AiProviderCredentials,
    endpoint: String,
    body: Value,
    format: AiApiFormat,
    model: AiModel,
}

pub struct AiTextInvocationResult {
    pub model_config_id: String,
    pub model_id: String,
    pub text: String,
    pub latency_ms: u64,
}

impl AiInvocationService {
    pub fn new(repository: AiRepository) -> AppResult<Self> {
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("tools-desktop/0.1")
            .build()
            .map_err(|error| {
                tracing::error!(%error, "failed to build AI HTTP client");
                AppErrorDto::new("ai.client_unavailable", "无法初始化 AI 网络客户端")
            })?;
        Ok(Self {
            repository,
            client,
            request_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_AI_REQUESTS)),
            shutdown: CancellationToken::new(),
            delete_confirmations: Mutex::new(HashMap::new()),
        })
    }

    pub fn shutdown(&self) {
        self.request_slots.close();
        self.shutdown.cancel();
        self.delete_confirmations.lock().clear();
    }

    pub async fn list_providers(&self) -> AppResult<Vec<AiProvider>> {
        self.repository.list_providers().await
    }

    pub async fn create_provider(&self, request: CreateAiProviderRequest) -> AppResult<AiProvider> {
        let api_key = Zeroizing::new(request.api_key);
        let (name, base_url) =
            normalize_provider_input(&request.name, &request.base_url, Some(api_key.as_str()))?;
        self.repository
            .create_provider(&name, &base_url, request.api_format, api_key.as_str())
            .await
    }

    pub async fn update_provider(&self, request: UpdateAiProviderRequest) -> AppResult<AiProvider> {
        let replacement = match request.api_key_change {
            ApiKeyChange::Unchanged => None,
            ApiKeyChange::Replace { value } => Some(Zeroizing::new(value)),
        };
        let (name, base_url) = normalize_provider_input(
            &request.name,
            &request.base_url,
            replacement.as_ref().map(|value| value.as_str()),
        )?;
        self.repository
            .update_provider(
                &request.id,
                &name,
                &base_url,
                request.api_format,
                replacement.as_ref().map(|value| value.as_str()),
            )
            .await
    }

    pub async fn preview_delete_provider(
        &self,
        request: AiProviderIdRequest,
    ) -> AppResult<DeleteAiProviderPreview> {
        let (provider_name, model_count) = self
            .repository
            .provider_delete_impact(&request.provider_id)
            .await?;
        let token = uuid::Uuid::new_v4().to_string();
        let now = Instant::now();
        let mut confirmations = self.delete_confirmations.lock();
        confirmations
            .retain(|_, value| now.duration_since(value.created_at) <= DELETE_CONFIRMATION_TTL);
        if confirmations.len() >= MAX_DELETE_CONFIRMATIONS
            && let Some(oldest) = confirmations
                .iter()
                .min_by_key(|(_, value)| value.created_at)
                .map(|(key, _)| key.clone())
        {
            confirmations.remove(&oldest);
        }
        confirmations.insert(
            token.clone(),
            DeleteConfirmation {
                provider_id: request.provider_id.clone(),
                model_count,
                created_at: now,
            },
        );
        drop(confirmations);
        Ok(DeleteAiProviderPreview {
            provider_id: request.provider_id,
            provider_name,
            model_count,
            confirmation_token: token,
        })
    }

    pub async fn delete_provider(
        &self,
        request: DeleteAiProviderRequest,
    ) -> AppResult<EmptyResponse> {
        let confirmation = self
            .delete_confirmations
            .lock()
            .remove(&request.confirmation_token)
            .filter(|value| {
                value.provider_id == request.provider_id
                    && value.created_at.elapsed() <= DELETE_CONFIRMATION_TTL
            })
            .ok_or_else(|| {
                AppErrorDto::new(
                    "ai.delete_confirmation_invalid",
                    "删除确认已失效，请重新确认",
                )
            })?;
        let (_, current_count) = self
            .repository
            .provider_delete_impact(&request.provider_id)
            .await?;
        if current_count != confirmation.model_count {
            return Err(AppErrorDto::new(
                "ai.delete_impact_changed",
                "供应商关联模型已变化，请重新确认删除",
            ));
        }
        self.repository
            .delete_provider(&request.provider_id)
            .await?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn fetch_provider_models(
        &self,
        request: AiProviderIdRequest,
    ) -> AppResult<FetchAiModelsResponse> {
        let credentials = self
            .repository
            .provider_credentials(&request.provider_id)
            .await?;
        let url = format!("{}/models", credentials.provider.base_url);
        let body = self
            .request_json(Method::GET, &url, &credentials, None, MAX_MODEL_LIST_BYTES)
            .await?;
        parse_model_list(&body)
    }

    pub async fn test_provider(
        &self,
        request: AiProviderIdRequest,
    ) -> AppResult<AiProviderTestResult> {
        let model = self
            .repository
            .test_model_for_provider(&request.provider_id)
            .await?;
        let credentials = self
            .repository
            .provider_credentials(&request.provider_id)
            .await?;
        let request_body = build_text_request_body(
            credentials.provider.api_format,
            &model.model_id,
            "请仅回复：OK",
            &model.config,
            &TextInvocationOptions::default(),
        )?;
        let endpoint = match credentials.provider.api_format {
            AiApiFormat::ChatCompletions => "chat/completions",
            AiApiFormat::Responses => "responses",
        };
        let url = format!("{}/{}", credentials.provider.base_url, endpoint);
        let started = Instant::now();
        let response = self
            .request_json(
                Method::POST,
                &url,
                &credentials,
                Some(request_body),
                MAX_TEST_RESPONSE_BYTES,
            )
            .await?;
        let text = extract_test_text(credentials.provider.api_format, &response)?;
        let response_excerpt: String = text.trim().chars().take(256).collect();
        if response_excerpt.is_empty() {
            return Err(AppErrorDto::new("ai.empty_response", "模型未返回文本内容"));
        }
        Ok(AiProviderTestResult {
            provider_id: request.provider_id,
            model_id: model.model_id,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            response_excerpt,
        })
    }

    pub async fn list_models(&self) -> AppResult<Vec<AiModel>> {
        self.repository.list_models().await
    }

    /// Resolves the model-pool record first, then builds one of the two supported
    /// standard protocol requests. Future chat callers use this entry instead of
    /// addressing providers or vendor-specific endpoints directly.
    async fn prepare_text_invocation(
        &self,
        configured_model_id: Option<&str>,
        prompt: &str,
        options: &TextInvocationOptions,
    ) -> AppResult<PreparedTextInvocation> {
        let model = self
            .repository
            .resolve_model(AiModelPurpose::Chat, configured_model_id)
            .await?;
        let credentials = self
            .repository
            .provider_credentials(&model.provider_id)
            .await?;
        let format = credentials.provider.api_format;
        let endpoint = match format {
            AiApiFormat::ChatCompletions => {
                format!("{}/chat/completions", credentials.provider.base_url)
            }
            AiApiFormat::Responses => format!("{}/responses", credentials.provider.base_url),
        };
        let body =
            build_text_request_body(format, &model.model_id, prompt, &model.config, options)?;
        Ok(PreparedTextInvocation {
            credentials,
            endpoint,
            body,
            format,
            model,
        })
    }

    pub async fn invoke_text(
        &self,
        configured_model_id: Option<&str>,
        prompt: &str,
        options: &TextInvocationOptions,
    ) -> AppResult<AiTextInvocationResult> {
        let prepared = self
            .prepare_text_invocation(configured_model_id, prompt, options)
            .await?;
        let started = Instant::now();
        let response = self
            .request_json(
                Method::POST,
                &prepared.endpoint,
                &prepared.credentials,
                Some(prepared.body),
                MAX_TEST_RESPONSE_BYTES,
            )
            .await?;
        let text = extract_test_text(prepared.format, &response)?;
        if text.trim().is_empty() {
            return Err(AppErrorDto::new("ai.empty_response", "模型未返回文本内容"));
        }
        Ok(AiTextInvocationResult {
            model_config_id: prepared.model.id,
            model_id: prepared.model.model_id,
            text,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    pub async fn create_model(&self, mut request: CreateAiModelRequest) -> AppResult<AiModel> {
        let (model_id, display_name) = validate_model_input(
            &request.model_id,
            &request.display_name,
            request.category,
            &mut request.config,
        )?;
        self.repository
            .create_model(
                &request.provider_id,
                &model_id,
                &display_name,
                request.category,
                request.is_default,
                &request.config,
            )
            .await
    }

    pub async fn update_model(&self, mut request: UpdateAiModelRequest) -> AppResult<AiModel> {
        let (model_id, display_name) = validate_model_input(
            &request.model_id,
            &request.display_name,
            request.category,
            &mut request.config,
        )?;
        self.repository
            .update_model(
                &request.id,
                AiModelUpdate {
                    provider_id: &request.provider_id,
                    model_id: &model_id,
                    display_name: &display_name,
                    category: request.category,
                    is_default: request.is_default,
                    config: &request.config,
                },
            )
            .await
    }

    pub async fn delete_model(&self, model_id: &str) -> AppResult<EmptyResponse> {
        self.repository.delete_model(model_id).await?;
        Ok(EmptyResponse { ok: true })
    }

    pub async fn reorder_models(
        &self,
        request: ReorderAiModelsRequest,
    ) -> AppResult<EmptyResponse> {
        self.repository
            .reorder_models(request.purpose, &request.ordered_model_ids)
            .await?;
        Ok(EmptyResponse { ok: true })
    }

    async fn request_json(
        &self,
        method: Method,
        url: &str,
        credentials: &AiProviderCredentials,
        body: Option<Value>,
        max_bytes: usize,
    ) -> AppResult<Value> {
        let permit = self
            .request_slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?;
        let mut request = self
            .client
            .request(method, url)
            .bearer_auth(credentials.api_key.as_str());
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = tokio::select! {
            _ = self.shutdown.cancelled() => {
                return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
            }
            result = request.send() => result.map_err(network_error)?,
        };
        let status = response.status();
        if !status.is_success() {
            drop(permit);
            return Err(status_error(status));
        }
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes as u64)
        {
            return Err(AppErrorDto::new(
                "ai.response_too_large",
                "供应商响应超过大小限制",
            ));
        }
        let mut response = response;
        let mut bytes = Vec::new();
        loop {
            let chunk = tokio::select! {
                _ = self.shutdown.cancelled() => {
                    return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
                }
                result = response.chunk() => result.map_err(network_error)?,
            };
            let Some(chunk) = chunk else { break };
            if bytes.len().saturating_add(chunk.len()) > max_bytes {
                return Err(AppErrorDto::new(
                    "ai.response_too_large",
                    "供应商响应超过大小限制",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        drop(permit);
        serde_json::from_slice(&bytes)
            .map_err(|_| AppErrorDto::new("ai.invalid_response", "供应商返回了无效 JSON"))
    }
}

fn parse_model_list(value: &Value) -> AppResult<FetchAiModelsResponse> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| AppErrorDto::new("ai.invalid_model_list", "供应商模型列表格式无效"))?;
    let mut ids = BTreeSet::new();
    let mut truncated = false;
    for item in data {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
            continue;
        }
        if ids.len() == MAX_REMOTE_MODELS {
            truncated = true;
            break;
        }
        ids.insert(id.to_string());
    }
    Ok(FetchAiModelsResponse {
        models: ids.into_iter().map(|id| RemoteAiModel { id }).collect(),
        truncated,
    })
}

fn extract_test_text(format: AiApiFormat, value: &Value) -> AppResult<String> {
    let text = match format {
        AiApiFormat::ChatCompletions => value
            .pointer("/choices/0/message/content")
            .and_then(text_from_content),
        AiApiFormat::Responses => value
            .get("output_text")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| {
                value
                    .get("output")?
                    .as_array()?
                    .iter()
                    .flat_map(|item| {
                        item.get("content")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                    })
                    .find_map(|item| item.get("text").and_then(Value::as_str))
                    .map(ToOwned::to_owned)
            }),
    };
    text.ok_or_else(|| AppErrorDto::new("ai.empty_response", "模型未返回文本内容"))
}

fn text_from_content(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_string());
    }
    let parts = value.as_array()?;
    let text = parts
        .iter()
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("");
    (!text.is_empty()).then_some(text)
}

fn network_error(error: reqwest::Error) -> AppErrorDto {
    tracing::warn!(
        error_kind = if error.is_timeout() {
            "timeout"
        } else {
            "request"
        },
        "AI provider request failed"
    );
    if error.is_timeout() {
        AppErrorDto::new("ai.timeout", "供应商请求超时").retryable()
    } else {
        AppErrorDto::new("ai.network_failed", "无法连接模型供应商").retryable()
    }
}

fn status_error(status: StatusCode) -> AppErrorDto {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            AppErrorDto::new("ai.authentication_failed", "供应商鉴权失败，请检查 API Key")
        }
        StatusCode::TOO_MANY_REQUESTS => {
            AppErrorDto::new("ai.rate_limited", "供应商请求频率受限").retryable()
        }
        value if value.is_server_error() => {
            AppErrorDto::new("ai.provider_unavailable", "模型供应商暂时不可用").retryable()
        }
        _ => AppErrorDto::new("ai.request_rejected", "模型供应商拒绝了请求"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    use crate::infrastructure::database::Persistence;
    use crate::infrastructure::protection::{DataProtector, TestDataProtector};
    use crate::modules::ai::domain::{
        AiModelCategory, AiModelConfig, ExtraBodyRule, ExtraBodyTransform, SemanticParameter,
    };

    use super::*;

    struct MockResponse {
        status: u16,
        body: String,
        headers: Vec<(String, String)>,
        delay: Duration,
    }

    async fn spawn_mock(response: MockResponse) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
        let address = listener.local_addr().expect("mock address");
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept mock request");
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            let mut expected_length = None;
            loop {
                let read = stream.read(&mut buffer).await.expect("read mock request");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if expected_length.is_none()
                    && let Some(header_end) = find_header_end(&request)
                {
                    let headers = String::from_utf8_lossy(&request[..header_end]);
                    let content_length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected_length = Some(header_end + 4 + content_length);
                }
                if expected_length.is_some_and(|length| request.len() >= length) {
                    break;
                }
            }
            if !response.delay.is_zero() {
                tokio::time::sleep(response.delay).await;
            }
            let reason = match response.status {
                200 => "OK",
                302 => "Found",
                401 => "Unauthorized",
                429 => "Too Many Requests",
                500 => "Internal Server Error",
                _ => "Mock",
            };
            let mut headers = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                response.status,
                reason,
                response.body.len()
            );
            for (name, value) in response.headers {
                headers.push_str(&format!("{name}: {value}\r\n"));
            }
            headers.push_str("\r\n");
            let _ = stream.write_all(headers.as_bytes()).await;
            let _ = stream.write_all(response.body.as_bytes()).await;
            String::from_utf8_lossy(&request).into_owned()
        });
        (format!("http://127.0.0.1:{}/v1", address.port()), handle)
    }

    fn find_header_end(request: &[u8]) -> Option<usize> {
        request.windows(4).position(|window| window == b"\r\n\r\n")
    }

    async fn test_service(
        base_url: &str,
        format: AiApiFormat,
        config: AiModelConfig,
    ) -> (TempDir, AiInvocationService, AiProvider, AiModel) {
        let directory = tempfile::tempdir().expect("tempdir");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("ai-http.sqlite"), protector).await;
        let repository = AiRepository::from_persistence(&persistence);
        let provider = repository
            .create_provider("Mock", base_url, format, "mock-secret")
            .await
            .expect("create mock provider");
        let category = if config.capabilities.supports_vision {
            AiModelCategory::Multimodal
        } else {
            AiModelCategory::Text
        };
        let model = repository
            .create_model(
                &provider.id,
                "mock-model",
                "Mock model",
                category,
                true,
                &config,
            )
            .await
            .expect("create mock model");
        let service = AiInvocationService::new(repository).expect("AI service");
        (directory, service, provider, model)
    }

    #[test]
    fn parses_and_limits_openai_model_list() {
        let response = parse_model_list(&json!({
            "data": [{"id":"z-model"}, {"id":"a-model"}, {"id":"a-model"}, {"missing":true}]
        }))
        .expect("model list");
        assert_eq!(
            response
                .models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a-model", "z-model"]
        );
        assert!(!response.truncated);
    }

    #[test]
    fn parses_chat_and_responses_text_without_exposing_other_fields() {
        assert_eq!(
            extract_test_text(
                AiApiFormat::ChatCompletions,
                &json!({"choices":[{"message":{"content":"OK"}}]})
            )
            .unwrap(),
            "OK"
        );
        assert_eq!(
            extract_test_text(
                AiApiFormat::Responses,
                &json!({"output":[{"content":[{"type":"output_text","text":"收到"}]}]})
            )
            .unwrap(),
            "收到"
        );
        assert!(extract_test_text(AiApiFormat::Responses, &json!({"output":[]})).is_err());
    }

    #[tokio::test]
    async fn fetches_models_from_fixed_endpoint_with_bearer_header() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"data":[{"id":"model-b"},{"id":"model-a"}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, provider, _) =
            test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;

        let response = service
            .fetch_provider_models(AiProviderIdRequest {
                provider_id: provider.id,
            })
            .await
            .expect("fetch models");
        let request = request.await.expect("mock request");

        assert_eq!(
            response
                .models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            vec!["model-a", "model-b"]
        );
        assert!(request.starts_with("GET /v1/models HTTP/1.1"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer mock-secret")
        );
    }

    #[tokio::test]
    async fn chat_test_uses_standard_body_and_omits_optional_thinking() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"choices":[{"message":{"content":"OK"}}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let mut config = AiModelConfig::default();
        config.thinking.enabled = Some(true);
        config.extra_body_rules.push(ExtraBodyRule {
            id: "thinking".into(),
            source: SemanticParameter::ThinkingEnabled,
            target_path: vec!["enable_thinking".into()],
            transform: ExtraBodyTransform::BooleanMap {
                true_value: json!(true),
                false_value: None,
            },
        });
        let (_directory, service, provider, _) =
            test_service(&base_url, AiApiFormat::ChatCompletions, config).await;

        service
            .test_provider(AiProviderIdRequest {
                provider_id: provider.id,
            })
            .await
            .expect("test chat provider");
        let request = request.await.expect("mock request");
        let body = request.split("\r\n\r\n").nth(1).expect("request body");
        let body: Value = serde_json::from_str(body).expect("JSON request body");

        assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1"));
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["messages"][0]["content"], "请仅回复：OK");
        assert!(body.get("enable_thinking").is_none());
        assert!(body.get("tools").is_none());
    }

    #[tokio::test]
    async fn responses_test_uses_input_and_parses_output_text() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"output_text":"OK from responses"}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, provider, _) =
            test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;

        let result = service
            .test_provider(AiProviderIdRequest {
                provider_id: provider.id,
            })
            .await
            .expect("test responses provider");
        let request = request.await.expect("mock request");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("JSON request body");

        assert!(request.starts_with("POST /v1/responses HTTP/1.1"));
        assert_eq!(body["input"], "请仅回复：OK");
        assert_eq!(result.response_excerpt, "OK from responses");
    }

    #[tokio::test]
    async fn rejects_redirect_invalid_json_and_oversized_response() {
        for (response, expected_code) in [
            (
                MockResponse {
                    status: 302,
                    body: String::new(),
                    headers: vec![("Location".into(), "https://elsewhere.example/models".into())],
                    delay: Duration::ZERO,
                },
                "ai.request_rejected",
            ),
            (
                MockResponse {
                    status: 200,
                    body: "not-json".into(),
                    headers: Vec::new(),
                    delay: Duration::ZERO,
                },
                "ai.invalid_response",
            ),
            (
                MockResponse {
                    status: 200,
                    body: "x".repeat(MAX_MODEL_LIST_BYTES + 1),
                    headers: Vec::new(),
                    delay: Duration::ZERO,
                },
                "ai.response_too_large",
            ),
        ] {
            let (base_url, request) = spawn_mock(response).await;
            let (_directory, service, provider, _) =
                test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;
            let error = service
                .fetch_provider_models(AiProviderIdRequest {
                    provider_id: provider.id,
                })
                .await
                .expect_err("request must fail");
            assert_eq!(error.code, expected_code);
            request.await.expect("mock request");
        }
    }

    #[tokio::test]
    async fn maps_auth_rate_limit_server_and_timeout_errors_without_response_bodies() {
        for (status, expected_code) in [
            (401, "ai.authentication_failed"),
            (429, "ai.rate_limited"),
            (500, "ai.provider_unavailable"),
        ] {
            let (base_url, request) = spawn_mock(MockResponse {
                status,
                body: "sensitive provider diagnostic".into(),
                headers: Vec::new(),
                delay: Duration::ZERO,
            })
            .await;
            let (_directory, service, provider, _) =
                test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;
            let error = service
                .fetch_provider_models(AiProviderIdRequest {
                    provider_id: provider.id,
                })
                .await
                .expect_err("status must fail");
            assert_eq!(error.code, expected_code);
            assert!(!error.message.contains("sensitive"));
            request.await.expect("mock request");
        }

        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"data":[]}).to_string(),
            headers: Vec::new(),
            delay: Duration::from_millis(150),
        })
        .await;
        let (_directory, mut service, provider, _) =
            test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;
        service.client = Client::builder()
            .connect_timeout(Duration::from_millis(30))
            .timeout(Duration::from_millis(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("short timeout client");
        let error = service
            .fetch_provider_models(AiProviderIdRequest {
                provider_id: provider.id,
            })
            .await
            .expect_err("timeout must fail");
        assert_eq!(error.code, "ai.timeout");
        request.await.expect("mock request");
    }
}
