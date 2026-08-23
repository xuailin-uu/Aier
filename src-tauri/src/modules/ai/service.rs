use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_repository::{AiModelInput, AiProviderCredentials, AiRepository};
use crate::modules::ai::domain::{
    AiApiFormat, AiModel, AiModelConfig, AiModelIdRequest, AiModelPurpose, AiProvider,
    AiProviderIdRequest, AiProviderTestResult, ApiKeyChange, CreateAiModelRequest,
    CreateAiProviderRequest, DeleteAiProviderPreview, DeleteAiProviderRequest, ExtraBodySelection,
    FetchAiModelsResponse, RemoteAiModel, ReorderAiModelsRequest, SemanticAiOptions,
    TextInvocationOptions, UpdateAiModelRequest, UpdateAiProviderRequest,
    apply_extra_body_with_selections, build_text_request_body, normalize_icon,
    normalize_provider_input, resolve_semantic_options, validate_model_input,
};

const MAX_CONCURRENT_AI_REQUESTS: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const STREAM_FIRST_TOKEN_TIMEOUT: Duration = Duration::from_secs(60);
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const TITLE_STREAM_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_STREAM_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const DELETE_CONFIRMATION_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_MODEL_LIST_BYTES: usize = 2 * 1024 * 1024;
const MAX_TEST_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_REMOTE_MODELS: usize = 2_000;
const MAX_DELETE_CONFIRMATIONS: usize = 256;
const MAX_AI_REQUEST_LOG_BYTES: usize = 64 * 1024;
const MAX_AI_ERROR_LOG_BYTES: usize = 16 * 1024;

struct DeleteConfirmation {
    provider_id: String,
    model_count: u32,
    created_at: Instant,
}

pub struct AiInvocationService {
    repository: AiRepository,
    client: Client,
    request_slots: Arc<Semaphore>,
    background_slots: Arc<Semaphore>,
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

#[derive(Clone, Copy)]
enum StreamSlotPolicy {
    Foreground,
    Background,
}

#[derive(Debug, Clone)]
pub struct AiTextInvocationResult {
    pub model_config_id: String,
    pub model_id: String,
    pub text: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone)]
pub enum AiChatRequestPart {
    Text(String),
    ImageDataUrl(String),
}

#[derive(Debug, Clone)]
pub struct AiChatRequestMessage {
    pub role: &'static str,
    pub parts: Vec<AiChatRequestPart>,
}

#[derive(Debug, Clone, Default)]
pub struct AiStreamUsage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AiStreamResult {
    pub model: AiModel,
    pub text: String,
    pub usage: AiStreamUsage,
    pub finish_reason: Option<String>,
}

