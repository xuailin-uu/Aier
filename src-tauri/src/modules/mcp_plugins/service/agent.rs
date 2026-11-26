//! Broker ownership stays in Rust; Python receives schemas and a private RPC only.
use std::collections::HashSet;

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use super::super::runtime::agent::{
    AgentChannels, MAX_AGENT_MCP_TOOLS, MAX_TOOL_PAYLOAD_BYTES, ToolRequest,
};
use super::*;

pub(crate) use super::super::runtime::agent::{AgentMcpTool, McpToolReply};
pub(crate) const MAX_SELECTED_MCP_PLUGINS: usize = MAX_AGENT_MCP_TOOLS;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
// More selections must not multiply startup latency without a whole-session bound.
const SESSION_STARTUP_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn validate_agent_plugin_ids(ids: &[String]) -> AppResult<()> {
    if ids.len() > MAX_SELECTED_MCP_PLUGINS {
        return Err(invalid_request("所选 MCP 服务超过 Agent 的 31 个工具容量"));
    }
    let mut unique = HashSet::new();
    for id in ids {
        validate_plugin_id(id)?;
        if !unique.insert(id) {
            return Err(invalid_request("MCP 服务选择重复"));
        }
    }
    Ok(())
}

struct Client {
    id: String,
    requests: mpsc::Sender<ToolRequest>,
    worker: Option<JoinHandle<AppResult<()>>>,
}

pub(crate) struct AgentMcpSession {
    service: McpPluginService,
    cancellation: CancellationToken,
    clients: Vec<Client>,
    tools: Vec<AgentMcpTool>,
    routes: HashMap<String, (usize, String)>,
}

impl Drop for AgentMcpSession {
    fn drop(&mut self) {
        // Even if the parent future is dropped, registered workers retain ownership
        // until transport/process cleanup completes. No fresh connection is retried.
        self.cancellation.cancel();
    }
}

impl AgentMcpSession {
    pub(crate) fn tools(&self) -> &[AgentMcpTool] {
        &self.tools
    }

    pub(crate) async fn call(&self, name: &str, arguments: Value) -> AppResult<McpToolReply> {
        let (index, original_name) = self.routes.get(name).ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.tool_not_allowed", "未选择该 MCP 工具所属的服务")
        })?;
        let client = &self.clients[*index];
        let record = self.service.0.repository.get(&client.id).await?;
        if !record.enabled || self.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("mcp_plugin.disabled", "MCP 服务已关闭"));
        }
        if !arguments.is_object()
            || serde_json::to_vec(&arguments)
                .map_or(true, |bytes| bytes.len() > MAX_TOOL_PAYLOAD_BYTES)
        {
            return Err(invalid_request("MCP 工具参数无效或超过上限"));
        }
        let (reply, result) = oneshot::channel();
        client
            .requests
            .try_send(ToolRequest {
                name: original_name.clone(),
                arguments,
                reply,
            })
            .map_err(|_| {
                AppErrorDto::new("mcp_plugin.connection_closed", "MCP 连接已关闭或正忙")
            })?;
        tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(operation_cancelled()),
            result = tokio::time::timeout(Duration::from_secs(9), result) => result
                .map_err(|_| AppErrorDto::new("mcp_plugin.tool_timeout", "MCP 工具调用超时"))?
                .map_err(|_| AppErrorDto::new("mcp_plugin.connection_closed", "MCP 连接已关闭"))?,
        }
    }

    pub(crate) async fn close(&mut self) -> AppResult<()> {
        self.cancellation.cancel();
        let workers = self
            .clients
            .iter_mut()
            .filter_map(|client| client.worker.take())
            .collect::<Vec<_>>();
        let results = tokio::time::timeout(
            OPERATION_CLEANUP_TIMEOUT,
            futures::future::join_all(workers),
        )
        .await
        .map_err(|_| AppErrorDto::new("mcp_plugin.cleanup_timeout", "MCP 工具连接释放超时"))?;
        for result in results {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) if error.code == "mcp_plugin.cancelled" => {}
                Ok(Err(error)) => return Err(error),
                Err(_) => {
                    return Err(AppErrorDto::new(
                        "mcp_plugin.cleanup_failed",
                        "MCP 工具任务异常结束",
                    ));
                }
            }
        }
        Ok(())
    }
}

