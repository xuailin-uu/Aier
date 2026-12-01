//! Translate provider-reported activity into the same ordered records as local tools.
use std::collections::HashMap;

use serde_json::Value;

use super::{
    agent::{AgentToolCall, AgentToolStatus},
    chat::ActiveChatTask,
    chat_questions::ChatQuestions,
    domain::AiApiFormat,
};
use crate::error::AppResult;

pub(super) struct ChatStreamObserver<'a> {
    pub questions: ChatQuestions,
    task: &'a ActiveChatTask,
    calls: ProviderCalls,
}

impl<'a> ChatStreamObserver<'a> {
    pub fn new(prompt: &str, task: &'a ActiveChatTask) -> Self {
        Self {
            questions: ChatQuestions::new(prompt),
            task,
            calls: ProviderCalls::default(),
        }
    }

    pub fn observe(&mut self, format: AiApiFormat, event: &Value) -> AppResult<()> {
        self.questions.observe(format, event)?;
        self.calls.observe(format, event, |call| {
            self.task.publish_agent_tool(call, None)
        });
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct ProviderCalls(HashMap<String, AgentToolCall>);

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
                    self.update(&event["item_id"], "web_search", status, &mut publish);
                }
            }
            AiApiFormat::AnthropicMessages if kind == "content_block_start" => {
                let block = &event["content_block"];
                if block["type"] == "server_tool_use" && block["name"] == "web_search" {
                    self.update(&block["id"], "web_search", Running, &mut publish);
                } else if block["type"] == "web_search_tool_result" {
                    let status = if block["content"]["type"] == "web_search_tool_result_error" {
                        Failed
                    } else {
                        Completed
                    };
                    self.update(&block["tool_use_id"], "web_search", status, &mut publish);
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
        self.update(&item["id"], name, status, publish);
    }

    fn update(
        &mut self,
        id: &Value,
        name: &str,
        status: AgentToolStatus,
        publish: &mut impl FnMut(AgentToolCall),
    ) {
        if let Some(call) = id.as_str().and_then(|id| self.record(id, name, status)) {
            publish(call);
        }
    }

    pub(super) fn record(
        &mut self,
        id: &str,
        name: &str,
        status: AgentToolStatus,
    ) -> Option<AgentToolCall> {
        if id.is_empty() || id.len() > 128 || !matches!(name, "web_search" | "code_interpreter") {
            return None;
        }
        if let Some(call) = self.0.get_mut(id) {
            if call.name != name || call.status != AgentToolStatus::Running || call.status == status
            {
                return None;
            }
            call.status = status;
            return Some(call.clone());
        }
        if self.0.len() >= 64 {
            return None;
        }
        let call = AgentToolCall::activity(name, status);
        self.0.insert(id.into(), call.clone());
        Some(call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_search_updates_one_record_and_keeps_query_private() {
        let mut calls = ProviderCalls::default();
        let mut updates = Vec::new();
        let item = json!({"type":"web_search_call","id":"ws_1","action":{"query":"private query"}});
        for event in [
            json!({"type":"response.output_item.added","item":item}),
            json!({"type":"response.web_search_call.searching","item_id":"ws_1"}),
            json!({"type":"response.web_search_call.completed","item_id":"ws_1"}),
            json!({"type":"response.completed","response":{"output":[item]}}),
        ] {
            calls.observe(AiApiFormat::Responses, &event, |call| updates.push(call));
        }
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].id, updates[1].id);
        assert_eq!(updates[0].status, AgentToolStatus::Running);
        assert_eq!(updates[1].status, AgentToolStatus::Completed);
        assert_eq!(updates[0].arguments, "{}");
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
    }
}
