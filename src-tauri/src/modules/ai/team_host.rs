//! Member runs share desktop services and budgets, never the ordinary chat database.
use super::*;
use crate::modules::ai::{
    agent::{AgentAction, ControlAgentRequest},
    agent_questions::AgentQuestionBatch,
};
use tokio::sync::mpsc;

type Gate = tokio::sync::Mutex<()>;

#[derive(Default)]
pub(super) struct Publications(Mutex<HashMap<String, std::sync::Weak<Gate>>>);

impl Publications {
    fn gate(&self, resource: &str) -> Arc<Gate> {
        let mut gates = self.0.lock();
        gates.retain(|_, weak| weak.strong_count() != 0);
        if let Some(gate) = gates.get(resource).and_then(std::sync::Weak::upgrade) {
            return gate;
        }
        let gate = Arc::new(Gate::new(()));
        gates.insert(resource.to_owned(), Arc::downgrade(&gate));
        gate
    }
}

pub(crate) struct TeamRunInput {
    pub run_id: String,
    pub model_id: String,
    pub skill_ids: Option<Vec<String>>,
    pub mcp_plugin_ids: Option<Vec<String>>,
    pub project_id: Option<String>,
    pub prompt: String,
    pub read_only: bool,
    pub planner: bool,
    pub source: Option<String>,
}

pub(crate) enum TeamUpdate {
    Message(AiChatMessage),
    Question(Option<AgentQuestionBatch>),
}

impl AiChatService {
    pub(in crate::modules::ai) fn is_team_host(&self) -> bool {
        self.inner.team.is_none()
    }

    #[cfg(windows)]
    pub(super) fn publication_gate(&self, id: &str) -> Option<Arc<Gate>> {
        self.is_team_host()
            .then(|| self.inner.publications.gate(id))
    }

    // A direct command bypasses the staged project diff. A shared service can
    // also receive writes through both the MCP manager and selected-tool routes.
    pub(in crate::modules::ai) async fn team_effect(
        &self,
        active: &ActiveChatTask,
        mcp: bool,
    ) -> AppResult<Option<tokio::sync::OwnedMutexGuard<()>>> {
        if !self.is_team_host() {
            return Ok(None);
        }
        let resource = if mcp {
            "mcp"
        } else if let Some(remote) = &active.remote_project {
            &remote.asset_id
        } else {
            active
                .project
                .as_ref()
                .map_or("host", |dir| dir.group_id.as_str())
        };
        let gate = self.inner.publications.gate(resource);
        tokio::select! {
            biased;
            _ = active.cancellation.cancelled() => Err(chat_cancelled_error()),
            held = gate.lock_owned() => Ok(Some(held)),
        }
    }

    pub(super) fn team_if_open(&self) -> Option<&Self> {
        self.inner.team.as_ref()?.get()
    }

