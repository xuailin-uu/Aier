use super::*;
use crate::modules::ai::memory;

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamNote {
    pub id: String,
    pub room_id: String,
    pub generation: u32,
    pub source_id: Option<String>,
    pub task_id: Option<String>,
    pub source_version: u32,
    pub history: Vec<TeamNoteRevision>,
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub retired_sources: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamNoteRevision {
    pub version: u32,
    pub text: String,
    pub tag: String,
    pub pinned: bool,
    pub created_at: String,
    pub manual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub conflict_with: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamNoteEdit {
    pub id: String,
    pub room_id: String,
    pub generation: u32,
    pub version: u32,
    pub text: String,
    pub tag: String,
    pub pinned: bool,
    pub source_id: Option<String>,
    pub delete: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionTarget {
    id: String,
    version: u32,
}

pub(super) fn restricted(text: &str) -> bool {
    memory::prohibited(text) || memory::sensitive(text)
}

impl TeamNote {
    pub(super) fn index_key(&self, version: u32) -> String {
        format!("note:{}:{version}", self.id)
    }

    fn in_room(&self, room: &str, generation: u32) -> bool {
        self.room_id == room && self.generation == generation
    }
}

impl TeamState {
    pub(super) fn sanitize_note_sources(&mut self) {
        if self.notes.is_empty() {
            return;
        }
        let blocked: HashMap<_, _> = self
            .messages
            .iter()
            .filter(|m| m.author.is_none() && restricted(&m.body))
            .map(|m| (m.id.as_str(), m))
            .collect();
        if blocked.is_empty() {
            return;
        }
        let decisions: HashSet<_> = self
            .turns
            .iter()
            .filter(|t| t.mode == "remember")
            .map(|t| t.source_id.as_str())
            .collect();
        for n in &mut self.notes {
            if n.deleted {
                continue;
            }
            let latest = n.history.last().map(|r| r.version);
            let mut discard = HashSet::new();
            for v in &n.history {
                let source = v.source_id.as_deref().or_else(|| {
                    if n.task_id.is_none() || Some(v.version) == latest {
                        n.source_id.as_deref()
                    } else {
                        None
                    }
                });
                let Some(m) = source.and_then(|s| blocked.get(s)) else {
                    continue;
                };
                if m.room_id != n.room_id || m.generation != n.generation {
                    continue;
                }
                if !v.manual
                    || (n.task_id.is_none()
                        && decisions.contains(m.id.as_str())
                        && m.body.contains(&v.text))
                {
                    discard.insert(v.text.clone());
                    if !n.retired_sources.contains(&m.id) {
                        n.retired_sources.push(m.id.clone());
                    }
                }
            }
            if discard.is_empty() {
                continue;
            }
            n.history.retain(|v| !discard.contains(&v.text));
            if let Some(last) = n.history.last_mut() {
                if last.manual
                    && n.source_id
                        .as_ref()
                        .is_some_and(|id| n.retired_sources.contains(id))
                {
                    n.source_id = last
                        .source_id
                        .take()
                        .filter(|id| !n.retired_sources.contains(id));
                    last.source_id = n.source_id.clone();
                }
            } else {
                n.deleted = true;
            }
        }
    }

    fn original_message(&self, t: &TeamTurn) -> bool {
        self.rooms.iter().any(|r| {
            r.id == t.room_id && r.generation == t.generation && r.project_id == t.project_id
        }) && self.messages.iter().any(|m| {
            m.id == t.source_id
                && m.room_id == t.room_id
                && m.generation == t.generation
                && m.author.is_none()
                && m.body == t.text
        })
    }

    pub(super) fn remember_decision(
        &mut self,
        t: &TeamTurn,
        action: &serde_json::Value,
    ) -> AppResult<()> {
        require(
            action.as_object().is_some_and(|o| {
                o.keys()
                    .all(|k| matches!(k.as_str(), "mode" | "text" | "conflictWith"))
            }),
            "记忆提案含未知字段",
        )?;
        let text = action["text"].as_str().unwrap_or_default().trim();
        require(
            self.original_message(t)
                && !t.legacy
                && !text.is_empty()
                && !restricted(&t.text)
                && !restricted(text)
                && t.text.contains(text),
            "仅能保存用户原话中允许分享的明确决定",
        )?;
        if self.notes.iter().any(|n| {
            n.in_room(&t.room_id, t.generation)
                && (n.retired_sources.contains(&t.source_id)
                    || n.task_id.is_none() && n.source_id.as_ref() == Some(&t.source_id))
        }) {
            return Ok(());
        }
        let Some(value) = action.get("conflictWith") else {
            return self.revise_note(TeamNoteEdit {
                id: uuid::Uuid::new_v4().to_string(),
                room_id: t.room_id.clone(),
                generation: t.generation,
                version: 0,
                text: text.into(),
                tag: "重要决策".into(),
                pinned: false,
                source_id: Some(t.source_id.clone()),
                delete: false,
            });
        };
        let target: DecisionTarget =
            serde_json::from_value(value.clone()).map_err(|_| invalid("请指定原决定和版本"))?;
        let note = self
            .notes
            .iter_mut()
            .find(|n| {
                n.id == target.id
                    && !n.deleted
                    && n.task_id.is_none()
                    && n.in_room(&t.room_id, t.generation)
                    && t.context_refs.contains(&n.index_key(target.version))
            })
            .ok_or_else(|| invalid("原决定已失效，请重新载入"))?;
        let old = note
            .history
            .last_mut()
            .filter(|v| {
                v.version == target.version
                    && v.conflict_with.is_none()
                    && matches!(
                        v.tag.as_str(),
                        "重要决策"
                            | "用户决定"
                            | "用户偏好"
                            | "偏好"
                            | "约定"
                            | "技术约定"
                            | "项目目标"
                    )
            })
            .ok_or_else(|| invalid("原决定已变更，请先核对最新版本"))?;
        require(old.text != text, "新决定与原决定相同")?;
        let proposal = TeamNoteRevision {
            version: increment(old.version)?,
            text: text.into(),
            tag: old.tag.clone(),
            pinned: old.pinned,
            created_at: chrono::Utc::now().to_rfc3339(),
            manual: false,
            source_id: Some(t.source_id.clone()),
            conflict_with: Some(old.version),
        };
        old.source_id = note.source_id.clone();
        note.history.push(proposal);
        note.source_id = Some(t.source_id.clone());
        self.retire_note_context(&target.id);
        Ok(())
    }

    pub(super) fn revise_note(&mut self, edit: TeamNoteEdit) -> AppResult<()> {
        let room = self
            .rooms
            .iter()
            .find(|r| r.id == edit.room_id && r.generation == edit.generation)
            .ok_or_else(|| invalid("群或项目已变更"))?;
        require(valid_id(&edit.id), "记忆标识无效")?;
        if !edit.delete {
            require(
                matches!(
                    edit.tag.as_str(),
                    "重要决策"
                        | "任务总结"
                        | "群组背景"
                        | "项目目标"
                        | "用户偏好"
                        | "技术约定"
                        | "遗留事项"
                        | "成员分工"
                        | "项目事实"
                        | "建议"
                        | "推测"
                        | "偏好"
                        | "约定"
                        | "风险"
                        | "用户决定"
                        | "待办"
                        | "其他"
                ),
                "记忆分类无效",
            )?;
            require(
                !edit.text.trim().is_empty() && !memory::sensitive(&edit.text),
                "请输入不包含敏感凭据的群记忆",
            )?;
        }
        let id = edit.id.clone();
        let text = edit.text.trim();
        let version = if edit.delete {
            edit.version
        } else {
            increment(edit.version)?
        };
        let mut retire = edit.delete;
        let note = if let Some(note) = self.notes.iter_mut().find(|n| n.id == edit.id) {
            require(
                note.in_room(&edit.room_id, edit.generation)
                    && note.source_id == edit.source_id
                    && !note.deleted,
                "记忆已变更，请保留草稿并重新载入",
            )?;
            let current = note
                .history
                .last()
                .filter(|v| v.version == edit.version)
                .ok_or_else(|| invalid("记忆已变更，请保留草稿并重新载入"))?;
            if !edit.delete {
                if let Some(base) = current.conflict_with {
                    let choice = note
                        .history
                        .iter()
                        .find(|v| {
                            (v.version == base || v.version == current.version)
                                && v.text == text
                                && v.tag == edit.tag
                                && v.pinned == edit.pinned
                        })
                        .ok_or_else(|| invalid("请先选择要保留的决定"))?;
                    note.source_id = choice.source_id.clone();
                    retire = true;
                } else if text != current.text || edit.tag != current.tag {
                    retire = true;
                    if let Some(old) = note
                        .history
                        .iter()
                        .rev()
                        .find(|v| v.text == text && v.tag == edit.tag)
                    {
                        note.source_id = old.source_id.clone();
                    }
                }
            }
            note
        } else {
            require(edit.version == 0 && !edit.delete, "该记忆已失效")?;
            if let Some(source) = &edit.source_id {
                require(
                    self.messages.iter().any(|m| {
                        m.id == *source
                            && m.room_id == room.id
                            && m.generation == room.generation
                            && !restricted(&m.body)
                    }) && !self.notes.iter().any(|n| {
                        n.in_room(&room.id, room.generation)
                            && (n.retired_sources.contains(source)
                                || n.deleted && n.source_id.as_ref() == Some(source))
                    }),
                    "来源不可用或不允许写入共享记忆",
                )?;
            }
            self.notes.push(TeamNote {
                id: edit.id,
                room_id: edit.room_id,
                generation: edit.generation,
                task_id: None,
                source_id: edit.source_id,
                source_version: 0,
                history: vec![],
                deleted: false,
                retired_sources: vec![],
            });
            self.notes
                .last_mut()
                .ok_or_else(|| invalid("无法保存群记忆"))?
        };
        if !edit.delete {
            note.history.push(TeamNoteRevision {
                version,
                text: text.into(),
                tag: edit.tag,
                pinned: edit.pinned,
                created_at: chrono::Utc::now().to_rfc3339(),
                manual: true,
                source_id: note.source_id.clone(),
                conflict_with: None,
            });
        } else {
            note.deleted = true;
        }
        if retire {
            self.retire_note_context(&id);
        }
        Ok(())
    }

    pub(super) fn shared_notes(
        &self,
        t: &TeamTurn,
        retired: &HashSet<&str>,
        blocked: &HashSet<&str>,
    ) -> Vec<(String, String)> {
        let mut records: Vec<_> = self
            .notes
            .iter()
            .filter(|n| n.in_room(&t.room_id, t.generation) && !n.deleted)
            .filter_map(|n| n.history.last().map(|v| (n, v)))
            .filter(|(n, v)| {
                v.conflict_with.is_none()
                    && !memory::sensitive(&v.text)
                    && n.source_id.as_deref().is_none_or(|id| {
                        !blocked.contains(id) && (v.manual || !retired.contains(id))
                    })
            })
            .collect();
        records.sort_by_key(|(_, v)| (!v.pinned, std::cmp::Reverse(&v.created_at)));
        records.into_iter().map(|(n,v)| (n.index_key(v.version),serde_json::json!({
            "id":n.id,"version":v.version,"source":n.source_id,"type":v.tag,"text":v.text,"time":v.created_at,"pinned":v.pinned
        }).to_string())).collect()
    }

    pub(super) fn remember_result(&mut self, event: &TeamTurn) {
        let Some(t) = self.turns.iter().find(|t| {
            t.id == event.id
                && t.task_id == event.task_id
                && t.room_id == event.room_id
                && t.generation == event.generation
                && t.project_id == event.project_id
                && t.plan_revision == event.plan_revision
                && t.source_id == event.source_id
                && t.status == event.status
        }) else {
            return;
        };
        let Some(task) = &t.task_id else {
            return;
        };
        if t.legacy
            || !matches!(
                t.status.as_str(),
                "done" | "partial" | "failed" | "cancelled" | "interrupted"
            )
        {
            return;
        }
        if !self.original_message(t)
            || self.turns.iter().any(|other| {
                other.task_id == t.task_id
                    && other.room_id == t.room_id
                    && other.generation == t.generation
                    && other.project_id == t.project_id
                    && other.plan_revision > t.plan_revision
            })
            || self.notes.iter().any(|n| {
                n.in_room(&t.room_id, t.generation)
                    && (n.deleted
                        && (n.task_id.as_ref() == Some(task)
                            || n.source_id.as_ref() == Some(&t.source_id))
                        || n.retired_sources.contains(&t.source_id))
            })
        {
            return;
        }
        let outcomes = t
            .jobs
            .iter()
            .filter(|job| !t.resolved_help(job))
            .map(|j| {
                let owner = t
                    .roster
                    .iter()
                    .find(|m| m.id == j.member_id)
                    .map(|m| {
                        if m.position.is_empty() {
                            &m.name
                        } else {
                            &m.position
                        }
                    })
                    .map(String::as_str)
                    .unwrap_or("原成员");
                format!(
                    "{} · {} · {} · {}",
                    owner,
                    j.goal,
                    display_status(&j.status),
                    j.report
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let title = if t.title.is_empty() {
            &t.text
        } else {
            &t.title
        };
        let text = format!("{} · {}\n{}", title, display_status(&t.status), outcomes);
        if restricted(&t.text)
            || restricted(&text)
            || t.materials.iter().any(|m| restricted(m))
            || t.jobs
                .iter()
                .any(|job| restricted(&job.reply) || restricted(&job.acceptance))
        {
            if let Some(turn) = self.turns.iter_mut().find(|i| i.id == event.id) {
                turn.note_error = Some("来源或总结包含敏感信息或禁止保存，未写入共享记忆".into());
            }
            return;
        }
        let revision = TeamNoteRevision {
            version: 1,
            text,
            tag: "任务总结".into(),
            pinned: false,
            created_at: chrono::Utc::now().to_rfc3339(),
            manual: false,
            source_id: Some(t.source_id.clone()),
            conflict_with: None,
        };
        if let Some(note) = self.notes.iter_mut().find(|n| {
            n.task_id.as_ref() == Some(task)
                && n.room_id == t.room_id
                && n.generation == t.generation
        }) {
            if note.deleted || t.plan_revision < note.source_version {
                return;
            }
            let Some(last) = note.history.last() else {
                return;
            };
            if last.manual || t.plan_revision == note.source_version && last.text == revision.text {
                return;
            }
            let Some(version) = last.version.checked_add(1) else {
                return;
            };
            note.history.push(TeamNoteRevision {
                version,
                ..revision
            });
            note.source_version = t.plan_revision;
            note.source_id = Some(t.source_id.clone());
        } else {
            self.notes.push(TeamNote {
                id: uuid::Uuid::new_v4().to_string(),
                room_id: t.room_id.clone(),
                generation: t.generation,
                source_id: Some(t.source_id.clone()),
                task_id: Some(task.clone()),
                source_version: t.plan_revision,
                history: vec![revision],
                retired_sources: vec![],
                deleted: false,
            });
        }
        if let Some(turn) = self.turns.iter_mut().find(|t| t.id == event.id) {
            turn.note_error = None;
        }
    }
}
pub(super) fn display_status(s: &str) -> &'static str {
    match s {
        "done" => "已完成",
        "partial" => "部分完成",
        "failed" => "失败",
        "cancelled" => "已停止",
        "blocked" => "上游未完成",
        "interrupted" => "已中断",
        "paused" => "已暂停",
        _ => "尚未完成",
    }
}

#[cfg(test)]
mod tests;
