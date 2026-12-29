use super::*;
use crate::modules::ai::{
    agent::{AgentToolCall, AgentToolStatus},
    chat::AiChatMessageStatus,
};
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Proposal {
    Dispatch {
        #[serde(default)]
        title: String,
        leader_id: String,
        reason: String,
        jobs: Vec<Assignment>,
        #[serde(default)]
        excluded_ids: Vec<String>,
    },
    Selected {
        #[serde(default)]
        title: String,
        member_ids: Vec<String>,
        reason: String,
        jobs: Vec<Assignment>,
        #[serde(default)]
        excluded_ids: Vec<String>,
    },
    Reply {
        file_id: Option<String>,
        member_ids: Vec<String>,
        #[serde(default)]
        reason: String,
    },
    Discuss {
        reason: String,
    },
    Clarify {
        question: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Assignment {
    id: String,
    member_id: String,
    goal: String,
    acceptance: String,
    proof: String,
    depends_on: Vec<String>,
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(raw: &str) -> AppResult<T> {
    let raw = raw.trim();
    let json = raw
        .strip_prefix("```json")
        .or_else(|| raw.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(raw);
    serde_json::from_str(json)
        .map_err(|_| invalid("模型回复不符合团队 JSON 协议，请检查字段、类型与必填项"))
}

fn participant<'a>(turn: &'a TeamTurn, id: &str) -> AppResult<&'a TeamMember> {
    turn.roster
        .iter()
        .find(|m| m.id == id)
        .ok_or_else(|| invalid("指派对象不在当前群组"))
}

fn unique(ids: &[String]) -> AppResult<HashSet<&str>> {
    let set: HashSet<_> = ids.iter().map(String::as_str).collect();
    if set.len() != ids.len() || set.iter().any(|id| id.trim().is_empty()) {
        return Err(invalid("标识不能为空或重复"));
    }
    Ok(set)
}

fn unambiguous(turn: &TeamTurn, m: &TeamMember) -> bool {
    turn.text.match_indices(&m.name).any(|(offset, _)| {
        !turn.roster.iter().any(|other| {
            other.id != m.id
                && other.name.len() >= m.name.len()
                && turn.text[offset..].starts_with(&other.name)
        })
    })
}

fn targets(turn: &TeamTurn) -> AppResult<Vec<&str>> {
    let mut rest = turn.text.trim_start();
    if !turn.mentions.is_empty() {
        unique(&turn.mentions)?;
        let mut used = HashSet::new();
        for id in &turn.mentions {
            let member = participant(turn, id)?;
            let role = if member.position.is_empty() {
                &member.name
            } else {
                &member.position
            };
            let needs_name = turn.roster.iter().any(|m| {
                m.id != member.id
                    && (if m.position.is_empty() {
                        &m.name
                    } else {
                        &m.position
                    }) == role
            });
            let marker = if needs_name {
                format!("@{role}·{}", member.name)
            } else {
                format!("@{role}")
            };
            fn position(m: &TeamMember) -> &str {
                match m.position.trim() {
                    "" => "未设置岗位",
                    value => value,
                }
            }
            let label = position(member);
            let peers = turn
                .roster
                .iter()
                .filter(|m| position(m) == label)
                .collect::<Vec<_>>();
            let display = if peers.len() > 1 {
                let index = peers
                    .iter()
                    .position(|m| m.id == member.id)
                    .ok_or_else(|| invalid("群成员已失效"))?;
                format!("@{label}（{}）", index + 1)
            } else {
                format!("@{label}")
            };
            require(
                [display, marker, format!("@{}", member.name)]
                    .iter()
                    .any(|prefix| {
                        turn.text.match_indices(prefix).any(|(at, _)| {
                            turn.text[at + prefix.len()..]
                                .chars()
                                .next()
                                .is_none_or(|c| c.is_whitespace() || "，,、。！？:：".contains(c))
                                && used.insert(at)
                        })
                    }),
                "点名成员与消息中的提及不一致",
            )?;
        }
        return Ok(turn.mentions.iter().map(String::as_str).collect());
    }
    let mut ids = vec![];
    while let Some(text) = rest.strip_prefix('@') {
        let Some(member) = turn
            .roster
            .iter()
            .filter(|m| text.starts_with(&m.name))
            .max_by_key(|m| m.name.len())
        else {
            return Err(invalid("无法确认 @ 成员，请从群组成员中选择"));
        };
        if turn
            .roster
            .iter()
            .any(|m| m.id != member.id && m.name == member.name)
        {
            return Err(invalid("群内有同名成员，请从列表点名"));
        }
        ids.push(member.id.as_str());
        rest = text[member.name.len()..]
            .trim_start_matches(|c: char| c.is_whitespace() || "，,、".contains(c));
    }
    Ok(ids)
}

pub(super) fn explicitly_excluded(turn: &TeamTurn, m: &TeamMember) -> bool {
    turn.text.match_indices(&m.name).any(|(index, _)| {
        let prefix = turn.text[..index].trim_end();
        let suffix = turn.text[index + m.name.len()..].trim_start();
        [
            "排除",
            "不要让",
            "不让",
            "不包括",
            "除去",
            "不需要",
            "别让",
            "不要叫",
            "跳过",
        ]
        .iter()
        .any(|signal| prefix.ends_with(signal))
            || [
                "不参与",
                "不要参与",
                "不用参与",
                "别参与",
                "除外",
                "不用做",
                "先不做",
            ]
            .iter()
            .any(|signal| suffix.starts_with(signal))
            || (prefix.ends_with('除') || prefix.ends_with("除了"))
                && (suffix.starts_with("外") || suffix.starts_with("以外"))
    })
}

pub(super) fn planner_id(turn: &TeamTurn) -> AppResult<String> {
    let leader = participant(turn, &turn.leader_id)?;
    if let Some(&id) = targets(turn)?.first() {
        require(
            !explicitly_excluded(turn, participant(turn, id)?),
            "点名与排除成员相互冲突",
        )?;
        return Ok(id.to_owned());
    }
    let excluded = |m: &TeamMember| explicitly_excluded(turn, m);
    if let Some(m) = turn
        .roster
        .iter()
        .filter(|m| unambiguous(turn, m) && !excluded(m))
        .min_by_key(|m| turn.text.find(&m.name))
    {
        return Ok(m.id.clone());
    }
    if !excluded(leader) {
        return Ok(leader.id.clone());
    }
    turn.roster
        .iter()
        .find(|m| !excluded(m))
        .map(|m| m.id.clone())
        .ok_or_else(|| invalid("未找到可参与的成员，请从提及列表选择"))
}

fn validate_deps(jobs: &[Assignment]) -> AppResult<()> {
    let mut remaining = HashMap::new();
    let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut ready = Vec::new();
    for j in jobs {
        if j.id.trim().is_empty()
            || remaining
                .insert(j.id.as_str(), j.depends_on.len())
                .is_some()
        {
            return Err(invalid("任务 ID 为空或重复"));
        }
        if j.depends_on.is_empty() {
            ready.push(j.id.as_str());
        }
        for dependency in unique(&j.depends_on)? {
            next.entry(dependency).or_default().push(&j.id);
        }
    }
    if next.keys().any(|key| !remaining.contains_key(key)) {
        return Err(invalid("任务依赖引用了不存在的任务"));
    }
    while let Some(id) = ready.pop() {
        remaining.remove(id);
        for child in next.remove(id).unwrap_or_default() {
            if let Some(degree) = remaining.get_mut(child) {
                *degree -= 1;
                if *degree == 0 {
                    ready.push(child);
                }
            }
        }
    }
    if !remaining.is_empty() {
        return Err(invalid("任务之间存在循环依赖"));
    }
    Ok(())
}

fn assign_speakers(
    turn: &mut TeamTurn,
    mode: &str,
    member_ids: Vec<String>,
    reason: String,
) -> AppResult<()> {
    let recipients = unique(&member_ids)?;
    let mentions = targets(turn)?;
    require(
        !recipients.is_empty()
            && (mentions.is_empty() || recipients == mentions.iter().copied().collect()),
        "回复成员与指定范围不一致",
    )?;
    let mut speakers = Vec::with_capacity(member_ids.len());
    for id in member_ids {
        require(
            !explicitly_excluded(turn, participant(turn, &id)?),
            "请勿让被排除的成员发言",
        )?;
        speakers.push(TeamJob {
            id: id.clone(),
            member_id: id,
            goal: turn.text.clone(),
            status: "queued".into(),
            ..Default::default()
        });
    }
    turn.mode = mode.into();
    turn.reason = reason;
    turn.jobs = speakers;
    turn.status = "queued".into();
    turn.summary.clear();
    Ok(())
}

pub(super) fn apply_plan(turn: &mut TeamTurn, raw: &str) -> AppResult<()> {
    participant(turn, &turn.leader_id)?;
    let (mode, proposed_title, reason, jobs, selected, excluded) = match decode::<Proposal>(raw)? {
        Proposal::Clarify { question } => {
            targets(turn)?;
            if question.trim().is_empty() {
                return Err(invalid("需要指出待澄清的问题"));
            }
            turn.status = "clarify".into();
            turn.summary = question;
            turn.jobs.clear();
            turn.mode.clear();
            turn.reason.clear();
            return Ok(());
        }
        Proposal::Reply {
            member_ids,
            reason,
            file_id,
        } => {
            require(
                file_id.is_none() || member_ids.len() == 1,
                "请由一位成员发送原文件",
            )?;
            turn.forward_file_id = file_id;
            return assign_speakers(turn, "reply", member_ids, reason);
        }
        Proposal::Discuss { reason } => {
            require(!reason.trim().is_empty(), "请说明为什么需要全员讨论")?;
            let members = turn.roster.iter().map(|m| m.id.clone()).collect();
            return assign_speakers(turn, "discuss", members, reason);
        }
        Proposal::Dispatch {
            title,
            leader_id,
            reason,
            jobs,
            excluded_ids,
        } => {
            if leader_id != turn.leader_id
                || excluded_ids.contains(&leader_id)
                || explicitly_excluded(turn, participant(turn, &leader_id)?)
            {
                return Err(invalid("主控不匹配或已被排除"));
            }
            ("dispatch", title, reason, jobs, None, excluded_ids)
        }
        Proposal::Selected {
            title,
            member_ids,
            reason,
            jobs,
            excluded_ids,
        } => (
            "selected",
            title,
            reason,
            jobs,
            Some(member_ids),
            excluded_ids,
        ),
    };
    let mentions = targets(turn)?;
    if jobs.is_empty() || reason.trim().is_empty() {
        return Err(invalid("分工必须包含任务和指派依据"));
    }
    let assigned: HashSet<_> = jobs.iter().map(|j| j.member_id.as_str()).collect();
    let excluded_set = unique(&excluded)?;
    for &id in &excluded_set {
        let member = participant(turn, id)?;
        if !unambiguous(turn, member) || assigned.contains(id) {
            return Err(invalid("排除依据不明确或排除成员仍被派单"));
        }
    }
    if !mentions.is_empty()
        && (assigned != mentions.iter().copied().collect()
            || (selected.is_none() && assigned.len() != turn.roster.len()))
    {
        return Err(invalid("分工必须严格匹配点名范围，不能擅自增减参与者"));
    }
    if let Some(ids) = &selected {
        if assigned != unique(ids)? {
            return Err(invalid("每位指定成员都必须有任务，其他成员不得参与"));
        }
        let all_remaining =
            !excluded.is_empty() && assigned.len() + excluded.len() == turn.roster.len();
        if mentions.is_empty() && !all_remaining {
            for id in ids {
                if !unambiguous(turn, participant(turn, id)?) {
                    return Err(invalid("无法从消息中唯一确认指定成员，请使用 @ 点名"));
                }
            }
        }
    }
    validate_deps(&jobs)?;
    require(
        !jobs.iter().any(|j| {
            j.proof == "markdown" && jobs.iter().any(|next| next.depends_on.contains(&j.id))
        }),
        "中间草稿请用 text，仅在最后交付时使用 markdown",
    )?;
    let mut checked = Vec::with_capacity(jobs.len());
    for j in jobs {
        require(
            !explicitly_excluded(turn, participant(turn, &j.member_id)?),
            "不能给排除的成员安排工作",
        )?;
        if j.goal.trim().is_empty()
            || j.acceptance.trim().is_empty()
            || !matches!(j.proof.as_str(), "command" | "tool" | "text" | "markdown")
        {
            return Err(invalid("任务缺少有效的目标、验收条件或证据类型"));
        }
        checked.push(TeamJob {
            id: j.id,
            member_id: j.member_id,
            goal: j.goal,
            acceptance: j.acceptance,
            proof: j.proof,
            depends_on: j.depends_on,
            status: "queued".into(),
            ..Default::default()
        });
    }
    turn.excluded_ids = excluded;
    turn.mode = mode.into();
    turn.reason = reason;
    turn.title = if proposed_title.trim().is_empty() {
        turn.text.clone()
    } else {
        proposed_title
    };
    turn.task_id.get_or_insert_with(|| turn.id.clone());
    turn.plan_revision = increment(turn.plan_revision)?;
    turn.jobs = checked;
    turn.status = "queued".into();
    turn.summary.clear();
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Report {
    job_id: String,
    #[serde(default)]
    reply: String,
    summary: String,
    completed: bool,
    blocker: String,
    evidence: Vec<String>,
    coordination: Option<super::cooperation::Request>,
}

fn command(call: &AgentToolCall) -> bool {
    matches!(
        call.name.as_str(),
        "execute" | "run_script" | "mcp__task_bash" | "ssh_bash"
    )
}

fn proved(call: &AgentToolCall) -> bool {
    if call.status != AgentToolStatus::Completed
        || call.id.starts_with("activity:")
        || matches!(call.name.as_str(), "write_todos" | "ask_user_question")
    {
        return false;
    }
    if !command(call) {
        return call.output.is_some() || call.output_ref.is_some();
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Exit {
        #[serde(default)]
        reused: bool,
        exit_code: i32,
        status: Option<String>,
        error: Option<String>,
    }
    call.output
        .as_deref()
        .and_then(|s| serde_json::from_str::<Exit>(s).ok())
        .is_some_and(|exit| {
            !exit.reused
                && exit.exit_code == 0
                && exit.error.is_none()
                && (call.name != "ssh_bash" || exit.status.as_deref() == Some("completed"))
        })
}

fn check_report(job: &TeamJob, message: &AiChatMessage) -> AppResult<(bool, String)> {
    let report: Report = decode(&message.content)?;
    if report.job_id != job.id || report.summary.trim().is_empty() {
        return Err(invalid("成员回执缺少结论或任务 ID 不匹配"));
    }
    if report.coordination.is_some() && (report.completed || report.blocker.trim().is_empty()) {
        return Err(invalid("协作请求必须说明尚未解决的问题"));
    }
    if !report.completed || !report.blocker.trim().is_empty() {
        let issue = if report.blocker.trim().is_empty() {
            "验收未通过"
        } else {
            report.blocker.trim()
        };
        return Ok((false, format!("{}。待协调：{issue}", report.summary.trim())));
    }
    let ids = unique(&report.evidence)?;
    let mut evidence = message
        .tool_calls
        .iter()
        .filter(|c| ids.is_empty() || ids.contains(c.id.as_str()));
    if !ids.is_empty()
        && ids
            .iter()
            .any(|id| !message.tool_calls.iter().any(|c| c.id == *id && proved(c)))
    {
        return Err(invalid("回执引用了不存在、未完成或失败的工具调用"));
    }
    if ids.is_empty()
        && message
            .tool_calls
            .iter()
            .any(|call| call.status != AgentToolStatus::Completed || command(call) && !proved(call))
    {
        return Err(invalid("有失败或未经核实的工具调用，请提供本次通过的证据"));
    }
    if !match job.proof.as_str() {
        "command" => evidence.filter(|call| command(call)).any(proved),
        "tool" => evidence.any(proved),
        "text" => true,
        "markdown" => {
            require(
                super::files::document_title(&report.summary).is_some(),
                "文档缺少一级标题或完整正文，请重新交付 Markdown 文档",
            )?;
            true
        }
        _ => false,
    } {
        return Err(invalid("缺少验收所需的成功工具回执或命令零退出码"));
    }
    Ok((true, report.summary))
}

pub(super) fn confirmed_report(job: &TeamJob, message: &AiChatMessage) -> bool {
    check_report(job, message).is_ok_and(|(ok, report)| ok && report == job.report)
}

fn internal_record(reply: &str) -> bool {
    let Ok(mut value) = decode::<serde_json::Value>(reply) else {
        return false;
    };
    let Some(fields) = value.as_object_mut() else {
        return false;
    };
    match fields.get("mode").and_then(serde_json::Value::as_str) {
        Some("control") => value["action"].is_string() && value["taskId"].is_string(),
        Some("remember") => value["text"].is_string(),
        Some("bundle") => value["actions"].is_array(),
        Some(_) => {
            super::coordinator::take_action_metadata(fields);
            serde_json::from_value::<Proposal>(value).is_ok()
        }
        None => serde_json::from_value::<Report>(value).is_ok(),
    }
}

impl TeamJob {
    pub(super) fn is_speech(&self) -> bool {
        self.proof.is_empty() && self.acceptance.is_empty()
    }
}

pub(super) fn finish(job: &mut TeamJob) {
    job.reply.clear();
    job.status = "failed".into();
    let Some(message) = job.attempts.last() else {
        job.report = "没有收到成员回执".into();
        return;
    };
    match message.status {
        AiChatMessageStatus::Cancelled => {
            job.status = "cancelled".into();
            job.report = "已取消".into();
        }
        AiChatMessageStatus::Completed if message.agent_failure_code.is_none() => {
            if job.is_speech() {
                let reply = message.content.trim();
                if reply.is_empty() {
                    job.report = "没有收到成员回复".into();
                    return;
                }
                if internal_record(reply) {
                    job.report = "成员返回了内部记录，未发布到群聊".into();
                    return;
                }
                job.reply = reply.into();
                job.report = reply.into();
                job.status = "done".into();
                return;
            }
            match check_report(job, message) {
                Ok((completed, report)) => {
                    if completed {
                        job.status = "done".into();
                    }
                    if let Ok(receipt) = decode::<Report>(&message.content) {
                        job.reply = if !completed {
                            if receipt.blocker.trim().is_empty() {
                                String::new()
                            } else {
                                receipt.blocker
                            }
                        } else if job.proof == "markdown"
                            && (receipt.reply.trim().is_empty()
                                || receipt.reply.trim() == receipt.summary.trim())
                        {
                            "文档整理好了，原稿在附件里。".into()
                        } else if receipt.reply.trim().is_empty() {
                            receipt.summary
                        } else {
                            receipt.reply
                        };
                    }
                    job.report = report;
                }
                Err(error) => job.report = error.message,
            }
        }
        _ => {
            job.report = message
                .agent_failure_message
                .clone()
                .unwrap_or_else(|| "执行未完成，请查看成员记录".into())
        }
    }
}

pub(super) fn handle_coordination(turn: &mut TeamTurn, index: usize) {
    let Some(job) = turn
        .jobs
        .get(index)
        .filter(|job| job.status == "failed" && !job.reply.is_empty())
    else {
        return;
    };
    let Some(message) = job
        .attempts
        .last()
        .filter(|m| Some(&m.conversation_id) == job.run_ids.last())
    else {
        return;
    };
    let Some(request) = decode::<Report>(&message.content)
        .ok()
        .and_then(|report| report.coordination)
    else {
        return;
    };
    if let Err(error) = turn.collaborate(index, request) {
        turn.jobs[index]
            .report
            .push_str(&format!("\n{}", error.message));
    }
}

fn progress(turn: &TeamTurn) -> String {
    let done = turn.jobs.iter().filter(|job| job.status == "done").count();
    format!("已验收 {done}/{}", turn.jobs.len())
}

fn reports(turn: &TeamTurn) -> String {
    turn.jobs
        .iter()
        .map(|job| {
            let name = turn
                .roster
                .iter()
                .find(|m| m.id == job.member_id)
                .map_or("成员", |m| m.name.as_str());
            let label = match job.status.as_str() {
                "done" => "",
                "blocked" => "（待依赖）",
                "waiting" => "（待接单）",
                "cancelled" => "（已取消）",
                _ => "（待协调）",
            };
            let report = if job.report.trim().is_empty() {
                &job.goal
            } else {
                &job.report
            };
            format!("{name}{label}：{report}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn summarize(turn: &TeamTurn) -> String {
    if matches!(turn.mode.as_str(), "reply" | "discuss") {
        return turn
            .jobs
            .iter()
            .filter(|job| job.status == "done")
            .map(|job| job.reply.as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }
    format!("{}\n{}", progress(turn), reports(turn))
}

impl TeamTurn {
    pub(super) fn needs_synthesis(&self) -> bool {
        if !self.synthesize || self.mode != "dispatch" {
            return false;
        }
        let mut speakers = self
            .jobs
            .iter()
            .filter(|j| j.status == "done" && !self.is_support(j));
        speakers
            .next()
            .is_some_and(|first| speakers.any(|job| job.member_id != first.member_id))
    }
}

pub(super) fn apply_synthesis(turn: &mut TeamTurn, raw: &str) -> AppResult<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Synthesis {
        summary: String,
    }
    let result: Synthesis = decode(raw)?;
    if !turn.needs_synthesis() || result.summary.trim().is_empty() {
        return Err(invalid("汇总结果为空或当前范围不允许主控汇总"));
    }
    turn.summary = result.summary.trim().into();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ai::chat::{AiChatGenerationKind, AiChatRole, AiChatUsage};
    use serde_json::{Value, json};

    fn sample() -> TeamTurn {
        TeamTurn {
            text: "@小满 @陈默 请检查项目".into(),
            mentions: vec!["a".into(), "b".into()],
            leader_id: "lead".into(),
            roster: [("lead", "林夏"), ("a", "小满"), ("b", "陈默")]
                .into_iter()
                .map(|(id, name)| TeamMember {
                    id: id.into(),
                    name: name.into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }
    fn selected() -> Value {
        json!({"mode":"selected","memberIds":["a","b"],"reason":"点名","jobs":[
            {"id":"check","memberId":"a","goal":"运行测试","acceptance":"测试通过","proof":"command","dependsOn":[]},
            {"id":"read","memberId":"b","goal":"阅读文档","acceptance":"列出依据","proof":"tool","dependsOn":[]}
        ]})
    }

    #[test]
    fn hidden_names_bind_by_position_and_roster_order() {
        let mut turn = sample();
        turn.roster[1].position = "设计师".into();
        turn.roster[2].position = "设计师".into();
        turn.text = "@设计师（1） @设计师（2） 请检查".into();
        assert_eq!(targets(&turn).unwrap(), vec!["a", "b"]);
        turn.mentions.pop();
        turn.text = "@设计师（2） 请检查".into();
        assert!(targets(&turn).is_err());
        turn.text = "@设计师·小满 请检查".into();
        assert!(targets(&turn).is_ok());
        turn.roster[1].position.clear();
        turn.text = "@未设置岗位（2） 请检查".into();
        assert!(targets(&turn).is_ok());
    }

    #[test]
    fn selected_turn_locks_both_jobs_and_planner_to_mentions() {
        let mut turn = sample();
        assert_eq!(planner_id(&turn).unwrap(), "a");
        apply_plan(&mut turn, &selected().to_string()).unwrap();
        assert_eq!(turn.mode, "selected");
        assert_eq!(turn.jobs.len(), 2);
        assert_eq!(
            (&*turn.jobs[0].member_id, &*turn.jobs[0].status),
            ("a", "queued")
        );
        assert_eq!(
            (&*turn.jobs[1].member_id, &*turn.jobs[1].status),
            ("b", "queued")
        );
        assert!(turn.jobs.iter().all(|job| job.depends_on.is_empty()));
        assert!(apply_synthesis(&mut turn, r#"{"summary":"主控插话"}"#).is_err());
    }
    #[test]
    fn only_leading_targets_lock_the_turn() {
        let mut turn = sample();
        turn.mentions.clear();
        turn.text = "@小满，@陈默 帮忙核对".into();
        assert_eq!(planner_id(&turn).unwrap(), "a");
        assert!(apply_plan(&mut turn, r#"{"mode":"discuss","reason":"所有人"}"#).is_err());
        apply_plan(&mut turn, &selected().to_string()).unwrap();
        turn.text = "全员讨论引用中的「@小满」".into();
        apply_plan(&mut turn, r#"{"mode":"discuss","reason":"所有人"}"#).unwrap();
        assert_eq!(turn.jobs.len(), 3);
    }

    #[test]
    fn invalid_plan_never_starts_any_member() {
        for (path, value) in [
            ("/jobs/1/memberId", json!("lead")),
            ("/jobs/1/memberId", json!("elsewhere")),
            ("/jobs/1/id", json!("check")),
            ("/jobs/0/dependsOn", json!(["unknown"])),
            ("/jobs/0/dependsOn", json!(["read", "read"])),
            ("/jobs/0/goal", json!(" ")),
            ("/jobs/0/proof", json!("unknown")),
            ("/memberIds", json!([])),
            ("/memberIds", json!(["a", "a", "b"])),
            ("/memberIds", json!(["a"])),
            ("/mode", json!("everyone")),
        ] {
            let mut proposal = selected();
            *proposal.pointer_mut(path).unwrap() = value;
            let mut turn = sample();
            assert!(
                apply_plan(&mut turn, &proposal.to_string()).is_err(),
                "{path}"
            );
            assert!(turn.jobs.is_empty());
        }
        for (key, value) in [("excludedIds", json!(["a"])), ("untrusted", json!(true))] {
            let mut proposal = selected();
            proposal[key] = value;
            assert!(apply_plan(&mut sample(), &proposal.to_string()).is_err());
        }
        let mut turn = sample();
        let mut cycle = selected();
        cycle["jobs"][0]["dependsOn"] = json!(["read"]);
        cycle["jobs"][1]["dependsOn"] = json!(["check"]);
        assert!(apply_plan(&mut turn, &cycle.to_string()).is_err());
        assert!(apply_plan(&mut turn, r#"{"mode":"discuss","reason":"所有人"}"#).is_err());
        assert!(turn.jobs.is_empty());
    }
    #[test]
    fn ambiguous_names_and_false_mentions_do_not_authorize_execution() {
        let mut turn = sample();
        turn.mentions = vec!["lead".into()];
        assert!(planner_id(&turn).is_err());
        turn.mentions.clear();
        turn.text = "只让小满和陈默做".into();
        assert_eq!(planner_id(&turn).unwrap(), "a");
        turn.roster[0].name = "小满".into();
        assert!(apply_plan(&mut turn, &selected().to_string()).is_err());
        apply_plan(
            &mut turn,
            r#"{"mode":"clarify","question":"请确认哪位小满"}"#,
        )
        .unwrap();
        assert_eq!(turn.status, "clarify");
        assert!(turn.jobs.is_empty());
    }
    #[test]
    fn speech_blocks_coordinator_envelopes_but_preserves_user_json() {
        let mut job = TeamJob::default();
        let mut answer = receipt(0);
        answer.tool_calls.clear();
        let mut revision = selected();
        revision["taskId"] = json!("existing");
        revision["baseVersion"] = json!(2);
        let dispatch = json!({"mode":"dispatch","leaderId":"lead","reason":"需要汇总",
            "jobs":selected()["jobs"],"synthesize":true});
        for plan in [revision, dispatch] {
            answer.content = format!("```json\n{plan}\n```");
            job.attempts.push(answer.clone());
            finish(&mut job);
            assert_eq!(job.status, "failed");
            assert!(job.reply.is_empty());
        }
        for example in [
            json!({"mode":"dispatch","taskId":"example","synthesize":true,"count":2}),
            json!({"mode":"control","theme":"dark"}),
            json!({"summary":"这是用户要求输出的数据"}),
        ] {
            answer.content = example.to_string();
            job.attempts.push(answer.clone());
            finish(&mut job);
            assert_eq!(job.status, "done");
            assert_eq!(job.reply, answer.content);
        }
    }

    #[test]
    fn speech_only_publishes_the_members_own_words() {
        for plan in [
            json!({"mode":"reply","memberIds":["a"]}),
            json!({"mode":"discuss","reason":"听大家各自的意见"}),
        ] {
            let mut turn = sample();
            turn.text = "你怎么看？".into();
            turn.mentions.clear();
            apply_plan(&mut turn, &plan.to_string()).unwrap();
            let job = &mut turn.jobs[0];
            let mut answer = receipt(0);
            answer.tool_calls.clear();
            job.attempts.push(answer.clone());
            finish(job);
            assert_eq!(job.status, "failed");
            assert!(job.reply.is_empty());
            answer.content = "我觉得可以先做个原型。".into();
            job.attempts.push(answer.clone());
            finish(job);
            assert_eq!(job.status, "done");
            assert_eq!(job.reply, answer.content);
            assert_eq!(summarize(&turn), answer.content);
            assert!(turn.task_id.is_none());
        }
    }

    #[test]
    fn discussion_uses_snapshot_roster_and_never_invents_votes() {
        let mut turn = sample();
        turn.text = "大家各自说说".into();
        turn.mentions.clear();
        apply_plan(&mut turn, r#"{"mode":"discuss","reason":"逐一发言"}"#).unwrap();
        assert_eq!(turn.jobs.len(), 3);
        assert!(
            turn.roster
                .iter()
                .all(|m| turn.jobs.iter().any(|j| j.member_id == m.id))
        );
        turn.jobs[0].status = "done".into();
        turn.jobs[0].report = "甲方案成本高".into();
        turn.jobs[1].status = "failed".into();
        turn.jobs[2].status = "cancelled".into();
        turn.jobs[0].reply = "我担心甲方案成本高。".into();
        assert!(apply_synthesis(&mut turn, r#"{"summary":"有成本方面的顾虑"}"#).is_err());
        assert_eq!(summarize(&turn), "我担心甲方案成本高。");
    }
    #[test]
    fn synthesis_requires_two_distinct_successful_contributors_and_a_request() {
        let mut turn = sample();
        turn.text = "检查后汇总".into();
        turn.mentions.clear();
        let plan = json!({"mode":"dispatch","leaderId":"lead","reason":"两人分工","jobs":selected()["jobs"]});
        apply_plan(&mut turn, &plan.to_string()).unwrap();
        for job in &mut turn.jobs {
            job.status = "done".into();
        }
        assert!(!turn.needs_synthesis());
        turn.synthesize = true;
        assert!(turn.needs_synthesis());
        turn.jobs[1].status = "failed".into();
        let mut additional = turn.jobs[0].clone();
        additional.id = "check2".into();
        turn.jobs.push(additional);
        assert!(!turn.needs_synthesis());
    }
    #[test]
    fn dispatch_requires_leader_and_only_shares_authorized_handoffs() {
        let mut turn = sample();
        turn.text = "按顺序检查项目".into();
        turn.mentions.clear();
        turn.materials.push("本轮私有附件".into());
        turn.history.push("已发布的决定".into());
        let mut plan =
            json!({"mode":"dispatch","leaderId":"a","reason":"查完再测","jobs":selected()["jobs"]});
        plan["jobs"][0]["dependsOn"] = json!(["read"]);
        assert!(apply_plan(&mut turn, &plan.to_string()).is_err());
        plan["leaderId"] = json!("lead");
        apply_plan(&mut turn, &plan.to_string()).unwrap();
        turn.jobs[1].report = "已核实接口规范".into();
        assert!(!prompts::plan(&turn).contains("本轮私有附件"));
        assert!(!prompts::member(&turn, &turn.jobs[0]).contains("已核实接口规范"));
        turn.jobs[1].status = "done".into();
        turn.jobs[1].attempts.push(receipt(0));
        let prompt = prompts::member(&turn, &turn.jobs[0]);
        for fact in [
            "已核实接口规范",
            "已发布的决定",
            "本轮私有附件",
            "小满",
            "林夏",
            "陈默",
        ] {
            assert!(prompt.contains(fact));
        }
        assert!(!prompt.contains("不要分享此原始记录"));
    }

    fn receipt(code: i32) -> AiChatMessage {
        let mut call = AgentToolCall::activity("execute", AgentToolStatus::Completed);
        call.id = "real-call".into();
        call.output = Some(json!({"exitCode":code,"stdout":"不要分享此原始记录"}).to_string());
        AiChatMessage {
            id: "msg".into(),
            conversation_id: "run".into(),
            sequence: 1,
            role: AiChatRole::Assistant,
            status: AiChatMessageStatus::Completed,
            generation_kind: AiChatGenerationKind::Chat,
            context_compression: false,
            content: json!({"jobId":"check","summary":"已验证测试","completed":true,
                "evidence":["real-call"],"blocker":""})
            .to_string(),
            attachments: vec![],
            web_search: None,
            usage: AiChatUsage {
                breakdown: None,
                retained_context_tokens: None,
                input_tokens: None,
                output_tokens: None,
                context_limit: None,
                trimmed_turns: 0,
            },
            created_at: String::new(),
            updated_at: String::new(),
            mcp_selected: false,
            steering_positions: vec![],
            is_steering: false,
            agent_failure_code: None,
            agent_failure_message: None,
            todos: vec![],
            reply_surfaces: vec![],
            tool_calls: vec![call],
        }
    }
    #[test]
    fn team_completed_delivery_is_reconciled_after_reopen_only_for_the_final_snapshot() {
        let mut message = receipt(0);
        message.tool_calls[0].change_summary = Some(Default::default());
        let mut state = super::super::TeamState::default();
        state.rooms.push(super::super::TeamRoom {
            id: "room".into(),
            ..Default::default()
        });
        state.turns.push(TeamTurn {
            room_id: "room".into(),
            id: "t".into(),
            task_id: Some("task".into()),
            status: "done".into(),
            plan_revision: 1,
            jobs: vec![TeamJob {
                run_ids: vec!["run".into()],
                attempts: vec![message.clone()],
                status: "done".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(state.pending_artifact_turns(), ["t"]);
        state.turns[0].indexed_artifact_runs.push("run".into());
        assert!(state.pending_artifact_turns().is_empty());
        state.turns[0].indexed_artifact_runs.clear();
        let mut failed = message.tool_calls[0].clone();
        failed.status = AgentToolStatus::Failed;
        state.turns[0].jobs[0].attempts[0].tool_calls.push(failed);
        assert!(state.pending_artifact_turns().is_empty());
        state.turns[0].jobs[0].attempts[0].tool_calls.pop();
        state.rooms[0].generation += 1;
        assert!(state.pending_artifact_turns().is_empty());
    }
    #[test]
    fn team_replayed_zero_exit_is_not_a_fresh_validation() {
        let mut receipt = receipt(0);
        let call = &mut receipt.tool_calls[0];
        assert!(proved(call));
        call.output = Some(json!({"exitCode":0,"reused":true}).to_string());
        assert!(!proved(call));
    }
    #[test]
    fn remote_commands_require_terminal_status_and_a_zero_exit() {
        let mut message = receipt(0);
        let call = &mut message.tool_calls[0];
        call.name = "ssh_bash".into();
        assert!(command(call));
        for (status, code, ok) in [
            ("running", 0, false),
            ("executionUnknown", 0, false),
            ("completed", 2, false),
            ("completed", 0, true),
        ] {
            call.output = Some(json!({"status":status,"exitCode":code}).to_string());
            assert_eq!(proved(call), ok);
        }
    }

    #[test]
    fn only_current_attempt_successful_command_counts_as_accepted() {
        let mut turn = sample();
        apply_plan(&mut turn, &selected().to_string()).unwrap();
        let job = &mut turn.jobs[0];
        job.attempts.push(receipt(0));
        finish(job);
        assert_eq!(job.status, "done");
        let mut denied = receipt(0);
        denied.tool_calls[0].status = AgentToolStatus::Failed;
        let mut missing = receipt(0);
        missing.tool_calls.clear();
        let mut wrong_id = receipt(0);
        wrong_id.tool_calls[0].id = "unrelated".into();
        let mut malformed = receipt(0);
        malformed.content = "我说测试通过了".into();
        let mut no_exit = receipt(0);
        no_exit.tool_calls[0].output = Some("{}".into());
        for bad in [denied, missing, wrong_id, malformed, no_exit, receipt(1)] {
            job.attempts.push(bad);
            finish(job);
            assert_eq!(job.status, "failed");
        }
        job.attempts.push(receipt(0));
        finish(job);
        assert!(summarize(&turn).starts_with("已验收 1/2"));
    }
}
