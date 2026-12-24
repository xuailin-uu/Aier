use std::{collections::HashSet, sync::LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::super::projects::browser::{
    AiProjectFileContent, AiProjectFileEntry, AiProjectFileKind, AiProjectPathRequest,
};
use super::{ActiveChatTask, AiChatService, ListAiChatMessagesRequest};
use crate::error::{AppErrorDto, AppResult};

static THREAD_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)Aier://threads/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
        .expect("valid thread URI pattern")
});

pub(super) fn thread_links(text: &str) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    THREAD_LINK
        .find_iter(text)
        .filter(|link| {
            !text[..link.start()].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                && !text[link.end()..].starts_with(|c: char| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/')
                })
        })
        .filter_map(|link| Uuid::parse_str(&link.as_str()["Aier://threads/".len()..]).ok())
        .filter(|id| seen.insert(*id))
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::modules::ai) struct ThreadReference {
    id: Uuid,
    status: ReferenceStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum ReferenceStatus {
    Available,
    NoProject,
    Unavailable,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum ReferenceRead {
    Messages {
        id: Uuid,
        before_sequence: Option<u32>,
        byte_offset: Option<usize>,
    },
    ListProject {
        id: Uuid,
        path: Vec<String>,
        after: Option<String>,
    },
    ReadProject {
        id: Uuid,
        path: Vec<String>,
        byte_offset: Option<usize>,
    },
}

fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.thread_reference_unavailable",
        "引用的会话已失效或不可访问",
    )
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_tool_arguments_invalid",
        "会话引用参数或分页游标无效",
    )
}

const PAGE_BYTES: usize = 1800;

fn page_text(content: String, offset: usize) -> AppResult<Value> {
    let mut value = Value::String(content);
    super::super::agent_trace::redact_credentials(&mut value, 0);
    let text = value.as_str().ok_or_else(invalid)?;
    let tail = text.get(offset..).ok_or_else(invalid)?;
    let end = tail.floor_char_boundary(PAGE_BYTES.min(tail.len()));
    Ok(json!({
        "content": &tail[..end],
        "nextByteOffset": (end < tail.len()).then_some(offset + end),
    }))
}

impl AiChatService {
    pub(in crate::modules::ai) async fn thread_references(
        &self,
        current_conversation: &str,
        user_text: &str,
    ) -> AppResult<Vec<ThreadReference>> {
        let mut references = Vec::new();
        for id in thread_links(user_text) {
            let key = id.to_string();
            if key == current_conversation {
                continue;
            }
            let status = match self.conversation(&key).await {
                Ok(target) => match target.group_id {
                    Some(group) => match self.group(&group).await {
                        Ok(project)
                            if project.project_directory.is_some()
                                || project.remote_project_directory.is_some() =>
                        {
                            ReferenceStatus::Available
                        }
                        Ok(_) => ReferenceStatus::NoProject,
                        Err(error) if error.code == "ai.chat_group_not_found" => {
                            ReferenceStatus::NoProject
                        }
                        Err(error) => return Err(error),
                    },
                    _ => ReferenceStatus::NoProject,
                },
                Err(error) if error.code == "ai.chat_not_found" => ReferenceStatus::Unavailable,
                Err(error) => return Err(error),
            };
            references.push(ThreadReference { id, status });
        }
        Ok(references)
    }

    pub(in crate::modules::ai) async fn read_thread_reference(
        &self,
        active: &ActiveChatTask,
        arguments: Value,
    ) -> AppResult<Value> {
        self.read_thread_reference_for_message(
            &active.task.conversation_id,
            &active.task.user_message_id,
            arguments,
            &active.cancellation,
        )
        .await
    }

