//! Translate provider-reported activity into the same ordered records as local tools.
use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{
    agent::{AgentToolCall, AgentToolStatus},
    chat::ActiveChatTask,
    chat_questions::ChatQuestions,
    domain::AiApiFormat,
};
use crate::error::AppResult;

fn reasoning_delta(event: &Value) -> Option<&str> {
    let delta = &event["choices"][0]["delta"];
    let text = match event["type"].as_str() {
        Some("response.reasoning_summary_text.delta" | "response.reasoning_text.delta") => {
            &event["delta"]
        }
        Some("content_block_delta") => &event["delta"]["thinking"],
        _ => {
            return [
                "reasoning_content",
                "reasoning",
                "thinking",
                "reasoning_text",
            ]
            .iter()
            .find_map(|key| delta[*key].as_str().filter(|s| !s.is_empty()));
        }
    };
    text.as_str().filter(|s| !s.is_empty())
}

// Buffer only the potential marker across SSE boundaries. Once the
// visible answer starts, a literal tag in prose or code remains untouched.
#[derive(Default)]
struct ThinkingPrefix {
    pending: String,
    inside: bool,
    done: bool,
}

impl ThinkingPrefix {
    fn split(&mut self, delta: &mut Value, finished: bool) {
        if self.done {
            return;
        }
        let mut text = std::mem::take(&mut self.pending);
        text.push_str(delta["content"].as_str().unwrap_or_default());
        if text.is_empty() {
            return;
        }
        if !self.inside {
            if text.starts_with("<think>") {
                self.inside = true;
                text.drain(..7);
            } else if !finished && "<think>".starts_with(&text) {
                self.pending = text;
                delta["content"] = json!("");
                return;
            } else {
                self.done = true;
                delta["content"] = json!(text);
                return;
            }
        }
        if let Some((thought, answer)) = text.split_once("</think>") {
            self.done = true;
            delta["reasoning_content"] = json!(thought);
            delta["content"] = json!(answer);
        } else {
            let tail = (1..8)
                .rev()
                .find(|n| text.ends_with(&"</think>"[..*n]))
                .unwrap_or(0);
            self.pending = text.split_off(text.len() - tail);
            delta["reasoning_content"] = json!(text);
            delta["content"] = json!("");
        }
    }
}

pub(super) struct ChatStreamObserver<'a> {
    pub team: Option<&'a super::chat::TeamRunScope>,
    pub team_source_proof: Option<String>,
    pub team_read_reported: bool,
    pub terminal_seen: bool,
    pub questions: ChatQuestions,
    pub call: Option<(std::time::Instant, super::analytics::NewModelCallLog)>,
    prefix: Option<ThinkingPrefix>,
    task: Option<&'a ActiveChatTask>,
    publish: &'a (dyn Fn(String) + Sync),
    calls: ProviderCalls,
}

impl<'a> ChatStreamObserver<'a> {
    pub fn new(
        prompt: &str,
        task: Option<&'a ActiveChatTask>,
        publish: &'a (dyn Fn(String) + Sync),
    ) -> Self {
        Self {
            call: None,
            team: None,
            team_source_proof: None,
            team_read_reported: false,
            terminal_seen: false,
            questions: if task.is_some() {
                ChatQuestions::new(prompt)
            } else {
                ChatQuestions::default()
            },
            prefix: None,
            task,
            publish,
            calls: ProviderCalls::default(),
        }
    }

    pub fn take_call(
        &mut self,
        result: &AppResult<super::service::AiStreamResult>,
    ) -> Option<super::analytics::NewModelCallLog> {
        let (started, mut call) = self.call.take()?;
        let reason = result.as_ref().ok().and_then(|response| {
            response
                .finish_reason
                .as_deref()
                .or((!self.terminal_seen).then_some("missing_end"))
        });
        call.finish(
            started.elapsed().as_millis() as i64,
            reason,
            result.as_ref().err(),
        );
        call.attach_team_proof(self.team_source_proof.take().as_deref());
        Some(call)
    }

