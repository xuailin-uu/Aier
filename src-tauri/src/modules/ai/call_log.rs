use super::analytics::NewModelCallLog;
use super::domain::{AiApiFormat, AiModel, OAuthService};
use crate::error::AppErrorDto;
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;

pub(super) fn protocol_endpoint(format: AiApiFormat) -> &'static str {
    match format {
        AiApiFormat::Responses => "/v1/responses",
        AiApiFormat::ChatCompletions => "/v1/chat/completions",
        AiApiFormat::AnthropicMessages => "/v1/messages",
        AiApiFormat::Gemini => "/v1beta/models/:streamGenerateContent",
    }
}

// Only publish the protocol route. Gateway hostnames, tenant path prefixes,
// query parameters and credentials stay in the request layer.
pub(super) fn upstream_endpoint(format: AiApiFormat, oauth: Option<OAuthService>) -> &'static str {
    if oauth == Some(OAuthService::Antigravity) {
        "/v1internal:streamGenerateContent"
    } else {
        protocol_endpoint(format)
    }
}

// A slot is assigned by the host to a resolved model before launching Node.
// Never accept model, provider, URL, user text or key material from a receipt.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelCallReport {
    pub slot: usize,
    summary: bool,
    status: Option<u16>,
    pub(super) step: Option<u32>,
    pub(super) first_token_ms: Option<u32>,
    pub(super) first_reasoning_ms: Option<u32>,
    pub(super) first_tool_name_ms: Option<u32>,
    pub(super) first_tool_args_ms: Option<u32>,
    pub(super) duration_ms: u32,
    input: Option<u32>,
    output: Option<u32>,
    cache_creation: Option<u32>,
    cache_read: Option<u32>,
    reason: Option<String>,
    error: Option<String>,
    terminal: Option<ResponseTerminal>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResponseTerminal {
    event: String,
    status: String,
    reason: String,
    messages: u32,
    multiline: bool,
    incomplete_item: bool,
}

impl ResponseTerminal {
    fn projection(&self) -> serde_json::Value {
        let known = |value: &str, allowed: &[&'static str]| {
            allowed
                .iter()
                .copied()
                .find(|v| *v == value)
                .unwrap_or("other")
        };
        json!({
            "event": known(&self.event, &["response.completed", "response.incomplete", "response.failed"]),
            "status": known(&self.status, &["completed", "incomplete", "failed", "missing"]),
            "incomplete_reason": known(&self.reason, &["max_output_tokens", "content_filter", "missing"]),
            "messages": self.messages,
            "multiline": self.multiline,
            "incomplete_item": self.incomplete_item,
        })
    }
}

impl NewModelCallLog {
    pub(super) fn agent_target(
        model: &AiModel,
        format: AiApiFormat,
        oauth: Option<OAuthService>,
    ) -> Self {
        Self::chat(model, format, upstream_endpoint(format, oauth), "")
    }

    pub(super) fn agent_call(&self, report: ModelCallReport) -> Self {
        let mut entry = self.clone();
        entry.id = uuid::Uuid::new_v4().to_string();
        entry.request_id = Some(entry.id.clone());
        entry.created_at =
            (Utc::now() - chrono::Duration::milliseconds(report.duration_ms.into())).to_rfc3339();
        entry.source = if report.summary { "summary" } else { "agent" };
        entry.status_code = report.status.filter(|code| (100..=599).contains(code));
        entry.first_token_ms = report
            .first_token_ms
            .filter(|ms| *ms <= report.duration_ms)
            .map(i64::from);
        entry.input_tokens = report.input.map(i64::from);
        entry.output_tokens = report.output.map(i64::from);
        entry.cache_creation_tokens = report.cache_creation.map(i64::from);
        entry.cache_read_tokens = report.cache_read.map(i64::from);
        let reason = report.reason.as_deref();
        let error = report.error.as_deref().map(super::agent::runtime_error);
        entry.finish_with_terminal(
            i64::from(report.duration_ms),
            reason,
            error.as_ref(),
            report.terminal.as_ref(),
        );
        entry
    }

    pub(super) fn finish(
        &mut self,
        duration: i64,
        reason: Option<&str>,
        error: Option<&AppErrorDto>,
    ) {
        self.finish_with_terminal(duration, reason, error, None);
    }

