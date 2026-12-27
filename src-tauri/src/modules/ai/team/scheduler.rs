use super::*;
use crate::{
    infrastructure::{ai_team_repository::TeamRepository, database::Persistence},
    modules::{
        ai::{
            AiService,
            chat::{AiChatMessageStatus, AiChatService, TeamRunInput, TeamUpdate},
        },
        web_search::WebSearchService,
    },
    tasks::{TaskRegistry, TaskState},
};
use futures::{StreamExt, stream::FuturesUnordered};
use std::sync::Arc;
use tauri::ipc::Channel;
use tokio::sync::{Mutex, Notify, OnceCell, Semaphore, mpsc};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Clone)]
pub struct TeamService(Arc<Inner>);
struct Inner {
    repo: TeamRepository,
    chat: AiChatService,
    ai: Arc<AiService>,
    web: Arc<WebSearchService>,
    registry: TaskRegistry,
    tracker: TaskTracker,
    shutdown: CancellationToken,
    state: OnceCell<Mutex<Live>>,
    slots: Semaphore,
}
struct Live {
    data: TeamState,
    channels: HashMap<u32, Channel<u32>>,
    running: HashMap<String, (CancellationToken, Arc<Notify>)>,
    saved: u32,
}
impl Live {
    fn notify(&mut self) {
        self.channels
            .retain(|_, channel| channel.send(self.data.revision).is_ok());
    }
    async fn save(&mut self, repo: &TeamRepository, mut next: TeamState) -> AppResult<()> {
        next.revision = self.data.revision.wrapping_add(1);
        repo.write(&next, self.saved).await?;
        self.saved = next.revision;
        self.data = next;
        self.notify();
        Ok(())
    }
}
fn recover(t: &mut TeamTurn) {
    if !active(&t.status) {
        return;
    }
    for j in &mut t.jobs {
        if j.status == "running" {
            if j.run_ids.last().is_some_and(|id| {
                j.attempts.last().is_some_and(|m| {
                    m.conversation_id == *id && m.status == AiChatMessageStatus::Completed
                })
            }) {
                routing::finish(j);
            } else {
                j.status = "failed".into();
                j.report = "上次执行中断，请核对已发生的操作再重试".into();
            }
        }
    }
    if t.jobs.is_empty() {
        t.status = "failed".into();
        t.summary = "上次分工中断，可重试".into();
    } else if t.jobs.iter().all(|j| j.status == "done") {
        t.status = "done".into();
        t.summary = routing::summarize(t);
    } else if t.jobs.iter().any(|j| j.status == "waiting") {
        t.status = "waiting".into();
    } else {
        for j in &mut t.jobs {
            if j.status == "queued" {
                j.status = "cancelled".into();
            }
        }
        t.status = "partial".into();
        t.summary = routing::summarize(t);
    }
    t.unread = true;
}
impl TeamService {
    pub fn new(
        db: &Persistence,
        blocking: Arc<Semaphore>,
        registry: TaskRegistry,
        chat: AiChatService,
        ai: Arc<AiService>,
        web: Arc<WebSearchService>,
    ) -> Self {
        Self(Arc::new(Inner {
            repo: TeamRepository::new(db, blocking),
            chat,
            ai,
            web,
            registry,
            tracker: TaskTracker::new(),
            shutdown: CancellationToken::new(),
            state: OnceCell::new(),
            slots: Semaphore::new(4),
        }))
    }
    pub fn shutdown(&self) {
        self.0.shutdown.cancel();
        self.0.tracker.close();
    }
    pub async fn join(&self) {
        self.0.tracker.wait().await
    }
    async fn live(&self) -> AppResult<&Mutex<Live>> {
        self.0
            .state
            .get_or_try_init(|| async {
                let mut data = self.0.repo.read().await?;
                for turn in &mut data.turns {
                    for job in &mut turn.jobs {
                        for run in &job.run_ids {
                            if let Some(m) = self.0.chat.team_history(run).await? {
                                job.attempts.push(m);
                            }
                        }
                    }
                    recover(turn);
                }
                for i in 0..data.turns.len() {
                    if active(&data.turns[i].status) {
                        data.turns[i].history = data.history(&data.turns[i]);
                    }
                }
                Ok(Mutex::new(Live {
                    saved: data.revision,
                    data,
                    channels: HashMap::new(),
                    running: HashMap::new(),
                }))
            })
            .await
    }
    pub async fn unsubscribe(&self, id: u32) {
        if let Some(lock) = self.0.state.get() {
            let mut live = lock.lock().await;
            live.channels.remove(&id);
        }
    }
    pub async fn snapshot(&self, channel: Option<Channel<u32>>) -> AppResult<TeamState> {
        let mut live = self.live().await?.lock().await;
        if let Some(channel) = channel {
            live.channels.insert(channel.id(), channel);
        }
        Ok(live.data.clone())
    }
    pub async fn change(&self, action: TeamAction) -> AppResult<TeamState> {
        if self.0.shutdown.is_cancelled() {
            return Err(invalid("应用正在退出"));
        }
        if let TeamAction::Control {
            turn_id,
            job_id,
            action,
        } = action
        {
            require(
                matches!(
                    action,
                    AgentAction::AnswerQuestion { .. } | AgentAction::SkipQuestions { .. }
                ),
                "仅允许回答当前任务的问题",
            )?;
            let id = {
                let live = self.live().await?.lock().await;
                live.data
                    .turn(&turn_id)?
                    .jobs
                    .iter()
                    .find(|j| j.id == job_id && j.status == "running" && j.question.is_some())
                    .and_then(|j| j.run_ids.last())
                    .cloned()
                    .ok_or_else(|| invalid("提问已失效"))?
            };
            self.0.chat.team_control(&id, action).await?;
            return self.snapshot(None).await;
        }
        if let TeamAction::SaveRoom { room } = &action {
            if let Some(id) = &room.project_id {
                require(
                    self.0.chat.groups().await?.iter().any(|g| g.id == *id),
                    "关联的项目不存在",
                )?;
            }
        }
        if let TeamAction::SaveMember { member } = &action {
            require(!member.model_id.trim().is_empty(), "请选择模型")?;
            self.0.ai.resolve_chat_model(Some(&member.model_id)).await?;
        }
        let mut live = self.live().await?.lock().await;
        let mut next = live.data.clone();
        let cancel = if let TeamAction::Cancel { turn_id } = &action {
            Some(turn_id.clone())
        } else {
            None
        };
        let start = if let Some(id) = cancel.as_ref().filter(|id| live.running.contains_key(*id)) {
            let t = next.turn_mut(id)?;
            require(active(&t.status), "任务已结束")?;
            t.status = "cancelling".into();
            for j in &mut t.jobs {
                j.question = None;
            }
            None
        } else {
            next.change(action)?
        };
        if let Some(id) = &start {
            require(
                !live
                    .running
                    .get(id)
                    .is_some_and(|(token, _)| token.is_cancelled()),
                "上次执行正在停止，请等待资源释放",
            )?;
        }
        live.save(&self.0.repo, next).await?;
        if let Some(id) = cancel {
            if let Some((token, _)) = live.running.get(&id) {
                token.cancel();
            }
        }
        if let Some(id) = start {
            if let Some((_, wake)) = live.running.get(&id) {
                wake.notify_one();
            } else {
                let token = self.0.shutdown.child_token();
                let wake = Arc::new(Notify::new());
                live.running
                    .insert(id.clone(), (token.clone(), wake.clone()));
                let owner = self.clone();
                let registry = self.0.registry.clone();
                let task = registry.register_hosted(format!("team:{id}"), "ai_team");
                self.0.tracker.spawn(async move {
                    registry.set_state(&task.id, TaskState::Running);
                    let outcome = owner.drive(&id, &token, &wake, &task.cancellation).await;
                    let status = if token.is_cancelled() {
                        TaskState::Cancelled
                    } else if outcome.is_err() {
                        TaskState::Failed
                    } else {
                        TaskState::Completed
                    };
                    if let Err(error) = outcome {
                        if let Some(lock) = owner.0.state.get() {
                            let mut live = lock.lock().await;
                            live.running.remove(&id);
                            let mut next = live.data.clone();
                            if let Ok(t) = next.turn_mut(&id) {
                                if active(&t.status) {
                                    t.status = "failed".into();
                                    t.unread = true;
                                    t.summary = error.message;
                                    for j in &mut t.jobs {
                                        if active(&j.status) {
                                            j.status = "failed".into();
                                            j.question = None;
                                        }
                                    }
                                    if live.save(&owner.0.repo, next.clone()).await.is_err() {
                                        live.data = next;
                                        live.notify();
                                    }
                                }
                            }
                        }
                    }
                    registry.set_state(&task.id, status);
                    registry.remove(&task.id);
                });
            }
        }
        Ok(live.data.clone())
    }

