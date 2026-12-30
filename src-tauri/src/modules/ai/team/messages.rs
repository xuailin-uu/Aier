use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SCHEMA: u32 = 2;

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamIdentity {
    pub id: String,
    pub name: String,
    pub position: String,
    pub avatar: String,
}

impl From<&TeamMember> for TeamIdentity {
    fn from(member: &TeamMember) -> Self {
        Self {
            id: member.id.clone(),
            name: member.name.clone(),
            position: member.position.clone(),
            avatar: member.avatar.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamUsageLookup {
    pub run_id: String,
    pub member_id: String,
    pub phase: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamRequestUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub api_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub price_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub price_basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub price_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub parent_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub cache_read_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub cache_creation_tokens: Option<f64>,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub source_proof: Option<String>,
    pub run_id: String,
    pub member_id: String,
    pub phase: String,
    pub model: String,
    pub input_tokens: Option<f64>,
    pub output_tokens: Option<f64>,
    pub cost: Option<f64>,
    pub currency: Option<String>,
    pub created_at: String,
    pub elapsed_ms: Option<u32>,
    pub status: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamReceipt {
    pub member_id: String,
    pub request_id: String,
    pub at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type, Default)]
#[serde(rename_all = "camelCase")]
pub struct TeamMessage {
    pub id: String,
    pub room_id: String,
    pub seq: u32,
    pub generation: u32,
    pub turn_id: String,
    pub run_id: Option<String>,
    pub author: Option<TeamIdentity>,
    pub body: String,
    pub created_at: String,
    pub quote_id: Option<String>,
    pub quote_file_id: Option<String>,
    pub mentions: Vec<String>,
    pub file_ids: Vec<String>,
    pub task_ids: Vec<String>,
    pub target_ids: Vec<String>,
    pub receipts: Vec<TeamReceipt>,
    pub unread: bool,
    pub legacy: bool,
}

#[derive(Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamMessageQuery {
    pub room_id: String,
    pub generation: u32,
    pub after: u32,
    pub through: Option<u32>,
    pub message_id: Option<String>,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TeamMessagePage {
    pub revision: u32,
    pub through: u32,
    pub more: bool,
    pub messages: Vec<TeamMessage>,
}

fn upgrade_member(m: &mut Value) {
    if let Some(object) = m.as_object_mut() {
        object.remove("manual");
        for key in ["position", "avatar", "customStyle"] {
            object.entry(key).or_insert(json!(""));
        }
        object.entry("style").or_insert(json!("自然均衡"));
    }
}

// Legacy member forms stored the job title above the original responsibility prompt.
fn legacy_position(member: &TeamMember) -> Option<&str> {
    let (heading, prompt) = member.role.trim().split_once("你是一名")?;
    let title = heading.trim();
    if title.is_empty()
        || !heading.ends_with(char::is_whitespace)
        || title == member.name.trim()
        || !title
            .chars()
            .all(|c| c.is_alphanumeric() || " /+·-".contains(c))
    {
        return None;
    }
    let prompt = prompt.trim_start();
    (prompt.starts_with(title) || (title == "UI 美工" && prompt.starts_with("UI 视觉设计师")))
        .then_some(title)
}

impl TeamState {
    pub(crate) fn decode(bytes: &[u8]) -> AppResult<Self> {
        let mut raw: Value =
            serde_json::from_slice(bytes).map_err(|_| invalid("团队存档格式无效"))?;
        let previous = raw.get("schemaVersion").is_none();
        if previous {
            for m in raw["members"]
                .as_array_mut()
                .ok_or_else(|| invalid("缺少成员记录"))?
            {
                upgrade_member(m);
            }
            for r in raw["rooms"]
                .as_array_mut()
                .ok_or_else(|| invalid("缺少群记录"))?
            {
                r["showNames"] = json!(true);
                r["about"] = json!("");
                r["avatar"] = json!("");
                r["notice"] = json!("仅重要消息");
                r["version"] = json!(1);
                r["generation"] = json!(0);
            }
            for t in raw["turns"]
                .as_array_mut()
                .ok_or_else(|| invalid("缺少历史记录"))?
            {
                for m in t["roster"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("缺少成员快照"))?
                {
                    upgrade_member(m);
                }
                t["legacy"] = json!(true);
                t["sourceId"] = t["id"].clone();
                t["generation"] = json!(0);
                t["fileIds"] = json!([]);
                t["requestIds"] = json!([]);
                t["usage"] = json!([]);
                t["contextIds"] = json!([]);
                t["contextRefs"] = json!([]);
                t["paused"] = json!(false);
                for j in t["jobs"]
                    .as_array_mut()
                    .ok_or_else(|| invalid("缺少执行记录"))?
                {
                    j["reply"] = json!("");
                }
                t["planRevision"] = json!(0);
                t["title"] = json!("");
                if active(t["status"].as_str().unwrap_or_default()) {
                    t["status"] = json!("interrupted");
                    for job in t["jobs"]
                        .as_array_mut()
                        .ok_or_else(|| invalid("缺少执行步骤"))?
                    {
                        if active(job["status"].as_str().unwrap_or_default()) {
                            job["status"] = json!("interrupted");
                        }
                    }
                }
            }
            raw["schemaVersion"] = json!(SCHEMA);
            raw["messages"] = json!([]);
            raw["files"] = json!([]);
            raw["notes"] = json!([]);
        }
        require(
            raw["schemaVersion"] == SCHEMA,
            "团队记录版本不兼容，请使用对应版本打开",
        )?;
        let mut data: Self = serde_json::from_value(raw).map_err(|_| invalid("团队存档不完整"))?;
        for member in &mut data.members {
            if member.position.trim().is_empty()
                && let Some(title) = legacy_position(member)
            {
                member.position = title.to_owned();
            }
        }
        if previous {
            for i in 0..data.turns.len() {
                let mut t = data.turns[i].clone();
                if data
                    .rooms
                    .iter()
                    .any(|r| r.id == t.room_id && r.project_id != t.project_id)
                {
                    t.generation = u32::MAX;
                }
                if matches!(t.mode.as_str(), "dispatch" | "selected")
                    && t.jobs.iter().any(|j| {
                        !j.goal.trim().is_empty()
                            && !j.acceptance.trim().is_empty()
                            && !j.proof.is_empty()
                    })
                {
                    t.task_id = Some(t.id.clone());
                    t.plan_revision = 1;
                }
                data.append_user(&t)?;
                if !t.summary.is_empty() {
                    let author = if t.mode == "selected" {
                        t.jobs.first().map(|j| j.member_id.as_str())
                    } else {
                        Some(t.leader_id.as_str())
                    };
                    if let Some(member) = t.roster.iter().find(|m| Some(m.id.as_str()) == author) {
                        data.append_reply(&t, member, &t.summary, "legacy", &[])?;
                    }
                }
                data.turns[i] = t;
            }
        }
        let mut watermarks = HashMap::new();
        let mut identities = HashSet::new();
        for m in &data.messages {
            let seq = watermarks.entry((&m.room_id, m.generation)).or_insert(0);
            *seq = increment(*seq)?;
            require(
                *seq == m.seq && identities.insert(&m.id),
                "消息序号或标识冲突，原存档已保留",
            )?;
        }
        data.sanitize_note_sources();
        Ok(data)
    }

    pub(super) fn versioned(&mut self) {
        self.schema_version = SCHEMA;
    }

    pub(super) fn watermark(&self, room: &str, generation: u32) -> u32 {
        self.messages
            .iter()
            .rev()
            .find(|m| m.room_id == room && m.generation == generation)
            .map_or(0, |m| m.seq)
    }

    pub(super) fn page(&self, q: &TeamMessageQuery) -> AppResult<TeamMessagePage> {
        require(
            self.rooms
                .iter()
                .any(|r| r.id == q.room_id && r.generation == q.generation),
            "群或项目已变更",
        )?;
        let latest = self.watermark(&q.room_id, q.generation);
        let through = q.through.unwrap_or(latest);
        require(through <= latest && q.after <= through, "消息水位无效")?;
        let mut iter = self.messages.iter().filter(|m| {
            m.room_id == q.room_id
                && m.generation == q.generation
                && m.seq > q.after
                && m.seq <= through
                && q.message_id.as_ref().is_none_or(|id| *id == m.id)
        });
        let messages: Vec<_> = iter.by_ref().take(64).cloned().collect();
        require(
            q.message_id.is_none() || !messages.is_empty(),
            "消息不存在或不在当前群",
        )?;
        Ok(TeamMessagePage {
            revision: self.revision,
            through,
            more: iter.next().is_some(),
            messages,
        })
    }

    pub(super) fn validate_quote(
        &self,
        room: &TeamRoom,
        id: Option<&str>,
        file: Option<&str>,
    ) -> AppResult<()> {
        if let Some(file_id) = file {
            self.room_file(room, file_id)?;
        }
        match id {
            None => require(file.is_none(), "请指定文件所属消息"),
            Some(id) => require(
                self.messages.iter().any(|m| {
                    m.id == id
                        && m.room_id == room.id
                        && m.generation == room.generation
                        && file.is_none_or(|f| m.file_ids.iter().any(|i| i == f))
                }),
                "被引用的消息或文件不可用",
            ),
        }
    }

    pub(super) fn append_user(&mut self, t: &TeamTurn) -> AppResult<()> {
        let seq = increment(self.watermark(&t.room_id, t.generation))?;
        self.messages.push(TeamMessage {
            id: t.source_id.clone(),
            room_id: t.room_id.clone(),
            seq,
            turn_id: t.id.clone(),
            generation: t.generation,
            body: t.text.clone(),
            created_at: t.created_at.clone(),
            quote_id: t.quote_id.clone(),
            quote_file_id: t.quote_file_id.clone(),
            mentions: t.mentions.clone(),
            file_ids: t.file_ids.clone(),
            task_ids: t.task_id.iter().cloned().collect(),
            legacy: t.legacy,
            target_ids: if t.legacy { vec![] } else { t.mentions.clone() },
            ..Default::default()
        });
        Ok(())
    }

    pub(super) fn append_reply(
        &mut self,
        t: &TeamTurn,
        member: &TeamMember,
        body: &str,
        key: &str,
        files: &[String],
    ) -> AppResult<()> {
        let digest = Sha256::digest(format!("{}:{}:{}", t.id, member.id, key));
        let id = uuid::Uuid::from_slice(&digest[..16])
            .map_err(|_| invalid("回复标识无效"))?
            .to_string();
        if self.messages.iter().any(|m| m.id == id) {
            return Ok(());
        }
        let seq = increment(self.watermark(&t.room_id, t.generation))?;
        self.messages.push(TeamMessage {
            id,
            room_id: t.room_id.clone(),
            seq,
            turn_id: t.id.clone(),
            run_id: (!t.legacy).then(|| key.to_string()),
            generation: t.generation,
            author: Some(member.into()),
            body: body.to_owned(),
            created_at: if t.legacy {
                t.created_at.clone()
            } else {
                chrono::Utc::now().to_rfc3339()
            },
            file_ids: files.to_vec(),
            task_ids: t.task_id.iter().cloned().collect(),
            unread: !t.legacy || t.unread,
            legacy: t.legacy,
            ..Default::default()
        });
        Ok(())
    }

    pub(super) fn mark_seen(
        &mut self,
        room_id: &str,
        generation: u32,
        ids: &[String],
    ) -> AppResult<()> {
        require(
            self.rooms
                .iter()
                .any(|r| r.id == room_id && r.generation == generation),
            "群或项目已变更",
        )?;
        let wanted: HashSet<_> = ids.iter().collect();
        let mut seen: Vec<_> = self
            .messages
            .iter_mut()
            .filter(|m| {
                m.room_id == room_id
                    && m.generation == generation
                    && wanted.contains(&m.id)
                    && m.author.is_some()
            })
            .collect();
        require(seen.len() == wanted.len(), "已读记录超出当前群范围")?;
        for m in &mut seen {
            m.unread = false;
        }
        for t in self
            .turns
            .iter_mut()
            .filter(|t| t.room_id == room_id && t.generation == generation && t.unread)
        {
            t.unread = self.messages.iter().any(|m| m.turn_id == t.id && m.unread);
        }
        Ok(())
    }
}
