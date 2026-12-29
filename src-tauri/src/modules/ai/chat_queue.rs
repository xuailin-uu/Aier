//! Handoff of pending intent only. Live editing and steering remain synchronous
//! in the editor until its in-flight decisions settle. The host starts a queued
//! message via the ordinary request path and never retries an ambiguous start.
use super::*;
use crate::modules::translation::{
    TranslationService,
    domain::{TranslateTextRequest, TranslationProviderKind},
};

#[derive(Default)]
pub(super) struct Queue {
    pub gate: tokio::sync::Mutex<()>,
    pub wake: Notify,
    pub state: Mutex<Ledger>,
}

#[derive(Default)]
pub(super) struct Ledger {
    generation: Option<(String, u32)>,
    rows: Vec<AiQueuedIntent>,
    grants: HashMap<String, McpPluginService>,
}

#[derive(Clone)]
pub(crate) struct QueueServices {
    pub ai: Arc<AiService>,
    pub search: Option<Arc<WebSearchService>>,
    pub translation: Option<Arc<TranslationService>>,
}

#[derive(Clone, Copy, Deserialize, Serialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AiQueueStatus {
    Waiting,
    Held,
    Uncertain,
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AiQueuedCommand {
    Translation {
        provider: TranslationProviderKind,
        target_language: String,
    },
    Generation {
        generation_kind: AiChatGenerationKind,
        web_search_enabled: bool,
        web_search_options: Option<WebSearchOptions>,
        context_compression: bool,
        image_generation_options: Option<view::AiDraftImageOptions>,
    },
}

#[derive(Clone, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiQueuedIntent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub knowledge: Option<crate::modules::knowledge::retrieval::KnowledgeSelection>,
    id: String,
    conversation_id: String,
    predecessor: Option<String>,
    content: String,
    model_config_id: Option<String>,
    mcp_plugin_ids: Vec<String>,
    command_permission: AgentCommandPermission,
    extra_body_selections: Vec<ExtraBodySelection>,
    command: Option<AiQueuedCommand>,
    immediate: bool,
    draft: Option<String>,
    status: AiQueueStatus,
}

pub(super) fn validate(rows: &[AiQueuedIntent]) -> AppResult<()> {
    let mut ids = HashSet::new();
    let mut size = 0usize;
    for row in rows {
        crate::modules::mcp_plugins::validate_agent_plugin_ids(&row.mcp_plugin_ids)?;
        size = size.saturating_add(row.content.len());
        // A half-written replacement is distinct from the queued message.
        // Refuse handoff only, preserving the old editor when it cannot fit.
        if row
            .draft
            .as_ref()
            .is_some_and(|draft| draft.len() > 128 * MAX_USER_MESSAGE_BYTES)
        {
            return Err(AppErrorDto::new(
                "ai.queue_invalid_handoff",
                "排队草稿过大，将保留原页面",
            ));
        }
        if uuid::Uuid::parse_str(&row.id).is_err()
            || !ids.insert(&row.id)
            || uuid::Uuid::parse_str(&row.conversation_id).is_err()
            || row
                .predecessor
                .as_ref()
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_err())
            || row.content.trim().is_empty()
            || size > 128 * MAX_USER_MESSAGE_BYTES
            || ids.len() > 128
        {
            return Err(AppErrorDto::new(
                "ai.queue_invalid_handoff",
                "暂时无法接管消息队列，将保留原页面",
            ));
        }
    }
    // Include editing buffers, selections, command options and JSON framing.
    // The host admission limit is independent of the editable queue budget.
    if !view::ByteBudget::fits(&rows, 2 * 128 * MAX_USER_MESSAGE_BYTES) {
        return Err(AppErrorDto::new(
            "ai.queue_invalid_handoff",
            "排队草稿过大，将保留原页面",
        ));
    }
    Ok(())
}