    pub(crate) async fn team_host(&self) -> AppResult<&Self> {
        let cell = self.inner.team.as_ref().ok_or_else(|| {
            AppErrorDto::new("ai.team_invalid", "不能从团队运行中再次派发群组任务")
        })?;
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(chat_cancelled_error());
        }
        let host = cell.get_or_try_init(|| self.open_team_host()).await?;
        if self.inner.shutting_down.load(Ordering::Acquire) {
            host.shutdown();
            return Err(chat_cancelled_error());
        }
        Ok(host)
    }

    async fn open_team_host(&self) -> AppResult<Self> {
        let root = self.inner.attachment_root.with_file_name("ai-team-runs");
        let (root, database, _create) =
            projects::blocking(self.inner.blocking_slots.clone(), move || {
                let database = root.join("runs.sqlite");
                crate::infrastructure::cloud_document_files::ensure_safe_path(&database)?;
                std::fs::create_dir_all(&root)
                    .app_error("ai.team_storage", "无法创建团队运行目录")?;
                let create = !database
                    .try_exists()
                    .app_error("ai.team_storage", "无法检查团队运行存储")?;
                Ok((root, database, create))
            })
            .await?;
        #[cfg(not(test))]
        let storage = Persistence::initialize(&database, _create).await?;
        #[cfg(test)]
        let storage = Persistence::for_test(
            &database,
            Arc::new(crate::infrastructure::protection::TestDataProtector),
        )
        .await;
        let mut host = Self::new(
            &storage,
            &root,
            self.inner.tasks.clone(),
            self.inner.blocking_slots.clone(),
            self.inner.mcp_plugins.clone(),
        );
        let inner = Arc::get_mut(&mut host.inner)
            .ok_or_else(|| AppErrorDto::new("ai.team_storage", "无法初始化团队运行服务"))?;
        inner.team = None;
        inner.agent_settings = self.inner.agent_settings.clone();
        host.terminal_connections = self.terminal_connections.clone();
        host.mcp_catalog = self.mcp_catalog.clone();
        host.pool()?;
        Ok(host)
    }

    pub(crate) async fn team_history(&self, run_id: &str) -> AppResult<Option<AiChatMessage>> {
        let host = self.team_host().await?;
        let Some(id) = AiScopeRepository(host.pool()?)
            .team_reply_id(run_id)
            .await?
        else {
            return Ok(None);
        };
        host.message(&id).await.map(Some)
    }

    pub(crate) async fn team_control(
        &self,
        run_id: &str,
        action: AgentAction,
    ) -> AppResult<AiChatTask> {
        let host = self.team_host().await?;
        let task_id = host
            .inner
            .active
            .lock()
            .get(run_id)
            .map(|active| active.task.task_id.clone())
            .ok_or_else(|| {
                AppErrorDto::new("ai.chat_task_not_found", "团队成员当前没有运行中的任务")
            })?;
        host.control_agent(ControlAgentRequest {
            conversation_id: run_id.to_owned(),
            task_id,
            action,
        })
        .await
    }

    pub(crate) async fn run_team_agent(
        &self,
        ai: Arc<AiService>,
        web: Option<Arc<WebSearchService>>,
        input: TeamRunInput,
        updates: mpsc::Sender<TeamUpdate>,
        cancel: CancellationToken,
    ) -> AppResult<AiChatMessage> {
        if cancel.is_cancelled() {
            return Err(chat_cancelled_error());
        }
        if uuid::Uuid::parse_str(&input.run_id).is_err() || input.model_id.trim().is_empty() {
            return Err(AppErrorDto::new(
                "ai.team_invalid",
                "团队运行标识或模型无效",
            ));
        }
        let host = self.team_host().await?;
        let group = if input.planner {
            None
        } else {
            input.project_id.as_deref()
        };
        AiScopeRepository(host.pool()?)
            .create_team_run(
                self.pool()?,
                &input.run_id,
                &input.model_id,
                group,
                !input.planner,
            )
            .await?;
        if let Some(source) = input.source {
            AiScopeRepository(host.pool()?)
                .team_context(&input.run_id, &source)
                .await?;
        }
        let request = StartAiChatGenerationRequest {
            conversation_id: input.run_id.clone(),
            model_config_id: Some(input.model_id),
            content: if input.read_only && !input.planner {
                format!("{PLAN_MODE_COMMAND}\n{}", input.prompt)
            } else {
                input.prompt
            },
            attachment_ids: Vec::new(),
            regenerate_assistant_message_id: None,
            web_search_enabled: false,
            web_search_options: None,
            generation_kind: AiChatGenerationKind::Chat,
            context_compression: false,
            extra_body_selections: Vec::new(),
            mcp_plugin_ids: if input.planner || input.read_only {
                Vec::new()
            } else {
                match &host.inner.mcp_plugins {
                    Some(service) => {
                        service
                            .team_plugin_ids(input.mcp_plugin_ids.as_deref())
                            .await?
                    }
                    None => Vec::new(),
                }
            },
            command_permission: AgentCommandPermission::AskApproval,
            image_generation_options: None,
        };
        if cancel.is_cancelled() {
            return Err(chat_cancelled_error());
        }
        let scope = TeamRunScope {
            changed: Notify::new(),
            skill_ids: input
                .skill_ids
                .map(|ids| Arc::new(ids.into_iter().collect())),
            custom_mcp: input.mcp_plugin_ids.is_some(),
        };
        let task = host
            .start_generation_with_routing(ai, web, request, GenerationRoute::Team(scope))
            .await?;
        let active = host.inner.active.lock().get(&input.run_id).cloned();
        if let Some(active) = active {
            let guard = active.cancellation.clone().drop_guard();
            host.stream_team_run(&active, &updates, cancel).await?;
            guard.disarm();
        }
        host.message(&task.assistant_message_id).await
    }

    async fn stream_team_run(
        &self,
        active: &ActiveChatTask,
        updates: &mpsc::Sender<TeamUpdate>,
        cancel: CancellationToken,
    ) -> AppResult<()> {
        let scope = active
            .team_run
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("ai.team_invalid", "运行不属于智能体团队"))?;
        let mut status = active.status.subscribe();
        let mut snapshot = self.message(&active.task.assistant_message_id).await?;
        let mut had_question = false;
        // A notification only invalidates the snapshot. Slow consumers can coalesce
        // tool transitions without delaying the tool itself or missing the final state.
        while !status.borrow_and_update().is_terminal() {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    self.cancel_task(&active.task.task_id).await?;
                    break;
                }
                _ = status.changed() => {},
                _ = scope.changed.notified(), if !updates.is_closed() => {
                    let batch = active.question.lock().as_ref().and_then(|q| q.snapshot());
                    if had_question || batch.is_some() {
                        had_question = batch.is_some();
                        tokio::select! {
                            _ = cancel.cancelled() => continue,
                            _ = status.changed() => continue,
                            _ = updates.send(TeamUpdate::Question(batch)) => {}
                        }
                    }
                    snapshot.tool_calls = active.tool_calls.lock().clone();
                    snapshot.todos = active.todos.lock().clone();
                    for call in &mut snapshot.tool_calls {
                        call.project_output(&snapshot.conversation_id, &snapshot.id);
                    }
                    tokio::select! {
                        _ = cancel.cancelled() => {},
                        _ = status.changed() => {},
                        _ = updates.send(TeamUpdate::Message(snapshot.clone())) => {}
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ai::chat::agent_tests::{fixture, mock_provider};

    fn request(id: &str, model: &str, planner: bool) -> TeamRunInput {
        TeamRunInput {
            run_id: id.into(),
            model_id: model.into(),
            skill_ids: None,
            mcp_plugin_ids: None,
            project_id: None,
            prompt: if planner {
                "team intent fixture"
            } else {
                "query date"
            }
            .into(),
            read_only: false,
            source: None,
            planner,
        }
    }

    #[tokio::test]
    async fn team_planner_is_tool_free_and_does_not_create_a_chat_or_repeat_a_claim() {
        let (base, requests, server) = mock_provider().await;
        let (_root, chat, ai, model, _) = fixture(&base).await;
        let id = uuid::Uuid::new_v4().to_string();
        let (updates, _rx) = mpsc::channel(1);
        let result = chat
            .run_team_agent(
                ai.clone(),
                None,
                request(&id, &model.id, true),
                updates.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            result.status,
            AiChatMessageStatus::Completed,
            "{:?}",
            result.agent_failure_code
        );
        assert_eq!(result.content, "Reply from model-one");
        assert_eq!(chat.team_history(&id).await.unwrap().unwrap().id, result.id);
        assert!(chat.conversation(&id).await.is_err());
        assert!(chat.message(&result.id).await.is_err());
        let duplicate = chat
            .run_team_agent(
                ai,
                None,
                request(&id, &model.id, true),
                updates,
                CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(duplicate.code, "ai.team_duplicate_run");
        chat.shutdown();
        chat.wait_for_shutdown().await;
        server.abort();
        let _ = server.await;
        let requests = requests.lock();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].get("tools").is_none());
        assert!(
            requests[0]["messages"]
                .to_string()
                .contains("team intent fixture")
        );
    }

    #[tokio::test]
    async fn team_publication_serializes_same_project_only_and_releases_the_gate() {
        let gates = Publications::default();
        let first = gates.gate("project-a").lock_owned().await;
        let second = gates.gate("project-a");
        assert!(second.try_lock().is_err());
        assert!(gates.gate("project-b").try_lock().is_ok());
        drop(first);
        assert!(second.try_lock().is_ok());
    }

    #[tokio::test]
    async fn team_project_uses_host_grant_and_cancelled_run_makes_no_call() {
        let (_root, chat, ai, model, _) = fixture("http://127.0.0.1:1/v1").await;
        let group = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        let projects = AiScopeRepository(chat.pool().unwrap());
        projects
            .save_project(
                &group,
                "隔离项目",
                Some("/source/selected"),
                Some("owner"),
                None,
                false,
            )
            .await
            .unwrap();
        let host = chat.team_host().await.unwrap();
        let runs = AiScopeRepository(host.pool().unwrap());
        runs.create_team_run(chat.pool().unwrap(), &id, &model.id, Some(&group), true)
            .await
            .unwrap();
        assert!(projects.directory(&group).await.unwrap() == runs.directory(&group).await.unwrap());
        assert!(chat.conversation(&id).await.is_err());
        assert_eq!(
            runs.create_team_run(
                chat.pool().unwrap(),
                &uuid::Uuid::new_v4().to_string(),
                &model.id,
                Some("missing"),
                true
            )
            .await
            .unwrap_err()
            .code,
            "ai.chat_group_not_found"
        );
        let token = CancellationToken::new();
        token.cancel();
        let pending = uuid::Uuid::new_v4().to_string();
        let (updates, _rx) = mpsc::channel(1);
        let rejected = chat
            .run_team_agent(
                ai,
                None,
                request(&pending, &model.id, false),
                updates,
                token,
            )
            .await
            .unwrap_err();
        assert_eq!(rejected.code, chat_cancelled_error().code);
        assert!(host.conversation(&pending).await.is_err());
        chat.shutdown();
        chat.wait_for_shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires the bundled TypeScript Agent runtime; no external API calls"]
    async fn team_member_executes_real_tool_in_a_private_thread() {
        let (base, requests, server) = mock_provider().await;
        let (_root, chat, mut ai, model, _) = fixture(&base).await;
        // This fixture emits current_datetime only for the legacy tool catalog.
        Arc::get_mut(&mut ai).unwrap().test_legacy_tools = true;
        let id = uuid::Uuid::new_v4().to_string();
        let (updates, mut rx) = mpsc::channel(8);
        let result = chat
            .run_team_agent(
                ai,
                None,
                request(&id, &model.id, false),
                updates,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            result.status,
            AiChatMessageStatus::Completed,
            "{:?}",
            result.agent_failure_message
        );
        assert!(result.tool_calls.iter().any(|call| {
            call.output
                .as_deref()
                .is_some_and(|body| body.contains("iso8601"))
        }));
        let mut saw_tool = false;
        while let Some(update) = rx.recv().await {
            saw_tool |=
                matches!(update, TeamUpdate::Message(message) if !message.tool_calls.is_empty());
        }
        assert!(saw_tool);
        let restored = chat.team_history(&id).await.unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&restored.tool_calls).unwrap(),
            serde_json::to_value(&result.tool_calls).unwrap()
        );
        assert!(chat.conversation(&id).await.is_err());
        assert!(
            requests
                .lock()
                .iter()
                .any(|request| request["messages"].to_string().contains("iso8601"))
        );
        chat.shutdown();
        chat.wait_for_shutdown().await;
        server.abort();
        let _ = server.await;
    }
}
