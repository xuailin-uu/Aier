use super::*;
use crate::infrastructure::ai_agent_repository::subagent_ui;
use serde_json::Value;

#[derive(Deserialize, Serialize, Type)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AiSubagentOperation {
    List,
    Send {
        operation_id: String,
        id: String,
        run_id: String,
        text: String,
    },
    Followup {
        operation_id: String,
        id: String,
        prompt: String,
    },
    Interrupt {
        operation_id: String,
        id: String,
        run_id: String,
    },
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiSubagentRun {
    pub id: String,
    pub run_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub description: String,
    pub ordinal: u32,
    pub state: AiSubagentState,
    pub result: Option<String>,
}

#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiSubagentState {
    Queued,
    Running,
    Cancelling,
    Succeeded,
    Failed,
    Interrupted,
    Paused,
}

#[derive(Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AiSubagentReply {
    Runs {
        items: Vec<AiSubagentRun>,
    },
    Accepted {
        run_id: Option<String>,
        parent_active: bool,
    },
}

fn invalid_operation() -> AppErrorDto {
    AppErrorDto::new("ai.subagent_invalid_request", "子智能体请求无效")
}

fn store_error(error: &str) -> AppErrorDto {
    match error {
        "run_closed" => AppErrorDto::new("ai.subagent_run_closed", "该轮已结束，请使用追加任务"),
        "not_found" => AppErrorDto::new("ai.subagent_not_found", "未找到可访问的子智能体"),
        "operation_conflict" => {
            AppErrorDto::new("ai.subagent_conflict", "操作已发生变化，请刷新后重试")
        }
        "delegation_disabled" => AppErrorDto::new("ai.subagent_disabled", "当前配置已关闭子智能体"),
        "scope_changed" => AppErrorDto::new(
            "ai.subagent_scope_changed",
            "项目范围已变化，无法继续该分支",
        ),
        _ => invalid_operation(),
    }
}

impl AiChatService {
    pub async fn subagent_operation(
        &self,
        conversation_id: &str,
        operation: AiSubagentOperation,
    ) -> AppResult<AiSubagentReply> {
        let conversation = self.conversation(conversation_id).await?;
        if matches!(operation, AiSubagentOperation::Followup { .. }) && !conversation.agent_mode {
            return Err(store_error("delegation_disabled"));
        }
        let Value::Object(mut data) =
            serde_json::to_value(operation).map_err(|_| invalid_operation())?
        else {
            return Err(invalid_operation());
        };
        let Some(Value::String(action)) = data.remove("action") else {
            return Err(invalid_operation());
        };
        for key in ["operationId", "id", "runId"] {
            if let Some(value) = data.get(key) {
                uuid::Uuid::try_parse(value.as_str().ok_or_else(invalid_operation)?)
                    .map_err(|_| invalid_operation())?;
            }
        }
        let mut reply =
            subagent_ui(self.pool()?, conversation_id, &action, Value::Object(data)).await?;
        if let Some(code) = reply.get("error").and_then(Value::as_str) {
            return Err(store_error(code));
        }
        if action == "list" {
            let items = serde_json::from_value(reply["items"].take()).map_err(|_| {
                AppErrorDto::new("ai.subagent_invalid_reply", "无法读取子智能体执行记录")
            })?;
            return Ok(AiSubagentReply::Runs { items });
        }
        Ok(AiSubagentReply::Accepted {
            run_id: reply
                .get("runId")
                .and_then(Value::as_str)
                .map(str::to_owned),
            parent_active: self.inner.active.lock().contains_key(conversation_id),
        })
    }
}
