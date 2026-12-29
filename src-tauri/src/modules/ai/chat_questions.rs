//! Native question tool for the ordinary text-chat transports. Only this local tool is executable.
use std::{
    collections::HashSet,
    sync::{Arc, LazyLock},
};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    agent_questions::{AgentQuestion, QuestionSession},
    domain::AiApiFormat,
};
use crate::error::{AppErrorDto, AppResult};

const NAME: &str = "ask_user_question";
const MAX_ARGUMENTS: usize = 16 * 1024;
const MAX_REPLAY: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Policy {
    instruction: String,
    direct_requests: Vec<String>,
    prefixes: Vec<String>,
    reply_directions: Vec<String>,
    reply_questions: Vec<String>,
    deliverables: Vec<String>,
    schema: Value,
}

static POLICY: LazyLock<Policy> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../agent-runtime/src/question-policy.json"
    ))
    .expect("bundled question tool policy must be valid")
});

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "模型返回了无效的提问调用",
    )
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    arguments: String,
    index: Option<u64>,
}

#[derive(Default)]
pub(super) struct ChatQuestions {
    pub force: bool,
    pub knowledge_lookup: bool,
    pub ambiguous_subject: bool,
    deliverable: bool,
    repair: Option<String>,
    format: Option<AiApiFormat>,
    history: Vec<Value>,
    seen: HashSet<String>,
    call_ids: HashSet<String>,
    call: Call,
    // Native assistant blocks to replay, including signed reasoning from Anthropic/Responses.
    blocks: Vec<Value>,
    replay_bytes: usize,
    thinking: String,
}

impl ChatQuestions {
    pub fn new(user: &str) -> Self {
        let lower = user.to_lowercase();
        let force = lower
            .split(['，', ',', '。', '！', '!', '；', ';', '\n'])
            .any(|s| {
                let mut clause = s.trim_start();
                while let Some(rest) = POLICY
                    .prefixes
                    .iter()
                    .find_map(|prefix| clause.strip_prefix(prefix.as_str()))
                {
                    clause = rest.trim_start();
                }
                POLICY
                    .direct_requests
                    .iter()
                    .any(|word| clause.starts_with(word))
                    || (clause.starts_with("向我提出") && clause.contains("问题"))
            });
        Self {
            force,
            deliverable: POLICY.deliverables.iter().any(|w| lower.contains(w)),
            ..Self::default()
        }
    }

