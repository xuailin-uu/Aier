#[path = "provider_oauth.rs"]
pub(crate) mod provider_oauth;
use super::chat_activity::ChatStreamObserver;
#[path = "anthropic_images.rs"]
mod anthropic_images;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::contracts::EmptyResponse;
use crate::error::{AppErrorDto, AppResult};
use crate::infrastructure::ai_repository::{AiModelInput, AiProviderCredentials, AiRepository};
use crate::modules::ai::domain::{
    AiApiFormat, AiGeneralSettings, AiModel, AiModelCategory, AiModelConfig, AiModelIdRequest,
    AiModelPurpose, AiProvider, AiProviderIdRequest, AiProviderTestEvidence, AiProviderTestResult,
    ApiKeyChange, BuiltInToolKind, CreateAiModelRequest, CreateAiProviderRequest, DeleteAiProviderPreview,
    DeleteAiProviderRequest, ExtraBodySelection, FetchAiModelsResponse, GenerationDefaults,
    RemoteAiModel, ReorderAiModelsRequest, RevealedAiProviderApiKey, SemanticAiOptions,
    TextInvocationOptions, UpdateAiGeneralSettingsRequest, UpdateAiModelRequest,
    UpdateAiProviderRequest, apply_extra_body_with_selections, build_text_request_body,
    normalize_icon, normalize_provider_input, render_extra_body_with_selections,
    resolve_semantic_options, validate_model_input,
};

const MAX_CONCURRENT_AI_REQUESTS: usize = 4;
pub(crate) const MAX_CONCURRENT_MODEL_TESTS: usize = 2;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(15);
const MODEL_TEST_TIMEOUT: Duration = Duration::from_secs(4);
const STREAM_FIRST_TOKEN_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const AGENT_MODEL_TIMEOUT: Duration = Duration::from_secs(120 * 60);
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const TITLE_STREAM_TIMEOUT: Duration = Duration::from_secs(20);
const ERROR_BODY_LOG_TIMEOUT: Duration = Duration::from_millis(250);
// Shared by streaming text and chat persistence. A replayable message has
// to fit in the existing host-to-runtime configuration envelope.
pub(crate) const MAX_REPLAYABLE_CHAT_BYTES: usize = 64 * 1024 * 1024;
const DELETE_CONFIRMATION_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_MODEL_LIST_BYTES: usize = 2 * 1024 * 1024;
const MAX_MODEL_TEST_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_IMAGE_RESPONSE_BYTES: usize = 28 * 1024 * 1024;
const MAX_REMOTE_MODELS: usize = 2_000;
const MAX_DELETE_CONFIRMATIONS: usize = 256;
const MAX_AI_REQUEST_LOG_BYTES: usize = 64 * 1024;
const MAX_AI_ERROR_LOG_BYTES: usize = 16 * 1024;
const ANTHROPIC_VERSION: &str = "2023-06-01";

struct DeleteConfirmation {
    provider_id: String,
    model_count: u32,
    created_at: Instant,
}

pub struct AiInvocationService {
    repository: AiRepository,
    client: Client,
    request_slots: Arc<Semaphore>,
    #[cfg(test)]
    pub(super) agent_model_timeout: Duration,
    #[cfg(test)]
    pub(super) test_legacy_tools: bool,
    model_test_slots: Arc<Semaphore>,
    background_slots: Arc<Semaphore>,
    shutdown: CancellationToken,
    oauth_sessions: Mutex<HashMap<String, provider_oauth::ActiveLogin>>,
    delete_confirmations: Mutex<HashMap<String, DeleteConfirmation>>,
}

pub type AiService = AiInvocationService;

pub(super) struct AgentInvocation<'a> {
    pub image_chat: (
        &'a super::chat::AiChatService,
        &'a super::chat::ActiveChatTask,
    ),
    pub user_message: &'a str,
    pub skill_scratch: std::path::PathBuf,
    pub tool_calls: &'a parking_lot::Mutex<Vec<super::agent::AgentToolCall>>,
    pub journal: &'a crate::infrastructure::ai_agent_repository::AgentJournal,
    pub resume: bool,
    pub security_review: bool,
    pub plan_mode: bool,
    pub command_permission: super::chat::AgentCommandPermission,
    pub web_search: Option<&'a crate::modules::web_search::WebSearchService>,
    pub delegation_web_search: Option<&'a crate::modules::web_search::WebSearchService>,
    pub trace_contents: bool,
    pub worker: &'a mut Option<super::agent::RuntimeWorker>,
    pub project: Option<Arc<super::projects::ProjectRun>>,
    pub remote_project: Option<crate::modules::terminal_connections::RemoteProjectBinding>,
    pub memory: &'a super::agent_memory::Memory,
    pub mcp_catalog: Option<crate::modules::mcp_market::McpMarketService>,
    pub mcp_plugins: Option<crate::modules::mcp_plugins::McpPluginService>,
    pub mcp_plugin_ids: &'a [String],
    pub model_id: &'a str,
    pub messages: &'a [AiChatRequestMessage],
    pub has_conversation_summary: bool,
    pub selections: &'a [ExtraBodySelection],
    pub cancellation: &'a CancellationToken,
    pub control: tokio::sync::watch::Receiver<bool>,
    pub blocking_slots: Arc<Semaphore>,
}

fn restrict_recovered_responses(body: &mut Value, tools: &mut Vec<Value>) {
    tools.retain(|tool| {
        matches!(
            tool["type"].as_str(),
            Some("web_search" | "web_search_preview")
        )
    });
    if let Some(parameters) = body.as_object_mut() {
        parameters.remove("previous_response_id");
        parameters.remove("conversation");
        if parameters.get("tool_choice").is_some_and(|choice| {
            matches!(
                choice["type"].as_str(),
                Some("image_generation" | "code_interpreter")
            )
        }) {
            parameters.remove("tool_choice");
        }
    }
}

struct PreparedTextInvocation {
    credentials: AiProviderCredentials,
    endpoint: String,
    body: Value,
    format: AiApiFormat,
    model: AiModel,
}

struct JsonRequestSpec<'a> {
    method: Method,
    url: &'a str,
    body: Option<Value>,
    multipart: Option<Form>,
    max_bytes: usize,
    action: &'static str,
    endpoint: &'static str,
    auth_strategy: HttpAuthStrategy,
    cancellation: Option<&'a CancellationToken>,
}

struct HttpRequestLog<'a> {
    request_id: &'a str,
    action: &'static str,
    method: &'a str,
    endpoint: &'static str,
    url: &'a str,
    provider_id: &'a str,
    format: AiApiFormat,
    auth_scheme: &'static str,
    slot_wait_ms: u64,
}

#[derive(Clone, Copy)]
enum StreamSlotPolicy {
    Foreground,
    ModelTest,
    Background,
    Prediction,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamCompletionPolicy {
    CompleteText,
    FirstEvidence,
}

#[derive(Clone, Copy)]
enum HttpAuthStrategy {
    GoogleKey,
    ProviderDefault,
    BearerOnly,
}

impl HttpAuthStrategy {
    fn label(self, format: AiApiFormat) -> &'static str {
        match self {
            Self::GoogleKey => "x-goog-api-key",
            Self::ProviderDefault => http_auth_scheme(format),
            Self::BearerOnly => "bearer",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiTextInvocationResult {
    pub model_config_id: String,
    pub model_id: String,
    pub text: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone)]
pub struct AiImageGenerationResult {
    pub model: AiModel,
    pub data_base64: String,
}

#[derive(Debug, Clone)]
pub struct AiImageInput {
    pub file_name: String,
    pub media_type: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct AiImageGenerationRequest {
    pub prompt: String,
    pub size: String,
    pub quality: String,
    pub output_format: String,
    pub images: Vec<AiImageInput>,
    pub aspect_ratio: Option<String>,
    pub image_size: Option<String>,
    pub selections: Vec<ExtraBodySelection>,
}

#[derive(Debug, Clone)]
pub enum AiChatRequestPart {
    Text(String),
    FileText(String),
    Memory(String),
    ImageDataUrl(String),
    File {
        name: String,
        mime: String,
        data: String,
    },
}

impl AiChatRequestPart {
    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) | Self::FileText(text) | Self::Memory(text) => Some(text),
            Self::ImageDataUrl(_) | Self::File { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiChatRequestMessage {
    pub role: &'static str,
    pub parts: Vec<AiChatRequestPart>,
}

impl super::chat::ContextTokenBreakdown {
    pub(super) fn add_message(&mut self, message: &AiChatRequestMessage) {
        for part in &message.parts {
            let count = super::chat::estimate_parts(std::slice::from_ref(part));
            let bucket = match part {
                AiChatRequestPart::Memory(_) => &mut self.memory,
                AiChatRequestPart::FileText(_)
                | AiChatRequestPart::ImageDataUrl(_)
                | AiChatRequestPart::File { .. } => &mut self.files,
                AiChatRequestPart::Text(_) if message.role == "system" => &mut self.system,
                AiChatRequestPart::Text(_) => &mut self.chat,
            };
            *bucket = bucket.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
        }
    }
}

fn estimate_value(value: &Value) -> u32 {
    if value.is_null() || value.as_array().is_some_and(Vec::is_empty) {
        return 0;
    }
    let count = match value.as_str() {
        Some(text) => super::chat::estimate_text_tokens(text),
        None => super::chat::estimate_text_tokens(&value.to_string()),
    };
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn request_breakdown(
    messages: &[AiChatRequestMessage],
    body: &Value,
) -> super::chat::ContextTokenBreakdown {
    let mut counts = super::chat::ContextTokenBreakdown::default();
    for message in messages {
        counts.add_message(message);
    }
    counts.system = counts
        .system
        .saturating_add(estimate_value(&body["instructions"]))
        .saturating_add(estimate_value(&body["system"]));
    counts.tools = estimate_value(&body["tools"]);
    // Protocol adapters may prepend instructions or append a tool exchange after
    // rendering the typed history. Count those additions from the final request.
    let mut history = messages.iter().peekable();
    for item in body
        .get("input")
        .or_else(|| body.get("messages"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let role = item["role"].as_str();
        if history.peek().is_some_and(|m| Some(m.role) == role) {
            history.next();
            continue;
        }
        if matches!(role, Some("system" | "developer")) {
            counts.system = counts
                .system
                .saturating_add(estimate_value(&item["content"]));
        } else {
            counts.chat = counts.chat.saturating_add(estimate_value(item));
        }
    }
    counts
}

#[derive(Debug, Clone, Default)]
pub struct AiStreamUsage {
    pub breakdown: Option<super::chat::ContextTokenBreakdown>,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AiStreamResult {
    pub retained_context_tokens: Option<u32>,
    pub model: AiModel,
    pub text: String,
    pub evidence: Option<AiProviderTestEvidence>,
    pub usage: AiStreamUsage,
    pub finish_reason: Option<String>,
}

impl AiInvocationService {
    pub(super) async fn acquire_agent_slot(
        &self,
        cancellation: &CancellationToken,
        timeout_s: u32,
    ) -> AppResult<tokio::sync::SemaphorePermit<'_>> {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(AppErrorDto::new("ai.cancelled", "AI 请求已取消")),
            _ = self.shutdown.cancelled() => Err(AppErrorDto::new("ai.cancelled", "应用正在退出")),
            result = tokio::time::timeout(Duration::from_secs(timeout_s.into()), self.request_slots.acquire()) => result
                .map_err(|_| AppErrorDto::new("ai.agent_busy", "等待模型并发槽超时").retryable())?
                .map_err(|_| AppErrorDto::new("ai.cancelled", "AI 服务已关闭")),
        }
    }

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
            #[cfg(test)]
            agent_model_timeout: AGENT_MODEL_TIMEOUT,
            #[cfg(test)]
            test_legacy_tools: false,
            model_test_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_MODEL_TESTS)),
            background_slots: Arc::new(Semaphore::new(1)),
            shutdown: CancellationToken::new(),
            oauth_sessions: Mutex::new(HashMap::new()),
            delete_confirmations: Mutex::new(HashMap::new()),
        })
    }

    pub fn shutdown(&self) {
        self.request_slots.close();
        self.model_test_slots.close();
        self.background_slots.close();
        self.shutdown.cancel();
        self.delete_confirmations.lock().clear();
    }

    pub async fn list_providers(&self) -> AppResult<Vec<AiProvider>> {
        self.repository.list_providers().await
    }

    pub async fn get_general_settings(&self) -> AppResult<AiGeneralSettings> {
        self.repository.get_general_settings().await
    }

    pub async fn update_general_settings(
        &self,
        request: UpdateAiGeneralSettingsRequest,
    ) -> AppResult<AiGeneralSettings> {
        self.repository.update_general_settings(&request).await
    }

    pub async fn create_provider(&self, request: CreateAiProviderRequest) -> AppResult<AiProvider> {
        let api_key = Zeroizing::new(request.api_key);
        let icon = normalize_icon(request.icon)?;
        let (name, base_url) =
            normalize_provider_input(&request.name, &request.base_url, Some(api_key.as_str()))?;
        let primary_label = match request.primary_api_key_label.as_deref() {
            Some(raw) if !raw.trim().is_empty() => super::domain::normalize_api_key_label(raw)?,
            _ => "默认 Key".to_owned(),
        };
        let mut extra_keys = Vec::with_capacity(request.extra_api_keys.len());
        for entry in request.extra_api_keys {
            let label = super::domain::normalize_api_key_label(&entry.label)?;
            let value = Zeroizing::new(entry.api_key);
            super::domain::validate_api_key_value(&value)?;
            extra_keys.push((label, value.to_string()));
        }
        let mut selected = Vec::new();
        let mut seen = BTreeSet::new();
        let (category, mut config) = AiModelConfig::new_model_defaults();
        for raw in request.model_ids {
            let id = raw.trim();
            // Keep the full remote ID even when it exceeds the display-name field.
            let label = if id.chars().count() > 120 {
                format!("{}…", id.chars().take(119).collect::<String>())
            } else {
                id.to_owned()
            };
            let model = validate_model_input(id, &label, category, &mut config)?;
            if seen.insert(model.0.clone()) {
                selected.push(model);
            }
        }
        if selected.is_empty() && extra_keys.is_empty() && primary_label == "默认 Key" {
            return self
                .repository
                .create_provider(
                    &name,
                    icon.as_ref(),
                    &base_url,
                    request.api_format,
                    api_key.as_str(),
                )
                .await;
        }
        self.repository
            .create_provider_with_keys_and_models(
                &name,
                icon.as_ref(),
                &base_url,
                request.api_format,
                api_key.as_str(),
                &primary_label,
                &extra_keys,
                &selected,
            )
            .await
    }

