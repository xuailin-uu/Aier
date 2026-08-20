use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub const AI_CONFIG_SCHEMA_VERSION: u32 = 1;
pub const MAX_AI_PROVIDERS: i64 = 128;
pub const MAX_AI_MODELS: i64 = 1_000;
pub const MAX_ADAPTER_RULES: usize = 32;
pub const MAX_EXTRA_BODY_PARAMETERS: usize = 32;
pub const MAX_EXTRA_BODY_OPTIONS: usize = 64;
pub const MAX_EMBEDDING_DIMENSIONS: usize = 64;
pub const MAX_EXTRA_BODY_BYTES: usize = 32 * 1024;
const MAX_JSON_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(untagged)]
pub enum JsonValue {
    Null(()),
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiApiFormat {
    ChatCompletions,
    Responses,
}

impl AiApiFormat {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chatCompletions",
            Self::Responses => "responses",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "chatCompletions" => Some(Self::ChatCompletions),
            "responses" => Some(Self::Responses),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiModelCategory {
    Text,
    Image,
    Multimodal,
    Embedding,
    Reranker,
}

impl AiModelCategory {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Multimodal => "multimodal",
            Self::Embedding => "embedding",
            Self::Reranker => "reranker",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "text" => Some(Self::Text),
            "image" => Some(Self::Image),
            "multimodal" => Some(Self::Multimodal),
            "embedding" => Some(Self::Embedding),
            "reranker" => Some(Self::Reranker),
            _ => None,
        }
    }

    pub fn purpose(self) -> AiModelPurpose {
        match self {
            Self::Text | Self::Multimodal => AiModelPurpose::Chat,
            Self::Image => AiModelPurpose::ImageGeneration,
            Self::Embedding => AiModelPurpose::Embedding,
            Self::Reranker => AiModelPurpose::Rerank,
        }
    }