impl Ledger {
    pub fn handoff(
        &mut self,
        owner: &str,
        revision: u32,
        rows: Vec<AiQueuedIntent>,
        plugins: Option<&McpPluginService>,
    ) {
        self.grants.clear();
        for row in &rows {
            if let Some(service) = plugins
                .filter(|_| !row.mcp_plugin_ids.is_empty() && row.status == AiQueueStatus::Waiting)
            {
                self.grants
                    .insert(row.id.clone(), service.for_chat_run(&row.mcp_plugin_ids));
            }
        }
        self.generation = Some((owner.to_owned(), revision));
        self.rows = rows;
    }

    pub fn reclaim(&mut self) -> Vec<AiQueuedIntent> {
        self.generation = None;
        self.grants.clear();
        self.rows.clone()
    }

    pub fn handed_off(&self) -> bool {
        self.generation.is_some()
    }

    fn head(&self, conversation: &str) -> Option<&AiQueuedIntent> {
        let mut rows = self
            .rows
            .iter()
            .filter(|row| row.conversation_id == conversation);
        rows.clone()
            .find(|row| {
                row.immediate && row.status == AiQueueStatus::Waiting && row.draft.is_none()
            })
            .or_else(|| rows.next())
            .filter(|row| row.status == AiQueueStatus::Waiting && row.draft.is_none())
    }

    fn hold(&mut self, conversation: &str, uncertain: Option<&str>) {
        for row in &mut self.rows {
            if row.conversation_id == conversation {
                self.grants.remove(&row.id);
                row.immediate = false;
                if Some(row.id.as_str()) == uncertain {
                    row.status = AiQueueStatus::Uncertain;
                } else if row.status == AiQueueStatus::Waiting {
                    row.status = AiQueueStatus::Held;
                }
            }
        }
    }

    fn acknowledge(&mut self, item: &AiQueuedIntent, next_task: Option<String>) {
        self.rows.retain(|row| item.id != row.id);
        self.grants.remove(&item.id);
        for row in self
            .rows
            .iter_mut()
            .filter(|row| row.conversation_id == item.conversation_id)
        {
            row.predecessor = next_task.clone();
        }
    }
}

enum Ready {
    Item(AiQueuedIntent, Option<McpPluginService>),
    Wait,
    Stop,
}

impl AiChatService {
    // A consumer may reconnect after a failure and before the queue driver
    // processes its wake. Never let a race turn a failed predecessor into a
    // fresh automatic send. A missing task also requires a human decision.
    pub(super) fn reclaim_queue(&self) -> Vec<AiQueuedIntent> {
        let mut ledger = self.inner.queue.state.lock();
        let mut hold = HashSet::new();
        for row in &mut ledger.rows {
            let Some(previous) = &row.predecessor else {
                continue;
            };
            if self
                .inner
                .active
                .lock()
                .get(&row.conversation_id)
                .is_some_and(|active| &active.task.task_id == previous)
            {
                continue;
            }
            if self
                .inner
                .finished
                .lock()
                .get(previous)
                .is_some_and(|task| {
                    task.conversation_id == row.conversation_id
                        && task.status == AiChatTaskStatus::Completed
                })
            {
                row.predecessor = None;
            } else {
                hold.insert(row.conversation_id.clone());
            }
        }
        for id in hold {
            ledger.hold(&id, None);
        }
        ledger.reclaim()
    }

    fn ready_queue_item(&self, generation: &(String, u32)) -> Ready {
        let mut ledger = self.inner.queue.state.lock();
        if ledger.generation.as_ref() != Some(generation) {
            return Ready::Stop;
        }
        let ids = ledger
            .rows
            .iter()
            .map(|row| row.conversation_id.clone())
            .collect::<Vec<_>>();
        let mut waiting = false;
        for id in ids {
            let Some(item) = ledger.head(&id).cloned() else {
                continue;
            };
            if self.inner.active.lock().contains_key(&id) {
                waiting = true;
                continue;
            }
            if let Some(task_id) = &item.predecessor {
                let status = self
                    .inner
                    .finished
                    .lock()
                    .get(task_id)
                    .filter(|task| task.conversation_id == id)
                    .map(|task| task.status);
                if status != Some(AiChatTaskStatus::Completed) {
                    ledger.hold(&id, None);
                    continue;
                }
            }
            let grant = ledger.grants.remove(&item.id);
            return Ready::Item(item, grant);
        }
        if waiting { Ready::Wait } else { Ready::Stop }
    }

