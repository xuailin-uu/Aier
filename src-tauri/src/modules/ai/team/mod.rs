use super::{agent::AgentAction, agent_questions::AgentQuestionBatch, chat::AiChatMessage};
use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamMember {
    pub id: String,
    pub name: String,
    pub role: String,
    pub model_id: String,
    pub category: String,
    pub manual: bool,
    pub skill_ids: Option<Vec<String>>,
    pub mcp_plugin_ids: Option<Vec<String>>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamRoom {
    pub id: String,
    pub name: String,
    pub member_ids: Vec<String>,
    pub leader_id: String,
    pub project_id: Option<String>,
    pub roles: HashMap<String, String>,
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
    pub run_ids: Vec<String>,
    #[serde(skip_deserializing)]
    pub attempts: Vec<AiChatMessage>,
    #[serde(skip_deserializing)]
    pub question: Option<AgentQuestionBatch>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase")]
pub struct TeamTurn {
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
}
#[derive(Clone, Debug, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamState {
    pub members: Vec<TeamMember>,
    pub rooms: Vec<TeamRoom>,
    pub categories: Vec<String>,
    pub turns: Vec<TeamTurn>,
    pub revision: u32,
}
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TeamAction {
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
    },
    Read {
        turn_id: String,
    },
    Cancel {
        turn_id: String,
    },
    Retry {
        turn_id: String,
        job_id: String,
    },
    Accept {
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
fn active(status: &str) -> bool {
    matches!(
        status,
        "planning" | "queued" | "waiting" | "running" | "summarizing" | "cancelling"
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
                                && r.member_ids == room.member_ids
                                && r.leader_id == room.leader_id),
                        "请先停止当前协作再调整成员或项目",
                    )?;
                    *r = room
                } else {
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
            } => {
                if let Some(t) = self.turns.iter().find(|t| t.id == id) {
                    require(
                        t.room_id == room_id
                            && t.text == text
                            && t.mentions == mentions
                            && t.materials == materials,
                        "消息标识重复",
                    )?;
                    return Ok(None);
                }
                let room = self
                    .rooms
                    .iter()
                    .find(|r| r.id == room_id)
                    .ok_or_else(|| invalid("群组不存在"))?;
                require(
                    valid_id(&id)
                        && !text.trim().is_empty()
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
                routing::planner_id(&turn)?;
                turn.history = self.history(&turn);
                self.turns.push(turn);
                return Ok(Some(id));
            }
            Read { turn_id } => self.turn_mut(&turn_id)?.unread = false,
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
            }
            | Accept {
                ref turn_id,
                ref job_id,
            } => {
                let manual = matches!(action, Accept { .. });
                let old = self.turn(turn_id)?;
                require(
                    old.status != "summarizing",
                    "主控正在汇总，请待本轮汇总后重试",
                )?;
                require(
                    self.rooms.iter().any(|r| {
                        r.id == old.room_id
                            && r.project_id == old.project_id
                            && old.roster.iter().all(|m| r.member_ids.contains(&m.id))
                    }),
                    "项目或参与范围已改变，请重新发送",
                )?;
                let history = self.history(old);
                let t = self.turn_mut(turn_id)?;
                t.history = history;
                if job_id.is_empty()
                    && !manual
                    && t.jobs.is_empty()
                    && matches!(t.status.as_str(), "failed" | "cancelled")
                {
                    t.status = "planning".into();
                } else {
                    let job = t
                        .jobs
                        .iter_mut()
                        .find(|j| j.id == *job_id)
                        .ok_or_else(|| invalid("任务不存在"))?;
                    require(
                        if manual {
                            job.status == "waiting"
                        } else {
                            matches!(job.status.as_str(), "failed" | "cancelled")
                        },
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
    fn history(&self, turn: &TeamTurn) -> Vec<String> {
        self.turns
            .iter()
            .take_while(|t| t.id != turn.id)
            .filter(|t| {
                t.room_id == turn.room_id
                    && t.project_id == turn.project_id
                    && t.id != turn.id
                    && !t.summary.is_empty()
                    && (t.mode != "selected"
                        || (!turn.mentions.is_empty()
                            && turn
                                .mentions
                                .iter()
                                .all(|id| t.jobs.iter().any(|j| j.member_id == *id))))
                    && matches!(t.status.as_str(), "done" | "partial")
            })
            .map(|t| format!("{}\n{}", t.text, t.summary))
            .collect()
    }
}

mod prompts;
mod routing;
mod scheduler;
pub use scheduler::TeamService;

#[cfg(test)]
mod tests;
