use super::*;
use serde_json::Value;

#[derive(Default)]
pub(super) struct Effects {
    pub start: Vec<String>,
    pub stop: Vec<String>,
    pub revoke: Vec<String>,
    pub pauses: Vec<(String, bool)>,
}

pub(super) fn take_action_metadata(
    fields: &mut serde_json::Map<String, Value>,
) -> [Option<Value>; 3] {
    ["taskId", "baseVersion", "synthesize"].map(|key| fields.remove(key))
}

fn same_assignment(old: &TeamJob, job: &TeamJob) -> bool {
    old.id == job.id
        && old.goal == job.goal
        && old.acceptance == job.acceptance
        && old.proof == job.proof
        && old.member_id == job.member_id
        && old.depends_on == job.depends_on
}

fn changes(previous: &TeamTurn, next: &TeamTurn) -> HashSet<String> {
    let mut changed: HashSet<_> = next
        .jobs
        .iter()
        .filter(|job| !previous.jobs.iter().any(|old| same_assignment(old, job)))
        .map(|j| j.id.clone())
        .collect();
    loop {
        let size = changed.len();
        for job in &next.jobs {
            if job.depends_on.iter().any(|id| changed.contains(id)) {
                changed.insert(job.id.clone());
            }
        }
        if changed.len() == size {
            return changed;
        }
    }
}
impl TeamState {
    pub(super) fn coordinate(&mut self, id: &str, raw: &str) -> AppResult<Effects> {
        let mut source = self.turn(id)?.clone();
        let mut root: Value = routing::decode(raw)?;
        let actions = if root["mode"] == "bundle" {
            let object = root
                .as_object_mut()
                .ok_or_else(|| invalid("无效的组合请求"))?;
            require(object.len() == 2, "组合请求含未知字段")?;
            let Some(Value::Array(list)) = object.remove("actions") else {
                return Err(invalid("组合请求缺少动作"));
            };
            list
        } else {
            vec![root]
        };
        require(!actions.is_empty(), "没有可处理的请求")?;
        let shared = actions.len() > 1;
        let mut effects = Effects::default();
        let mut unique = HashSet::new();
        let mut speakers = HashSet::new();
        let mut assignments = HashSet::new();
        for (index, mut action) in actions.into_iter().enumerate() {
            let mut turn = source.clone();
            if index == 0 && shared {
                for receipt in &mut turn.usage {
                    if receipt.phase == "routing" {
                        receipt.phase = "sharedRouting".into();
                    }
                }
            }
            if index != 0 {
                turn.id = uuid::Uuid::new_v4().to_string();
                turn.request_ids.clear();
                turn.usage.clear();
            }
            let fields = action
                .as_object_mut()
                .ok_or_else(|| invalid("分工动作格式无效"))?;
            let kind = fields
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let [task, version, synthesis] = take_action_metadata(fields);
            let prior = if let Some(task_id) = task {
                let key = task_id.as_str().ok_or_else(|| invalid("任务标识无效"))?;
                let prior = self
                    .turns
                    .iter()
                    .filter(|t| {
                        t.task_id.as_deref() == Some(key)
                            && t.room_id == source.room_id
                            && t.generation == source.generation
                            && t.project_id == source.project_id
                            && !t.legacy
                    })
                    .max_by_key(|t| t.plan_revision)
                    .ok_or_else(|| invalid("目标任务已失效"))?;
                require(
                    source.context_refs.iter().any(|v| v == key)
                        && version.as_ref().and_then(Value::as_u64)
                            == Some(u64::from(prior.plan_revision)),
                    "目标任务版本已变更",
                )?;
                Some(prior.clone())
            } else {
                require(version.is_none(), "缺少待修订的目标")?;
                None
            };
            let synthesize = synthesis
                .map(|v| v.as_bool().ok_or_else(|| invalid("汇总选项无效")))
                .transpose()?
                .unwrap_or(false);
            require(
                unique.insert((prior.as_ref().map(|t| t.id.clone()), action.to_string())),
                "同一提案中含重复动作",
            )?;
            if kind == "control" {
                let target = prior.ok_or_else(|| invalid("请指定要控制的任务"))?;
                let continuing = action["action"] == "resume"
                    && matches!(target.status.as_str(), "failed" | "partial");
                require(
                    action.as_object().is_some_and(|o| o.len() == 2)
                        && (active(&target.status) || continuing),
                    "此任务当前不可控制",
                )?;
                require(
                    turn.mentions.is_empty()
                        || target
                            .jobs
                            .iter()
                            .filter(|j| active(&j.status))
                            .all(|j| turn.mentions.contains(&j.member_id)),
                    "不能干预指定成员范围以外的工作",
                )?;
                match action["action"].as_str() {
                    Some("resume") if continuing => {
                        require(
                            turn.mentions.is_empty() && routing::targets(&turn)?.is_empty(),
                            "定向返工请使用 selected 只列出变更步骤",
                        )?;
                        require(
                            !target.legacy
                                && target.jobs.iter().all(|job| {
                                    turn.roster.iter().any(|member| member.id == job.member_id)
                                        && job.question.is_none()
                                        && !active(&job.status)
                                        && job.status != "interrupted"
                                }),
                            "原分工、授权或执行状态需要先核对",
                        )?;
                        require(
                            target
                                .jobs
                                .iter()
                                .any(|j| j.status == "failed" || j.status == "blocked"),
                            "没有可继续的失败或依赖步骤，已取消的步骤需要单独确认",
                        )?;
                        self.refresh_context(&target.id)?;
                        let resumed = self.turn_mut(&target.id)?;
                        for job in &mut resumed.jobs {
                            if matches!(job.status.as_str(), "failed" | "blocked") {
                                job.status = "queued".into();
                                job.report.clear();
                                job.reply.clear();
                            }
                        }
                        resumed.status = "queued".into();
                        resumed.paused = false;
                        resumed.summary.clear();
                        effects.start.push(target.id.clone());
                    }
                    Some("pause" | "resume") => {
                        let paused = action["action"] == "pause";
                        self.change(TeamAction::Pause {
                            turn_id: target.id.clone(),
                            paused,
                        })?;
                        effects.pauses.push((target.id.clone(), paused));
                    }
                    Some("cancel") => {
                        self.turn_mut(&target.id)?.status = "cancelling".into();
                        effects.stop.push(target.id.clone());
                    }
                    _ => return Err(invalid("未识别的任务操作")),
                }
                let m = self
                    .messages
                    .iter_mut()
                    .find(|m| m.id == source.source_id)
                    .ok_or_else(|| invalid("原消息不存在"))?;
                if let Some(key) = target.task_id {
                    if !m.task_ids.contains(&key) {
                        m.task_ids.push(key);
                    }
                }
                turn.status = "done".into();
                turn.mode = kind;
            } else if kind == "remember" {
                require(prior.is_none() && !synthesize, "记忆不能修改任务")?;
                self.remember_decision(&source, &action)?;
                let live = self.turn(id)?;
                for snapshot in [&mut source, &mut turn] {
                    snapshot.history.clear();
                    snapshot.context_refs.clone_from(&live.context_refs);
                    snapshot.context_ids.clone_from(&live.context_ids);
                    snapshot.consumed_notes.clone_from(&live.consumed_notes);
                }
                turn.status = "done".into();
                turn.mode = kind;
            } else {
                routing::apply_revision(&mut turn, &action.to_string(), prior.as_ref())?;
                self.forwarded_file(&turn)?;
                if turn.task_id.is_some() {
                    for job in &turn.jobs {
                        let key = (
                            job.member_id.clone(),
                            job.goal.trim().to_owned(),
                            job.acceptance.trim().to_owned(),
                            job.proof.clone(),
                        );
                        require(
                            assignments.insert(key),
                            "同一来源重复指派了相同目标与验收要求，请合并重复步骤",
                        )?;
                    }
                }
                if turn.task_id.is_none()
                    && turn
                        .jobs
                        .iter()
                        .any(|j| !speakers.insert(j.member_id.clone()))
                {
                    return Err(invalid("同一成员不能重复回复同一个问题"));
                }
                turn.synthesize = synthesize
                    && turn.mode == "dispatch"
                    && turn
                        .jobs
                        .iter()
                        .map(|j| &j.member_id)
                        .collect::<HashSet<_>>()
                        .len()
                        > 1;
                if let Some(previous) = prior {
                    require(turn.task_id.is_some(), "普通回复不能修改工作计划")?;
                    for id in &previous.excluded_ids {
                        if !turn.mentions.contains(id) && !turn.excluded_ids.contains(id) {
                            turn.excluded_ids.push(id.clone());
                        }
                    }
                    require(
                        !turn
                            .jobs
                            .iter()
                            .any(|j| turn.excluded_ids.contains(&j.member_id)),
                        "新计划不能绕过原先的成员排除范围",
                    )?;
                    let revised = changes(&previous, &turn);
                    let scoped = turn.mode == "selected" || !routing::targets(&turn)?.is_empty();
                    require(
                        !revised.is_empty() || previous.jobs.len() != turn.jobs.len(),
                        "计划内容没有变化。继续剩余步骤请用 mode=control、action=resume 及原 taskId、baseVersion，不加 jobs 或 affectedStepIds",
                    )?;
                    turn.task_id = previous.task_id.clone();
                    turn.plan_revision = increment(previous.plan_revision)?;
                    turn.previous_id = Some(previous.id.clone());
                    turn.exchanges = previous
                        .exchanges
                        .iter()
                        .filter(|e| {
                            turn.jobs
                                .iter()
                                .any(|j| j.id == e.to_job && !revised.contains(&j.id))
                        })
                        .cloned()
                        .collect();
                    turn.paused = previous.paused && active(&previous.status);
                    for old in &previous.jobs {
                        if scoped
                            && revised.contains(&old.id)
                            && let Some(job) =
                                turn.jobs.iter_mut().find(|job| same_assignment(old, job))
                        {
                            match old.status.as_str() {
                                "done" | "running" | "pausing" | "paused" | "inherited"
                                | "waiting" => {
                                    job.status = "blocked".into();
                                    job.report = RECHECK_DEPENDENCY.into();
                                    continue;
                                }
                                "cancelled" | "failed" | "interrupted" => {
                                    *job = old.clone();
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        if let Some(job) = turn
                            .jobs
                            .iter_mut()
                            .find(|job| job.id == old.id && !revised.contains(&old.id))
                        {
                            if old.status == "waiting"
                                && let Some(i) = previous.page_recheck_target(old)
                            {
                                *job = old.clone();
                                let check = &previous.jobs[i];
                                if !turn.exchanges.iter().any(|e| e.to_job == check.id) {
                                    job.status = "interrupted".into();
                                    job.report = "原网页补测已被替换，写回结果需重新核对。".into();
                                } else if check.status != "queued" {
                                    // Keep the original worker's source until its lease settles.
                                    continue;
                                }
                            }
                            if matches!(
                                old.status.as_str(),
                                "done" | "failed" | "blocked" | "interrupted" | "cancelled"
                            ) {
                                *job = old.clone();
                                continue;
                            }
                            if matches!(
                                old.status.as_str(),
                                "running" | "pausing" | "paused" | "inherited"
                            ) {
                                job.status = "inherited".into();
                                job.run_ids = old.run_ids.clone();
                                job.question = old.question.clone();
                                continue;
                            }
                        }
                        if active(&old.status) {
                            if let Some(run) = old.run_ids.last() {
                                effects.revoke.push(run.clone());
                                for target in self.turns.iter_mut().filter(|t| {
                                    t.room_id == turn.room_id && t.task_id == turn.task_id
                                }) {
                                    for j in &mut target.jobs {
                                        if j.run_ids.last() == Some(run) && active(&j.status) {
                                            j.status = "superseded".into();
                                            j.question = None;
                                        }
                                    }
                                }
                            }
                            let task = self.turn_mut(&previous.id)?;
                            if let Some(job) = task.jobs.iter_mut().find(|j| j.id == old.id) {
                                job.status = "superseded".into();
                                job.question = None;
                            }
                        }
                    }
                    if active(&previous.status) {
                        let old = self.turn_mut(&previous.id)?;
                        old.synthesize = false;
                        old.paused = false;
                        if old.jobs.iter().all(|j| !active(&j.status)) {
                            old.status = "superseded".into();
                            effects.stop.push(previous.id.clone());
                        }
                    }
                }
            }
            let turn_id = turn.id.clone();
            if index == 0 {
                *self.turn_mut(id)? = turn;
            } else {
                if active(&turn.status) {
                    effects.start.push(turn.id.clone());
                }
                self.turns.push(turn);
            }
            self.record_plan(&turn_id)?;
        }
        Ok(effects)
    }

    pub(super) fn is_current_plan(&self, turn: &TeamTurn) -> bool {
        turn.task_id.is_none()
            || !self.turns.iter().any(|next| {
                next.task_id == turn.task_id
                    && next.room_id == turn.room_id
                    && next.generation == turn.generation
                    && next.plan_revision > turn.plan_revision
            })
    }

    pub(super) fn original_job(&self, turn: &TeamTurn, job: &TeamJob) -> Option<&TeamJob> {
        self.turns
            .iter()
            .rev()
            .filter(|t| {
                t.task_id == turn.task_id
                    && t.generation == turn.generation
                    && t.room_id == turn.room_id
                    && t.plan_revision < turn.plan_revision
            })
            .flat_map(|t| &t.jobs)
            .find(|j| j.id == job.id && j.run_ids == job.run_ids && j.status != "inherited")
    }

    pub(super) fn effective_pause(&self, run: &str) -> bool {
        self.turns
            .iter()
            .filter(|t| {
                active(&t.status)
                    && t.jobs
                        .iter()
                        .any(|j| j.run_ids.last().is_some_and(|id| id == run) && active(&j.status))
            })
            .max_by_key(|t| t.plan_revision)
            .is_some_and(|t| t.paused)
    }

    pub(super) fn inherit_jobs(&mut self, id: &str) -> AppResult<()> {
        let turn = self.turn(id)?;
        if !turn.jobs.iter().any(|j| j.status == "inherited") {
            return Ok(());
        }
        let mut updates = vec![];
        for (index, job) in turn
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| j.status == "inherited")
        {
            let original = self
                .original_job(turn, job)
                .ok_or_else(|| invalid("原执行租约已失效"))?;
            let mut next = original.clone();
            if active(&original.status) {
                next.status = "inherited".into();
            }
            updates.push((index, next));
        }
        let turn = self.turn_mut(id)?;
        for (index, job) in updates {
            let settled = job.status != "inherited"
                && turn
                    .page_exchange(&job)
                    .is_some_and(|e| e.kind == "recheckPage");
            turn.jobs[index] = job;
            if settled {
                routing::handle_coordination(turn, index);
                turn.settle_page_recheck(index);
            }
        }
        Ok(())
    }
}