    async fn drive(
        &self,
        id: &str,
        token: &CancellationToken,
        wake: &Notify,
        external: &CancellationToken,
    ) -> AppResult<()> {
        let lock = self.live().await?;
        let mut work = FuturesUnordered::new();
        let mut correction = None;
        loop {
            if external.is_cancelled() {
                token.cancel();
            }
            if token.is_cancelled() {
                let mut receipts = vec![];
                while let Some((index, result)) = work.next().await {
                    if let (Some(i), Ok(m)) = (index, result) {
                        receipts.push((i, m));
                    }
                }
                let mut live = lock.lock().await;
                if live.data.turn(id).is_ok_and(|t| active(&t.status)) {
                    let mut next = live.data.clone();
                    let t = next.turn_mut(id)?;
                    for (i, m) in receipts {
                        record(&mut t.jobs[i], m);
                    }
                    next.change(TeamAction::Cancel { turn_id: id.into() })?;
                    live.save(&self.0.repo, next).await?;
                }
                live.running.remove(id);
                return Ok(());
            }
            {
                let mut live = lock.lock().await;
                let mut next = live.data.clone();
                let t = next.turn_mut(id)?;
                if !active(&t.status) {
                    live.running.remove(id);
                    return Ok(());
                }
                if t.status == "planning" {
                    let member = routing::planner_id(t)?;
                    let mut prompt = prompts::plan(t);
                    if let Some(reason) = &correction {
                        prompt.push_str(&format!(
                            "\n上次分工未执行。请根据校验错误修正提案。{reason}"
                        ));
                    }
                    work.push(self.run(t.clone(), None, member, prompt, token));
                    t.status = "running".into();
                } else {
                    let ready = ready_jobs(t);
                    for idx in ready {
                        let job = &mut t.jobs[idx];
                        job.status = "running".into();
                        job.run_ids.push(uuid::Uuid::new_v4().to_string());
                        let member = job.member_id.clone();
                        work.push(self.run(
                            t.clone(),
                            Some(idx),
                            member,
                            prompts::member(t, &t.jobs[idx]),
                            token,
                        ));
                    }
                    if work.is_empty() {
                        if t.jobs.iter().any(|j| j.status == "waiting") {
                            t.status = "waiting".into();
                        } else if t.mode != "selected" && t.jobs.iter().any(|j| j.status == "done")
                        {
                            t.status = "summarizing".into();
                            work.push(self.run(
                                t.clone(),
                                None,
                                t.leader_id.clone(),
                                prompts::synthesis(t),
                                token,
                            ));
                        } else {
                            complete(t, None);
                        }
                    } else {
                        t.status = "running".into();
                    }
                }
                let finished = !active(&t.status);
                live.save(&self.0.repo, next).await?;
                if finished {
                    live.running.remove(id);
                    return Ok(());
                }
            }
            let (index, result) = tokio::select! {
                _ = external.cancelled() => { token.cancel(); continue; }
                _ = token.cancelled() => continue,
                _ = wake.notified() => continue,
                Some(result) = work.next(), if !work.is_empty() => result,
            };
            let mut live = lock.lock().await;
            if token.is_cancelled() {
                if let (Some(i), Ok(m)) = (index, result) {
                    record(&mut live.data.turn_mut(id)?.jobs[i], m);
                }
                continue;
            }
            let mut next = live.data.clone();
            let t = next.turn_mut(id)?;
            if !active(&t.status) {
                continue;
            }
            if let Some(i) = index {
                let j = &mut t.jobs[i];
                j.question = None;
                match result {
                    Ok(message) => {
                        record(j, message);
                        routing::finish(j);
                    }
                    Err(e) => {
                        j.report = e.message;
                        j.status = "failed".into();
                    }
                }
            } else if t.status == "summarizing" {
                complete(
                    t,
                    result
                        .ok()
                        .filter(|m| m.status == AiChatMessageStatus::Completed)
                        .map(|m| m.content),
                );
            } else {
                let msg = result?;
                require(
                    msg.status == AiChatMessageStatus::Completed,
                    "无法完成自动分工",
                )?;
                match routing::apply_plan(t, &msg.content) {
                    Err(error) if correction.is_none() => {
                        correction = Some(error.message);
                        t.status = "planning".into();
                    }
                    Err(error) => return Err(error),
                    Ok(()) if t.status == "clarify" => t.unread = true,
                    Ok(()) => {}
                }
            }
            let finished = !active(&t.status);
            live.save(&self.0.repo, next).await?;
            if finished {
                live.running.remove(id);
                return Ok(());
            }
        }
    }

