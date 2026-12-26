use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use specta::Type;
use zeroize::Zeroize;

use crate::error::{AppErrorDto, AppResult};

pub const AI_CONFIG_SCHEMA_VERSION: u32 = 1;
pub const MAX_AI_PROVIDERS: i64 = 128;
pub const MAX_AI_MODELS: i64 = 1_000;
pub const MAX_ADAPTER_RULES: usize = 32;
pub const MAX_EXTRA_BODY_PARAMETERS: usize = 32;
pub const MAX_EXTRA_BODY_COLLECTION_ITEMS: usize = 64;
pub const MAX_EXTRA_BODY_SELECTIONS: usize = 128;
pub const MAX_EMBEDDING_DIMENSIONS: usize = 64;
pub const MAX_EXTRA_BODY_BYTES: usize = 32 * 1024;
const MAX_JSON_DEPTH: usize = 8;
const MAX_EXTRA_BODY_VALUE_DEPTH: usize = 4;
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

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
    AnthropicMessages,
    Gemini,
}

impl AiApiFormat {
    pub fn as_storage_key(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chatCompletions",
            Self::Responses => "responses",
            Self::Gemini => "gemini",
            Self::AnthropicMessages => "anthropicMessages",
        }
    }

    pub fn from_storage_key(value: &str) -> Option<Self> {
        match value {
            "chatCompletions" => Some(Self::ChatCompletions),
            "responses" => Some(Self::Responses),
            "gemini" => Some(Self::Gemini),
            "anthropicMessages" => Some(Self::AnthropicMessages),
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
    String,
    Integer,
    Number,
    Boolean,
    Object,
    Array,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExtraBodyArraySelectionMode {
    #[default]
    Fixed,
    Single,
    Multiple,
}

fn is_fixed_array_selection_mode(value: &ExtraBodyArraySelectionMode) -> bool {
    *value == ExtraBodyArraySelectionMode::Fixed
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExtraBodySingleSelectionOutput {
    #[default]
    Value,
    Array,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtraBodySelection {
    pub control_id: String,
    pub selected_item_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtraBodyValue {
    pub value_type: ExtraBodyValueType,
    #[serde(default)]
    pub string_value: Option<String>,
    #[serde(default)]
    pub integer_value: Option<i64>,
    #[serde(default)]
    pub number_value: Option<f64>,
    #[serde(default)]
    pub boolean_value: Option<bool>,
    #[serde(default)]
    pub object_items: Vec<ExtraBodyObjectItem>,
    #[serde(default)]
    pub array_item_type: Option<ExtraBodyValueType>,
    #[serde(default)]
    pub array_items: Vec<ExtraBodyValue>,
    #[serde(default, skip_serializing_if = "is_fixed_array_selection_mode")]
    pub array_selection_mode: ExtraBodyArraySelectionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_selection_output: Option<ExtraBodySingleSelectionOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub array_control_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_description: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub item_default_selected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExtraBodyObjectItem {
    pub key: String,
    pub value: ExtraBodyValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExtraBodyParameter {
    pub key: String,
    pub description: String,
    pub value: ExtraBodyValue,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurrentExtraBodyParameter {
    key: String,
    #[serde(default)]
    description: String,
    value: ExtraBodyValue,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum LegacyExtraBodyValueType {
    Text,
    Number,
    Boolean,
    Json,
    SingleSelect,
    MultiSelect,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LegacyExtraBodyParameter {
    key: String,
    #[serde(default)]
    description: String,
    value_type: LegacyExtraBodyValueType,
    #[serde(default)]
    options: Vec<String>,
    default_value: Value,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ExtraBodyParameterWire {
    Current(CurrentExtraBodyParameter),
    Legacy(LegacyExtraBodyParameter),
}

impl<'de> Deserialize<'de> for ExtraBodyParameter {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ExtraBodyParameterWire::deserialize(deserializer)?;
        Ok(match wire {
            ExtraBodyParameterWire::Current(parameter) => Self {
                key: parameter.key,
                description: parameter.description,
                value: parameter.value,
            },
            ExtraBodyParameterWire::Legacy(parameter) => Self {
                key: parameter.key,
                description: parameter.description,
                value: legacy_extra_body_value(
                    parameter.value_type,
                    parameter.options,
                    parameter.default_value,
                ),
            },
        })
    }
}

fn empty_extra_body_value(value_type: ExtraBodyValueType) -> ExtraBodyValue {
    ExtraBodyValue {
        value_type,
        string_value: None,
        integer_value: None,
        number_value: None,
        boolean_value: None,
        object_items: Vec::new(),
        array_item_type: None,
        array_items: Vec::new(),
        array_selection_mode: ExtraBodyArraySelectionMode::Fixed,
        single_selection_output: None,
        array_control_id: None,
        item_id: None,
        item_label: None,
        item_description: None,
        item_default_selected: false,
    }
}

fn legacy_extra_body_value(
    value_type: LegacyExtraBodyValueType,
    _options: Vec<String>,
    default_value: Value,
) -> ExtraBodyValue {
    match value_type {
        LegacyExtraBodyValueType::Text | LegacyExtraBodyValueType::SingleSelect => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::String);
            value.string_value = default_value.as_str().map(ToOwned::to_owned);
            value
        }
        LegacyExtraBodyValueType::Number => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Number);
            value.number_value = default_value.as_f64();
            value
        }
        LegacyExtraBodyValueType::Boolean => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Boolean);
            value.boolean_value = default_value.as_bool();
            value
        }
        LegacyExtraBodyValueType::Json => infer_extra_body_value(default_value),
        LegacyExtraBodyValueType::MultiSelect => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Array);
            value.array_item_type = Some(ExtraBodyValueType::String);
            value.array_items = default_value
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| {
                    let mut item_value = empty_extra_body_value(ExtraBodyValueType::String);
                    item_value.string_value = item.as_str().map(ToOwned::to_owned);
                    item_value
                })
                .collect();
            value
        }
    }
}

fn infer_extra_body_value(value: Value) -> ExtraBodyValue {
    match value {
        Value::String(string) => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::String);
            value.string_value = Some(string);
            value
        }
        Value::Number(number) if number.is_i64() || number.is_u64() => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Integer);
            value.integer_value = number
                .as_i64()
                .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok()));
            value
        }
        Value::Number(number) => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Number);
            value.number_value = number.as_f64();
            value
        }
        Value::Bool(boolean) => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Boolean);
            value.boolean_value = Some(boolean);
            value
        }
        Value::Object(object) => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Object);
            value.object_items = object
                .into_iter()
                .map(|(key, value)| ExtraBodyObjectItem {
                    key,
                    value: infer_extra_body_value(value),
                })
                .collect();
            value
        }
        Value::Array(items) => {
            let mut value = empty_extra_body_value(ExtraBodyValueType::Array);
            value.array_items = items.into_iter().map(infer_extra_body_value).collect();
            value.array_item_type = value.array_items.first().map(|item| item.value_type);
            if value.array_item_type.is_none() {
                value.array_item_type = Some(ExtraBodyValueType::String);
            }
            value
        }
        Value::Null => empty_extra_body_value(ExtraBodyValueType::String),
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ImageProtocol {
    OpenAi,
    Gemini,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiModelConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_protocol: Option<ImageProtocol>,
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

pub const DEFAULT_CHAT_CONTEXT_WINDOW: u32 = 1_000_000;

impl AiModelConfig {
    pub(crate) fn new_model_defaults() -> (AiModelCategory, Self) {
        let config = Self {
            capabilities: AiModelCapabilities {
                supports_vision: true,
                supports_structured_output: true,
                supports_function_calling: true,
            },
            context_window: Some(DEFAULT_CHAT_CONTEXT_WINDOW),
            ..Self::default()
        };
        (AiModelCategory::Multimodal, config)
    }

    pub fn effective_chat_context_window(&self) -> u32 {
        self.context_window.unwrap_or(DEFAULT_CHAT_CONTEXT_WINDOW)
    }
}

impl Default for AiModelConfig {
    fn default() -> Self {
        Self {
            schema_version: AI_CONFIG_SCHEMA_VERSION,
            image_protocol: None,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiIconSource {
    Url,
    Svg,
    Lobe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiIcon {
    pub source: AiIconSource,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderApiKey {
    pub id: String,
    pub provider_id: String,
    pub label: String,
    pub sort_order: u32,
    pub model_count: u32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProvider {
    pub id: String,
    pub name: String,
    pub icon: Option<AiIcon>,
    pub base_url: String,
    pub api_format: AiApiFormat,
    pub oauth_service: Option<OAuthService>,
    pub model_prefix: Option<String>,
    pub has_api_key: bool,
    #[serde(default)]
    pub api_keys: Vec<AiProviderApiKey>,
    pub model_count: u32,
    pub has_testable_model: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProbeAiProviderRequest {
    pub base_url: String,
    pub api_format: AiApiFormat,
    pub api_key: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateAiProviderApiKeyEntry {
    pub label: String,
    pub api_key: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateAiProviderRequest {
    #[serde(default)]
    pub model_ids: Vec<String>,
    pub name: String,
    pub icon: Option<AiIcon>,
    pub base_url: String,
    pub api_format: AiApiFormat,
    pub api_key: String,
    #[serde(default)]
    pub primary_api_key_label: Option<String>,
    #[serde(default)]
    pub extra_api_keys: Vec<CreateAiProviderApiKeyEntry>,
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
    pub icon: Option<AiIcon>,
    pub base_url: String,
    pub api_format: AiApiFormat,
    pub api_key_change: ApiKeyChange,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderIdRequest {
    pub provider_id: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FetchAiProviderModelsRequest {
    pub provider_id: String,
    #[serde(default)]
    pub api_key_id: Option<String>,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateAiProviderApiKeyRequest {
    pub provider_id: String,
    pub label: String,
    pub api_key: String,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAiProviderApiKeyRequest {
    pub id: String,
    pub provider_id: String,
    pub label: String,
    pub api_key_change: ApiKeyChange,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAiProviderApiKeyRequest {
    pub id: String,
    pub provider_id: String,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RevealedAiProviderApiKey {
    pub api_key: String,
}

impl Drop for RevealedAiProviderApiKey {
    fn drop(&mut self) {
        self.api_key.zeroize();
    }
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
    pub name: Option<String>,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FetchAiModelsResponse {
    pub models: Vec<RemoteAiModel>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiProviderTestEvidence {
    Text,
    Reasoning,
    Embedding,
    Rerank,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderTestResult {
    pub provider_id: String,
    pub model_id: String,
    pub api_format: AiApiFormat,
    pub evidence: AiProviderTestEvidence,
    pub latency_ms: u64,
    pub response_excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiModel {
    pub id: String,
    pub provider_id: String,
    pub provider_name: String,
    pub provider_icon: Option<AiIcon>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub api_key_label: Option<String>,
    pub model_id: String,
    pub display_name: String,
    pub icon: Option<AiIcon>,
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
    #[serde(default)]
    pub api_key_id: Option<String>,
    pub model_id: String,
    pub display_name: String,
    pub icon: Option<AiIcon>,
    pub category: AiModelCategory,
    pub is_default: bool,
    pub config: AiModelConfig,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAiModelRequest {
    pub id: String,
    pub provider_id: String,
    #[serde(default)]
    pub api_key_id: Option<String>,
    pub model_id: String,
    pub display_name: String,
    pub icon: Option<AiIcon>,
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
    // The Agent SDK must distinguish an unset Messages limit from a user limit.
    pub defer_protocol_defaults: bool,
}

pub const DEFAULT_CONTEXT_COMPRESSION_MAX_TOKENS: u32 = 8_000;
pub const MIN_CONTEXT_COMPRESSION_MAX_TOKENS: u32 = 256;
pub const MAX_CONTEXT_COMPRESSION_MAX_TOKENS: u32 = 32_768;

#[derive(Debug, Clone, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiGeneralSettings {
    pub context_compression_max_tokens: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateAiGeneralSettingsRequest {
    pub context_compression_max_tokens: u32,
}

pub fn validate_ai_general_settings(request: &UpdateAiGeneralSettingsRequest) -> AppResult<()> {
    if !(MIN_CONTEXT_COMPRESSION_MAX_TOKENS..=MAX_CONTEXT_COMPRESSION_MAX_TOKENS)
        .contains(&request.context_compression_max_tokens)
    {
        return Err(field_error(
            "ai.invalid_context_compression_max_tokens",
            "压缩摘要最大输出 Tokens 必须在 256 到 32768 之间",
            "contextCompressionMaxTokens",
        ));
    }
    Ok(())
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
    if let Some(api_key) = api_key {
        validate_api_key_value(api_key)?;
    }
    Ok((name.to_string(), normalize_base_url(base_url)?))
}

pub fn validate_api_key_value(api_key: &str) -> AppResult<()> {
    if api_key.trim().is_empty()
        || api_key.len() > 16 * 1024
        || api_key.contains(['\r', '\n'])
    {
        return Err(field_error(
            "ai.invalid_api_key",
            "API Key 格式无效",
            "apiKey",
        ));
    }
    Ok(())
}

pub fn normalize_api_key_label(label: &str) -> AppResult<String> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 80 || label.chars().any(char::is_control) {
        return Err(field_error(
            "ai.invalid_api_key_label",
            "API Key 名称格式无效",
            "label",
        ));
    }
    Ok(label.to_string())
}

pub fn normalize_icon(icon: Option<AiIcon>) -> AppResult<Option<AiIcon>> {
    let Some(mut icon) = icon else {
        return Ok(None);
    };
    icon.value = icon.value.trim().to_string();
    if icon.value.is_empty() {
        return Ok(None);
    }
    match icon.source {
        AiIconSource::Url => {
            if icon.value.len() > 2_048 {
                return Err(field_error("ai.invalid_icon", "图标地址过长", "icon"));
            }
            let url = reqwest::Url::parse(&icon.value)
                .map_err(|_| field_error("ai.invalid_icon", "图标地址格式无效", "icon"))?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err(field_error(
                    "ai.invalid_icon",
                    "网络图标仅支持 HTTPS",
                    "icon",
                ));
            }
        }
        AiIconSource::Svg => {
            let lower = icon.value.to_ascii_lowercase();
            if icon.value.len() > 32 * 1024
                || !lower.starts_with("<svg")
                || !lower.ends_with("</svg>")
                || [
                    "<script",
                    "javascript:",
                    "<foreignobject",
                    "onload=",
                    "onerror=",
                    "xlink:href=",
                ]
                .iter()
                .any(|needle| lower.contains(needle))
            {
                return Err(field_error(
                    "ai.invalid_icon",
                    "SVG 图标格式无效或包含不安全内容",
                    "icon",
                ));
            }
        }
        AiIconSource::Lobe => {
            if icon.value.len() > 80
                || !icon
                    .value
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
            {
                return Err(field_error(
                    "ai.invalid_icon",
                    "LobeHub 图标名称无效",
                    "icon",
                ));
            }
        }
    }
    Ok(Some(icon))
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
    if category != AiModelCategory::Image && config.image_protocol.is_some() {
        return Err(field_error(
            "ai.invalid_config_for_category",
            "只有图像模型可以设置生图协议",
            "config.imageProtocol",
        ));
    }
    if !category.supports_text_test() && has_text_generation_config(config, category) {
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

fn has_text_generation_config(config: &AiModelConfig, category: AiModelCategory) -> bool {
    config.capabilities != AiModelCapabilities::default()
        || config.context_window.is_some()
        || config.generation != GenerationDefaults::default()
        || config.thinking != ThinkingDefaults::default()
        || !config.supported_reasoning_efforts.is_empty()
        || !config.built_in_tools.is_empty()
        || config.static_extra_body != json!({})
        || !config.extra_body_rules.is_empty()
        || (category != AiModelCategory::Image && !config.extra_body_parameters.is_empty())
}

pub(super) fn validate_generation(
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
        normalize_extra_body_value(&mut parameter.value);
    }
}

fn normalize_extra_body_value(value: &mut ExtraBodyValue) {
    value.array_control_id = normalized_optional_text(value.array_control_id.take());
    value.item_id = normalized_optional_text(value.item_id.take());
    value.item_label = normalized_optional_text(value.item_label.take());
    value.item_description = normalized_optional_text(value.item_description.take());
    for item in &mut value.object_items {
        item.key = item.key.trim().to_string();
        normalize_extra_body_value(&mut item.value);
    }
    for item in &mut value.array_items {
        normalize_extra_body_value(item);
    }
}

fn normalized_optional_text(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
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
    let mut control_ids = BTreeSet::new();
    for parameter in parameters {
        validate_extra_body_parameter(parameter, &mut control_ids)?;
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
    if control_ids.len() > MAX_EXTRA_BODY_SELECTIONS {
        return Err(field_error(
            "ai.too_many_extra_body_controls",
            "extra_body 可选择数组控件数量超过上限",
            "config.extraBodyParameters",
        ));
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

fn validate_extra_body_parameter(
    parameter: &ExtraBodyParameter,
    control_ids: &mut BTreeSet<String>,
) -> AppResult<()> {
    let key = parameter.key.as_str();
    if key.is_empty() || key.len() > 80 || key.chars().any(char::is_control) {
        return Err(field_error(
            "ai.invalid_extra_body_parameter",
            "extra_body 参数键无效",
            "config.extraBodyParameters",
        ));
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
    validate_extra_body_value(&parameter.value, 1, control_ids)
}

fn validate_extra_body_value(
    value: &ExtraBodyValue,
    depth: usize,
    control_ids: &mut BTreeSet<String>,
) -> AppResult<()> {
    if depth > MAX_EXTRA_BODY_VALUE_DEPTH {
        return Err(field_error(
            "ai.extra_body_too_deep",
            "extra_body 参数最多允许递归嵌套 4 层",
            "config.extraBodyParameters",
        ));
    }
    let scalar_count = usize::from(value.string_value.is_some())
        + usize::from(value.integer_value.is_some())
        + usize::from(value.number_value.is_some())
        + usize::from(value.boolean_value.is_some());
    if value.single_selection_output.is_some()
        && (value.value_type != ExtraBodyValueType::Array
            || value.array_selection_mode != ExtraBodyArraySelectionMode::Single)
    {
        return Err(field_error(
            "ai.invalid_extra_body_value",
            "只有单选 Array 可以设置单选输出格式",
            "config.extraBodyParameters",
        ));
    }
    if value
        .item_description
        .as_deref()
        .is_some_and(|description| {
            description.chars().count() > 240 || description.chars().any(char::is_control)
        })
    {
        return Err(field_error(
            "ai.invalid_extra_body_array_item",
            "extra_body 子项描述格式无效",
            "config.extraBodyParameters",
        ));
    }
    let valid = match value.value_type {
        ExtraBodyValueType::String => {
            value.string_value.is_some() && scalar_count == 1 && composite_fields_are_empty(value)
        }
        ExtraBodyValueType::Integer => {
            value
                .integer_value
                .is_some_and(|number| (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&number))
                && scalar_count == 1
                && composite_fields_are_empty(value)
        }
        ExtraBodyValueType::Number => {
            value.number_value.is_some_and(f64::is_finite)
                && scalar_count == 1
                && composite_fields_are_empty(value)
        }
        ExtraBodyValueType::Boolean => {
            value.boolean_value.is_some() && scalar_count == 1 && composite_fields_are_empty(value)
        }
        ExtraBodyValueType::Object => {
            scalar_count == 0
                && value.array_item_type.is_none()
                && value.array_items.is_empty()
                && value.object_items.len() <= MAX_EXTRA_BODY_COLLECTION_ITEMS
        }
        ExtraBodyValueType::Array => {
            scalar_count == 0
                && value.object_items.is_empty()
                && value
                    .array_item_type
                    .is_some_and(|item_type| item_type != ExtraBodyValueType::Array)
                && value.array_items.len() <= MAX_EXTRA_BODY_COLLECTION_ITEMS
        }
    };
    if !valid {
        return Err(field_error(
            "ai.invalid_extra_body_value",
            "extra_body 参数值与所选类型不匹配",
            "config.extraBodyParameters",
        ));
    }
    match value.value_type {
        ExtraBodyValueType::Object => {
            let mut keys = BTreeSet::new();
            for item in &value.object_items {
                if item.key.is_empty()
                    || item.key.len() > 80
                    || item.key.chars().any(char::is_control)
                    || !keys.insert(item.key.as_str())
                {
                    return Err(field_error(
                        "ai.invalid_extra_body_object_key",
                        "Object 子项键为空、重复或格式无效",
                        "config.extraBodyParameters",
                    ));
                }
                validate_extra_body_value(&item.value, depth + 1, control_ids)?;
            }
        }
        ExtraBodyValueType::Array => {
            let item_type = value.array_item_type.ok_or_else(|| {
                field_error(
                    "ai.invalid_extra_body_array_type",
                    "Array 必须选择元素类型",
                    "config.extraBodyParameters",
                )
            })?;
            let is_dynamic = value.array_selection_mode != ExtraBodyArraySelectionMode::Fixed;
            if is_dynamic {
                let control_id = value.array_control_id.as_deref().ok_or_else(|| {
                    field_error(
                        "ai.invalid_extra_body_control",
                        "可选择 Array 必须设置控件 ID",
                        "config.extraBodyParameters",
                    )
                })?;
                if !valid_extra_body_identifier(control_id)
                    || !control_ids.insert(control_id.into())
                {
                    return Err(field_error(
                        "ai.invalid_extra_body_control",
                        "Array 控件 ID 为空、重复或格式无效",
                        "config.extraBodyParameters",
                    ));
                }
            }
            let mut item_ids = BTreeSet::new();
            let mut default_count = 0_usize;
            for item in &value.array_items {
                if item.value_type != item_type {
                    return Err(field_error(
                        "ai.invalid_extra_body_array_item",
                        "Array 元素类型必须保持一致",
                        "config.extraBodyParameters",
                    ));
                }
                if is_dynamic {
                    let item_id = item.item_id.as_deref().ok_or_else(|| {
                        field_error(
                            "ai.invalid_extra_body_array_item",
                            "可选择 Array 的元素必须设置选项 ID",
                            "config.extraBodyParameters",
                        )
                    })?;
                    if !valid_extra_body_identifier(item_id) || !item_ids.insert(item_id) {
                        return Err(field_error(
                            "ai.invalid_extra_body_array_item",
                            "Array 选项 ID 为空、重复或格式无效",
                            "config.extraBodyParameters",
                        ));
                    }
                    if item.item_default_selected {
                        default_count = default_count.saturating_add(1);
                    }
                }
                validate_extra_body_value(item, depth + 1, control_ids)?;
            }
            if value.array_selection_mode == ExtraBodyArraySelectionMode::Single
                && default_count != 1
            {
                return Err(field_error(
                    "ai.invalid_extra_body_default",
                    "单选 Array 必须且只能设置一个默认选项",
                    "config.extraBodyParameters",
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

fn valid_extra_body_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 80 && !value.chars().any(char::is_control)
}

fn composite_fields_are_empty(value: &ExtraBodyValue) -> bool {
    value.object_items.is_empty() && value.array_item_type.is_none() && value.array_items.is_empty()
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
    Ok(())
}

pub fn apply_extra_body(
    body: &mut Value,
    config: &AiModelConfig,
    semantic: &SemanticAiOptions,
) -> AppResult<()> {
    apply_extra_body_with_selections(body, config, semantic, &[])
}

pub fn apply_extra_body_with_selections(
    body: &mut Value,
    config: &AiModelConfig,
    semantic: &SemanticAiOptions,
    selections: &[ExtraBodySelection],
) -> AppResult<()> {
    let object = body
        .as_object_mut()
        .ok_or_else(|| AppErrorDto::new("ai.request_build_failed", "无法构造模型请求"))?;
    let extra = render_extra_body_with_selections(config, semantic, selections)?;
    // A selected alias overrides the generation field as a group, before the
    // protocol adapter maps it. Conflicting aliases have no defined ordering.
    let limits = ["max_tokens", "max_output_tokens", "max_completion_tokens"];
    let mut selected = limits.iter().filter_map(|key| extra.get(*key));
    if let Some(first) = selected.next() {
        if selected.any(|value| value != first) {
            return Err(AppErrorDto::new(
                "ai.invalid_max_tokens",
                "extra_body 中的最大输出 Token 参数互相冲突，请仅保留一个上限",
            ));
        }
        for key in limits {
            object.remove(key);
        }
    }
    for (key, value) in extra {
        object.insert(key, value);
    }
    Ok(())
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
    render_extra_body_with_selections(config, semantic, &[])
}

pub fn render_extra_body_with_selections(
    config: &AiModelConfig,
    semantic: &SemanticAiOptions,
    selections: &[ExtraBodySelection],
) -> AppResult<Map<String, Value>> {
    validate_extra_body(
        &config.static_extra_body,
        &config.extra_body_rules,
        &config.extra_body_parameters,
    )?;
    if selections.len() > MAX_EXTRA_BODY_SELECTIONS {
        return Err(AppErrorDto::new(
            "ai.too_many_extra_body_selections",
            "extra_body 动态选择数量超过上限",
        ));
    }
    let mut requested = BTreeMap::new();
    for selection in selections {
        if !valid_extra_body_identifier(&selection.control_id)
            || selection.selected_item_ids.len() > MAX_EXTRA_BODY_COLLECTION_ITEMS
            || requested
                .insert(selection.control_id.as_str(), selection)
                .is_some()
        {
            return Err(invalid_extra_body_selection_error());
        }
        let mut item_ids = BTreeSet::new();
        if selection
            .selected_item_ids
            .iter()
            .any(|item_id| !valid_extra_body_identifier(item_id) || !item_ids.insert(item_id))
        {
            return Err(invalid_extra_body_selection_error());
        }
    }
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
    let mut visited_controls = BTreeSet::new();
    for parameter in &config.extra_body_parameters {
        output.insert(
            parameter.key.clone(),
            render_extra_body_value_with_selections(
                &parameter.value,
                &requested,
                &mut visited_controls,
                parameter.key == "tools",
            )?,
        );
    }
    if requested
        .keys()
        .any(|control_id| !visited_controls.contains(*control_id))
    {
        return Err(invalid_extra_body_selection_error());
    }
    Ok(output)
}

#[cfg(test)]
fn render_extra_body_value(value: &ExtraBodyValue) -> AppResult<Value> {
    render_extra_body_value_with_selections(value, &BTreeMap::new(), &mut BTreeSet::new(), false)
}

fn render_extra_body_value_with_selections(
    value: &ExtraBodyValue,
    requested: &BTreeMap<&str, &ExtraBodySelection>,
    visited_controls: &mut BTreeSet<String>,
    legacy_single_array_output: bool,
) -> AppResult<Value> {
    match value.value_type {
        ExtraBodyValueType::String => value
            .string_value
            .clone()
            .map(Value::String)
            .ok_or_else(invalid_extra_body_value_error),
        ExtraBodyValueType::Integer => value
            .integer_value
            .map(|number| json!(number))
            .ok_or_else(invalid_extra_body_value_error),
        ExtraBodyValueType::Number => value
            .number_value
            .map(|number| json!(number))
            .ok_or_else(invalid_extra_body_value_error),
        ExtraBodyValueType::Boolean => value
            .boolean_value
            .map(Value::Bool)
            .ok_or_else(invalid_extra_body_value_error),
        ExtraBodyValueType::Object => {
            let mut object = Map::new();
            for item in &value.object_items {
                object.insert(
                    item.key.clone(),
                    render_extra_body_value_with_selections(
                        &item.value,
                        requested,
                        visited_controls,
                        false,
                    )?,
                );
            }
            Ok(Value::Object(object))
        }
        ExtraBodyValueType::Array => {
            let selected_item_ids =
                selected_extra_body_array_items(value, requested, visited_controls)?;
            let rendered = value
                .array_items
                .iter()
                .filter(|item| {
                    selected_item_ids.as_ref().is_none_or(|selected| {
                        item.item_id
                            .as_deref()
                            .is_some_and(|item_id| selected.contains(item_id))
                    })
                })
                .map(|item| {
                    render_extra_body_value_with_selections(
                        item,
                        requested,
                        visited_controls,
                        false,
                    )
                })
                .collect::<AppResult<Vec<_>>>()?;
            if value.array_selection_mode == ExtraBodyArraySelectionMode::Single
                && value
                    .single_selection_output
                    .unwrap_or(if legacy_single_array_output {
                        ExtraBodySingleSelectionOutput::Array
                    } else {
                        ExtraBodySingleSelectionOutput::Value
                    })
                    == ExtraBodySingleSelectionOutput::Value
            {
                rendered
                    .into_iter()
                    .next()
                    .ok_or_else(invalid_extra_body_selection_error)
            } else {
                Ok(Value::Array(rendered))
            }
        }
    }
}

fn selected_extra_body_array_items(
    value: &ExtraBodyValue,
    requested: &BTreeMap<&str, &ExtraBodySelection>,
    visited_controls: &mut BTreeSet<String>,
) -> AppResult<Option<BTreeSet<String>>> {
    if value.array_selection_mode == ExtraBodyArraySelectionMode::Fixed {
        return Ok(None);
    }
    let control_id = value
        .array_control_id
        .as_deref()
        .ok_or_else(invalid_extra_body_selection_error)?;
    visited_controls.insert(control_id.to_string());
    let selected: BTreeSet<String> = requested
        .get(control_id)
        .map(|selection| selection.selected_item_ids.iter().cloned().collect())
        .unwrap_or_else(|| {
            value
                .array_items
                .iter()
                .filter(|item| item.item_default_selected)
                .filter_map(|item| item.item_id.clone())
                .collect()
        });
    if value.array_selection_mode == ExtraBodyArraySelectionMode::Single && selected.len() != 1 {
        return Err(invalid_extra_body_selection_error());
    }
    let configured_ids: BTreeSet<&str> = value
        .array_items
        .iter()
        .filter_map(|item| item.item_id.as_deref())
        .collect();
    if selected
        .iter()
        .any(|item_id| !configured_ids.contains(item_id.as_str()))
    {
        return Err(invalid_extra_body_selection_error());
    }
    Ok(Some(selected))
}

fn invalid_extra_body_selection_error() -> AppErrorDto {
    AppErrorDto::new(
        "ai.invalid_extra_body_selection",
        "extra_body 动态选项无效或已过期，请重新选择",
    )
}

fn invalid_extra_body_value_error() -> AppErrorDto {
    AppErrorDto::new(
        "ai.invalid_extra_body_value",
        "extra_body 参数值与所选类型不匹配",
    )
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
        AiApiFormat::ChatCompletions | AiApiFormat::Gemini => json!({
            "model": model_id,
            "messages": [{"role": "user", "content": prompt}],
            "stream": false
        }),
        AiApiFormat::Responses => json!({
            "model": model_id,
            "input": prompt,
            "stream": false
        }),
        AiApiFormat::AnthropicMessages => json!({
            "model": model_id,
            "messages": [{"role": "user", "content": prompt}],
            "stream": false
        }),
    };
    let mut generation = generation;
    if format == AiApiFormat::AnthropicMessages
        && generation.max_tokens.is_none()
        && !options.defer_protocol_defaults
    {
        generation.max_tokens = Some(
            config
                .context_window
                .map_or(4_096, |window| window.min(4_096)),
        );
    }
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

    apply_extra_body(&mut body, config, &semantic)?;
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
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini | AiApiFormat::AnthropicMessages => {
                "max_tokens"
            }
            AiApiFormat::Responses => "max_output_tokens",
        };
        object.insert(key.into(), json!(value));
    }
    for (key, value) in [
        ("temperature", generation.temperature),
        ("top_p", generation.top_p),
    ] {
        if let Some(value) = value {
            object.insert(key.into(), json!(value));
        }
    }
    if format != AiApiFormat::AnthropicMessages {
        for (key, value) in [
            ("frequency_penalty", generation.frequency_penalty),
            ("presence_penalty", generation.presence_penalty),
        ] {
            if let Some(value) = value {
                object.insert(key.into(), json!(value));
            }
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
        _options: &[&str],
        default_value: Value,
    ) -> ExtraBodyParameter {
        let mut value = infer_extra_body_value(default_value);
        if value_type == ExtraBodyValueType::Number
            && let Some(integer) = value.integer_value.take()
        {
            value.number_value = Some(integer as f64);
        }
        value.value_type = value_type;
        ExtraBodyParameter {
            key: key.to_string(),
            description: format!("{key} 参数"),
            value,
        }
    }

    #[test]
    fn icon_validation_accepts_supported_sources_and_rejects_unsafe_values() {
        assert_eq!(
            normalize_icon(Some(AiIcon {
                source: AiIconSource::Url,
                value: " https://cdn.example.com/icon.png ".into(),
            }))
            .expect("accept https icon"),
            Some(AiIcon {
                source: AiIconSource::Url,
                value: "https://cdn.example.com/icon.png".into(),
            })
        );
        assert!(
            normalize_icon(Some(AiIcon {
                source: AiIconSource::Url,
                value: "http://127.0.0.1/icon.png".into(),
            }))
            .is_err()
        );
        assert!(
            normalize_icon(Some(AiIcon {
                source: AiIconSource::Svg,
                value: "<svg onload=\"alert(1)\"></svg>".into(),
            }))
            .is_err()
        );
        assert!(
            normalize_icon(Some(AiIcon {
                source: AiIconSource::Lobe,
                value: "OpenAI/../../".into(),
            }))
            .is_err()
        );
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
                parameter(
                    "prompt_mode",
                    ExtraBodyValueType::String,
                    &[],
                    json!("fast"),
                ),
                parameter("top_k", ExtraBodyValueType::Integer, &[], json!(40)),
                parameter("temperature", ExtraBodyValueType::Number, &[], json!(0.75)),
                parameter(
                    "enable_thinking",
                    ExtraBodyValueType::Boolean,
                    &[],
                    json!(false),
                ),
                parameter(
                    "thinking",
                    ExtraBodyValueType::Object,
                    &[],
                    json!({"type":"enabled","budget_tokens":4096}),
                ),
                parameter(
                    "reasoning_effort",
                    ExtraBodyValueType::String,
                    &["low", "high", "max"],
                    json!("max"),
                ),
                parameter(
                    "search_sources",
                    ExtraBodyValueType::Array,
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
                "temperature": 0.75,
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
                ExtraBodyValueType::String,
                &[],
                json!("vendor-model-alias"),
            )],
            ..Default::default()
        };
        assert!(validate_model_input("text", "Text", AiModelCategory::Text, &mut config).is_ok());

        config.extra_body_parameters = vec![parameter(
            "invalid_integer",
            ExtraBodyValueType::Integer,
            &[],
            json!(1.5),
        )];
        assert!(validate_model_input("text", "Text", AiModelCategory::Text, &mut config).is_err());

        config.extra_body_parameters = vec![
            parameter("top_k", ExtraBodyValueType::Number, &[], json!(40)),
            parameter("top_k", ExtraBodyValueType::Number, &[], json!(80)),
        ];
        assert!(validate_model_input("text", "Text", AiModelCategory::Text, &mut config).is_err());
    }

    #[test]
    fn recursive_object_and_typed_array_values_render_without_json_text() {
        let config = AiModelConfig {
            extra_body_parameters: vec![
                parameter(
                    "thinking",
                    ExtraBodyValueType::Object,
                    &[],
                    json!({
                        "mode": "enabled",
                        "budget": 4096,
                        "settings": {"temperature": 0.25, "trace": false}
                    }),
                ),
                parameter(
                    "targets",
                    ExtraBodyValueType::Array,
                    &[],
                    json!([
                        {"name": "primary", "weight": 1},
                        {"name": "fallback", "weight": 2}
                    ]),
                ),
            ],
            ..Default::default()
        };

        validate_extra_body(
            &config.static_extra_body,
            &config.extra_body_rules,
            &config.extra_body_parameters,
        )
        .unwrap();
        assert_eq!(
            render_extra_body(&config, &SemanticAiOptions::default()).unwrap(),
            json!({
                "thinking": {
                    "mode": "enabled",
                    "budget": 4096,
                    "settings": {"temperature": 0.25, "trace": false}
                },
                "targets": [
                    {"name": "primary", "weight": 1},
                    {"name": "fallback", "weight": 2}
                ]
            })
            .as_object()
            .unwrap()
            .clone()
        );
    }

    #[test]
    fn selectable_array_uses_defaults_and_validated_request_selections() {
        let mut value = infer_extra_body_value(json!(["web", "news", "academic"]));
        value.array_selection_mode = ExtraBodyArraySelectionMode::Multiple;
        value.array_control_id = Some("sources-control".into());
        for (index, item) in value.array_items.iter_mut().enumerate() {
            let label = item.string_value.clone().unwrap();
            item.item_id = Some(label.clone());
            item.item_label = Some(label);
            item.item_description = Some(format!("来源 {}", index + 1));
            item.item_default_selected = index == 0;
        }
        let config = AiModelConfig {
            extra_body_parameters: vec![ExtraBodyParameter {
                key: "sources".into(),
                description: "搜索来源".into(),
                value,
            }],
            ..Default::default()
        };

        assert_eq!(
            render_extra_body(&config, &SemanticAiOptions::default()).unwrap(),
            json!({"sources":["web"]}).as_object().unwrap().clone()
        );
        assert_eq!(
            render_extra_body_with_selections(
                &config,
                &SemanticAiOptions::default(),
                &[ExtraBodySelection {
                    control_id: "sources-control".into(),
                    selected_item_ids: vec!["news".into(), "academic".into()],
                }],
            )
            .unwrap(),
            json!({"sources":["news", "academic"]})
                .as_object()
                .unwrap()
                .clone()
        );
        let error = render_extra_body_with_selections(
            &config,
            &SemanticAiOptions::default(),
            &[ExtraBodySelection {
                control_id: "sources-control".into(),
                selected_item_ids: vec!["missing".into()],
            }],
        )
        .unwrap_err();
        assert_eq!(error.code, "ai.invalid_extra_body_selection");
    }

    #[test]
    fn nested_selectable_array_only_accepts_controls_in_selected_branches() {
        let mut domains = infer_extra_body_value(json!(["all", "docs"]));
        domains.array_selection_mode = ExtraBodyArraySelectionMode::Single;
        domains.array_control_id = Some("domains-control".into());
        for (index, item) in domains.array_items.iter_mut().enumerate() {
            let id = item.string_value.clone().unwrap();
            item.item_id = Some(id.clone());
            item.item_label = Some(id);
            item.item_description = Some(if index == 0 {
                "全部网站".into()
            } else {
                "文档站".into()
            });
            item.item_default_selected = index == 0;
        }
        domains.item_description = Some("网站范围".into());
        let mut web = infer_extra_body_value(json!({"domains": []}));
        web.object_items[0].value = domains;
        web.item_id = Some("web".into());
        web.item_label = Some("联网搜索".into());
        web.item_description = Some("访问公开网页".into());
        web.item_default_selected = true;
        let mut code = infer_extra_body_value(json!({"sandbox": true}));
        code.item_id = Some("code".into());
        code.item_label = Some("代码执行".into());
        code.item_description = Some("运行代码".into());
        let mut tools = empty_extra_body_value(ExtraBodyValueType::Array);
        tools.array_item_type = Some(ExtraBodyValueType::Object);
        tools.array_items = vec![web, code];
        tools.array_selection_mode = ExtraBodyArraySelectionMode::Multiple;
        tools.array_control_id = Some("tools-control".into());
        let config = AiModelConfig {
            extra_body_parameters: vec![ExtraBodyParameter {
                key: "tools".into(),
                description: "工具".into(),
                value: tools,
            }],
            ..Default::default()
        };
        let selections = [
            ExtraBodySelection {
                control_id: "tools-control".into(),
                selected_item_ids: vec!["web".into()],
            },
            ExtraBodySelection {
                control_id: "domains-control".into(),
                selected_item_ids: vec!["docs".into()],
            },
        ];
        assert_eq!(
            render_extra_body_with_selections(&config, &SemanticAiOptions::default(), &selections,)
                .unwrap(),
            json!({"tools":[{"domains":"docs"}]})
                .as_object()
                .unwrap()
                .clone()
        );

        let inactive = [
            ExtraBodySelection {
                control_id: "tools-control".into(),
                selected_item_ids: vec!["code".into()],
            },
            selections[1].clone(),
        ];
        assert_eq!(
            render_extra_body_with_selections(&config, &SemanticAiOptions::default(), &inactive,)
                .unwrap_err()
                .code,
            "ai.invalid_extra_body_selection"
        );
    }

    #[test]
    fn single_selectable_array_renders_the_selected_value_without_an_array_wrapper() {
        let mut effort = infer_extra_body_value(json!(["low", "medium", "high"]));
        effort.array_selection_mode = ExtraBodyArraySelectionMode::Single;
        effort.array_control_id = Some("reasoning-effort-control".into());
        for item in &mut effort.array_items {
            let id = item.string_value.clone().unwrap();
            item.item_id = Some(id.clone());
            item.item_description = Some(format!("推理强度 {id}"));
            item.item_default_selected = id == "medium";
        }
        effort.item_description = Some("推理强度".into());
        let mut reasoning = infer_extra_body_value(json!({"effort": []}));
        reasoning.object_items[0].value = effort;
        let config = AiModelConfig {
            extra_body_parameters: vec![ExtraBodyParameter {
                key: "reasoning".into(),
                description: "推理配置".into(),
                value: reasoning,
            }],
            ..Default::default()
        };

        assert_eq!(
            render_extra_body(&config, &SemanticAiOptions::default()).unwrap(),
            json!({"reasoning":{"effort":"medium"}})
                .as_object()
                .unwrap()
                .clone()
        );
        assert_eq!(
            render_extra_body_with_selections(
                &config,
                &SemanticAiOptions::default(),
                &[ExtraBodySelection {
                    control_id: "reasoning-effort-control".into(),
                    selected_item_ids: vec!["high".into()],
                }],
            )
            .unwrap(),
            json!({"reasoning":{"effort":"high"}})
                .as_object()
                .unwrap()
                .clone()
        );
    }

    #[test]
    fn single_selectable_array_can_preserve_the_array_wrapper_for_tools() {
        let mut tools = infer_extra_body_value(json!([{"type": "web_search"}]));
        tools.array_selection_mode = ExtraBodyArraySelectionMode::Single;
        tools.single_selection_output = Some(ExtraBodySingleSelectionOutput::Array);
        tools.array_control_id = Some("tools-control".into());
        tools.array_items[0].item_id = Some("web-search".into());
        tools.array_items[0].item_description = Some("网页搜索".into());
        tools.array_items[0].item_default_selected = true;
        let config = AiModelConfig {
            extra_body_parameters: vec![ExtraBodyParameter {
                key: "tools".into(),
                description: "工具".into(),
                value: tools,
            }],
            ..Default::default()
        };

        assert_eq!(
            render_extra_body(&config, &SemanticAiOptions::default()).unwrap(),
            json!({"tools":[{"type":"web_search"}]})
                .as_object()
                .unwrap()
                .clone()
        );
    }

    #[test]
    fn legacy_root_tools_single_selection_defaults_to_an_array() {
        let mut tools = infer_extra_body_value(json!([{"type": "web_search"}]));
        tools.array_selection_mode = ExtraBodyArraySelectionMode::Single;
        tools.array_control_id = Some("tools-control".into());
        tools.array_items[0].item_id = Some("web-search".into());
        tools.array_items[0].item_description = Some("网页搜索".into());
        tools.array_items[0].item_default_selected = true;
        let config = AiModelConfig {
            extra_body_parameters: vec![ExtraBodyParameter {
                key: "tools".into(),
                description: "工具".into(),
                value: tools,
            }],
            ..Default::default()
        };

        assert_eq!(
            render_extra_body(&config, &SemanticAiOptions::default()).unwrap(),
            json!({"tools":[{"type":"web_search"}]})
                .as_object()
                .unwrap()
                .clone()
        );
    }

    #[test]
    fn recursive_values_allow_four_levels_and_reject_a_fifth_or_nested_array() {
        let valid = parameter(
            "nested",
            ExtraBodyValueType::Object,
            &[],
            json!({"one":{"two":{"three":"value"}}}),
        );
        assert!(validate_extra_body_parameter(&valid, &mut BTreeSet::new()).is_ok());

        let too_deep = parameter(
            "nested",
            ExtraBodyValueType::Object,
            &[],
            json!({"one":{"two":{"three":{"four":"value"}}}}),
        );
        assert!(validate_extra_body_parameter(&too_deep, &mut BTreeSet::new()).is_err());

        let nested_array = parameter(
            "nested_array",
            ExtraBodyValueType::Array,
            &[],
            json!([[1, 2]]),
        );
        assert!(validate_extra_body_parameter(&nested_array, &mut BTreeSet::new()).is_err());
    }

    #[test]
    fn extra_body_descriptions_are_optional_at_every_level() {
        let parameter: ExtraBodyParameter = serde_json::from_value(json!({
            "key": "thinking",
            "value": {
                "valueType": "object",
                "objectItems": [{
                    "key": "effort",
                    "value": {
                        "valueType": "array",
                        "arraySelectionMode": "single",
                        "arrayControlId": "effort",
                        "arrayItemType": "string",
                        "arrayItems": [{
                            "valueType": "string",
                            "stringValue": "high",
                            "itemId": "high",
                            "itemDefaultSelected": true
                        }]
                    }
                }]
            }
        }))
        .unwrap();
        assert_eq!(parameter.description, "");
        assert!(validate_extra_body_parameter(&parameter, &mut BTreeSet::new()).is_ok());
        assert_eq!(
            render_extra_body_value(&parameter.value).unwrap(),
            json!({"effort": "high"})
        );

        let mut invalid = parameter;
        invalid.value.object_items[0].value.item_description = Some("过".repeat(241));
        assert!(validate_extra_body_parameter(&invalid, &mut BTreeSet::new()).is_err());
    }

    #[test]
    fn legacy_flat_extra_body_parameter_is_converted_on_read() {
        let parameter: ExtraBodyParameter = serde_json::from_value(json!({
            "key": "thinking",
            "description": "旧版 JSON 参数",
            "valueType": "json",
            "options": [],
            "defaultValue": {"enabled": true, "budget": 4096}
        }))
        .unwrap();

        assert_eq!(parameter.value.value_type, ExtraBodyValueType::Object);
        assert_eq!(
            render_extra_body_value(&parameter.value).unwrap(),
            json!({"enabled": true, "budget": 4096})
        );
    }

    #[test]
    fn standard_fields_can_be_overridden_but_overlapping_extra_body_paths_are_rejected() {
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
            .is_ok()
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
    fn extra_output_alias_replaces_generation_and_rejects_conflicts() {
        let mut config = AiModelConfig {
            static_extra_body: json!({"max_completion_tokens": 789, "temperature": 0}),
            ..AiModelConfig::default()
        };
        let mut body = json!({"max_tokens": 256});
        apply_extra_body(&mut body, &config, &SemanticAiOptions::default()).unwrap();
        assert_eq!(body, config.static_extra_body);
        config.static_extra_body["max_tokens"] = json!(321);
        let error =
            apply_extra_body(&mut body, &config, &SemanticAiOptions::default()).unwrap_err();
        assert_eq!(error.code, "ai.invalid_max_tokens");
    }

    #[test]
    fn agent_output_settings_round_trip_and_clear_for_each_protocol() {
        let mut config = AiModelConfig::default();
        let options = TextInvocationOptions {
            use_model_generation_defaults: true,
            defer_protocol_defaults: true,
            ..Default::default()
        };
        for value in [None, Some(1), Some(8192), None] {
            config.generation.max_tokens = value;
            let saved = serde_json::to_string(&config).unwrap();
            let loaded: AiModelConfig = serde_json::from_str(&saved).unwrap();
            for (format, key) in [
                (AiApiFormat::ChatCompletions, "max_tokens"),
                (AiApiFormat::Responses, "max_output_tokens"),
                (AiApiFormat::AnthropicMessages, "max_tokens"),
            ] {
                let body =
                    build_text_request_body(format, "fixture", "", &loaded, &options).unwrap();
                assert_eq!(body.get(key), value.map(Value::from).as_ref());
            }
        }
        let direct = build_text_request_body(
            AiApiFormat::AnthropicMessages,
            "fixture",
            "",
            &config,
            &TextInvocationOptions::default(),
        )
        .unwrap();
        assert_eq!(direct["max_tokens"], 4096);
    }

    #[test]
    fn extra_body_is_applied_after_standard_request_fields() {
        let mut config = AiModelConfig {
            static_extra_body: json!({
                "model": "vendor-model-alias",
                "temperature": "vendor-default"
            }),
            extra_body_parameters: vec![parameter(
                "max_tokens",
                ExtraBodyValueType::Number,
                &[],
                json!(2048),
            )],
            ..Default::default()
        };
        config.extra_body_rules.push(rule(
            SemanticParameter::ThinkingEnabled,
            &["stream"],
            ExtraBodyTransform::BooleanMap {
                true_value: json!(false),
                false_value: None,
            },
        ));
        config.generation.temperature = Some(0.7);
        let options = TextInvocationOptions {
            semantic: SemanticAiOptions {
                thinking_enabled: Some(true),
                ..Default::default()
            },
            use_model_generation_defaults: true,
            ..Default::default()
        };

        let body = build_text_request_body(
            AiApiFormat::ChatCompletions,
            "standard-model",
            "hello",
            &config,
            &options,
        )
        .unwrap();

        assert_eq!(body["model"], "vendor-model-alias");
        assert_eq!(body["temperature"], "vendor-default");
        assert_eq!(body["max_tokens"], json!(2048.0));
        assert_eq!(body["stream"], false);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum OAuthService {
    Codex,
    Claude,
    Antigravity,
    Xai,
    OpenRouter,
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderOAuthRequest {
    pub session_id: String,
    pub provider_id: Option<String>,
    pub name: String,
    pub icon: Option<AiIcon>,
    pub service: OAuthService,
}