    pub(super) fn start_queue(&self, services: QueueServices, generation: (String, u32)) {
        let service = self.clone();
        let stop = self.inner.background_stop.clone();
        tauri::async_runtime::spawn(self.inner.background_tasks.track_future(async move {
            tokio::select! {
                biased;
                _ = stop.cancelled() => {}
                _ = service.drive_queue(services, generation) => {}
            }
        }));
    }

    async fn drive_queue(&self, services: QueueServices, generation: (String, u32)) {
        let queue = &self.inner.queue;
        loop {
            let gate = queue.gate.lock().await;
            // Arm before inspection. notify_waiters wakes all old generations,
            // so a retiring driver cannot take the new driver's only wake.
            let changed = queue.wake.notified();
            let (item, grant) = match self.ready_queue_item(&generation) {
                Ready::Wait => {
                    drop(gate);
                    changed.await;
                    continue;
                }
                Ready::Stop => return,
                Ready::Item(item, grant) => (item, grant),
            };
            let result = self.dispatch_queued(&services, item.clone(), grant).await;
            let mut ledger = queue.state.lock();
            match result {
                Ok(next_task) => ledger.acknowledge(&item, next_task),
                Err(_) => ledger.hold(&item.conversation_id, Some(&item.id)),
            }
        }
    }

    async fn dispatch_queued(
        &self,
        services: &QueueServices,
        row: AiQueuedIntent,
        scope: Option<McpPluginService>,
    ) -> AppResult<Option<String>> {
        let mut request = StartAiChatGenerationRequest {
            knowledge: row.knowledge,
            conversation_id: row.conversation_id,
            model_config_id: row.model_config_id,
            content: row.content,
            attachment_ids: vec![],
            regenerate_assistant_message_id: None,
            generation_kind: AiChatGenerationKind::Chat,
            mcp_plugin_ids: row.mcp_plugin_ids,
            command_permission: row.command_permission,
            extra_body_selections: row.extra_body_selections,
            context_compression: false,
            web_search_enabled: false,
            web_search_options: None,
            image_generation_options: None,
        };
        match row.command {
            Some(AiQueuedCommand::Translation {
                provider,
                target_language,
            }) => {
                let translate = services.translation.as_ref().ok_or_else(|| {
                    AppErrorDto::new("ai.translation_unavailable", "翻译服务不可用")
                })?;
                let message = |role, content| AppendAiChatMessageRequest {
                    conversation_id: request.conversation_id.clone(),
                    generation_kind: AiChatGenerationKind::Translation,
                    role,
                    content,
                };
                self.append_message(message(AiChatRole::User, request.content.clone()))
                    .await?;
                let result = translate
                    .translate(TranslateTextRequest {
                        provider,
                        target_language,
                        text: request.content,
                    })
                    .await?;
                self.append_message(message(AiChatRole::Assistant, result.translated_text))
                    .await?;
                return Ok(None);
            }
            Some(AiQueuedCommand::Generation {
                generation_kind,
                web_search_enabled,
                web_search_options,
                context_compression,
                image_generation_options,
            }) => {
                request.generation_kind = generation_kind;
                request.web_search_enabled = web_search_enabled;
                request.web_search_options = web_search_options;
                request.context_compression = context_compression;
                request.image_generation_options = image_generation_options.map(Into::into);
            }
            None => {}
        }
        self.start_generation_with_routing(
            services.ai.clone(),
            services.search.clone(),
            request,
            GenerationRoute::Queued(scope),
        )
        .await
        .map(|task| Some(task.task_id))
    }
}