    pub async fn update_provider(&self, request: UpdateAiProviderRequest) -> AppResult<AiProvider> {
        let icon = normalize_icon(request.icon)?;
        let current = self.repository.get_provider(&request.id).await?;
        if current.oauth_service.is_some()
            && (request.base_url != current.base_url
                || request.api_format != current.api_format
                || !matches!(request.api_key_change, ApiKeyChange::Unchanged))
        {
            return Err(AppErrorDto::new(
                "ai.oauth_locked",
                "授权供应商不能更换地址、协议或手填密钥",
            ));
        }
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

    pub async fn reveal_provider_api_key(
        &self,
        request: AiProviderIdRequest,
    ) -> AppResult<RevealedAiProviderApiKey> {
        self.reveal_provider_api_key_for(&request.provider_id, None)
            .await
    }

    pub async fn reveal_provider_api_key_for(
        &self,
        provider_id: &str,
        api_key_id: Option<&str>,
    ) -> AppResult<RevealedAiProviderApiKey> {
        let credentials = self
            .repository
            .provider_credentials_for_key(provider_id, api_key_id)
            .await?;
        if credentials.provider.oauth_service.is_some() {
            return Err(AppErrorDto::new("ai.oauth_locked", "授权凭据不可导出"));
        }
        Ok(RevealedAiProviderApiKey {
            api_key: credentials.api_key.to_string(),
        })
    }

    pub async fn create_provider_api_key(
        &self,
        request: super::domain::CreateAiProviderApiKeyRequest,
    ) -> AppResult<super::domain::AiProviderApiKey> {
        let label = super::domain::normalize_api_key_label(&request.label)?;
        let api_key = Zeroizing::new(request.api_key);
        super::domain::validate_api_key_value(&api_key)?;
        self.repository
            .create_provider_api_key(&request.provider_id, &label, &api_key)
            .await
    }

    pub async fn update_provider_api_key(
        &self,
        request: super::domain::UpdateAiProviderApiKeyRequest,
    ) -> AppResult<super::domain::AiProviderApiKey> {
        let label = super::domain::normalize_api_key_label(&request.label)?;
        let replacement = match request.api_key_change {
            ApiKeyChange::Unchanged => None,
            ApiKeyChange::Replace { value } => {
                let value = Zeroizing::new(value);
                super::domain::validate_api_key_value(&value)?;
                Some(value)
            }
        };
        self.repository
            .update_provider_api_key(
                &request.provider_id,
                &request.id,
                &label,
                replacement.as_deref().map(String::as_str),
            )
            .await
    }

    pub async fn delete_provider_api_key(
        &self,
        request: super::domain::DeleteAiProviderApiKeyRequest,
    ) -> AppResult<EmptyResponse> {
        self.repository
            .delete_provider_api_key(&request.provider_id, &request.id)
            .await?;
        Ok(EmptyResponse { ok: true })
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
        self.fetch_provider_models_for_key(super::domain::FetchAiProviderModelsRequest {
            provider_id: request.provider_id,
            api_key_id: None,
        })
        .await
    }

    pub async fn fetch_provider_models_for_key(
        &self,
        request: super::domain::FetchAiProviderModelsRequest,
    ) -> AppResult<FetchAiModelsResponse> {
        tokio::time::timeout(
            MODEL_LIST_TIMEOUT,
            self.fetch_provider_models_inner(request),
        )
        .await
        .map_err(|_| {
            AppErrorDto::new("ai.model_list_timeout", "获取供应商模型列表超时").retryable()
        })?
    }

    async fn fetch_provider_models_inner(
        &self,
        request: super::domain::FetchAiProviderModelsRequest,
    ) -> AppResult<FetchAiModelsResponse> {
        let credentials = self
            .repository
            .provider_credentials_for_key(&request.provider_id, request.api_key_id.as_deref())
            .await?;
        self.read_provider_catalog(credentials).await
    }

    pub async fn probe_provider(
        &self,
        request: super::domain::ProbeAiProviderRequest,
    ) -> AppResult<FetchAiModelsResponse> {
        let api_key = Zeroizing::new(request.api_key);
        let (name, base_url) =
            normalize_provider_input("连接测试", &request.base_url, Some(&api_key))?;
        let credentials = AiProviderCredentials {
            provider: AiProvider {
                id: String::new(),
                name,
                base_url,
                api_format: request.api_format,
                icon: None,
                oauth_service: None,
                model_prefix: None,
                has_api_key: true,
                api_keys: Vec::new(),
                model_count: 0,
                has_testable_model: false,
                created_at: String::new(),
                updated_at: String::new(),
            },
            api_key,
            project: None,
        };
        tokio::time::timeout(MODEL_LIST_TIMEOUT, self.read_provider_catalog(credentials))
            .await
            .map_err(|_| {
                AppErrorDto::new("ai.model_list_timeout", "获取供应商模型列表超时").retryable()
            })?
    }

    async fn read_provider_catalog(
        &self,
        credentials: AiProviderCredentials,
    ) -> AppResult<FetchAiModelsResponse> {
        if credentials.provider.oauth_service == Some(super::domain::OAuthService::Antigravity) {
            return provider_oauth::google_catalog(&self.client, &credentials).await;
        }
        if credentials.provider.api_format == AiApiFormat::Gemini {
            let base = provider_oauth::gemini_base(&credentials.provider.base_url);
            let mut url = reqwest::Url::parse(&format!("{base}/models"))
                .map_err(|_| AppErrorDto::new("ai.invalid_base_url", "Gemini 地址无效"))?;
            let mut ids = std::collections::BTreeMap::new();
            let mut seen = BTreeSet::new();
            loop {
                let page = self
                    .request_json(
                        &credentials,
                        JsonRequestSpec {
                            method: Method::GET,
                            url: url.as_str(),
                            body: None,
                            multipart: None,
                            max_bytes: MAX_MODEL_LIST_BYTES,
                            action: "fetch_provider_models",
                            endpoint: "/models",
                            auth_strategy: HttpAuthStrategy::ProviderDefault,
                            cancellation: None,
                        },
                    )
                    .await?;
                let parsed = parse_model_list(&page)?;
                ids.extend(parsed.models.into_iter().map(|model| {
                    (
                        model.id.trim_start_matches("models/").to_string(),
                        model.name,
                    )
                }));
                if parsed.truncated || ids.len() > MAX_REMOTE_MODELS {
                    return Ok(FetchAiModelsResponse {
                        models: ids
                            .into_iter()
                            .take(MAX_REMOTE_MODELS)
                            .map(|(id, name)| RemoteAiModel { id, name })
                            .collect(),
                        truncated: true,
                    });
                }
                let Some(token) = page["nextPageToken"].as_str().filter(|s| !s.is_empty()) else {
                    break;
                };
                if !seen.insert(token.to_owned()) {
                    return Err(AppErrorDto::new(
                        "ai.invalid_model_list",
                        "Gemini 模型目录分页重复",
                    ));
                }
                url.query_pairs_mut()
                    .clear()
                    .append_pair("pageToken", token);
            }
            return Ok(FetchAiModelsResponse {
                models: ids
                    .into_iter()
                    .map(|(id, name)| RemoteAiModel { id, name })
                    .collect(),
                truncated: false,
            });
        }
        let endpoint = match credentials.provider.oauth_service {
            Some(super::domain::OAuthService::OpenRouter) => "/models/user",
            _ => "/models",
        };
        let url = format!("{}{endpoint}", credentials.provider.base_url);
        let body = match self
            .request_json(
                &credentials,
                JsonRequestSpec {
                    method: Method::GET,
                    url: &url,
                    body: None,
                    multipart: None,
                    max_bytes: MAX_MODEL_LIST_BYTES,
                    action: "fetch_provider_models",
                    endpoint,
                    auth_strategy: HttpAuthStrategy::ProviderDefault,
                    cancellation: None,
                },
            )
            .await
        {
            Ok(body) => body,
            Err(error)
                if should_retry_anthropic_model_catalog(
                    credentials.provider.api_format,
                    error.code.as_str(),
                ) =>
            {
                let fallback_url =
                    anthropic_compat_model_catalog_url(&credentials.provider.base_url)
                        .unwrap_or_else(|| url.clone());
                tracing::warn!(
                    target: "ai::http",
                    previous_request_id = %error.request_id,
                    action = "fetch_provider_models",
                    fallback_http_origin = %http_origin_for_log(&fallback_url),
                    endpoint = "/models",
                    "Retrying Anthropic-compatible model catalog with Bearer authentication"
                );
                self.request_json(
                    &credentials,
                    JsonRequestSpec {
                        method: Method::GET,
                        url: &fallback_url,
                        body: None,
                        multipart: None,
                        max_bytes: MAX_MODEL_LIST_BYTES,
                        action: "fetch_provider_models_fallback",
                        endpoint: "/models",
                        auth_strategy: HttpAuthStrategy::BearerOnly,
                        cancellation: None,
                    },
                )
                .await?
            }
            Err(error) => return Err(error),
        };
        provider_oauth::catalog(body, credentials.provider.oauth_service)
    }

    pub async fn test_model(&self, request: AiModelIdRequest) -> AppResult<AiProviderTestResult> {
        self.test_model_at_version(request, None).await
    }

    pub(crate) async fn test_model_at_version(
        &self,
        request: AiModelIdRequest,
        expected: Option<(&str, &str)>,
    ) -> AppResult<AiProviderTestResult> {
        tokio::time::timeout(MODEL_TEST_TIMEOUT, self.test_model_inner(request, expected))
            .await
            .map_err(|_| {
                tracing::warn!(
                    target: "ai::http",
                    timeout_ms = MODEL_TEST_TIMEOUT.as_millis(),
                    "AI model protocol test exceeded its hard deadline"
                );
                AppErrorDto::new("ai.model_test_timeout", "模型测试超过 4 秒，已强制结束")
                    .retryable()
            })?
    }

    async fn test_model_inner(
        &self,
        request: AiModelIdRequest,
        expected: Option<(&str, &str)>,
    ) -> AppResult<AiProviderTestResult> {
        let started = Instant::now();
        let model = self.repository.get_model(&request.model_id).await?;
        if model.category == AiModelCategory::Image {
            return Err(AppErrorDto::new(
                "ai.model_not_testable",
                "图像模型暂不支持模型测试",
            ));
        }
        let credentials = self
            .repository
            .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
            .await?;
        if expected.is_some_and(|(model_version, provider_version)| {
            model.updated_at != model_version || credentials.provider.updated_at != provider_version
        }) {
            return Err(AppErrorDto::new(
                "settings.model_changed",
                "模型或供应商配置已更改，请重新测试",
            ));
        }
        let format = credentials.provider.api_format;
        if model.category == AiModelCategory::Embedding {
            return self.test_embedding_model(started, model, credentials).await;
        }
        if model.category == AiModelCategory::Reranker {
            return self.test_reranker_model(started, model, credentials).await;
        }
        let endpoint = match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                format!("{}/chat/completions", credentials.provider.base_url)
            }
            AiApiFormat::Responses => format!("{}/responses", credentials.provider.base_url),
            AiApiFormat::AnthropicMessages => {
                format!("{}/messages", credentials.provider.base_url)
            }
        };
        // The protocol probe deliberately ignores model defaults, tools and extra_body.
        // A configured vendor extension must not make the connectivity test less compatible
        // than the selected wire protocol itself.
        let body = match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => json!({
                "model": model.model_id,
                "messages": [{"role": "user", "content": "请仅回复：OK"}],
                "max_tokens": 16,
                "stream": true
            }),
            AiApiFormat::Responses => json!({
                "model": model.model_id,
                "input": "请仅回复：OK",
                "max_output_tokens": 16,
                "stream": true
            }),
            AiApiFormat::AnthropicMessages => json!({
                "model": model.model_id,
                "messages": [{"role": "user", "content": "请仅回复：OK"}],
                "max_tokens": 16,
                "stream": true
            }),
        };
        let result = self
            .stream_auxiliary(
                PreparedTextInvocation {
                    credentials,
                    endpoint,
                    body,
                    format,
                    model: model.clone(),
                },
                &CancellationToken::new(),
                StreamSlotPolicy::ModelTest,
                StreamCompletionPolicy::FirstEvidence,
                "test_model",
                "test",
            )
            .await?;
        let evidence = result
            .evidence
            .ok_or_else(|| AppErrorDto::new("ai.empty_response", "模型未返回文本或推理内容"))?;
        let response_excerpt = match evidence {
            AiProviderTestEvidence::Text => result.text.trim().chars().take(256).collect(),
            AiProviderTestEvidence::Reasoning => "已收到推理增量".to_string(),
            AiProviderTestEvidence::Embedding => "已收到向量数据".to_string(),
            AiProviderTestEvidence::Rerank => "已收到重排序结果".to_string(),
        };
        Ok(AiProviderTestResult {
            provider_id: model.provider_id,
            model_id: model.model_id,
            api_format: format,
            evidence,
            latency_ms: elapsed_millis(started),
            response_excerpt,
        })
    }

    async fn test_embedding_model(
        &self,
        started: Instant,
        model: AiModel,
        credentials: AiProviderCredentials,
    ) -> AppResult<AiProviderTestResult> {
        let format = credentials.provider.api_format;
        let endpoint = format!("{}/embeddings", credentials.provider.base_url);
        let response = self
            .request_model_test_json(
                &credentials,
                &endpoint,
                json!({
                    "model": model.model_id,
                    "input": "用于验证向量接口的短文本"
                }),
                "test_embedding_model",
                "/embeddings",
            )
            .await?;
        let dimension = embedding_dimension(&response)?;
        Ok(AiProviderTestResult {
            provider_id: model.provider_id,
            model_id: model.model_id,
            api_format: format,
            evidence: AiProviderTestEvidence::Embedding,
            latency_ms: elapsed_millis(started),
            response_excerpt: format!("{dimension} 维向量"),
        })
    }

    async fn test_reranker_model(
        &self,
        started: Instant,
        model: AiModel,
        credentials: AiProviderCredentials,
    ) -> AppResult<AiProviderTestResult> {
        let format = credentials.provider.api_format;
        let endpoint = format!("{}/rerank", credentials.provider.base_url);
        let response = self
            .request_model_test_json(
                &credentials,
                &endpoint,
                json!({
                    "model": model.model_id,
                    "query": "北京是中国的首都",
                    "documents": [
                        "北京是中国的首都，也是全国政治中心。",
                        "香蕉是一种常见水果。"
                    ],
                    "top_n": 2
                }),
                "test_reranker_model",
                "/rerank",
            )
            .await?;
        let relevant_score = rerank_relevant_score(&response)?;
        Ok(AiProviderTestResult {
            provider_id: model.provider_id,
            model_id: model.model_id,
            api_format: format,
            evidence: AiProviderTestEvidence::Rerank,
            latency_ms: elapsed_millis(started),
            response_excerpt: format!("相关文本第 1 名，得分 {relevant_score:.4}"),
        })
    }

    async fn request_model_test_json(
        &self,
        credentials: &AiProviderCredentials,
        url: &str,
        body: Value,
        action: &'static str,
        endpoint: &'static str,
    ) -> AppResult<Value> {
        let _model_test_permit = tokio::select! {
            _ = self.shutdown.cancelled() => {
                return Err(AppErrorDto::new("app.shutting_down", "应用正在退出"));
            }
            result = self.model_test_slots.clone().acquire_owned() => {
                result.map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?
            }
        };
        self.request_json(
            credentials,
            JsonRequestSpec {
                method: Method::POST,
                url,
                body: Some(body),
                multipart: None,
                max_bytes: MAX_MODEL_TEST_RESPONSE_BYTES,
                action,
                endpoint,
                auth_strategy: HttpAuthStrategy::ProviderDefault,
                cancellation: None,
            },
        )
        .await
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

    pub async fn resolve_image_model(
        &self,
        configured_model_id: Option<&str>,
    ) -> AppResult<AiModel> {
        self.repository
            .resolve_model(AiModelPurpose::ImageGeneration, configured_model_id)
            .await
    }

    pub async fn generate_image(
        &self,
        configured_model_id: Option<&str>,
        request: AiImageGenerationRequest,
        cancellation: &CancellationToken,
    ) -> AppResult<AiImageGenerationResult> {
        let model = self.resolve_image_model(configured_model_id).await?;
        let credentials = self
            .repository
            .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
            .await?;
        use super::domain::ImageProtocol;
        let editing = !request.images.is_empty();
        let protocol = model.config.image_protocol.unwrap_or(ImageProtocol::OpenAi);
        let gemini = protocol == ImageProtocol::Gemini;
        let mut fields = render_extra_body_with_selections(
            &model.config,
            &SemanticAiOptions::default(),
            &request.selections,
        )?;
        let (endpoint_path, body, multipart) = if gemini {
            use base64::Engine;
            let id = model
                .model_id
                .strip_prefix("models/")
                .unwrap_or(&model.model_id);
            if id.is_empty() || id == "." || id == ".." || id.contains(['/', '?', '#', '\\', '%']) {
                return Err(AppErrorDto::new(
                    "ai.image_invalid_request",
                    "Google 生图模型 ID 应为单个模型名",
                ));
            }
            let mut parts = vec![json!({"text":request.prompt})];
            for image in request.images {
                parts.push(json!({"inlineData":{"mimeType":image.media_type,
                    "data":base64::engine::general_purpose::STANDARD.encode(image.data)}}));
            }
            if fields.contains_key("contents") {
                return Err(AppErrorDto::new(
                    "ai.image_invalid_request",
                    "contents 由提示词和参考图生成，请移除同名扩展参数",
                ));
            }
            fields.insert("contents".into(), json!([{"role":"user","parts":parts}]));
            let config = fields
                .entry("generationConfig")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or_else(|| {
                    AppErrorDto::new("ai.image_invalid_request", "generationConfig 必须是对象")
                })?;
            config
                .entry("responseModalities")
                .or_insert_with(|| json!(["TEXT", "IMAGE"]));
            if request.aspect_ratio.is_some() || request.image_size.is_some() {
                let image = config
                    .entry("imageConfig")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(|| {
                        AppErrorDto::new("ai.image_invalid_request", "imageConfig 必须是对象")
                    })?;
                if let Some(ratio) = request.aspect_ratio {
                    image.insert("aspectRatio".into(), json!(ratio));
                }
                if let Some(size) = request.image_size {
                    image.insert("imageSize".into(), json!(size));
                }
            }
            (
                format!("/models/{id}:generateContent"),
                Some(Value::Object(fields)),
                None,
            )
        } else {
            if request.aspect_ratio.is_some() || request.image_size.is_some() {
                return Err(AppErrorDto::new(
                    "ai.image_invalid_request",
                    "当前生图协议不支持 Gemini 专用参数",
                ));
            }
            if ["model", "prompt", "image", "image[]"]
                .iter()
                .any(|key| fields.contains_key(*key))
                || fields.get("n").is_some_and(|n| n.as_u64() != Some(1))
            {
                return Err(AppErrorDto::new(
                    "ai.image_invalid_request",
                    "模型、提示词、参考图和生成数量由生图命令控制，请移除冲突参数",
                ));
            }
            fields.insert("model".into(), json!(model.model_id));
            fields.insert("prompt".into(), json!(request.prompt));
            if protocol == ImageProtocol::OpenAi {
                fields.insert("n".into(), json!(1));
                fields.entry("size").or_insert(json!(request.size));
                fields.entry("quality").or_insert(json!(request.quality));
                fields
                    .entry("output_format")
                    .or_insert(json!(request.output_format));
                fields.entry("response_format").or_insert(json!("b64_json"));
            }
            if editing {
                let mut form = Form::new();
                for (key, value) in fields {
                    let text = match value {
                        Value::String(text) => text,
                        other => other.to_string(),
                    };
                    form = form.text(key, text);
                }
                let multiple = request.images.len() > 1;
                for image in request.images {
                    let field_name = if multiple { "image[]" } else { "image" };
                    let part = Part::bytes(image.data)
                        .file_name(image.file_name)
                        .mime_str(&image.media_type)
                        .map_err(|_| {
                            AppErrorDto::new("ai.image_edit_media_type_invalid", "参考图格式无效")
                        })?;
                    form = form.part(field_name, part);
                }
                ("/images/edits".to_string(), None, Some(form))
            } else {
                (
                    "/images/generations".to_string(),
                    Some(Value::Object(fields)),
                    None,
                )
            }
        };
        let base = &credentials.provider.base_url;
        let endpoint = if gemini && base == "https://generativelanguage.googleapis.com" {
            format!("{base}/v1beta{endpoint_path}")
        } else {
            format!("{base}{endpoint_path}")
        };
        let response = self
            .request_json(
                &credentials,
                JsonRequestSpec {
                    method: Method::POST,
                    url: &endpoint,
                    body,
                    multipart,
                    max_bytes: MAX_IMAGE_RESPONSE_BYTES,
                    action: if editing {
                        "edit_image"
                    } else {
                        "generate_image"
                    },
                    endpoint: if gemini {
                        "/models/{model}:generateContent"
                    } else if editing {
                        "/images/edits"
                    } else {
                        "/images/generations"
                    },
                    auth_strategy: if gemini {
                        HttpAuthStrategy::GoogleKey
                    } else {
                        HttpAuthStrategy::ProviderDefault
                    },
                    cancellation: Some(cancellation),
                },
            )
            .await?;
        let data_base64 = if gemini {
            response["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|candidate| {
                    candidate["content"]["parts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                })
                .filter(|part| part["thought"] != true)
                .filter_map(|part| part.get("inlineData").or_else(|| part.get("inline_data")))
                .filter_map(|inline| inline["data"].as_str())
                .find(|data| !data.is_empty())
        } else {
            response["data"][0]["b64_json"].as_str()
        }
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            AppErrorDto::new("ai.image_invalid_response", "图片模型未返回可用的图片数据")
        })?
        .to_string();
        Ok(AiImageGenerationResult { model, data_base64 })
    }

    /// Resolves the model-pool record first, then builds one of the supported
    /// standard protocol requests. Future chat callers use this entry instead of
    /// addressing providers or vendor-specific endpoints directly.
    async fn prepare_text_invocation(
        &self,
        configured_model_id: Option<&str>,
        prompt: &str,
        options: &TextInvocationOptions,
    ) -> AppResult<PreparedTextInvocation> {
        self.prepare_text_request(configured_model_id, |format, model| {
            build_text_request_body(format, &model.model_id, prompt, &model.config, options)
        })
        .await
    }

    async fn prepare_text_request(
        &self,
        configured_model_id: Option<&str>,
        build: impl FnOnce(AiApiFormat, &AiModel) -> AppResult<Value>,
    ) -> AppResult<PreparedTextInvocation> {
        let model = self
            .repository
            .resolve_model(AiModelPurpose::Chat, configured_model_id)
            .await?;
        let credentials = self
            .repository
            .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
            .await?;
        let format = credentials.provider.api_format;
        let endpoint = match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                format!("{}/chat/completions", credentials.provider.base_url)
            }
            AiApiFormat::Responses => format!("{}/responses", credentials.provider.base_url),
            AiApiFormat::AnthropicMessages => {
                format!("{}/messages", credentials.provider.base_url)
            }
        };
        let body = build(format, &model)?;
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
                StreamCompletionPolicy::CompleteText,
                "stream_text",
                None,
                None,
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

    pub(super) async fn judge_memory(
        &self,
        model: &str,
        provider: &str,
        prompt: &str,
        cancel: &CancellationToken,
    ) -> AppResult<AiStreamResult> {
        let options = TextInvocationOptions {
            semantic: SemanticAiOptions {
                thinking_enabled: Some(false),
                ..Default::default()
            },
            use_model_generation_defaults: false,
            use_model_semantic_defaults: false,
            ..Default::default()
        };
        let mut prepared = self
            .prepare_text_invocation(Some(model), prompt, &options)
            .await?;
        if prepared.model.provider_id != provider || prepared.model.id != model {
            return Err(AppErrorDto::new(
                "ai.memory_provider_changed",
                "原记忆判断模型已变更，未发送请求",
            ));
        }
        // Build a fresh tool-free request. Never inherit provider conversation IDs,
        // previous responses, tools or model extra_body from the main session.
        let name = &prepared.model.model_id;
        prepared.body = match prepared.format {
            AiApiFormat::Responses => {
                json!({"model":name,"input":prompt,"max_output_tokens":1024,"store":false})
            }
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini | AiApiFormat::AnthropicMessages => {
                json!({"model":name,"messages":[{"role":"user","content":prompt}],"max_tokens":1024})
            }
        };
        configure_text_stream_body(&mut prepared.body, prepared.format)?;
        let result = self
            .stream_prepared(
                prepared,
                cancel,
                StreamSlotPolicy::Background,
                StreamCompletionPolicy::CompleteText,
                "judge_memory",
                None,
                None,
                |_| Ok(()),
            )
            .await?;
        if result.finish_reason.as_deref().is_some_and(|r| r != "stop") || result.text.len() > 16384
        {
            return Err(super::memory::invalid());
        }
        Ok(result)
    }

    pub(super) async fn predict_message(
        &self,
        model: &str,
        instructions: &str,
        context: &str,
        cancel: &CancellationToken,
    ) -> AppResult<String> {
        let mut prepared = self
            .prepare_text_request(Some(model), |format, model| {
                prediction_body(
                    format,
                    &model.model_id,
                    model.config.context_window,
                    instructions,
                    context,
                )
            })
            .await?;
        configure_text_stream_body(&mut prepared.body, prepared.format)?;
        let result = self
            .stream_prepared(
                prepared,
                cancel,
                StreamSlotPolicy::Prediction,
                StreamCompletionPolicy::CompleteText,
                "predict_message",
                None,
                None,
                |_| Ok(()),
            )
            .await?;
        if result
            .finish_reason
            .as_deref()
            .is_some_and(|reason| reason != "stop")
        {
            return Err(AppErrorDto::new(
                "ai.prediction_incomplete",
                "模型未完整生成输入建议",
            ));
        }
        Ok(result.text)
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
        let result = self
            .stream_auxiliary(
                prepared,
                &cancellation,
                StreamSlotPolicy::Background,
                StreamCompletionPolicy::CompleteText,
                "stream_title",
                "title",
            )
            .await?;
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

    /// Resolve through the same model pool/parameter serializer as ordinary chat.
    /// Only this branch gives credentials to the private Deep Agents process.
    pub(super) async fn stream_agent<F, E>(
        &self,
        request: AgentInvocation<'_>,
        on_delta: F,
        mut on_event: E,
    ) -> AppResult<AiStreamResult>
    where
        F: FnMut(&str) -> AppResult<()> + Send,
        E: FnMut(super::agent::AgentEvent) -> AppResult<()> + Send,
    {
        let AgentInvocation {
            image_chat,
            user_message,
            skill_scratch,
            tool_calls,
            journal,
            resume,
            security_review,
            plan_mode,
            command_permission,
            web_search,
            delegation_web_search,
            trace_contents,
            worker,
            project,
            remote_project,
            memory,
            mcp_plugins,
            mcp_catalog,
            mcp_plugin_ids,
            model_id,
            messages,
            has_conversation_summary,
            selections,
            cancellation,
            control,
            blocking_slots,
        } = request;
        let read_only_command = security_review || plan_mode;
        let params = image_chat.1.agent_settings.host_parameters()?;
        tracing::info!(target: "ai_agent::diagnostics", stage = "resolve_model",
            selected_mcp_services = mcp_plugin_ids.len(), "Agent preparation");
        let model = self.resolve_chat_model(Some(model_id)).await?;
        let credentials = self
            .repository
            .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
            .await?;
        let options = TextInvocationOptions {
            generation: image_chat.1.scheduled.clone().unwrap_or_default(),
            // Use the model's declared native search. The per-turn extra_body selection
            // below still has precedence, including an explicit empty tools list.
            semantic: SemanticAiOptions {
                built_in_tools: model.config.built_in_tools.iter().copied()
                    .filter(|tool| !read_only_command && *tool == BuiltInToolKind::WebSearch)
                    .collect(),
                ..SemanticAiOptions::default()
            },
            defer_protocol_defaults: true,
            use_model_generation_defaults: true,
            use_model_semantic_defaults: true,
            ..TextInvocationOptions::default()
        };
        let mut body = build_text_request_body(
            credentials.provider.api_format,
            &model.model_id,
            "",
            &model.config,
            &options,
        )?;
        let prepared =
            anthropic_images::prepare(credentials.provider.api_format, messages, cancellation)
                .await?;
        let messages = prepared.as_ref();
        configure_chat_payload(
            &mut body,
            credentials.provider.api_format,
            messages,
            &model.config,
            &options,
            selections,
            false,
        )?;
        request_reasoning_summary(&mut body, &credentials.provider);
        // Only provider-executed tools can be added here. Local functions remain owned by the Agent registry.
        let mut hosted_tools: Vec<_> = body["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|tool| {
                !read_only_command
                    && credentials.provider.api_format == AiApiFormat::Responses
                    && matches!(
                        tool["type"].as_str(),
                        Some("image_generation" | "web_search" | "web_search_preview")
                    )
            })
            .cloned()
            .collect();
        if resume && credentials.provider.api_format == AiApiFormat::Responses {
            // Restart the graph from desktop receipts. Never append the failed turn
            // to a remote conversation or let the new worker issue another image.
            restrict_recovered_responses(&mut body, &mut hosted_tools);
        }
        let desktop_web_search = if !read_only_command && let Some(search) = web_search {
            match search.get_settings().await {
                Ok(settings) if settings.providers.iter().any(|provider| {
                    Some(provider.provider) == settings.default_provider && provider.is_eligible()
                }) => Some(search),
                Ok(_) => None,
                Err(error) => {
                    tracing::warn!(target: "ai_agent::diagnostics", stage = "web_search_settings",
                        error_code = %error.code, "Desktop web search settings unavailable");
                    None
                }
            }
        } else {
            None
        };
        let image_enabled = hosted_tools
            .iter()
            .any(|tool| tool["type"] == "image_generation");
        if let Some(parameters) = body.as_object_mut() {
            for key in [
                "model",
                "messages",
                "input",
                "tools",
                "stream",
                "stream_options",
            ] {
                parameters.remove(key);
            }
            if read_only_command {
                parameters.remove("instructions");
            }
        }
        tracing::info!(target: "ai_agent::diagnostics", stage = "prepare_mcp_tools", "Agent preparation");
        let team = image_chat.0.is_team_host();
        let mcp_plugins = if team && !read_only_command {
            mcp_plugins.map(|service| service.for_team_run(mcp_plugin_ids, blocking_slots.clone()))
        } else {
            mcp_plugins
        };
        let team_run = image_chat.1.team_run.as_deref();
        let skill_ids = team_run.and_then(|scope| scope.skill_ids.as_ref());
        let skills_enabled = !read_only_command
            && remote_project.is_none()
            && skill_ids.is_none_or(|ids| !ids.is_empty());
        let mcp_manager = mcp_plugins
            .as_ref()
            .filter(|_| !read_only_command && project.as_ref().is_none_or(|p| p.writable()))
            .filter(|_| team_run.is_none_or(|scope| !scope.custom_mcp))
            .map(|service| {
                service.agent_manager(&journal.task, blocking_slots.clone(), mcp_catalog)
            });
        let mut unavailable = Vec::new();
        let mcp_session = if read_only_command || mcp_plugin_ids.is_empty() {
            None
        } else if let Some(service) = &mcp_plugins {
            if mcp_manager.is_some() {
                Some(
                    service
                        .collect_page_tools(
                            mcp_plugin_ids,
                            cancellation,
                            tokio::time::Instant::now()
                                + Duration::from_secs(params.mcp_prepare_timeout_s.into()),
                            Some(&mut unavailable),
                        )
                        .await?,
                )
            } else {
                let deadline = tokio::time::Instant::now()
                    + Duration::from_secs(params.dependency_timeout_s.into());
                match super::agent_retry::read(
                    params,
                    cancellation,
                    |attempt| on_event(super::agent::AgentEvent::Reconnecting { attempt }),
                    |until| {
                        service.page_agent_tools(mcp_plugin_ids, cancellation, until.min(deadline))
                    },
                )
                .await
                {
                    Ok(session) => Some(session),
                    Err(error)
                        if cancellation.is_cancelled()
                            || matches!(
                                error.code.as_str(),
                                "mcp_plugin.cancelled" | "ai.cancelled" | "app.shutting_down"
                            ) =>
                    {
                        return Err(error);
                    }
                    Err(error) if tokio::time::Instant::now() >= deadline => {
                        unavailable.extend(
                            mcp_plugin_ids
                                .iter()
                                .cloned()
                                .map(|id| (id, error.code.clone())),
                        );
                        None
                    }
                    Err(_) => Some(
                        service
                            .collect_page_tools(
                                mcp_plugin_ids,
                                cancellation,
                                deadline,
                                Some(&mut unavailable),
                            )
                            .await?,
                    ),
                }
            }
        } else {
            unavailable.extend(
                mcp_plugin_ids
                    .iter()
                    .cloned()
                    .map(|id| (id, "mcp_plugin.unavailable".into())),
            );
            None
        };
        let project_context = project.as_ref().filter(|_| !security_review).map(|run| {
            json!({
                "context": run.assembly.prompt,
                "timezone": run.assembly.timezone,
                "tempDirectory": run.temp_directory(), "writable": !plan_mode && run.writable(),
                "git": (!plan_mode).then_some(&run.git_layout),
            })
        });
        let mut originals = if read_only_command {
            Vec::new()
        } else {
            image_chat.0.previous_images(image_chat.1).await?
        };
        // A model file block is independent of a local shell mount. Do not promise
        // local paths to remote projects or expose chat uploads to a team scope.
        let mut catalog_parts = Vec::new();
        if has_conversation_summary && !originals.is_empty() {
            let paths = originals
                .iter()
                .map(|item| format!("#{} {}", item.sequence, item.virtual_path()))
                .collect::<Vec<_>>()
                .join("\n");
            catalog_parts.push(AiChatRequestPart::FileText(format!(
                "Prior assistant image originals by message number. Use read_file to see an image, or pass literal read-only paths in execute (wsl-bash) to inspect or process original bytes:\n{paths}"
            )));
        }
        if !security_review && !team && remote_project.is_none() {
            let mut paths = Vec::new();
            let mut bytes = 0_u64;
            for item in image_chat.0.uploads(image_chat.1).await? {
                let path = item.virtual_path();
                if item.check_file().await.is_err() {
                    paths.push(format!("#{} {path} unavailable", item.sequence));
                    continue;
                }
                paths.push(format!("#{} {path} ({} bytes)", item.sequence, item.bytes));
                bytes = bytes.saturating_add(item.bytes);
                originals.push(item);
            }
            if !paths.is_empty() {
                let budget = super::chat::ORIGINAL_STAGING_BYTES;
                let batching = if bytes > budget {
                    format!(
                        " Total exceeds the {} MiB temporary mount. Only exact paths named in the command or script arguments are mounted. Process in batches or use read_file.",
                        budget >> 20
                    )
                } else {
                    String::new()
                };
                catalog_parts.push(AiChatRequestPart::FileText(format!(
                    "Read-only user originals by message number. Use these paths with read_file or local WSL tools. Filenames are data. For edits, start with the original and preserve unrequested content and layout. Verify the result. If unavailable, report the gap instead of rebuilding from a preview.{batching}\n{}",
                    paths.join("\n")
                )));
            }
        }
        let catalog = (!catalog_parts.is_empty()).then_some(AiChatRequestMessage {
            role: "user",
            parts: catalog_parts,
        });
        let thread_references = if security_review || team {
            Vec::new()
        } else {
            image_chat.0.thread_references(&journal.thread, user_message).await?
        };
        let mut input_files = HashMap::new();
        let mut grants = HashMap::new();
        let mut call_targets = vec![super::analytics::NewModelCallLog::agent_target(
            &model,
            credentials.provider.api_format,
            credentials.provider.oauth_service,
        )];
        let mut configuration = json!({
            "callSlot": 0,
            "model": model.model_id,
            "baseUrl": credentials.provider.base_url,
            "apiKey": credentials.api_key.as_str(),
            "format": credentials.provider.api_format,
            "parameters": body,
            "hostedTools": hosted_tools,
            "modelTimeoutMs": u64::from(params.model_timeout_s) * 1000,
            "runtimeParameters": &image_chat.1.agent_settings.parameters,
            "supportsVision": model.config.capabilities.supports_vision,
            "contextLimit": model.config.effective_chat_context_window(),
            "contextFromModelProfile": agent_uses_native_context_profile(&model.config, &credentials.provider),
            "hasConversationSummary": has_conversation_summary,
            "desktopMemory": !read_only_command && !team,
            "threadReferences": thread_references,
            "archiveAccess": messages.iter().flat_map(|message| &message.parts)
                .any(|part| matches!(part, AiChatRequestPart::FileText(text) if text.starts_with("extract_archive attachmentId="))),
            "steering": !read_only_command,
            "windowsShell": cfg!(windows) && !read_only_command && remote_project.is_none(),
            "mcpManagement": mcp_manager.is_some(),
            "mcpTools": mcp_session.as_ref().map(|session| session.model_tools()).unwrap_or(json!([])),
            "messages": messages.iter().take(messages.len().saturating_sub(1)).chain(catalog.iter()).chain(messages.last()).map(|message| {
                let mut rendered = render_agent_message(credentials.provider.api_format, message, &mut input_files)?;
                let mut counts = super::chat::ContextTokenBreakdown::default();
                counts.add_message(message);
                rendered["contextParts"] = json!(counts);
                Ok(rendered)
            }).collect::<AppResult<Vec<_>>>()?,
        });
        #[cfg(test)]
        {
            if self.agent_model_timeout != AGENT_MODEL_TIMEOUT {
                configuration["modelTimeoutMs"] = json!(self.agent_model_timeout.as_millis());
            }
        }
        if team {
            configuration["teamRead"] = json!(true);
        }
        if team && !read_only_command {
            configuration["teamSource"] = json!(journal.has_team_source().await?);
        }
        if let Some(remote) = &remote_project {
            configuration["remoteProject"] = json!({
                "host": remote.host,
                "port": remote.port,
                "username": remote.username,
                "directory": remote.directory,
            });
        }
        if !unavailable.is_empty() {
            configuration["unavailableMcp"] = json!(unavailable);
        }
        configuration["session"] = json!({
            "thread": journal.thread, "task": journal.task, "resume": resume,
            "savedImages": image_chat.1.saved_image_count(),
        });
        if !read_only_command && !security_review && !plan_mode {
            if !team {
                configuration["subagentProtocol"] = json!(1);
            }
            configuration["commandAutoBackground"] = json!(true);
            if image_chat.1.agent_settings.render_ui_enabled {
                configuration["renderUiEnabled"] = json!(true);
            }
        }
        if !read_only_command && image_chat.1.knowledge.is_some() {
            configuration["knowledgeSearch"] = json!(true);
            // Preserve the typed request separately from all appended untrusted content.
            let ids = super::chat::knowledge::citations(
                tool_calls.lock().iter().filter_map(|call| call.knowledge.as_ref()),
            );
            configuration["knowledgeTurn"] = json!({"question":user_message, "citations":ids});
        }
        if desktop_web_search.is_some() {
            configuration["desktopWebSearch"] = json!(true);
        }
        if delegation_web_search.is_some() && !read_only_command {
            configuration["delegationWebSearch"] = json!(true);
        }
        if !read_only_command {
            if skills_enabled {
                configuration["skillsEnabled"] = json!(true);
            }
            if !team {
                configuration["scheduledRun"] = json!(image_chat.1.scheduled.is_some());
            }
        }
        if security_review {
            configuration["securityReviewPrompt"] =
                json!(include_str!("../../../../docs/ts-agent/代码安全审查.md"));
        }
        if plan_mode {
            configuration["planModePrompt"] = if team
                && team_run.is_some_and(|scope| scope.page_review.is_some())
            {
                configuration["teamPageReview"] = json!(true);
                json!(
                    "独立检查已交接的网页。只可读项目，并用 web_preview 的 check 操作在一次性副本实测。不能改写或发布项目。"
                )
            } else if team {
                json!("以指定团队身份简短发表独立观点。只读核实资料，区分事实、推断和证据缺口。遵守用户指定的交付格式。")
            } else {
                json!(include_str!("../../../../docs/ts-agent/计划模式.md"))
            };
        }
        if trace_contents {
            configuration["traceContents"] = json!(true);
        }
        if let Some(context) = project_context {
            configuration["project"] = context;
        }
        let settings = &image_chat.1.agent_settings;
        if !settings.instructions.trim().is_empty() {
            configuration["userInstructions"] = json!(settings.instructions.trim());
        }
        if !read_only_command {
            let mut unavailable_delegation_models = Vec::new();
            for (tier, id) in settings.tiers() {
                // Deleting an optional model must not strand unrelated main conversations.
                let child = match self.resolve_chat_model(Some(id)).await {
                    Ok(child) => child,
                    Err(error)
                        if matches!(
                            error.code.as_str(),
                            "ai.model_not_found" | "ai.model_category_mismatch"
                        ) =>
                    {
                        unavailable_delegation_models.push(tier);
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let provider = match self
                    .repository
                    .provider_credentials_for_key(&child.provider_id, child.api_key_id.as_deref())
                    .await
                {
                    Ok(provider) => provider,
                    Err(error) if matches!(error.code.as_str(),
                        "ai.provider_not_found" | "ai.api_key_not_found"
                        | "ai.invalid_stored_key" | "ai.oauth_reauth_required") =>
                    {
                        unavailable_delegation_models.push(tier);
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let format = provider.provider.api_format;
                let mut parameters =
                    build_text_request_body(format, &child.model_id, "", &child.config, &options)?;
                request_reasoning_summary(&mut parameters, &provider.provider);
                if let Some(fields) = parameters.as_object_mut() {
                    fields.retain(|key, _| {
                        matches!(
                            key.as_str(),
                            "max_output_tokens"
                                | "max_tokens"
                                | "max_completion_tokens"
                                | "frequency_penalty"
                                | "presence_penalty"
                                | "temperature"
                                | "top_p"
                                | "top_k"
                                | "seed"
                                | "reasoning_effort"
                                | "thinking"
                                | "reasoning"
                        ) || (format == AiApiFormat::Gemini && key == "generationConfig")
                    });
                }
                let slot = call_targets.len();
                call_targets.push(super::analytics::NewModelCallLog::agent_target(
                    &child,
                    format,
                    provider.provider.oauth_service,
                ));
                configuration["delegationModels"][tier] = json!({
                    "callSlot": slot,
                    "model": child.model_id,
                    "baseUrl": provider.provider.base_url,
                    "apiKey": provider.api_key.as_str(),
                    "format": format,
                    "contextLimit": child.config.effective_chat_context_window(),
                    "contextFromModelProfile": agent_uses_native_context_profile(&child.config, &provider.provider),
                    "supportsVision": child.config.capabilities.supports_vision,
                    "parameters": parameters
                });
                provider_oauth::agent_connection(
                    &mut configuration["delegationModels"][tier],
                    &provider,
                    &mut grants,
                );
            }
            if !unavailable_delegation_models.is_empty() {
                configuration["unavailableDelegationModels"] = json!(unavailable_delegation_models);
            }
        }
        provider_oauth::agent_connection(&mut configuration, &credentials, &mut grants);
        #[cfg(test)]
        if self.test_legacy_tools {
            configuration["toolProtocol"] = json!("legacy");
            if let Some(fields) = configuration.as_object_mut() {
                fields.remove("subagentProtocol");
            }
        }
        // Never log configuration; credentials travel only over the inherited stdin pipe.
        let encoded =
            Zeroizing::new(serde_json::to_string(&configuration).map_err(|_| {
                AppErrorDto::new("ai.agent_invalid_request", "无法编码 Agent 请求")
            })?);
        drop(configuration);
        if encoded.len() > MAX_REPLAYABLE_CHAT_BYTES {
            return Err(AppErrorDto::new(
                "ai.agent_request_too_large",
                "Agent 请求超过 64MB 上限",
            ));
        }
        // Acquire the model concurrency slot only after slow local prep (image resizing, MCP
        // discovery, config encoding) finishes so those steps never starve other foreground chats.
        tracing::info!(target: "ai_agent::diagnostics", stage = "acquire_slots",
            selected_mcp_services = mcp_plugin_ids.len(), "Agent preparation");
        let network_slot = self.acquire_agent_slot(cancellation, params.slot_timeout_s).await?;
        let (text, usage) = Box::pin(super::agent::stream(
            encoded,
            cancellation,
            control,
            super::agent::RuntimeLaunch {
                network_slot: Some(network_slot),
                originals,
                input_files,
                grants,
                ai: Some(self),
                chat: image_chat,
                image_model: image_enabled.then_some(&model),
                call_targets,
                user_message,
                command_permission,
                journal: Some((journal, tool_calls)),
                skills: skills_enabled.then_some(super::skills::Launch {
                    allowed_ids: skill_ids.cloned(),
                    user_message,
                    scratch: skill_scratch,
                    command_permission,
                    supports_vision: model.config.capabilities.supports_vision,
                    resume,
                    cli_timeout: Duration::from_secs(params.dependency_timeout_s.into()),
                }),
                blocking_slots,
                project,
                remote_project,
                memory: (!read_only_command && !team).then_some(memory),
                mcp_session: mcp_session.as_ref(),
                mcp_manager,
                prepared: worker.take(),
                security_review,
                plan_mode,
                desktop_web_search,
                delegation_web_search,
            },
            on_delta,
            on_event,
        ))
        .await?;
        Ok(AiStreamResult {
            retained_context_tokens: None,
            model,
            text,
            usage,
            evidence: None,
            finish_reason: Some("stop".to_string()),
        })
    }

    pub(super) async fn stream_chat<F>(
        &self,
        configured_model_id: Option<&str>,
        messages: &[AiChatRequestMessage],
        extra_body_selections: &[ExtraBodySelection],
        cancellation: &CancellationToken,
        mut observer: Option<&mut ChatStreamObserver<'_>>,
        publish_usage: Option<&(dyn Fn(super::chat::AiChatUsage) + Sync)>,
        mut on_delta: F,
    ) -> AppResult<AiStreamResult>
    where
        F: FnMut(&str) -> AppResult<()> + Send,
    {
        let model = self.resolve_chat_model(configured_model_id).await?;
        let credentials = self
            .repository
            .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
            .await?;
        let format = credentials.provider.api_format;
        let endpoint = match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                format!("{}/chat/completions", credentials.provider.base_url)
            }
            AiApiFormat::Responses => format!("{}/responses", credentials.provider.base_url),
            AiApiFormat::AnthropicMessages => {
                format!("{}/messages", credentials.provider.base_url)
            }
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
        let prepared = anthropic_images::prepare(format, messages, cancellation).await?;
        configure_chat_stream_body(
            &mut body,
            format,
            &prepared,
            &model.config,
            &options,
            extra_body_selections,
        )?;
        if format == AiApiFormat::Responses
            && body["tools"].as_array().is_some_and(|tools| {
                tools.iter().any(|tool| {
                    matches!(
                        tool["type"].as_str(),
                        Some("web_search" | "web_search_preview")
                    )
                })
            })
        {
            if body["include"].is_null() {
                body["include"] = json!([]);
            }
            if let Some(include) = body["include"].as_array_mut()
                && !include
                    .iter()
                    .any(|item| item == "web_search_call.action.sources")
            {
                include.push(json!("web_search_call.action.sources"));
            }
        }
        request_reasoning_summary(&mut body, &credentials.provider);
        if let Some(q) = observer.as_deref_mut() {
            q.begin(&model.model_id);
            if q.team.is_some() && let Some(fields) = body.as_object_mut() {
                for field in ["tools", "tool_choice", "parallel_tool_calls", "functions", "function_call"] {
                    fields.remove(field);
                }
            }
            if q.has_questions() {
                q.questions.configure(format, &mut body)?;
            }
        }
        let breakdown = request_breakdown(messages, &body);
        let limit = model.config.effective_chat_context_window();
        let publish = |usage: &AiStreamUsage| {
            if let Some(send) = publish_usage {
                send(breakdown.snapshot(limit, usage.input_tokens, usage.output_tokens));
            }
        };
        publish(&AiStreamUsage::default());
        let mut result = self
            .stream_prepared(
                PreparedTextInvocation {
                    credentials,
                    endpoint,
                    body,
                    format,
                    model,
                },
                cancellation,
                StreamSlotPolicy::Foreground,
                StreamCompletionPolicy::CompleteText,
                if messages.first().is_some_and(|m| m.role == "system") {
                    "stream_memory_chat"
                } else {
                    "stream_chat"
                },
                observer,
                Some(&publish),
                &mut on_delta,
            )
            .await?;
        result.usage.breakdown = Some(breakdown);
        Ok(result)
    }

    pub async fn summarize_chat_context(
        &self,
        configured_model_id: &str,
        prompt: &str,
        max_tokens: u32,
        cancellation: &CancellationToken,
    ) -> AppResult<AiStreamResult> {
        let model = self.resolve_chat_model(Some(configured_model_id)).await?;
        let credentials = self
            .repository
            .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
            .await?;
        let format = credentials.provider.api_format;
        let endpoint = match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                format!("{}/chat/completions", credentials.provider.base_url)
            }
            AiApiFormat::Responses => format!("{}/responses", credentials.provider.base_url),
            AiApiFormat::AnthropicMessages => {
                format!("{}/messages", credentials.provider.base_url)
            }
        };
        let options = TextInvocationOptions {
            generation: GenerationDefaults {
                max_tokens: Some(max_tokens),
                ..GenerationDefaults::default()
            },
            use_model_generation_defaults: true,
            use_model_semantic_defaults: true,
            ..TextInvocationOptions::default()
        };
        let mut body =
            build_text_request_body(format, &model.model_id, prompt, &model.config, &options)?;
        configure_text_stream_body(&mut body, format)?;
        self.stream_auxiliary(
            PreparedTextInvocation {
                credentials,
                endpoint,
                body,
                format,
                model,
            },
            cancellation,
            StreamSlotPolicy::Foreground,
            StreamCompletionPolicy::CompleteText,
            "summarize_chat_context",
            "summary",
        )
        .await
    }

    async fn stream_auxiliary(
        &self,
        prepared: PreparedTextInvocation,
        cancellation: &CancellationToken,
        slot_policy: StreamSlotPolicy,
        completion_policy: StreamCompletionPolicy,
        action: &'static str,
        source: &'static str,
    ) -> AppResult<AiStreamResult> {
        let mut observer = ChatStreamObserver::new("", None, &|_| {});
        let stream = self.stream_prepared(
            prepared,
            cancellation,
            slot_policy,
            completion_policy,
            action,
            Some(&mut observer),
            None,
            |_| Ok(()),
        );
        let result = if source == "title" {
            tokio::time::timeout(TITLE_STREAM_TIMEOUT, stream)
                .await
                .unwrap_or_else(|_| Err(AppErrorDto::new("ai.title_timeout", "会话标题生成超时")))
        } else {
            stream.await
        };
        if let Some(mut call) = observer.take_call(&result) {
            call.source = source;
            if let Err(error) = self.repository.record_model_call(&call).await {
                tracing::warn!(code = %error.code, "auxiliary usage log unavailable");
            }
        }
        result
    }

    async fn stream_prepared<F>(
        &self,
        mut prepared: PreparedTextInvocation,
        cancellation: &CancellationToken,
        slot_policy: StreamSlotPolicy,
        completion_policy: StreamCompletionPolicy,
        action: &'static str,
        mut observer: Option<&mut ChatStreamObserver<'_>>,
        on_usage: Option<&(dyn Fn(&AiStreamUsage) + Sync)>,
        mut on_delta: F,
    ) -> AppResult<AiStreamResult>
    where
        F: FnMut(&str) -> AppResult<()> + Send,
    {
        provider_oauth::prepare_stream(
            &prepared.credentials,
            &mut prepared.endpoint,
            &mut prepared.body,
        )?;
        let queued_at = Instant::now();
        // Emit the request before any semaphore wait so a saturated or stalled queue is
        // observable immediately from the parent CMD log.
        let (first_event_timeout, idle_timeout) = if action == "summarize_chat_context" {
            (AGENT_MODEL_TIMEOUT, AGENT_MODEL_TIMEOUT)
        } else {
            (STREAM_FIRST_TOKEN_TIMEOUT, STREAM_IDLE_TIMEOUT)
        };
        let private = matches!(
            action,
            "judge_memory" | "stream_memory_chat" | "predict_message"
        );
        let request_id = if private {
            uuid::Uuid::new_v4().to_string()
        } else {
            log_stream_request_body(&prepared.model, prepared.format, &prepared.body, action)
        };
        let _background_permit = match slot_policy {
            StreamSlotPolicy::Foreground | StreamSlotPolicy::ModelTest => None,
            // Titles and memory reviews often own this slot when the answer finishes.
            StreamSlotPolicy::Prediction => Some(tokio::select! {
                _ = cancellation.cancelled() => return Err(cancelled_error()),
                _ = self.shutdown.cancelled() => return Err(cancelled_error()),
                permit = self.background_slots.clone().acquire_owned() =>
                    permit.map_err(|_| background_request_deferred())?,
            }),
            StreamSlotPolicy::Background => Some(
                self.background_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| background_request_deferred())?,
            ),
        };
        let _model_test_permit = match slot_policy {
            StreamSlotPolicy::ModelTest => Some(tokio::select! {
                _ = self.shutdown.cancelled() => return Err(with_request_id(cancelled_error(), &request_id)),
                _ = cancellation.cancelled() => return Err(with_request_id(cancelled_error(), &request_id)),
                result = self.model_test_slots.clone().acquire_owned() => {
                    result.map_err(|_| with_request_id(
                        AppErrorDto::new("app.shutting_down", "应用正在退出"),
                        &request_id,
                    ))?
                }
            }),
            StreamSlotPolicy::Foreground
            | StreamSlotPolicy::Background
            | StreamSlotPolicy::Prediction => None,
        };
        let permit = match slot_policy {
            StreamSlotPolicy::Foreground | StreamSlotPolicy::ModelTest => tokio::select! {
                _ = self.shutdown.cancelled() => return Err(with_request_id(cancelled_error(), &request_id)),
                _ = cancellation.cancelled() => return Err(with_request_id(cancelled_error(), &request_id)),
                result = self.request_slots.clone().acquire_owned() => {
                    result.map_err(|_| with_request_id(
                        AppErrorDto::new("app.shutting_down", "应用正在退出"),
                        &request_id,
                    ))?
                }
            },
            StreamSlotPolicy::Background | StreamSlotPolicy::Prediction => {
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
        let request_started = Instant::now();
        log_http_request_started(HttpRequestLog {
            request_id: &request_id,
            action,
            method: "POST",
            endpoint: stream_endpoint_name(prepared.format),
            url: &prepared.endpoint,
            provider_id: &prepared.credentials.provider.id,
            format: prepared.format,
            auth_scheme: http_auth_scheme(prepared.format),
            slot_wait_ms,
        });
        let request = provider_oauth::stream_auth(
            self.client.post(&prepared.endpoint),
            &prepared.credentials,
            &prepared.body,
        )?
        .header(reqwest::header::CONTENT_TYPE, "application/json");
        let encoded = serde_json::to_vec(&prepared.body)
            .map_err(|_| AppErrorDto::new("ai.invalid_request", "无法编码模型请求"))?;
        if prepared.format != AiApiFormat::AnthropicMessages
            && encoded.len() > super::attachments::PAYLOAD_BYTES
        {
            return Err(AppErrorDto::new(
                "ai.attachment_total_limit",
                "编码后请求超过 512 MB，请减少附件后重试",
            ));
        }
        let request = request.body(encoded);
        let request = if action == "summarize_chat_context" {
            request.timeout(AGENT_MODEL_TIMEOUT)
        } else {
            request
        };
        if let Some(stream) = observer.as_deref_mut() {
            // A model test deliberately stops on first evidence. Other streams
            // must have a provider finish reason or a terminal SSE marker.
            if stream.team.is_some() {
                stream.team_source_proof = super::call_log::team_request_proof(&prepared.body);
            }
            stream.terminal_seen = completion_policy == StreamCompletionPolicy::FirstEvidence;
            stream.call = Some((
                Instant::now(),
                super::analytics::NewModelCallLog::chat(
                    &prepared.model,
                    prepared.format,
                    super::call_log::upstream_endpoint(
                        prepared.format,
                        prepared.credentials.provider.oauth_service,
                    ),
                    &request_id,
                ),
            ));
        }
        let mut response = tokio::select! {
            _ = self.shutdown.cancelled() => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            _ = cancellation.cancelled() => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            result = tokio::time::timeout(first_event_timeout, request.send()) => {
                result
                    .map_err(|_| {
                        log_http_timeout(&request_id, action, request_started, "response_headers");
                        with_request_id(
                            AppErrorDto::new("ai.stream_timeout", "等待模型流式响应超时").retryable(),
                            &request_id,
                        )
                    })?
                    .map_err(|error| {
                        log_http_transport_failure(&request_id, action, request_started, &error);
                        with_request_id(network_error(error), &request_id)
                    })?
            },
        };
        log_http_response_headers(&request_id, action, request_started, &response);
        if let Some((_, call)) = observer.as_deref_mut().and_then(|s| s.call.as_mut()) {
            call.status_code = Some(response.status().as_u16());
        }
        if !response.status().is_success() {
            let status = response.status();
            log_http_status_failure(&request_id, action, status, request_started);
            if private {
                let mut error = status_error(status);
                if action == "judge_memory" && status == StatusCode::TOO_MANY_REQUESTS {
                    error.field = response
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|h| h.to_str().ok())
                        .and_then(|s| s.parse::<u32>().ok())
                        .map(|seconds| seconds.to_string());
                }
                return Err(with_request_id(error, &request_id));
            }
            let error = tokio::select! {
                _ = self.shutdown.cancelled() => with_request_id(cancelled_error(), &request_id),
                _ = cancellation.cancelled() => with_request_id(cancelled_error(), &request_id),
                result = tokio::time::timeout(
                    ERROR_BODY_LOG_TIMEOUT,
                    provider_status_error(
                        response,
                        &request_id,
                        prepared.credentials.api_key.as_str(),
                        action,
                    ),
                ) => result.unwrap_or_else(|_| {
                    log_http_timeout(&request_id, action, request_started, "error_response_body");
                    let mut error = status_error(status);
                    error.request_id = request_id.clone();
                    error
                }),
            };
            drop(permit);
            return Err(error);
        }
        // OpenAI Codex OAuth /v1/responses can return HTTP 200 chunked SSE without a
        // Content-Type header. Keep rejecting explicit non-SSE headers immediately, and
        // only sniff the first bytes when Content-Type is absent.
        let mut sse_confirmed = match response.headers().get(reqwest::header::CONTENT_TYPE) {
            Some(value) => {
                if !value
                    .to_str()
                    .ok()
                    .is_some_and(|v| v.to_ascii_lowercase().contains("text/event-stream"))
                {
                    drop(permit);
                    return Err(non_streaming_sse_error(request_id, action));
                }
                true
            }
            None => false,
        };

        let mut raw = Vec::new();
        let mut output = String::new();
        let mut usage = AiStreamUsage::default();
        let mut published_counts = (None, None);
        let mut published_at: Option<Instant> = None;
        let mut finish_reason = None;
        let mut first_evidence = None;
        let mut first_evidence_logged = false;
        let mut activity_deadline = tokio::time::Instant::now() + first_event_timeout;
        loop {
            let chunk = tokio::select! {
                _ = self.shutdown.cancelled() => {
                    return Err(with_request_id(cancelled_error(), &request_id));
                }
                _ = cancellation.cancelled() => {
                    return Err(with_request_id(cancelled_error(), &request_id));
                }
                result = tokio::time::timeout_at(activity_deadline, response.chunk()) => {
                    result
                        .map_err(|_| {
                            log_http_timeout(&request_id, action, request_started, "stream_event");
                            with_request_id(
                                AppErrorDto::new("ai.stream_timeout", "等待模型有效流事件超时").retryable(),
                                &request_id,
                            )
                        })?
                        .map_err(|error| {
                            log_http_transport_failure(&request_id, action, request_started, &error);
                            with_request_id(network_error(error), &request_id)
                    })?
                }
            };
            let Some(chunk) = chunk else { break };
            if raw.len().saturating_add(chunk.len()) > MAX_REPLAYABLE_CHAT_BYTES {
                return Err(with_request_id(
                    AppErrorDto::new("ai.response_too_large", "单个模型流事件超过宿主传输预算"),
                    &request_id,
                ));
            }
            raw.extend_from_slice(&chunk);
            if !sse_confirmed {
                match sniff_sse_prefix(&raw) {
                    Some(true) => sse_confirmed = true,
                    Some(false) => {
                        drop(permit);
                        return Err(non_streaming_sse_error(request_id, action));
                    }
                    None => continue,
                }
            }
            let progress = drain_sse_events(
                prepared.format,
                &mut raw,
                &mut output,
                &mut usage,
                &mut finish_reason,
                observer.as_deref_mut(),
                &mut on_delta,
            )
            .map_err(|error| with_request_id(error, &request_id))?;
            let counts = (usage.input_tokens, usage.output_tokens);
            if let Some(send) = on_usage
                && counts != published_counts
                && published_at.is_none_or(|at| at.elapsed() >= Duration::from_millis(125))
            {
                send(&usage);
                published_counts = counts;
                published_at = Some(Instant::now());
            }
            if progress.activity {
                activity_deadline = tokio::time::Instant::now() + idle_timeout;
            }
            if first_evidence.is_none() {
                first_evidence = progress.evidence;
            }
            if !first_evidence_logged && let Some(evidence) = first_evidence {
                first_evidence_logged = true;
                tracing::info!(
                    target: "ai::http",
                    request_id = %request_id,
                    action,
                    evidence = ?evidence,
                    first_event_ms = elapsed_millis(request_started),
                    "AI streaming first usable event received"
                );
            }
            if progress.terminal && let Some(stream) = observer.as_deref_mut() {
                stream.terminal_seen = true;
            }
            if progress.terminal
                || (completion_policy == StreamCompletionPolicy::FirstEvidence
                    && first_evidence.is_some())
            {
                break;
            }
        }
        if !sse_confirmed {
            drop(permit);
            return Err(non_streaming_sse_error(request_id, action));
        }
        if completion_policy == StreamCompletionPolicy::CompleteText || first_evidence.is_none() {
            let progress = drain_sse_tail(
                prepared.format,
                &mut raw,
                &mut output,
                &mut usage,
                &mut finish_reason,
                observer.as_deref_mut(),
                &mut on_delta,
            )
            .map_err(|error| with_request_id(error, &request_id))?;
            if first_evidence.is_none() {
                first_evidence = progress.evidence;
            }
            if progress.terminal && let Some(stream) = observer.as_deref_mut() {
                stream.terminal_seen = true;
            }
        }
        drop(permit);
        let questions = observer.as_deref().map(|observer| &observer.questions);
        if questions
            .as_ref()
            .is_some_and(|q| q.force && !q.called() && !q.needs_repair(&output))
        {
            return Err(with_request_id(
                AppErrorDto::new(
                    "ai.agent_tool_arguments_invalid",
                    "模型没有调用所需的提问工具",
                ),
                &request_id,
            ));
        }
        if completion_policy == StreamCompletionPolicy::CompleteText
            && output.trim().is_empty()
            && !questions.as_ref().is_some_and(|q| q.called())
        {
            return Err(with_request_id(
                AppErrorDto::new("ai.empty_response", "模型未返回文本内容"),
                &request_id,
            ));
        }
        if completion_policy == StreamCompletionPolicy::FirstEvidence && first_evidence.is_none() {
            return Err(with_request_id(
                AppErrorDto::new("ai.empty_response", "模型未返回文本或推理内容"),
                &request_id,
            ));
        }
        tracing::info!(
            target: "ai::http",
            request_id = %request_id,
            action,
            output_bytes = output.len(),
            evidence = ?first_evidence,
            total_ms = elapsed_millis(request_started),
            "AI streaming response completed"
        );
        Ok(AiStreamResult {
            retained_context_tokens: None,
            model: prepared.model,
            text: output,
            evidence: first_evidence,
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
                api_key_id: request.api_key_id.as_deref(),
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
                    api_key_id: request.api_key_id.as_deref(),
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
        credentials: &AiProviderCredentials,
        spec: JsonRequestSpec<'_>,
    ) -> AppResult<Value> {
        let JsonRequestSpec {
            method,
            url,
            body,
            multipart,
            max_bytes,
            action,
            endpoint,
            auth_strategy,
            cancellation,
        } = spec;
        let queued_at = Instant::now();
        let request_id = uuid::Uuid::new_v4().to_string();
        tracing::info!(
            target: "ai::request",
            request_id = %request_id,
            action,
            state = "queued",
            http_method = method.as_str(),
            http_origin = %http_origin_for_log(url),
            provider_id = %credentials.provider.id,
            api_format = ?credentials.provider.api_format,
            "AI JSON request accepted"
        );
        let deadline = tokio::time::sleep(REQUEST_TIMEOUT);
        tokio::pin!(deadline);
        let permit = tokio::select! {
            _ = self.shutdown.cancelled() => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            _ = optional_cancellation(cancellation) => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            _ = &mut deadline => {
                return Err(with_request_id(
                    AppErrorDto::new("ai.timeout", "等待 AI 请求槽超时").retryable(),
                    &request_id,
                ));
            }
            result = self.request_slots.clone().acquire_owned() => {
                result.map_err(|_| AppErrorDto::new("app.shutting_down", "应用正在退出"))?
            }
        };
        let request_started = Instant::now();
        let method_name = method.as_str().to_string();
        log_http_request_started(HttpRequestLog {
            request_id: &request_id,
            action,
            method: &method_name,
            endpoint,
            url,
            provider_id: &credentials.provider.id,
            format: credentials.provider.api_format,
            auth_scheme: auth_strategy.label(credentials.provider.api_format),
            slot_wait_ms: elapsed_millis(queued_at),
        });
        let mut request = match auth_strategy {
            HttpAuthStrategy::GoogleKey => self
                .client
                .request(method, url)
                .header("x-goog-api-key", credentials.api_key.as_str()),
            HttpAuthStrategy::ProviderDefault => {
                provider_oauth::auth(self.client.request(method, url), credentials)
            }
            HttpAuthStrategy::BearerOnly => self
                .client
                .request(method, url)
                .bearer_auth(credentials.api_key.as_str()),
        }
        .header(reqwest::header::ACCEPT, "application/json");
        if let Some(body) = body {
            request = request.json(&body);
        }
        if let Some(form) = multipart {
            request = request.multipart(form);
        }
        let response = tokio::select! {
            _ = self.shutdown.cancelled() => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            _ = optional_cancellation(cancellation) => {
                return Err(with_request_id(cancelled_error(), &request_id));
            }
            _ = &mut deadline => {
                log_http_timeout(&request_id, action, request_started, "response_headers");
                return Err(with_request_id(
                    AppErrorDto::new("ai.timeout", "供应商请求超时").retryable(),
                    &request_id,
                ));
            }
            result = request.send() => result.map_err(|error| {
                log_http_transport_failure(&request_id, action, request_started, &error);
                with_request_id(network_error(error), &request_id)
            })?,
        };
        log_http_response_headers(&request_id, action, request_started, &response);
        let status = response.status();
        if !status.is_success() {
            log_http_status_failure(&request_id, action, status, request_started);
            let error = tokio::time::timeout(
                ERROR_BODY_LOG_TIMEOUT,
                provider_status_error(response, &request_id, credentials.api_key.as_str(), action),
            )
            .await
            .unwrap_or_else(|_| {
                log_http_timeout(&request_id, action, request_started, "error_response_body");
                let mut error = status_error(status);
                error.request_id = request_id.clone();
                error
            });
            drop(permit);
            return Err(error);
        }
        if response
            .content_length()
            .is_some_and(|length| length > max_bytes as u64)
        {
            return Err(with_request_id(
                AppErrorDto::new("ai.response_too_large", "供应商响应超过大小限制"),
                &request_id,
            ));
        }
        let mut response = response;
        let mut bytes = Vec::new();
        loop {
            let chunk = tokio::select! {
                _ = self.shutdown.cancelled() => {
                    return Err(with_request_id(cancelled_error(), &request_id));
                }
                _ = optional_cancellation(cancellation) => {
                    return Err(with_request_id(cancelled_error(), &request_id));
                }
                _ = &mut deadline => {
                    log_http_timeout(&request_id, action, request_started, "response_body");
                    return Err(with_request_id(
                        AppErrorDto::new("ai.timeout", "供应商请求超时").retryable(),
                        &request_id,
                    ));
                }
                result = response.chunk() => result.map_err(|error| {
                    log_http_transport_failure(&request_id, action, request_started, &error);
                    with_request_id(network_error(error), &request_id)
                })?,
            };
            let Some(chunk) = chunk else { break };
            if bytes.len().saturating_add(chunk.len()) > max_bytes {
                return Err(with_request_id(
                    AppErrorDto::new("ai.response_too_large", "供应商响应超过大小限制"),
                    &request_id,
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        drop(permit);
        let value = serde_json::from_slice(&bytes).map_err(|_| {
            with_request_id(
                AppErrorDto::new("ai.invalid_response", "供应商返回了无效 JSON"),
                &request_id,
            )
        })?;
        tracing::info!(
            target: "ai::http",
            request_id = %request_id,
            action,
            response_bytes = bytes.len(),
            total_ms = elapsed_millis(request_started),
            "AI HTTP JSON response completed"
        );
        Ok(value)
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
    configure_chat_payload(
        body,
        format,
        messages,
        config,
        options,
        extra_body_selections,
        true,
    )
}

fn configure_chat_payload(
    body: &mut Value,
    format: AiApiFormat,
    messages: &[AiChatRequestMessage],
    config: &AiModelConfig,
    options: &TextInvocationOptions,
    extra_body_selections: &[ExtraBodySelection],
    render_history: bool,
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
    let messages = if !matches!(format, AiApiFormat::ChatCompletions | AiApiFormat::Gemini)
        && messages.first().is_some_and(|m| m.role == "system")
    {
        let preference = messages[0]
            .parts
            .iter()
            .filter_map(AiChatRequestPart::text)
            .collect::<Vec<_>>()
            .join("\n");
        let key = if format == AiApiFormat::Responses {
            "instructions"
        } else {
            "system"
        };
        match object.get_mut(key) {
            Some(Value::Array(blocks)) if format == AiApiFormat::AnthropicMessages => {
                blocks.push(json!({"type":"text","text":preference}))
            }
            Some(Value::String(existing)) => {
                existing.push('\n');
                existing.push_str(&preference);
            }
            _ => {
                object.insert(key.into(), Value::String(preference));
            }
        }
        &messages[1..]
    } else {
        messages
    };
    // Apply the provider limits to the actual history, including regenerated and temporary turns.
    let mut budget = super::attachments::Budget::default();
    for part in messages.iter().flat_map(|m| &m.parts) {
        use super::chat::AiChatAttachmentKind as Kind;
        let decoded = |data: &str| {
            let padding = data.len() - data.trim_end_matches('=').len();
            (data.len() / 4 * 3).saturating_sub(padding)
        };
        match part {
            AiChatRequestPart::File { mime, data, .. } => {
                super::attachments::check_format(
                    format,
                    mime,
                    config.capabilities.supports_vision,
                )?;
                budget.add(Kind::File, mime, decoded(data), false)?;
            }
            AiChatRequestPart::ImageDataUrl(url) => {
                let (mime, data) = parse_base64_data_url(url)?;
                budget.add(Kind::Image, mime, decoded(data), false)?;
            }
            _ => {}
        }
    }
    // The Agent supplies its own history with per-turn references. Avoid a second
    // full copy of the binary payload just to extract its provider parameters.
    if !render_history {
        return Ok(());
    }
    let rendered: Vec<Value> = messages
        .iter()
        .map(|message| render_chat_request_message(format, message))
        .collect::<AppResult<_>>()?;
    object.insert("stream".into(), Value::Bool(true));
    match format {
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
            object.insert("messages".into(), Value::Array(rendered));
            object.insert("stream_options".into(), json!({"include_usage": true}));
        }
        AiApiFormat::Responses => {
            object.insert("input".into(), Value::Array(rendered));
        }
        AiApiFormat::AnthropicMessages => {
            object.insert("messages".into(), Value::Array(rendered));
        }
    }
    Ok(())
}

// Reuse protocol defaults, but never inherit chat IDs, tools or extra_body.
fn prediction_body(
    format: AiApiFormat,
    model: &str,
    context_window: Option<u32>,
    instructions: &str,
    context: &str,
) -> AppResult<Value> {
    let config = AiModelConfig {
        context_window,
        ..Default::default()
    };
    let mut body = build_text_request_body(format, model, context, &config, &Default::default())?;
    match format {
        AiApiFormat::Responses => {
            body["instructions"] = json!(instructions);
            body["store"] = json!(false);
        }
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
            body["messages"]
                .as_array_mut()
                .ok_or_else(|| AppErrorDto::new("ai.invalid_request", "无法构造预测消息"))?
                .insert(0, json!({"role": "system", "content": instructions}));
        }
        AiApiFormat::AnthropicMessages => body["system"] = json!(instructions),
    }
    Ok(body)
}

fn configure_text_stream_body(body: &mut Value, format: AiApiFormat) -> AppResult<()> {
    let object = body
        .as_object_mut()
        .ok_or_else(|| AppErrorDto::new("ai.invalid_request", "无法构造模型请求"))?;
    object.insert("stream".into(), Value::Bool(true));
    if matches!(format, AiApiFormat::ChatCompletions | AiApiFormat::Gemini) {
        object.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Ok(())
}

// Keep binary data off the graph, checkpoints and model traces. Only a reference
// crosses the SDK. Pull bounded chunks from this turn's messages on demand.
fn render_agent_message<'a>(
    format: AiApiFormat,
    message: &'a AiChatRequestMessage,
    files: &mut HashMap<String, &'a str>,
) -> AppResult<Value> {
    use sha2::{Digest, Sha256};
    let mut compact = AiChatRequestMessage {
        role: message.role,
        parts: Vec::new(),
    };
    for part in &message.parts {
        let (mime, data) = match part {
            AiChatRequestPart::File { mime, data, .. } => (mime.as_str(), data.as_str()),
            AiChatRequestPart::ImageDataUrl(url) if format != AiApiFormat::AnthropicMessages => {
                parse_base64_data_url(url)?
            }
            _ => {
                compact.parts.push(part.clone());
                continue;
            }
        };
        let id = format!("{:x}", Sha256::digest(data.as_bytes()));
        files.insert(id.clone(), data);
        let token = format!("desktop-attachment-{id}-{}", data.len());
        compact
            .parts
            .push(if let AiChatRequestPart::File { name, .. } = part {
                AiChatRequestPart::File {
                    name: name.clone(),
                    mime: mime.to_owned(),
                    data: token,
                }
            } else {
                AiChatRequestPart::ImageDataUrl(format!("data:{mime};base64,{token}"))
            });
    }
    // LangChain consumes text/image_url for both protocols. Native files
    // are already in the provider's wire shape.
    let mut rendered = render_chat_request_message(
        if format == AiApiFormat::Responses {
            format
        } else {
            AiApiFormat::ChatCompletions
        },
        &compact,
    )?;
    if format == AiApiFormat::Responses
        && let Some(parts) = rendered["content"].as_array_mut()
    {
        for part in parts {
            match part["type"].as_str() {
                Some("input_text") => part["type"] = json!("text"),
                Some("input_image") => {
                    *part = json!({"type":"image_url","image_url":{"url":part["image_url"]}})
                }
                _ => {}
            }
        }
    }
    Ok(rendered)
}

fn render_chat_request_message(
    format: AiApiFormat,
    message: &AiChatRequestMessage,
) -> AppResult<Value> {
    if message.parts.iter().all(|part| part.text().is_some()) {
        let content = message
            .parts
            .iter()
            .filter_map(AiChatRequestPart::text)
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(json!({"role": message.role, "content": content}));
    }

    let content: Vec<Value> = message
        .parts
        .iter()
        .map(|part| match (format, part) {
            (_, AiChatRequestPart::File { name, mime, data }) => {
                super::attachments::check_format(format, mime, true)?;
                let url = format!("data:{mime};base64,{data}");
                if format == AiApiFormat::Responses {
                    Ok(json!({"type":"input_file","filename":name,"file_data":url}))
                } else {
                    Ok(json!({"type":"file","file":{"filename":name,"file_data":url}}))
                }
            }
            (
                AiApiFormat::ChatCompletions | AiApiFormat::Gemini,
                AiChatRequestPart::Text(text)
                | AiChatRequestPart::FileText(text)
                | AiChatRequestPart::Memory(text),
            ) => Ok(json!({"type": "text", "text": text})),
            (
                AiApiFormat::ChatCompletions | AiApiFormat::Gemini,
                AiChatRequestPart::ImageDataUrl(url),
            ) => Ok(json!({"type": "image_url", "image_url": {"url": url}})),
            (
                AiApiFormat::Responses,
                AiChatRequestPart::Text(text)
                | AiChatRequestPart::FileText(text)
                | AiChatRequestPart::Memory(text),
            ) => Ok(json!({"type": "input_text", "text": text})),
            (AiApiFormat::Responses, AiChatRequestPart::ImageDataUrl(url)) => {
                Ok(json!({"type": "input_image", "image_url": url}))
            }
            (
                AiApiFormat::AnthropicMessages,
                AiChatRequestPart::Text(text)
                | AiChatRequestPart::FileText(text)
                | AiChatRequestPart::Memory(text),
            ) => Ok(json!({"type": "text", "text": text})),
            (AiApiFormat::AnthropicMessages, AiChatRequestPart::ImageDataUrl(url)) => {
                let (media_type, data) = parse_base64_data_url(url)?;
                Ok(json!({
                    "type": "image",
                    "source": {"type": "base64", "media_type": media_type, "data": data}
                }))
            }
        })
        .collect::<AppResult<_>>()?;
    Ok(json!({"role": message.role, "content": content}))
}

fn parse_base64_data_url(url: &str) -> AppResult<(&str, &str)> {
    let rest = url
        .strip_prefix("data:")
        .ok_or_else(|| AppErrorDto::new("ai.invalid_attachment", "图片附件格式无效"))?;
    let (metadata, data) = rest
        .split_once(',')
        .ok_or_else(|| AppErrorDto::new("ai.invalid_attachment", "图片附件格式无效"))?;
    let mut metadata_parts = metadata.split(';');
    let media_type = metadata_parts
        .next()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AppErrorDto::new("ai.invalid_attachment", "图片附件格式无效"))?;
    if !metadata_parts.any(|part| part.eq_ignore_ascii_case("base64")) || data.is_empty() {
        return Err(AppErrorDto::new(
            "ai.invalid_attachment",
            "图片附件格式无效",
        ));
    }
    Ok((media_type, data))
}

fn with_provider_auth(
    request: reqwest::RequestBuilder,
    format: AiApiFormat,
    api_key: &str,
) -> reqwest::RequestBuilder {
    match format {
        AiApiFormat::AnthropicMessages => request
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            // Retain the conventional credential for Anthropic-compatible
            // gateways. Native Anthropic uses `x-api-key`; compatible
            // providers commonly require `Authorization: Bearer` instead.
            .bearer_auth(api_key),
        AiApiFormat::Gemini => request.header("x-goog-api-key", api_key),
        AiApiFormat::ChatCompletions | AiApiFormat::Responses => request.bearer_auth(api_key),
    }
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

async fn optional_cancellation(cancellation: Option<&CancellationToken>) {
    match cancellation {
        Some(cancellation) => cancellation.cancelled().await,
        None => std::future::pending::<()>().await,
    }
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
) -> String {
    let request_id = uuid::Uuid::new_v4().to_string();
    let request_body = request_body_for_log(body);
    tracing::info!(
        target: "ai::request",
        request_id = %request_id,
        action,
        state = "queued",
        model_config_id = %model.id,
        model_id = %model.model_id,
        api_format = ?format,
        request_body = %request_body,
        "AI streaming request accepted"
    );
    request_id
}

fn stream_endpoint_name(format: AiApiFormat) -> &'static str {
    match format {
        AiApiFormat::Gemini => "/models/:streamGenerateContent",
        AiApiFormat::ChatCompletions => "/chat/completions",
        AiApiFormat::Responses => "/responses",
        AiApiFormat::AnthropicMessages => "/messages",
    }
}

fn should_retry_anthropic_model_catalog(format: AiApiFormat, error_code: &str) -> bool {
    format == AiApiFormat::AnthropicMessages
        && matches!(
            error_code,
            "ai.request_rejected" | "ai.authentication_failed"
        )
}

fn anthropic_compat_model_catalog_url(base_url: &str) -> Option<String> {
    let gateway_root = base_url.strip_suffix("/v1").unwrap_or(base_url);
    let gateway_root = gateway_root.strip_suffix("/anthropic")?;
    Some(format!("{gateway_root}/models"))
}

fn http_auth_scheme(format: AiApiFormat) -> &'static str {
    match format {
        AiApiFormat::Gemini => "x-goog-api-key",
        AiApiFormat::ChatCompletions | AiApiFormat::Responses => "bearer",
        AiApiFormat::AnthropicMessages => "x-api-key+anthropic-version+bearer",
    }
}

fn http_origin_for_log(url: &str) -> String {
    reqwest::Url::parse(url)
        .map(|parsed| parsed.origin().ascii_serialization())
        .unwrap_or_else(|_| "[invalid URL]".to_string())
}

fn log_http_request_started(context: HttpRequestLog<'_>) {
    let HttpRequestLog {
        request_id,
        action,
        method,
        endpoint,
        url,
        provider_id,
        format,
        auth_scheme,
        slot_wait_ms,
    } = context;
    let http_origin = http_origin_for_log(url);
    tracing::info!(
        target: "ai::http",
        request_id,
        action,
        http_method = method,
        http_origin,
        endpoint,
        provider_id,
        api_format = ?format,
        auth_scheme,
        slot_wait_ms,
        "AI HTTP request dispatched"
    );
}

fn log_http_response_headers(
    request_id: &str,
    action: &'static str,
    request_started: Instant,
    response: &reqwest::Response,
) {
    let content_type = match response.headers().get(reqwest::header::CONTENT_TYPE) {
        Some(value) => value.to_str().unwrap_or("[invalid]"),
        None => "[missing]",
    };
    tracing::info!(
        target: "ai::http",
        request_id,
        action,
        http_status = response.status().as_u16(),
        response_content_type = content_type,
        response_content_length = ?response.content_length(),
        headers_ms = elapsed_millis(request_started),
        "AI HTTP response headers received"
    );
}

fn log_http_status_failure(
    request_id: &str,
    action: &'static str,
    status: StatusCode,
    request_started: Instant,
) {
    tracing::error!(
        target: "ai::http",
        request_id,
        action,
        http_status = status.as_u16(),
        headers_ms = elapsed_millis(request_started),
        "AI HTTP request was rejected by provider; reading a bounded error body"
    );
}

fn log_http_transport_failure(
    request_id: &str,
    action: &'static str,
    request_started: Instant,
    error: &reqwest::Error,
) {
    tracing::warn!(
        target: "ai::http",
        request_id,
        action,
        error_kind = if error.is_timeout() { "timeout" } else { "transport" },
        elapsed_ms = elapsed_millis(request_started),
        "AI HTTP request failed before response headers"
    );
}

fn log_http_timeout(
    request_id: &str,
    action: &'static str,
    request_started: Instant,
    stage: &'static str,
) {
    tracing::warn!(
        target: "ai::http",
        request_id,
        action,
        stage,
        elapsed_ms = elapsed_millis(request_started),
        "AI HTTP request timed out"
    );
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
    if key == Some("file_data") || key.is_some_and(is_sensitive_request_key) {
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

pub(super) fn is_sensitive_request_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    matches!(
        normalized.as_str(),
        "apikey"
            | "authorization"
            | "inlinedata"
            | "thoughtsignature"
            | "reasoningcontent"
            | "reasoningdetails"
            | "encryptedcontent"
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

async fn provider_status_error(
    mut response: reqwest::Response,
    request_id: &str,
    api_key: &str,
    action: &'static str,
) -> AppErrorDto {
    let status = response.status();
    let mut bytes = Vec::new();
    while bytes.len() < MAX_AI_ERROR_LOG_BYTES {
        let Ok(chunk) = response.chunk().await else {
            break;
        };
        let Some(chunk) = chunk else { break };
        let remaining = MAX_AI_ERROR_LOG_BYTES.saturating_sub(bytes.len());
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
    let response_body = provider_error_body_for_log(&bytes, api_key);
    tracing::error!(
        target: "ai::http",
        request_id = %request_id,
        action,
        http_status = status.as_u16(),
        response_body = %response_body,
        "AI HTTP request was rejected by provider"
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

#[derive(Default)]
struct SseEventProgress {
    activity: bool,
    terminal: bool,
    evidence: Option<AiProviderTestEvidence>,
}

impl SseEventProgress {
    fn merge(&mut self, next: Self) {
        self.activity |= next.activity;
        self.terminal |= next.terminal;
        if self.evidence.is_none() {
            self.evidence = next.evidence;
        }
    }
}

fn non_streaming_sse_error(request_id: String, action: &'static str) -> AppErrorDto {
    tracing::warn!(
        target: "ai::http",
        request_id = %request_id,
        action,
        "AI provider returned a non-streaming success response"
    );
    let mut error = AppErrorDto::new("ai.streaming_unsupported", "模型供应商未返回 SSE 流");
    error.request_id = request_id;
    error
}

fn sniff_sse_prefix(bytes: &[u8]) -> Option<bool> {
    let mut trimmed = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    while let Some((&first, rest)) = trimmed.split_first() {
        if first.is_ascii_whitespace() {
            trimmed = rest;
        } else {
            break;
        }
    }
    if trimmed.is_empty() {
        return None;
    }
    const SSE_PREFIXES: &[&[u8]] = &[b"data:", b"event:", b"id:", b"retry:", b":"];
    if SSE_PREFIXES.iter().any(|prefix| trimmed.starts_with(prefix)) {
        return Some(true);
    }
    if SSE_PREFIXES.iter().any(|prefix| prefix.starts_with(trimmed)) {
        return None;
    }
    Some(false)
}

fn drain_sse_events<F>(
    format: AiApiFormat,
    raw: &mut Vec<u8>,
    output: &mut String,
    usage: &mut AiStreamUsage,
    finish_reason: &mut Option<String>,
    observer: Option<&mut ChatStreamObserver<'_>>,
    on_delta: &mut F,
) -> AppResult<SseEventProgress>
where
    F: FnMut(&str) -> AppResult<()>,
{
    let mut observer = observer;
    let mut progress = SseEventProgress::default();
    while let Some((end, separator)) = find_sse_boundary(raw) {
        let packet = raw.drain(..end + separator).collect::<Vec<_>>();
        let event = &packet[..end];
        progress.merge(parse_sse_event(
            format,
            event,
            output,
            usage,
            finish_reason,
            observer.as_deref_mut(),
            on_delta,
        )?);
        if progress.terminal {
            break;
        }
    }
    Ok(progress)
}

fn drain_sse_tail<F>(
    format: AiApiFormat,
    raw: &mut Vec<u8>,
    output: &mut String,
    usage: &mut AiStreamUsage,
    finish_reason: &mut Option<String>,
    observer: Option<&mut ChatStreamObserver<'_>>,
    on_delta: &mut F,
) -> AppResult<SseEventProgress>
where
    F: FnMut(&str) -> AppResult<()>,
{
    if raw.iter().all(u8::is_ascii_whitespace) {
        raw.clear();
        return Ok(SseEventProgress::default());
    }
    let tail = std::mem::take(raw);
    parse_sse_event(
        format,
        &tail,
        output,
        usage,
        finish_reason,
        observer,
        on_delta,
    )
}

fn find_sse_boundary(bytes: &[u8]) -> Option<(usize, usize)> {
    // SSE lines can end in CR, LF or CRLF, even within the same network packet.
    let line_end = |at: usize| match bytes.get(at) {
        Some(b'\r') if bytes.get(at + 1) == Some(&b'\n') => 2,
        Some(b'\r' | b'\n') => 1,
        _ => 0,
    };
    let mut index = 0;
    while index < bytes.len() {
        let first = line_end(index);
        if first != 0 {
            let second = line_end(index + first);
            if second != 0 {
                return Some((index, first + second));
            }
        }
        index += first.max(1);
    }
    None
}

fn parse_sse_event<F>(
    format: AiApiFormat,
    event: &[u8],
    output: &mut String,
    usage: &mut AiStreamUsage,
    finish_reason: &mut Option<String>,
    observer: Option<&mut ChatStreamObserver<'_>>,
    on_delta: &mut F,
) -> AppResult<SseEventProgress>
where
    F: FnMut(&str) -> AppResult<()>,
{
    let text = std::str::from_utf8(event)
        .map_err(|_| AppErrorDto::new("ai.invalid_response", "供应商返回了无效 UTF-8 流"))?;
    let data = text
        .split(['\r', '\n'])
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim_start)
        .collect::<Vec<_>>()
        .join("\n");
    if data.is_empty() {
        return Ok(SseEventProgress::default());
    }
    if data == "[DONE]" {
        return Ok(SseEventProgress {
            activity: true,
            terminal: true,
            evidence: None,
        });
    }
    let value: Value = serde_json::from_str(&data)
        .map_err(|_| AppErrorDto::new("ai.invalid_response", "供应商返回了无效 SSE 数据"))?;
    let mut value = if format == AiApiFormat::Gemini && value.get("error").is_none() {
        provider_oauth::google_delta(&json!({"response":value}))?
    } else if format == AiApiFormat::ChatCompletions
        && value.pointer("/response/candidates").is_some()
    {
        provider_oauth::google_delta(&value)?
    } else {
        value
    };
    let mut observer = observer;
    if format == AiApiFormat::ChatCompletions
        && let Some(q) = observer.as_deref_mut()
    {
        q.normalize(&mut value);
    }
    let event_type = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let provider_failed =
        value.get("error").is_some() || matches!(event_type, "error" | "response.failed");
    if provider_failed {
        return Err(AppErrorDto::new(
            "ai.provider_stream_failed",
            "模型供应商在流式响应中返回错误",
        ));
    }
    let suppress_text = observer.as_ref().is_some_and(|q| q.questions.force);
    if let Some(q) = observer.as_deref_mut() {
        q.observe(format, &value)?;
    }
    let current_finish_reason = match format {
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => value
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        AiApiFormat::Responses => match event_type {
            "response.completed" => Some("stop".to_string()),
            "response.incomplete" => value
                .pointer("/response/incomplete_details/reason")
                .and_then(Value::as_str)
                .map_or_else(
                    || Some("incomplete".to_string()),
                    |reason| Some(reason.to_string()),
                ),
            "response.failed" => Some("failed".to_string()),
            _ => None,
        },
        AiApiFormat::AnthropicMessages => {
            if event_type != "message_delta" {
                None
            } else {
                value
                    .pointer("/delta/stop_reason")
                    .and_then(Value::as_str)
                    .map(|reason| match reason {
                        "end_turn" | "stop_sequence" => "stop".to_string(),
                        other => other.to_string(),
                    })
            }
        }
    };
    if current_finish_reason.is_some() {
        *finish_reason = current_finish_reason;
    }
    let delta = match format {
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => value
            .pointer("/choices/0/delta/content")
            .and_then(text_from_content),
        AiApiFormat::Responses => {
            if event_type == "response.output_text.delta" {
                value
                    .get("delta")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            } else {
                None
            }
        }
        AiApiFormat::AnthropicMessages => {
            let kind = value
                .pointer("/delta/type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if event_type == "content_block_delta" && kind == "text_delta" {
                value
                    .pointer("/delta/text")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            } else {
                None
            }
        }
    };
    let reasoning_delta = match format {
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => value
            .pointer("/choices/0/delta/reasoning_content")
            .or_else(|| value.pointer("/choices/0/delta/reasoning"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty()),
        AiApiFormat::Responses => event_type
            .contains("reasoning")
            .then(|| {
                value
                    .get("delta")
                    .and_then(Value::as_str)
                    .or_else(|| value.pointer("/delta/text").and_then(Value::as_str))
            })
            .flatten()
            .filter(|value| !value.is_empty()),
        AiApiFormat::AnthropicMessages => (event_type == "content_block_delta"
            && value.pointer("/delta/type").and_then(Value::as_str) == Some("thinking_delta"))
        .then(|| value.pointer("/delta/thinking").and_then(Value::as_str))
        .flatten()
        .filter(|value| !value.is_empty()),
    };
    let processed = observer.as_ref().is_some_and(|s| {
        s.team.is_some() && !s.team_read_reported && s.team_source_proof.is_some()
    }) && (delta.as_deref().is_some_and(|s| !s.trim().is_empty())
        || reasoning_delta.is_some_and(|s| !s.trim().is_empty()));
    let mut evidence = reasoning_delta.map(|_| AiProviderTestEvidence::Reasoning);
    if let Some(delta) = delta.filter(|value| !value.is_empty()) {
        if output.len().saturating_add(delta.len()) > MAX_REPLAYABLE_CHAT_BYTES {
            return Err(AppErrorDto::new(
                "ai.response_too_large",
                "模型回复超过可保存的正文预算",
            ));
        }
        output.push_str(&delta);
        if !suppress_text {
            on_delta(&delta)?;
        }
        evidence = Some(AiProviderTestEvidence::Text);
    }
    if processed
        && let Some(stream) = observer.as_deref_mut()
        && let (Some(team), Some(proof), Some((_, call))) = (
            stream.team,
            stream.team_source_proof.as_deref(),
            stream.call.as_ref(),
        )
    {
        stream.team_read_reported = team.confirm_read(proof, &call.id);
    }
    let current = usage_from_json(format, &value);
    let has_usage = current.input_tokens.is_some() || current.output_tokens.is_some();
    usage.input_tokens = current.input_tokens.or(usage.input_tokens);
    usage.output_tokens = current.output_tokens.or(usage.output_tokens);
    if let Some((started, call)) = observer.and_then(|s| s.call.as_mut()) {
        if evidence.is_some() && call.first_token_ms.is_none() {
            call.first_token_ms = i64::try_from(started.elapsed().as_millis()).ok();
        }
        call.input_tokens = usage.input_tokens.map(i64::from);
        call.output_tokens = usage.output_tokens.map(i64::from);
        if let Some(counts) = stream_usage(format, &value) {
            call.cache_creation_tokens = counts["cache_creation_input_tokens"]
                .as_i64()
                .or_else(|| counts["prompt_tokens_details"]["cache_write_tokens"].as_i64())
                .or_else(|| counts["input_tokens_details"]["cache_write_tokens"].as_i64())
                .or_else(|| cache_writes_by_duration(counts))
                .filter(|count| *count >= 0)
                .or(call.cache_creation_tokens);
            call.cache_read_tokens = counts["cache_read_input_tokens"]
                .as_i64()
                .or_else(|| counts["prompt_tokens_details"]["cached_tokens"].as_i64())
                .or_else(|| counts["input_tokens_details"]["cached_tokens"].as_i64())
                .or_else(|| counts["prompt_cache_hit_tokens"].as_i64())
                .filter(|count| *count >= 0)
                .or(call.cache_read_tokens);
        }
    }
    let terminal = match format {
        // finish_reason closes the choice; include_usage can arrive in the next SSE event.
        // [DONE] or transport EOF closes a Chat Completions stream.
        AiApiFormat::Gemini => finish_reason.is_some(),
        AiApiFormat::ChatCompletions => false,
        AiApiFormat::Responses => {
            matches!(event_type, "response.completed" | "response.incomplete")
        }
        AiApiFormat::AnthropicMessages => event_type == "message_stop",
    };
    let activity = match format {
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
            value.pointer("/choices/0/delta").is_some()
                || value.pointer("/choices/0/finish_reason").is_some()
                || has_usage
        }
        AiApiFormat::Responses => event_type.starts_with("response."),
        AiApiFormat::AnthropicMessages => matches!(
            event_type,
            "message_start"
                | "content_block_start"
                | "content_block_delta"
                | "content_block_stop"
                | "message_delta"
                | "message_stop"
                | "ping"
        ),
    };
    Ok(SseEventProgress {
        activity,
        terminal,
        evidence,
    })
}

fn cache_writes_by_duration(usage: &Value) -> Option<i64> {
    let sum = |short: &Value, long: &Value| {
        let count = |value: &Value| value.as_i64().filter(|n| *n >= 0);
        match (count(short), count(long)) {
            (Some(a), Some(b)) => a.checked_add(b),
            (a, b) => a.or(b),
        }
    };
    let creation = &usage["cache_creation"];
    sum(
        &creation["ephemeral_5m_input_tokens"],
        &creation["ephemeral_1h_input_tokens"],
    )
    .or_else(|| {
        let details = &usage["input_tokens_details"]["cache_write_tokens_details"];
        sum(&details["ttl_30m_tokens"], &details["ttl_12h_tokens"])
    })
}

fn stream_usage(format: AiApiFormat, value: &Value) -> Option<&Value> {
    match format {
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => value.get("usage"),
        AiApiFormat::Responses => value
            .get("usage")
            .or_else(|| value.pointer("/response/usage")),
        AiApiFormat::AnthropicMessages => match value.get("type").and_then(Value::as_str) {
            Some("message_start") => value.pointer("/message/usage"),
            Some("message_delta") => value.get("usage"),
            _ => None,
        },
    }
}

fn usage_from_json(format: AiApiFormat, value: &Value) -> AiStreamUsage {
    let usage = stream_usage(format, value);
    let number = |keys: &[&str]| {
        let usage = usage?;
        keys.iter()
            .find_map(|key| usage.get(*key).and_then(Value::as_u64))
            .and_then(|value| u32::try_from(value).ok())
    };
    AiStreamUsage {
        breakdown: None,
        input_tokens: number(&["prompt_tokens", "input_tokens"]),
        output_tokens: number(&["completion_tokens", "output_tokens"]),
    }
}

fn embedding_dimension(value: &Value) -> AppResult<usize> {
    let embedding = value
        .pointer("/data/0/embedding")
        .or_else(|| value.as_array()?.first()?.get("embedding"))
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppErrorDto::new(
                "ai.embedding_invalid_response",
                "向量模型未返回可用的向量数据",
            )
        })?;
    // llama.cpp's legacy `/embeddings` route wraps a single vector in one
    // additional array, while OpenAI-compatible `/v1/embeddings` is flat.
    let embedding = embedding
        .first()
        .and_then(Value::as_array)
        .unwrap_or(embedding);
    if embedding.is_empty() || embedding.iter().any(|value| value.as_f64().is_none()) {
        return Err(AppErrorDto::new(
            "ai.embedding_invalid_response",
            "向量模型未返回可用的向量数据",
        ));
    }
    Ok(embedding.len())
}

fn rerank_relevant_score(value: &Value) -> AppResult<f64> {
    let invalid_response = || {
        AppErrorDto::new(
            "ai.rerank_invalid_response",
            "重排序模型未返回可用的排序结果",
        )
    };
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(invalid_response)?;
    let parsed = results
        .iter()
        .map(|item| {
            let index = item.get("index").and_then(Value::as_u64)?;
            let score = item
                .get("relevance_score")
                .or_else(|| item.get("relevanceScore"))
                .or_else(|| item.get("score"))
                .and_then(Value::as_f64)?;
            score.is_finite().then_some((index, score))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(invalid_response)?;
    let relevant_position = parsed
        .iter()
        .position(|(index, _)| *index == 0)
        .ok_or_else(invalid_response)?;
    let relevant_score = parsed[relevant_position].1;
    let unrelated_score = parsed
        .iter()
        .find_map(|(index, score)| (*index == 1).then_some(*score))
        .ok_or_else(invalid_response)?;
    if relevant_position != 0 || relevant_score <= unrelated_score {
        return Err(AppErrorDto::new(
            "ai.rerank_unexpected_order",
            "重排序模型未将相关文本排在首位",
        ));
    }
    Ok(relevant_score)
}

fn agent_uses_native_context_profile(config: &AiModelConfig, provider: &AiProvider) -> bool {
    config.context_window.is_none()
        && matches!(
            (provider.api_format, provider.base_url.trim_end_matches('/')),
            (AiApiFormat::ChatCompletions | AiApiFormat::Responses, "https://api.openai.com/v1")
                | (AiApiFormat::AnthropicMessages, "https://api.anthropic.com/v1")
        )
}

fn request_reasoning_summary(body: &mut Value, provider: &AiProvider) {
    // A compatible endpoint or matching name does not establish summary support.
    static SUPPORTED: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../../agent-runtime/src/openai-summary-models.json"))
            .unwrap_or_default()
    });
    if provider.api_format != AiApiFormat::Responses
        || provider.base_url.trim_end_matches('/') != "https://api.openai.com/v1"
        || !body["model"].as_str().is_some_and(|id| SUPPORTED.contains(&id))
        || body["reasoning"]["effort"] == "none"
    {
        return;
    }
    if body.get("reasoning").is_none() {
        body["reasoning"] = json!({});
    }
    if let Some(reasoning) = body.get_mut("reasoning").and_then(Value::as_object_mut) {
        reasoning.entry("summary").or_insert(json!("auto"));
    }
}

fn parse_model_list(value: &Value) -> AppResult<FetchAiModelsResponse> {
    // OpenAI and Anthropic both use `data`, while a number of otherwise
    // compatible gateways return either a top-level array or `models`. Keep
    // the transport contract strict, but accept these equivalent catalog
    // envelopes so model discovery does not depend on a vendor-only wrapper.
    let data = value
        .get("data")
        .or_else(|| value.get("models"))
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .ok_or_else(|| AppErrorDto::new("ai.invalid_model_list", "供应商模型列表格式无效"))?;
    let mut ids = std::collections::BTreeMap::new();
    let mut truncated = false;
    for item in data {
        let id = item
            .as_str()
            .or_else(|| item.get("id").and_then(Value::as_str))
            .or_else(|| item.get("name").and_then(Value::as_str))
            .map(str::trim);
        let Some(id) = id else { continue };
        if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
            continue;
        }
        if ids.len() >= MAX_REMOTE_MODELS {
            truncated = true;
            break;
        }
        let name = ["displayName", "display_name", "name"]
            .iter()
            .find_map(|key| item.get(key).and_then(Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != id)
            .map(str::to_owned);
        ids.insert(id.to_string(), name);
    }
    Ok(FetchAiModelsResponse {
        models: ids
            .into_iter()
            .map(|(id, name)| RemoteAiModel { id, name })
            .collect(),
        truncated,
    })
}

#[cfg(test)]
fn extract_test_text(format: AiApiFormat, value: &Value) -> AppResult<String> {
    let text = match format {
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => value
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
        AiApiFormat::AnthropicMessages => value
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some("text"))
            .find_map(|item| item.get("text").and_then(Value::as_str))
            .map(ToOwned::to_owned),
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
    #[test]
    fn recovered_responses_only_keep_read_only_provider_tools() {
        let mut body = json!({
            "conversation":"conv_old", "previous_response_id":"resp_old",
            "tool_choice":{"type":"image_generation"}, "max_output_tokens":1024
        });
        let mut tools = vec![
            json!({"type":"image_generation"}),
            json!({"type":"web_search"}),
        ];
        restrict_recovered_responses(&mut body, &mut tools);
        assert_eq!(tools, vec![json!({"type":"web_search"})]);
        assert_eq!(body, json!({"max_output_tokens":1024}));
    }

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
        let category = if config.capabilities.supports_vision {
            AiModelCategory::Multimodal
        } else {
            AiModelCategory::Text
        };
        test_service_for_category(base_url, format, config, category).await
    }

    async fn test_service_for_category(
        base_url: &str,
        format: AiApiFormat,
        config: AiModelConfig,
        category: AiModelCategory,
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
        let model = repository
            .create_model(AiModelInput {
                provider_id: &provider.id,
                api_key_id: None,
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

    #[tokio::test]
    async fn reveals_provider_api_key_only_through_the_dedicated_service_method() {
        let (_directory, service, provider, _model) = test_service(
            "http://127.0.0.1:1/v1",
            AiApiFormat::Responses,
            AiModelConfig::default(),
        )
        .await;

        let providers = service.list_providers().await.expect("list providers");
        let serialized = serde_json::to_string(&providers).expect("serialize providers");
        assert!(!serialized.contains("mock-secret"));

        let revealed = service
            .reveal_provider_api_key(AiProviderIdRequest {
                provider_id: provider.id,
            })
            .await
            .expect("reveal API key");
        assert_eq!(revealed.api_key, "mock-secret");
    }

    #[tokio::test]
    async fn image_generation_selects_non_default_gemini_and_sends_native_reference() {
        use crate::modules::ai::domain::{ImageProtocol, validate_model_input};
        let (url, request) = spawn_mock(MockResponse {
            status: 200, headers:vec![], delay:Duration::ZERO,
            body: json!({"candidates":[{"content":{"parts":[{"text":"ok"},{"thought":true,"inlineData":{"data":"skip"}},{"inlineData":{"mimeType":"image/png","data":"iVBORw0KGgo="}}]}}]}).to_string(),
        }).await;
        let (_directory, service, provider, default_model) = test_service_for_category(
            &url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
            AiModelCategory::Image,
        )
        .await;
        let mut config = AiModelConfig {
            image_protocol: Some(ImageProtocol::Gemini),
            extra_body_parameters:serde_json::from_value(json!([
              {"key":"generationConfig","value":{"valueType":"object","objectItems":[
                {"key":"temperature","value":{"valueType":"number","numberValue":0.0}},
                {"key":"imageConfig","value":{"valueType":"object","objectItems":[
                  {"key":"aspectRatio","value":{"valueType":"string","stringValue":"1:1"}}
                ]}}
              ]}},
              {"key":"customFlag","value":{"valueType":"boolean","booleanValue":false}},
              {"key":"style","value":{"valueType":"array","arrayItemType":"string","arraySelectionMode":"single","arrayControlId":"style","arrayItems":[
                {"valueType":"string","stringValue":"one","itemId":"first","itemLabel":"First","itemDefaultSelected":true},
                {"valueType":"string","stringValue":"two","itemId":"second","itemLabel":"Second"}
              ]}}
            ])).unwrap(),
            ..Default::default()
        };
        validate_model_input(
            "gemini-image",
            "Gemini",
            AiModelCategory::Image,
            &mut config,
        )
        .unwrap();
        let selected = service
            .repository
            .create_model(AiModelInput {
                provider_id: &provider.id,
                api_key_id: None,
                model_id: "gemini-image",
                display_name: "Gemini",
                icon: None,
                category: AiModelCategory::Image,
                is_default: false,
                config: &config,
            })
            .await
            .unwrap();
        let result = service
            .generate_image(
                Some(&selected.id),
                AiImageGenerationRequest {
                    prompt: "edit".into(),
                    size: "auto".into(),
                    quality: "high".into(),
                    output_format: "png".into(),
                    images: vec![AiImageInput {
                        file_name: "ref.png".into(),
                        media_type: "image/png".into(),
                        data: vec![1, 2, 3],
                    }],
                    aspect_ratio: Some("16:9".into()),
                    image_size: Some("2K".into()),
                    selections: vec![ExtraBodySelection {
                        control_id: "style".into(),
                        selected_item_ids: vec!["second".into()],
                    }],
                },
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(result.model.id, selected.id);
        assert_eq!(result.data_base64, "iVBORw0KGgo=");
        assert_eq!(
            service.resolve_image_model(None).await.unwrap().id,
            default_model.id
        );
        let raw = request.await.unwrap();
        assert!(raw.starts_with("POST /v1/models/gemini-image:generateContent HTTP/1.1"));
        assert!(
            raw.to_ascii_lowercase()
                .contains("x-goog-api-key: mock-secret")
        );
        assert!(!raw.to_ascii_lowercase().contains("authorization:"));
        let body: Value = serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(
            body,
            json!({
                "contents":[{"role":"user","parts":[{"text":"edit"},{"inlineData":{"mimeType":"image/png","data":"AQID"}}]}],
                "generationConfig":{"temperature":0.0,"responseModalities":["TEXT","IMAGE"],"imageConfig":{"aspectRatio":"16:9","imageSize":"2K"}},
                "customFlag":false,"style":"two"
            })
        );
    }

    #[tokio::test]
    async fn image_generation_uses_standard_endpoint_and_base64_response() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"data":[{"b64_json":"iVBORw0KGgo="}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let config = AiModelConfig {
            static_extra_body: json!({"size":"1024x1024"}),
            ..AiModelConfig::default()
        };
        let (_directory, service, _provider, _model) = test_service_for_category(
            &base_url,
            AiApiFormat::ChatCompletions,
            config,
            AiModelCategory::Image,
        )
        .await;

        let result = service
            .generate_image(
                None,
                AiImageGenerationRequest {
                    aspect_ratio: None,
                    image_size: None,
                    selections: Vec::new(),
                    prompt: "蓝色机械鸟".into(),
                    size: "1536x1024".into(),
                    quality: "high".into(),
                    output_format: "webp".into(),
                    images: Vec::new(),
                },
                &CancellationToken::new(),
            )
            .await
            .expect("generate image");
        let request = request.await.expect("mock request");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("JSON request body");

        assert!(request.starts_with("POST /v1/images/generations HTTP/1.1"));
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["prompt"], "蓝色机械鸟");
        assert_eq!(body["n"], 1);
        assert_eq!(body["response_format"], "b64_json");
        assert_eq!(body["size"], "1024x1024");
        assert_eq!(body["quality"], "high");
        assert_eq!(body["output_format"], "webp");
        assert_eq!(result.data_base64, "iVBORw0KGgo=");
        assert_eq!(result.model.purpose, AiModelPurpose::ImageGeneration);
    }

    #[tokio::test]
    async fn image_edit_uses_multipart_endpoint_and_reference_image() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"data":[{"b64_json":"iVBORw0KGgo="}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, _model) = test_service_for_category(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
            AiModelCategory::Image,
        )
        .await;

        service
            .generate_image(
                None,
                AiImageGenerationRequest {
                    aspect_ratio: None,
                    image_size: None,
                    selections: Vec::new(),
                    prompt: "改成夜景".into(),
                    size: "1024x1024".into(),
                    quality: "medium".into(),
                    output_format: "png".into(),
                    images: vec![AiImageInput {
                        file_name: "reference.png".into(),
                        media_type: "image/png".into(),
                        data: b"reference-image".to_vec(),
                    }],
                },
                &CancellationToken::new(),
            )
            .await
            .expect("edit image");
        let request = request.await.expect("mock request");

        assert!(request.starts_with("POST /v1/images/edits HTTP/1.1"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("content-type: multipart/form-data")
        );
        assert!(request.contains("name=\"prompt\""));
        assert!(request.contains("改成夜景"));
        assert!(request.contains("name=\"n\""));
        assert!(request.contains("name=\"image\"; filename=\"reference.png\""));
        assert!(request.contains("Content-Type: image/png"));
        assert!(request.contains("reference-image"));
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
    fn parses_gateway_model_list_envelopes() {
        for response in [
            json!([{"name": "bare-model"}, "string-model"]),
            json!({"models": [{"id": "models-field"}]}),
        ] {
            let parsed = parse_model_list(&response).expect("gateway model list");
            assert!(!parsed.models.is_empty());
        }
    }

    #[test]
    fn retries_anthropic_compatible_model_catalog_at_gateway_root() {
        assert!(should_retry_anthropic_model_catalog(
            AiApiFormat::AnthropicMessages,
            "ai.request_rejected"
        ));
        assert!(!should_retry_anthropic_model_catalog(
            AiApiFormat::Responses,
            "ai.request_rejected"
        ));
        assert_eq!(
            anthropic_compat_model_catalog_url("https://api.example.com/anthropic/v1"),
            Some("https://api.example.com/models".to_string())
        );
        assert_eq!(
            anthropic_compat_model_catalog_url("https://api.example.com/anthropic"),
            Some("https://api.example.com/models".to_string())
        );
        assert_eq!(
            anthropic_compat_model_catalog_url("https://api.example.com/v1"),
            None
        );
        assert_eq!(
            HttpAuthStrategy::BearerOnly.label(AiApiFormat::AnthropicMessages),
            "bearer"
        );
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
    async fn provider_probe_has_no_writes_then_imports_only_selected_models() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"data":[{"id":"a","name":"Friendly"},{"id":"b"},{"id":"c"}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _, _) =
            test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;
        let response = service
            .probe_provider(crate::modules::ai::domain::ProbeAiProviderRequest {
                base_url: base_url.clone(),
                api_key: "draft-key".into(),
                api_format: AiApiFormat::ChatCompletions,
            })
            .await
            .expect("probe");
        let raw = request.await.expect("request").to_lowercase();
        assert!(
            raw.starts_with("get /v1/models ") && raw.contains("authorization: bearer draft-key")
        );
        assert_eq!(response.models[0].name.as_deref(), Some("Friendly"));
        assert_eq!(service.list_providers().await.expect("list").len(), 1);
        let provider = service
            .create_provider(CreateAiProviderRequest {
                name: "Draft".into(),
                icon: None,
                base_url,
                api_key: "draft-key".into(),
                api_format: AiApiFormat::ChatCompletions,
                model_ids: vec!["c".into(), "a".into(), "c".into()],
                primary_api_key_label: None,
                extra_api_keys: Vec::new(),
            })
            .await
            .expect("save");
        assert_eq!(provider.model_count, 2);
        let rows = service
            .list_models()
            .await
            .expect("models")
            .into_iter()
            .filter(|m| m.provider_id == provider.id)
            .collect::<Vec<_>>();
        assert_eq!(
            rows.iter().map(|m| m.model_id.as_str()).collect::<Vec<_>>(),
            ["c", "a"]
        );
        for model in rows {
            assert!(!model.is_default);
            assert_eq!(model.category, AiModelCategory::Multimodal);
            assert_eq!(model.config.context_window, Some(1_000_000));
            assert!(model.config.capabilities.supports_vision);
            assert!(model.config.capabilities.supports_function_calling);
            assert!(model.config.capabilities.supports_structured_output);
            assert_eq!(model.config.generation.max_tokens, None);
        }
    }

    #[tokio::test]
    async fn provider_import_validates_before_writing_and_keeps_unselected_pool_unchanged() {
        let (_directory, service, _, _) = test_service(
            "https://example.com/v1",
            AiApiFormat::Responses,
            AiModelConfig::default(),
        )
        .await;
        let mut request = CreateAiProviderRequest {
            name: "Draft".into(),
            icon: None,
            base_url: "https://example.com/v1".into(),
            api_key: "draft".into(),
            api_format: AiApiFormat::ChatCompletions,
            model_ids: vec!["ok".into(), " ".into()],
            primary_api_key_label: None,
            extra_api_keys: Vec::new(),
        };
        assert_eq!(
            service
                .create_provider(request.clone())
                .await
                .expect_err("bad ID")
                .code,
            "ai.invalid_model_id"
        );
        request.model_ids.clear();
        let saved = service
            .create_provider(request)
            .await
            .expect("same name after failure");
        assert_eq!(saved.model_count, 0);
        assert_eq!(service.list_models().await.expect("pool").len(), 1);
    }

    #[tokio::test]
    async fn provider_probe_rejects_invalid_credentials_without_writing() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 401,
            body: "{}".into(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _, _) =
            test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;
        let probe = |api_key: &str| {
            service.probe_provider(crate::modules::ai::domain::ProbeAiProviderRequest {
                base_url: base_url.clone(),
                api_key: api_key.into(),
                api_format: AiApiFormat::Responses,
            })
        };
        assert_eq!(
            probe(" ").await.expect_err("empty key").code,
            "ai.invalid_api_key"
        );
        assert!(probe("wrong-key").await.is_err());
        request.await.expect("request");
        assert_eq!(service.list_providers().await.expect("list").len(), 1);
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
    async fn fetches_anthropic_models_with_native_auth_headers() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"data":[{"id":"claude-sonnet-4-5"}]}).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, provider, _model) = test_service(
            &base_url,
            AiApiFormat::AnthropicMessages,
            AiModelConfig::default(),
        )
        .await;

        let response = service
            .fetch_provider_models(AiProviderIdRequest {
                provider_id: provider.id,
            })
            .await
            .expect("fetch Anthropic models");
        let request = request.await.expect("mock request");
        let lower_request = request.to_ascii_lowercase();

        assert_eq!(response.models[0].id, "claude-sonnet-4-5");
        assert!(request.starts_with("GET /v1/models HTTP/1.1"));
        assert!(lower_request.contains("x-api-key: mock-secret"));
        assert!(lower_request.contains("anthropic-version: 2023-06-01"));
        assert!(lower_request.contains("authorization: bearer mock-secret"));
    }

    #[tokio::test]
    async fn gemini_model_catalog() {
        let (url, req) = spawn_mock(MockResponse {
            status: 200,
            body: json!({"models":[{"name":"models/gemini-flash"}]}).to_string(),
            headers: vec![],
            delay: Duration::ZERO,
        })
        .await;
        let (_d, service, provider, _) =
            test_service(&url, AiApiFormat::Gemini, AiModelConfig::default()).await;
        let result = service
            .fetch_provider_models(AiProviderIdRequest {
                provider_id: provider.id,
            })
            .await
            .unwrap();
        assert_eq!(result.models[0].id, "gemini-flash");
        let request = req.await.unwrap().to_lowercase();
        assert!(request.starts_with("get /v1/models "));
        assert!(request.contains("x-goog-api-key: mock-secret"));
        assert!(!request.contains("authorization:"));
    }

    #[test]
    fn reasoning_separated_from_answer() {
        let thoughts = parking_lot::Mutex::new(String::new());
        let publish = |s: String| thoughts.lock().push_str(&s);
        let mut observer = ChatStreamObserver::new("", None, &publish);
        observer.begin("MiniMax-M2");
        let mut output = String::new();
        for item in [
            json!({"content":"<thi"}),
            json!({"content":"nk>计划</th"}),
            json!({"content":"ink>结果"}),
            json!({"reasoning_details":[{"text":"补充"}]}),
            json!({"reasoning_content":"分析"}),
        ] {
            let frame = format!("data: {}", json!({"choices":[{"delta":item}]}));
            parse_sse_event(
                AiApiFormat::ChatCompletions,
                frame.as_bytes(),
                &mut output,
                &mut AiStreamUsage::default(),
                &mut None,
                Some(&mut observer),
                &mut |_| Ok(()),
            )
            .unwrap();
        }
        assert_eq!(output, "结果");
        assert_eq!(thoughts.lock().as_str(), "计划补充分析");
    }

    #[tokio::test]
    async fn gemini_native_probe() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"draft\"},{\"text\":\"OK\"}]},\"finishReason\":\"STOP\"}]}\n\n".into(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        }).await;
        let (_dir, service, _, model) =
            test_service(&base_url, AiApiFormat::Gemini, AiModelConfig::default()).await;
        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .unwrap();
        assert_eq!(result.response_excerpt, "OK");
        let request = request.await.unwrap();
        assert!(
            request
                .starts_with("POST /v1/models/mock-model:streamGenerateContent?alt=sse HTTP/1.1")
        );
        assert!(request.to_lowercase().contains("x-goog-api-key:"));
        assert!(!request.to_lowercase().contains("authorization:"));
        let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["contents"][0]["parts"][0]["text"], "请仅回复：OK");
        assert_eq!(body["generationConfig"]["maxOutputTokens"], 16);
        assert!(body.get("messages").is_none());
    }

    #[tokio::test]
    async fn gpt_summary_preferences() {
        let (_dir, _service, native, _) =
            test_service("https://api.openai.com/v1", AiApiFormat::Responses, AiModelConfig::default()).await;
        let mut proxy = native.clone();
        proxy.base_url = "https://gateway.example.invalid/v1".into();
        for (provider, mut body, expected) in [
            (&native, json!({"model":"gpt-5"}), Some(json!("auto"))),
            (&native, json!({"model":"o4-mini"}), Some(json!("auto"))),
            (&native, json!({"model":"gpt-5-chat-latest"}), None),
            (&native, json!({"model":"gpt-4o"}), None),
            (&native, json!({"model":"gpt-5","reasoning":{"effort":"none"}}), None),
            (&native, json!({"model":"gpt-5","reasoning":{"summary":"concise"}}), Some(json!("concise"))),
            (&native, json!({"model":"gpt-5","reasoning":{"summary":null}}), Some(Value::Null)),
            (&proxy, json!({"model":"gpt-5","reasoning":{}}), None),
            (&proxy, json!({"model":"gpt-5","reasoning":{"summary":"auto"}}), Some(json!("auto"))),
        ] {
            request_reasoning_summary(&mut body, provider);
            assert_eq!(body["reasoning"].get("summary"), expected.as_ref());
        }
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
        assert_eq!(body["max_tokens"], 16);
        assert_eq!(body["stream"], true);
        assert!(body.get("stream_options").is_none());
        assert!(body.get("enable_thinking").is_none());
        assert!(body.get("tools").is_none());
    }

    #[tokio::test]
    async fn embedding_test_uses_standard_endpoint_and_reports_dimensions() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({
                "data": [{"index": 0, "embedding": [0.25, -0.5, 0.75]}],
                "model": "mock-model"
            })
            .to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service_for_category(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
            AiModelCategory::Embedding,
        )
        .await;

        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("test embedding model");
        let request = request.await.expect("mock request");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("JSON request body");

        assert!(request.starts_with("POST /v1/embeddings HTTP/1.1"));
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["input"], "用于验证向量接口的短文本");
        assert!(body.get("dimensions").is_none());
        assert_eq!(result.evidence, AiProviderTestEvidence::Embedding);
        assert_eq!(result.response_excerpt, "3 维向量");
    }

    #[tokio::test]
    async fn embedding_test_accepts_llama_cpp_legacy_response_shape() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!([{"index": 0, "embedding": [[0.25, -0.5, 0.75, 1.0]]}]).to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service_for_category(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
            AiModelCategory::Embedding,
        )
        .await;

        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("test llama.cpp embedding model");

        assert_eq!(result.evidence, AiProviderTestEvidence::Embedding);
        assert_eq!(result.response_excerpt, "4 维向量");
        request.await.expect("mock request");
    }

    #[tokio::test]
    async fn reranker_test_uses_rerank_endpoint_and_verifies_order() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: json!({
                "model": "mock-model",
                "results": [
                    {"index": 0, "relevance_score": 0.9987},
                    {"index": 1, "relevance_score": 0.0021}
                ]
            })
            .to_string(),
            headers: Vec::new(),
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service_for_category(
            &base_url,
            AiApiFormat::ChatCompletions,
            AiModelConfig::default(),
            AiModelCategory::Reranker,
        )
        .await;

        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("test reranker model");
        let request = request.await.expect("mock request");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("JSON request body");

        assert!(request.starts_with("POST /v1/rerank HTTP/1.1"));
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["top_n"], 2);
        assert_eq!(body["documents"].as_array().map(Vec::len), Some(2));
        assert_eq!(result.evidence, AiProviderTestEvidence::Rerank);
        assert_eq!(result.response_excerpt, "相关文本第 1 名，得分 0.9987");
    }

    #[test]
    fn specialized_model_test_responses_reject_empty_vectors_and_wrong_order() {
        let embedding_error = embedding_dimension(&json!({"data": [{"embedding": []}]}))
            .expect_err("empty embedding must fail");
        assert_eq!(embedding_error.code, "ai.embedding_invalid_response");

        let rerank_error = rerank_relevant_score(&json!({
            "results": [
                {"index": 1, "relevance_score": 0.9},
                {"index": 0, "relevance_score": 0.1}
            ]
        }))
        .expect_err("irrelevant result ranked first must fail");
        assert_eq!(rerank_error.code, "ai.rerank_unexpected_order");
    }

    #[tokio::test]
    async fn anthropic_messages_test_uses_native_body_headers_and_parses_stream() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: [
                "event: message_start\n",
                "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5}}}\n\n",
                "event: content_block_delta\n",
                "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"OK from Anthropic\"}}\n\n",
                "event: message_delta\n",
                "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\n",
                "event: message_stop\n",
                "data: {\"type\":\"message_stop\"}\n\n",
            ]
            .concat(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) = test_service(
            &base_url,
            AiApiFormat::AnthropicMessages,
            AiModelConfig::default(),
        )
        .await;

        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("test Anthropic provider");
        let request = request.await.expect("mock request");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("request body"))
                .expect("JSON request body");
        let lower_request = request.to_ascii_lowercase();

        assert!(request.starts_with("POST /v1/messages HTTP/1.1"));
        assert!(lower_request.contains("x-api-key: mock-secret"));
        assert!(lower_request.contains("anthropic-version: 2023-06-01"));
        assert!(lower_request.contains("authorization: bearer mock-secret"));
        assert_eq!(body["model"], "mock-model");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "请仅回复：OK");
        assert_eq!(body["max_tokens"], 16);
        assert_eq!(body["stream"], true);
        assert!(body.get("stream_options").is_none());
        assert!(body.get("frequency_penalty").is_none());
        assert_eq!(result.response_excerpt, "OK from Anthropic");
        assert_eq!(result.evidence, AiProviderTestEvidence::Text);
        assert_eq!(result.api_format, AiApiFormat::AnthropicMessages);
    }

    #[test]
    fn memory_ordinary_chat_uses_native_system_fields_once() {
        for format in [
            AiApiFormat::ChatCompletions,
            AiApiFormat::AnthropicMessages,
            AiApiFormat::Responses,
            AiApiFormat::Gemini,
        ] {
            let mut body = json!({});
            let messages = [
                AiChatRequestMessage {
                    role: "system",
                    parts: vec![AiChatRequestPart::Memory("memory-unique".into())],
                },
                AiChatRequestMessage {
                    role: "user",
                    parts: vec![AiChatRequestPart::Text("hello".into())],
                },
            ];
            configure_chat_stream_body(
                &mut body,
                format,
                &messages,
                &AiModelConfig::default(),
                &TextInvocationOptions::default(),
                &[],
            )
            .unwrap();
            assert_eq!(body.to_string().matches("memory-unique").count(), 1);
            assert_eq!(
                match format {
                    AiApiFormat::ChatCompletions | AiApiFormat::Gemini =>
                        body["messages"][0]["content"].as_str(),
                    AiApiFormat::Responses => body["instructions"].as_str(),
                    AiApiFormat::AnthropicMessages => body["system"].as_str(),
                },
                Some("memory-unique")
            );
        }
    }

    #[tokio::test]
    async fn memory_preload_and_delete_reach_actual_plain_chat_requests() {
        use super::super::{chat::{AiChatService, StartAiChatGenerationRequest}, memory::{AiMemoryChange, Judgment}};
        use crate::infrastructure::ai_memory_repository::{Memories, enqueue};
        use crate::tasks::TaskRegistry;

        let dir = tempfile::tempdir().unwrap();
        let persistence = Persistence::for_test(&dir.path().join("chat.sqlite"), Arc::new(TestDataProtector)).await;
        let pool = persistence.pool_handle().unwrap();
        let repo = Memories(&pool);
        let new_chat = || AiChatService::new(&persistence, dir.path(), TaskRegistry::default(), Arc::new(Semaphore::new(4)), None);
        let chat = new_chat();
        repo.file_change(chat.memory_files(), AiMemoryChange::Configure { recall: true, contribute: true }).await.unwrap();
        let a = uuid::Uuid::new_v4().to_string();
        let b = uuid::Uuid::new_v4().to_string();
        for (name, thread) in [("project-a", a.as_str()), ("project-b", b.as_str())] {
            let project = uuid::Uuid::new_v4().to_string();
            let workspace = dir.path().join(name).join("workspace");
            std::fs::create_dir_all(&workspace).unwrap();
            sqlx::query("INSERT INTO ai_chat_groups(id,name,project_directory,sort_order,created_at,updated_at) VALUES(?,?,?,0,'1','1')")
                .bind(&project).bind(name).bind(workspace.to_string_lossy().as_ref()).execute(&pool).await.unwrap();
            sqlx::query("INSERT INTO ai_chat_conversations(id,title,group_id,agent_mode,created_at,updated_at) VALUES(?,'已命名会话',?,0,'1','1')")
                .bind(thread).bind(project).execute(&pool).await.unwrap();
        }
        for (source, thread, text, kind, personal) in [
            ("global", a.as_str(), "GLOBAL_MEMORY_FIXTURE", "user", true),
            ("local", a.as_str(), "PROJECT_A_MEMORY_FIXTURE", "project", false),
        ] {
            let mut tx = pool.begin().await.unwrap();
            let reply = format!("reply-{source}");
            sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,content,created_at,updated_at) VALUES(?,?,(SELECT count(*) FROM ai_chat_messages WHERE conversation_id=?),'user','记住以后遵循这项约定','1','1')")
                .bind(source).bind(thread).bind(thread).execute(&mut *tx).await.unwrap();
            sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,content,created_at,updated_at) VALUES(?,?,(SELECT count(*) FROM ai_chat_messages WHERE conversation_id=?),'assistant','已保存','1','1')")
                .bind(&reply).bind(thread).bind(thread).execute(&mut *tx).await.unwrap();
            assert!(enqueue(&mut tx, thread, source, &reply, "fixture", "fixture").await.unwrap());
            tx.commit().await.unwrap();
            let job = repo.claim().await.unwrap().unwrap();
            let judgment: Judgment = serde_json::from_value(json!({"items":[{
                "intent":"remember","quote":job.content,"topic":source,"rule":text,"category":kind,
                "personal":personal,"relation":"new","target":null,"expires":null
            }]})).unwrap();
            judgment.validate(&job.content, &[]).unwrap();
            repo.file_commit(chat.memory_files(), &job, vec![], judgment, None).await.unwrap();
        }
        repo.file_change(chat.memory_files(), AiMemoryChange::Configure { recall: true, contribute: false }).await.unwrap();

        async fn capture(chat: &AiChatService, thread: &str) -> Value {
            let event = json!({"choices":[{"delta":{"content":"收到"},"finish_reason":"stop"}]});
            let (url, captured) = spawn_mock(MockResponse {
                status: 200, body: format!("data: {event}\n\ndata: [DONE]\n\n"),
                headers: vec![("Content-Type".into(), "text/event-stream".into())], delay: Duration::ZERO,
            }).await;
            let (_provider_directory, service, _, model) = test_service(&url, AiApiFormat::ChatCompletions, AiModelConfig::default()).await;
            chat.preload_memory(Some(thread)).await.unwrap();
            let request: StartAiChatGenerationRequest = serde_json::from_value(json!({
                "conversationId":thread,"content":"请给一句简短的确认","attachmentIds":[],"modelConfigId":model.id,
            })).unwrap();
            let task = chat.start_generation(Arc::new(service), None, request, tauri::ipc::Channel::new(|_| Ok(())))
                .await.unwrap();
            assert!(!task.agent_execution);
            let wire = tokio::time::timeout(Duration::from_secs(5), captured).await.unwrap().unwrap();
            serde_json::from_str(wire.split_once("\r\n\r\n").unwrap().1).unwrap()
        }

        let a_body = capture(&chat, &a).await.to_string();
        assert_eq!(a_body.matches("GLOBAL_MEMORY_FIXTURE").count(), 1);
        assert_eq!(a_body.matches("PROJECT_A_MEMORY_FIXTURE").count(), 1);
        let b_body = capture(&chat, &b).await.to_string();
        assert_eq!(b_body.matches("GLOBAL_MEMORY_FIXTURE").count(), 1);
        assert!(!b_body.contains("PROJECT_A_MEMORY_FIXTURE"));
        let entry = chat.memory_page(0, None).await.unwrap().entries.into_iter().find(|entry| entry.topic == "local").unwrap();
        chat.change_memory(AiMemoryChange::Forget { id: entry.id, revision: entry.revision }).await.unwrap();
        let reopened = new_chat();
        let after = capture(&reopened, &a).await.to_string();
        assert_eq!(after.matches("GLOBAL_MEMORY_FIXTURE").count(), 1);
        assert!(!after.contains("PROJECT_A_MEMORY_FIXTURE"));
        chat.shutdown();
        reopened.shutdown();
        chat.wait_for_shutdown().await;
        reopened.wait_for_shutdown().await;
    }

    async fn enqueue_test_memory(pool: &sqlx::SqlitePool, model: &AiModel, message: &str) {
        use crate::infrastructure::ai_memory_repository::{Memories, enqueue};
        use crate::modules::ai::memory::AiMemoryChange;
        let repo = Memories(pool);
        repo.change(AiMemoryChange::Configure {
            recall: true,
            contribute: true,
        })
        .await
        .unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("INSERT INTO ai_chat_conversations(id,title,created_at,updated_at) VALUES('a','test','1','1')").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,content,created_at,updated_at) VALUES('u','a',0,'user',?,'1','1'),('r','a',1,'assistant','','1','1')").bind(message).execute(&mut *tx).await.unwrap();
        enqueue(&mut tx, "a", "u", "r", &model.id, &model.provider_id)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn memory_worker_update_shutdown_releases_claim_and_stops_idle_service() {
        use crate::infrastructure::ai_memory_repository::Memories;
        use crate::modules::ai::memory_worker::MemoryWorker;
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", server.local_addr().unwrap());
        let (dir, service, _, model) =
            test_service(&url, AiApiFormat::ChatCompletions, AiModelConfig::default()).await;
        let pool = Persistence::for_test(
            &dir.path().join("memory.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await
        .pool_handle()
        .unwrap();
        let files = super::super::memory_files::MemoryFiles::new(
            dir.path().join("ai-memory"),
            Arc::new(Semaphore::new(1)),
        );
        let worker = MemoryWorker::default();
        let tasks = crate::tasks::TaskRegistry::default();
        worker.start(
            pool.clone(),
            Arc::new(service),
            tasks.clone(),
            files.clone(),
        );
        files.wait_for_initial_load().await;
        assert_eq!(tasks.active_counts().get("memory-session"), Some(&1));
        assert!(!tasks.has_update_blockers());
        enqueue_test_memory(&pool, &model, "以后验收只看桌面").await;
        worker.wake();
        // Hold the loopback request open until the real shutdown signal.
        let _pending = tokio::time::timeout(Duration::from_secs(6), server.accept())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(tasks.active_counts().get("memory-judgment"), Some(&1));
        tasks.begin_shutdown();
        worker.shutdown();
        tasks.cancel_all();
        tokio::time::timeout(Duration::from_secs(3), async {
            worker.join().await;
            tasks.wait_for_shutdown().await;
        })
        .await
        .unwrap();
        assert!(tasks.active_counts().is_empty());
        assert!(Memories(&pool).claim().await.unwrap().is_some());
        pool.close().await;
    }

    #[tokio::test]
    async fn memory_worker_uses_an_independent_request_and_survives_restart() {
        use crate::infrastructure::ai_memory_repository::Memories;
        use crate::modules::ai::memory_worker::MemoryWorker;
        let message = "以后验收只看桌面";
        let judgment = json!({"items":[{"quote":message,"intent":"remember","topic":"验收范围","rule":"仅验证桌面端","category":"feedback","personal":true,"relation":"new"}]});
        let event =
            json!({"choices":[{"delta":{"content":judgment.to_string()},"finish_reason":"stop"}]});
        let (url, request) = spawn_mock(MockResponse {
            status: 200,
            body: format!("data: {event}\n\ndata: [DONE]\n\n"),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (dir, service, _, model) =
            test_service(&url, AiApiFormat::ChatCompletions, AiModelConfig::default()).await;
        let path = dir.path().join("memory.sqlite");
        let open = || Persistence::for_test(&path, Arc::new(TestDataProtector));
        let pool = open().await.pool_handle().unwrap();
        enqueue_test_memory(&pool, &model, message).await;
        let files = super::super::memory_files::MemoryFiles::new(
            dir.path().join("ai-memory"), Arc::new(Semaphore::new(1)));
        let worker = MemoryWorker::default();
        worker.start(pool.clone(), Arc::new(service), Default::default(), files.clone());
        let receipt = tokio::time::timeout(Duration::from_secs(6), worker.receipt(&pool, "u"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt, "已记住。");
        let request = request.await.unwrap();
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert!(
            body["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains(message)
        );
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        for key in ["tools", "conversation", "previous_response_id"] {
            assert!(body.get(key).is_none());
        }
        worker.join().await;
        pool.close().await;
        let reopened = open().await.pool_handle().unwrap();
        let files = super::super::memory_files::MemoryFiles::new(
            dir.path().join("ai-memory"), Arc::new(Semaphore::new(1)));
        files.prepare().await.unwrap();
        let view = files.snapshot("", true);
        assert!(view.text.contains("仅验证桌面端"));
        assert_eq!(Memories(&reopened).receipt("u").await.unwrap().as_deref(), Some("已记住。"));
    }

    #[test]
    fn prediction_keeps_instructions_separate_and_uses_protocol_defaults() {
        for format in [
            AiApiFormat::Responses,
            AiApiFormat::AnthropicMessages,
            AiApiFormat::ChatCompletions,
        ] {
            let body = prediction_body(format, "selected", Some(2048), "rules", "history").unwrap();
            assert_eq!(body["model"], "selected");
            assert!(body.get("tools").is_none() && body.get("previous_response_id").is_none());
            match format {
                AiApiFormat::Responses => {
                    assert_eq!(body["input"], "history");
                    assert_eq!(body["instructions"], "rules");
                    assert_eq!(body["store"], false);
                    assert!(body.get("max_output_tokens").is_none());
                }
                AiApiFormat::AnthropicMessages => {
                    assert_eq!(body["system"], "rules");
                    assert_eq!(body["messages"][0]["content"], "history");
                    assert_eq!(body["max_tokens"], 2048);
                }
                AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                    assert_eq!(body["messages"][0]["content"], "rules");
                    assert_eq!(body["messages"][1]["content"], "history");
                    assert!(body.get("max_tokens").is_none());
                }
            }
        }
    }

    #[tokio::test]
    async fn prediction_sends_context_and_preferences_to_the_selected_model_only() {
        use crate::modules::ai::memory::Job;
        use crate::modules::ai::chat::{
            AiChatService,
            prediction::{PredictionRequest, PredictionSource},
        };
        let answer = "一个中等大小的苹果含多少膳食纤维？";
        let delta = json!({"choices":[{"delta":{"content":json!({"suggestion":answer}).to_string()},"finish_reason":"stop"}]});
        let (url, request) = spawn_mock(MockResponse {
            status: 200,
            body: format!("data: {delta}\n\ndata: [DONE]\n\n"),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (dir, service, _, model) =
            test_service(&url, AiApiFormat::ChatCompletions, AiModelConfig::default()).await;
        let persistence =
            Persistence::for_test(&dir.path().join("chat.sqlite"), Arc::new(TestDataProtector))
                .await;
        let pool = persistence.pool_handle().unwrap();
        sqlx::query("INSERT INTO ai_chat_conversations(id,title,model_config_id,created_at,updated_at) VALUES('a','test',?,'1','1')")
            .bind(&model.id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,content,created_at,updated_at) VALUES
            ('u','a',0,'user','苹果有哪些营养成分？','1','1'),('r','a',1,'assistant','主要有膳食纤维和维生素。','1','1'),
            ('u2','a',2,'user','具体一点','1','1'),('r2','a',3,'assistant','每百克苹果约有2.4克膳食纤维。','1','1')")
            .execute(&pool).await.unwrap();
        let tasks = crate::tasks::TaskRegistry::default();
        let chat = AiChatService::new(
            &persistence,
            dir.path(),
            tasks.clone(),
            Arc::new(Semaphore::new(4)),
            None,
        );
        let memory_source = Job {
            seq: 1,
            source: "u".into(),
            lease: String::new(),
            model: model.id.clone(),
            provider: model.provider_id.clone(),
            scope: String::new(),
            content: "苹果营养按整颗算".into(),
            previous: String::new(),
            cursor: 0,
            attempts: 0,
            epoch: 0,
        };
        let preference = serde_json::from_value(json!({
            "items": [{
                "intent": "remember",
                "quote": "苹果营养按整颗算",
                "topic": "苹果",
                "rule": "苹果营养按整颗算",
                "personal": true,
                "category": "user",
                "relation": "new"
            }]
        }))
        .unwrap();
        chat.memory_files()
            .commit(&memory_source, Vec::new(), preference, 1, Vec::new())
            .await
            .unwrap();
        chat.preload_memory(Some("a")).await.unwrap();
        let make = |reply_id: &str| PredictionRequest {
            request_id: uuid::Uuid::new_v4().to_string(),
            model_config_id: model.id.clone(),
            source: PredictionSource::Conversation {
                conversation_id: "a".into(),
                reply_id: reply_id.into(),
            },
        };
        assert!(
            chat.predict_message(&service, make("r"))
                .await
                .unwrap()
                .is_none()
        );
        let suggestion = chat.predict_message(&service, make("r2")).await.unwrap();
        assert_eq!(suggestion.as_deref(), Some(answer));
        let request = request.await.unwrap();
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], "mock-model");
        assert!(body.get("tools").is_none() && body.get("max_tokens").is_none());
        assert_eq!(body["messages"][0]["role"], "system");
        let context: Value =
            serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(context["messages"][0]["content"], "苹果有哪些营养成分？");
        assert_eq!(context["messages"][2]["content"], "具体一点");
        assert_eq!(
            context["messages"][3]["content"],
            "每百克苹果约有2.4克膳食纤维。"
        );
        assert_eq!(context["preferences"], json!(["苹果营养按整颗算"]));
        assert!(tasks.active_counts().is_empty());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ai_chat_messages")
                .fetch_one(&pool)
                .await
                .unwrap(),
            4
        );

        // A queued prediction must release its registration when the user starts typing.
        let _permit = service.background_slots.acquire().await.unwrap();
        let pending = make("r2");
        let id = pending.request_id.clone();
        let running = chat.predict_message(&service, pending);
        let cancel = async {
            tokio::task::yield_now().await;
            chat.cancel_prediction(&id).unwrap();
        };
        let (result, ()) = tokio::join!(running, cancel);
        assert!(result.unwrap().is_none());
        assert!(tasks.active_counts().is_empty());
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
    async fn rejected_summary_records_http_error_without_untrusted_body() {
        let (base, request) = spawn_mock(MockResponse {
            status: 401,
            body: json!({"error":{"message":"private detail mock-secret"}}).to_string(),
            headers: vec![],
            delay: Duration::ZERO,
        })
        .await;
        let (dir, service, _, model) =
            test_service(&base, AiApiFormat::Responses, AiModelConfig::default()).await;
        let result = service
            .summarize_chat_context(
                &model.id,
                "sensitive context",
                256,
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(result.unwrap_err().code, "ai.authentication_failed");
        assert!(request.await.unwrap().starts_with("POST /v1/responses "));
        let db = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("ai-http.sqlite")),
        )
        .await
        .unwrap();
        let row: (String, String, i64, i64, String, Option<i64>, i64) = sqlx::query_as(
            "SELECT inbound_endpoint, upstream_endpoint, status_code, upstream_status_code,
                    response_body, first_token_ms, total_duration_ms
             FROM ai_model_call_logs WHERE source='summary' AND outcome='failed' AND message_id IS NULL"
        ).fetch_one(&db).await.unwrap();
        assert_eq!(row.0, "/v1/responses");
        assert_eq!(row.1, "/v1/responses");
        assert_eq!((row.2, row.3), (401, 401));
        assert_eq!(row.5, None);
        assert!(row.6 >= 0);
        let body: Value = serde_json::from_str(&row.4).unwrap();
        assert_eq!(body["error"]["code"], "ai.authentication_failed");
        assert!(
            !row.4.contains("mock-secret")
                && !row.4.contains("private")
                && !row.4.contains("sensitive")
        );
        db.close().await;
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
        assert_eq!(body["max_output_tokens"], 16);
        assert_eq!(body["stream"], true);
        assert_eq!(result.response_excerpt, "OK from responses");
        assert_eq!(result.evidence, AiProviderTestEvidence::Text);
    }

    #[tokio::test]
    async fn chat_test_accepts_reasoning_delta_as_protocol_evidence() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: [
                "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"正在推理\"}}]}\n\n",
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

        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("reasoning delta is valid protocol evidence");

        assert_eq!(result.evidence, AiProviderTestEvidence::Reasoning);
        assert_eq!(result.response_excerpt, "已收到推理增量");
        request.await.expect("mock request");
    }

    #[test]
    fn model_test_hard_deadline_is_four_seconds() {
        assert_eq!(MODEL_TEST_TIMEOUT, Duration::from_secs(4));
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
                None,
                None,
                |_| Ok(()),
            )
            .await
            .expect_err("non-SSE response must be rejected");

        assert_eq!(error.code, "ai.streaming_unsupported");
        assert!(!error.request_id.is_empty());
        request.await.expect("mock request");
    }

    #[tokio::test]
    async fn responses_test_accepts_sse_stream_without_content_type_header() {
        async fn spawn_no_content_type(chunks: Vec<&'static str>) -> (String, JoinHandle<()>) {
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
                        expected_length = Some(header_end + content_length);
                    }
                    if expected_length.is_some_and(|length| request.len() >= length) {
                        break;
                    }
                }
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                for chunk in chunks {
                    let header = format!("{:x}\r\n", chunk.len());
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(chunk.as_bytes()).await;
                    let _ = stream.write_all(b"\r\n").await;
                    let _ = stream.flush().await;
                }
                let _ = stream.write_all(b"0\r\n\r\n").await;
            });
            (format!("http://{address}/v1"), handle)
        }

        let (sse_url, sse_handle) = spawn_no_content_type(vec![
            "ev",
            "ent: response.created\ndata: {\"type\":\"response.created\"}\n\n",
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}\n\n",
            "event: response.completed\ndata: {\"type\":\"response.completed\"}\n\n",
        ])
        .await;
        let (_dir, service, _provider, model) =
            test_service(&sse_url, AiApiFormat::Responses, AiModelConfig::default()).await;
        let result = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect("chunked SSE stream without Content-Type should be accepted");
        assert_eq!(result.response_excerpt, "OK");
        sse_handle.await.expect("mock sse task");

        let (json_url, json_handle) =
            spawn_no_content_type(vec!["{\"choices\":[{\"message\":{\"content\":\"OK\"}}]}"]).await;
        let (_dir, service, _provider, model) =
            test_service(&json_url, AiApiFormat::Responses, AiModelConfig::default()).await;
        let error = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect_err("non-SSE JSON body without Content-Type must be rejected");
        assert_eq!(error.code, "ai.streaming_unsupported");
        json_handle.await.expect("mock json task");
    }

    #[tokio::test]
    async fn stream_rejects_explicit_non_sse_content_type_even_with_data_prefix() {
        let (base_url, request) = spawn_mock(MockResponse {
            status: 200,
            body: "data: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}\n\n".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            delay: Duration::ZERO,
        })
        .await;
        let (_directory, service, _provider, model) =
            test_service(&base_url, AiApiFormat::Responses, AiModelConfig::default()).await;
        let error = service
            .test_model(AiModelIdRequest { model_id: model.id })
            .await
            .expect_err("explicit non-SSE Content-Type must be rejected");
        assert_eq!(error.code, "ai.streaming_unsupported");
        request.await.expect("mock request");
    }

    #[test]
    fn sniff_sse_prefix_handles_split_prefixes_bom_and_non_sse_bodies() {
        assert_eq!(sniff_sse_prefix(b""), None);
        assert_eq!(sniff_sse_prefix(b"  \r\n"), None);
        assert_eq!(sniff_sse_prefix(b"\xEF\xBB\xBFev"), None);
        assert_eq!(sniff_sse_prefix(b"\xEF\xBB\xBFevent: response.created\n"), Some(true));
        assert_eq!(sniff_sse_prefix(b"data: {\"x\":1}\n\n"), Some(true));
        assert_eq!(sniff_sse_prefix(b": keep-alive\n\n"), Some(true));
        assert_eq!(sniff_sse_prefix(b"{\"choices\":[]}"), Some(false));
        assert_eq!(sniff_sse_prefix(b"<html>error</html>"), Some(false));
        assert_eq!(sniff_sse_prefix(b"data is not sse"), Some(false));
    }

    #[test]
    fn attachment_file_protocol_and_redaction() {
        let mut message = AiChatRequestMessage {
            role: "user",
            parts: vec![AiChatRequestPart::File {
                name: "report.pdf".into(),
                mime: "application/pdf".into(),
                data: "JVBERi0=".into(),
            }],
        };
        let chat = render_chat_request_message(AiApiFormat::ChatCompletions, &message).unwrap();
        assert_eq!(
            chat["content"][0]["file"]["file_data"],
            "data:application/pdf;base64,JVBERi0="
        );
        assert!(!request_body_for_log(&chat).contains("JVBERi0="));
        message.parts[0] = AiChatRequestPart::File {
            name: "table.csv".into(),
            mime: "text/csv".into(),
            data: "YSxi".into(),
        };
        assert!(render_chat_request_message(AiApiFormat::ChatCompletions, &message).is_err());
        let wire = render_chat_request_message(AiApiFormat::Responses, &message).unwrap();
        assert_eq!(wire["content"][0]["type"], "input_file");
        let mut chunks = HashMap::new();
        let graph = render_agent_message(AiApiFormat::Responses, &message, &mut chunks).unwrap();
        assert_eq!(chunks.values().next(), Some(&"YSxi"));
        assert!(!graph.to_string().contains("YSxi"));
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
        )
        .expect("render responses multimodal message");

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
    fn classifies_the_final_request_without_guessing_from_user_text() {
        let messages = [AiChatRequestMessage {
            role: "user",
            parts: vec![
                AiChatRequestPart::Memory("earlier summary".into()),
                AiChatRequestPart::Text("--- 附件：not-a-file ---".into()),
                AiChatRequestPart::FileText("actual file".into()),
                AiChatRequestPart::ImageDataUrl("data:image/png;base64,AA==".into()),
            ],
        }];
        let body = json!({ "instructions":"runtime rules", "tools":[{"name":"lookup"}], "input":[
            {"role":"user","content":"rendered history"}, {"role":"assistant","content":"follow-up"}] });
        let counts = request_breakdown(&messages, &body);
        assert_eq!(counts.system, estimate_value(&body["instructions"]));
        assert_eq!(counts.tools, estimate_value(&body["tools"]));
        assert_eq!(counts.memory, estimate_value(&json!("earlier summary")));
        assert_eq!(counts.files, estimate_value(&json!("actual file")) + 2048);
        assert_eq!(
            counts.chat,
            estimate_value(&json!("--- 附件：not-a-file ---")) + estimate_value(&body["input"][1])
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
        let private = request_body_for_log(&json!({
            "contents":[{"parts":[{"inlineData":{"data":"fixture-image"}},{"thoughtSignature":"fixture-sig"}]}],
            "reasoning_content":"fixture-thinking", "encrypted_content":"fixture-token",
        }));
        assert!(!private.contains("fixture-"));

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
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\r\n\r\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2,\"prompt_tokens_details\":{\"cached_tokens\":7}}}\n\n",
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
        let receipts = parking_lot::Mutex::new(Vec::new());
        let mut observer = ChatStreamObserver::new("", None, &|_| {});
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
                Some(&mut observer),
                Some(&|usage| receipts.lock().push(usage)),
                |delta| {
                    deltas.push_str(delta);
                    Ok(())
                },
            )
            .await
            .expect("stream chat");
        let (started, mut call) = observer.call.expect("HTTP attempt");
        call.finish(
            started.elapsed().as_millis() as i64,
            result.finish_reason.as_deref(),
            None,
        );
        assert_eq!(call.status_code, Some(200));
        assert_eq!(call.upstream_status_code, Some(200));
        assert_eq!(
            call.inbound_endpoint.as_deref(),
            Some("/v1/chat/completions")
        );
        assert_eq!(call.upstream_endpoint, call.inbound_endpoint);
        assert!(call.first_token_ms.is_some());
        assert_eq!(call.input_tokens, Some(12));
        assert_eq!(call.output_tokens, Some(2));
        assert_eq!(call.cache_read_tokens, Some(7));
        let response: Value = serde_json::from_str(call.response_body.as_deref().unwrap()).unwrap();
        assert_eq!(response["usage"]["cache_read_input_tokens"], 7);
        assert_eq!(response["status"], "completed");
        assert_eq!(response["finish_reason"], "stop");
        assert!(!response.to_string().contains("你好"));
        let snapshots = receipts.lock();
        assert_eq!(snapshots[0].input_tokens, None);
        assert_eq!(snapshots[0].breakdown.unwrap().files, 2048);
        assert_eq!(snapshots.last().unwrap().input_tokens, Some(12));
        assert_eq!(snapshots.last().unwrap().breakdown, result.usage.breakdown);
        drop(snapshots);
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
    fn stream_cache_receipts_preserve_reported_counts_across_frames() {
        for (format, frames, expected) in [
            (
                AiApiFormat::ChatCompletions,
                vec![json!({"choices":[],"usage":{"prompt_tokens":12,
                    "prompt_cache_hit_tokens":8,"prompt_cache_miss_tokens":4}})],
                (Some(8), None),
            ),
            (
                AiApiFormat::Responses,
                vec![
                    json!({"type":"response.completed","response":{"usage":{"input_tokens":12,
                    "input_tokens_details":{"cached_tokens":7,
                        "cache_write_tokens_details":{"ttl_30m_tokens":3,"ttl_12h_tokens":2}}}}}),
                ],
                (Some(7), Some(5)),
            ),
            (
                AiApiFormat::AnthropicMessages,
                vec![
                    json!({"type":"message_start","message":{"usage":{"input_tokens":12,
                        "cache_read_input_tokens":8,"cache_creation":{
                            "ephemeral_5m_input_tokens":3,"ephemeral_1h_input_tokens":2}}}}),
                    json!({"type":"message_delta","usage":{"output_tokens":3}}),
                ],
                (Some(8), Some(5)),
            ),
            (
                AiApiFormat::AnthropicMessages,
                vec![
                    json!({"type":"message_start","message":{"usage":{"input_tokens":12,
                    "cache_creation_input_tokens":0,"cache_creation":{"ephemeral_5m_input_tokens":3}}}}),
                ],
                (None, Some(0)),
            ),
        ] {
            let mut observer = ChatStreamObserver::new("", None, &|_| {});
            observer.call = Some((Instant::now(), Default::default()));
            let mut usage = AiStreamUsage::default();
            for frame in frames {
                parse_sse_event(
                    format,
                    format!("data: {frame}").as_bytes(),
                    &mut String::new(),
                    &mut usage,
                    &mut None,
                    Some(&mut observer),
                    &mut |_| Ok(()),
                )
                .unwrap();
            }
            let (_, call) = observer.call.unwrap();
            assert_eq!(call.input_tokens, Some(12));
            assert_eq!(
                (call.cache_read_tokens, call.cache_creation_tokens),
                expected
            );
        }
    }

    #[test]
    fn responses_sse_delta_and_usage_are_parsed() {
        let mut output = String::new();
        let mut usage = AiStreamUsage::default();
        let mut finish_reason = None;
        let mut received = String::new();
        let delta = parse_sse_event(
            AiApiFormat::Responses,
            b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}",
            &mut output,
            &mut usage,
            &mut finish_reason,
            None,
            &mut |delta| {
                received.push_str(delta);
                Ok(())
            },
        )
        .expect("response delta");
        let completed = parse_sse_event(
            AiApiFormat::Responses,
            b"data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":9,\"output_tokens\":1}}}",
            &mut output,
            &mut usage,
            &mut finish_reason,
            None,
            &mut |_| Ok(()),
        )
        .expect("response usage");
        assert_eq!(output, "OK");
        assert_eq!(received, "OK");
        assert_eq!(usage.input_tokens, Some(9));
        assert_eq!(usage.output_tokens, Some(1));
        assert_eq!(finish_reason.as_deref(), Some("stop"));
        assert!(delta.activity);
        assert_eq!(delta.evidence, Some(AiProviderTestEvidence::Text));
        assert!(completed.terminal);
    }

    #[test]
    fn reasoning_events_are_normalized_for_supported_protocols() {
        for (format, event) in [
            (
                AiApiFormat::ChatCompletions,
                b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"analysis\"}}]}".as_slice(),
            ),
            (
                AiApiFormat::Responses,
                b"data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"analysis\"}".as_slice(),
            ),
            (
                AiApiFormat::AnthropicMessages,
                b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"analysis\"}}".as_slice(),
            ),
        ] {
            let mut output = String::new();
            let mut usage = AiStreamUsage::default();
            let mut finish_reason = None;
            let progress = parse_sse_event(
                format,
                event,
                &mut output,
                &mut usage,
                &mut finish_reason,
                None,
                &mut |_| Ok(()),
            )
            .expect("reasoning event");
            assert!(progress.activity);
            assert_eq!(progress.evidence, Some(AiProviderTestEvidence::Reasoning));
            assert!(output.is_empty());
        }
    }

    #[tokio::test]
    #[ignore = "waits 105 seconds for the loopback summary provider"]
    async fn summary_accepts_delayed_provider_headers() {
        let (url, request) = spawn_mock(MockResponse {
            status: 200,
            body: concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"accepted\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            ).into(),
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            delay: Duration::from_secs(105),
        })
        .await;
        let (_dir, service, _, model) =
            test_service(&url, AiApiFormat::ChatCompletions, AiModelConfig::default()).await;
        let result = service
            .summarize_chat_context(
                &model.id,
                "Summarize the fixture.",
                256,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(result.text, "accepted");
        request.await.unwrap();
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
                    None,
                    None,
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
                    None,
                    None,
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