impl McpPluginService {
    pub(crate) async fn validate_agent_selection(&self, ids: &[String]) -> AppResult<()> {
        validate_agent_plugin_ids(ids)?;
        if self.0.stopped.is_cancelled() {
            return Err(stopped());
        }
        for id in ids {
            if !self.0.repository.get(id).await?.enabled {
                return Err(AppErrorDto::new(
                    "mcp_plugin.disabled",
                    "所选 MCP 服务已关闭，请重新选择或启用",
                ));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn open_agent_session(
        &self,
        ids: &[String],
        blocking_slots: Arc<Semaphore>,
        cancellation: &CancellationToken,
    ) -> AppResult<AgentMcpSession> {
        self.open_agent_session_until(
            ids,
            blocking_slots,
            cancellation,
            tokio::time::Instant::now() + SESSION_STARTUP_TIMEOUT,
        )
        .await
    }

    pub(crate) async fn open_agent_session_until(
        &self,
        ids: &[String],
        blocking_slots: Arc<Semaphore>,
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
    ) -> AppResult<AgentMcpSession> {
        self.validate_agent_selection(ids).await?;
        // Reserve persistent connections atomically, separately from the two
        // installation/test/startup slots. Never partially reserve and wait.
        let mut permits = self
            .0
            .agent_slots
            .clone()
            .try_acquire_many_owned(ids.len() as u32)
            .map_err(|_| {
                AppErrorDto::new("mcp_plugin.operation_busy", "MCP 服务正忙，请稍后重试")
                    .retryable()
            })?;
        let mut session = AgentMcpSession {
            service: self.clone(),
            cancellation: cancellation.child_token(),
            clients: Vec::new(),
            tools: Vec::new(),
            routes: HashMap::new(),
        };
        let result = async {
            let startup_deadline = deadline.min(tokio::time::Instant::now() + SESSION_STARTUP_TIMEOUT);
            for id in ids {
                let step_deadline = startup_deadline.min(tokio::time::Instant::now() + STARTUP_TIMEOUT);
                let startup_permit = tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => return Err(operation_cancelled()),
                    _ = self.0.stopped.cancelled() => return Err(stopped()),
                    result = tokio::time::timeout_at(step_deadline, self.0.slots.clone().acquire_owned()) => result
                        .map_err(|_| AppErrorDto::new("mcp_plugin.operation_busy", "等待 MCP 启动槽超时").retryable())?
                        .map_err(|_| stopped())?,
                };
                let record = self.0.repository.get(id).await?;
                let permit = permits.split(1).ok_or_else(stopped)?;
                let guard = self.claim_agent_operation(id, permit)?;
                let (ready, receiver) = oneshot::channel();
                let (requests, request_rx) = mpsc::channel(1);
                let channels = AgentChannels {
                    ready, requests: request_rx, blocking_slots: blocking_slots.clone(),
                    secrets: record.secrets.values().cloned().map(Zeroizing::new).collect(),
                };
                let parent = session.cancellation.clone();
                let worker = tokio::spawn(guard.run(channels, parent));
                let index = session.clients.len();
                session.clients.push(Client { id: id.clone(), requests, worker: Some(worker) });
                let tools = tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => return Err(operation_cancelled()),
                    result = tokio::time::timeout_at(step_deadline, receiver) => result
                        .map_err(|_| AppErrorDto::new("mcp_plugin.connection_timeout", "等待 MCP 服务连接超时"))?
                        .map_err(|_| AppErrorDto::new("mcp_plugin.connection_failed", "MCP 服务无法连接或已关闭"))??,
                };
                drop(startup_permit);
                if tools.is_empty() {
                    return Err(AppErrorDto::new("mcp_plugin.no_tools", "所选 MCP 服务没有可调用的工具"));
                }
                for mut tool in tools {
                    if session.tools.len() >= MAX_AGENT_MCP_TOOLS {
                        return Err(AppErrorDto::new("mcp_plugin.tool_limit", "所选服务最多提供 31 个 MCP 工具"));
                    }
                    let original = tool.name.clone();
                    tool.name = tool_alias(&record.display_name, id, &original);
                    tool.description = format!("MCP 服务 {}，工具 {}。\n{}", record.display_name, original, tool.description);
                    if session.routes.insert(tool.name.clone(), (index, original)).is_some() {
                        return Err(AppErrorDto::new("mcp_plugin.tool_schema_invalid", "MCP 工具名称冲突"));
                    }
                    session.tools.push(tool);
                }
            }
            Ok(())
        }.await;
        if let Err(error) = result {
            session.close().await?;
            return Err(error);
        }
        Ok(session)
    }

    fn claim_agent_operation(
        &self,
        id: &str,
        permit: OwnedSemaphorePermit,
    ) -> AppResult<AgentOperation> {
        if self.0.stopped.is_cancelled() {
            return Err(stopped());
        }
        let mut active = self.0.plugin_operations.lock();
        if active.contains_key(id) {
            return Err(AppErrorDto::new(
                "mcp_plugin.operation_busy",
                "该 MCP 服务已有活动连接或管理操作",
            )
            .retryable());
        }
        let owner = format!("agent-mcp-{}", uuid::Uuid::new_v4());
        let cancellation = self.0.stopped.child_token();
        let finished = CancellationToken::new();
        let task = self.0.tasks.register(&owner, "mcp_plugin.agent");
        self.0.tasks.set_state(&task.id, TaskState::Running);
        self.0
            .operations
            .lock()
            .insert(owner.clone(), cancellation.clone());
        active.insert(
            id.to_owned(),
            ActivePluginOperation {
                cancellation: cancellation.clone(),
                finished: finished.clone(),
            },
        );
        Ok(AgentOperation {
            service: self.clone(),
            id: id.to_owned(),
            owner,
            cancellation,
            finished,
            task_id: task.id,
            task_cancellation: task.cancellation,
            _permit: permit,
        })
    }
}

struct AgentOperation {
    service: McpPluginService,
    id: String,
    owner: String,
    cancellation: CancellationToken,
    finished: CancellationToken,
    task_id: String,
    task_cancellation: CancellationToken,
    _permit: OwnedSemaphorePermit,
}

impl Drop for AgentOperation {
    fn drop(&mut self) {
        self.service.0.operations.lock().remove(&self.owner);
        self.service.0.plugin_operations.lock().remove(&self.id);
        self.service.0.tasks.remove(&self.task_id);
        self.finished.cancel();
    }
}

impl AgentOperation {
    async fn run(self, mut channels: AgentChannels, parent: CancellationToken) -> AppResult<()> {
        let cancellation = self.cancellation.child_token();
        let operation = async {
            let record = self.service.0.repository.get(&self.id).await?;
            if !record.enabled {
                return Err(AppErrorDto::new("mcp_plugin.disabled", "MCP 服务已关闭"));
            }
            let mut secrets = record.secrets.clone();
            if let StoredLaunchSpec::Remote { url, .. } = &record.install_spec.launch
                && secrets.contains_key("__oauth_token_response")
            {
                let endpoint = render_url_template(url, &record.config, &secrets)?;
                if let Some(refreshed) =
                    oauth::refresh_if_available(&endpoint, &secrets, &cancellation).await?
                {
                    secrets = refreshed;
                    self.service
                        .0
                        .repository
                        .replace_secrets(&record.id, &secrets)
                        .await?;
                }
            }
            channels.secrets = secrets.values().cloned().map(Zeroizing::new).collect();
            self.service
                .0
                .runtime
                .serve_agent(
                    &record.install_spec,
                    &record.config,
                    &secrets,
                    &cancellation,
                    channels,
                )
                .await
        };
        tokio::pin!(operation);
        tokio::select! {
            biased;
            _ = parent.cancelled() => cancellation.cancel(),
            _ = self.cancellation.cancelled() => cancellation.cancel(),
            _ = self.task_cancellation.cancelled() => cancellation.cancel(),
            result = &mut operation => return result,
        }
        tokio::time::timeout(OPERATION_CLEANUP_TIMEOUT, operation)
            .await
            .map_err(|_| {
                AppErrorDto::new("mcp_plugin.cleanup_timeout", "MCP 连接取消后未能及时释放")
            })?
    }
}

fn tool_alias(display_name: &str, id: &str, tool: &str) -> String {
    fn slug(value: &str, limit: usize) -> String {
        let value: String = value
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character
                } else {
                    '_'
                }
            })
            .take(limit)
            .collect();
        let value = value.trim_matches('_');
        if value.is_empty() {
            "tool".into()
        } else {
            value.into()
        }
    }
    let server_hash = format!("{:x}", Sha256::digest(id.as_bytes()));
    let tool_hash = format!("{:x}", Sha256::digest(tool.as_bytes()));
    format!(
        "mcp__{}_{}__{}_{}",
        slug(display_name, 16),
        &server_hash[..4],
        slug(tool, 29),
        &tool_hash[..4]
    )
}