    fn finish_with_terminal(
        &mut self,
        duration: i64,
        reason: Option<&str>,
        error: Option<&AppErrorDto>,
        terminal: Option<&ResponseTerminal>,
    ) {
        self.total_duration_ms = Some(duration);
        // There is one HTTP hop. Never substitute a status for transport errors.
        self.upstream_status_code = self.status_code;
        let fallback = if error.is_none() {
            match (self.status_code, reason) {
                (Some(401 | 403), _) => Some("ai.authentication_failed"),
                (Some(429), _) => Some("ai.rate_limited"),
                (Some(500..=599), _) => Some("ai.provider_unavailable"),
                (Some(300..=499), _) => Some("ai.request_rejected"),
                (_, Some("length" | "max_output_tokens" | "max_tokens")) => {
                    Some("ai.agent_output_limit")
                }
                (_, Some("content_filter")) => Some("ai.content_filtered"),
                (_, Some("incomplete")) => Some("ai.agent_incomplete_response"),
                (_, Some("missing_end")) => Some("ai.agent_missing_end"),
                _ => None,
            }
            .map(super::agent::runtime_error)
        } else {
            None
        };
        let error = error.or(fallback.as_ref());
        self.outcome = match error.map(|e| e.code.as_str()) {
            None => "completed",
            Some("ai.cancelled") => "cancelled",
            Some(_) => "failed",
        };
        self.error_code = error.map(|e| e.code.clone());
        self.error_message = error.map(|e| e.message.clone());
        let reason = reason.filter(|reason| {
            matches!(
                *reason,
                "completed"
                    | "stop"
                    | "length"
                    | "tool_calls"
                    | "tool_use"
                    | "max_tokens"
                    | "max_output_tokens"
                    | "content_filter"
                    | "incomplete"
                    | "missing_end"
                    | "end_turn"
                    | "stop_sequence"
            )
        });
        // Store the terminal response projection, never arbitrary provider errors,
        // hidden reasoning, tool arguments, or another copy of the conversation.
        self.response_body = Some(
            json!({
                "status": self.outcome,
                "http_status": self.status_code,
                "finish_reason": reason,
                "terminal": terminal.map(ResponseTerminal::projection),
                "error": error.map(|e| json!({"code":e.code,"message":e.message,"retryable":e.retryable})),
                "usage": {
                    "input_tokens": self.input_tokens, "output_tokens": self.output_tokens,
                    "cache_creation_input_tokens": self.cache_creation_tokens,
                    "cache_read_input_tokens": self.cache_read_tokens,
                },
            })
            .to_string(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_receipt_preserves_conflicting_terminal_status_and_only_safe_details() {
        let report = serde_json::from_value(json!({
            "slot": 0, "summary": false, "status": 200, "durationMs": 80, "reason": "incomplete",
            "terminal": { "event": "response.incomplete", "status": "completed",
                "reason": "untrusted provider text", "messages": 2, "multiline": false,
                "incompleteItem": true, "output": "private answer" }
        }))
        .unwrap();
        let entry = NewModelCallLog::default().agent_call(report);
        assert_eq!(
            entry.error_code.as_deref(),
            Some("ai.agent_incomplete_response")
        );
        let body: serde_json::Value = serde_json::from_str(&entry.response_body.unwrap()).unwrap();
        assert_eq!(
            body["terminal"],
            json!({
                "event": "response.incomplete", "status": "completed", "incomplete_reason": "other",
                "messages": 2, "multiline": false, "incomplete_item": true
            })
        );
    }

    #[test]
    fn non_success_or_interrupted_stream_never_counts_as_completed() {
        for (status, reason, code) in [
            (503, "completed", "ai.provider_unavailable"),
            (200, "missing_end", "ai.agent_missing_end"),
            (200, "content_filter", "ai.content_filtered"),
            (200, "length", "ai.agent_output_limit"),
        ] {
            let report = serde_json::from_value(json!({
                "slot": 0, "summary": true, "status": status, "durationMs": 80, "reason": reason
            }))
            .unwrap();
            let entry = NewModelCallLog::default().agent_call(report);
            assert_eq!(entry.outcome, "failed");
            assert_eq!(entry.status_code, Some(status));
            assert_eq!(entry.error_code.as_deref(), Some(code));
        }
    }

    #[test]
    fn cancelled_attempt_preserves_the_http_status_and_reports_cancellation() {
        let report = serde_json::from_value(json!({
            "slot": 0, "summary": false, "status": 200, "durationMs": 35, "error": "ai.cancelled"
        }))
        .unwrap();
        let entry = NewModelCallLog::default().agent_call(report);
        assert_eq!(entry.outcome, "cancelled");
        assert_eq!(entry.status_code, Some(200));
        assert_eq!(entry.error_code.as_deref(), Some("ai.cancelled"));
    }

    #[test]
    fn reports_keep_http_failures_and_usage_without_provider_text() {
        let report: ModelCallReport = serde_json::from_value(json!({
            "slot": 0, "summary": false, "status": 429, "durationMs": 25,
            "error": "ai.rate_limited", "reason": "do not save", "message": "private detail"
        }))
        .unwrap();
        let target = NewModelCallLog::default();
        let failed = target.agent_call(report);
        assert_eq!(failed.outcome, "failed");
        assert_eq!(failed.upstream_status_code, Some(429));
        assert_eq!(failed.error_code.as_deref(), Some("ai.rate_limited"));
        let body = failed.response_body.unwrap();
        assert!(!body.contains("do not save") && !body.contains("private detail"));
        assert!(body.contains("模型请求频率受限"));
        let report = serde_json::from_value(json!({
            "slot": 0, "summary": true, "status": 200, "firstTokenMs":0, "durationMs":45,
            "input": 12, "output":3, "cacheRead":8, "cacheCreation":0, "reason":"completed"
        }))
        .unwrap();
        let success = target.agent_call(report);
        assert_ne!(success.id, failed.id);
        assert_eq!(success.source, "summary");
        assert_eq!(success.first_token_ms, Some(0));
        assert_eq!(success.total_duration_ms, Some(45));
        assert_eq!(success.cache_read_tokens, Some(8));
        assert_eq!(success.cache_creation_tokens, Some(0));
        assert_eq!(success.output_tokens, Some(3));
        assert_eq!(success.error_code, None);
        assert_eq!(protocol_endpoint(AiApiFormat::Responses), "/v1/responses");
    }
}
