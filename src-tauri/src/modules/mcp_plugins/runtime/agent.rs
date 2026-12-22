//! One MCP connection per selected service, retained while its AI chat tab selection is active.
use std::{collections::HashSet, sync::Arc};

use rmcp::model::{CallToolRequestParams, PaginatedRequestParams};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{Semaphore, mpsc, oneshot};
use zeroize::Zeroizing;

use super::*;

pub(crate) const MAX_TOOL_ARGUMENT_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_TOOL_RESULT_BYTES: usize = 200 * 1024 * 1024;
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentMcpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

pub(crate) struct McpToolReply {
    pub output: String,
    pub is_error: bool,
}

pub(in crate::modules::mcp_plugins) struct ToolRequest {
    pub name: String,
    pub arguments: Value,
    pub deadline: tokio::time::Instant,
    pub reply: oneshot::Sender<AppResult<McpToolReply>>,
}

pub(in crate::modules::mcp_plugins) type AgentReady =
    (Vec<AgentMcpTool>, rmcp::service::Peer<RoleClient>);

pub(in crate::modules::mcp_plugins) struct AgentChannels {
    pub ready: oneshot::Sender<AppResult<AgentReady>>,
    pub requests: mpsc::Receiver<ToolRequest>,
    pub blocking_slots: Arc<Semaphore>,
    pub secrets: Vec<Zeroizing<String>>,
}

pub(super) enum SessionOperation {
    Inspect,
    Agent(AgentChannels),
}

impl McpRuntime {
    pub(in crate::modules::mcp_plugins) async fn serve_agent(
        &self,
        spec: &StoredInstallSpec,
        config: &BTreeMap<String, String>,
        secrets: &BTreeMap<String, String>,
        cancellation: &CancellationToken,
        channels: AgentChannels,
    ) -> AppResult<()> {
        let result = self
            .execute_operation(
                spec,
                config,
                secrets,
                cancellation,
                SessionOperation::Agent(channels),
            )
            .await;
        // The runtime retains ownership through cleanup, including Docker failures.
        cleanup_for_spec(spec).await?;
        result.map(|_| ())
    }
}

pub(super) async fn operate_and_close(
    mut service: RunningService<RoleClient, ()>,
    cancellation: &CancellationToken,
    operation: SessionOperation,
) -> AppResult<Option<McpPluginTestResult>> {
    match operation {
        SessionOperation::Inspect => inspect_and_close(service, cancellation).await.map(Some),
        SessionOperation::Agent(channels) => {
            let result = serve_tools(&service, cancellation, channels).await;
            let cleanup_error =
                || runtime_error("process_cleanup_failed", "MCP 工具连接未能完整关闭");
            service
                .close_with_timeout(CLOSE_TIMEOUT)
                .await
                .map_err(|_| cleanup_error())?
                .ok_or_else(cleanup_error)?;
            result.map(|()| None)
        }
    }
}

async fn serve_tools(
    service: &RunningService<RoleClient, ()>,
    cancellation: &CancellationToken,
    mut channels: AgentChannels,
) -> AppResult<()> {
    let tools = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Ok(()),
        result = discover_tools(service, channels.blocking_slots.clone()) => result,
    };
    let (definitions, validators) = match tools {
        Ok(tools) => tools,
        Err(error) => {
            let _ = channels.ready.send(Err(error));
            return Ok(());
        }
    };
    if channels
        .ready
        .send(Ok((definitions, service.peer().clone())))
        .is_err()
    {
        return Ok(());
    }
    loop {
        let mut request = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Ok(()),
            request = channels.requests.recv() => match request {
                Some(request) => request,
                None => return Ok(()),
            },
        };
        if request.reply.is_closed() {
            continue;
        }
        if tokio::time::Instant::now() >= request.deadline {
            let _ = request.reply.send(Err(runtime_error("tool_timeout", "等待 MCP 工具调用超时")));
            continue;
        }
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Ok(()),
            // The calling turn can disappear while the page still owns this transport.
            // Retire an interrupted in-flight call before a later turn acquires the service.
            _ = request.reply.closed() => return Ok(()),
            result = tokio::time::timeout_at(request.deadline, call_tool(
                service, &validators, &request.name, request.arguments,
                channels.blocking_slots.clone(), &channels.secrets,
            )) => result.unwrap_or_else(|_| Err(runtime_error("tool_timeout", "MCP 工具调用超时"))),
        };
        let transport_unusable = result.as_ref().is_err_and(|error| {
            matches!(
                error.code.as_str(),
                "mcp_plugin.tool_timeout" | "mcp_plugin.connection_closed"
            )
        });
        let _ = request.reply.send(result);
        // A timed-out non-idempotent operation is never replayed on a new connection.
        if transport_unusable {
            return Ok(());
        }
    }
}