    pub fn begin(&mut self, model: &str) {
        let id = model.to_ascii_lowercase();
        self.prefix = ["minimax", "qwen", "glm", "deepseek"]
            .iter()
            .any(|name| id.contains(name))
            .then(ThinkingPrefix::default);
    }

    pub fn normalize(&mut self, event: &mut Value) {
        let finished = event
            .pointer("/choices/0/finish_reason")
            .is_some_and(|v| !v.is_null());
        if let Some(delta) = event
            .pointer_mut("/choices/0/delta")
            .filter(|v| v.is_object())
        {
            if let Some(prefix) = &mut self.prefix {
                prefix.split(delta, finished);
            }
            if delta["reasoning_content"].is_null()
                && let Some(items) = delta["reasoning_details"].as_array()
            {
                delta["reasoning_content"] = json!(
                    items
                        .iter()
                        .filter_map(|v| v["text"].as_str())
                        .collect::<String>()
                );
            }
        }
    }

    pub fn has_questions(&self) -> bool {
        self.task.is_some()
    }

    pub fn observe(&mut self, format: AiApiFormat, event: &Value) -> AppResult<()> {
        if self.task.is_some() {
            self.questions.observe(format, event)?;
        }
        if !self.questions.force
            && let Some(delta) = reasoning_delta(event)
        {
            (self.publish)(delta.to_owned());
        }
        self.calls.observe(format, event, |call| {
            if let Some(task) = self.task {
                task.publish_agent_tool(call, None)
            }
        });
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct ProviderCalls {
    calls: HashMap<String, AgentToolCall>,
    input_fragments: HashMap<String, Option<String>>,
    anthropic_search_block: Option<(u64, String)>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchDetails {
    pub input: Option<Value>,
    pub results: Option<Value>,
    pub input_delta: Option<String>,
}

fn text_fields(value: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|&key| {
            let text = value[key].as_str()?;
            Some((
                key.to_owned(),
                Value::String(text.chars().take(2048).collect()),
            ))
        })
        .collect()
}

fn search_arguments(value: &Value) -> Option<String> {
    let mut fields = text_fields(value, &["type", "query", "url", "pattern"]);
    if let Some(queries) = value["queries"].as_array() {
        fields.insert(
            "queries".into(),
            Value::Array(
                queries
                    .iter()
                    .take(16)
                    .filter_map(Value::as_str)
                    .map(|query| Value::String(query.chars().take(2048).collect()))
                    .collect(),
            ),
        );
    }
    (!fields.is_empty()).then(|| Value::Object(fields).to_string())
}

fn search_results(value: &Value) -> Option<String> {
    if let Some(items) = value.as_array() {
        let rows: Vec<_> = items
            .iter()
            .take(32)
            .map(|item| text_fields(item, &["type", "url", "title", "snippet", "page_age"]))
            .filter(|fields| !fields.is_empty())
            .collect();
        return Some(json!(rows).to_string());
    }
    let error = text_fields(value, &["type", "error_code"]);
    (!error.is_empty()).then(|| Value::Object(error).to_string())
}

impl ProviderCalls {
    fn observe(
        &mut self,
        format: AiApiFormat,
        event: &Value,
        mut publish: impl FnMut(AgentToolCall),
    ) {
        use AgentToolStatus::*;
        let kind = event["type"].as_str().unwrap_or_default();
        match format {
            AiApiFormat::Responses => {
                if kind == "response.completed" || kind == "response.incomplete" {
                    if let Some(items) = event["response"]["output"].as_array() {
                        for item in items {
                            self.response_item(item, false, &mut publish);
                        }
                    }
                } else if matches!(
                    kind,
                    "response.output_item.added" | "response.output_item.done"
                ) {
                    self.response_item(&event["item"], kind.ends_with(".added"), &mut publish);
                } else if let Some(name) = kind.strip_prefix("response.web_search_call.")
                    && let Some(status) = match name {
                        "in_progress" | "searching" => Some(Running),
                        "completed" => Some(Completed),
                        _ => None,
                    }
                {
                    self.update(
                        &event["item_id"],
                        "web_search",
                        status,
                        SearchDetails::default(),
                        &mut publish,
                    );
                }
            }
            AiApiFormat::AnthropicMessages if kind == "content_block_start" => {
                let block = &event["content_block"];
                self.anthropic_search_block = None;
                if block["type"] == "server_tool_use" && block["name"] == "web_search" {
                    self.anthropic_search_block = event["index"].as_u64().zip(
                        block["id"]
                            .as_str()
                            .filter(|id| id.len() <= 128)
                            .map(str::to_owned),
                    );
                    self.update(
                        &block["id"],
                        "web_search",
                        Running,
                        SearchDetails {
                            input: block.get("input").cloned(),
                            ..Default::default()
                        },
                        &mut publish,
                    );
                } else if block["type"] == "web_search_tool_result" {
                    let status = if block["content"]["type"] == "web_search_tool_result_error" {
                        Failed
                    } else {
                        Completed
                    };
                    self.update(
                        &block["tool_use_id"],
                        "web_search",
                        status,
                        SearchDetails {
                            results: block.get("content").cloned(),
                            ..Default::default()
                        },
                        &mut publish,
                    );
                }
            }
            AiApiFormat::AnthropicMessages
                if kind == "content_block_delta"
                    && event["delta"]["type"] == "input_json_delta" =>
            {
                if let Some((index, id)) = &self.anthropic_search_block
                    && Some(*index) == event["index"].as_u64()
                    && let Some(fragment) = event["delta"]["partial_json"].as_str()
                {
                    let id = id.clone();
                    self.record(
                        &id,
                        "web_search",
                        Running,
                        SearchDetails {
                            input_delta: Some(fragment.into()),
                            ..Default::default()
                        },
                    );
                }
            }
            _ => {}
        }
    }

    fn response_item(
        &mut self,
        item: &Value,
        added: bool,
        publish: &mut impl FnMut(AgentToolCall),
    ) {
        use AgentToolStatus::*;
        let name = match item["type"].as_str() {
            Some("web_search_call") => "web_search",
            Some("code_interpreter_call") => "code_interpreter",
            _ => return,
        };
        let status = match item["status"].as_str() {
            Some("failed") => Failed,
            Some("incomplete") => Interrupted,
            Some("completed") => Completed,
            _ if added => Running,
            _ => Interrupted,
        };
        let details = SearchDetails {
            input: item.get("action").cloned(),
            results: item
                .get("results")
                .or_else(|| item["action"].get("sources"))
                .cloned(),
            ..Default::default()
        };
        self.update(&item["id"], name, status, details, publish);
    }

    fn update(
        &mut self,
        id: &Value,
        name: &str,
        status: AgentToolStatus,
        details: SearchDetails,
        publish: &mut impl FnMut(AgentToolCall),
    ) {
        if let Some(call) = id
            .as_str()
            .and_then(|id| self.record(id, name, status, details))
        {
            publish(call);
        }
    }

    pub(super) fn record(
        &mut self,
        id: &str,
        name: &str,
        status: AgentToolStatus,
        details: SearchDetails,
    ) -> Option<AgentToolCall> {
        if id.is_empty()
            || id.len() > 128
            || !matches!(name, "web_search" | "code_interpreter" | "image_generation")
        {
            return None;
        }
        let is_new = !self.calls.contains_key(id);
        if is_new && self.calls.len() >= 64 {
            return None;
        }
        let call = self
            .calls
            .entry(id.into())
            .or_insert_with(|| AgentToolCall::activity(name, status));
        if call.name != name {
            return None;
        }
        let mut changed = is_new;
        if call.status == AgentToolStatus::Running && call.status != status {
            call.status = status;
            changed = true;
        }
        if name == "web_search" {
            if let Some(delta) = details.input_delta
                && call.status == AgentToolStatus::Running
            {
                let buffer = self
                    .input_fragments
                    .entry(id.into())
                    .or_insert_with(|| Some(String::new()));
                if let Some(input) = buffer {
                    if input.len().saturating_add(delta.len()) <= 64 * 1024 {
                        input.push_str(&delta);
                    } else {
                        *buffer = None;
                    }
                }
            }
            let input = details.input.or_else(|| {
                if status == AgentToolStatus::Running {
                    return None;
                }
                serde_json::from_str(&self.input_fragments.remove(id)??).ok()
            });
            if let Some(args) = input.as_ref().and_then(search_arguments)
                && call.arguments != args
            {
                call.arguments = args;
                changed = true;
            }
            if let Some(output) = details.results.as_ref().and_then(search_results)
                && call.output.as_ref() != Some(&output)
            {
                call.output = Some(output);
                changed = true;
            }
        }
        changed.then(|| call.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_search_enriches_the_same_receipt_after_completion() {
        let mut calls = ProviderCalls::default();
        let mut updates = Vec::new();
        let item = json!({"type":"web_search_call","id":"ws_1","action":{"query":"private query"}});
        for event in [
            json!({"type":"response.output_item.added","item":item}),
            json!({"type":"response.web_search_call.searching","item_id":"ws_1"}),
            json!({"type":"response.web_search_call.completed","item_id":"ws_1"}),
            json!({"type":"response.completed","response":{"output":[{"type":"web_search_call","id":"ws_1","status":"completed","action":{"query":"private query","sources":[{"url":"https://example.org/"}]}}]}}),
        ] {
            calls.observe(AiApiFormat::Responses, &event, |call| updates.push(call));
        }
        assert_eq!(updates.len(), 3);
        assert_eq!(updates[0].id, updates[1].id);
        assert_eq!(updates[0].status, AgentToolStatus::Running);
        assert_eq!(updates[1].status, AgentToolStatus::Completed);
        assert_eq!(updates[2].id, updates[0].id);
        assert_eq!(updates[2].arguments, r#"{"query":"private query"}"#);
        assert_eq!(
            updates[2].output.as_deref(),
            Some(r#"[{"url":"https://example.org/"}]"#)
        );
    }

    #[test]
    fn anthropic_search_collects_split_input_and_only_public_source_fields() {
        let mut calls = ProviderCalls::default();
        let mut updates = Vec::new();
        for event in [
            json!({"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","name":"web_search","id":"s","input":{}}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"query\":"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"unrelated"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"\"fixtures\"}"}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"web_search_tool_result","tool_use_id":"s","content":[{"url":"https://example.org","title":"Example","encrypted_content":"hidden"}]}}),
        ] {
            calls.observe(AiApiFormat::AnthropicMessages, &event, |call| {
                updates.push(call)
            });
        }
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[1].arguments, r#"{"query":"fixtures"}"#);
        let result: Value = serde_json::from_str(updates[1].output.as_deref().unwrap()).unwrap();
        assert_eq!(
            result,
            json!([{"url":"https://example.org", "title":"Example"}])
        );
    }

    #[test]
    fn anthropic_result_closes_its_server_tool() {
        let mut calls = ProviderCalls::default();
        let mut updates = Vec::new();
        for block in [
            json!({"type":"server_tool_use","name":"web_search","id":"a"}),
            json!({"type":"web_search_tool_result","tool_use_id":"a","content":{"type":"web_search_tool_result_error"}}),
        ] {
            calls.observe(
                AiApiFormat::AnthropicMessages,
                &json!({"type":"content_block_start","content_block":block}),
                |call| updates.push(call),
            );
        }
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[1].id, updates[0].id);
        assert_eq!(updates[1].status, AgentToolStatus::Failed);
        assert_eq!(
            updates[1].output.as_deref(),
            Some(r#"{"type":"web_search_tool_result_error"}"#)
        );
    }
}
