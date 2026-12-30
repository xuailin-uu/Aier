use super::*;
use regex::Regex;
use std::sync::LazyLock;

fn inquiry(turn: &TeamTurn, task: &TeamTurn) -> bool {
    static ASK: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
        Regex::new(
            r"^(?:请问|麻烦问下|我(?:就|只)?问(?:一下|下)?)?(?:(?:目前|现在)(?:的)?|(?:这项(?:任务)?|项目|大家)(?:目前|现在)?的?)?(?:进度(?:如何|怎么样|怎样|呢|到哪(?:儿|里)?了)?|(?:做|进行|推进)到哪(?:儿|里|一步)?了|还有哪些没(?:完成|通过)|(?:哪块|哪些)还没跑通)(?:啊|呀|吗)?$",
        )
    });
    if !turn.mentions.is_empty()
        || !turn.file_ids.is_empty()
        || !turn.materials.is_empty()
        || turn.quote_id.is_some()
        || turn.quote_file_id.is_some()
        || turn.text.contains('@')
        || turn
            .roster
            .iter()
            .any(|m| !m.name.is_empty() && turn.text.contains(&m.name))
    {
        return false;
    }
    let Ok(ask) = &*ASK else { return false };
    let mut declared = false;
    let mut topic = false;
    for clause in turn
        .text
        .split(['？', '?', '。', '！', '!', '，', ',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if ask.is_match(clause) {
            declared = true;
            continue;
        }
        let Some(subject) = ["接上了吗", "跑通了吗", "完成了吗", "通过了吗", "做好了吗"]
            .iter()
            .find_map(|suffix| clause.strip_suffix(suffix))
        else {
            return false;
        };
        let subject = subject.trim_end_matches("现在").trim();
        if subject.is_empty()
            || !subject.split(['和', '、', '跟']).all(|name| {
                let name = name.trim();
                !name.is_empty()
                    && task
                        .jobs
                        .iter()
                        .any(|j| j.goal.contains(name) || j.acceptance.contains(name))
            })
        {
            return false;
        }
        topic = true;
    }
    declared && (!topic || turn.text.contains("进度"))
}

fn progress(task: &TeamTurn) -> String {
    let mut done = 0;
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for job in &task.jobs {
        let label = match job.status.as_str() {
            "done" => {
                done += 1;
                continue;
            }
            _ if job.question.is_some() => "等你确认",
            "paused" | "pausing" => "暂停中",
            "running" => "进行中",
            "inherited" => "沿用原步骤",
            "queued"
                if job
                    .depends_on
                    .iter()
                    .any(|id| task.jobs.iter().any(|j| j.id == *id && j.status != "done")) =>
            {
                "等前置步骤"
            }
            "queued" | "waiting" => "待开始",
            "failed" => "未通过",
            "blocked" if job.report == RECHECK_DEPENDENCY => "待复核",
            "blocked" if job.report == RESUME_PENDING => "待继续",
            "blocked" => "等前置步骤",
            "cancelled" => "已取消",
            "interrupted" => "中断待核对",
            "superseded" => "已换版",
            _ => "待核对",
        };
        let who = task
            .roster
            .iter()
            .find(|m| m.id == job.member_id)
            .map_or("", |m| m.name.as_str());
        let item = format!("{}（{}）", job.goal.trim_end_matches(['。', '，']), who);
        if let Some((_, list)) = groups.iter_mut().find(|(key, _)| *key == label) {
            list.push(item)
        } else {
            groups.push((label, vec![item]))
        }
    }
    let phase = match task.status.as_str() {
        "cancelled" => "，已取消",
        "cancelling" => "，正在停止",
        "interrupted" => "，中断待核对",
        "paused" | "pausing" => "，暂停中",
        "summarizing" => "，正在汇总",
        "partial" | "failed" => "，本轮已结束",
        _ => "",
    };
    let mut lines = vec![format!(
        "{} · 第 {} 版，已验收 {}/{}{}。",
        task.title,
        task.plan_revision,
        done,
        task.jobs.len(),
        phase
    )];
    for (label, items) in groups {
        lines.push(format!("{label} · {}", items.join("、")));
    }
    lines.join("\n")
}

