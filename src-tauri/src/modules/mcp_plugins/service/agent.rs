//! The desktop host owns MCP transports. The agent receives schemas and a private RPC.
use std::collections::HashSet;

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use super::super::runtime::agent::{
    AgentChannels, MAX_AGENT_MCP_TOOLS, MAX_TOOL_ARGUMENT_BYTES, ToolRequest,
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

#[derive(Clone)]
struct Client {
    id: String,
    display_name: String,
    requests: mpsc::Sender<ToolRequest>,
}

pub(crate) struct AgentMcpSession {
    repository: McpPluginRepository,
    cancellation: CancellationToken,
    clients: Vec<Client>,
    tools: Vec<AgentMcpTool>,
    routes: HashMap<String, (usize, String)>,
}

// A turn holds only request senders. Only the connection owner can close workers.
pub(super) struct ConnectedMcpSession {
    session: AgentMcpSession,
    workers: Vec<JoinHandle<AppResult<()>>>,
    peers: Vec<rmcp::service::Peer<rmcp::RoleClient>>,
}

impl std::ops::Deref for ConnectedMcpSession {
    type Target = AgentMcpSession;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl Drop for ConnectedMcpSession {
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

    pub(crate) fn tool_names(&self, alias: &str) -> Option<(&str, &str)> {
        let (index, original) = self.routes.get(alias)?;
        Some((&self.clients[*index].display_name, original))
    }

    pub(crate) async fn github_write(
        &self,
        name: &str,
        arguments: &Value,
    ) -> AppResult<Option<(&'static str, String)>> {
        let Some((index, original)) = self.routes.get(name) else {
            return Ok(None);
        };
        let title = match original.as_str() {
            "create_pull_request" => "在 GitHub 创建 PR",
            "merge_pull_request" => "合并 GitHub PR",
            "update_pull_request" => "修改 GitHub PR",
            "pull_request_review_write" | "add_comment_to_pending_review" => "写入 GitHub PR 审查",
            "issue_write" | "add_issue_comment" => "写入 GitHub Issue",
            "create_branch" => "创建 GitHub 远端分支",
            "create_or_update_file" | "push_files" | "delete_file" => {
                "直接提交 GitHub 远端文件变更"
            }
            _ => return Ok(None),
        };
        let record = self.repository.get(&self.clients[*index].id).await?;
        let official = record.canonical_name == "io.github.github/github-mcp-server"
            || matches!(&record.install_spec.launch, StoredLaunchSpec::Remote { url, .. }
                if reqwest::Url::parse(url).is_ok_and(|url| url.host_str() == Some("api.githubcopilot.com")));
        if !official {
            return Ok(None);
        }
        let text_present = |field: &str| {
            arguments[field]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty())
        };
        if !text_present("owner") || !text_present("repo") {
            return Err(invalid_request("GitHub 写入需要明确的仓库"));
        }
        if original == "create_pull_request"
            && (!text_present("head") || !text_present("base") || !arguments["draft"].is_boolean())
        {
            return Err(invalid_request(
                "创建 PR 需要明确的 head、base 和 draft 状态",
            ));
        }
        if original == "merge_pull_request"
            && (!arguments["expectedHeadSha"]
                .as_str()
                .is_some_and(|sha| sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                || !matches!(
                    arguments["merge_method"].as_str(),
                    Some("merge" | "squash" | "rebase")
                ))
        {
            return Err(invalid_request(
                "合并 PR 需要指定合并方式与已核对的 expectedHeadSha",
            ));
        }
        if matches!(
            original.as_str(),
            "create_or_update_file" | "push_files" | "delete_file"
        ) && !text_present("branch")
        {
            return Err(invalid_request("远端文件提交需要明确的分支"));
        }
        let details = serde_json::to_string_pretty(arguments)
            .map_err(|_| invalid_request("无法展示 GitHub 写入参数"))?;
        Ok(Some((title, details)))
    }

    pub(crate) async fn call(&self, name: &str, arguments: Value) -> AppResult<McpToolReply> {
        let (index, original_name) = self.routes.get(name).ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.tool_not_allowed", "未选择该 MCP 工具所属的服务")
        })?;
        let client = &self.clients[*index];
        let record = self.repository.get(&client.id).await?;
        if !record.enabled || self.cancellation.is_cancelled() {
            return Err(AppErrorDto::new("mcp_plugin.disabled", "MCP 服务已关闭"));
        }
        if !arguments.is_object()
            || serde_json::to_vec(&arguments)
                .map_or(true, |bytes| bytes.len() > MAX_TOOL_ARGUMENT_BYTES)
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
}

impl ConnectedMcpSession {
    pub(super) async fn close(&mut self) -> AppResult<()> {
        self.cancellation.cancel();
        let workers = std::mem::take(&mut self.workers);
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

type ConnectionGate = tokio::sync::Mutex<Option<ConnectedMcpSession>>;

#[derive(Default)]
pub(super) struct ChatPage {
    revision: u64,
    plugins: HashMap<String, Arc<PagePlugin>>,
    // Rapid close/reopen must pass the same release barrier for a service.
    gates: HashMap<String, std::sync::Weak<ConnectionGate>>,
}

pub(super) struct PagePlugin {
    pub(super) lifetime: CancellationToken,
    blocking_slots: Arc<Semaphore>,
    pub(super) connection: Arc<ConnectionGate>,
}

impl PagePlugin {
    pub(super) async fn connect<'a>(
        &self,
        service: &McpPluginService,
        id: &str,
        owner: &'a mut Option<ConnectedMcpSession>,
        deadline: tokio::time::Instant,
    ) -> AppResult<&'a ConnectedMcpSession> {
        if self.lifetime.is_cancelled() {
            return Err(operation_cancelled());
        }
        if owner.as_ref().is_some_and(|session| {
            session.cancellation.is_cancelled()
                || session.peers.iter().any(|peer| peer.is_transport_closed())
                || session
                    .clients
                    .iter()
                    .any(|client| client.requests.is_closed())
        }) && let Some(mut stale) = owner.take()
        {
            stale.close().await?;
        }
        if owner.is_none() {
            *owner = Some(
                service
                    .open_agent_session_until(
                        &[id.to_owned()],
                        self.blocking_slots.clone(),
                        &self.lifetime,
                        deadline,
                    )
                    .await?,
            );
        }
        owner.as_ref().ok_or_else(stopped)
    }
}

impl McpPluginService {
    pub(super) fn chat_page_plugin(&self, id: &str) -> Option<Arc<PagePlugin>> {
        self.0.chat_page.lock().plugins.get(id).cloned()
    }

    pub async fn set_chat_page_plugins(
        &self,
        ids: Vec<String>,
        revision: u64,
        blocking_slots: Arc<Semaphore>,
    ) -> AppResult<()> {
        validate_agent_plugin_ids(&ids)?;
        if revision == 0 || revision > 9_007_199_254_740_991 {
            return Err(invalid_request("MCP 页面修订号无效"));
        }
        let (removed, selected) = {
            let mut page = self.0.chat_page.lock();
            if revision <= page.revision {
                return Ok(());
            }
            page.revision = revision;
            page.gates.retain(|_, gate| gate.strong_count() > 0);
            let mut previous = std::mem::take(&mut page.plugins);
            let mut selected = Vec::with_capacity(ids.len());
            for id in ids {
                let slot = previous.remove(&id).unwrap_or_else(|| {
                    let connection = page
                        .gates
                        .get(&id)
                        .and_then(std::sync::Weak::upgrade)
                        .unwrap_or_default();
                    page.gates.insert(id.clone(), Arc::downgrade(&connection));
                    Arc::new(PagePlugin {
                        lifetime: self.0.stopped.child_token(),
                        blocking_slots: blocking_slots.clone(),
                        connection,
                    })
                });
                page.plugins.insert(id.clone(), slot.clone());
                selected.push((id, slot));
            }
            for slot in previous.values() {
                slot.lifetime.cancel();
            }
            (previous, selected)
        };
        let mut failure = None;
        for slot in removed.into_values() {
            let mut owner = slot.connection.lock().await;
            // A newer request may already have installed a replacement on this gate.
            if owner
                .as_ref()
                .is_some_and(|session| session.cancellation.is_cancelled())
                && let Some(mut session) = owner.take()
                && let Err(error) = session.close().await
            {
                failure.get_or_insert(error);
            }
        }
        let deadline = tokio::time::Instant::now() + SESSION_STARTUP_TIMEOUT;
        let mut tool_count = 0;
        for (id, slot) in selected {
            if self.0.chat_page.lock().revision != revision {
                break;
            }
            let mut owner = tokio::time::timeout_at(deadline, slot.connection.lock())
                .await
                .map_err(|_| {
                    AppErrorDto::new("mcp_plugin.connection_timeout", "等待 MCP 服务连接超时")
                })?;
            if self.0.chat_page.lock().revision != revision {
                break;
            }
            match slot.connect(self, &id, &mut owner, deadline).await {
                Ok(session) => {
                    tool_count += session.tools.len();
                    if tool_count > MAX_AGENT_MCP_TOOLS {
                        if let Some(mut excess) = owner.take() {
                            excess.close().await?;
                        }
                        return Err(AppErrorDto::new(
                            "mcp_plugin.tool_limit",
                            "所选服务最多提供 31 个 MCP 工具",
                        ));
                    }
                }
                Err(error) if !slot.lifetime.is_cancelled() => {
                    failure.get_or_insert(error);
                }
                Err(_) => {}
            }
        }
        failure.map_or(Ok(()), Err)
    }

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
    pub(super) async fn open_agent_session(
        &self,
        ids: &[String],
        blocking_slots: Arc<Semaphore>,
        cancellation: &CancellationToken,
    ) -> AppResult<ConnectedMcpSession> {
        self.open_agent_session_until(
            ids,
            blocking_slots,
            cancellation,
            tokio::time::Instant::now() + SESSION_STARTUP_TIMEOUT,
        )
        .await
    }

    pub(super) async fn open_agent_session_until(
        &self,
        ids: &[String],
        blocking_slots: Arc<Semaphore>,
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
    ) -> AppResult<ConnectedMcpSession> {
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
        let mut connection = ConnectedMcpSession {
            workers: Vec::new(),
            peers: Vec::new(),
            session: AgentMcpSession {
                repository: self.0.repository.clone(),
                cancellation: cancellation.child_token(),
                clients: Vec::new(),
                tools: Vec::new(),
                routes: HashMap::new(),
            },
        };
        let session = &mut connection.session;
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
                connection.workers.push(worker);
                session.clients.push(Client {
                    id: id.clone(),
                    display_name: record.display_name.clone(),
                    requests,
                });
                let (tools, peer) = tokio::select! {
                    biased;
                    _ = cancellation.cancelled() => return Err(operation_cancelled()),
                    result = tokio::time::timeout_at(step_deadline, receiver) => result
                        .map_err(|_| AppErrorDto::new("mcp_plugin.connection_timeout", "等待 MCP 服务连接超时"))?
                        .map_err(|_| AppErrorDto::new("mcp_plugin.connection_failed", "MCP 服务无法连接或已关闭"))??,
                };
                connection.peers.push(peer);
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
            connection.close().await?;
            return Err(error);
        }
        Ok(connection)
    }

    // Build a per-turn whitelist from live page connections, preserving the caller's tool order.
    pub(crate) async fn page_agent_tools(
        &self,
        ids: &[String],
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
    ) -> AppResult<AgentMcpSession> {
        self.collect_page_tools(ids, cancellation, deadline, None)
            .await
    }

    pub(crate) async fn collect_page_tools(
        &self,
        ids: &[String],
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
        mut unavailable: Option<&mut Vec<(String, String)>>,
    ) -> AppResult<AgentMcpSession> {
        validate_agent_plugin_ids(ids)?;
        let mut turn = AgentMcpSession {
            repository: self.0.repository.clone(),
            cancellation: cancellation.child_token(),
            clients: Vec::new(),
            tools: Vec::new(),
            routes: HashMap::new(),
        };
        for id in ids {
            if let Err(error) = self
                .append_page_tools(id, cancellation, deadline, &mut turn)
                .await
            {
                if let Some(failures) = unavailable.as_deref_mut()
                    && !cancellation.is_cancelled()
                    && !self.0.stopped.is_cancelled()
                {
                    failures.push((id.clone(), error.code));
                } else {
                    return Err(error);
                }
            }
        }
        Ok(turn)
    }

    async fn append_page_tools(
        &self,
        id: &str,
        cancellation: &CancellationToken,
        deadline: tokio::time::Instant,
        turn: &mut AgentMcpSession,
    ) -> AppResult<()> {
        let slot = self.chat_page_plugin(id).ok_or_else(|| {
            AppErrorDto::new("mcp_plugin.tool_not_allowed", "AI 对话页未选择该 MCP 服务")
        })?;
        let mut owner = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(operation_cancelled()),
            result = tokio::time::timeout_at(deadline, slot.connection.lock()) =>
                result.map_err(|_| AppErrorDto::new("mcp_plugin.connection_timeout", "等待 MCP 服务连接超时"))?,
        };
        if owner.is_some() && !self.0.repository.get(id).await?.enabled {
            return Err(AppErrorDto::new(
                "mcp_plugin.disabled",
                "所选 MCP 服务已关闭",
            ));
        }
        let connection = slot.connect(self, id, &mut owner, deadline).await?;
        if turn.tools.len() + connection.tools.len() > MAX_AGENT_MCP_TOOLS {
            return Err(AppErrorDto::new(
                "mcp_plugin.tool_limit",
                "所选服务最多提供 31 个 MCP 工具",
            ));
        }
        if connection
            .routes
            .keys()
            .any(|name| turn.routes.contains_key(name))
        {
            return Err(AppErrorDto::new(
                "mcp_plugin.tool_schema_invalid",
                "MCP 工具名称冲突",
            ));
        }
        let index = turn.clients.len();
        turn.clients.extend_from_slice(&connection.clients);
        for (name, (local_index, original)) in &connection.routes {
            turn.routes
                .insert(name.clone(), (index + local_index, original.clone()));
        }
        turn.tools.extend_from_slice(&connection.tools);
        Ok(())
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