    async fn run(
        &self,
        t: TeamTurn,
        index: Option<usize>,
        member: String,
        prompt: String,
        token: &CancellationToken,
    ) -> (Option<usize>, AppResult<AiChatMessage>) {
        let result = async {
            let profile = t
                .roster
                .iter()
                .find(|m| m.id == member)
                .ok_or_else(|| invalid("执行成员不存在"))?
                .clone();
            let run_id = index
                .and_then(|i| t.jobs[i].run_ids.last().cloned())
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let turn_id=t.id.clone();
            let mut project_id=if index.is_some(){t.project_id.clone()}else{None};
            let read_only=t.mode=="discuss" || index.is_none();
            let mut prompt = prompt;
            let mut source = None;
            if let Some(idx) = index {
                let threshold = self.0.chat.agent_settings().await?.host_parameters()?.evidence_threshold_bytes as usize;
                let size:usize = t.materials.iter().chain(&t.history).map(String::len).sum();
                if size > threshold && t.mode != "discuss" {
                    let mut compact = t;
                    let text = format!("群资料\n{}\n历史摘要\n{}", compact.materials.join("\n"), compact.history.join("\n"));
                    compact.materials = vec!["完整资料和历史摘要已转存至 /conversation/team.txt。请用 context-reader 只读检索，必要时按行读取原文。".into()];
                    compact.history.clear();
                    prompt = prompts::member(&compact, &compact.jobs[idx]);
                    source = Some(text);
                }
            }
            if let Some(id)=&project_id {
                let remote=self.0.chat.groups().await?.iter().any(|group|&group.id==id&&group.remote_project_directory.is_some());
                if remote && read_only {
                    project_id=None;
                    prompt.push_str("\n本轮为远程项目只读讨论。仅参考已授权的群资料，无法读取远程目录，不要声称已检查远程文件。");
                }
            }
            let input = TeamRunInput {
                source,
                run_id,
                model_id: profile.model_id,
                skill_ids: profile.skill_ids,
                mcp_plugin_ids: profile.mcp_plugin_ids,
                project_id,
                prompt,
                read_only,
                planner: index.is_none(),
            };
            let _slot = tokio::select! {
                biased;
                _ = token.cancelled() => return Err(invalid("已取消")),
                slot = self.0.slots.acquire() => slot.map_err(|_|invalid("任务队列已关闭"))?,
            };
            let (tx, mut rx) = mpsc::channel(16);
            let run = self.0.chat.run_team_agent(
                self.0.ai.clone(),
                Some(self.0.web.clone()),
                input,
                tx,
                token.child_token(),
            );
            tokio::pin!(run);
            loop {
                let event = tokio::select! {
                    result = &mut run => break result,
                    Some(event) = rx.recv() => event,
                };
                if let Some(i)=index {
                    let mut live=self.live().await?.lock().await;
                    if token.is_cancelled(){continue}
                    let j=&mut live.data.turn_mut(&turn_id)?.jobs[i];
                    match event{
                        TeamUpdate::Message(m)=>record(j,m),
                        TeamUpdate::Question(q)=>j.question=q,
                    }
                    live.data.revision=live.data.revision.wrapping_add(1);
                    live.notify();
                }
            }
        }
        .await;
        (index, result)
    }
}
fn record(j: &mut TeamJob, m: AiChatMessage) {
    if let Some(old) = j.attempts.iter_mut().find(|old| old.id == m.id) {
        *old = m
    } else {
        j.attempts.push(m)
    }
}
fn ready_jobs(t: &mut TeamTurn) -> Vec<usize> {
    let mut ready = vec![];
    loop {
        let mut changed = false;
        for i in 0..t.jobs.len() {
            if t.jobs[i].status != "queued" {
                continue;
            }
            let deps = t.jobs[i]
                .depends_on
                .iter()
                .filter_map(|id| t.jobs.iter().find(|j| j.id == *id))
                .collect::<Vec<_>>();
            if deps
                .iter()
                .any(|j| matches!(j.status.as_str(), "failed" | "blocked" | "cancelled"))
            {
                t.jobs[i].status = "blocked".into();
                t.jobs[i].report = "等待上游任务通过验收".into();
                changed = true;
            } else if deps.len() == t.jobs[i].depends_on.len()
                && deps.iter().all(|j| j.status == "done")
            {
                ready.push(i);
            }
        }
        if !changed {
            break;
        }
        ready.clear();
    }
    ready
}
fn complete(t: &mut TeamTurn, raw: Option<String>) {
    let done = t.jobs.iter().filter(|j| j.status == "done").count();
    t.status = if done == 0 {
        "failed"
    } else if done == t.jobs.len() {
        "done"
    } else {
        "partial"
    }
    .into();
    t.unread = true;
    t.summary = routing::summarize(t);
    if done > 0
        && t.mode != "selected"
        && !raw.is_some_and(|s| routing::apply_synthesis(t, &s).is_ok())
    {
        t.summary.push_str("\n主控汇总未成功，以上为成员回执。");
    }
    t.history.clear();
}