impl TeamState {
    pub(super) fn reply_with_progress(&mut self, turn: &mut TeamTurn) -> AppResult<bool> {
        let mut tasks = self.turns.iter().filter(|t| {
            t.room_id == turn.room_id
                && t.project_id == turn.project_id
                && t.generation == turn.generation
                && !t.legacy
                && !t.jobs.is_empty()
                && t.task_id
                    .as_ref()
                    .is_some_and(|key| turn.context_refs.contains(key))
                && self.is_current_plan(t)
        });
        let Some(latest) = tasks.next_back() else {
            return Ok(false);
        };
        if tasks.any(|other| active(&other.status))
            || latest.status == "done"
            || !inquiry(turn, latest)
        {
            return Ok(false);
        }
        let body = progress(latest);
        let seq = increment(self.watermark(&turn.room_id, turn.generation))?;
        self.messages.push(TeamMessage {
            id: uuid::Uuid::new_v4().to_string(),
            room_id: turn.room_id.clone(),
            generation: turn.generation,
            seq,
            turn_id: turn.id.clone(),
            created_at: chrono::Utc::now().to_rfc3339(),
            body: body.clone(),
            author: Some(TeamIdentity {
                id: "host:progress".into(),
                name: "任务进度".into(),
                position: "工具箱".into(),
                avatar: String::new(),
            }),
            unread: true,
            ..Default::default()
        });
        turn.summary = body;
        turn.status = "done".into();
        turn.planner_id = None;
        turn.mode = "reply".into();
        turn.unread = true;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{plan_for, post, setup};
    #[test]
    fn progress_reads_active_tasks_and_does_not_replace_mixed_requests() {
        let (mut state, _) = setup();
        let first = post(&mut state, "做个取餐小网页");
        let mut plan = plan_for(&state);
        plan["jobs"][0]["goal"] = serde_json::json!("前台点单");
        plan["jobs"][1]["goal"] = serde_json::json!("厨房出单");
        state.coordinate(&first, &plan.to_string()).unwrap();
        let t = state.turn_mut(&first).unwrap();
        t.status = "running".into();
        t.jobs[0].status = "failed".into();
        t.jobs[1].status = "running".into();
        let before = serde_json::to_value(&*t).unwrap();
        for question in [
            "现在做到哪儿了？哪块还没跑通？",
            "前台和厨房现在接上了吗？我就问下进度。",
            "进度呢",
        ] {
            let id = post(&mut state, question);
            let turn = state.turn(&id).unwrap();
            assert_eq!(turn.status, "done", "{question}");
            assert!(turn.task_id.is_none() && turn.jobs.is_empty() && turn.request_ids.is_empty());
            let answer = state.messages.last().unwrap();
            assert!(
                answer.body.contains("进行中")
                    && answer.body.contains("未通过")
                    && !answer.body.contains("已停止")
            );
            assert!(answer.run_id.is_none());
            assert_eq!(
                before,
                serde_json::to_value(state.turn(&first).unwrap()).unwrap()
            );
        }
        for q in [
            "进度呢，顺便改一下首页",
            "林夏，现在做到哪儿了？",
            "你们先暂停。进度呢",
            "金额现在接上了吗？我就问下进度。",
            "目前的的的进度",
            "现在现在进度",
        ] {
            let id = post(&mut state, q);
            assert_eq!(state.turn(&id).unwrap().status, "planning", "{q}");
        }
        state.turn_mut(&first).unwrap().status = "cancelled".into();
        let id = post(&mut state, "进度如何？");
        assert!(state.turn(&id).unwrap().summary.contains("已取消"));
        let other = post(&mut state, "开个新任务");
        state.coordinate(&other, &plan.to_string()).unwrap();
        state.turn_mut(&first).unwrap().status = "running".into();
        let ambiguous = post(&mut state, "进度呢？");
        assert_eq!(state.turn(&ambiguous).unwrap().status, "planning");
    }
}