impl AiInvocationService {
    pub fn new(repository: AiRepository) -> AppResult<Self> {
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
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
            background_slots: Arc::new(Semaphore::new(1)),
            shutdown: CancellationToken::new(),
            delete_confirmations: Mutex::new(HashMap::new()),
        })
    }

    pub fn shutdown(&self) {
        self.request_slots.close();
        self.background_slots.close();
        self.shutdown.cancel();
        self.delete_confirmations.lock().clear();
    }

    pub async fn list_providers(&self) -> AppResult<Vec<AiProvider>> {
        self.repository.list_providers().await
    }

    pub async fn create_provider(&self, request: CreateAiProviderRequest) -> AppResult<AiProvider> {
        let api_key = Zeroizing::new(request.api_key);
        let icon = normalize_icon(request.icon)?;
        let (name, base_url) =
            normalize_provider_input(&request.name, &request.base_url, Some(api_key.as_str()))?;
        self.repository
            .create_provider(
                &name,
                icon.as_ref(),
                &base_url,
                request.api_format,
                api_key.as_str(),
            )
            .await
    }

    pub async fn update_provider(&self, request: UpdateAiProviderRequest) -> AppResult<AiProvider> {
        let icon = normalize_icon(request.icon)?;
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
                icon.as_ref(),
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

    pub async fn test_model(&self, request: AiModelIdRequest) -> AppResult<AiProviderTestResult> {
        let model = self.repository.get_model(&request.model_id).await?;
        if !model.category.supports_text_test() {
            return Err(AppErrorDto::new(
                "ai.model_not_testable",
                "仅文本或多模态模型支持对话测试",
            ));
        }
        let result = self
            .invoke_text(
                Some(&model.id),
                "请仅回复：OK",
                &TextInvocationOptions {
                    generation: crate::modules::ai::domain::GenerationDefaults {
                        max_tokens: Some(8),
                        ..crate::modules::ai::domain::GenerationDefaults::default()
                    },
                    ..TextInvocationOptions::default()
                },
            )
            .await?;
        let response_excerpt: String = result.text.trim().chars().take(256).collect();
        if response_excerpt.is_empty() {
            return Err(AppErrorDto::new("ai.empty_response", "模型未返回文本内容"));
        }
        Ok(AiProviderTestResult {
            provider_id: model.provider_id,
            model_id: result.model_id,
            latency_ms: result.latency_ms,
            response_excerpt,
        })
    }

    pub async fn list_models(&self) -> AppResult<Vec<AiModel>> {
        self.repository.list_models().await
    }

    pub async fn resolve_chat_model(
        &self,
        configured_model_id: Option<&str>,
    ) -> AppResult<AiModel> {
        self.repository
            .resolve_model(AiModelPurpose::Chat, configured_model_id)
            .await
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
        let mut prepared = self
            .prepare_text_invocation(configured_model_id, prompt, options)
            .await?;
        configure_text_stream_body(&mut prepared.body, prepared.format)?;
        let started = Instant::now();
        let cancellation = CancellationToken::new();
        let result = self
            .stream_prepared(
                prepared,
                &cancellation,
                StreamSlotPolicy::Foreground,
                "stream_text",
                |_| Ok(()),
            )
            .await?;
        Ok(AiTextInvocationResult {
            model_config_id: result.model.id,
            model_id: result.model.model_id,
            text: result.text,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    pub async fn invoke_title_text(
        &self,
        configured_model_id: &str,
        prompt: &str,
    ) -> AppResult<AiTextInvocationResult> {
        let options = TextInvocationOptions {
            generation: crate::modules::ai::domain::GenerationDefaults {
                max_tokens: Some(128),
                ..crate::modules::ai::domain::GenerationDefaults::default()
            },
            semantic: SemanticAiOptions {
                thinking_enabled: Some(false),
                ..SemanticAiOptions::default()
            },
            use_model_generation_defaults: false,
            use_model_semantic_defaults: false,
            ..TextInvocationOptions::default()
        };
        let mut prepared = self
            .prepare_text_invocation(Some(configured_model_id), prompt, &options)
            .await?;
        configure_text_stream_body(&mut prepared.body, prepared.format)?;
        let started = Instant::now();
        let cancellation = CancellationToken::new();
        let result = tokio::time::timeout(
            TITLE_STREAM_TIMEOUT,
            self.stream_prepared(
                prepared,
                &cancellation,
                StreamSlotPolicy::Background,
                "stream_title",
                |_| Ok(()),
            ),
        )
        .await
        .map_err(|_| AppErrorDto::new("ai.title_timeout", "会话标题生成超时"))??;
        if let Some(reason) = result
            .finish_reason
            .as_deref()
            .filter(|reason| *reason != "stop")
        {
            tracing::warn!(finish_reason = reason, "AI title response was incomplete");
            return Err(AppErrorDto::new(
                "ai.title_incomplete",
                "模型未完整生成会话标题",
            ));
        }
        Ok(AiTextInvocationResult {
            model_config_id: result.model.id,
            model_id: result.model.model_id,
            text: result.text,
            latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    pub async fn stream_chat<F>(
        &self,
        configured_model_id: Option<&str>,
        messages: &[AiChatRequestMessage],
        extra_body_selections: &[ExtraBodySelection],
        cancellation: &CancellationToken,
        mut on_delta: F,
    ) -> AppResult<AiStreamResult>
    where
        F: FnMut(&str) -> AppResult<()> + Send,
    {
        let model = self.resolve_chat_model(configured_model_id).await?;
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
        let options = TextInvocationOptions {
            semantic: SemanticAiOptions {
                built_in_tools: model.config.built_in_tools.clone(),
                ..SemanticAiOptions::default()
            },
            use_model_generation_defaults: true,
            use_model_semantic_defaults: true,
            ..TextInvocationOptions::default()
        };
        let mut body =
            build_text_request_body(format, &model.model_id, "", &model.config, &options)?;
        configure_chat_stream_body(
            &mut body,
            format,
            messages,
            &model.config,
            &options,
            extra_body_selections,
        )?;
        self.stream_prepared(
            PreparedTextInvocation {
                credentials,
                endpoint,
                body,
                format,
                model,
            },
            cancellation,
            StreamSlotPolicy::Foreground,
            "stream_chat",
            &mut on_delta,
        )
        .await
    }

    async fn stream_prepared<F>(
        &self,
        prepared: PreparedTextInvocation,
        cancellation: &CancellationToken,
        slot_policy: StreamSlotPolicy,
        action: &'static str,
        mut on_delta: F,
    ) -> AppResult<AiStreamResult>
    where
        F: FnMut(&str) -> AppResult<()> + Send,
    {
        let queued_at = Instant::now();
        let _background_permit = match slot_policy {
            StreamSlotPolicy::Foreground => None,
            StreamSlotPolicy::Background => Some(
                self.background_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| background_request_deferred())?,
            ),
        };
        let permit = match slot_policy {
            StreamSlotPolicy::Foreground => tokio::select! {
                _ = self.shutdown.cancelled() => return Err(cancelled_error()),
                _ = cancellation.cancelled() => return Err(cancelled_error()),
                result = self.request_slots.clone().acquire_owned() => {
                    result.map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?
                }
            },
            StreamSlotPolicy::Background => {
                if self.request_slots.available_permits() <= 1 {
                    return Err(background_request_deferred());
                }
                let permit = self
                    .request_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| background_request_deferred())?;
                if self.request_slots.available_permits() == 0 {
                    drop(permit);
                    return Err(background_request_deferred());
                }
                permit
            }
        };
        let slot_wait_ms = elapsed_millis(queued_at);
        let request_id = log_stream_request_body(
            &prepared.model,
            prepared.format,
            &prepared.body,
            action,
            slot_wait_ms,
        );
        let request_started = Instant::now();
        let request = self
            .client
            .post(&prepared.endpoint)
            .bearer_auth(prepared.credentials.api_key.as_str())
            .json(&prepared.body);
        let mut response = tokio::select! {
            _ = self.shutdown.cancelled() => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            _ = cancellation.cancelled() => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            result = tokio::time::timeout(STREAM_FIRST_TOKEN_TIMEOUT, request.send()) => {
                result
                    .map_err(|_| with_request_id(
                        AppErrorDto::new("ai.stream_timeout", "等待模型流式响应超时").retryable(),
                        &request_id,
                    ))?
                    .map_err(|error| with_request_id(network_error(error), &request_id))?
            },
        };
        tracing::info!(
            target: "ai::request",
            request_id = %request_id,
            action,
            slot_wait_ms,
            headers_ms = elapsed_millis(request_started),
            "AI streaming response headers received"
        );
        if !response.status().is_success() {
            let status = response.status();
            let error = tokio::time::timeout(
                STREAM_IDLE_TIMEOUT,
                stream_status_error(response, &request_id, prepared.credentials.api_key.as_str()),
            )
            .await
            .unwrap_or_else(|_| {
                let mut error = status_error(status);
                error.request_id = request_id.clone();
                error
            });
            drop(permit);
            return Err(error);
        }
        let is_sse = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().contains("text/event-stream"));
        if !is_sse {
            drop(permit);
            tracing::warn!(
                target: "ai::request",
                request_id = %request_id,
                action,
                "AI provider returned a non-streaming success response"
            );
            let mut error = AppErrorDto::new("ai.streaming_unsupported", "模型供应商未返回 SSE 流");
            error.request_id = request_id;
            return Err(error);
        }

        let mut raw = Vec::new();
        let mut output = String::new();
        let mut usage = AiStreamUsage::default();
        let mut finish_reason = None;
        let mut first = true;
        let mut first_delta_logged = false;
        loop {
            let timeout = if first {
                STREAM_FIRST_TOKEN_TIMEOUT
            } else {
                STREAM_IDLE_TIMEOUT
            };
            let chunk = tokio::select! {
                _ = self.shutdown.cancelled() => {
                    return Err(with_request_id(cancelled_error(), &request_id));
                }
                _ = cancellation.cancelled() => {
                    return Err(with_request_id(cancelled_error(), &request_id));
                }
                result = tokio::time::timeout(timeout, response.chunk()) => {
                    result
                        .map_err(|_| with_request_id(
                            AppErrorDto::new("ai.stream_timeout", "模型流式响应超时").retryable(),
                            &request_id,
                        ))?
                        .map_err(|error| with_request_id(network_error(error), &request_id))?
                }
            };
            let Some(chunk) = chunk else { break };
            first = false;
            if raw.len().saturating_add(chunk.len()) > MAX_STREAM_RESPONSE_BYTES {
                return Err(with_request_id(
                    AppErrorDto::new("ai.response_too_large", "模型回复超过 2MB 上限"),
                    &request_id,
                ));
            }
            raw.extend_from_slice(&chunk);
            let previous_output_bytes = output.len();
            drain_sse_events(
                prepared.format,
                &mut raw,
                &mut output,
                &mut usage,
                &mut finish_reason,
                &mut on_delta,
            )
            .map_err(|error| with_request_id(error, &request_id))?;
            if !first_delta_logged && output.len() > previous_output_bytes {
                first_delta_logged = true;
                tracing::info!(
                    target: "ai::request",
                    request_id = %request_id,
                    action,
                    first_delta_ms = elapsed_millis(request_started),
                    "AI streaming first text delta received"
                );
            }
        }
        drain_sse_tail(
            prepared.format,
            &mut raw,
            &mut output,
            &mut usage,
            &mut finish_reason,
            &mut on_delta,
        )
        .map_err(|error| with_request_id(error, &request_id))?;
        drop(permit);
        if output.trim().is_empty() {
            return Err(with_request_id(
                AppErrorDto::new("ai.empty_response", "模型未返回文本内容"),
                &request_id,
            ));
        }
        tracing::info!(
            target: "ai::request",
            request_id = %request_id,
            action,
            output_bytes = output.len(),
            total_ms = elapsed_millis(request_started),
            "AI streaming response completed"
        );
        Ok(AiStreamResult {
            model: prepared.model,
            text: output,
            usage,
            finish_reason,
        })
    }

    pub async fn create_model(&self, mut request: CreateAiModelRequest) -> AppResult<AiModel> {
        let icon = normalize_icon(request.icon.take())?;
        let (model_id, display_name) = validate_model_input(
            &request.model_id,
            &request.display_name,
            request.category,
            &mut request.config,
        )?;
        self.repository
            .create_model(AiModelInput {
                provider_id: &request.provider_id,
                model_id: &model_id,
                display_name: &display_name,
                icon: icon.as_ref(),
                category: request.category,
                is_default: request.is_default,
                config: &request.config,
            })
            .await
    }

    pub async fn update_model(&self, mut request: UpdateAiModelRequest) -> AppResult<AiModel> {
        let icon = normalize_icon(request.icon.take())?;
        let (model_id, display_name) = validate_model_input(
            &request.model_id,
            &request.display_name,
            request.category,
            &mut request.config,
        )?;
        self.repository
            .update_model(
                &request.id,
                AiModelInput {
                    provider_id: &request.provider_id,
                    model_id: &model_id,
                    display_name: &display_name,
                    icon: icon.as_ref(),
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
        let deadline = tokio::time::sleep(REQUEST_TIMEOUT);
        tokio::pin!(deadline);
        let permit = tokio::select! {
            _ = self.shutdown.cancelled() => {
                return Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消"));
            }
            _ = &mut deadline => {
                return Err(AppErrorDto::new("ai.timeout", "等待 AI 请求槽超时").retryable());
            }
            result = self.request_slots.clone().acquire_owned() => {
                result.map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?
            }
        };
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
            _ = &mut deadline => {
                return Err(AppErrorDto::new("ai.timeout", "供应商请求超时").retryable());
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
                _ = &mut deadline => {
                    return Err(AppErrorDto::new("ai.timeout", "供应商请求超时").retryable());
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

fn configure_chat_stream_body(
    body: &mut Value,
    format: AiApiFormat,
    messages: &[AiChatRequestMessage],
    config: &AiModelConfig,
    options: &TextInvocationOptions,
    extra_body_selections: &[ExtraBodySelection],
) -> AppResult<()> {
    let semantic = resolve_semantic_options(
        &config.thinking,
        &options.semantic,
        options.use_model_semantic_defaults,
    );
    apply_extra_body_with_selections(body, config, &semantic, extra_body_selections)?;
    let object = body
        .as_object_mut()
        .ok_or_else(|| AppErrorDto::new("ai.invalid_request", "无法构造模型请求"))?;
    let rendered: Vec<Value> = messages
        .iter()
        .map(|message| render_chat_request_message(format, message))
        .collect();
    object.insert("stream".into(), Value::Bool(true));
    match format {
        AiApiFormat::ChatCompletions => {
            object.insert("messages".into(), Value::Array(rendered));
            object.insert("stream_options".into(), json!({"include_usage": true}));
        }
        AiApiFormat::Responses => {
            object.insert("input".into(), Value::Array(rendered));
        }
    }
    Ok(())
}

fn configure_text_stream_body(body: &mut Value, format: AiApiFormat) -> AppResult<()> {
    let object = body
        .as_object_mut()
        .ok_or_else(|| AppErrorDto::new("ai.invalid_request", "无法构造模型请求"))?;
    object.insert("stream".into(), Value::Bool(true));
    if matches!(format, AiApiFormat::ChatCompletions) {
        object.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Ok(())
}

fn render_chat_request_message(format: AiApiFormat, message: &AiChatRequestMessage) -> Value {
    if message
        .parts
        .iter()
        .all(|part| matches!(part, AiChatRequestPart::Text(_)))
    {
        let content = message
            .parts
            .iter()
            .filter_map(|part| match part {
                AiChatRequestPart::Text(text) => Some(text.as_str()),
                AiChatRequestPart::ImageDataUrl(_) => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        return json!({"role": message.role, "content": content});
    }

    let content: Vec<Value> = message
        .parts
        .iter()
        .map(|part| match (format, part) {
            (AiApiFormat::ChatCompletions, AiChatRequestPart::Text(text)) => {
                json!({"type": "text", "text": text})
            }
            (AiApiFormat::ChatCompletions, AiChatRequestPart::ImageDataUrl(url)) => {
                json!({"type": "image_url", "image_url": {"url": url}})
            }
            (AiApiFormat::Responses, AiChatRequestPart::Text(text)) => {
                json!({"type": "input_text", "text": text})
            }
            (AiApiFormat::Responses, AiChatRequestPart::ImageDataUrl(url)) => {
                json!({"type": "input_image", "image_url": url})
            }
        })
        .collect();
    json!({"role": message.role, "content": content})
}

fn cancelled_error() -> AppErrorDto {
    AppErrorDto::new("ai.cancelled", "AI 请求已取消")
}

fn background_request_deferred() -> AppErrorDto {
    AppErrorDto::new(
        "ai.background_request_deferred",
        "前台请求繁忙，已跳过后台标题生成",
    )
}

fn with_request_id(mut error: AppErrorDto, request_id: &str) -> AppErrorDto {
    error.request_id = request_id.to_string();
    error
}

fn log_stream_request_body(
    model: &AiModel,
    format: AiApiFormat,
    body: &Value,
    action: &'static str,
    slot_wait_ms: u64,
) -> String {
    let request_id = uuid::Uuid::new_v4().to_string();
    let request_body = request_body_for_log(body);
    tracing::info!(
        target: "ai::request",
        request_id = %request_id,
        action,
        slot_wait_ms,
        model_config_id = %model.id,
        model_id = %model.model_id,
        api_format = ?format,
        request_body = %request_body,
        "sending AI streaming request"
    );
    request_id
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn request_body_for_log(body: &Value) -> String {
    let sanitized = sanitize_request_log_value(body, None);
    let serialized = serde_json::to_string(&sanitized)
        .unwrap_or_else(|_| "[request body serialization failed]".to_string());
    truncate_log_text(serialized, MAX_AI_REQUEST_LOG_BYTES, "request body log")
}

fn provider_error_body_for_log(bytes: &[u8], api_key: &str) -> String {
    let serialized = serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|value| serde_json::to_string(&sanitize_request_log_value(&value, None)).ok())
        .unwrap_or_else(|| {
            String::from_utf8_lossy(bytes)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        });
    let serialized = if serialized.is_empty() {
        "[empty response body]".to_string()
    } else if api_key.is_empty() {
        serialized
    } else {
        serialized.replace(api_key, "[redacted]")
    };
    truncate_log_text(
        serialized,
        MAX_AI_ERROR_LOG_BYTES,
        "provider error body log",
    )
}

fn truncate_log_text(serialized: String, max_bytes: usize, label: &str) -> String {
    if serialized.len() <= max_bytes {
        return serialized;
    }
    let mut end = max_bytes;
    while !serialized.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    format!(
        "{}...[{label} truncated; original_bytes={}]",
        &serialized[..end],
        serialized.len()
    )
}

fn sanitize_request_log_value(value: &Value, key: Option<&str>) -> Value {
    if key.is_some_and(is_sensitive_request_key) {
        return Value::String("[redacted]".to_string());
    }
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        sanitize_request_log_value(value, Some(key.as_str())),
                    )
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| sanitize_request_log_value(item, None))
                .collect(),
        ),
        Value::String(value) => {
            Value::String(data_url_log_summary(value).unwrap_or_else(|| value.clone()))
        }
        _ => value.clone(),
    }
}

fn is_sensitive_request_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    matches!(
        normalized.as_str(),
        "apikey"
            | "authorization"
            | "password"
            | "secret"
            | "token"
            | "accesstoken"
            | "refreshtoken"
            | "credential"
            | "credentials"
    ) || normalized.ends_with("apikey")
        || normalized.ends_with("password")
        || normalized.ends_with("secret")
}

fn data_url_log_summary(value: &str) -> Option<String> {
    let rest = value.strip_prefix("data:")?;
    let (metadata, payload) = rest.split_once(',')?;
    let media_type = metadata
        .split(';')
        .next()
        .filter(|value| !value.is_empty())?;
    Some(format!(
        "[redacted data URL: media_type={media_type}; encoded_chars={}]",
        payload.len()
    ))
}

async fn stream_status_error(
    mut response: reqwest::Response,
    request_id: &str,
    api_key: &str,
) -> AppErrorDto {
    let status = response.status();
    let mut bytes = Vec::new();
    while bytes.len() < MAX_TEST_RESPONSE_BYTES {
        let Ok(chunk) = response.chunk().await else {
            break;
        };
        let Some(chunk) = chunk else { break };
        let remaining = MAX_TEST_RESPONSE_BYTES.saturating_sub(bytes.len());
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
    let response_body = provider_error_body_for_log(&bytes, api_key);
    tracing::error!(
        target: "ai::request",
        request_id = %request_id,
        http_status = status.as_u16(),
        response_body = %response_body,
        "AI provider rejected chat request"
    );
    let body = String::from_utf8_lossy(&bytes);
    let normalized = body.to_ascii_lowercase();
    let mut error = if status == StatusCode::BAD_REQUEST
        && (normalized.contains("context")
            || normalized.contains("maximum context")
            || normalized.contains("token limit"))
    {
        AppErrorDto::new("ai.context_length_exceeded", "当前对话超过模型上下文窗口")
    } else {
        status_error(status)
    };
    error.request_id = request_id.to_string();
    error
}

fn drain_sse_events<F>(
    format: AiApiFormat,
    raw: &mut Vec<u8>,
    output: &mut String,
    usage: &mut AiStreamUsage,
    finish_reason: &mut Option<String>,
    on_delta: &mut F,
) -> AppResult<()>
where
    F: FnMut(&str) -> AppResult<()>,
{
    while let Some(end) = find_sse_boundary(raw) {
        let event = raw.drain(..end).collect::<Vec<_>>();
        let boundary = if raw.starts_with(b"\r\n\r\n") { 4 } else { 2 };
        raw.drain(..boundary.min(raw.len()));
        parse_sse_event(format, &event, output, usage, finish_reason, on_delta)?;
    }
    Ok(())
}

fn drain_sse_tail<F>(
    format: AiApiFormat,
    raw: &mut Vec<u8>,
    output: &mut String,
    usage: &mut AiStreamUsage,
    finish_reason: &mut Option<String>,
    on_delta: &mut F,
) -> AppResult<()>
where
    F: FnMut(&str) -> AppResult<()>,
{
    if raw.iter().all(u8::is_ascii_whitespace) {
        raw.clear();
        return Ok(());
    }
    let tail = std::mem::take(raw);
    parse_sse_event(format, &tail, output, usage, finish_reason, on_delta)
}

fn find_sse_boundary(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .or_else(|| bytes.windows(2).position(|window| window == b"\n\n"))
}

fn parse_sse_event<F>(
    format: AiApiFormat,
    event: &[u8],
    output: &mut String,
    usage: &mut AiStreamUsage,
    finish_reason: &mut Option<String>,
    on_delta: &mut F,
) -> AppResult<()>
where
    F: FnMut(&str) -> AppResult<()>,
{
    let text = std::str::from_utf8(event)
        .map_err(|_| AppErrorDto::new("ai.invalid_response", "供应商返回了无效 UTF-8 流"))?;
    let data = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim_start)
        .collect::<Vec<_>>()
        .join("\n");
    if data.is_empty() || data == "[DONE]" {
        return Ok(());
    }
    let value: Value = serde_json::from_str(&data)
        .map_err(|_| AppErrorDto::new("ai.invalid_response", "供应商返回了无效 SSE 数据"))?;
    let current_finish_reason = match format {
        AiApiFormat::ChatCompletions => value
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        AiApiFormat::Responses => match value.get("type").and_then(Value::as_str) {
            Some("response.completed") => Some("stop".to_string()),
            Some("response.incomplete") => value
                .pointer("/response/incomplete_details/reason")
                .and_then(Value::as_str)
                .map_or_else(
                    || Some("incomplete".to_string()),
                    |reason| Some(reason.to_string()),
                ),
            Some("response.failed") => Some("failed".to_string()),
            _ => None,
        },
    };
    if current_finish_reason.is_some() {
        *finish_reason = current_finish_reason;
    }
    let delta = match format {
        AiApiFormat::ChatCompletions => value
            .pointer("/choices/0/delta/content")
            .and_then(text_from_content),
        AiApiFormat::Responses => {
            let kind = value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if kind == "response.output_text.delta" {
                value
                    .get("delta")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            } else {
                None
            }
        }
    };
    if let Some(delta) = delta.filter(|value| !value.is_empty()) {
        if output.len().saturating_add(delta.len()) > MAX_STREAM_RESPONSE_BYTES {
            return Err(AppErrorDto::new(
                "ai.response_too_large",
                "模型回复超过 2MB 上限",
            ));
        }
        output.push_str(&delta);
        on_delta(&delta)?;
    }
    let current = usage_from_json(format, &value);
    usage.input_tokens = current.input_tokens.or(usage.input_tokens);
    usage.output_tokens = current.output_tokens.or(usage.output_tokens);
    Ok(())
}

fn usage_from_json(format: AiApiFormat, value: &Value) -> AiStreamUsage {
    let usage = match format {
        AiApiFormat::ChatCompletions => value.get("usage"),
        AiApiFormat::Responses => value
            .get("usage")
            .or_else(|| value.pointer("/response/usage")),
    };
    let number = |keys: &[&str]| {
        let usage = usage?;
        keys.iter()
            .find_map(|key| usage.get(*key).and_then(Value::as_u64))
            .and_then(|value| u32::try_from(value).ok())
    };
    AiStreamUsage {
        input_tokens: number(&["prompt_tokens", "input_tokens"]),
        output_tokens: number(&["completion_tokens", "output_tokens"]),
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

#[cfg(test)]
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
        AiModelCategory, AiModelConfig, ExtraBodyParameter, ExtraBodyRule, ExtraBodyTransform,
        SemanticParameter,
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
            let content_type = response
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                .map_or("application/json", |(_, value)| value.as_str());
            let mut headers = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                response.status,
                reason,
                content_type,
                response.body.len()
            );
            for (name, value) in response.headers {
                if !name.eq_ignore_ascii_case("content-type") {
                    headers.push_str(&format!("{name}: {value}\r\n"));
                }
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
            .create_provider("Mock", None, base_url, format, "mock-secret")
            .await
            .expect("create mock provider");
        let category = if config.capabilities.supports_vision {
            AiModelCategory::Multimodal
        } else {
            AiModelCategory::Text
        };
        let model = repository
            .create_model(AiModelInput {
                provider_id: &provider.id,
                model_id: "mock-model",
                display_name: "Mock model",
                icon: None,
                category,
                is_default: true,
                config: &config,
            })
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
        let (_directory, service, provider, _model) =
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
            body: [
                "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"}}]}\n\n",
                "data: [DONE]\n\n",
            ]
            .concat(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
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
        let (_directory, service, _provider, model) =
            test_service(&base_url, AiApiFormat::ChatCompletions, config).await;

        service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("test chat provider");
        let request = request.await.expect("mock request");
        let body = request.split("\r\n\r\n").nth(1).expect("request body");
        let body: Value = serde_json::from_str(body).expect("JSON request body");

        assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1"));
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["messages"][0]["content"], "请仅回复：OK");
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert!(body.get("enable_thinking").is_none());
        assert!(body.get("tools").is_none());
    }

    #[tokio::test]
    async fn title_request_disables_adapted_thinking_and_ignores_reasoning_content() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: [
                "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"先分析用户意图\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"<title>\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"正确标题</title>\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n",
            ]
            .concat(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let mut config = AiModelConfig::default();
        config.thinking.enabled = Some(true);
        config.extra_body_rules.push(ExtraBodyRule {
            id: "thinking".into(),
            source: SemanticParameter::ThinkingEnabled,
            target_path: vec!["thinking".into(), "type".into()],
            transform: ExtraBodyTransform::BooleanMap {
                true_value: json!("enabled"),
                false_value: Some(json!("disabled")),
            },
        });
        let (_directory, service, _provider, model) =
            test_service(&base_url, AiApiFormat::ChatCompletions, config).await;

        let result = service
            .invoke_title_text(&model.id, "生成标题")
            .await
            .expect("generate title");
        let request = request.await.expect("mock request");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("JSON request body");

        assert_eq!(result.text, "<title>正确标题</title>");
        assert_eq!(body["max_tokens"], 128);
        assert_eq!(body["thinking"]["type"], "disabled");
        assert!(!result.text.contains("先分析用户意图"));
    }

    #[tokio::test]
    async fn title_request_rejects_length_truncated_output() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: [
                "data: {\"choices\":[{\"delta\":{\"content\":\"<title>未完成标题\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
                "data: [DONE]\n\n",
            ]
            .concat(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
        )
        .await;

        let error = service
            .invoke_title_text(&model.id, "生成标题")
            .await
            .expect_err("truncated title must fail");

        assert_eq!(error.code, "ai.title_incomplete");
        request.await.expect("mock request");
    }

    #[tokio::test]
    async fn responses_test_uses_input_and_parses_output_text() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: [
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"OK from responses\"}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":4,\"output_tokens\":3}}}\n\n",
            ]
            .concat(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) =
            test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;

        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("test responses provider");
        let request = request.await.expect("mock request");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("JSON request body");

        assert!(request.starts_with("POST /v1/responses HTTP/1.1"));
        assert_eq!(body["input"], "请仅回复：OK");
        assert_eq!(body["stream"], true);
        assert_eq!(result.response_excerpt, "OK from responses");
    }

    #[test]
    fn chat_stream_protects_stream_and_history_from_extra_body() {
        let config = AiModelConfig {
            static_extra_body: json!({
                "stream": false,
                "messages": [{"role": "system", "content": "vendor payload"}]
            }),
            ..Default::default()
        };
        let options = TextInvocationOptions::default();
        let mut body =
            build_text_request_body(AiApiFormat::ChatCompletions, "model", "", &config, &options)
                .expect("build request");

        configure_chat_stream_body(
            &mut body,
            AiApiFormat::ChatCompletions,
            &[AiChatRequestMessage {
                role: "user",
                parts: vec![AiChatRequestPart::Text("dynamic message".into())],
            }],
            &config,
            &options,
            &[],
        )
        .expect("configure stream request");

        assert_eq!(body["stream"], true);
        assert_eq!(
            body["messages"],
            json!([{
                "role": "user",
                "content": "dynamic message"
            }])
        );
    }

    #[tokio::test]
    async fn chat_stream_rejects_non_sse_success_responses() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"choices":[{"message":{"content":"同步回复"}}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
        )
        .await;
        let error = service
            .stream_chat(
                Some(&model.id),
                &[AiChatRequestMessage {
                    role: "user",
                    parts: vec![AiChatRequestPart::Text("必须流式".into())],
                }],
                &[],
                &CancellationToken::new(),
                |_| Ok(()),
            )
            .await
            .expect_err("non-SSE response must be rejected");

        assert_eq!(error.code, "ai.streaming_unsupported");
        assert!(!error.request_id.is_empty());
        request.await.expect("mock request");
    }

    #[test]
    fn multi_turn_text_history_uses_string_content_for_both_protocols() {
        let messages = [
            AiChatRequestMessage {
                role: "user",
                parts: vec![AiChatRequestPart::Text("第一条问题".into())],
            },
            AiChatRequestMessage {
                role: "assistant",
                parts: vec![AiChatRequestPart::Text("第一条回复".into())],
            },
            AiChatRequestMessage {
                role: "user",
                parts: vec![AiChatRequestPart::Text("第二条问题".into())],
            },
        ];
        let expected = json!([
            {"role": "user", "content": "第一条问题"},
            {"role": "assistant", "content": "第一条回复"},
            {"role": "user", "content": "第二条问题"}
        ]);

        for (format, field) in [
            (AiApiFormat::ChatCompletions, "messages"),
            (AiApiFormat::Responses, "input"),
        ] {
            let config = AiModelConfig::default();
            let options = TextInvocationOptions::default();
            let mut body = build_text_request_body(format, "model", "", &config, &options)
                .expect("build request");

            configure_chat_stream_body(&mut body, format, &messages, &config, &options, &[])
                .expect("configure stream request");

            assert_eq!(body[field], expected);
        }
    }

    #[test]
    fn responses_multimodal_user_message_keeps_typed_content_parts() {
        let rendered = render_chat_request_message(
            AiApiFormat::Responses,
            &AiChatRequestMessage {
                role: "user",
                parts: vec![
                    AiChatRequestPart::Text("描述图片".into()),
                    AiChatRequestPart::ImageDataUrl("data:image/png;base64,AA==".into()),
                ],
            },
        );

        assert_eq!(
            rendered,
            json!({
                "role": "user",
                "content": [
                    {"type": "input_text", "text": "描述图片"},
                    {"type": "input_image", "image_url": "data:image/png;base64,AA=="}
                ]
            })
        );
    }

    #[test]
    fn chat_request_log_preserves_body_but_redacts_secrets_and_data_urls() {
        let body = json!({
            "model": "model-id",
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "text", "text": "请分析图片"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAECAw=="}}
                ]
            }],
            "max_tokens": 1024,
            "api_key": "must-not-appear",
            "vendor": {"access_token": "also-secret"}
        });

        let logged = request_body_for_log(&body);

        assert!(logged.contains("请分析图片"));
        assert!(logged.contains("model-id"));
        assert!(logged.contains("\"max_tokens\":1024"));
        assert!(logged.contains("[redacted]"));
        assert!(logged.contains("media_type=image/png"));
        assert!(logged.contains("encoded_chars=8"));
        assert!(!logged.contains('\n'));
        assert!(!logged.contains("must-not-appear"));
        assert!(!logged.contains("also-secret"));
        assert!(!logged.contains("AAECAw=="));
    }

    #[test]
    fn chat_request_log_is_utf8_safe_and_bounded() {
        let body = json!({"messages": "会".repeat(MAX_AI_REQUEST_LOG_BYTES)});

        let logged = request_body_for_log(&body);

        assert!(logged.contains("request body log truncated"));
        assert!(logged.len() <= MAX_AI_REQUEST_LOG_BYTES + 128);
    }

    #[test]
    fn provider_error_log_is_single_line_redacted_and_bounded() {
        let body = br#"{
            "error": {
                "api_key": "secondary-secret",
                "message": "bad key primary-secret\ninvalid field"
            }
        }"#;

        let logged = provider_error_body_for_log(body, "primary-secret");

        assert!(!logged.contains('\n'));
        assert!(!logged.contains("primary-secret"));
        assert!(!logged.contains("secondary-secret"));
        assert!(logged.contains("[redacted]"));
        assert!(logged.contains(r"\ninvalid field"));

        let oversized = json!({"error": "会".repeat(MAX_AI_ERROR_LOG_BYTES)}).to_string();
        let logged = provider_error_body_for_log(oversized.as_bytes(), "");
        assert!(logged.contains("provider error body log truncated"));
        assert!(logged.len() <= MAX_AI_ERROR_LOG_BYTES + 128);
    }

    #[test]
    fn plain_text_provider_error_log_collapses_whitespace() {
        let logged = provider_error_body_for_log(b"bad request\n\n  invalid   field", "");

        assert_eq!(logged, "bad request invalid field");
    }

    #[tokio::test]
    async fn chat_stream_sends_multimodal_history_and_parses_usage() {
        let body = [
            "data: {\"choices\":[{\"delta\":{\"content\":\"你\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"好\"}}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2}}\n\n",
            "data: [DONE]\n\n",
        ]
        .concat();
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let mut config = AiModelConfig::default();
        config.capabilities.supports_vision = true;
        config.extra_body_parameters = vec![serde_json::from_value::<ExtraBodyParameter>(json!({
            "key": "sources",
            "description": "来源",
            "value": {
                "valueType": "array",
                "arrayItemType": "string",
                "arraySelectionMode": "multiple",
                "arrayControlId": "sources-control",
                "arrayItems": [
                    {"valueType":"string","stringValue":"web","itemId":"web","itemLabel":"网页","itemDescription":"网页来源","itemDefaultSelected":true},
                    {"valueType":"string","stringValue":"news","itemId":"news","itemLabel":"新闻","itemDescription":"新闻来源"}
                ]
            }
        }))
        .expect("dynamic extra body")];
        let (_directory, service, _provider, model) =
            test_service(&base_url, AiApiFormat::ChatCompletions, config).await;
        let cancellation = CancellationToken::new();
        let mut deltas = String::new();
        let result = service
            .stream_chat(
                Some(&model.id),
                &[AiChatRequestMessage {
                    role: "user",
                    parts: vec![
                        AiChatRequestPart::Text("描述图片".into()),
                        AiChatRequestPart::ImageDataUrl("data:image/png;base64,AA==".into()),
                    ],
                }],
                &[ExtraBodySelection {
                    control_id: "sources-control".into(),
                    selected_item_ids: vec!["news".into()],
                }],
                &cancellation,
                |delta| {
                    deltas.push_str(delta);
                    Ok(())
                },
            )
            .await
            .expect("stream chat");
        let request = request.await.expect("mock request");
        let request_body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("request JSON");

        assert_eq!(result.text, "你好");
        assert_eq!(deltas, "你好");
        assert_eq!(result.usage.input_tokens, Some(12));
        assert_eq!(result.usage.output_tokens, Some(2));
        assert_eq!(request_body["stream"], true);
        assert_eq!(request_body["sources"], json!(["news"]));
        assert_eq!(
            request_body["messages"][0]["content"][1]["image_url"]["url"],
            "data:image/png;base64,AA=="
        );
    }

    #[test]
    fn responses_sse_delta_and_usage_are_parsed() {
        let mut output = String::new();
        let mut usage = AiStreamUsage::default();
        let mut finish_reason = None;
        let mut received = String::new();
        parse_sse_event(
            AiApiFormat::Responses,
            b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}",
            &mut output,
            &mut usage,
            &mut finish_reason,
            &mut |delta| {
                received.push_str(delta);
                Ok(())
            },
        )
        .expect("response delta");
        parse_sse_event(
            AiApiFormat::Responses,
            b"data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":9,\"output_tokens\":1}}}",
            &mut output,
            &mut usage,
            &mut finish_reason,
            &mut |_| Ok(()),
        )
        .expect("response usage");
        assert_eq!(output, "OK");
        assert_eq!(received, "OK");
        assert_eq!(usage.input_tokens, Some(9));
        assert_eq!(usage.output_tokens, Some(1));
        assert_eq!(finish_reason.as_deref(), Some("stop"));
    }

    #[tokio::test]
    async fn stream_request_stops_while_waiting_for_provider_headers() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"choices":[{"message":{"content":"late"}}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::from_millis(150),
        })
        .await;
        let (_directory, service, _provider, model) = test_service(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
        )
        .await;
        let service = Arc::new(service);
        let cancellation = CancellationToken::new();
        let worker_service = service.clone();
        let worker_cancellation = cancellation.clone();
        let worker = tokio::spawn(async move {
            worker_service
                .stream_chat(
                    Some(&model.id),
                    &[AiChatRequestMessage {
                        role: "user",
                        parts: vec![AiChatRequestPart::Text("cancel".into())],
                    }],
                    &[],
                    &worker_cancellation,
                    |_| Ok(()),
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancellation.cancel();
        let error = worker
            .await
            .expect("stream worker")
            .expect_err("stream must be cancelled");
        assert_eq!(error.code, "ai.cancelled");
        request.await.expect("mock request");
    }

    #[tokio::test]
    async fn queued_stream_request_is_cancelled_before_a_slot_is_available() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: "data: [DONE]\n\n".into(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
        )
        .await;
        let service = Arc::new(service);
        let permits = service
            .request_slots
            .clone()
            .acquire_many_owned(MAX_CONCURRENT_AI_REQUESTS as u32)
            .await
            .expect("reserve request slots");
        let cancellation = CancellationToken::new();
        let worker_service = service.clone();
        let worker_cancellation = cancellation.clone();
        let worker = tokio::spawn(async move {
            worker_service
                .stream_chat(
                    Some(&model.id),
                    &[AiChatRequestMessage {
                        role: "user",
                        parts: vec![AiChatRequestPart::Text("queued".into())],
                    }],
                    &[],
                    &worker_cancellation,
                    |_| Ok(()),
                )
                .await
        });
        tokio::task::yield_now().await;
        cancellation.cancel();
        let error = tokio::time::timeout(Duration::from_millis(200), worker)
            .await
            .expect("queued cancellation must not wait for a request slot")
            .expect("stream worker")
            .expect_err("queued stream must be cancelled");

        assert_eq!(error.code, "ai.cancelled");
        drop(permits);
        request.abort();
    }

    #[tokio::test]
    async fn background_title_does_not_consume_the_last_foreground_slot() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: "data: [DONE]\n\n".into(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
        )
        .await;
        let permits = service
            .request_slots
            .clone()
            .acquire_many_owned((MAX_CONCURRENT_AI_REQUESTS - 1) as u32)
            .await
            .expect("reserve foreground slots");
        let error = service
            .invoke_title_text(&model.id, "title")
            .await
            .expect_err("background request must preserve foreground capacity");

        assert_eq!(error.code, "ai.background_request_deferred");
        assert_eq!(service.request_slots.available_permits(), 1);
        drop(permits);
        request.abort();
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