    pub fn configure(&mut self, format: AiApiFormat, body: &mut Value) -> AppResult<()> {
        self.format = Some(format);
        let instruction = if self.ambiguous_subject && !self.force {
            "本次检索发现同一简称对应不同对象。用户未指明且答案不同时，调用 ask_user_question 让用户选择对象，问题只问用户指哪个对象，选项使用资料中的不同完整名称，不得使用数值、答案或结论当选项。不要复述原题或让用户回答事实问题。如果用户要求比较或已指明对象，直接用 [K编号] 引证作答。"
        } else if self.knowledge_lookup && !self.force {
            "你负责根据已检索的资料直接回答用户。每条事实以原文对应的 [K编号] 开头。资料缺少依据时明确说明无法核实。只有缺少用户才能确定的对象、版本或偏好且会改变答案时，才提出一句明确的澄清问题。禁止把用户的事实问题转成测验让用户作答，禁止要求用户确认资料中已有的答案。不得索取秘密或授权。用户要求比较时列出各项依据。"
        } else {
            &POLICY.instruction
        };
        let key = if format == AiApiFormat::Responses {
            "input"
        } else {
            "messages"
        };
        let messages = body[key].as_array_mut().ok_or_else(invalid)?;
        messages.extend(self.history.iter().cloned());
        if let Some(draft) = &self.repair {
            messages.push(json!({"role":"assistant","content":draft}));
            messages.push(json!({"role":"user","content":"Route the questions in that draft through ask_user_question. Return the structured call now."}));
        }
        if matches!(format, AiApiFormat::ChatCompletions | AiApiFormat::Gemini) {
            messages.insert(0, json!({"role":"system","content":instruction}));
        } else {
            let key = if format == AiApiFormat::Responses {
                "instructions"
            } else {
                "system"
            };
            match &mut body[key] {
                Value::Null => body[key] = json!(instruction),
                Value::String(prefix) => {
                    prefix.push_str("\n\n");
                    prefix.push_str(instruction);
                }
                Value::Array(blocks) if format == AiApiFormat::AnthropicMessages => {
                    blocks.push(json!({"type":"text","text":instruction}))
                }
                _ => return Err(invalid()),
            }
        }
        // Some models recast a factual lookup as a quiz when the sole
        // available tool asks the user. A draft clarification takes the
        // normal repair path, which explicitly requests the native form.
        if self.knowledge_lookup
            && !self.ambiguous_subject
            && !self.force
            && self.history.is_empty()
        {
            return Ok(());
        }
        let function = json!({"name":NAME, "description":instruction, "parameters":POLICY.schema});
        let (tool, choice) = match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => (
                json!({"type":"function","function":function}),
                json!({"type":"function","function":{"name":NAME}}),
            ),
            AiApiFormat::Responses => (
                json!({"type":"function","name":NAME,"description":instruction,"parameters":POLICY.schema}),
                json!({"type":"function","name":NAME}),
            ),
            AiApiFormat::AnthropicMessages => (
                json!({"name":NAME,"description":instruction,"input_schema":POLICY.schema}),
                json!({"type":"tool","name":NAME}),
            ),
        };
        if body.get("tools").is_none() {
            body["tools"] = json!([]);
        }
        let tools = body["tools"].as_array_mut().ok_or_else(invalid)?;
        tools.retain(|t| {
            t.get("name")
                .or_else(|| t.pointer("/function/name"))
                .and_then(Value::as_str)
                != Some(NAME)
        });
        tools.push(tool);
        let only_question_tool = tools.len() == 1;
        if self.force
            && !(format == AiApiFormat::AnthropicMessages && body.get("thinking").is_some())
        {
            body["tool_choice"] = choice;
        }
        // All questions for one step belong in one call, even for a multi-question interview.
        if only_question_tool {
            if format == AiApiFormat::AnthropicMessages {
                if body.get("tool_choice").is_none() {
                    body["tool_choice"] = json!({"type": "auto"});
                }
                if let Some(choice) = body["tool_choice"].as_object_mut() {
                    choice.insert("disable_parallel_tool_use".into(), json!(true));
                }
            } else if format != AiApiFormat::Gemini {
                body["parallel_tool_calls"] = json!(false);
            }
        }
        if format == AiApiFormat::Responses && body.get("reasoning").is_some() {
            if body.get("include").is_none() {
                body["include"] = json!([]);
            }
            let include = body["include"].as_array_mut().ok_or_else(invalid)?;
            if !include.iter().any(|v| v == "reasoning.encrypted_content") {
                include.push(json!("reasoning.encrypted_content"));
            }
        }
        Ok(())
    }

    pub fn observe(&mut self, format: AiApiFormat, event: &Value) -> AppResult<()> {
        let kind = event["type"].as_str().unwrap_or_default();
        match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                if let Some(s) = event
                    .pointer("/choices/0/delta/reasoning_content")
                    .and_then(Value::as_str)
                {
                    self.thinking.push_str(s);
                }
                if let Some(calls) = event
                    .pointer("/choices/0/delta/tool_calls")
                    .and_then(Value::as_array)
                {
                    for c in calls {
                        if c["index"].as_u64().unwrap_or(0) != 0 {
                            return Err(invalid());
                        }
                        if let Some(sig) = c["thoughtSignature"].as_str() {
                            self.blocks.push(json!(sig));
                        }
                        self.call.index = Some(0);
                        self.call.id.push_str(c["id"].as_str().unwrap_or_default());
                        self.call
                            .name
                            .push_str(c["function"]["name"].as_str().unwrap_or_default());
                        self.call
                            .arguments
                            .push_str(c["function"]["arguments"].as_str().unwrap_or_default());
                    }
                }
            }
            AiApiFormat::Responses if kind == "response.completed" => {
                if let Some(items) = event.pointer("/response/output").and_then(Value::as_array) {
                    for item in items.iter().filter(|i| i["type"] == "function_call") {
                        if self.call.index.is_some() {
                            return Err(invalid());
                        }
                        self.call = Call {
                            index: Some(0),
                            id: item["call_id"].as_str().unwrap_or_default().into(),
                            name: item["name"].as_str().unwrap_or_default().into(),
                            arguments: item["arguments"].as_str().unwrap_or_default().into(),
                        };
                    }
                    if self.call.index.is_some() {
                        self.blocks.clone_from(items);
                    }
                }
            }
            AiApiFormat::AnthropicMessages if kind == "content_block_start" => {
                let block = &event["content_block"];
                let index = event["index"].as_u64().ok_or_else(invalid)?;
                if index != self.blocks.len() as u64 || self.blocks.len() >= 256 {
                    return Err(invalid());
                }
                if block["type"] == "tool_use" {
                    if self.call.index.is_some() {
                        return Err(invalid());
                    }
                    self.call.index = Some(index);
                    self.call.name = block["name"].as_str().unwrap_or_default().into();
                    self.call.id = block["id"].as_str().unwrap_or_default().into();
                }
                self.replay_bytes += block.to_string().len();
                self.blocks.push(block.clone());
            }
            AiApiFormat::AnthropicMessages if kind == "content_block_delta" => {
                let delta = &event["delta"];
                let index = event["index"].as_u64();
                if delta["type"] == "input_json_delta"
                    && self.call.index.is_some()
                    && self.call.index == index
                {
                    self.call
                        .arguments
                        .push_str(delta["partial_json"].as_str().ok_or_else(invalid)?);
                } else if let Some(field) = match delta["type"].as_str() {
                    Some("text_delta") => Some("text"),
                    Some("thinking_delta") => Some("thinking"),
                    Some("signature_delta") => Some("signature"),
                    _ => None,
                } && let Some(block) = index.and_then(|i| self.blocks.get_mut(i as usize))
                {
                    let part = delta[field].as_str().ok_or_else(invalid)?;
                    self.replay_bytes += part.len();
                    if block[field].is_null() {
                        block[field] = json!("");
                    }
                    if let Value::String(s) = &mut block[field] {
                        s.push_str(part);
                    }
                }
            }
            _ => {}
        }
        if self.call.id.len() > 128
            || self.call.name.len() > 64
            || self.call.arguments.len() > MAX_ARGUMENTS
            || self.thinking.len() > MAX_REPLAY
            || self.replay_bytes > MAX_REPLAY
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn needs_repair(&self, text: &str) -> bool {
        if self.repair.is_some() || text.is_empty() {
            return false;
        }
        if self.force {
            return true;
        }
        if self.deliverable {
            return false;
        }
        let reply = text.trim().to_lowercase();
        let last = reply
            .lines()
            .last()
            .unwrap_or_default()
            .trim_end_matches(['*', '_']);
        POLICY.reply_directions.iter().any(|w| reply.contains(w))
            || last.ends_with(['?', '？'])
                && (POLICY.reply_questions.iter().any(|w| last.contains(w))
                    || self.knowledge_lookup && last.contains("你指的是"))
    }

    pub fn correct(&mut self, draft: String) {
        self.force = true;
        self.repair = Some(draft);
        self.thinking.clear();
        self.blocks.clear();
        self.replay_bytes = 0;
    }

    pub fn record(&self, session: &QuestionSession) -> AppResult<super::agent::AgentToolCall> {
        let form = session.snapshot().ok_or_else(invalid)?;
        Ok(super::agent::AgentToolCall {
            knowledge: None,
            id: self.call.id.clone(),
            name: NAME.into(),
            arguments: json!({"questions":form.questions}).to_string(),
            status: super::agent::AgentToolStatus::Running,
            output: None,
            mcp_tool: None,
            change_summary: None,
            parent_call_id: None,
            output_ref: None,
            text_offset_utf16: None,
            started_at_ms: None,
            duration_ms: None,
        })
    }

    pub fn called(&self) -> bool {
        self.call.index.is_some()
    }

    pub fn session(&mut self, reason: Option<&str>, text: &str) -> AppResult<Arc<QuestionSession>> {
        let format = self.format.ok_or_else(invalid)?;
        let completed = match format {
            AiApiFormat::ChatCompletions => "tool_calls",
            AiApiFormat::Gemini | AiApiFormat::Responses => "stop",
            AiApiFormat::AnthropicMessages => "tool_use",
        };
        if reason != Some(completed)
            || self.call.name != NAME
            || self.call.id.is_empty()
            || self.seen.len() >= 8
        {
            return Err(invalid());
        }
        let args: Value =
            if self.call.arguments.is_empty() && format == AiApiFormat::AnthropicMessages {
                self.blocks[self.call.index.ok_or_else(invalid)? as usize]["input"].clone()
            } else {
                serde_json::from_str(&self.call.arguments).map_err(|_| invalid())?
            };
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            questions: Vec<AgentQuestion>,
        }
        let input: Input = serde_json::from_value(args.clone()).map_err(|_| invalid())?;
        let session = QuestionSession::new(uuid::Uuid::new_v4().to_string(), input.questions)?;
        if !self.seen.insert(args.to_string()) || !self.call_ids.insert(self.call.id.clone()) {
            return Err(invalid());
        }
        match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                let mut message = json!({"role":"assistant","content":text,"tool_calls":[{"id":self.call.id,"type":"function","function":{"name":NAME,"arguments":self.call.arguments}}]});
                if format == AiApiFormat::Gemini {
                    if let Some(sig) = self.blocks.pop() {
                        message["thoughtSignature"] = sig;
                    }
                } else if !self.thinking.is_empty() {
                    message["reasoning_content"] = json!(self.thinking);
                }
                self.history.push(message);
            }
            AiApiFormat::Responses => self.history.append(&mut self.blocks),
            AiApiFormat::AnthropicMessages => {
                self.blocks[self.call.index.ok_or_else(invalid)? as usize]["input"] = args;
                self.history
                    .push(json!({"role":"assistant","content":self.blocks}));
            }
        }
        Ok(Arc::new(session))
    }

    pub fn resume(&mut self, answers: Value) -> AppResult<()> {
        let format = self.format.ok_or_else(invalid)?;
        let result = answers.to_string();
        let id = &self.call.id;
        self.history.push(match format {
            AiApiFormat::ChatCompletions | AiApiFormat::Gemini => json!({"role":"tool","tool_call_id":id,"content":result}),
            AiApiFormat::Responses => json!({"type":"function_call_output","call_id":id,"output":result}),
            AiApiFormat::AnthropicMessages => json!({"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":result}]}),
        });
        if serde_json::to_vec(&self.history)
            .map_err(|_| invalid())?
            .len()
            > MAX_REPLAY
        {
            return Err(invalid());
        }
        self.force = false;
        self.repair = None;
        self.call = Call::default();
        self.blocks.clear();
        self.thinking.clear();
        self.replay_bytes = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> Value {
        json!({"questions":[{"question":"目标？","options":[{"label":"理论","description":"理解概念"},{"label":"应用","description":"动手实践"}],"recommendedIndex":1}]})
    }

    #[test]
    fn three_native_protocols_replay_the_call_and_correlated_answer() {
        for format in [
            AiApiFormat::ChatCompletions,
            AiApiFormat::Responses,
            AiApiFormat::AnthropicMessages,
        ] {
            let mut q = ChatQuestions::new("了解大模型，向我提出 3 个问题");
            let key = if format == AiApiFormat::Responses {
                "input"
            } else {
                "messages"
            };
            let mut body = json!({key:[], "tools":[{"type":"existing_provider_tool"}]});
            q.configure(format, &mut body).unwrap();
            assert!(q.force);
            assert_eq!(body["tools"].as_array().unwrap().len(), 2);
            let reason = match format {
                AiApiFormat::ChatCompletions | AiApiFormat::Gemini => {
                    for (id, name, arguments) in [("abc", NAME, ""), ("", "", &args().to_string())]
                    {
                        q.observe(format,&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"function":{"name":name,"arguments":arguments}}]}}]})).unwrap();
                    }
                    "tool_calls"
                }
                AiApiFormat::Responses => {
                    q.observe(format,&json!({"type":"response.completed","response":{"output":[{"type":"function_call","call_id":"abc","name":NAME,"arguments":args().to_string()}]}})).unwrap();
                    "stop"
                }
                AiApiFormat::AnthropicMessages => {
                    q.observe(format,&json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"abc","name":NAME,"input":{}}})).unwrap();
                    q.observe(format,&json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":args().to_string()}})).unwrap();
                    "tool_use"
                }
            };
            assert!(q.session(Some("length"), "").is_err());
            assert!(q.session(Some(reason), "").unwrap().snapshot().is_some());
            q.resume(json!({"answers":["应用"]})).unwrap();
            let mut next = json!({key:[]});
            q.configure(format, &mut next).unwrap();
            if format == AiApiFormat::AnthropicMessages {
                assert_eq!(
                    next["tool_choice"],
                    json!({"type":"auto","disable_parallel_tool_use":true})
                );
            } else {
                assert!(next.get("tool_choice").is_none());
                assert_eq!(next["parallel_tool_calls"], false);
            }
            let items = next[key].as_array().unwrap();
            assert_eq!(
                items.len(),
                if matches!(format, AiApiFormat::ChatCompletions | AiApiFormat::Gemini) {
                    3
                } else {
                    2
                }
            );
            assert!(items.last().unwrap().to_string().contains("abc"));
            assert!(items.last().unwrap().to_string().contains("应用"));
        }
    }

    #[test]
    fn selected_knowledge_distinguishes_lookup_from_an_interview() {
        for (prompt, forced) in [("清单保存到哪里？", false), ("向我提出三个问题", true)]
        {
            let mut q = ChatQuestions::new(prompt);
            q.knowledge_lookup = true;
            let mut body = json!({"messages":[]});
            q.configure(AiApiFormat::ChatCompletions, &mut body)
                .unwrap();
            assert_eq!(body.get("tools").is_some(), forced);
            assert_eq!(body.get("tool_choice").is_some(), forced);
            assert_eq!(body["messages"][0]["content"] == POLICY.instruction, forced);
            if !forced {
                let clarification = "请问你指的是桌面端还是网页端？";
                assert!(q.needs_repair(clarification));
                q.correct(clarification.into());
                let mut next = json!({"messages":[]});
                q.configure(AiApiFormat::ChatCompletions, &mut next)
                    .unwrap();
                assert_eq!(next["tool_choice"]["function"]["name"], NAME);
            }
        }
    }

    #[test]
    fn knowledge_ambiguity_exposes_a_choice_without_forcing_an_interview() {
        let mut q = ChatQuestions::new("这项服务的手续费是多少？");
        q.knowledge_lookup = true;
        q.ambiguous_subject = true;
        let mut body = json!({"messages":[]});
        q.configure(AiApiFormat::ChatCompletions, &mut body)
            .unwrap();
        assert_eq!(body["tools"][0]["function"]["name"], NAME);
        assert!(!q.force);
        assert!(
            body["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("完整名称")
        );
    }

    #[test]
    fn direct_answers_and_quoted_examples_do_not_trigger_the_repair_step() {
        let q = ChatQuestions::new("请解释大模型的工作原理");
        assert!(!q.force);
        assert!(!q.needs_repair("大模型根据上下文预测下一个 token。"));
        assert!(q.needs_repair("你希望先了解哪一部分？"));
        assert!(!ChatQuestions::new("请向我提出改进建议").force);
        let q = ChatQuestions::new("请翻译：你的目标是什么？");
        assert!(!q.force);
        assert!(!q.needs_repair("What is your goal?"));
    }
}