impl TeamService {
    pub(crate) async fn evidence_host(
        &self,
        run_id: &str,
        message_id: &str,
        call_id: &str,
    ) -> AppResult<&AiChatService> {
        let owned = self
            .live()
            .await?
            .lock()
            .await
            .data
            .turns
            .iter()
            .flat_map(|turn| &turn.jobs)
            .any(|job| {
                job.run_ids.iter().any(|id| id == run_id)
                    && job.attempts.iter().any(|message| {
                        message.id == message_id
                            && message.conversation_id == run_id
                            && message.tool_calls.iter().any(|call| call.id == call_id)
                    })
            });
        require(owned, "所选记录不属于该团队运行")?;
        self.0.chat.team_host().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_dependencies_release_only_after_acceptance_and_isolate_failures() {
        let job = |id: &str, depends_on: &[&str]| TeamJob {
            id: id.into(),
            depends_on: depends_on.iter().map(|v| v.to_string()).collect(),
            status: "queued".into(),
            ..Default::default()
        };
        let mut turn = TeamTurn {
            jobs: vec![
                job("publish", &["test"]),
                job("test", &["develop"]),
                job("develop", &[]),
                job("review", &[]),
            ],
            ..Default::default()
        };
        assert_eq!(ready_jobs(&mut turn), vec![2, 3]);
        turn.jobs[2].status = "running".into();
        turn.jobs[3].status = "done".into();
        assert!(ready_jobs(&mut turn).is_empty());
        turn.jobs[2].status = "done".into();
        assert_eq!(ready_jobs(&mut turn), vec![1]);
        turn.jobs[1].status = "failed".into();
        assert!(ready_jobs(&mut turn).is_empty());
        assert_eq!(turn.jobs[0].status, "blocked");
        complete(&mut turn, None);
        assert!(turn.summary.contains("2/4"));
        assert_eq!(turn.status, "partial");
    }

    #[test]
    fn team_crash_does_not_replay_an_unconfirmed_write() {
        let mut t = TeamTurn {
            status: "running".into(),
            jobs: vec![TeamJob {
                status: "running".into(),
                run_ids: vec!["original".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        recover(&mut t);
        assert_eq!(t.jobs[0].status, "failed");
        assert_eq!(t.jobs[0].run_ids, ["original"]);
        assert!(ready_jobs(&mut t).is_empty());
        assert!(t.unread);
    }
}