    pub fn supports_text_test(self) -> bool {
        matches!(self, Self::Text | Self::Multimodal)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiModelPurpose {
    Chat,
    ImageGeneration,
    Embedding,
    Rerank,
}

impl AiModelPurpose {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::ImageGeneration => "imageGeneration",
            Self::Embedding => "embedding",
            Self::Rerank => "rerank",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl ReasoningEffort {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum BuiltInToolKind {
    WebSearch,
    WebExtractor,
    CodeInterpreter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SemanticParameter {
    ThinkingEnabled,
    ThinkingBudgetTokens,
    ReasoningEffort,
    WebSearchEnabled,
    WebExtractorEnabled,
    CodeInterpreterEnabled,
}

impl SemanticParameter {
    fn is_boolean(self) -> bool {
        matches!(
            self,
            Self::ThinkingEnabled
                | Self::WebSearchEnabled
                | Self::WebExtractorEnabled
                | Self::CodeInterpreterEnabled
        )
    }

    fn is_enum(self) -> bool {
        matches!(self, Self::ReasoningEffort)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ExtraBodyTransform {
    Passthrough,
    BooleanMap {
        #[specta(type = JsonValue)]
        true_value: Value,
        #[specta(type = Option<JsonValue>)]
        false_value: Option<Value>,
    },
    EnumMap {
        #[specta(type = BTreeMap<String, JsonValue>)]
        values: BTreeMap<String, Value>,
    },
    Constant {
        #[specta(type = JsonValue)]
        value: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtraBodyRule {
    pub id: String,
    pub source: SemanticParameter,
    pub target_path: Vec<String>,
    pub transform: ExtraBodyTransform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExtraBodyValueType {
    Text,
    Number,
    Boolean,
    Json,
    SingleSelect,
    MultiSelect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtraBodyParameter {
    pub key: String,
    pub description: String,
    pub value_type: ExtraBodyValueType,
    pub options: Vec<String>,
    #[specta(type = JsonValue)]
    pub default_value: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiModelCapabilities {
    pub supports_vision: bool,
    pub supports_structured_output: bool,
    pub supports_function_calling: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GenerationDefaults {
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThinkingDefaults {
    pub enabled: Option<bool>,
    pub budget_tokens: Option<u32>,
    pub effort: Option<ReasoningEffort>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiModelConfig {
    pub schema_version: u32,
    pub capabilities: AiModelCapabilities,
    pub context_window: Option<u32>,
    pub generation: GenerationDefaults,
    pub thinking: ThinkingDefaults,
    pub supported_reasoning_efforts: Vec<ReasoningEffort>,
    pub built_in_tools: Vec<BuiltInToolKind>,
    pub embedding_dimensions: Vec<u32>,
    #[specta(type = JsonValue)]
    pub static_extra_body: Value,
    pub extra_body_rules: Vec<ExtraBodyRule>,
    #[serde(default)]
    pub extra_body_parameters: Vec<ExtraBodyParameter>,
}

impl Default for AiModelConfig {
    fn default() -> Self {
        Self {
            schema_version: AI_CONFIG_SCHEMA_VERSION,
            capabilities: AiModelCapabilities::default(),
            context_window: None,
            generation: GenerationDefaults::default(),
            thinking: ThinkingDefaults::default(),
            supported_reasoning_efforts: Vec::new(),
            built_in_tools: Vec::new(),
            embedding_dimensions: Vec::new(),
            static_extra_body: json!({}),
            extra_body_rules: Vec::new(),
            extra_body_parameters: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SemanticAiOptions {
    pub thinking_enabled: Option<bool>,
    pub thinking_budget_tokens: Option<u32>,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub built_in_tools: Vec<BuiltInToolKind>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_format: AiApiFormat,
    pub has_api_key: bool,
    pub model_count: u32,
    pub has_testable_model: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateAiProviderRequest {
    pub name: String,
    pub base_url: String,
    pub api_format: AiApiFormat,
    pub api_key: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ApiKeyChange {
    Unchanged,
    Replace { value: String },
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAiProviderRequest {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_format: AiApiFormat,
    pub api_key_change: ApiKeyChange,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderIdRequest {
    pub provider_id: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAiProviderPreview {
    pub provider_id: String,
    pub provider_name: String,
    pub model_count: u32,
    pub confirmation_token: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAiProviderRequest {
    pub provider_id: String,
    pub confirmation_token: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAiModel {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FetchAiModelsResponse {
    pub models: Vec<RemoteAiModel>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderTestResult {
    pub provider_id: String,
    pub model_id: String,
    pub latency_ms: u64,
    pub response_excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiModel {
    pub id: String,
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    pub display_name: String,
    pub category: AiModelCategory,
    pub purpose: AiModelPurpose,
    pub sort_order: u32,
    pub is_default: bool,
    pub config: AiModelConfig,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateAiModelRequest {
    pub provider_id: String,
    pub model_id: String,
    pub display_name: String,
    pub category: AiModelCategory,
    pub is_default: bool,
    pub config: AiModelConfig,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAiModelRequest {
    pub id: String,
    pub provider_id: String,
    pub model_id: String,
    pub display_name: String,
    pub category: AiModelCategory,
    pub is_default: bool,
    pub config: AiModelConfig,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiModelIdRequest {
    pub model_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReorderAiModelsRequest {
    pub purpose: AiModelPurpose,
    pub ordered_model_ids: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TextInvocationOptions {
    pub generation: GenerationDefaults,
    pub semantic: SemanticAiOptions,
    pub standard_tools: Vec<Value>,
    pub use_model_generation_defaults: bool,
    pub use_model_semantic_defaults: bool,
}

pub fn normalize_provider_input(
    name: &str,
    base_url: &str,
    api_key: Option<&str>,
) -> AppResult<(String, String)> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(field_error("ai.invalid_name", "供应商名称格式无效", "name"));
    }
    if let Some(api_key) = api_key
        && (api_key.trim().is_empty()
            || api_key.len() > 16 * 1024
            || api_key.contains(['\r', '\n']))
    {
        return Err(field_error(
            "ai.invalid_api_key",
            "API Key 格式无效",
            "apiKey",
        ));
    }
    Ok((name.to_string(), normalize_base_url(base_url)?))
}

pub fn normalize_base_url(raw: &str) -> AppResult<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 2_048 {
        return Err(field_error(
            "ai.invalid_base_url",
            "请求地址格式无效",
            "baseUrl",
        ));
    }
    let url = reqwest::Url::parse(raw)
        .map_err(|_| field_error("ai.invalid_base_url", "请求地址格式无效", "baseUrl"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
    {
        return Err(field_error(
            "ai.invalid_base_url",
            "请求地址不能包含凭据、查询或片段",
            "baseUrl",
        ));
    }
    match url.scheme() {
        "https" => {}
        "http" if is_loopback_host(url.host_str().unwrap_or_default()) => {}
        _ => {
            return Err(field_error(
                "ai.insecure_base_url",
                "仅 localhost 或回环地址允许使用 HTTP",
                "baseUrl",
            ));
        }
    }
    let normalized = url.as_str().trim_end_matches('/').to_string();
    if normalized.is_empty() {
        return Err(field_error(
            "ai.invalid_base_url",
            "请求地址格式无效",
            "baseUrl",
        ));
    }
    Ok(normalized)
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

pub fn validate_model_input(
    model_id: &str,
    display_name: &str,
    category: AiModelCategory,
    config: &mut AiModelConfig,
) -> AppResult<(String, String)> {
    let model_id = model_id.trim();
    let display_name = display_name.trim();
    if model_id.is_empty() || model_id.len() > 256 || model_id.chars().any(char::is_control) {
        return Err(field_error(
            "ai.invalid_model_id",
            "模型 ID 格式无效",
            "modelId",
        ));
    }
    if display_name.is_empty()
        || display_name.chars().count() > 120
        || display_name.chars().any(char::is_control)
    {
        return Err(field_error(
            "ai.invalid_display_name",
            "模型名称格式无效",
            "displayName",
        ));
    }
    if config.schema_version != AI_CONFIG_SCHEMA_VERSION {
        return Err(field_error(
            "ai.invalid_config",
            "模型配置版本无效",
            "config",
        ));
    }
    if config.extra_body_rules.len() > MAX_ADAPTER_RULES {
        return Err(field_error(
            "ai.too_many_rules",
            "参数适配规则数量超过上限",
            "config.extraBodyRules",
        ));
    }
    if config.extra_body_parameters.len() > MAX_EXTRA_BODY_PARAMETERS {
        return Err(field_error(
            "ai.too_many_extra_body_parameters",
            "extra_body 参数数量超过上限",
            "config.extraBodyParameters",
        ));
    }
    if config.embedding_dimensions.len() > MAX_EMBEDDING_DIMENSIONS {
        return Err(field_error(
            "ai.too_many_dimensions",
            "向量维度数量超过上限",
            "config.embeddingDimensions",
        ));
    }
    config.embedding_dimensions.sort_unstable();
    config.embedding_dimensions.dedup();
    if config.embedding_dimensions.contains(&0) {
        return Err(field_error(
            "ai.invalid_dimension",
            "向量维度必须为正整数",
            "config.embeddingDimensions",
        ));
    }
    if category != AiModelCategory::Embedding && !config.embedding_dimensions.is_empty() {
        return Err(field_error(
            "ai.invalid_dimension",
            "仅向量模型可设置维度列表",
            "config.embeddingDimensions",
        ));
    }
    if config.capabilities.supports_vision && category != AiModelCategory::Multimodal {
        return Err(field_error(
            "ai.invalid_capability",
            "视觉能力只能用于多模态模型",
            "config.capabilities.supportsVision",
        ));
    }
    if !category.supports_text_test() && has_text_generation_config(config) {
        return Err(field_error(
            "ai.invalid_config_for_category",
            "该模型分类本期只支持通用元数据",
            "config",
        ));
    }
    validate_generation(&config.generation, config.context_window)?;
    validate_thinking(config)?;
    normalize_extra_body_parameters(&mut config.extra_body_parameters);
    validate_extra_body(
        &config.static_extra_body,
        &config.extra_body_rules,
        &config.extra_body_parameters,
    )?;
    let encoded = serde_json::to_vec(config)
        .map_err(|_| field_error("ai.invalid_config", "模型配置无法序列化", "config"))?;
    if encoded.len() > MAX_EXTRA_BODY_BYTES {
        return Err(field_error(
            "ai.config_too_large",
            "模型 JSON 配置超过 32 KiB 上限",
            "config",
        ));
    }
    Ok((model_id.to_string(), display_name.to_string()))
}

fn has_text_generation_config(config: &AiModelConfig) -> bool {
    config.capabilities != AiModelCapabilities::default()
        || config.context_window.is_some()
        || config.generation != GenerationDefaults::default()
        || config.thinking != ThinkingDefaults::default()
        || !config.supported_reasoning_efforts.is_empty()
        || !config.built_in_tools.is_empty()
        || config.static_extra_body != json!({})
        || !config.extra_body_rules.is_empty()
        || !config.extra_body_parameters.is_empty()
}

fn validate_generation(
    defaults: &GenerationDefaults,
    context_window: Option<u32>,
) -> AppResult<()> {
    if defaults
        .max_tokens
        .is_some_and(|value| value == 0 || value > 1_000_000)
    {
        return Err(field_error(
            "ai.invalid_max_tokens",
            "最大输出 Token 超出范围",
            "config.generation.maxTokens",
        ));
    }
    if let (Some(max_tokens), Some(context_window)) = (defaults.max_tokens, context_window)
        && (context_window == 0 || max_tokens > context_window)
    {
        return Err(field_error(
            "ai.invalid_context_window",
            "上下文窗口必须不小于最大输出 Token",
            "config.contextWindow",
        ));
    }
    if context_window.is_some_and(|value| value == 0 || value > 10_000_000) {
        return Err(field_error(
            "ai.invalid_context_window",
            "上下文窗口超出范围",
            "config.contextWindow",
        ));
    }
    if defaults
        .temperature
        .is_some_and(|value| !(0.0..=2.0).contains(&value))
    {
        return Err(field_error(
            "ai.invalid_temperature",
            "温度必须在 0 到 2 之间",
            "config.generation.temperature",
        ));
    }
    if defaults
        .top_p
        .is_some_and(|value| !(0.0..=1.0).contains(&value))
    {
        return Err(field_error(
            "ai.invalid_top_p",
            "top_p 必须在 0 到 1 之间",
            "config.generation.topP",
        ));
    }
    for (value, field) in [
        (
            defaults.frequency_penalty,
            "config.generation.frequencyPenalty",
        ),
        (
            defaults.presence_penalty,
            "config.generation.presencePenalty",
        ),
    ] {
        if value.is_some_and(|value| !(-2.0..=2.0).contains(&value)) {
            return Err(field_error(
                "ai.invalid_penalty",
                "惩罚参数必须在 -2 到 2 之间",
                field,
            ));
        }
    }
    Ok(())
}

fn validate_thinking(config: &mut AiModelConfig) -> AppResult<()> {
    config.supported_reasoning_efforts.sort_unstable();
    config.supported_reasoning_efforts.dedup();
    config.built_in_tools.sort_unstable();
    config.built_in_tools.dedup();
    if config.thinking.budget_tokens.is_some() && config.thinking.enabled != Some(true) {
        return Err(field_error(
            "ai.invalid_thinking_budget",
            "思考预算仅能在思考模式启用时设置",
            "config.thinking.budgetTokens",
        ));
    }
    if config
        .thinking
        .budget_tokens
        .is_some_and(|value| value == 0 || value > 1_000_000)
    {
        return Err(field_error(
            "ai.invalid_thinking_budget",
            "思考预算超出范围",
            "config.thinking.budgetTokens",
        ));
    }
    if let Some(effort) = config.thinking.effort
        && !config.supported_reasoning_efforts.contains(&effort)
    {
        return Err(field_error(
            "ai.invalid_reasoning_effort",
            "默认推理强度不在支持列表中",
            "config.thinking.effort",
        ));
    }
    Ok(())
}

fn normalize_extra_body_parameters(parameters: &mut [ExtraBodyParameter]) {
    for parameter in parameters {
        parameter.key = parameter.key.trim().to_string();
        parameter.description = parameter.description.trim().to_string();
        parameter.options = parameter
            .options
            .iter()
            .map(|option| option.trim().to_string())
            .collect();
    }
}

pub fn validate_extra_body(
    static_body: &Value,
    rules: &[ExtraBodyRule],
    parameters: &[ExtraBodyParameter],
) -> AppResult<()> {
    let Value::Object(_) = static_body else {
        return Err(field_error(
            "ai.invalid_extra_body",
            "extra_body 必须是 JSON 对象",
            "config.staticExtraBody",
        ));
    };
    let encoded = serde_json::to_vec(static_body).map_err(|_| {
        field_error(
            "ai.invalid_extra_body",
            "extra_body 无法序列化",
            "config.staticExtraBody",
        )
    })?;
    if encoded.len() > MAX_EXTRA_BODY_BYTES || json_depth(static_body) > MAX_JSON_DEPTH {
        return Err(field_error(
            "ai.extra_body_too_large",
            "extra_body 超过大小或嵌套限制",
            "config.staticExtraBody",
        ));
    }
    let mut paths = Vec::<Vec<String>>::new();
    collect_leaf_paths(static_body, &mut Vec::new(), &mut paths);
    for path in &paths {
        validate_target_path(path)?;
    }
    let mut rule_ids = BTreeSet::new();
    for rule in rules {
        if rule.id.trim().is_empty() || !rule_ids.insert(rule.id.clone()) {
            return Err(field_error(
                "ai.invalid_rule",
                "参数适配规则 ID 为空或重复",
                "config.extraBodyRules",
            ));
        }
        validate_target_path(&rule.target_path)?;
        match &rule.transform {
            ExtraBodyTransform::BooleanMap { .. } if !rule.source.is_boolean() => {
                return Err(field_error(
                    "ai.invalid_rule",
                    "布尔映射只能使用布尔语义参数",
                    "config.extraBodyRules",
                ));
            }
            ExtraBodyTransform::EnumMap { values }
                if !rule.source.is_enum() || values.is_empty() =>
            {
                return Err(field_error(
                    "ai.invalid_rule",
                    "枚举映射配置无效",
                    "config.extraBodyRules",
                ));
            }
            _ => {}
        }
        for value in transform_values(&rule.transform) {
            if json_depth(value).saturating_add(rule.target_path.len()) > MAX_JSON_DEPTH {
                return Err(field_error(
                    "ai.extra_body_too_deep",
                    "参数适配结果超过 JSON 嵌套限制",
                    "config.extraBodyRules",
                ));
            }
        }
        if paths
            .iter()
            .any(|path| paths_overlap(path, &rule.target_path))
        {
            return Err(field_error(
                "ai.extra_body_conflict",
                "静态 extra_body 与适配规则路径冲突",
                "config.extraBodyRules",
            ));
        }
        paths.push(rule.target_path.clone());
    }
    let mut parameter_keys = BTreeSet::new();
    for parameter in parameters {
        validate_extra_body_parameter(parameter)?;
        if !parameter_keys.insert(parameter.key.as_str()) {
            return Err(field_error(
                "ai.extra_body_conflict",
                "extra_body 参数键不能重复",
                "config.extraBodyParameters",
            ));
        }
        let path = vec![parameter.key.clone()];
        if paths.iter().any(|existing| paths_overlap(existing, &path)) {
            return Err(field_error(
                "ai.extra_body_conflict",
                "extra_body 参数与现有配置路径冲突",
                "config.extraBodyParameters",
            ));
        }
        paths.push(path);
    }
    for (index, left) in paths.iter().enumerate() {
        for right in paths.iter().skip(index + 1) {
            if paths_overlap(left, right) {
                return Err(field_error(
                    "ai.extra_body_conflict",
                    "extra_body 存在重复或父子路径冲突",
                    "config.extraBodyRules",
                ));
            }
        }
    }
    Ok(())
}

fn validate_extra_body_parameter(parameter: &ExtraBodyParameter) -> AppResult<()> {
    let key = parameter.key.as_str();
    if key.is_empty()
        || key.len() > 80
        || key.chars().any(char::is_control)
        || is_reserved_standard_key(key)
    {
        let (code, message) = if is_reserved_standard_key(key) {
            (
                "ai.standard_field_conflict",
                "extra_body 不得覆盖标准请求字段",
            )
        } else {
            ("ai.invalid_extra_body_parameter", "extra_body 参数键无效")
        };
        return Err(field_error(code, message, "config.extraBodyParameters"));
    }
    if parameter.description.chars().count() > 240
        || parameter.description.chars().any(char::is_control)
    {
        return Err(field_error(
            "ai.invalid_extra_body_parameter",
            "extra_body 参数描述无效",
            "config.extraBodyParameters",
        ));
    }
    if parameter.options.len() > MAX_EXTRA_BODY_OPTIONS {
        return Err(field_error(
            "ai.too_many_extra_body_options",
            "extra_body 参数选项数量超过上限",
            "config.extraBodyParameters",
        ));
    }
    let mut options = BTreeSet::new();
    for option in &parameter.options {
        if option.is_empty()
            || option.chars().count() > 120
            || option.chars().any(char::is_control)
            || !options.insert(option.as_str())
        {
            return Err(field_error(
                "ai.invalid_extra_body_options",
                "extra_body 参数选项为空、重复或格式无效",
                "config.extraBodyParameters",
            ));
        }
    }
    let valid_default = match parameter.value_type {
        ExtraBodyValueType::Text => {
            parameter.options.is_empty() && parameter.default_value.is_string()
        }
        ExtraBodyValueType::Number => {
            parameter.options.is_empty() && parameter.default_value.is_number()
        }
        ExtraBodyValueType::Boolean => {
            parameter.options.is_empty() && parameter.default_value.is_boolean()
        }
        ExtraBodyValueType::Json => {
            parameter.options.is_empty()
                && json_depth(&parameter.default_value).saturating_add(1) <= MAX_JSON_DEPTH
        }
        ExtraBodyValueType::SingleSelect => parameter
            .default_value
            .as_str()
            .is_some_and(|value| !parameter.options.is_empty() && options.contains(value)),
        ExtraBodyValueType::MultiSelect => {
            let mut selected = BTreeSet::new();
            parameter.default_value.as_array().is_some_and(|values| {
                !parameter.options.is_empty()
                    && values.iter().all(|value| {
                        value
                            .as_str()
                            .is_some_and(|value| options.contains(value) && selected.insert(value))
                    })
            })
        }
    };
    if !valid_default {
        return Err(field_error(
            "ai.invalid_extra_body_default",
            "extra_body 参数默认值与类型或选项不匹配",
            "config.extraBodyParameters",
        ));
    }
    Ok(())
}

fn transform_values(transform: &ExtraBodyTransform) -> Vec<&Value> {
    match transform {
        ExtraBodyTransform::Passthrough => Vec::new(),
        ExtraBodyTransform::BooleanMap {
            true_value,
            false_value,
        } => std::iter::once(true_value)
            .chain(false_value.iter())
            .collect(),
        ExtraBodyTransform::EnumMap { values } => values.values().collect(),
        ExtraBodyTransform::Constant { value } => vec![value],
    }
}

fn validate_target_path(path: &[String]) -> AppResult<()> {
    if path.is_empty()
        || path.len() > MAX_JSON_DEPTH
        || path.iter().any(|segment| {
            segment.trim().is_empty() || segment.len() > 80 || segment.chars().any(char::is_control)
        })
    {
        return Err(field_error(
            "ai.invalid_rule_path",
            "参数适配目标路径无效",
            "config.extraBodyRules",
        ));
    }
    if is_reserved_standard_key(&path[0]) {
        return Err(field_error(
            "ai.standard_field_conflict",
            "extra_body 不得覆盖标准请求字段",
            "config.extraBodyRules",
        ));
    }
    Ok(())
}

fn is_reserved_standard_key(value: &str) -> bool {
    matches!(
        value,
        "model"
            | "messages"
            | "input"
            | "instructions"
            | "tools"
            | "tool_choice"
            | "stream"
            | "max_tokens"
            | "max_completion_tokens"
            | "max_output_tokens"
            | "temperature"
            | "top_p"
            | "frequency_penalty"
            | "presence_penalty"
            | "seed"
            | "response_format"
            | "text"
    )
}

fn collect_leaf_paths(value: &Value, current: &mut Vec<String>, output: &mut Vec<Vec<String>>) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, child) in map {
                current.push(key.clone());
                collect_leaf_paths(child, current, output);
                current.pop();
            }
        }
        _ if !current.is_empty() => output.push(current.clone()),
        _ => {}
    }
}

fn paths_overlap(left: &[String], right: &[String]) -> bool {
    let length = left.len().min(right.len());
    left[..length] == right[..length]
}

fn json_depth(value: &Value) -> usize {
    match value {
        Value::Array(values) => 1 + values.iter().map(json_depth).max().unwrap_or(0),
        Value::Object(values) => 1 + values.values().map(json_depth).max().unwrap_or(0),
        _ => 1,
    }
}

pub fn resolve_semantic_options(
    defaults: &ThinkingDefaults,
    requested: &SemanticAiOptions,
    use_defaults: bool,
) -> SemanticAiOptions {
    SemanticAiOptions {
        thinking_enabled: requested
            .thinking_enabled
            .or(use_defaults.then_some(defaults.enabled).flatten()),
        thinking_budget_tokens: requested
            .thinking_budget_tokens
            .or(use_defaults.then_some(defaults.budget_tokens).flatten()),
        reasoning_effort: requested
            .reasoning_effort
            .or(use_defaults.then_some(defaults.effort).flatten()),
        built_in_tools: requested.built_in_tools.clone(),
    }
}

pub fn render_extra_body(
    config: &AiModelConfig,
    semantic: &SemanticAiOptions,
) -> AppResult<Map<String, Value>> {
    validate_extra_body(
        &config.static_extra_body,
        &config.extra_body_rules,
        &config.extra_body_parameters,
    )?;
    let Value::Object(mut output) = config.static_extra_body.clone() else {
        return Err(AppErrorDto::new(
            "ai.invalid_extra_body",
            "extra_body 配置无效",
        ));
    };
    for rule in &config.extra_body_rules {
        let Some(source) = semantic_value(rule.source, semantic) else {
            continue;
        };
        let rendered = match &rule.transform {
            ExtraBodyTransform::Passthrough => Some(source),
            ExtraBodyTransform::BooleanMap {
                true_value,
                false_value,
            } => match source.as_bool() {
                Some(true) => Some(true_value.clone()),
                Some(false) => false_value.clone(),
                None => return Err(AppErrorDto::new("ai.invalid_rule", "布尔参数适配失败")),
            },
            ExtraBodyTransform::EnumMap { values } => {
                source.as_str().and_then(|value| values.get(value)).cloned()
            }
            ExtraBodyTransform::Constant { value } => Some(value.clone()),
        };
        if let Some(value) = rendered {
            set_json_path(&mut output, &rule.target_path, value)?;
        }
    }
    for parameter in &config.extra_body_parameters {
        output.insert(parameter.key.clone(), parameter.default_value.clone());
    }
    Ok(output)
}

fn semantic_value(source: SemanticParameter, options: &SemanticAiOptions) -> Option<Value> {
    match source {
        SemanticParameter::ThinkingEnabled => options.thinking_enabled.map(Value::Bool),
        SemanticParameter::ThinkingBudgetTokens => {
            options.thinking_budget_tokens.map(|value| json!(value))
        }
        SemanticParameter::ReasoningEffort => {
            options.reasoning_effort.map(|value| json!(value.as_key()))
        }
        SemanticParameter::WebSearchEnabled => Some(Value::Bool(
            options.built_in_tools.contains(&BuiltInToolKind::WebSearch),
        )),
        SemanticParameter::WebExtractorEnabled => Some(Value::Bool(
            options
                .built_in_tools
                .contains(&BuiltInToolKind::WebExtractor),
        )),
        SemanticParameter::CodeInterpreterEnabled => Some(Value::Bool(
            options
                .built_in_tools
                .contains(&BuiltInToolKind::CodeInterpreter),
        )),
    }
}

fn set_json_path(root: &mut Map<String, Value>, path: &[String], value: Value) -> AppResult<()> {
    let Some((last, parents)) = path.split_last() else {
        return Err(AppErrorDto::new(
            "ai.invalid_rule_path",
            "参数适配目标路径无效",
        ));
    };
    let mut current = root;
    for segment in parents {
        let entry = current
            .entry(segment.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(next) = entry else {
            return Err(AppErrorDto::new(
                "ai.extra_body_conflict",
                "参数适配路径发生冲突",
            ));
        };
        current = next;
    }
    current.insert(last.clone(), value);
    Ok(())
}

pub fn build_text_request_body(
    format: AiApiFormat,
    model_id: &str,
    prompt: &str,
    config: &AiModelConfig,
    options: &TextInvocationOptions,
) -> AppResult<Value> {
    let generation = if options.use_model_generation_defaults {
        merge_generation(&config.generation, &options.generation)
    } else {
        options.generation.clone()
    };
    let semantic = resolve_semantic_options(
        &config.thinking,
        &options.semantic,
        options.use_model_semantic_defaults,
    );
    let mut body = match format {
        AiApiFormat::ChatCompletions => json!({
            "model": model_id,
            "messages": [{"role": "user", "content": prompt}],
            "stream": false
        }),
        AiApiFormat::Responses => json!({
            "model": model_id,
            "input": prompt,
            "stream": false
        }),
    };
    let object = body
        .as_object_mut()
        .ok_or_else(|| AppErrorDto::new("ai.request_build_failed", "无法构造模型请求"))?;
    insert_generation_fields(object, format, &generation);

    let mut tools = options.standard_tools.clone();
    if format == AiApiFormat::Responses {
        for tool in &semantic.built_in_tools {
            if !config.built_in_tools.contains(tool) {
                return Err(AppErrorDto::new(
                    "ai.unsupported_tool",
                    "模型不支持所选内置工具",
                ));
            }
            tools.push(match tool {
                BuiltInToolKind::WebSearch => json!({"type": "web_search"}),
                BuiltInToolKind::WebExtractor => json!({"type": "web_extractor"}),
                BuiltInToolKind::CodeInterpreter => json!({"type": "code_interpreter"}),
            });
        }
    }
    if !tools.is_empty() {
        object.insert("tools".into(), Value::Array(tools));
    }

    for (key, value) in render_extra_body(config, &semantic)? {
        if object.contains_key(&key) || is_reserved_standard_key(&key) {
            return Err(AppErrorDto::new(
                "ai.standard_field_conflict",
                "extra_body 不得覆盖标准请求字段",
            ));
        }
        object.insert(key, value);
    }
    Ok(body)
}

fn merge_generation(
    defaults: &GenerationDefaults,
    requested: &GenerationDefaults,
) -> GenerationDefaults {
    GenerationDefaults {
        max_tokens: requested.max_tokens.or(defaults.max_tokens),
        temperature: requested.temperature.or(defaults.temperature),
        top_p: requested.top_p.or(defaults.top_p),
        frequency_penalty: requested.frequency_penalty.or(defaults.frequency_penalty),
        presence_penalty: requested.presence_penalty.or(defaults.presence_penalty),
    }
}

fn insert_generation_fields(
    object: &mut Map<String, Value>,
    format: AiApiFormat,
    generation: &GenerationDefaults,
) {
    if let Some(value) = generation.max_tokens {
        let key = match format {
            AiApiFormat::ChatCompletions => "max_tokens",
            AiApiFormat::Responses => "max_output_tokens",
        };
        object.insert(key.into(), json!(value));
    }
    for (key, value) in [
        ("temperature", generation.temperature),
        ("top_p", generation.top_p),
        ("frequency_penalty", generation.frequency_penalty),
        ("presence_penalty", generation.presence_penalty),
    ] {
        if let Some(value) = value {
            object.insert(key.into(), json!(value));
        }
    }
}

fn field_error(code: &'static str, message: &'static str, field: &'static str) -> AppErrorDto {
    AppErrorDto::new(code, message).with_field(field)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    fn rule(
        source: SemanticParameter,
        target: &[&str],
        transform: ExtraBodyTransform,
    ) -> ExtraBodyRule {
        ExtraBodyRule {
            id: uuid::Uuid::new_v4().to_string(),
            source,
            target_path: target.iter().map(|item| (*item).to_string()).collect(),
            transform,
        }
    }

    fn parameter(
        key: &str,
        value_type: ExtraBodyValueType,
        options: &[&str],
        default_value: Value,
    ) -> ExtraBodyParameter {
        ExtraBodyParameter {
            key: key.to_string(),
            description: format!("{key} 参数"),
            value_type,
            options: options.iter().map(|value| (*value).to_string()).collect(),
            default_value,
        }
    }

    #[test]
    fn optional_boolean_is_omitted_when_unset_and_preserves_false() {
        let mut config = AiModelConfig::default();
        config.extra_body_rules.push(rule(
            SemanticParameter::ThinkingEnabled,
            &["enable_thinking"],
            ExtraBodyTransform::Passthrough,
        ));
        assert_eq!(
            render_extra_body(&config, &SemanticAiOptions::default()).unwrap(),
            json!({}).as_object().unwrap().clone()
        );
        let options = SemanticAiOptions {
            thinking_enabled: Some(false),
            ..Default::default()
        };
        assert_eq!(
            render_extra_body(&config, &options).unwrap(),
            json!({"enable_thinking": false})
                .as_object()
                .unwrap()
                .clone()
        );
    }

    #[test]
    fn nested_thinking_and_budget_are_rendered() {
        let config = AiModelConfig {
            extra_body_rules: vec![
                rule(
                    SemanticParameter::ThinkingEnabled,
                    &["thinking", "type"],
                    ExtraBodyTransform::BooleanMap {
                        true_value: json!("enabled"),
                        false_value: Some(json!("disabled")),
                    },
                ),
                rule(
                    SemanticParameter::ThinkingBudgetTokens,
                    &["thinking", "budget_tokens"],
                    ExtraBodyTransform::Passthrough,
                ),
            ],
            ..Default::default()
        };
        let options = SemanticAiOptions {
            thinking_enabled: Some(true),
            thinking_budget_tokens: Some(4096),
            ..Default::default()
        };
        assert_eq!(
            render_extra_body(&config, &options).unwrap(),
            json!({"thinking":{"type":"enabled","budget_tokens":4096}})
                .as_object()
                .unwrap()
                .clone()
        );
    }

    #[test]
    fn reasoning_effort_uses_configured_enum_mapping() {
        let mut values = BTreeMap::new();
        values.insert("low".into(), json!("low"));
        values.insert("high".into(), json!("high"));
        values.insert("max".into(), json!("max"));
        let mut config = AiModelConfig::default();
        config.extra_body_rules.push(rule(
            SemanticParameter::ReasoningEffort,
            &["reasoning_effort"],
            ExtraBodyTransform::EnumMap { values },
        ));
        let options = SemanticAiOptions {
            reasoning_effort: Some(ReasoningEffort::Max),
            ..Default::default()
        };
        assert_eq!(
            render_extra_body(&config, &options).unwrap(),
            json!({"reasoning_effort":"max"})
                .as_object()
                .unwrap()
                .clone()
        );
    }

    #[test]
    fn chat_search_is_extra_body_but_responses_tools_stay_standard() {
        let mut config = AiModelConfig {
            built_in_tools: vec![
                BuiltInToolKind::WebSearch,
                BuiltInToolKind::WebExtractor,
                BuiltInToolKind::CodeInterpreter,
            ],
            ..Default::default()
        };
        config.extra_body_rules.push(rule(
            SemanticParameter::WebSearchEnabled,
            &["enable_search"],
            ExtraBodyTransform::BooleanMap {
                true_value: json!(true),
                false_value: None,
            },
        ));
        let options = TextInvocationOptions {
            semantic: SemanticAiOptions {
                built_in_tools: vec![BuiltInToolKind::WebSearch],
                ..Default::default()
            },
            ..Default::default()
        };
        let chat = build_text_request_body(
            AiApiFormat::ChatCompletions,
            "qwen-plus",
            "杭州天气",
            &config,
            &options,
        )
        .unwrap();
        assert_eq!(chat["enable_search"], true);
        assert!(chat.get("tools").is_none());
        let responses = build_text_request_body(
            AiApiFormat::Responses,
            "qwen3.8-max",
            "杭州天气",
            &config,
            &options,
        )
        .unwrap();
        assert_eq!(responses["tools"], json!([{"type":"web_search"}]));
    }

    #[test]
    fn raw_extra_body_parameter_defaults_preserve_configured_types() {
        let config = AiModelConfig {
            extra_body_parameters: vec![
                parameter("prompt_mode", ExtraBodyValueType::Text, &[], json!("fast")),
                parameter("top_k", ExtraBodyValueType::Number, &[], json!(40)),
                parameter(
                    "enable_thinking",
                    ExtraBodyValueType::Boolean,
                    &[],
                    json!(false),
                ),
                parameter(
                    "thinking",
                    ExtraBodyValueType::Json,
                    &[],
                    json!({"type":"enabled","budget_tokens":4096}),
                ),
                parameter(
                    "reasoning_effort",
                    ExtraBodyValueType::SingleSelect,
                    &["low", "high", "max"],
                    json!("max"),
                ),
                parameter(
                    "search_sources",
                    ExtraBodyValueType::MultiSelect,
                    &["web", "news", "academic"],
                    json!(["web", "news"]),
                ),
            ],
            ..Default::default()
        };

        assert_eq!(
            render_extra_body(&config, &SemanticAiOptions::default()).unwrap(),
            json!({
                "prompt_mode": "fast",
                "top_k": 40,
                "enable_thinking": false,
                "thinking": {"type":"enabled","budget_tokens":4096},
                "reasoning_effort": "max",
                "search_sources": ["web", "news"]
            })
            .as_object()
            .unwrap()
            .clone()
        );
    }

    #[test]
    fn raw_extra_body_parameters_reject_type_option_and_key_conflicts() {
        let mut config = AiModelConfig {
            extra_body_parameters: vec![parameter(
                "model",
                ExtraBodyValueType::Text,
                &[],
                json!("shadow"),
            )],
            ..Default::default()
        };
        assert!(validate_model_input("text", "Text", AiModelCategory::Text, &mut config).is_err());

        config.extra_body_parameters = vec![parameter(
            "reasoning_effort",
            ExtraBodyValueType::SingleSelect,
            &["low", "high"],
            json!("max"),
        )];
        assert!(validate_model_input("text", "Text", AiModelCategory::Text, &mut config).is_err());

        config.extra_body_parameters = vec![
            parameter("top_k", ExtraBodyValueType::Number, &[], json!(40)),
            parameter("top_k", ExtraBodyValueType::Number, &[], json!(80)),
        ];
        assert!(validate_model_input("text", "Text", AiModelCategory::Text, &mut config).is_err());
    }

    #[test]
    fn standard_fields_and_overlapping_paths_are_rejected() {
        let mut config = AiModelConfig::default();
        config.extra_body_rules.push(rule(
            SemanticParameter::ThinkingEnabled,
            &["model"],
            ExtraBodyTransform::Passthrough,
        ));
        assert!(
            validate_extra_body(
                &config.static_extra_body,
                &config.extra_body_rules,
                &config.extra_body_parameters,
            )
            .is_err()
        );

        config.extra_body_rules = vec![
            rule(
                SemanticParameter::ThinkingEnabled,
                &["thinking"],
                ExtraBodyTransform::Passthrough,
            ),
            rule(
                SemanticParameter::ThinkingBudgetTokens,
                &["thinking", "budget_tokens"],
                ExtraBodyTransform::Passthrough,
            ),
        ];
        assert!(
            validate_extra_body(
                &config.static_extra_body,
                &config.extra_body_rules,
                &config.extra_body_parameters,
            )
            .is_err()
        );
    }

    #[test]
    fn category_and_json_limits_reject_invalid_advanced_configuration() {
        let mut image_config = AiModelConfig {
            context_window: Some(8_192),
            ..Default::default()
        };
        assert!(
            validate_model_input(
                "image-model",
                "Image",
                AiModelCategory::Image,
                &mut image_config,
            )
            .is_err()
        );

        let mut deep_config = AiModelConfig::default();
        deep_config.extra_body_rules.push(rule(
            SemanticParameter::ThinkingEnabled,
            &["a", "b", "c", "d", "e", "f", "g", "h"],
            ExtraBodyTransform::Constant { value: json!(true) },
        ));
        assert!(
            validate_model_input(
                "text-model",
                "Text",
                AiModelCategory::Text,
                &mut deep_config,
            )
            .is_err()
        );
    }
}
