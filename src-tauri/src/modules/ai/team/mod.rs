use super::{agent::AgentAction, agent_questions::AgentQuestionBatch, chat::AiChatMessage};
use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamMember {
    pub id: String,
    pub name: String,
    pub role: String,
    pub model_id: String,
    pub category: String,
    pub position: String,
    pub avatar: String,
    pub style: String,
    pub custom_style: String,
    #[serde(default)]
    #[specta(optional)]
    pub read_only: bool,
    pub skill_ids: Option<Vec<String>>,
    pub mcp_plugin_ids: Option<Vec<String>>,
}
impl Default for TeamMember {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            role: String::new(),
            model_id: String::new(),
            category: String::new(),
            read_only: false,
            skill_ids: None,
            mcp_plugin_ids: None,
            position: String::new(),
            avatar: String::new(),
            style: "自然均衡".into(),
            custom_style: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamRoom {
    pub id: String,
    pub name: String,
    pub member_ids: Vec<String>,
    pub leader_id: String,
    pub project_id: Option<String>,
    pub roles: HashMap<String, String>,
    pub avatar: String,
    pub about: String,
    pub show_names: bool,
    pub notice: String,
    pub version: u32,
    pub generation: u32,
}
impl Default for TeamRoom {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            member_ids: vec![],
            leader_id: String::new(),
            project_id: None,
            roles: HashMap::new(),
            avatar: String::new(),
            about: String::new(),
            show_names: true,
            notice: "仅重要消息".into(),
            version: 0,
            generation: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase")]
pub struct TeamJob {
    pub id: String,
    pub member_id: String,
    pub goal: String,
    pub acceptance: String,
    pub proof: String,
    pub depends_on: Vec<String>,
    pub status: String,
    pub report: String,
    pub reply: String,
    pub run_ids: Vec<String>,
    #[serde(skip_deserializing)]
    pub attempts: Vec<AiChatMessage>,
    #[serde(skip_deserializing)]
    pub question: Option<AgentQuestionBatch>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase")]
pub struct TeamTurn {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub planner_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub forward_file_id: Option<String>,
    pub id: String,
    pub room_id: String,
    pub text: String,
    pub mode: String,
    pub reason: String,
    pub status: String,
    pub summary: String,
    pub created_at: String,
    pub unread: bool,
    pub jobs: Vec<TeamJob>,
    pub mentions: Vec<String>,
    pub materials: Vec<String>,
    pub roster: Vec<TeamMember>,
    pub leader_id: String,
    pub project_id: Option<String>,
    pub history: Vec<String>,
    pub generation: u32,
    pub source_id: String,
    pub task_id: Option<String>,
    pub plan_revision: u32,
    pub file_ids: Vec<String>,
    pub quote_id: Option<String>,
    pub quote_file_id: Option<String>,
    pub legacy: bool,
    pub request_ids: Vec<String>,
    pub title: String,
    pub note_error: Option<String>,
    pub context_ids: Vec<String>,
    pub context_refs: Vec<String>,
    pub usage: Vec<TeamRequestUsage>,
    pub previous_id: Option<String>,
    pub paused: bool,
    #[serde(default)]
    pub synthesize: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub exchanges: Vec<TeamExchange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub excluded_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub pending_usage: Vec<TeamUsageLookup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub indexed_artifact_runs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub consumed_notes: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamState {
    pub members: Vec<TeamMember>,
    pub rooms: Vec<TeamRoom>,
    pub categories: Vec<String>,
    pub turns: Vec<TeamTurn>,
    pub revision: u32,
    pub messages: Vec<TeamMessage>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    #[specta(optional)]
    pub message_watermarks: HashMap<String, u32>,
    pub files: Vec<TeamFile>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    #[specta(optional)]
    pub removed_artifacts: HashMap<String, HashSet<String>>,
    pub schema_version: u32,
    pub notes: Vec<TeamNote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub rates: Vec<TeamRate>,
}
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TeamAction {
    SetPrice {
        room_id: String,
        generation: u32,
        key: String,
        version: u32,
        price: Option<TeamPrice>,
    },
    SaveMember {
        member: TeamMember,
    },
    SaveRoom {
        room: TeamRoom,
    },
    DeleteMember {
        member_id: String,
    },
    DeleteRoom {
        room_id: String,
    },
    Category {
        from: String,
        to: String,
    },
    Send {
        id: String,
        room_id: String,
        text: String,
        mentions: Vec<String>,
        materials: Vec<String>,
        file_ids: Vec<String>,
        quote_id: Option<String>,
        quote_file_id: Option<String>,
        generation: u32,
    },
    Read {
        room_id: String,
        generation: u32,
        message_ids: Vec<String>,
    },
    Note {
        edit: TeamNoteEdit,
    },
    Pause {
        turn_id: String,
        paused: bool,
    },
    Cancel {
        turn_id: String,
    },
    Retry {
        turn_id: String,
        job_id: String,
    },
    Control {
        turn_id: String,
        job_id: String,
        action: AgentAction,
    },
}
fn invalid(message: &str) -> AppErrorDto {
    AppErrorDto::new("ai.team_invalid", message)
}
fn require(ok: bool, message: &str) -> AppResult<()> {
    if ok { Ok(()) } else { Err(invalid(message)) }
}
fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}
const RECHECK_DEPENDENCY: &str = "上游已变更，原版结果只保留在历史中。请确认后复核本步骤";
const RESUME_PENDING: &str = "上次中断时尚未执行，等待继续原计划";

fn active(status: &str) -> bool {
    matches!(
        status,
        "planning"
            | "queued"
            | "waiting"
            | "running"
            | "pausing"
            | "paused"
            | "inherited"
            | "summarizing"
            | "cancelling"
    )
}
impl TeamState {
    fn turn(&self, id: &str) -> AppResult<&TeamTurn> {
        self.turns
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| invalid("找不到该轮群消息"))
    }
    fn turn_mut(&mut self, id: &str) -> AppResult<&mut TeamTurn> {
        self.turns
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| invalid("找不到该轮群消息"))
    }
    fn change(&mut self, action: TeamAction) -> AppResult<Option<String>> {
        use TeamAction::*;
        match action {
            SaveMember { mut member } => {
                member.name = member.name.trim().into();
                member.position = member.position.trim().into();
                require(
                    matches!(
                        member.style.as_str(),
                        "自然均衡"
                            | "简短干练"
                            | "耐心细致"
                            | "严谨专业"
                            | "轻松活泼"
                            | "温和友善"
                            | "直率务实"
                            | "自定义"
                    ) && (member.style != "自定义" || !member.custom_style.trim().is_empty()),
                    "请选择有效的表达风格或填写自定义风格",
                )?;
                require(
                    !member.position.is_empty()
                        || self
                            .members
                            .iter()
                            .any(|m| m.id == member.id && m.position.is_empty()),
                    "请填写岗位或身份",
                )?;
                require(valid_avatar(&member.avatar), "头像标识无效")?;
                require(
                    valid_id(&member.id)
                        && !member.name.is_empty()
                        && !member.model_id.trim().is_empty(),
                    "请填写成员姓名并选择模型",
                )?;
                require(
                    member.category.is_empty() || self.categories.contains(&member.category),
                    "分类不存在",
                )?;
                if let Some(ids) = &member.skill_ids {
                    let mut unique = HashSet::new();
                    require(
                        ids.iter()
                            .all(|id| super::skills::valid_skill_id(id) && unique.insert(id)),
                        "Skill 标识无效或重复",
                    )?;
                }
                if let Some(ids) = &member.mcp_plugin_ids {
                    crate::modules::mcp_plugins::validate_agent_plugin_ids(ids)?;
                }
                if let Some(m) = self.members.iter_mut().find(|m| m.id == member.id) {
                    *m = member
                } else {
                    self.members.push(member)
                }
            }
            SaveRoom { mut room } => {
                room.name = room.name.trim().into();
                require(
                    valid_avatar(&room.avatar)
                        && matches!(room.notice.as_str(), "仅重要消息" | "全部消息" | "免打扰"),
                    "群头像或通知设置无效",
                )?;
                let ids: HashSet<_> = room.member_ids.iter().collect();
                require(
                    valid_id(&room.id)
                        && !room.name.is_empty()
                        && !ids.is_empty()
                        && ids.len() == room.member_ids.len()
                        && ids
                            .iter()
                            .all(|id| self.members.iter().any(|m| m.id == **id))
                        && room.roles.keys().all(|id| ids.contains(id)),
                    "请检查群名与群成员",
                )?;
                if room.member_ids.len() == 1 {
                    room.leader_id = room.member_ids[0].clone();
                }
                require(ids.contains(&room.leader_id), "请选择群内主控")?;
                if let Some(r) = self.rooms.iter_mut().find(|r| r.id == room.id) {
                    require(
                        !self
                            .turns
                            .iter()
                            .any(|t| t.room_id == room.id && active(&t.status))
                            || (r.project_id == room.project_id
                                && r.member_ids.iter().all(|id| ids.contains(id))),
                        "请先停止当前协作再调整成员或项目",
                    )?;
                    require(
                        r.version == room.version && r.generation == room.generation,
                        "群资料已变更，请重新载入后再保存",
                    )?;
                    room.version = increment(r.version)?;
                    if r.project_id != room.project_id {
                        room.generation = increment(r.generation)?;
                    }
                    *r = room
                } else {
                    require(room.version == 0 && room.generation == 0, "群资料已失效")?;
                    room.version = 1;
                    self.rooms.push(room)
                }
            }
            DeleteMember { member_id } => {
                require(
                    !self.rooms.iter().any(|r| r.member_ids.contains(&member_id)),
                    "请先将成员移出群组",
                )?;
                self.members.retain(|m| m.id != member_id);
            }
            DeleteRoom { room_id } => {
                require(
                    !self
                        .turns
                        .iter()
                        .any(|t| t.room_id == room_id && active(&t.status)),
                    "请先停止群组中的任务",
                )?;
                self.rooms.retain(|r| r.id != room_id);
                self.turns.retain(|t| t.room_id != room_id);
                self.messages.retain(|m| m.room_id != room_id);
                self.files.retain(|m| m.room_id != room_id);
                self.removed_artifacts.remove(&room_id);
                self.notes.retain(|m| m.room_id != room_id);
                self.rates.retain(|m| m.room_id != room_id);
            }
            Category { from, to } => {
                let to = to.trim().to_string();
                require(
                    (!from.is_empty() || !to.is_empty())
                        && (from.is_empty() || self.categories.contains(&from))
                        && (to.is_empty() || !self.categories.contains(&to)),
                    "分类为空、已存在或已移除",
                )?;
                if !from.is_empty() {
                    self.categories.retain(|c| c != &from);
                    for m in self.members.iter_mut().filter(|m| m.category == from) {
                        m.category = to.clone();
                    }
                }
                if !to.is_empty() {
                    self.categories.push(to)
                }
            }
            Send {
                id,
                room_id,
                text,
                mentions,
                materials,
                file_ids,
                generation,
                quote_id,
                quote_file_id,
            } => {
                if let Some(t) = self.turns.iter().find(|t| t.id == id) {
                    require(
                        !t.legacy
                            && self
                                .rooms
                                .iter()
                                .any(|room| room.id == room_id && room.generation == generation),
                        "消息所关联的项目已变更",
                    )?;
                    require(
                        t.room_id == room_id
                            && t.text == text
                            && t.mentions == mentions
                            && t.materials == materials
                            && t.file_ids == file_ids
                            && t.generation == generation
                            && t.quote_id == quote_id
                            && t.quote_file_id == quote_file_id,
                        "消息标识重复",
                    )?;
                    return Ok(None);
                }
                let room = self
                    .rooms
                    .iter()
                    .find(|r| r.id == room_id)
                    .ok_or_else(|| invalid("群组不存在"))?;
                require(generation == room.generation, "群项目已变更，请重新发送")?;
                self.validate_files(room, &file_ids)?;
                self.validate_quote(room, quote_id.as_deref(), quote_file_id.as_deref())?;
                require(
                    valid_id(&id)
                        && !self.messages.iter().any(|m| m.id == id)
                        && (!text.trim().is_empty()
                            || !file_ids.is_empty()
                            || !materials.is_empty())
                        && mentions.iter().all(|m| room.member_ids.contains(m))
                        && mentions.iter().collect::<HashSet<_>>().len() == mentions.len(),
                    "消息或指定成员无效",
                )?;
                let mut roster = vec![];
                for mid in &room.member_ids {
                    let mut m = self
                        .members
                        .iter()
                        .find(|m| m.id == *mid)
                        .cloned()
                        .ok_or_else(|| invalid("群成员已失效"))?;
                    if let Some(role) = room.roles.get(mid).filter(|r| !r.trim().is_empty()) {
                        m.role = role.clone();
                    }
                    roster.push(m)
                }
                let mut turn = TeamTurn {
                    id: id.clone(),
                    room_id,
                    source_id: id.clone(),
                    file_ids,
                    generation,
                    quote_id,
                    quote_file_id,
                    text,
                    mentions,
                    materials,
                    roster,
                    project_id: room.project_id.clone(),
                    leader_id: room.leader_id.clone(),
                    status: "planning".into(),
                    created_at: chrono::Utc::now().to_rfc3339(),
                    ..Default::default()
                };
                turn.planner_id = Some(routing::planner_id(&turn)?.to_owned());
                self.prepare_context(&mut turn);
                self.append_user(&turn)?;
                if self.reply_with_progress(&mut turn)? {
                    self.turns.push(turn);
                    return Ok(None);
                }
                self.turns.push(turn);
                return Ok(Some(id));
            }
            Read {
                room_id,
                generation,
                message_ids,
            } => self.mark_seen(&room_id, generation, &message_ids)?,
            Note { edit } => self.revise_note(edit)?,
            SetPrice {
                room_id,
                generation,
                key,
                version,
                price,
            } => self.set_price(room_id, generation, key, version, price)?,
            Pause { turn_id, paused } => {
                let turn = self.turn_mut(&turn_id)?;
                require(
                    !turn.legacy
                        && active(&turn.status)
                        && !matches!(
                            turn.status.as_str(),
                            "cancelling" | "summarizing" | "planning"
                        )
                        && turn.task_id.is_some(),
                    "此任务不在可暂停的执行阶段",
                )?;
                turn.paused = paused;
                turn.status = if paused { "pausing" } else { "running" }.into();
            }
            Cancel { turn_id } => {
                let t = self.turn_mut(&turn_id)?;
                require(active(&t.status), "任务已结束")?;
                t.status = "cancelled".into();
                t.summary = "已取消".into();
                for j in &mut t.jobs {
                    if active(&j.status) {
                        j.status = "cancelled".into();
                        j.question = None;
                    }
                }
            }
            Retry {
                ref turn_id,
                ref job_id,
            } => {
                let old = self.turn(turn_id)?;
                require(
                    old.task_id.is_none()
                        || !self.turns.iter().any(|t| {
                            t.room_id == old.room_id
                                && t.generation == old.generation
                                && t.task_id == old.task_id
                                && t.plan_revision > old.plan_revision
                        }),
                    "已有新计划，请在最新记录中继续",
                )?;
                require(
                    old.status != "summarizing",
                    "主控正在汇总，请待本轮汇总后重试",
                )?;
                require(
                    self.rooms.iter().any(|r| {
                        r.id == old.room_id
                            && r.project_id == old.project_id
                            && r.generation == old.generation
                            && !old.legacy
                            && old.roster.iter().all(|m| r.member_ids.contains(&m.id))
                    }),
                    "项目或参与范围已改变，请重新发送",
                )?;
                self.refresh_context(turn_id)?;
                let t = self.turn_mut(turn_id)?;
                if job_id.is_empty()
                    && t.jobs.is_empty()
                    && matches!(t.status.as_str(), "failed" | "cancelled")
                {
                    t.status = "planning".into();
                } else {
                    let index = t
                        .jobs
                        .iter()
                        .position(|j| j.id == *job_id)
                        .ok_or_else(|| invalid("任务不存在"))?;
                    let target = t.page_recheck_target(&t.jobs[index]).unwrap_or(index);
                    let job = &mut t.jobs[target];
                    require(
                        matches!(job.status.as_str(), "failed" | "cancelled"),
                        "当前任务状态已改变",
                    )?;
                    job.status = "queued".into();
                    job.report.clear();
                    for j in &mut t.jobs {
                        if j.status == "blocked" {
                            j.status = "queued".into();
                        }
                    }
                    t.status = "queued".into();
                }
                t.summary.clear();
                return Ok(Some(turn_id.clone()));
            }
            Control { .. } => return Err(invalid("授权请求必须交给当前运行")),
        }
        Ok(None)
    }
}
mod billing;
mod context;
mod coordinator;
pub use billing::{TeamPrice, TeamRate};
mod cooperation;
pub(crate) use cooperation::PageReview;
pub use cooperation::TeamExchange;
mod delivery;
mod notices;
fn increment(value: u32) -> AppResult<u32> {
    value
        .checked_add(1)
        .ok_or_else(|| invalid("数据版本已达到存储边界"))
}
fn valid_avatar(avatar: &str) -> bool {
    avatar
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}
mod files;
pub use files::*;
mod notes;
pub use notes::*;
mod legacy;
mod messages;
mod progress;
pub use messages::*;
mod prompts;
mod routing;
mod scheduler;
pub use scheduler::TeamService;

#[cfg(test)]
mod tests;