#[cfg(test)]
mod tests {
    use super::super::agent_tests::{
        conversation, fixture, mock_provider, request, terminal_message,
    };
    use super::*;

    fn item(id: &str, model: &str) -> AiQueuedIntent {
        AiQueuedIntent {
            knowledge: None,
            id: uuid::Uuid::new_v4().to_string(),
            conversation_id: id.to_owned(),
            predecessor: None,
            content: "plain benchmark fixture".into(),
            model_config_id: Some(model.to_owned()),
            mcp_plugin_ids: vec![],
            command_permission: AgentCommandPermission::AskApproval,
            extra_body_selections: vec![],
            command: None,
            immediate: false,
            draft: None,
            status: AiQueueStatus::Waiting,
        }
    }

    #[test]
    fn duplicate_intents_and_uncertain_starts_never_autodispatch() {
        let id = uuid::Uuid::new_v4().to_string();
        let mut first = item(&id, "model-one");
        let second = item(&id, "model-two");
        assert!(validate(&[first.clone(), first.clone()]).is_err());
        first.draft = Some("editing".into());
        let mut ledger = Ledger::default();
        ledger.handoff("owner", 1, vec![first.clone(), second], None);
        assert!(ledger.head(&id).is_none());
        ledger.hold(&id, Some(&first.id));
        let rows = ledger.reclaim();
        assert!(rows[0].status == AiQueueStatus::Uncertain);
        assert!(rows[1].status == AiQueueStatus::Held);
        assert_eq!(rows[0].draft.as_deref(), Some("editing"));
        assert!(ledger.head(&id).is_none());
    }

    #[tokio::test]
    async fn reclaim_before_a_driver_wake_holds_unknown_or_failed_predecessors() {
        let (_dir, chat, _, first, _) = fixture("http://127.0.0.1:1/v1").await;
        let thread = conversation(&chat, false, &first.id).await;
        let mut row = item(&thread.id, &first.id);
        let old = uuid::Uuid::new_v4().to_string();
        row.predecessor = Some(old.clone());
        let owner = uuid::Uuid::new_v4().to_string();
        let handoff = |revision| {
            chat.inner
                .queue
                .state
                .lock()
                .handoff(&owner, revision, vec![row.clone()], None)
        };
        handoff(1);
        assert!(chat.reclaim_queue()[0].status == AiQueueStatus::Held);
        let status = |status| {
            chat.inner.finished.lock().insert(
                old.clone(),
                AiChatTask {
                    model_config_id: Some(first.id.clone()),
                    task_id: old.clone(),
                    conversation_id: thread.id.clone(),
                    user_message_id: String::new(),
                    assistant_message_id: String::new(),
                    generation_kind: AiChatGenerationKind::Chat,
                    agent_execution: true,
                    context_compression: false,
                    status,
                },
            );
        };
        status(AiChatTaskStatus::Cancelled);
        handoff(2);
        assert!(chat.reclaim_queue()[0].status == AiQueueStatus::Held);
        status(AiChatTaskStatus::Failed);
        handoff(3);
        assert!(chat.reclaim_queue()[0].status == AiQueueStatus::Held);
        status(AiChatTaskStatus::Completed);
        handoff(4);
        let next = chat.reclaim_queue();
        assert!(next[0].status == AiQueueStatus::Waiting);
        assert!(next[0].predecessor.is_none());
        chat.shutdown();
        chat.wait_for_shutdown().await;
    }

