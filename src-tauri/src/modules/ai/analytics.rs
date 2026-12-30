use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Duration, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use specta::Type;
use sqlx::{Row, SqlitePool};

use super::domain::AiApiFormat;
use crate::error::{AppErrorDto, AppResult};

const DEFAULT_PAGE_SIZE: u32 = 20;
const MAX_PAGE_SIZE: u32 = 100;
const MAX_RESPONSE_PREVIEW_CHARS: usize = 160;
const MAX_STORED_RESPONSE_BODY_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AiUsageRange {
    Today,
    Days7,
    #[default]
    Days30,
    All,
    Custom {
        start: String,
        end: String,
    },
}

struct UsageWindow {
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
    by_hour: bool,
}

impl AiUsageRange {
    fn window(&self, now: DateTime<Utc>) -> AppResult<UsageWindow> {
        let invalid = || {
            AppErrorDto::new(
                "ai.invalid_usage_range",
                "请选择有效日期，结束日期不能早于开始日期",
            )
        };
        let parse = |text: &str| {
            NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .ok()
                .filter(|date| date.to_string() == text)
                .ok_or_else(invalid)
        };
        let midnight = |date: NaiveDate| {
            let time = date.and_hms_opt(0, 0, 0).ok_or_else(invalid)?;
            Local
                .from_local_datetime(&time)
                .earliest()
                .map(|dt| dt.to_utc())
                .ok_or_else(invalid)
        };
        let (start, end, by_hour) = match self {
            Self::Today => (
                Some(midnight(now.with_timezone(&Local).date_naive())?),
                None,
                true,
            ),
            Self::Days7 => (Some(now - Duration::days(7)), None, false),
            Self::Days30 => (Some(now - Duration::days(30)), None, false),
            Self::All => (None, None, false),
            Self::Custom { start, end } => {
                let (start, end) = (parse(start)?, parse(end)?);
                if start > end {
                    return Err(invalid());
                }
                // Resolve both local midnights independently across daylight-saving changes.
                let until = midnight(end.succ_opt().ok_or_else(invalid)?)?;
                (Some(midnight(start)?), Some(until), start == end)
            }
        };
        Ok(UsageWindow {
            start,
            end,
            by_hour,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AiUsageLogSortBy {
    #[default]
    CreatedAt,
    ModelName,
    TotalTokens,
    TotalDurationMs,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SortDirection {
    Asc,
    #[default]
    Desc,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageQuery {
    pub range: AiUsageRange,
    pub model: Option<String>,
    pub project_group_id: Option<String>,
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageSummary {
    pub agent_runs: u32,
    pub agent_completed: u32,
    pub agent_failed: u32,
    pub agent_cancelled: u32,
    pub agent_running: u32,
    pub agent_success_rate: Option<f64>,
    pub model_calls: u32,
    pub agent_model_calls: u32,
    pub chat_model_calls: u32,
    pub summary_model_calls: u32,
    pub tool_calls: u32,
    pub unique_tool_count: u32,
    pub total_input_tokens: f64,
    pub total_output_tokens: f64,
    pub total_cache_creation_tokens: f64,
    pub total_cache_read_tokens: f64,
    pub avg_first_token_ms: Option<f64>,
    pub avg_total_duration_ms: Option<f64>,
    pub avg_output_tps: Option<f64>,
    pub provider_count: u32,
    pub model_count: u32,
    pub api_key_count: u32,
    pub enabled_mcp_count: u32,
    pub conversation_count: u32,
    pub project_count: u32,
    pub rpm: Option<f64>,
    pub tpm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageModelShareItem {
    pub model_id: Option<String>,
    pub model_icon: Option<super::domain::AiIcon>,
    pub model_name: String,
    pub provider_name: String,
    pub calls: u32,
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub total_tokens: f64,
    pub share_by_tokens: f64,
    pub share_by_calls: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageProjectShareItem {
    pub group_id: Option<String>,
    pub group_name: String,
    pub is_project: bool,
    pub conversations: u32,
    pub agent_runs: u32,
    pub messages: u32,
    pub share_by_conversations: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageToolRankItem {
    pub tool_name: String,
    pub calls: u32,
    pub completed: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageTrendPoint {
    pub bucket: String,
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub cache_creation_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub cache_hit_rate: Option<f64>,
    pub requests: u32,
    pub avg_first_token_ms: Option<f64>,
    pub avg_total_duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageActivityPoint {
    pub bucket: String,
    pub agent_runs: u32,
    pub success_rate: Option<f64>,
    pub model_calls: u32,
    pub tool_calls: u32,
    pub rpm: Option<f64>,
    pub models_added: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceAssetSummary {
    pub providers: u32,
    pub models: u32,
    pub api_keys: u32,
    pub mcp_plugins: u32,
    pub mcp_enabled: u32,
    pub prompts: u32,
    pub knowledge_bases: u32,
    pub knowledge_documents: u32,
    pub cloud_drafts: u32,
    pub database_connections: u32,
    pub api_collections: u32,
    pub api_requests: u32,
    pub terminal_commands: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageFilterOptions {
    pub models: Vec<String>,
    pub projects: Vec<AiUsageProjectOption>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageProjectOption {
    pub id: String,
    pub name: String,
    pub is_project: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageAnalyticsResponse {
    pub generated_at: String,
    pub range: AiUsageRange,
    pub summary: AiUsageSummary,
    pub model_shares: Vec<AiUsageModelShareItem>,
    pub project_shares: Vec<AiUsageProjectShareItem>,
    pub tool_ranking: Vec<AiUsageToolRankItem>,
    pub mcp_tool_ranking: Vec<AiUsageToolRankItem>,
    pub skill_ranking: Vec<AiUsageToolRankItem>,
    pub trend: Vec<AiUsageTrendPoint>,
    pub activity: Vec<AiUsageActivityPoint>,
    pub assets: WorkspaceAssetSummary,
    pub has_http_logs: bool,
    pub filters: AiUsageFilterOptions,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageLogQuery {
    pub range: AiUsageRange,
    pub search: Option<String>,
    pub model: Option<String>,
    pub project_group_id: Option<String>,
    pub outcome: Option<String>,
    pub status_class: Option<String>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub sort_by: Option<AiUsageLogSortBy>,
    pub sort_dir: Option<SortDirection>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageLogItem {
    pub id: String,
    pub request_id: Option<String>,
    pub source: String,
    pub model_id: Option<String>,
    pub model_icon: Option<super::domain::AiIcon>,
    pub model_name: String,
    pub provider_name: String,
    pub api_key_label: Option<String>,
    pub api_format: Option<String>,
    pub inbound_endpoint: Option<String>,
    pub upstream_endpoint: Option<String>,
    pub is_stream: bool,
    pub status_code: Option<u16>,
    pub upstream_status_code: Option<u16>,
    pub outcome: String,
    pub input_tokens: Option<f64>,
    pub output_tokens: Option<f64>,
    pub cache_creation_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub first_token_ms: Option<u32>,
    pub total_duration_ms: Option<u32>,
    pub output_tps: Option<f64>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub response_preview: Option<String>,
    pub response_truncated: bool,
    pub conversation_id: Option<String>,
    pub conversation_title: Option<String>,
    pub project_group_id: Option<String>,
    pub project_name: Option<String>,
    pub agent_task_id: Option<String>,
    pub tool_calls_count: u32,
    pub created_at: String,
    pub is_legacy: bool,
}

impl AiUsageLogItem {
    fn with_protocol_route(mut self) -> Self {
        // Prior chat logs saved the protocol suffix and the only HTTP status.
        // Expand only recognized suffixes, keeping distinct gateway routes intact.
        if self.source == "chat"
            && self.inbound_endpoint.is_none()
            && let Some(format) = self
                .api_format
                .as_deref()
                .and_then(super::domain::AiApiFormat::from_storage_key)
        {
            let route = super::call_log::protocol_endpoint(format);
            self.inbound_endpoint = Some(route.to_owned());
            if matches!(
                self.upstream_endpoint.as_deref(),
                Some(
                    "/responses"
                        | "/messages"
                        | "/chat/completions"
                        | "/models/:streamGenerateContent"
                )
            ) {
                self.upstream_endpoint = Some(route.to_owned());
                self.upstream_status_code = self.upstream_status_code.or(self.status_code);
            }
        }
        self
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageLogPage {
    pub items: Vec<AiUsageLogItem>,
    pub total: u32,
    pub page: u32,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageLogDetail {
    pub item: AiUsageLogItem,
    pub message_content: Option<String>,
    pub response_body: Option<String>,
    pub tool_names: Vec<String>,
    pub failure_message: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NewModelCallLog {
    pub id: String,
    pub request_id: Option<String>,
    pub source: &'static str,
    pub conversation_id: Option<String>,
    pub message_id: Option<String>,
    pub agent_task_id: Option<String>,
    pub project_group_id: Option<String>,
    pub provider_name: String,
    pub api_format: Option<String>,
    pub model_name: String,
    pub api_key_label: Option<String>,
    pub is_stream: bool,
    pub inbound_endpoint: Option<String>,
    pub upstream_endpoint: Option<String>,
    pub status_code: Option<u16>,
    pub upstream_status_code: Option<u16>,
    pub outcome: &'static str,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_creation_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub first_token_ms: Option<i64>,
    pub total_duration_ms: Option<i64>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub response_body: Option<String>,
    pub created_at: String,
}

impl NewModelCallLog {
    // Only protocol metadata belongs here. Provider URLs, headers, response bodies and
    // error descriptions can all carry user content or credentials.
    pub(super) fn chat(
        model: &super::domain::AiModel,
        format: super::domain::AiApiFormat,
        endpoint: &str,
        request_id: &str,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            request_id: Some(request_id.to_owned()),
            source: "chat",
            provider_name: model.provider_name.clone(),
            api_format: Some(format.as_storage_key().to_owned()),
            model_name: model.display_name.clone(),
            api_key_label: model.api_key_label.clone(),
            is_stream: true,
            inbound_endpoint: Some(super::call_log::protocol_endpoint(format).to_owned()),
            upstream_endpoint: Some(endpoint.to_owned()),
            created_at: Utc::now().to_rfc3339(),
            ..Default::default()
        }
    }
}

pub async fn record_model_call_log(pool: &SqlitePool, entry: &NewModelCallLog) -> AppResult<()> {
    let (body, truncated) = match entry.response_body.as_deref() {
        Some(raw) => truncate_utf8(raw, MAX_STORED_RESPONSE_BODY_BYTES),
        None => (None, false),
    };
    sqlx::query(
        "INSERT INTO ai_model_call_logs (
           id, request_id, source, conversation_id, message_id, agent_task_id, project_group_id,
           provider_name, api_format, model_name, api_key_label, is_stream,
           inbound_endpoint, upstream_endpoint, status_code, upstream_status_code, outcome,
           input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
           first_token_ms, total_duration_ms, error_code, error_message,
           response_body, response_truncated, created_at
         ) VALUES (?,?,?,?,?,?,COALESCE(?, (SELECT group_id FROM ai_chat_conversations WHERE id=?)),?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(&entry.id)
    .bind(&entry.request_id)
    .bind(entry.source)
    .bind(&entry.conversation_id)
    .bind(&entry.message_id)
    .bind(&entry.agent_task_id)
    .bind(&entry.project_group_id)
    .bind(&entry.conversation_id)
    .bind(&entry.provider_name)
    .bind(&entry.api_format)
    .bind(&entry.model_name)
    .bind(&entry.api_key_label)
    .bind(if entry.is_stream { 1_i64 } else { 0_i64 })
    .bind(&entry.inbound_endpoint)
    .bind(&entry.upstream_endpoint)
    .bind(entry.status_code.map(i64::from))
    .bind(entry.upstream_status_code.map(i64::from))
    .bind(entry.outcome)
    .bind(entry.input_tokens)
    .bind(entry.output_tokens)
    .bind(entry.cache_creation_tokens)
    .bind(entry.cache_read_tokens)
    .bind(entry.first_token_ms)
    .bind(entry.total_duration_ms)
    .bind(&entry.error_code)
    .bind(&entry.error_message)
    .bind(body)
    .bind(if truncated { 1_i64 } else { 0_i64 })
    .bind(&entry.created_at)
    .execute(pool)
    .await
    .map_err(|_| AppErrorDto::new("ai.analytics_write_failed", "无法写入模型调用日志"))?;
    Ok(())
}

fn truncate_utf8(raw: &str, max_bytes: usize) -> (Option<String>, bool) {
    if raw.is_empty() {
        return (None, false);
    }
    if raw.len() <= max_bytes {
        return (Some(raw.to_string()), false);
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    (Some(raw[..end].to_string()), true)
}

fn preview_text(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let preview: String = chars.by_ref().take(MAX_RESPONSE_PREVIEW_CHARS).collect();
    if chars.next().is_some() {
        Some(format!("{preview}…"))
    } else {
        Some(preview)
    }
}

fn parse_model_snapshot(
    snapshot: Option<&str>,
) -> (String, String, Option<String>, Option<String>) {
    let Some(raw) = snapshot.filter(|s| !s.trim().is_empty()) else {
        return ("未知模型".to_string(), "".to_string(), None, None);
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return ("未知模型".to_string(), "".to_string(), None, None);
    };
    let model = val
        .get("displayName")
        .or_else(|| val.get("modelId"))
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("未知模型")
        .to_string();
    let provider = val
        .get("providerName")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let key_label = val
        .get("apiKeyLabel")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToOwned::to_owned);
    let api_format = val
        .pointer("/config/apiFormat")
        .or_else(|| val.get("apiFormat"))
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned);
    (model, provider, key_label, api_format)
}

fn model_identity(
    row: &sqlx::sqlite::SqliteRow,
) -> (Option<String>, Option<super::domain::AiIcon>) {
    let snapshot: Option<String> = row.try_get("model_snapshot").ok().flatten();
    let Some(model) = snapshot
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
    else {
        return (None, None);
    };
    // A subagent or summary can use a different model from the final message.
    if let Ok(name) = row.try_get::<String, _>("model_name")
        && model["displayName"] != name
        && model["modelId"] != name
    {
        return (None, None);
    }
    let icon = model
        .get("icon")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    (model["modelId"].as_str().map(str::to_owned), icon)
}

fn parse_tool_calls_count_and_names(raw: Option<&str>) -> (u32, Vec<String>) {
    let Some(text) = raw.filter(|s| !s.trim().is_empty() && s.trim() != "[]") else {
        return (0, Vec::new());
    };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(text)
    else {
        return (0, Vec::new());
    };
    let mut names = Vec::new();
    for item in &items {
        if let Some(name) = item
            .get("name")
            .or_else(|| item.get("toolName"))
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            names.push(name.to_string());
        }
    }
    (u32::try_from(items.len()).unwrap_or(u32::MAX), names)
}

fn compute_output_tps(
    output_tokens: Option<f64>,
    first_token_ms: Option<u32>,
    total_duration_ms: Option<u32>,
) -> Option<f64> {
    let out = output_tokens?;
    let total = total_duration_ms?;
    if out <= 0.0 || total == 0 {
        return None;
    }
    let decode_ms = match first_token_ms {
        Some(ttft) if total > ttft => total - ttft,
        _ => total,
    };
    if decode_ms == 0 {
        return None;
    }
    Some((out / (f64::from(decode_ms) / 1000.0) * 10.0).round() / 10.0)
}

fn bucket_key(rfc3339: &str, by_hour: bool) -> String {
    if let Ok(dt) = DateTime::parse_from_rfc3339(rfc3339) {
        let local = dt.with_timezone(&Local);
        if by_hour {
            return local.format("%Y-%m-%d %H:00").to_string();
        }
        return local.format("%Y-%m-%d").to_string();
    }
    if let Some(date) = rfc3339.get(..10) {
        return date.to_owned();
    }
    "未知时间".to_string()
}

fn normalize_filter(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn matches_project_filter(group_id: Option<&str>, filter: Option<&str>) -> bool {
    match filter {
        None => true,
        Some("__ungrouped__") => group_id.is_none(),
        Some(target) => group_id == Some(target),
    }
}

fn status_matches_class(status: Option<u16>, class: Option<&str>) -> bool {
    let Some(class) = class else {
        return true;
    };
    match class {
        "2xx" => status.is_some_and(|c| (200..300).contains(&c)),
        "4xx" => status.is_some_and(|c| (400..500).contains(&c)),
        "5xx" => status.is_some_and(|c| (500..600).contains(&c)),
        "unknown" => status.is_none(),
        exact => exact.parse::<u16>().is_ok_and(|code| status == Some(code)),
    }
}

fn db_err(_: sqlx::Error) -> AppErrorDto {
    AppErrorDto::new("ai.analytics_read_failed", "无法读取使用分析数据")
}

async fn load_assets(pool: &SqlitePool) -> AppResult<WorkspaceAssetSummary> {
    let row = sqlx::query(
        "SELECT
            (SELECT COUNT(*) FROM ai_providers) AS providers,
            (SELECT COUNT(*) FROM ai_models) AS models,
            (SELECT COUNT(*) FROM ai_provider_api_keys) AS api_keys,
            (SELECT COUNT(*) FROM mcp_plugins) AS mcp_plugins,
            (SELECT COUNT(*) FROM mcp_plugins WHERE enabled = 1) AS mcp_enabled,
            (SELECT COUNT(*) FROM prompts) AS prompts,
            (SELECT COUNT(*) FROM knowledge_bases) AS knowledge_bases,
            (SELECT COUNT(*) FROM knowledge_documents) AS knowledge_documents,
            (SELECT COUNT(*) FROM quick_drafts) AS cloud_drafts,
            (SELECT COUNT(*) FROM managed_database_connections) AS database_connections,
            (SELECT COUNT(*) FROM api_collection_nodes WHERE kind = 'collection') AS api_collections,
            (SELECT COUNT(*) FROM api_collection_history) AS api_requests,
            (SELECT COUNT(*) FROM terminal_recent_commands) AS terminal_commands",
    )
    .fetch_one(pool)
    .await
    .map_err(db_err)?;
    Ok(WorkspaceAssetSummary {
        providers: row.try_get("providers").map_err(db_err)?,
        models: row.try_get("models").map_err(db_err)?,
        api_keys: row.try_get("api_keys").map_err(db_err)?,
        mcp_plugins: row.try_get("mcp_plugins").map_err(db_err)?,
        mcp_enabled: row.try_get("mcp_enabled").map_err(db_err)?,
        prompts: row.try_get("prompts").map_err(db_err)?,
        knowledge_bases: row.try_get("knowledge_bases").map_err(db_err)?,
        knowledge_documents: row.try_get("knowledge_documents").map_err(db_err)?,
        cloud_drafts: row.try_get("cloud_drafts").map_err(db_err)?,
        database_connections: row.try_get("database_connections").map_err(db_err)?,
        api_collections: row.try_get("api_collections").map_err(db_err)?,
        api_requests: row.try_get("api_requests").map_err(db_err)?,
        terminal_commands: row.try_get("terminal_commands").map_err(db_err)?,
    })
}

#[derive(Default)]
struct ActivityAccum {
    runs: u32,
    completed: u32,
    finished: u32,
    model_calls: u32,
    run_tools: u32,
    message_tools: u32,
    models_added: u32,
    first: Option<DateTime<Utc>>,
    last: Option<DateTime<Utc>>,
}

impl ActivityAccum {
    fn record_time(&mut self, time: DateTime<Utc>) {
        self.first = Some(self.first.map_or(time, |first| first.min(time)));
        self.last = Some(self.last.map_or(time, |last| last.max(time)));
    }

    fn minutes(&self) -> Option<f64> {
        Some((self.last? - self.first?).num_seconds().max(60) as f64 / 60.0)
    }
}

fn success_rate(completed: u32, finished: u32) -> Option<f64> {
    (finished > 0).then(|| (f64::from(completed) / f64::from(finished) * 1000.0).round() / 10.0)
}

#[derive(Default)]
struct TrendAccum {
    input_tokens: f64,
    output_tokens: f64,
    cache_creation_tokens: Option<f64>,
    cache_read_tokens: Option<f64>,
    rate_input_tokens: f64,
    rate_read_tokens: f64,
    requests: u32,
    ttft_sum: f64,
    ttft_count: u32,
    dur_sum: f64,
    dur_count: u32,
}

#[derive(Default)]
struct ModelAccum {
    model_id: Option<String>,
    model_icon: Option<super::domain::AiIcon>,
    provider_name: String,
    calls: u32,
    input_tokens: f64,
    output_tokens: f64,
}

mod rankings;

pub async fn get_usage_analytics(
    pool: &SqlitePool,
    query: AiUsageQuery,
) -> AppResult<AiUsageAnalyticsResponse> {
    let now = Utc::now();
    let window = query.range.window(now)?;
    let cutoff = window.start.map(|dt| dt.to_rfc3339());
    let until = window.end.map(|dt| dt.to_rfc3339());
    let cutoff_unix = window.start.map(|dt| dt.timestamp());
    let until_unix = window.end.map(|dt| dt.timestamp());
    let model_filter = normalize_filter(query.model.as_deref());
    let project_filter = normalize_filter(query.project_group_id.as_deref());
    let outcome_filter = normalize_filter(query.outcome.as_deref());
    let by_hour = window.by_hour;

    let assets = load_assets(pool).await?;
    let mut activity = BTreeMap::<String, ActivityAccum>::new();
    let model_dates = sqlx::query_scalar::<_, String>(
        "SELECT created_at FROM ai_models WHERE (?1 IS NULL OR created_at >= ?1) AND (?2 IS NULL OR created_at < ?2)",
    )
    .bind(&cutoff)
    .bind(&until)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for date in model_dates {
        activity
            .entry(bucket_key(&date, by_hour))
            .or_default()
            .models_added += 1;
    }

    // 1. Groups / projects
    let group_rows = sqlx::query(
        "SELECT id, name, project_directory IS NOT NULL AS is_project
         FROM ai_chat_groups ORDER BY sort_order ASC, name ASC",
    )
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let mut group_meta: HashMap<String, (String, bool)> = HashMap::new();
    let mut project_options = Vec::new();
    for row in group_rows {
        let id: String = row.try_get("id").map_err(db_err)?;
        let name: String = row.try_get("name").map_err(db_err)?;
        let is_project: bool = row.try_get::<i64, _>("is_project").unwrap_or(0) != 0;
        group_meta.insert(id.clone(), (name.clone(), is_project));
        project_options.push(AiUsageProjectOption {
            id,
            name,
            is_project,
        });
    }

    // 2. Conversations per project group
    let conv_rows = sqlx::query(
        "SELECT c.id, c.group_id, COUNT(m.id) AS msg_count
         FROM ai_chat_conversations c
         LEFT JOIN ai_chat_messages m ON m.conversation_id = c.id
            AND (?1 IS NULL OR m.created_at >= ?1) AND (?2 IS NULL OR m.created_at < ?2)
         WHERE m.id IS NOT NULL OR ((?1 IS NULL OR c.created_at >= ?1) AND (?2 IS NULL OR c.created_at < ?2))
         GROUP BY c.id",
    )
    .bind(&cutoff)
    .bind(&until)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let mut proj_convs: HashMap<Option<String>, u32> = HashMap::new();
    let mut proj_msgs: HashMap<Option<String>, u32> = HashMap::new();
    let mut total_conversations = 0_u32;
    for row in conv_rows {
        let gid: Option<String> = row.try_get("group_id").ok().flatten();
        if !matches_project_filter(gid.as_deref(), project_filter) {
            continue;
        }
        total_conversations += 1;
        let msg_count =
            u32::try_from(row.try_get::<i64, _>("msg_count").unwrap_or(0).max(0)).unwrap_or(0);
        *proj_convs.entry(gid.clone()).or_insert(0) += 1;
        *proj_msgs.entry(gid).or_insert(0) += msg_count;
    }

    // 3. Agent runs joined with assistant message status & conversation group
    let run_rows = sqlx::query(
        "SELECT r.task_id, r.thread_id, r.model_calls, r.tool_calls, r.created_at,
                m.status, m.model_snapshot,
                c.group_id
         FROM ai_agent_runs r
         LEFT JOIN ai_chat_messages m ON m.id = r.assistant_id
         LEFT JOIN ai_chat_conversations c ON c.id = r.thread_id
         WHERE (? IS NULL OR r.created_at >= ?) AND (? IS NULL OR r.created_at < ?)",
    )
    .bind(cutoff_unix)
    .bind(cutoff_unix)
    .bind(until_unix)
    .bind(until_unix)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let mut agent_runs = 0_u32;
    let mut agent_completed = 0_u32;
    let mut agent_failed = 0_u32;
    let mut agent_cancelled = 0_u32;
    let mut agent_running = 0_u32;
    let mut agent_model_calls = 0_u32;
    let mut agent_tool_calls_sum = 0_u32;
    let mut proj_runs: HashMap<Option<String>, u32> = HashMap::new();
    let mut calls_by_task = HashMap::<String, u32>::new();

    for row in run_rows {
        let gid: Option<String> = row.try_get("group_id").ok().flatten();
        if !matches_project_filter(gid.as_deref(), project_filter) {
            continue;
        }
        let snapshot: Option<String> = row.try_get("model_snapshot").ok().flatten();
        let (model_name, _, _, _) = parse_model_snapshot(snapshot.as_deref());
        if let Some(target_model) = model_filter
            && model_name != target_model
        {
            continue;
        }
        let status: String = row
            .try_get::<Option<String>, _>("status")
            .ok()
            .flatten()
            .unwrap_or_else(|| "completed".to_string());
        if let Some(target_outcome) = outcome_filter
            && status != target_outcome
        {
            continue;
        }

        let task_id: String = row.try_get("task_id").map_err(db_err)?;
        let calls = row.try_get::<u32, _>("model_calls").map_err(db_err)?;
        calls_by_task.insert(task_id, calls);
        agent_runs += 1;
        match status.as_str() {
            "completed" => agent_completed += 1,
            "failed" => agent_failed += 1,
            "cancelled" => agent_cancelled += 1,
            "streaming" => agent_running += 1,
            _ => agent_completed += 1,
        }
        agent_model_calls = agent_model_calls.saturating_add(calls);
        let tools =
            u32::try_from(row.try_get::<i64, _>("tool_calls").unwrap_or(0).max(0)).unwrap_or(0);
        agent_tool_calls_sum = agent_tool_calls_sum.saturating_add(tools);
        let timestamp = row.try_get::<i64, _>("created_at").map_err(db_err)?;
        if let Some(started) = DateTime::from_timestamp(timestamp, 0) {
            let point = activity
                .entry(bucket_key(&started.to_rfc3339(), by_hour))
                .or_default();
            point.runs += 1;
            point.finished += u32::from(status != "streaming");
            point.completed += u32::from(!matches!(
                status.as_str(),
                "streaming" | "failed" | "cancelled"
            ));
            point.run_tools = point.run_tools.saturating_add(tools);
            point.model_calls = point.model_calls.saturating_add(calls);
        }
        *proj_runs.entry(gid).or_insert(0) += 1;
    }

    // 4. Summary calls count from ai_agent_model_usage
    let usage_rows = sqlx::query(
        "SELECT u.task_id, u.is_summary, u.input_tokens, u.output_tokens
         FROM ai_agent_model_usage u JOIN ai_agent_runs r ON r.task_id = u.task_id
         WHERE (? IS NULL OR r.created_at >= ?) AND (? IS NULL OR r.created_at < ?)",
    )
    .bind(cutoff_unix)
    .bind(cutoff_unix)
    .bind(until_unix)
    .bind(until_unix)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let mut summary_model_calls = 0_u32;
    let mut agent_step_input: HashMap<String, f64> = HashMap::new();
    let mut agent_step_output: HashMap<String, f64> = HashMap::new();
    for row in usage_rows {
        let task_id: String = row.try_get("task_id").map_err(db_err)?;
        if !calls_by_task.contains_key(&task_id) {
            continue;
        }
        let is_summary: bool = row.try_get::<i64, _>("is_summary").unwrap_or(0) != 0;
        if is_summary {
            summary_model_calls += 1;
        }
        let input = row
            .try_get::<Option<i64>, _>("input_tokens")
            .ok()
            .flatten()
            .unwrap_or(0)
            .max(0) as f64;
        let output = row
            .try_get::<Option<i64>, _>("output_tokens")
            .ok()
            .flatten()
            .unwrap_or(0)
            .max(0) as f64;
        *agent_step_input.entry(task_id.clone()).or_insert(0.0) += input;
        *agent_step_output.entry(task_id).or_insert(0.0) += output;
    }

    // Only durable activations identify explicitly selected skills reliably. The
    // timeline also contains their visible "skills" calls, so count them once.
    let mut rankings = rankings::Rankings::default();
    let mut activated_tasks = HashSet::new();
    let mut operation_fallback = Vec::new();
    let mut tasks_with_timeline = HashSet::new();
    let op_rows = sqlx::query(
        "SELECT o.task_id, o.name,
                CASE WHEN o.name IN ('skills.activation', 'selected_mcp', 'mcp', 'skill', 'skills')
                     THEN o.arguments END AS args,
                CASE WHEN json_valid(o.receipt) THEN
                    COALESCE(json_extract(o.receipt, '$[1]'), json_extract(o.receipt, '$.isError'),
                             json_extract(o.receipt, '$.status') = 'failed', 0)
                END AS failed
         FROM ai_agent_operations o JOIN ai_agent_runs r ON r.task_id = o.task_id
         WHERE (? IS NULL OR r.created_at >= ?) AND (? IS NULL OR r.created_at < ?) AND instr(o.name, 'sandbox') != 1",
    )
    .bind(cutoff_unix)
    .bind(cutoff_unix)
    .bind(until_unix)
    .bind(until_unix)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for row in op_rows {
        let task_id: String = row.try_get("task_id").map_err(db_err)?;
        if !calls_by_task.contains_key(&task_id) {
            continue;
        }
        let name: String = row.try_get("name").map_err(db_err)?;
        let args: Option<String> = row.try_get("args").map_err(db_err)?;
        let failed: Option<bool> = row.try_get("failed").map_err(db_err)?;
        if name == "skills.activation" {
            if let Some(raw) = args
                && let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw)
                && let Some(id) = value["skillId"].as_str()
            {
                rankings.activation(id, failed);
                activated_tasks.insert(task_id);
            }
        } else {
            operation_fallback.push((task_id, name, args, failed));
        }
    }

    // 6. Assistant messages for model share, tokens, trend & non-agent calls
    let msg_rows = sqlx::query(
        "SELECT EXISTS(SELECT 1 FROM ai_model_call_logs l WHERE l.message_id = m.id) AS covered,
                m.status, m.generation_kind, m.agent_task_id, m.model_snapshot,
                m.input_tokens, m.output_tokens, m.tool_calls_json, m.created_at,
                c.group_id
         FROM ai_chat_messages m
         LEFT JOIN ai_chat_conversations c ON c.id = m.conversation_id
         WHERE m.role = 'assistant' AND (? IS NULL OR m.created_at >= ?) AND (? IS NULL OR m.created_at < ?)",
    )
    .bind(&cutoff)
    .bind(&cutoff)
    .bind(&until)
    .bind(&until)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let mut all_models: HashSet<String> = HashSet::new();
    let mut model_map: HashMap<String, ModelAccum> = HashMap::new();
    let mut trend_map: BTreeMap<String, TrendAccum> = BTreeMap::new();
    let mut chat_model_calls = 0_u32;
    let mut total_input_tokens = 0.0_f64;
    let mut total_output_tokens = 0.0_f64;
    let mut total_cache_creation_tokens = 0.0_f64;
    let mut total_cache_read_tokens = 0.0_f64;
    let mut msg_tool_calls_fallback = 0_u32;
    let mut overall = ActivityAccum::default();

    // Track HTTP logs first so we never double-count messages that already have call log entries.
    let mut ttft_sum = 0.0_f64;
    let mut ttft_count = 0_u32;
    let mut dur_sum = 0.0_f64;
    let mut dur_count = 0_u32;
    let mut tps_sum = 0.0_f64;
    let mut tps_count = 0_u32;
    let mut other_model_calls = 0_u32;

    let http_rows = sqlx::query(
        "SELECT agent_task_id, source, api_format, model_name, provider_name, outcome, project_group_id,
                input_tokens, output_tokens, cache_creation_tokens, cache_read_tokens,
                first_token_ms, total_duration_ms, created_at
         FROM ai_model_call_logs WHERE (? IS NULL OR created_at >= ?) AND (? IS NULL OR created_at < ?)",
    )
    .bind(&cutoff)
    .bind(&cutoff)
    .bind(&until)
    .bind(&until)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let has_http_logs = !http_rows.is_empty();
    for row in http_rows {
        let created_at: String = row.try_get("created_at").map_err(db_err)?;
        let gid: Option<String> = row.try_get("project_group_id").ok().flatten();
        if !matches_project_filter(gid.as_deref(), project_filter) {
            continue;
        }
        let model_name: String = row
            .try_get("model_name")
            .unwrap_or_else(|_| "未知模型".into());
        if !model_name.is_empty() {
            all_models.insert(model_name.clone());
        }
        if let Some(target_model) = model_filter
            && model_name != target_model
        {
            continue;
        }
        let outcome: String = row
            .try_get("outcome")
            .unwrap_or_else(|_| "completed".into());
        if let Some(target_outcome) = outcome_filter
            && outcome != target_outcome
        {
            continue;
        }
        let provider_name: String = row.try_get("provider_name").unwrap_or_default();
        let reported_input = row
            .try_get::<Option<i64>, _>("input_tokens")
            .map_err(db_err)?;
        let output = row
            .try_get::<Option<i64>, _>("output_tokens")
            .ok()
            .flatten()
            .unwrap_or(0)
            .max(0) as f64;
        let cache_create = row
            .try_get::<Option<i64>, _>("cache_creation_tokens")
            .map_err(db_err)?;
        let cache_read = row
            .try_get::<Option<i64>, _>("cache_read_tokens")
            .map_err(db_err)?;
        let format = row
            .try_get::<Option<&str>, _>("api_format")
            .map_err(db_err)?
            .and_then(AiApiFormat::from_storage_key);
        let cached =
            cache_read.unwrap_or_default() as f64 + cache_create.unwrap_or_default() as f64;
        let mut input = reported_input.unwrap_or_default() as f64;
        // Only Messages excludes both cache counters from the logged input.
        if format == Some(AiApiFormat::AnthropicMessages) {
            input += cached;
        }
        let ttft = row
            .try_get::<Option<i64>, _>("first_token_ms")
            .ok()
            .flatten()
            .and_then(|v| u32::try_from(v.max(0)).ok());
        let dur = row
            .try_get::<Option<i64>, _>("total_duration_ms")
            .ok()
            .flatten()
            .and_then(|v| u32::try_from(v.max(0)).ok());

        let task_id: Option<String> = row.try_get("agent_task_id").map_err(db_err)?;
        let point = activity
            .entry(bucket_key(&created_at, by_hour))
            .or_default();
        let source: String = row.try_get("source").map_err(db_err)?;
        if !matches!(source.as_str(), "agent" | "summary")
            || !task_id
                .as_ref()
                .is_some_and(|id| calls_by_task.contains_key(id))
        {
            point.model_calls += 1;
            match source.as_str() {
                "chat" => chat_model_calls += 1,
                "agent" => agent_model_calls += 1,
                _ => other_model_calls += 1,
            }
        }
        total_input_tokens += input;
        total_output_tokens += output;
        total_cache_creation_tokens += cache_create.unwrap_or_default() as f64;
        total_cache_read_tokens += cache_read.unwrap_or_default() as f64;

        if let Some(v) = ttft {
            ttft_sum += f64::from(v);
            ttft_count += 1;
        }
        if let Some(v) = dur {
            dur_sum += f64::from(v);
            dur_count += 1;
        }
        if let Some(tps) = compute_output_tps(Some(output), ttft, dur) {
            tps_sum += tps;
            tps_count += 1;
        }

        let m_entry = model_map.entry(model_name).or_default();
        if m_entry.provider_name.is_empty() && !provider_name.is_empty() {
            m_entry.provider_name = provider_name;
        }
        m_entry.calls += 1;
        m_entry.input_tokens += input;
        m_entry.output_tokens += output;

        let bucket = trend_map
            .entry(bucket_key(&created_at, by_hour))
            .or_default();
        bucket.input_tokens += input;
        bucket.output_tokens += output;
        if let Some(created) = cache_create {
            *bucket.cache_creation_tokens.get_or_insert(0.0) += created as f64;
        }
        if let Some(read) = cache_read {
            *bucket.cache_read_tokens.get_or_insert(0.0) += read as f64;
            // Missing usage is unknown. Only paired counts belong in the rate.
            if reported_input.is_some() && format.is_some() && cached <= input {
                bucket.rate_input_tokens += input;
                bucket.rate_read_tokens += read as f64;
            }
        }
        bucket.requests += 1;
        if let Some(v) = ttft {
            bucket.ttft_sum += f64::from(v);
            bucket.ttft_count += 1;
        }
        if let Some(v) = dur {
            bucket.dur_sum += f64::from(v);
            bucket.dur_count += 1;
        }
        if let Ok(dt) = DateTime::parse_from_rfc3339(&created_at) {
            let utc = dt.with_timezone(&Utc);
            point.record_time(utc);
            overall.record_time(utc);
        }
    }

    for row in msg_rows {
        let snapshot: Option<String> = row.try_get("model_snapshot").ok().flatten();
        let (model_name, provider_name, _, _) = parse_model_snapshot(snapshot.as_deref());
        all_models.insert(model_name.clone());

        let created_at: String = row.try_get("created_at").map_err(db_err)?;
        let gid: Option<String> = row.try_get("group_id").ok().flatten();
        if !matches_project_filter(gid.as_deref(), project_filter) {
            continue;
        }
        if let Some(target_model) = model_filter
            && model_name != target_model
        {
            continue;
        }
        let status: String = row.try_get("status").unwrap_or_else(|_| "completed".into());
        if let Some(target_outcome) = outcome_filter
            && status != target_outcome
        {
            continue;
        }

        let agent_task_id: Option<String> = row.try_get("agent_task_id").ok().flatten();
        let tool_json: Option<String> = row.try_get("tool_calls_json").ok().flatten();
        if let Some(raw) = tool_json
            && let Ok(serde_json::Value::Array(calls)) = serde_json::from_str(&raw)
            && !calls.is_empty()
        {
            msg_tool_calls_fallback = msg_tool_calls_fallback.saturating_add(calls.len() as u32);
            let point = activity
                .entry(bucket_key(&created_at, by_hour))
                .or_default();
            point.message_tools = point.message_tools.saturating_add(calls.len() as u32);
            if let Some(task) = &agent_task_id {
                tasks_with_timeline.insert(task.clone());
            }
            let activated = agent_task_id
                .as_ref()
                .is_some_and(|id| activated_tasks.contains(id));
            for call in calls {
                let failed = match call["status"].as_str() {
                    Some("failed" | "interrupted") => Some(true),
                    Some("completed") => Some(false),
                    _ => None,
                };
                rankings.record(&call, failed, activated);
            }
        }

        if row.try_get::<bool, _>("covered").map_err(db_err)? {
            if let Some(entry) = model_map.get_mut(&model_name)
                && entry.model_id.is_none()
                && entry.provider_name == provider_name
            {
                (entry.model_id, entry.model_icon) = model_identity(&row);
            }
            continue;
        }

        let point = activity
            .entry(bucket_key(&created_at, by_hour))
            .or_default();
        if agent_task_id.is_none() {
            point.model_calls += 1;
            if row
                .try_get::<String, _>("generation_kind")
                .map_err(db_err)?
                == "chat"
            {
                chat_model_calls += 1;
            } else {
                other_model_calls += 1;
            }
        }

        let calls = agent_task_id
            .as_ref()
            .map_or(1, |id| calls_by_task.get(id).copied().unwrap_or(0));
        let msg_in = row
            .try_get::<Option<i64>, _>("input_tokens")
            .ok()
            .flatten()
            .unwrap_or(0)
            .max(0) as f64;
        let msg_out = row
            .try_get::<Option<i64>, _>("output_tokens")
            .ok()
            .flatten()
            .unwrap_or(0)
            .max(0) as f64;

        let (input, output) = if let Some(ref tid) = agent_task_id {
            let step_in = agent_step_input.get(tid).copied().unwrap_or(0.0);
            let step_out = agent_step_output.get(tid).copied().unwrap_or(0.0);
            (
                if step_in > 0.0 { step_in } else { msg_in },
                if step_out > 0.0 { step_out } else { msg_out },
            )
        } else {
            (msg_in, msg_out)
        };

        total_input_tokens += input;
        total_output_tokens += output;

        let m_entry = model_map.entry(model_name).or_default();
        if m_entry.provider_name.is_empty() && !provider_name.is_empty() {
            m_entry.provider_name = provider_name;
        }
        if m_entry.model_id.is_none() {
            (m_entry.model_id, m_entry.model_icon) = model_identity(&row);
        }
        m_entry.calls += calls;
        m_entry.input_tokens += input;
        m_entry.output_tokens += output;

        let bucket = trend_map
            .entry(bucket_key(&created_at, by_hour))
            .or_default();
        bucket.input_tokens += input;
        bucket.output_tokens += output;
        bucket.requests += calls;

        if let Ok(dt) = DateTime::parse_from_rfc3339(&created_at) {
            let utc = dt.with_timezone(&Utc);
            point.record_time(utc);
            overall.record_time(utc);
        }
    }

    let model_calls = agent_model_calls
        .saturating_add(chat_model_calls)
        .saturating_add(other_model_calls);
    let finished_runs = agent_completed + agent_failed + agent_cancelled;
    let agent_success_rate = success_rate(agent_completed, finished_runs);
    let rpm = overall
        .minutes()
        .map(|minutes| f64::from(model_calls) / minutes);
    let tpm = overall
        .minutes()
        .map(|minutes| (total_input_tokens + total_output_tokens) / minutes);

    // Build model shares
    let share_token_total: f64 = model_map
        .values()
        .map(|m| m.input_tokens + m.output_tokens)
        .sum();
    let share_call_total: u32 = model_map.values().map(|m| m.calls).sum();
    let mut model_shares: Vec<AiUsageModelShareItem> = model_map
        .into_iter()
        .map(|(model_name, m)| {
            let total = m.input_tokens + m.output_tokens;
            AiUsageModelShareItem {
                model_id: m.model_id,
                model_icon: m.model_icon,
                model_name,
                provider_name: m.provider_name,
                calls: m.calls,
                input_tokens: m.input_tokens,
                output_tokens: m.output_tokens,
                total_tokens: total,
                share_by_tokens: if share_token_total > 0.0 {
                    (total / share_token_total * 1000.0).round() / 10.0
                } else {
                    0.0
                },
                share_by_calls: if share_call_total > 0 {
                    (f64::from(m.calls) / f64::from(share_call_total) * 1000.0).round() / 10.0
                } else {
                    0.0
                },
            }
        })
        .collect();
    model_shares.sort_by(|a, b| {
        b.total_tokens
            .partial_cmp(&a.total_tokens)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.calls.cmp(&a.calls))
    });

    // Build project shares
    let mut project_shares: Vec<AiUsageProjectShareItem> = proj_convs
        .into_iter()
        .map(|(gid, conversations)| {
            let (group_name, is_project) = match gid.as_deref() {
                Some(id) => group_meta
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| ("已删除分组".to_string(), false)),
                None => ("未分组会话".to_string(), false),
            };
            let agent_runs = proj_runs.get(&gid).copied().unwrap_or(0);
            let messages = proj_msgs.get(&gid).copied().unwrap_or(0);
            AiUsageProjectShareItem {
                group_id: gid,
                group_name,
                is_project,
                conversations,
                agent_runs,
                messages,
                share_by_conversations: if total_conversations > 0 {
                    (f64::from(conversations) / f64::from(total_conversations) * 1000.0).round()
                        / 10.0
                } else {
                    0.0
                },
            }
        })
        .collect();
    project_shares.sort_by(|a, b| {
        b.conversations
            .cmp(&a.conversations)
            .then_with(|| b.agent_runs.cmp(&a.agent_runs))
    });

    for (task, name, args, failed) in operation_fallback {
        if !tasks_with_timeline.contains(&task) {
            let call = serde_json::json!({"name":name,"arguments":args});
            rankings.record(&call, failed, activated_tasks.contains(&task));
        }
    }
    let [tool_ranking, mcp_tool_ranking, skill_ranking] = rankings.finish();
    let unique_tool_count =
        (tool_ranking.len() + mcp_tool_ranking.len() + skill_ranking.len()) as u32;

    // Build trend series
    let trend: Vec<AiUsageTrendPoint> = trend_map
        .into_iter()
        .map(|(bucket, t)| {
            let cache_hit_rate = (t.rate_input_tokens > 0.0)
                .then(|| (t.rate_read_tokens / t.rate_input_tokens * 1000.0).round() / 10.0);
            AiUsageTrendPoint {
                bucket,
                input_tokens: t.input_tokens,
                output_tokens: t.output_tokens,
                cache_creation_tokens: t.cache_creation_tokens,
                cache_read_tokens: t.cache_read_tokens,
                cache_hit_rate,
                requests: t.requests,
                avg_first_token_ms: if t.ttft_count > 0 {
                    Some((t.ttft_sum / f64::from(t.ttft_count) * 10.0).round() / 10.0)
                } else {
                    None
                },
                avg_total_duration_ms: if t.dur_count > 0 {
                    Some((t.dur_sum / f64::from(t.dur_count) * 10.0).round() / 10.0)
                } else {
                    None
                },
            }
        })
        .collect();

    let mut models_list: Vec<String> = all_models.into_iter().collect();
    models_list.sort();

    let project_count =
        u32::try_from(project_options.iter().filter(|p| p.is_project).count()).unwrap_or(0);
    let tool_calls = agent_tool_calls_sum.max(msg_tool_calls_fallback);

    Ok(AiUsageAnalyticsResponse {
        generated_at: now.to_rfc3339(),
        range: query.range,
        summary: AiUsageSummary {
            agent_runs,
            agent_completed,
            agent_failed,
            agent_cancelled,
            agent_running,
            agent_success_rate,
            model_calls,
            agent_model_calls,
            chat_model_calls,
            summary_model_calls,
            tool_calls,
            unique_tool_count,
            total_input_tokens,
            total_output_tokens,
            total_cache_creation_tokens,
            total_cache_read_tokens,
            avg_first_token_ms: if ttft_count > 0 {
                Some((ttft_sum / f64::from(ttft_count) * 10.0).round() / 10.0)
            } else {
                None
            },
            avg_total_duration_ms: if dur_count > 0 {
                Some((dur_sum / f64::from(dur_count) * 10.0).round() / 10.0)
            } else {
                None
            },
            avg_output_tps: if tps_count > 0 {
                Some((tps_sum / f64::from(tps_count) * 10.0).round() / 10.0)
            } else {
                None
            },
            provider_count: assets.providers,
            model_count: assets.models,
            api_key_count: assets.api_keys,
            enabled_mcp_count: assets.mcp_enabled,
            conversation_count: total_conversations,
            project_count,
            rpm,
            tpm,
        },
        model_shares,
        project_shares,
        tool_ranking,
        mcp_tool_ranking,
        skill_ranking,
        trend,
        activity: activity
            .into_iter()
            .map(|(bucket, point)| AiUsageActivityPoint {
                bucket,
                agent_runs: point.runs,
                success_rate: success_rate(point.completed, point.finished),
                model_calls: point.model_calls,
                // Choose the same source as the total, even if messages and runs cross midnight.
                tool_calls: if agent_tool_calls_sum >= msg_tool_calls_fallback {
                    point.run_tools
                } else {
                    point.message_tools
                },
                rpm: point
                    .minutes()
                    .map(|minutes| f64::from(point.model_calls) / minutes),
                models_added: point.models_added,
            })
            .collect(),
        assets,
        has_http_logs,
        filters: AiUsageFilterOptions {
            models: models_list,
            projects: project_options,
        },
    })
}

pub async fn list_usage_logs(
    pool: &SqlitePool,
    query: AiUsageLogQuery,
) -> AppResult<AiUsageLogPage> {
    let now = Utc::now();
    let window = query.range.window(now)?;
    let cutoff = window.start.map(|dt| dt.to_rfc3339());
    let until = window.end.map(|dt| dt.to_rfc3339());
    let search = normalize_filter(query.search.as_deref()).map(str::to_lowercase);
    let model_filter = normalize_filter(query.model.as_deref());
    let project_filter = normalize_filter(query.project_group_id.as_deref());
    let outcome_filter = normalize_filter(query.outcome.as_deref());
    let status_class = normalize_filter(query.status_class.as_deref());
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query
        .page_size
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE);

    let mut records: Vec<AiUsageLogItem> = Vec::new();

    // 1. New HTTP telemetry logs
    let http_rows = sqlx::query(
        "SELECT l.id, l.request_id, l.source, l.conversation_id, l.message_id, l.agent_task_id,
                l.project_group_id, l.provider_name, l.api_format, l.model_name, l.api_key_label,
                l.is_stream, l.inbound_endpoint, l.upstream_endpoint, l.status_code,
                l.upstream_status_code, l.outcome, l.input_tokens, l.output_tokens,
                l.cache_creation_tokens, l.cache_read_tokens, l.first_token_ms, l.total_duration_ms,
                l.error_code, l.error_message, substr(l.response_body, 1, ?) AS response_body, l.response_truncated, l.created_at,
                m.model_snapshot, c.title AS conversation_title,
                g.name AS project_name,
                (SELECT r.tool_calls FROM ai_agent_runs r WHERE r.task_id = l.agent_task_id) AS tool_calls
         FROM ai_model_call_logs l
         LEFT JOIN ai_chat_messages m ON m.id = l.message_id AND m.role = 'assistant' AND m.conversation_id = l.conversation_id
         LEFT JOIN ai_chat_conversations c ON c.id = l.conversation_id
         LEFT JOIN ai_chat_groups g ON g.id = COALESCE(l.project_group_id, c.group_id)
         WHERE (? IS NULL OR l.created_at >= ?) AND (? IS NULL OR l.created_at < ?)
         ORDER BY l.created_at DESC",
    )
    .bind((MAX_RESPONSE_PREVIEW_CHARS + 1) as i64)
    .bind(&cutoff)
    .bind(&cutoff)
    .bind(&until)
    .bind(&until)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    for row in http_rows {
        let created_at: String = row.try_get("created_at").map_err(db_err)?;
        let input = row
            .try_get::<Option<i64>, _>("input_tokens")
            .ok()
            .flatten()
            .map(|v| v.max(0) as f64);
        let output = row
            .try_get::<Option<i64>, _>("output_tokens")
            .ok()
            .flatten()
            .map(|v| v.max(0) as f64);
        let ttft = row
            .try_get::<Option<i64>, _>("first_token_ms")
            .ok()
            .flatten()
            .and_then(|v| u32::try_from(v.max(0)).ok());
        let dur = row
            .try_get::<Option<i64>, _>("total_duration_ms")
            .ok()
            .flatten()
            .and_then(|v| u32::try_from(v.max(0)).ok());
        let body: Option<String> = row.try_get("response_body").ok().flatten();
        let status_code = row
            .try_get::<Option<i64>, _>("status_code")
            .ok()
            .flatten()
            .and_then(|v| u16::try_from(v).ok());
        let upstream_status_code = row
            .try_get::<Option<i64>, _>("upstream_status_code")
            .ok()
            .flatten()
            .and_then(|v| u16::try_from(v).ok());
        let (model_id, model_icon) = model_identity(&row);
        records.push(
            AiUsageLogItem {
                model_id,
                model_icon,
                id: row.try_get("id").map_err(db_err)?,
                request_id: row.try_get("request_id").ok().flatten(),
                source: row.try_get("source").unwrap_or_else(|_| "chat".into()),
                model_name: row
                    .try_get("model_name")
                    .unwrap_or_else(|_| "未知模型".into()),
                provider_name: row.try_get("provider_name").unwrap_or_default(),
                api_key_label: row.try_get("api_key_label").ok().flatten(),
                api_format: row.try_get("api_format").ok().flatten(),
                inbound_endpoint: row.try_get("inbound_endpoint").ok().flatten(),
                upstream_endpoint: row.try_get("upstream_endpoint").ok().flatten(),
                is_stream: row.try_get::<i64, _>("is_stream").unwrap_or(1) != 0,
                status_code,
                upstream_status_code,
                outcome: row
                    .try_get("outcome")
                    .unwrap_or_else(|_| "completed".into()),
                input_tokens: input,
                output_tokens: output,
                cache_creation_tokens: row
                    .try_get::<Option<i64>, _>("cache_creation_tokens")
                    .ok()
                    .flatten()
                    .map(|v| v.max(0) as f64),
                cache_read_tokens: row
                    .try_get::<Option<i64>, _>("cache_read_tokens")
                    .ok()
                    .flatten()
                    .map(|v| v.max(0) as f64),
                first_token_ms: ttft,
                total_duration_ms: dur,
                output_tps: compute_output_tps(output, ttft, dur),
                error_code: row.try_get("error_code").ok().flatten(),
                error_message: row.try_get("error_message").ok().flatten(),
                response_preview: preview_text(body.as_deref()),
                response_truncated: row.try_get::<i64, _>("response_truncated").unwrap_or(0) != 0,
                conversation_id: row.try_get("conversation_id").ok().flatten(),
                conversation_title: row.try_get("conversation_title").ok().flatten(),
                project_group_id: row.try_get("project_group_id").ok().flatten(),
                project_name: row.try_get("project_name").ok().flatten(),
                agent_task_id: row.try_get("agent_task_id").ok().flatten(),
                tool_calls_count: u32::try_from(
                    row.try_get::<Option<i64>, _>("tool_calls")
                        .ok()
                        .flatten()
                        .unwrap_or(0)
                        .max(0),
                )
                .unwrap_or(0),
                created_at,
                is_legacy: false,
            }
            .with_protocol_route(),
        );
    }

    // 2. Historical assistant messages not yet covered by ai_model_call_logs
    let msg_rows = sqlx::query(
        "SELECT m.id, m.conversation_id, m.status, m.generation_kind, substr(m.content, 1, ?) AS content,
                m.model_snapshot, m.input_tokens, m.output_tokens, m.tool_calls_json,
                m.agent_task_id, m.agent_failure_code, m.agent_failure_message, m.created_at,
                c.title AS conversation_title, c.group_id,
                g.name AS project_name
         FROM ai_chat_messages m
         LEFT JOIN ai_chat_conversations c ON c.id = m.conversation_id
         LEFT JOIN ai_chat_groups g ON g.id = c.group_id
         WHERE m.role = 'assistant'
           AND (? IS NULL OR m.created_at >= ?) AND (? IS NULL OR m.created_at < ?)
           AND NOT EXISTS (SELECT 1 FROM ai_model_call_logs l WHERE l.message_id = m.id)
         ORDER BY m.created_at DESC",
    )
    .bind((MAX_RESPONSE_PREVIEW_CHARS + 1) as i64)
    .bind(&cutoff)
    .bind(&cutoff)
    .bind(&until)
    .bind(&until)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    for row in msg_rows {
        let id: String = row.try_get("id").map_err(db_err)?;
        let snapshot: Option<String> = row.try_get("model_snapshot").ok().flatten();
        let (model_name, provider_name, api_key_label, api_format) =
            parse_model_snapshot(snapshot.as_deref());
        let gen_kind: String = row
            .try_get("generation_kind")
            .unwrap_or_else(|_| "chat".into());
        let agent_task_id: Option<String> = row.try_get("agent_task_id").ok().flatten();
        let source = if agent_task_id.is_some() {
            "agent"
        } else {
            match gen_kind.as_str() {
                "imageGeneration" => "image",
                "translation" => "translation",
                _ => "chat",
            }
        }
        .to_string();
        let tool_json: Option<String> = row.try_get("tool_calls_json").ok().flatten();
        let (tool_calls_count, _) = parse_tool_calls_count_and_names(tool_json.as_deref());
        let content: String = row.try_get("content").unwrap_or_default();
        let status: String = row.try_get("status").unwrap_or_else(|_| "completed".into());
        let input = row
            .try_get::<Option<i64>, _>("input_tokens")
            .ok()
            .flatten()
            .map(|v| v.max(0) as f64);
        let output = row
            .try_get::<Option<i64>, _>("output_tokens")
            .ok()
            .flatten()
            .map(|v| v.max(0) as f64);
        let failure_code: Option<String> = row.try_get("agent_failure_code").ok().flatten();
        let failure_msg: Option<String> = row.try_get("agent_failure_message").ok().flatten();

        let (model_id, model_icon) = model_identity(&row);
        records.push(AiUsageLogItem {
            model_id,
            model_icon,
            id,
            request_id: agent_task_id.clone(),
            source,
            model_name,
            provider_name,
            api_key_label,
            api_format,
            inbound_endpoint: None,
            upstream_endpoint: None,
            is_stream: gen_kind != "imageGeneration",
            status_code: None,
            upstream_status_code: None,
            outcome: status,
            input_tokens: input,
            output_tokens: output,
            cache_creation_tokens: None,
            cache_read_tokens: None,
            first_token_ms: None,
            total_duration_ms: None,
            output_tps: None,
            error_code: failure_code,
            error_message: failure_msg,
            response_preview: preview_text(Some(&content)),
            response_truncated: content.chars().count() > MAX_RESPONSE_PREVIEW_CHARS,
            conversation_id: row.try_get("conversation_id").ok().flatten(),
            conversation_title: row.try_get("conversation_title").ok().flatten(),
            project_group_id: row.try_get("group_id").ok().flatten(),
            project_name: row.try_get("project_name").ok().flatten(),
            agent_task_id,
            tool_calls_count,
            created_at: row.try_get("created_at").map_err(db_err)?,
            is_legacy: true,
        });
    }

    // Apply filters
    records.retain(|item| {
        if let Some(target_model) = model_filter
            && item.model_name != target_model
        {
            return false;
        }
        if !matches_project_filter(item.project_group_id.as_deref(), project_filter) {
            return false;
        }
        if let Some(target_outcome) = outcome_filter
            && item.outcome != target_outcome
        {
            return false;
        }
        if !status_matches_class(item.status_code, status_class) {
            return false;
        }
        if let Some(ref q) = search {
            let haystack = format!(
                "{} {} {} {} {} {} {} {} {} {}",
                item.id,
                item.inbound_endpoint.as_deref().unwrap_or(""),
                item.upstream_endpoint.as_deref().unwrap_or(""),
                item.model_name,
                item.provider_name,
                item.conversation_title.as_deref().unwrap_or(""),
                item.project_name.as_deref().unwrap_or(""),
                item.error_code.as_deref().unwrap_or(""),
                item.response_preview.as_deref().unwrap_or(""),
                item.request_id.as_deref().unwrap_or(""),
            )
            .to_lowercase();
            if !haystack.contains(q.as_str()) {
                return false;
            }
        }
        true
    });

    // Sort
    let sort_by = query.sort_by.unwrap_or_default();
    let sort_dir = query.sort_dir.unwrap_or_default();
    records.sort_by(|a, b| {
        let ord = match sort_by {
            AiUsageLogSortBy::CreatedAt => a.created_at.cmp(&b.created_at),
            AiUsageLogSortBy::ModelName => a.model_name.cmp(&b.model_name),
            AiUsageLogSortBy::TotalTokens => {
                let ta = a.input_tokens.unwrap_or(0.0) + a.output_tokens.unwrap_or(0.0);
                let tb = b.input_tokens.unwrap_or(0.0) + b.output_tokens.unwrap_or(0.0);
                ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
            }
            AiUsageLogSortBy::TotalDurationMs => a
                .total_duration_ms
                .unwrap_or(0)
                .cmp(&b.total_duration_ms.unwrap_or(0)),
        };
        match sort_dir {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        }
    });

    let total = u32::try_from(records.len()).unwrap_or(0);
    let offset = usize::try_from((page - 1).saturating_mul(page_size)).unwrap_or(0);
    let limit = usize::try_from(page_size).unwrap_or(DEFAULT_PAGE_SIZE as usize);
    let items = records.into_iter().skip(offset).take(limit).collect();

    Ok(AiUsageLogPage {
        items,
        total,
        page,
        page_size,
    })
}

pub async fn get_usage_log_detail(
    pool: &SqlitePool,
    id: &str,
    is_legacy: bool,
) -> AppResult<AiUsageLogDetail> {
    if id.trim().is_empty() {
        return Err(AppErrorDto::new(
            "ai.analytics_invalid_id",
            "日志 ID 不能为空",
        ));
    }

    if !is_legacy {
        let row = sqlx::query(
            "SELECT l.id, l.request_id, l.source, l.conversation_id, l.message_id, l.agent_task_id,
                    l.project_group_id, l.provider_name, l.api_format, l.model_name, l.api_key_label,
                    l.is_stream, l.inbound_endpoint, l.upstream_endpoint, l.status_code,
                    l.upstream_status_code, l.outcome, l.input_tokens, l.output_tokens,
                    l.cache_creation_tokens, l.cache_read_tokens, l.first_token_ms, l.total_duration_ms,
                    l.error_code, l.error_message, l.response_body, l.response_truncated, l.created_at,
                    m.model_snapshot, m.content AS message_content, m.tool_calls_json,
                    c.title AS conversation_title, g.name AS project_name,
                    (SELECT r.tool_calls FROM ai_agent_runs r WHERE r.task_id = l.agent_task_id) AS tool_calls
             FROM ai_model_call_logs l
             LEFT JOIN ai_chat_messages m ON m.id = l.message_id AND m.role = 'assistant' AND m.conversation_id = l.conversation_id
             LEFT JOIN ai_chat_conversations c ON c.id = l.conversation_id
             LEFT JOIN ai_chat_groups g ON g.id = COALESCE(l.project_group_id, c.group_id)
             WHERE l.id = ?",
        )
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(db_err)?
        .ok_or_else(|| AppErrorDto::new("ai.analytics_not_found", "未找到对应的调用记录"))?;
        let input = row
            .try_get::<Option<i64>, _>("input_tokens")
            .ok()
            .flatten()
            .map(|v| v.max(0) as f64);
        let output = row
            .try_get::<Option<i64>, _>("output_tokens")
            .ok()
            .flatten()
            .map(|v| v.max(0) as f64);
        let ttft = row
            .try_get::<Option<i64>, _>("first_token_ms")
            .ok()
            .flatten()
            .and_then(|v| u32::try_from(v.max(0)).ok());
        let dur = row
            .try_get::<Option<i64>, _>("total_duration_ms")
            .ok()
            .flatten()
            .and_then(|v| u32::try_from(v.max(0)).ok());
        let body: Option<String> = row.try_get("response_body").ok().flatten();
        let err_msg: Option<String> = row.try_get("error_message").ok().flatten();
        let agent_task_id: Option<String> = row.try_get("agent_task_id").ok().flatten();
        let tool_json: Option<String> = row.try_get("tool_calls_json").map_err(db_err)?;
        let (_, mut names) = parse_tool_calls_count_and_names(tool_json.as_deref());
        names.sort();
        names.dedup();
        let tool_names = if !names.is_empty() {
            names
        } else if let Some(ref tid) = agent_task_id {
            sqlx::query_scalar::<_, String>(
                "SELECT DISTINCT name FROM ai_agent_operations WHERE task_id = ? ORDER BY name",
            )
            .bind(tid)
            .fetch_all(pool)
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let (model_id, model_icon) = model_identity(&row);
        let item = AiUsageLogItem {
            model_id,
            model_icon,
            id: row.try_get("id").map_err(db_err)?,
            request_id: row.try_get("request_id").ok().flatten(),
            source: row.try_get("source").unwrap_or_else(|_| "chat".into()),
            model_name: row
                .try_get("model_name")
                .unwrap_or_else(|_| "未知模型".into()),
            provider_name: row.try_get("provider_name").unwrap_or_default(),
            api_key_label: row.try_get("api_key_label").ok().flatten(),
            api_format: row.try_get("api_format").ok().flatten(),
            inbound_endpoint: row.try_get("inbound_endpoint").ok().flatten(),
            upstream_endpoint: row.try_get("upstream_endpoint").ok().flatten(),
            is_stream: row.try_get::<i64, _>("is_stream").unwrap_or(1) != 0,
            status_code: row
                .try_get::<Option<i64>, _>("status_code")
                .ok()
                .flatten()
                .and_then(|v| u16::try_from(v).ok()),
            upstream_status_code: row
                .try_get::<Option<i64>, _>("upstream_status_code")
                .ok()
                .flatten()
                .and_then(|v| u16::try_from(v).ok()),
            outcome: row
                .try_get("outcome")
                .unwrap_or_else(|_| "completed".into()),
            input_tokens: input,
            output_tokens: output,
            cache_creation_tokens: row
                .try_get::<Option<i64>, _>("cache_creation_tokens")
                .ok()
                .flatten()
                .map(|v| v.max(0) as f64),
            cache_read_tokens: row
                .try_get::<Option<i64>, _>("cache_read_tokens")
                .ok()
                .flatten()
                .map(|v| v.max(0) as f64),
            first_token_ms: ttft,
            total_duration_ms: dur,
            output_tps: compute_output_tps(output, ttft, dur),
            error_code: row.try_get("error_code").ok().flatten(),
            error_message: err_msg.clone(),
            response_preview: preview_text(body.as_deref()),
            response_truncated: row.try_get::<i64, _>("response_truncated").unwrap_or(0) != 0,
            conversation_id: row.try_get("conversation_id").ok().flatten(),
            conversation_title: row.try_get("conversation_title").ok().flatten(),
            project_group_id: row.try_get("project_group_id").ok().flatten(),
            project_name: row.try_get("project_name").ok().flatten(),
            agent_task_id,
            tool_calls_count: u32::try_from(
                row.try_get::<Option<i64>, _>("tool_calls")
                    .ok()
                    .flatten()
                    .unwrap_or(0)
                    .max(0),
            )
            .unwrap_or(0),
            created_at: row.try_get("created_at").map_err(db_err)?,
            is_legacy: false,
        }
        .with_protocol_route();
        return Ok(AiUsageLogDetail {
            message_content: row.try_get("message_content").map_err(db_err)?,
            item,
            response_body: body,
            tool_names,
            failure_message: err_msg,
        });
    }

    let row = sqlx::query(
        "SELECT m.id, m.conversation_id, m.status, m.generation_kind, m.content,
                m.model_snapshot, m.input_tokens, m.output_tokens, m.tool_calls_json,
                m.agent_task_id, m.agent_failure_code, m.agent_failure_message, m.created_at,
                c.title AS conversation_title, c.group_id, g.name AS project_name
         FROM ai_chat_messages m
         LEFT JOIN ai_chat_conversations c ON c.id = m.conversation_id
         LEFT JOIN ai_chat_groups g ON g.id = c.group_id
         WHERE m.id = ? AND m.role = 'assistant'
           AND NOT EXISTS (SELECT 1 FROM ai_model_call_logs l WHERE l.message_id = m.id)",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_err)?
    .ok_or_else(|| AppErrorDto::new("ai.analytics_not_found", "未找到对应的调用记录"))?;

    let snapshot: Option<String> = row.try_get("model_snapshot").ok().flatten();
    let (model_name, provider_name, api_key_label, api_format) =
        parse_model_snapshot(snapshot.as_deref());
    let gen_kind: String = row
        .try_get("generation_kind")
        .unwrap_or_else(|_| "chat".into());
    let agent_task_id: Option<String> = row.try_get("agent_task_id").ok().flatten();
    let source = if agent_task_id.is_some() {
        "agent"
    } else {
        match gen_kind.as_str() {
            "imageGeneration" => "image",
            "translation" => "translation",
            _ => "chat",
        }
    }
    .to_string();
    let tool_json: Option<String> = row.try_get("tool_calls_json").ok().flatten();
    let (tool_calls_count, tool_names) = parse_tool_calls_count_and_names(tool_json.as_deref());
    let content: String = row.try_get("content").unwrap_or_default();
    let (bounded_body, truncated) = truncate_utf8(&content, MAX_STORED_RESPONSE_BODY_BYTES);
    let failure_code: Option<String> = row.try_get("agent_failure_code").ok().flatten();
    let failure_msg: Option<String> = row.try_get("agent_failure_message").ok().flatten();

    let (model_id, model_icon) = model_identity(&row);
    Ok(AiUsageLogDetail {
        item: AiUsageLogItem {
            model_id,
            model_icon,
            id: row.try_get("id").map_err(db_err)?,
            request_id: agent_task_id.clone(),
            source,
            model_name,
            provider_name,
            api_key_label,
            api_format,
            inbound_endpoint: None,
            upstream_endpoint: None,
            is_stream: gen_kind != "imageGeneration",
            status_code: None,
            upstream_status_code: None,
            outcome: row.try_get("status").unwrap_or_else(|_| "completed".into()),
            input_tokens: row
                .try_get::<Option<i64>, _>("input_tokens")
                .ok()
                .flatten()
                .map(|v| v.max(0) as f64),
            output_tokens: row
                .try_get::<Option<i64>, _>("output_tokens")
                .ok()
                .flatten()
                .map(|v| v.max(0) as f64),
            cache_creation_tokens: None,
            cache_read_tokens: None,
            first_token_ms: None,
            total_duration_ms: None,
            output_tps: None,
            error_code: failure_code,
            error_message: failure_msg.clone(),
            response_preview: preview_text(Some(&content)),
            response_truncated: truncated,
            conversation_id: row.try_get("conversation_id").ok().flatten(),
            conversation_title: row.try_get("conversation_title").ok().flatten(),
            project_group_id: row.try_get("group_id").ok().flatten(),
            project_name: row.try_get("project_name").ok().flatten(),
            agent_task_id,
            tool_calls_count,
            created_at: row.try_get("created_at").map_err(db_err)?,
            is_legacy: true,
        },
        message_content: bounded_body,
        response_body: None,
        tool_names,
        failure_message: failure_msg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn setup_pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrations");
        pool
    }

    fn custom(start: &str, end: &str) -> AiUsageRange {
        AiUsageRange::Custom {
            start: start.into(),
            end: end.into(),
        }
    }

    #[test]
    fn custom_usage_validates_local_calendar_dates() {
        let now = Utc::now();
        for range in [
            custom("2026-02-29", "2026-03-01"),
            custom("2026-01-02", "2026-01-01"),
            custom("", "2026-01-01"),
        ] {
            assert!(range.window(now).is_err());
        }
        let window = custom("2024-03-09", "2024-03-10").window(now).unwrap();
        assert!(!window.by_hour);
        assert_eq!(
            window
                .start
                .unwrap()
                .with_timezone(&Local)
                .format("%F %T")
                .to_string(),
            "2024-03-09 00:00:00"
        );
        assert_eq!(
            window
                .end
                .unwrap()
                .with_timezone(&Local)
                .format("%F %T")
                .to_string(),
            "2024-03-11 00:00:00"
        );
        assert!(AiUsageRange::All.window(now).unwrap().start.is_none());
    }

    #[tokio::test]
    async fn custom_usage_scopes_logs_legacy_messages_and_runs_to_the_same_local_day() {
        let pool = setup_pool().await;
        let range: AiUsageRange =
            serde_json::from_str(r#"{"custom":{"start":"2024-02-29","end":"2024-02-29"}}"#)
                .unwrap();
        let window = range.window(Utc::now()).unwrap();
        assert!(window.by_hour);
        let start = window.start.unwrap();
        let end = window.end.unwrap();
        let before = start - Duration::milliseconds(1);
        let last = end - Duration::milliseconds(1);
        for (id, time) in [
            ("before", before),
            ("first", start),
            ("last", last),
            ("excluded", end),
        ] {
            record_model_call_log(
                &pool,
                &NewModelCallLog {
                    id: id.into(),
                    source: "chat".into(),
                    model_name: "Test".into(),
                    outcome: "completed".into(),
                    input_tokens: Some(10),
                    first_token_ms: Some(0),
                    created_at: time.to_rfc3339(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }
        sqlx::query("INSERT INTO ai_chat_conversations(id,title,created_at,updated_at) VALUES('c','Test',?1,?1),('outside','Old',?1,?1)")
            .bind(before.to_rfc3339()).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,status,content,agent_task_id,created_at,updated_at) VALUES
            ('u','c',0,'user','completed','hi',NULL,?1,?1),
            ('in','c',1,'assistant','completed','ok','t',?1,?1),
            ('out','c',2,'assistant','failed','no','later',?2,?2)")
            .bind(start.to_rfc3339()).bind(end.to_rfc3339()).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_agent_runs(task_id,thread_id,assistant_id,user_id,options,model_calls,tool_calls,created_at) VALUES
            ('t','c','in','u','{}',3,2,?),('later','c','out','u','{}',9,7,?)")
            .bind(start.timestamp()).bind(end.timestamp()).execute(&pool).await.unwrap();
        let result = get_usage_analytics(
            &pool,
            AiUsageQuery {
                range: range.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(result.summary.agent_runs, 1);
        assert_eq!(result.summary.model_calls, 5);
        assert_eq!(result.summary.tool_calls, 2);
        assert_eq!(result.summary.conversation_count, 1);
        assert_eq!(result.project_shares[0].messages, 2);
        assert_eq!(result.summary.total_input_tokens, 20.0);
        assert_eq!(result.activity.len(), 2);
        assert_eq!(result.activity[0].bucket, "2024-02-29 00:00");
        assert_eq!(result.activity[0].success_rate, Some(100.0));
        assert_eq!(result.activity[0].model_calls, 4);
        assert_eq!(result.activity[0].tool_calls, 2);
        assert_eq!(result.activity[0].rpm, Some(4.0));
        assert_eq!(result.activity[1].success_rate, None);
        assert_eq!(result.trend[0].avg_first_token_ms, Some(0.0));
        let logs = list_usage_logs(
            &pool,
            AiUsageLogQuery {
                range,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(logs.total, 3);
        assert!(
            logs.items.iter().all(
                |row| row.created_at >= start.to_rfc3339() && row.created_at < end.to_rfc3339()
            )
        );
    }

    #[tokio::test]
    async fn cancelled_agent_calls_keep_unknown_usage_and_count_reported_tokens_once() {
        let pool = setup_pool().await;
        let target = NewModelCallLog {
            model_name: "Test".into(),
            ..Default::default()
        };
        for payload in [
            serde_json::json!({"slot":0,"summary":false,"durationMs":35,"error":"ai.cancelled"}),
            serde_json::json!({"slot":0,"summary":false,"durationMs":60,"error":"ai.cancelled",
                "status":200,"input":1315,"output":44,"cacheRead":1024,"cacheCreation":0}),
        ] {
            let entry = target.agent_call(serde_json::from_value(payload).unwrap());
            record_model_call_log(&pool, &entry).await.unwrap();
        }
        let usage = get_usage_analytics(&pool, AiUsageQuery::default())
            .await
            .unwrap();
        assert_eq!(usage.summary.agent_model_calls, 2);
        assert_eq!(usage.summary.total_input_tokens, 1315.0);
        assert_eq!(usage.summary.total_output_tokens, 44.0);
        assert_eq!(usage.summary.total_cache_read_tokens, 1024.0);
        let logs = list_usage_logs(&pool, AiUsageLogQuery::default())
            .await
            .unwrap();
        assert_eq!(logs.total, 2);
        assert!(logs.items.iter().all(|row| row.outcome == "cancelled"));
        let pending = logs
            .items
            .iter()
            .find(|row| row.status_code.is_none())
            .unwrap();
        assert_eq!((pending.input_tokens, pending.output_tokens), (None, None));
        let received = logs
            .items
            .iter()
            .find(|row| row.status_code == Some(200))
            .unwrap();
        assert_eq!(
            (received.input_tokens, received.output_tokens),
            (Some(1315.0), Some(44.0))
        );
        assert_eq!(received.cache_creation_tokens, Some(0.0));
    }

    #[tokio::test]
    async fn older_http_records_expand_only_the_protocol_route_and_keep_measured_values() {
        let pool = setup_pool().await;
        record_model_call_log(
            &pool,
            &NewModelCallLog {
                id: "old".into(),
                source: "chat",
                model_name: "Alias".into(),
                api_format: Some("responses".into()),
                upstream_endpoint: Some("/responses".into()),
                outcome: "completed",
                status_code: Some(200),
                output_tokens: Some(45),
                first_token_ms: Some(75),
                total_duration_ms: Some(1575),
                created_at: Utc::now().to_rfc3339(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let page = list_usage_logs(
            &pool,
            AiUsageLogQuery {
                search: Some("/v1/responses".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(page.total, 1);
        let detail = get_usage_log_detail(&pool, "old", false).await.unwrap();
        for row in [&page.items[0], &detail.item] {
            assert_eq!(row.inbound_endpoint.as_deref(), Some("/v1/responses"));
            assert_eq!(row.upstream_endpoint.as_deref(), Some("/v1/responses"));
            assert_eq!(row.upstream_status_code, Some(200));
            assert_eq!(row.output_tps, Some(30.0));
        }
    }

    #[tokio::test]
    async fn cache_rate_only_counts_inputs_with_reported_reads() {
        let pool = setup_pool().await;
        let now = Utc::now().to_rfc3339();
        for (id, format, input, read, creation) in [
            ("read", "responses", 100, Some(96), None),
            ("write", "anthropicMessages", 50, None, Some(50)),
            ("plain", "chatCompletions", 100, None, None),
        ] {
            record_model_call_log(
                &pool,
                &NewModelCallLog {
                    id: id.into(),
                    source: "chat",
                    api_format: Some(format.into()),
                    input_tokens: Some(input),
                    cache_read_tokens: read,
                    cache_creation_tokens: creation,
                    outcome: "completed",
                    created_at: now.clone(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }
        let usage = get_usage_analytics(&pool, AiUsageQuery::default())
            .await
            .unwrap();
        assert_eq!(usage.trend.len(), 1);
        let point = &usage.trend[0];
        assert_eq!(point.cache_hit_rate, Some(96.0));
        assert_eq!(point.cache_creation_tokens, Some(50.0));
        assert_eq!(point.cache_read_tokens, Some(96.0));
        assert_eq!(point.input_tokens, 300.0);
        assert_eq!(usage.summary.total_input_tokens, 300.0);
        assert_eq!(usage.model_shares[0].input_tokens, 300.0);
        let detail = get_usage_log_detail(&pool, "write", false).await.unwrap();
        assert_eq!(detail.item.input_tokens, Some(50.0));
    }

    #[tokio::test]
    async fn cache_rate_weights_valid_pairs_including_explicit_zero() {
        let pool = setup_pool().await;
        let now = Utc::now().to_rfc3339();
        for (id, format, input, read, creation) in [
            ("warm", "responses", Some(900), 880, None),
            ("mixed", "anthropicMessages", Some(20), 60, Some(10)),
            ("cold", "chatCompletions", Some(10), 0, None),
            ("missing", "responses", None, 700, None),
            ("inconsistent", "responses", Some(50), 51, None),
        ] {
            record_model_call_log(
                &pool,
                &NewModelCallLog {
                    id: id.into(),
                    source: "chat",
                    api_format: Some(format.into()),
                    input_tokens: input,
                    cache_read_tokens: Some(read),
                    cache_creation_tokens: creation,
                    outcome: "completed",
                    created_at: now.clone(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        }
        let usage = get_usage_analytics(&pool, AiUsageQuery::default())
            .await
            .unwrap();
        let point = &usage.trend[0];
        assert_eq!(point.cache_hit_rate, Some(94.0));
        assert_eq!(point.input_tokens, 1050.0);
        assert_eq!(point.cache_read_tokens, Some(1691.0));
    }

    #[tokio::test]
    async fn preserves_sparse_rates_and_provider_cache_semantics() {
        let pool = setup_pool().await;
        let now = Utc::now();
        for (days, format, input, read, creation, hit_rate) in [
            (7, "unknown", 12, Some(6), None, None),
            (6, "responses", 12, Some(13), None, None),
            (5, "responses", 0, Some(0), Some(0), None),
            (4, "anthropicMessages", 0, Some(12), None, Some(100.0)),
            (3, "chatCompletions", 12, Some(6), None, Some(50.0)),
            (2, "anthropicMessages", 3, Some(6), Some(3), Some(50.0)),
            (1, "responses", 12, Some(0), None, Some(0.0)),
            (0, "responses", 12, None, None, None),
        ] {
            record_model_call_log(
                &pool,
                &NewModelCallLog {
                    id: format!("request-{days}"),
                    source: "chat",
                    api_format: Some(format.into()),
                    input_tokens: Some(input),
                    cache_read_tokens: read,
                    cache_creation_tokens: creation,
                    outcome: "completed",
                    created_at: (now - Duration::days(days)).to_rfc3339(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let data = get_usage_analytics(&pool, AiUsageQuery::default())
                .await
                .unwrap();
            let point = data.trend.last().unwrap();
            assert_eq!(point.cache_hit_rate, hit_rate);
            assert_eq!(point.cache_creation_tokens, creation.map(|v| v as f64));
            assert_eq!(point.cache_read_tokens, read.map(|v| v as f64));
        }
        let data = get_usage_analytics(&pool, AiUsageQuery::default())
            .await
            .unwrap();
        assert!(data.summary.rpm.is_some_and(|r| r > 0.0 && r < 0.01));
        assert!(data.summary.tpm.is_some_and(|r| r > 0.0 && r < 0.01));
    }

    #[tokio::test]
    async fn aggregates_existing_and_http_log_records_without_double_counting() {
        let pool = setup_pool().await;
        let now = Utc::now().to_rfc3339();
        let now_unix = Utc::now().timestamp();

        sqlx::query("INSERT INTO ai_chat_groups(id, name, sort_order, created_at, updated_at, project_directory) VALUES('g1', '工具箱项目', 0, ?, ?, 'D:/proj')")
            .bind(&now).bind(&now).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_chat_conversations(id, group_id, title, title_source, created_at, updated_at) VALUES('c1', 'g1', '调试概览', 'manual', ?, ?)")
            .bind(&now).bind(&now).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_chat_messages(id, conversation_id, sequence, role, status, content, created_at, updated_at) VALUES('u1', 'c1', 0, 'user', 'completed', 'hi', ?, ?)")
            .bind(&now).bind(&now).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_chat_messages(id, conversation_id, sequence, role, status, content, model_snapshot, input_tokens, output_tokens, agent_task_id, tool_calls_json, created_at, updated_at) VALUES('a1', 'c1', 1, 'assistant', 'completed', 'ok', ?, 1200, 300, 't1', ?, ?, ?)")
            .bind(r#"{"displayName":"GPT-Test","modelId":"gpt-4o","icon":{"source":"lobe","value":"OpenAI"},"providerName":"OpenAI","apiKeyLabel":"主力 Key","config":{"apiFormat":"responses"}}"#)
            .bind(r#"[{"name":"read_file"}]"#)
            .bind(&now).bind(&now).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_agent_runs(task_id, thread_id, assistant_id, user_id, options, model_calls, tool_calls, created_at) VALUES('t1', 'c1', 'a1', 'u1', '{}', 2, 1, ?)")
            .bind(now_unix).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_agent_model_usage(task_id, step, is_summary, outcome, input_tokens, output_tokens) VALUES('t1', 1, 0, 'completed', 1000, 200), ('t1', 2, 1, 'completed', 200, 100)")
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO ai_agent_operations(task_id, call_id, name, arguments, receipt) VALUES('t1', 'call-1', 'read_file', '{}', '{\"ok\":true}')")
            .execute(&pool).await.unwrap();

        record_model_call_log(
            &pool,
            &NewModelCallLog {
                id: "log-1".into(),
                request_id: Some("req-1".into()),
                source: "agent",
                conversation_id: Some("c1".into()),
                message_id: Some("a1".into()),
                agent_task_id: Some("t1".into()),
                project_group_id: Some("g1".into()),
                provider_name: "OpenAI".into(),
                api_format: Some("responses".into()),
                model_name: "GPT-Test".into(),
                api_key_label: Some("主力 Key".into()),
                is_stream: true,
                inbound_endpoint: Some("/v1/chat/completions".into()),
                upstream_endpoint: Some("/v1/responses".into()),
                status_code: Some(200),
                upstream_status_code: Some(200),
                outcome: "completed",
                input_tokens: Some(1200),
                output_tokens: Some(300),
                cache_creation_tokens: Some(100),
                cache_read_tokens: Some(400),
                first_token_ms: Some(520),
                total_duration_ms: Some(2520),
                error_code: None,
                error_message: None,
                response_body: Some("{\"status\":\"completed\"}".into()),
                created_at: now.clone(),
            },
        )
        .await
        .unwrap();

        let analytics = get_usage_analytics(
            &pool,
            AiUsageQuery {
                range: AiUsageRange::Days30,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(
            analytics.model_shares[0].model_id.as_deref(),
            Some("gpt-4o")
        );
        assert_eq!(
            analytics.model_shares[0].model_icon.as_ref().unwrap().value,
            "OpenAI"
        );
        assert_eq!(analytics.summary.agent_runs, 1);
        assert_eq!(analytics.summary.model_calls, 2);
        assert_eq!(analytics.summary.agent_success_rate, Some(100.0));
        assert_eq!(analytics.summary.tool_calls, 1);
        assert_eq!(analytics.tool_ranking.len(), 1);
        assert_eq!(analytics.tool_ranking[0].tool_name, "read");
        assert_eq!(analytics.tool_ranking[0].calls, 1);
        assert_eq!(analytics.summary.total_input_tokens, 1200.0);
        assert_eq!(analytics.summary.total_output_tokens, 300.0);
        assert_eq!(analytics.summary.avg_first_token_ms, Some(520.0));
        assert!(analytics.has_http_logs);

        let page = list_usage_logs(
            &pool,
            AiUsageLogQuery {
                range: AiUsageRange::Days30,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].status_code, Some(200));
        assert_eq!(page.items[0].output_tps, Some(150.0));
        for (search, status, total) in [
            ("log-1", "200", 1),
            ("REQ-1", "2xx", 1),
            ("/v1/responses", "200", 1),
            ("/chat/completions", "200", 1),
            ("log-1", "429", 0),
        ] {
            let filtered = list_usage_logs(
                &pool,
                AiUsageLogQuery {
                    search: Some(search.into()),
                    status_class: Some(status.into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(filtered.total, total);
        }

        for id in ["u1", "a1"] {
            assert!(get_usage_log_detail(&pool, id, true).await.is_err());
        }
        let detail = get_usage_log_detail(&pool, "log-1", false).await.unwrap();
        assert_eq!(
            detail.response_body.as_deref(),
            Some("{\"status\":\"completed\"}")
        );
        assert_eq!(detail.tool_names, vec!["read_file".to_string()]);
        assert_eq!(detail.message_content.as_deref(), Some("ok"));
        assert_eq!(detail.item.model_id.as_deref(), Some("gpt-4o"));
        assert_eq!(detail.item.model_icon.as_ref().unwrap().value, "OpenAI");

        sqlx::query("INSERT INTO ai_chat_messages(id, conversation_id, sequence, role, status, content, input_tokens, output_tokens, created_at, updated_at) VALUES('a2', 'c1', 2, 'assistant', 'completed', 'ok', 7, 5, ?, ?), ('a3', 'c1', 3, 'assistant', 'completed', 'ok', 3, 1, ?, ?)")
            .bind(&now).bind(&now).bind(&now).bind(&now).execute(&pool).await.unwrap();
        record_model_call_log(
            &pool,
            &NewModelCallLog {
                id: "log-2".into(),
                source: "chat",
                conversation_id: Some("c1".into()),
                message_id: Some("a2".into()),
                model_name: "B".into(),
                outcome: "completed",
                input_tokens: Some(7),
                output_tokens: Some(5),
                created_at: now.clone(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let mixed = get_usage_analytics(
            &pool,
            AiUsageQuery {
                project_group_id: Some("g1".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let legacy = get_usage_log_detail(&pool, "a3", true).await.unwrap();
        assert!(legacy.item.upstream_endpoint.is_none());
        assert!(legacy.item.status_code.is_none());
        assert_eq!(legacy.message_content.as_deref(), Some("ok"));
        assert!(legacy.response_body.is_none());
        assert!(get_usage_log_detail(&pool, "a3", false).await.is_err());
        assert_eq!(mixed.summary.model_calls, 4);
        assert_eq!(mixed.summary.chat_model_calls, 2);
        assert_eq!(mixed.summary.total_input_tokens, 1210.0);
        assert_eq!(mixed.trend[0].cache_hit_rate, Some(33.3));
        assert_eq!(mixed.summary.total_output_tokens, 306.0);
        let model = get_usage_analytics(
            &pool,
            AiUsageQuery {
                model: Some("B".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(model.summary.model_calls, 1);
        assert_eq!(model.summary.total_input_tokens, 7.0);

        let timeline = serde_json::json!([
            {"name":"execute","status":"completed"},
            {"name":"run_script","status":"failed"},
            {"name":"sandbox.change"},
            {"name":"read_evidence"},
            {"name":"selected_mcp","mcpTool":{"serviceName":"Docs","toolName":"search"},"status":"completed"},
            {"name":"skills","arguments":{"request":{"action":"activate","id":"user/docs"}}},
            {"name":"skills","arguments":{"request":{"action":"browse","id":"user/docs"}}}
        ]);
        sqlx::query("UPDATE ai_chat_messages SET tool_calls_json=? WHERE id='a1'")
            .bind(timeline.to_string())
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            r#"INSERT INTO ai_agent_operations(task_id,call_id,name,arguments,receipt) VALUES
             ('t1','o2','sandbox.origin','{}','["ok",false]'),
             ('t1','o3','skills.activation','{"skillId":"user/docs"}','["ok",false]')"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        let ranks = get_usage_analytics(&pool, AiUsageQuery::default())
            .await
            .unwrap();
        assert_eq!(ranks.tool_ranking.len(), 1);
        let top = &ranks.tool_ranking[0];
        assert_eq!(
            (top.tool_name.as_str(), top.calls, top.failed),
            ("bash", 2, 1)
        );
        assert_eq!(ranks.mcp_tool_ranking.len(), 1);
        assert_eq!(ranks.mcp_tool_ranking[0].tool_name, "Docs / search");
        assert_eq!(ranks.skill_ranking.len(), 1);
        assert_eq!(ranks.skill_ranking[0].tool_name, "user/docs");
        assert_eq!(ranks.skill_ranking[0].calls, 1);
        assert_eq!(ranks.skill_ranking[0].completed, 1);
    }
}