type Validators = HashMap<String, Arc<jsonschema::Validator>>;

async fn discover_tools(
    service: &RunningService<RoleClient, ()>,
    blocking_slots: Arc<Semaphore>,
) -> AppResult<(Vec<AgentMcpTool>, Validators)> {
    let mut definitions = Vec::new();
    let mut names = HashSet::new();
    let mut cursors = HashSet::new();
    let mut cursor = None;
    let mut discovery_bytes = 0usize;
    loop {
        let page = service
            .list_tools(
                cursor.map(|cursor| PaginatedRequestParams::default().with_cursor(Some(cursor))),
            )
            .await
            .map_err(|_| runtime_error("tool_discovery_failed", "无法读取 MCP 工具列表"))?;
        for tool in page.tools {
            if tool.name.is_empty()
                || tool.name.len() > 512
                || tool.name.chars().any(char::is_control)
                || !names.insert(tool.name.to_string())
            {
                return Err(runtime_error(
                    "tool_schema_invalid",
                    "MCP 工具名称无效或重复",
                ));
            }
            let schema = Value::Object((*tool.input_schema).clone());
            let schema_bytes = serde_json::to_vec(&schema).map_or(usize::MAX, |bytes| bytes.len());
            if !bounded_json(&schema, 32, &mut 4096) || schema_bytes > 64 * 1024 {
                return Err(runtime_error(
                    "tool_schema_invalid",
                    "MCP 工具参数定义超过上限",
                ));
            }
            let definition = AgentMcpTool {
                name: tool.name.to_string(),
                description: bounded_text(tool.description.as_deref().unwrap_or("MCP tool"), 4096),
                input_schema: schema,
            };
            discovery_bytes = discovery_bytes.saturating_add(
                schema_bytes + definition.name.len() + definition.description.len(),
            );
            if discovery_bytes > MAX_TOOL_RESULT_BYTES {
                return Err(runtime_error("tool_discovery_failed", "MCP 工具目录超过宿主存储预算"));
            }
            definitions.push(definition);
        }
        cursor = page.next_cursor;
        match &cursor {
            None => break,
            Some(value)
                if value.len() <= 1024 && cursors.insert(value.clone()) => {
                    discovery_bytes = discovery_bytes.saturating_add(value.len() + size_of::<String>());
                    if discovery_bytes > MAX_TOOL_RESULT_BYTES {
                        return Err(runtime_error("tool_discovery_failed", "MCP 工具目录超过宿主存储预算"));
                    }
                }
            Some(_) => {
                return Err(runtime_error(
                    "tool_discovery_failed",
                    "MCP 工具分页游标无效",
                ));
            }
        }
    }
    let permit = blocking_slots
        .acquire_owned()
        .await
        .map_err(|_| runtime_error("cancelled", "应用正在退出"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut validators = HashMap::new();
        for definition in &definitions {
            let validator = jsonschema::options()
                .offline()
                .with_pattern_options(jsonschema::PatternOptions::regex())
                .build(&definition.input_schema)
                .map_err(|_| {
                    runtime_error("tool_schema_invalid", "MCP 工具参数定义无效或包含外部引用")
                })?;
            validators.insert(definition.name.clone(), Arc::new(validator));
        }
        Ok((definitions, validators))
    })
    .await
    .map_err(|_| runtime_error("tool_schema_invalid", "无法校验 MCP 工具定义"))?
}