    #[tokio::test]
    async fn stale_detach_and_disconnect_keep_the_same_chat_and_model() {
        let (url, requests, provider) = mock_provider().await;
        let (_dir, chat, ai, first, _) = fixture(&url).await;
        let thread = conversation(&chat, false, &first.id).await;
        let original = Channel::new(|_| Ok(()));
        let original_id = original.id();
        let task = chat
            .start_generation(
                ai,
                None,
                request(&thread.id, "plain benchmark fixture"),
                original,
            )
            .await
            .unwrap();
        let active = chat.inner.active.lock().get(&thread.id).cloned().unwrap();
        let release = |channel_id| DetachAiChatTaskRequest {
            task_id: task.task_id.clone(),
            conversation_id: thread.id.clone(),
            channel_id,
        };
        chat.detach(release(original_id)).unwrap();
        assert!(active.channel.lock().is_none());
        let restored = Channel::new(|_| Ok(()));
        let replacement_id = restored.id();
        let reattached = chat
            .subscribe(
                SubscribeAiChatTaskRequest {
                    conversation_id: thread.id.clone(),
                },
                restored,
            )
            .await
            .unwrap();
        assert_eq!(reattached.task_id, task.task_id);
        chat.detach(release(original_id)).unwrap();
        assert_eq!(
            active.channel.lock().as_ref().map(Channel::id),
            Some(replacement_id)
        );
        chat.detach(release(replacement_id)).unwrap();
        assert!(!active.cancellation.is_cancelled());
        let message = terminal_message(&chat, &task).await;
        assert_eq!(message.status, AiChatMessageStatus::Completed);
        assert_eq!(message.content, "Reply from model-one");
        let requests_sent = requests
            .lock()
            .iter()
            .filter(|body| {
                body["messages"]
                    .as_array()
                    .and_then(|entries| entries.last())
                    .is_some_and(|last| last["content"] == "plain benchmark fixture")
            })
            .count();
        assert_eq!(requests_sent, 1);
        chat.shutdown();
        chat.wait_for_shutdown().await;
        provider.abort();
        let _ = provider.await;
    }

    #[tokio::test]
    async fn detached_queue_consumes_the_successor_once_and_preserves_the_model() {
        let (url, requests, provider) = mock_provider().await;
        let (_dir, chat, ai, first, second) = fixture(&url).await;
        let thread = conversation(&chat, false, &first.id).await;
        let task = chat
            .start_generation(
                ai.clone(),
                None,
                request(&thread.id, "first"),
                Channel::new(|_| Ok(())),
            )
            .await
            .unwrap();
        let mut next = item(&thread.id, &second.id);
        next.predecessor = Some(task.task_id.clone());
        let mut editing = item(&thread.id, &first.id);
        editing.draft = Some("unsent".into());
        let owner = uuid::Uuid::new_v4().to_string();
        chat.inner
            .queue
            .state
            .lock()
            .handoff(&owner, 1, vec![next, editing], None);
        let services = QueueServices {
            ai,
            search: None,
            translation: None,
        };
        tokio::time::timeout(
            Duration::from_secs(10),
            chat.drive_queue(services.clone(), (owner.clone(), 1)),
        )
        .await
        .unwrap();
        chat.drive_queue(services, (owner, 1)).await;
        let rows = chat.inner.queue.state.lock().reclaim();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].draft.as_deref(), Some("unsent"));
        let successor = rows[0].predecessor.as_ref().unwrap();
        assert_ne!(successor, &task.task_id);
        let next_task = chat
            .inner
            .active
            .lock()
            .get(&thread.id)
            .map(|item| item.task.clone())
            .or_else(|| chat.inner.finished.lock().get(successor).cloned())
            .unwrap();
        let message = terminal_message(&chat, &next_task).await;
        assert_eq!(message.status, AiChatMessageStatus::Completed);
        assert_eq!(message.content, "Reply from model-two");
        let calls: Vec<_> = requests
            .lock()
            .iter()
            .filter(|body| {
                body["messages"]
                    .as_array()
                    .and_then(|entries| entries.last())
                    .is_some_and(|last| last["content"] == "plain benchmark fixture")
            })
            .cloned()
            .collect();
        assert_eq!(calls.len(), 1, "a completed head cannot be sent twice");
        assert_eq!(calls[0]["model"], "model-two");
        assert_eq!(calls[0]["temperature"], 0.8);
        chat.shutdown();
        chat.wait_for_shutdown().await;
        provider.abort();
        let _ = provider.await;
    }
}