    async fn read_thread_reference_for_message(
        &self,
        conversation: &str,
        user_message: &str,
        arguments: Value,
        cancel: &CancellationToken,
    ) -> AppResult<Value> {
        let request: ReferenceRead = serde_json::from_value(arguments).map_err(|_| invalid())?;
        let id = match &request {
            ReferenceRead::Messages { id, .. }
            | ReferenceRead::ListProject { id, .. }
            | ReferenceRead::ReadProject { id, .. } => *id,
        };
        let key = id.to_string();
        let source = self.message(user_message).await?;
        if self.is_team_host()
            || key == conversation
            || source.conversation_id != conversation
            || source.role != super::AiChatRole::User
            || !thread_links(&source.content).contains(&id)
        {
            return Err(unavailable());
        }
        let target = self.conversation(&key).await.map_err(|error| {
            if error.code == "ai.chat_not_found" {
                unavailable()
            } else {
                error
            }
        })?;
        let project = |relative_path| {
            let project_id = target.group_id.clone().ok_or_else(|| {
                AppErrorDto::new("ai.project_directory_unbound", "引用会话没有绑定项目目录")
            })?;
            Ok::<_, AppErrorDto>(AiProjectPathRequest {
                project_id,
                relative_path,
            })
        };
        match request {
            ReferenceRead::Messages {
                before_sequence,
                byte_offset,
                ..
            } => {
                let page = self
                    .messages(ListAiChatMessagesRequest {
                        conversation_id: key,
                        before_sequence,
                        limit: 1,
                    })
                    .await?;
                let Some(message) = page.items.into_iter().next() else {
                    return Ok(json!({"message": null}));
                };
                let mut text = page_text(message.content, byte_offset.unwrap_or(0))?;
                text["sequence"] = json!(message.sequence);
                text["role"] = json!(message.role);
                if !text["nextByteOffset"].is_null() {
                    text["continueBeforeSequence"] = json!(message.sequence + 1);
                }
                text["nextBeforeSequence"] = json!(page.next_before_sequence);
                Ok(text)
            }
            ReferenceRead::ListProject { path, after, .. } => {
                let (mut entries, mut next) = if let Some(binding) =
                    self.remote_project_binding(&key).await?
                {
                    let page = self
                        .terminal_connections()?
                        .list_remote_reference(&binding, &path.join("/"), after.as_deref(), cancel)
                        .await?;
                    let entries = page
                        .entries
                        .into_iter()
                        .map(|entry| AiProjectFileEntry {
                            name: entry.name,
                            kind: if entry.is_directory {
                                AiProjectFileKind::Directory
                            } else {
                                AiProjectFileKind::File
                            },
                        })
                        .collect::<Vec<_>>();
                    (entries, page.next_after)
                } else {
                    (self.list_project_files(project(path)?).await?, None)
                };
                entries.sort_unstable_by(|left, right| left.name.cmp(&right.name));
                let mut items = Vec::new();
                let mut size = 0;
                for entry in entries
                    .into_iter()
                    .filter(|entry| after.as_ref().is_none_or(|cursor| entry.name > *cursor))
                {
                    let entry_size = serde_json::to_vec(&entry).map_err(|_| invalid())?.len() + 1;
                    if !items.is_empty() && size + entry_size > PAGE_BYTES {
                        next = items
                            .last()
                            .map(|item: &AiProjectFileEntry| item.name.clone());
                        break;
                    }
                    size += entry_size;
                    items.push(entry);
                }
                Ok(json!({"items":items,"nextAfter":next}))
            }
            ReferenceRead::ReadProject {
                path, byte_offset, ..
            } => {
                if let Some(binding) = self.remote_project_binding(&key).await? {
                    let page = self
                        .terminal_connections()?
                        .read_remote_reference(
                            &binding,
                            &path.join("/"),
                            byte_offset.unwrap_or(0) as u64,
                            cancel,
                        )
                        .await?;
                    let mut text = Value::String(page.text);
                    super::super::agent_trace::redact_credentials(&mut text, 0);
                    return Ok(json!({"content":text, "nextByteOffset":page.next_offset}));
                }
                let file = self.read_project_file(project(path)?).await?;
                let (AiProjectFileContent::Text { content, .. }
                | AiProjectFileContent::Markdown { content, .. }) = file
                else {
                    return Err(AppErrorDto::new(
                        "ai.thread_reference_not_text",
                        "会话引用支持读取项目中的文本文件",
                    ));
                };
                page_text(content, byte_offset.unwrap_or(0))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        AiChatGenerationKind, AiChatRole, CreateAiChatConversationRequest, CreateAiChatGroupRequest,
    };
    use super::*;
    use crate::{
        infrastructure::{
            database::Persistence,
            protection::{DataProtector, TestDataProtector},
        },
        tasks::TaskRegistry,
    };
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    #[test]
    fn recognizes_links_and_deduplicates_normalized_ids() {
        let id = "01a2a694-576e-7ff0-a5c3-1705edf412d5";
        let text = format!(
            "参考（Aier://threads/{id}），[原对话](aier://threads/{}) xAier://threads/{id} Aier://threads/{id}/suffix",
            id.to_uppercase()
        );
        assert_eq!(thread_links(&text), vec![Uuid::parse_str(id).unwrap()]);
        assert!(thread_links(&format!("Aier://threads/{id}0")).is_empty());
    }

    #[test]
    fn continues_text_without_splitting_utf8() {
        let content = format!("{}目录", "a".repeat(PAGE_BYTES - 1));
        let first = page_text(content.clone(), 0).unwrap();
        let next = first["nextByteOffset"].as_u64().unwrap() as usize;
        assert_eq!(next, PAGE_BYTES - 1);
        assert_eq!(page_text(content, next).unwrap()["content"], "目录");
    }

    #[tokio::test]
    async fn linked_conversation_controls_message_and_directory_access() {
        let directory = tempfile::tempdir().unwrap();
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("refs.sqlite"), protector).await;
        let chat = AiChatService::new(
            &persistence,
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
            None,
        );
        let mut conversations = Vec::new();
        for name in ["Current", "Linked"] {
            let group = chat
                .create_group(CreateAiChatGroupRequest {
                    remote_project: None,
                    name: name.into(),
                    parent_directory: chat
                        .select_project_parent(directory.path().to_owned())
                        .unwrap(),
                    create_directory: true,
                    existing_directory: None,
                    existing_group_id: None,
                })
                .await
                .unwrap();
            std::fs::write(directory.path().join(name).join("proof.txt"), name).unwrap();
            conversations.push(
                chat.create_conversation(CreateAiChatConversationRequest {
                    title: None,
                    agent_mode: true,
                    group_id: Some(group.id),
                    model_config_id: None,
                })
                .await
                .unwrap()
                .id,
            );
        }
        let [current, linked] = conversations.as_slice() else {
            unreachable!()
        };
        let unbound = chat
            .create_conversation(CreateAiChatConversationRequest {
                title: Some("Unbound".into()),
                agent_mode: true,
                group_id: None,
                model_config_id: None,
            })
            .await
            .unwrap()
            .id;
        let missing = Uuid::new_v4();
        let user_text = format!(
            "Use Aier://threads/{linked}, Aier://threads/{unbound}, Aier://threads/{missing}"
        );
        let source = chat
            .insert_message(
                current,
                AiChatRole::User,
                AiChatGenerationKind::Chat,
                &user_text,
                "completed",
            )
            .await
            .unwrap();
        let unlinked = chat
            .insert_message(
                current,
                AiChatRole::User,
                AiChatGenerationKind::Chat,
                "No link",
                "completed",
            )
            .await
            .unwrap();
        chat.insert_message(
            linked,
            AiChatRole::Assistant,
            AiChatGenerationKind::Chat,
            "linked message",
            "completed",
        )
        .await
        .unwrap();
        let cancel = CancellationToken::new();
        let read =
            |args| chat.read_thread_reference_for_message(current, &source.id, args, &cancel);
        assert_eq!(
            serde_json::to_value(chat.thread_references(current, &user_text).await.unwrap())
                .unwrap(),
            json!([
                {"id":linked,"status":"available"},
                {"id":unbound,"status":"noProject"},
                {"id":missing,"status":"unavailable"},
            ]),
        );
        assert_eq!(
            read(json!({"action":"listProject","id":unbound,"path":[]}))
                .await
                .unwrap_err()
                .code,
            "ai.project_directory_unbound"
        );
        assert_eq!(
            read(json!({"action":"messages","id":linked}))
                .await
                .unwrap()["content"],
            "linked message"
        );
        assert_eq!(
            read(json!({"action":"listProject","id":linked,"path":[]}))
                .await
                .unwrap()["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| item["name"] == "proof.txt")
                .count(),
            1
        );
        assert_eq!(
            read(json!({"action":"readProject","id":linked,"path":["proof.txt"]}))
                .await
                .unwrap()["content"],
            "Linked"
        );
        assert_eq!(
            read(json!({"action":"readProject","id":linked,"path":["..","Current","proof.txt"]}))
                .await
                .unwrap_err()
                .code,
            "ai.project_path_invalid"
        );
        assert_eq!(
            chat.read_thread_reference_for_message(
                current,
                &unlinked.id,
                json!({"action":"messages","id":linked}),
                &cancel,
            )
            .await
            .unwrap_err()
            .code,
            "ai.thread_reference_unavailable"
        );
        chat.delete_conversation(linked).await.unwrap();
        assert_eq!(
            read(json!({"action":"messages","id":linked}))
                .await
                .unwrap_err()
                .code,
            "ai.thread_reference_unavailable"
        );
    }
}