async fn call_tool(
    service: &RunningService<RoleClient, ()>,
    validators: &Validators,
    name: &str,
    arguments: Value,
    blocking_slots: Arc<Semaphore>,
    secrets: &[Zeroizing<String>],
) -> AppResult<McpToolReply> {
    let validator = validators
        .get(name)
        .cloned()
        .ok_or_else(|| runtime_error("tool_not_allowed", "Agent 请求了未注册的 MCP 工具"))?;
    if !arguments.is_object()
        || !bounded_json(&arguments, 32, &mut 4096)
        || serde_json::to_vec(&arguments)
            .map_or(true, |bytes| bytes.len() > MAX_TOOL_ARGUMENT_BYTES)
    {
        return Err(runtime_error(
            "tool_arguments_invalid",
            "MCP 工具参数无效或超过上限",
        ));
    }
    let permit = blocking_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| runtime_error("cancelled", "应用正在退出"))?;
    let arguments = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if !validator.is_valid(&arguments) {
            return Err(runtime_error(
                "tool_arguments_invalid",
                "MCP 工具参数不符合 Schema",
            ));
        }
        Ok(arguments)
    })
    .await
    .map_err(|_| runtime_error("tool_arguments_invalid", "无法校验 MCP 工具参数"))??;
    let Value::Object(arguments) = arguments else {
        return Err(runtime_error(
            "tool_arguments_invalid",
            "MCP 工具参数必须为对象",
        ));
    };
    let result = service
        .call_tool(CallToolRequestParams::new(name.to_owned()).with_arguments(arguments))
        .await
        .map_err(|error| match error {
            ServiceError::TransportClosed | ServiceError::TransportSend(_) => {
                runtime_error("connection_closed", "MCP 工具连接已中断")
            }
            ServiceError::Timeout { .. } => runtime_error("tool_timeout", "MCP 工具响应超时"),
            _ => runtime_error("tool_call_failed", "MCP 工具调用失败"),
        })?;
    let permit = blocking_slots
        .acquire_owned()
        .await
        .map_err(|_| runtime_error("cancelled", "应用正在退出"))?;
    let secrets = secrets.to_vec();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        encode_tool_reply(result, &secrets)
    })
    .await
    .map_err(|_| runtime_error("tool_result_invalid", "无法处理 MCP 工具结果"))?
}

pub(super) fn encode_tool_reply(
    result: rmcp::model::CallToolResult,
    secrets: &[Zeroizing<String>],
) -> AppResult<McpToolReply> {
    let is_error = result.is_error.unwrap_or(false);
    let mut output = serde_json::to_string(&result)
        .map_err(|_| runtime_error("tool_result_invalid", "MCP 工具结果格式无效"))?;
    if output.len() > MAX_TOOL_RESULT_BYTES {
        return Err(runtime_error(
            "tool_result_too_large",
            "MCP 工具结果超过 200 MiB 上限；请缩小查询范围或分页后重试",
        ));
    }
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        // Match the JSON representation too: quotes, newlines and backslashes in
        // credentials are escaped in tool content before it crosses the pipe.
        let encoded = Zeroizing::new(
            serde_json::to_string(secret.as_str())
                .map_err(|_| runtime_error("tool_result_invalid", "无法处理 MCP 工具结果"))?,
        );
        let pattern = &encoded[1..encoded.len() - 1];
        const MASK: &str = "[REDACTED]";
        if pattern.len() < MASK.len() {
            // Check expansion before allocating a potentially much larger replacement.
            let room = (MAX_TOOL_RESULT_BYTES - output.len()) / (MASK.len() - pattern.len());
            if output.matches(pattern).take(room + 1).count() > room {
                return Err(runtime_error(
                    "tool_result_too_large",
                    "MCP 工具结果超过 200 MiB 上限；请缩小查询范围或分页后重试",
                ));
            }
        }
        if output.contains(pattern) {
            output = output.replace(pattern, MASK);
        }
    }
    if output.len() > MAX_TOOL_RESULT_BYTES {
        return Err(runtime_error(
            "tool_result_too_large",
            "MCP 工具结果超过 200 MiB 上限；请缩小查询范围或分页后重试",
        ));
    }
    Ok(McpToolReply { output, is_error })
}

fn bounded_json(value: &Value, depth: usize, remaining: &mut usize) -> bool {
    if depth == 0 || *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    match value {
        Value::Object(values) => values
            .values()
            .all(|value| bounded_json(value, depth - 1, remaining)),
        Value::Array(values) => values
            .iter()
            .all(|value| bounded_json(value, depth - 1, remaining)),
        _ => true,
    }
}
