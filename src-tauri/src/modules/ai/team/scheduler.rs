mod dispatch;
mod file_service;
use super::*;
use crate::{
    infrastructure::{ai_team_repository::TeamRepository, database::Persistence},
    modules::{
        ai::{
            AiService,
            chat::{
                AiChatMessageStatus, AiChatService, AiChatTaskStatus, TeamRunInput, TeamUpdate,
            },
        },
        web_search::WebSearchService,
    },
    tasks::{TaskRegistry, TaskState},
};
use dispatch::{Ticket, WorkKind};
use std::sync::Arc;
use tauri::ipc::Channel;
use tokio::sync::{Mutex, Notify, OnceCell, Semaphore, mpsc};
use tokio::task::{JoinError, JoinSet};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

const TEAM_RUN_SLOTS: usize = 4;
type WorkReceipt = (WorkKind, AppResult<AiChatMessage>);

fn worker_failed(_: JoinError) -> AppErrorDto {
    AppErrorDto::new(
        "ai.team_worker_failed",
        "群组执行进程意外停止，请检查执行记录。",
    )
}

#[derive(Clone)]
pub struct TeamService(Arc<Inner>);
struct Inner {
    repo: TeamRepository,
    files: file_service::FileService,
    chat: AiChatService,
    ai: Arc<AiService>,
    web: Arc<WebSearchService>,
    registry: TaskRegistry,
    tracker: TaskTracker,
    shutdown: CancellationToken,
    state: OnceCell<Mutex<Live>>,
    slots: Semaphore,
}
struct ExecutionLease {
    owner: String,
    cancel: CancellationToken,
}
struct Live {
    registry: TaskRegistry,
    dispatch_changed: tokio::sync::watch::Sender<()>,
    data: TeamState,
    channels: HashMap<u32, Channel<u32>>,
    running: HashMap<String, (CancellationToken, Arc<Notify>)>,
    saved: u32,
    leases: HashMap<String, ExecutionLease>,
    recovered_files: Vec<String>,
}
impl Live {
    fn release(&mut self, id: &str, wake: &Arc<Notify>) -> bool {
        if !self
            .running
            .get(id)
            .is_some_and(|(_, current)| Arc::ptr_eq(current, wake))
        {
            return false;
        }
        self.running.remove(id);
        self.leases.retain(|_, lease| lease.owner != id);
        self.wake_successors(id);
        true
    }

    fn wake_successors(&self, id: &str) {
        let Ok(owner) = self.data.turn(id) else {
            return;
        };
        let Some(task) = owner.task_id.as_ref() else {
            return;
        };
        for child in self.data.turns.iter().filter(|v| {
            v.task_id.as_ref() == Some(task)
                && v.plan_revision > owner.plan_revision
                && active(&v.status)
        }) {
            if let Some((_, wake)) = self.running.get(&child.id) {
                wake.notify_one();
            }
        }
    }

    fn stop_inherited(&self, id: &str) -> bool {
        let mut waiting = false;
        if let Ok(turn) = self.data.turn(id) {
            for run in turn
                .jobs
                .iter()
                .filter(|j| j.status == "inherited")
                .filter_map(|j| j.run_ids.last())
            {
                if let Some(lease) = self.leases.get(run).filter(|l| l.owner != id) {
                    lease.cancel.cancel();
                    waiting = true;
                }
            }
        }
        waiting
    }
    fn notify(&mut self) {
        self.channels
            .retain(|_, channel| channel.send(self.data.revision).is_ok());
    }
    async fn save(&mut self, repo: &TeamRepository, mut next: TeamState) -> AppResult<()> {
        next.revision = increment(self.data.revision)?;
        next.versioned();
        next.terminal_updates(&self.data)?;
        repo.write(&next, self.saved).await?;
        for event in next.new_notices(&self.data) {
            self.registry.publish_completion(event);
        }
        self.saved = next.revision;
        self.data = next;
        self.notify();
        Ok(())
    }
}
impl TeamState {
    pub(super) fn dispatch_profile(
        &self,
        id: &str,
        member: &str,
        run: &str,
        index: Option<usize>,
    ) -> AppResult<TeamMember> {
        let turn = self.turn(id)?;
        require(
            active(&turn.status)
                && turn.status != "cancelling"
                && !turn.legacy
                && !turn.excluded_ids.iter().any(|id| id == member),
            "本轮已停止",
        )?;
        let current_run = if let Some(index) = index {
            turn.jobs
                .get(index)
                .filter(|job| job.member_id == member && active(&job.status))
                .and_then(|job| job.run_ids.last())
        } else {
            turn.request_ids.last()
        };
        require(current_run.is_some_and(|id| id == run), "当前执行已被替换")?;
        require(
            self.rooms.iter().any(|r| {
                r.id == turn.room_id
                    && r.project_id == turn.project_id
                    && r.generation == turn.generation
                    && r.member_ids.iter().any(|k| k == member)
            }),
            "成员或项目授权已变更",
        )?;
        let mut profile = turn
            .roster
            .iter()
            .find(|m| m.id == member)
            .ok_or_else(|| invalid("执行成员不存在"))?
            .clone();
        let current = self
            .members
            .iter()
            .find(|m| m.id == member)
            .ok_or_else(|| invalid("该成员已不在团队"))?;
        profile.read_only |= current.read_only;
        profile.skill_ids = allowed_profile_ids(profile.skill_ids, &current.skill_ids);
        profile.mcp_plugin_ids =
            allowed_profile_ids(profile.mcp_plugin_ids, &current.mcp_plugin_ids);
        Ok(profile)
    }

    pub(super) fn prior_attempts(&self, turn: &TeamTurn, job: &TeamJob, run: &str) -> Vec<String> {
        let mut runs = vec![];
        for previous in self.turns.iter().filter(|p| {
            p.id == turn.id
                || (turn.task_id.is_some()
                    && p.task_id == turn.task_id
                    && p.room_id == turn.room_id
                    && p.generation == turn.generation
                    && p.plan_revision < turn.plan_revision)
        }) {
            for attempt in previous
                .jobs
                .iter()
                .filter(|j| {
                    j.id == job.id || previous.id != turn.id && j.goal.trim() == job.goal.trim()
                })
                .flat_map(|j| &j.run_ids)
            {
                if attempt != run && !runs.contains(attempt) {
                    runs.push(attempt.clone());
                }
            }
        }
        runs
    }

    fn candidate_runs(&self, turn: &TeamTurn, job: &TeamJob, run: &str) -> Vec<String> {
        if turn.project_id.is_none()
            || !matches!(turn.mode.as_str(), "dispatch" | "selected")
            || turn.is_support(job)
        {
            return Vec::new();
        }
        let mut candidates = Vec::new();
        for prior in self.turns.iter().filter(|t| {
            t.room_id == turn.room_id
                && t.generation == turn.generation
                && t.project_id == turn.project_id
                && matches!(t.mode.as_str(), "dispatch" | "selected")
                && (t.id == turn.id
                    || (t.task_id.is_some()
                        && t.task_id == turn.task_id
                        && t.plan_revision < turn.plan_revision
                        && t.status != "cancelled"))
        }) {
            for source in &prior.jobs {
                if source.id != job.id
                    || source.member_id != job.member_id
                    || prior.is_support(source)
                    || matches!(source.status.as_str(), "done" | "cancelled")
                {
                    continue;
                }
                for id in &source.run_ids {
                    if id != run && !candidates.contains(id) {
                        candidates.push(id.clone());
                    }
                }
            }
        }
        candidates
    }

    fn stop_unreleased(&mut self, id: &str, failed: &[usize]) -> AppResult<()> {
        for &i in failed {
            let job = &mut self.turn_mut(id)?.jobs[i];
            job.status = "interrupted".into();
            job.question = None;
            job.report = "执行资源未确认释放，请先核对操作结果".into();
        }
        Ok(())
    }

    fn reconcile_prior_runs(
        &mut self,
        id: &str,
        leases: &HashMap<String, ExecutionLease>,
    ) -> AppResult<HashSet<String>> {
        let t = self.turn(id)?;
        let uncertain: HashSet<_> = self
            .turns
            .iter()
            .filter(|v| {
                v.task_id == t.task_id && v.room_id == t.room_id && v.generation == t.generation
            })
            .flat_map(|v| &v.jobs)
            .filter(|j| j.status == "interrupted")
            .filter_map(|j| j.run_ids.last())
            .collect();
        let mut wait = HashSet::new();
        let mut stop = vec![];
        for (idx, j) in t
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| j.status == "queued")
        {
            let runs = self.prior_attempts(t, j, "");
            if runs.iter().any(|run| uncertain.contains(run)) {
                stop.push(idx);
            } else if runs.iter().any(|run| leases.contains_key(run)) {
                wait.insert(j.id.clone());
            }
        }
        self.stop_unreleased(id, &stop)?;
        Ok(wait)
    }

    fn interrupt_cleanup(&mut self, id: &str) -> AppResult<()> {
        let t = self.turn_mut(id)?;
        t.status = "interrupted".into();
        t.summary = "执行资源未确认释放，请先核对操作结果".into();
        for job in &mut t.jobs {
            if active(&job.status) {
                job.status = "interrupted".into();
                job.report = t.summary.clone();
                job.question = None;
            }
        }
        Ok(())
    }
}
pub(super) fn recover(t: &mut TeamTurn) {
    if !active(&t.status) {
        return;
    }
    for index in 0..t.jobs.len() {
        let j = &mut t.jobs[index];
        if matches!(
            j.status.as_str(),
            "running" | "paused" | "pausing" | "inherited"
        ) {
            if j.run_ids.last().is_some_and(|id| {
                j.attempts.last().is_some_and(|m| {
                    m.conversation_id == *id && m.status == AiChatMessageStatus::Completed
                })
            }) {
                routing::recover_member(t, index, false);
            } else {
                j.status = "failed".into();
                j.report = "上次执行中断，请核对已发生的操作再重试".into();
            }
            t.settle_page_recheck(index);
        }
    }
    // A queued check that cannot safely resume must not strand its writer in
    // the waiting state. Continuing the plan will retry only the read-only check.
    for index in 0..t.jobs.len() {
        if t.jobs[index].status == "queued"
            && t.page_exchange(&t.jobs[index])
                .is_some_and(|e| e.kind == "recheckPage")
        {
            t.jobs[index].status = "failed".into();
            t.jobs[index].report = RESUME_PENDING.into();
            t.settle_page_recheck(index);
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
                j.status = "blocked".into();
                j.report = RESUME_PENDING.into();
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
        let files = file_service::FileService::new(&chat, blocking.clone());
        Self(Arc::new(Inner {
            files,
            repo: TeamRepository::new(db, blocking),
            chat,
            ai,
            web,
            registry,
            tracker: TaskTracker::new(),
            shutdown: CancellationToken::new(),
            state: OnceCell::new(),
            slots: Semaphore::new(TEAM_RUN_SLOTS),
        }))
    }
    pub fn shutdown(&self) {
        self.0.shutdown.cancel();
        self.0.tracker.close();
    }
    pub async fn join(&self) {
        self.0.tracker.wait().await;
        self.0.files.shutdown().await;
    }
    async fn import_usage(
        &self,
        data: &mut TeamState,
        id: &str,
        run: &str,
        member: &str,
        phase: &str,
    ) -> AppResult<()> {
        let result = self.0.chat.team_usage(run, member, phase).await;
        accept_usage(data, id, run, member, phase, result)
    }
    async fn live(&self) -> AppResult<&Mutex<Live>> {
        self.0
            .state
            .get_or_try_init(|| async {
                let mut data = self.0.repo.read().await?;
                self.0.files.recover(&data).await?;
                for turn in &mut data.turns {
                    for job in &mut turn.jobs {
                        for run in &job.run_ids {
                            if let Some(m) = self.0.chat.team_history(run).await? {
                                job.attempts.push(m);
                            }
                        }
                    }
                }
                data.recover_legacy_messages(&self.0.chat).await;
                let pending: Vec<_> = data
                    .turns
                    .iter()
                    .filter(|turn| {
                        active(&turn.status)
                            && (!matches!(turn.status.as_str(), "planning" | "queued")
                                || turn.legacy
                                || turn.jobs.iter().any(|job| {
                                    matches!(
                                        job.status.as_str(),
                                        "running" | "pausing" | "inherited"
                                    )
                                }))
                    })
                    .map(|turn| turn.id.clone())
                    .collect();
                let mut live = Live {
                    registry: self.0.registry.clone(),
                    dispatch_changed: tokio::sync::watch::channel(()).0,
                    saved: data.revision,
                    leases: HashMap::new(),
                    recovered_files: vec![],
                    data,
                    channels: HashMap::new(),
                    running: HashMap::new(),
                };
                let missing: Vec<_> = live
                    .data
                    .turns
                    .iter()
                    .flat_map(|t| {
                        t.pending_usage
                            .iter()
                            .map(|query| (t.id.clone(), query.clone()))
                    })
                    .collect();
                if !pending.is_empty() || !missing.is_empty() {
                    let mut next = live.data.clone();
                    let mut dirty = !pending.is_empty();
                    for (id, query) in missing {
                        match self
                            .0
                            .chat
                            .team_usage(&query.run_id, &query.member_id, &query.phase)
                            .await
                        {
                            Ok(entries) if !entries.is_empty() => {
                                next.apply_usage(&id, &query.run_id, entries)?;
                                next.recover_read(&id, &query)?;
                                dirty = true;
                            }
                            _ => tracing::warn!("team request receipt recovery pending"),
                        }
                    }
                    for id in pending {
                        let turn = next.turn(&id)?;
                        let legitimate = !turn.legacy
                            && turn.status != "cancelling"
                            && next.rooms.iter().any(|room| {
                                room.id == turn.room_id
                                    && room.generation == turn.generation
                                    && room.project_id == turn.project_id
                            });
                        let finished: Vec<_> = turn
                            .jobs
                            .iter()
                            .enumerate()
                            .filter(|(_, job)| {
                                legitimate
                                    && matches!(
                                        job.status.as_str(),
                                        "running" | "pausing" | "paused"
                                    )
                                    && job.attempts.last().is_some_and(|m| {
                                        job.run_ids.last() == Some(&m.conversation_id)
                                            && m.status == AiChatMessageStatus::Completed
                                    })
                            })
                            .map(|(i, job)| {
                                (
                                    i,
                                    job.member_id.clone(),
                                    job.run_ids.last().cloned().unwrap_or_default(),
                                )
                            })
                            .collect();
                        for (i, member, run) in finished {
                            let turn = next.turn(&id)?;
                            let phase = if matches!(turn.mode.as_str(), "discuss" | "reply") {
                                "reply"
                            } else {
                                "work"
                            };
                            self.import_usage(&mut next, &id, &run, &member, phase)
                                .await?;
                            let current = next.is_current_plan(next.turn(&id)?);
                            let turn = next.turn_mut(&id)?;
                            routing::recover_member(turn, i, current);
                            if current {
                                turn.request_page_recheck(i);
                            }
                            turn.settle_page_recheck(i);
                            next.receive(&id, i)?;
                        }
                        let current = legitimate && next.is_current_plan(next.turn(&id)?);
                        let turn = next.turn_mut(&id)?;
                        if turn.status == "cancelling" {
                            next.interrupt_cleanup(&id)?;
                        } else if current && turn.can_resume_page_recheck() {
                            turn.status = "queued".into();
                        } else {
                            recover(turn);
                        }
                    }
                    if dirty {
                        live.save(&self.0.repo, next).await?;
                    }
                }
                live.recovered_files = live.data.pending_artifact_turns();
                let queued: Vec<_> = live
                    .data
                    .turns
                    .iter()
                    .filter(|t| active(&t.status))
                    .map(|t| t.id.clone())
                    .collect();
                for id in queued {
                    live.data.refresh_context(&id)?;
                }
                Ok(Mutex::new(live))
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
        let lock = self.live().await?;
        let registered = std::mem::take(&mut lock.lock().await.recovered_files);
        for id in registered {
            if let Err(error) = self.sync_turn_files(&id).await {
                tracing::warn!(code=%error.code,"team artifact recovery pending");
                lock.lock().await.recovered_files.push(id);
            }
        }
        let mut live = lock.lock().await;
        if !self.0.shutdown.is_cancelled() {
            let pending: Vec<_> = live
                .data
                .turns
                .iter()
                .filter(|t| {
                    !t.legacy
                        && matches!(t.status.as_str(), "planning" | "queued")
                        && !live.running.contains_key(&t.id)
                })
                .map(|t| t.id.clone())
                .collect();
            for id in pending {
                self.launch(&mut live, id);
            }
        }
        if let Some(channel) = channel {
            live.channels.insert(channel.id(), channel);
        }
        Ok(live.data.clone())
    }
    pub async fn messages(&self, query: TeamMessageQuery) -> AppResult<TeamMessagePage> {
        self.live().await?.lock().await.data.page(&query)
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
                    .find(|j| {
                        j.id == job_id
                            && matches!(j.status.as_str(), "running" | "inherited")
                            && j.question.is_some()
                    })
                    .and_then(|j| j.run_ids.last())
                    .cloned()
                    .ok_or_else(|| invalid("提问已失效"))?
            };
            self.0.chat.team_control(&id, action).await?;
            return self.snapshot(None).await;
        }
        if let TeamAction::Retry { turn_id, job_id } = &action {
            let runs = {
                let live = self.live().await?.lock().await;
                let t = live.data.turn(turn_id)?;
                require(
                    t.task_id.is_none()
                        || !live.data.turns.iter().any(|v| {
                            v.room_id == t.room_id
                                && v.generation == t.generation
                                && v.task_id == t.task_id
                                && v.plan_revision > t.plan_revision
                        }),
                    "已有新计划，请在最新记录中继续",
                )?;
                t.jobs
                    .iter()
                    .find(|j| j.id == *job_id)
                    .map(|j| j.run_ids.clone())
                    .unwrap_or_default()
            };
            self.0.chat.verify_team_retry(&runs).await?;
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
        self.preflight_files(&action).await?;
        let mut live = self.live().await?.lock().await;
        let pause = if let TeamAction::Pause { turn_id, paused } = &action {
            Some((turn_id.clone(), *paused))
        } else {
            None
        };
        let cleanup = match &action {
            TeamAction::DeleteRoom { room_id } => Some(
                live.data
                    .files
                    .iter()
                    .filter(|f| &f.room_id == room_id)
                    .cloned()
                    .collect(),
            ),
            TeamAction::SaveRoom { room }
                if live
                    .data
                    .rooms
                    .iter()
                    .any(|r| r.id == room.id && r.project_id != room.project_id) =>
            {
                Some(vec![])
            }
            _ => None,
        };
        let mut next = live.data.clone();
        let resend =
            matches!(&action,TeamAction::Send{id,..} if next.turns.iter().any(|t| &t.id==id));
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
        if resend && start.is_none() {
            return Ok(live.data.clone());
        }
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
            self.launch(&mut live, id);
        }
        if let Some((id, _)) = &pause {
            live.dispatch_changed.send_replace(());
            if let Some((_, wake)) = live.running.get(id) {
                wake.notify_one();
            }
        }
        let snapshot = live.data.clone();
        drop(live);
        if let Some((id, paused)) = pause {
            self.apply_pause(&id, paused).await?;
        }
        if let Some(removed) = cleanup {
            self.cleanup_removed_files(removed).await?;
        }
        Ok(snapshot)
    }

    fn launch(&self, live: &mut Live, id: String) {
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
                let outcome = match outcome {
                    Ok(()) if !token.is_cancelled() => owner.sync_turn_files(&id).await,
                    outcome => outcome,
                };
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
                        let owned = live.release(&id, &wake);
                        let mut next = live.data.clone();
                        if !owned
                            && next.turn(&id).is_ok_and(|v| !active(&v.status))
                            && !live.recovered_files.contains(&id)
                        {
                            live.recovered_files.push(id.clone());
                        }
                        if owned && let Ok(t) = next.turn_mut(&id) {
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

    #[cfg(test)]
    pub(in crate::modules::ai::team) async fn wake_for_test(&self, id: &str) {
        let live = self.live().await.unwrap().lock().await;
        live.running.get(id).unwrap().1.notify_one();
    }

    #[cfg(test)]
    pub(in crate::modules::ai::team) async fn contend_for_test(
        &self,
        id: &str,
        respond: impl FnOnce(),
    ) {
        let live = self.live().await.unwrap().lock().await;
        let wake = live.running.get(id).unwrap().1.clone();
        respond();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        wake.notify_one();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        drop(live);
    }

    async fn apply_pause(&self, id: &str, paused: bool) -> AppResult<()> {
        let runs = {
            let live = self.live().await?.lock().await;
            let turn = live.data.turn(id)?;
            if turn.paused != paused || !active(&turn.status) {
                return Ok(());
            }
            turn.jobs
                .iter()
                .filter(|j| {
                    matches!(
                        j.status.as_str(),
                        "running" | "paused" | "pausing" | "inherited"
                    )
                })
                .filter_map(|j| j.run_ids.last().cloned())
                .collect::<Vec<_>>()
        };
        for run in runs {
            let action = if paused {
                AgentAction::Pause
            } else {
                AgentAction::Resume
            };
            match self.0.chat.team_control(&run, action).await {
                Err(error) if error.code != "ai.chat_task_not_found" => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    async fn drive(
        &self,
        id: &str,
        token: &CancellationToken,
        wake: &Arc<Notify>,
        external: &CancellationToken,
    ) -> AppResult<()> {
        // Members must be polled independently while the coordinator queues on the same FIFO mutex.
        let mut work = JoinSet::new();
        let workers = token.child_token();
        let mut outcome = self
            .drive_turn(id, &workers, wake, external, &mut work)
            .await;
        if external.is_cancelled() {
            token.cancel();
        }
        workers.cancel();
        while let Some(receipt) = work.join_next().await {
            match receipt {
                Ok((_, Err(error))) if error.code == "ai.agent_cleanup_timeout" => {
                    outcome = Err(error)
                }
                Err(error) if outcome.is_ok() => outcome = Err(worker_failed(error)),
                _ => {}
            }
        }
        outcome
    }

    fn start_worker(
        &self,
        work: &mut JoinSet<WorkReceipt>,
        ticket: Ticket,
        token: CancellationToken,
    ) {
        let service = self.clone();
        work.spawn(async move { service.run(ticket, token).await });
    }

    async fn drive_turn(
        &self,
        id: &str,
        token: &CancellationToken,
        wake: &Arc<Notify>,
        external: &CancellationToken,
        work: &mut JoinSet<WorkReceipt>,
    ) -> AppResult<()> {
        let lock = self.live().await?;
        let mut correction: Option<String> = None;
        let mut cleanup_failure = None;
        let mut unreleased = vec![];
        loop {
            if external.is_cancelled() {
                token.cancel();
            }
            if token.is_cancelled() {
                let mut receipts = vec![];
                lock.lock().await.stop_inherited(id);
                while let Some(receipt) = work.join_next().await {
                    let (kind, result) = receipt.map_err(worker_failed)?;
                    let index = kind.index();
                    match (index, result) {
                        (Some(i), Ok(m)) => receipts.push((i, m)),
                        (_, Err(error)) if error.code == "ai.agent_cleanup_timeout" => {
                            unreleased.extend(index);
                            cleanup_failure = Some(error)
                        }
                        _ => {}
                    }
                }
                let mut live = loop {
                    let live = lock.lock().await;
                    if !live.stop_inherited(id) {
                        break live;
                    }
                    drop(live);
                    wake.notified().await;
                };
                if live
                    .data
                    .turn(id)
                    .is_ok_and(|t| active(&t.status) || !receipts.is_empty())
                    || cleanup_failure.is_some()
                {
                    let mut next = live.data.clone();
                    next.stop_unreleased(id, &unreleased)?;
                    let t = next.turn_mut(id)?;
                    for (i, m) in receipts {
                        if let Some(job) = t.jobs.get_mut(i)
                            && job.run_ids.contains(&m.conversation_id)
                        {
                            record(job, m);
                        }
                    }
                    let parent_failed = next
                        .turn(id)?
                        .jobs
                        .iter()
                        .filter(|j| j.status == "inherited")
                        .any(|j| {
                            next.turn(id)
                                .ok()
                                .and_then(|t| next.original_job(t, j))
                                .is_some_and(|old| old.status == "interrupted")
                        });
                    if cleanup_failure.is_some() || parent_failed {
                        next.interrupt_cleanup(id)?;
                    } else if active(&next.turn(id)?.status) {
                        next.change(TeamAction::Cancel { turn_id: id.into() })?;
                    }
                    live.save(&self.0.repo, next).await?;
                    if let Some(error) = cleanup_failure.take() {
                        return Err(error);
                    }
                }
                live.release(id, wake);
                return Ok(());
            }
            {
                let mut live = lock.lock().await;
                let mut next = live.data.clone();
                next.inherit_jobs(id)?;
                next.turn_mut(id)?.resume_page_rechecks();
                let waiting_release = next.reconcile_prior_runs(id, &live.leases)?;
                let inherited_busy = {
                    let turn = next.turn(id)?;
                    turn.jobs
                        .iter()
                        .filter(|j| j.status == "inherited")
                        .any(|j| {
                            next.original_job(turn, j).is_some_and(|owner| {
                                matches!(owner.status.as_str(), "running" | "pausing")
                            })
                        })
                };
                let t = next.turn_mut(id)?;
                if !active(&t.status) {
                    live.release(id, wake);
                    return Ok(());
                }
                let summary_in_flight = t.status == "summarizing" && !work.is_empty();
                if t.status == "planning" {
                    let ticket = Ticket::reserve(t, WorkKind::Plan, correction.clone())?;
                    self.start_worker(work, ticket, token.child_token());
                    t.status = "running".into();
                } else if !summary_in_flight && t.paused && t.jobs.iter().any(|j| active(&j.status))
                {
                    t.status = if inherited_busy
                        || t.jobs
                            .iter()
                            .any(|j| matches!(j.status.as_str(), "running" | "pausing"))
                    {
                        "pausing"
                    } else {
                        "paused"
                    }
                    .into();
                } else if !summary_in_flight {
                    let ready = ready_jobs(t);
                    for idx in ready {
                        if work.len() >= TEAM_RUN_SLOTS {
                            break;
                        }
                        if waiting_release.contains(&t.jobs[idx].id) {
                            continue;
                        }
                        let ticket = Ticket::reserve(t, WorkKind::Member(idx), None)?;
                        let token = token.child_token();
                        live.leases.insert(
                            ticket.run_id.clone(),
                            ExecutionLease {
                                owner: id.to_owned(),
                                cancel: token.clone(),
                            },
                        );
                        self.start_worker(work, ticket, token);
                    }
                    if work.is_empty() {
                        if !waiting_release.is_empty()
                            || t.jobs
                                .iter()
                                .any(|j| matches!(j.status.as_str(), "inherited" | "waiting"))
                        {
                            t.status = "waiting".into();
                        } else if t.needs_synthesis() {
                            t.status = "summarizing".into();
                            let ticket = Ticket::reserve(t, WorkKind::Summary, None)?;
                            self.start_worker(work, ticket, token.child_token());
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
                    live.release(id, wake);
                    return Ok(());
                }
            }
            let (kind, result) = tokio::select! {
                _ = external.cancelled() => { token.cancel(); continue; }
                _ = token.cancelled() => continue,
                _ = wake.notified() => continue,
                Some(result) = work.join_next(), if !work.is_empty() => result.map_err(worker_failed)?,
            };
            let index = kind.index();
            let mut live = lock.lock().await;
            if token.is_cancelled() {
                match (index, result) {
                    (Some(i), Ok(m)) => record(&mut live.data.turn_mut(id)?.jobs[i], m),
                    (_, Err(error)) if error.code == "ai.agent_cleanup_timeout" => {
                        unreleased.extend(index);
                        cleanup_failure = Some(error)
                    }
                    _ => {}
                }
                continue;
            }
            let mut next = live.data.clone();
            let mut effects = coordinator::Effects::default();
            let current = next.is_current_plan(next.turn(id)?);
            let t = next.turn_mut(id)?;
            if !active(&t.status) {
                continue;
            }
            if let Some(i) = index {
                let j = &mut t.jobs[i];
                if !matches!(
                    j.status.as_str(),
                    "running" | "paused" | "pausing" | "superseded"
                ) || result
                    .as_ref()
                    .is_ok_and(|m| j.run_ids.last() != Some(&m.conversation_id))
                {
                    continue;
                }
                let may_recheck = current && j.question.is_none() && result.is_ok();
                j.question = None;
                if let Some(run) = j.run_ids.last() {
                    live.leases.remove(run);
                }
                if j.status == "superseded" {
                    match result {
                        Ok(message) => record(j, message),
                        Err(error) if error.code == "ai.agent_cleanup_timeout" => {
                            next.stop_unreleased(id, &[i])?
                        }
                        Err(_) => {}
                    }
                    live.save(&self.0.repo, next).await?;
                    live.wake_successors(id);
                    continue;
                }
                match result {
                    Ok(message) => {
                        record(j, message);
                        routing::finish(j);
                    }
                    Err(e) => {
                        j.status = if e.code == "ai.agent_cleanup_timeout" {
                            "interrupted"
                        } else {
                            "failed"
                        }
                        .into();
                        j.report = e.message;
                    }
                }
                if current
                    || t.page_exchange(&t.jobs[i])
                        .is_some_and(|e| e.kind == "recheckPage")
                {
                    routing::handle_coordination(t, i);
                }
                if may_recheck {
                    t.request_page_recheck(i);
                }
                t.settle_page_recheck(i);
                next.receive(id, i)?;
            } else if kind == WorkKind::Summary {
                let content = result
                    .ok()
                    .filter(|m| {
                        m.status == AiChatMessageStatus::Completed && m.agent_failure_code.is_none()
                    })
                    .map(|m| m.content);
                let publish = content.is_some();
                complete(t, content);
                let turn = t.clone();
                let member = turn
                    .roster
                    .iter()
                    .find(|m| m.id == turn.leader_id)
                    .ok_or_else(|| invalid("原主控已失效"))?;
                if publish
                    && !turn.summary.is_empty()
                    && !next.messages.iter().any(|m| {
                        m.turn_id == turn.id && m.author.is_some() && m.body.trim() == turn.summary
                    })
                {
                    next.append_reply(
                        &turn,
                        member,
                        &turn.summary,
                        turn.request_ids.last().map_or("summary", String::as_str),
                        &[],
                    )?;
                }
            } else {
                let msg = result?;
                require(
                    msg.status == AiChatMessageStatus::Completed,
                    "无法完成自动分工",
                )?;
                let mut proposed = next.clone();
                match proposed.coordinate(id, &msg.content) {
                    Err(error) if correction.is_none() => {
                        correction = Some(error.message);
                        next.turn_mut(id)?.status = "planning".into();
                    }
                    Err(error) => return Err(error),
                    Ok(accepted) => {
                        effects = accepted;
                        next = proposed;
                    }
                }
            }
            let finished = !active(&next.turn(id)?.status);
            self.save_response(&mut live, next, id, index, token)
                .await?;
            if index.is_some() {
                live.wake_successors(id);
            }
            for run in effects.revoke {
                if let Some(lease) = live.leases.get(&run) {
                    lease.cancel.cancel();
                }
            }
            for stop in effects.stop {
                if let Some((token, _)) = live.running.get(&stop) {
                    token.cancel();
                }
            }
            for start in effects.start {
                self.launch(&mut live, start);
            }
            if !effects.pauses.is_empty() {
                live.dispatch_changed.send_replace(());
            }
            for (key, _) in &effects.pauses {
                if let Some((_, w)) = live.running.get(key) {
                    w.notify_one();
                }
            }
            if finished {
                live.release(id, wake);
            }
            drop(live);
            for (key, paused) in effects.pauses {
                self.apply_pause(&key, paused).await?;
            }
            if finished {
                return Ok(());
            }
        }
    }

    async fn run(&self, ticket: Ticket, token: CancellationToken) -> WorkReceipt {
        let kind = ticket.kind;
        let index = kind.index();
        let result = async {
            let (_slot, input, phase) = tokio::select! {
                biased;
                _=token.cancelled()=>return Err(invalid("已取消")),
                ready=ticket.prepare(self,&token)=>ready?,
            };
            let inspect_only = input.inspect_only;
            let (turn_id, member, run_id) = ticket.into_parts();
            let (tx, mut rx) = mpsc::channel(16);
            let run = self.0.chat.run_team_agent(
                self.0.ai.clone(),
                Some(self.0.web.clone()),
                input,
                tx,
                token.child_token(),
            );
            tokio::pin!(run);
            let response = loop {
                let event = tokio::select! {
                    biased;
                    Some(event) = rx.recv() => event,
                    result = &mut run => break result,
                };
                if let Some(i) = index {
                    let mut live = self.live().await?.lock().await;
                    if token.is_cancelled() {
                        continue;
                    }
                    let requested_pause = live.data.effective_pause(&run_id);
                    let turn = live.data.turn_mut(&turn_id)?;
                    let j = &mut turn.jobs[i];
                    if j.status == "superseded" || j.run_ids.last() != Some(&run_id) {
                        continue;
                    }
                    let mut adjust = None;
                    let mut question_notice = None;
                    match event {
                        TeamUpdate::Read { request_id, at } => {
                            let source_id = turn.source_id.clone();
                            if !matches!(phase, "reply" | "work")
                                || live
                                    .data
                                    .dispatch_profile(&turn_id, &member, &run_id, Some(i))
                                    .is_err()
                            {
                                continue;
                            }
                            let mut next = live.data.clone();
                            if next.insert_read(&source_id, &member, request_id, at)
                                && let Err(error) = live.save(&self.0.repo, next).await
                            {
                                tracing::warn!(code = %error.code, "team read receipt unavailable");
                            }
                            continue;
                        }
                        TeamUpdate::Message(m) => record(j, m),
                        TeamUpdate::Question(q) => {
                            if let Some(batch) = &q {
                                if j.question.as_ref().is_none_or(|prior| prior.id != batch.id) {
                                    question_notice = Some(batch.id.clone());
                                }
                            }
                            j.question = q;
                        }
                        TeamUpdate::State(status) => {
                            j.status = match status {
                                AiChatTaskStatus::Paused => "paused",
                                AiChatTaskStatus::Pausing => "pausing",
                                _ => "running",
                            }
                            .into();
                            if requested_pause && status == AiChatTaskStatus::Running {
                                adjust = Some(AgentAction::Pause);
                            }
                            if !requested_pause && status == AiChatTaskStatus::Paused {
                                adjust = Some(AgentAction::Resume);
                            }
                            if turn.paused
                                && turn.jobs.iter().all(|item| {
                                    !matches!(item.status.as_str(), "running" | "pausing")
                                })
                            {
                                turn.status = "paused".into();
                            }
                        }
                    }
                    if let Some(key) = question_notice {
                        if let Some(event) = live.data.decision_notice(&turn_id, &key) {
                            live.registry.publish_completion(event);
                        }
                    }
                    live.data.revision = increment(live.data.revision)?;
                    live.notify();
                    live.wake_successors(&turn_id);
                    drop(live);
                    if let Some(action) = adjust {
                        let _ = self.0.chat.team_control(&run_id, action).await;
                    }
                }
            };
            let result = self.0.chat.team_usage(&run_id, &member, phase).await;
            let mut live = self.live().await?.lock().await;
            accept_usage(&mut live.data, &turn_id, &run_id, &member, phase, result)?;
            if inspect_only && let Ok(message) = &response {
                let blocker = serde_json::from_str::<serde_json::Value>(&message.content)
                    .ok()
                    .and_then(|report| report["blocker"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                return Err(AppErrorDto::new(
                    "ai.agent_operation_uncertain",
                    format!("前次操作结果待核对，本次仅允许查阅候选与项目，未重放操作。{blocker}"),
                ));
            }
            response
        }
        .await;
        (kind, result)
    }
}
fn accept_usage(
    data: &mut TeamState,
    id: &str,
    run: &str,
    member: &str,
    phase: &str,
    result: AppResult<Vec<TeamRequestUsage>>,
) -> AppResult<()> {
    if let Ok(entries) = result
        && !entries.is_empty()
    {
        return data.apply_usage(id, run, entries);
    }
    let t = data.turn_mut(id)?;
    if !t.usage.iter().any(|r| r.run_id == run) && !t.pending_usage.iter().any(|q| q.run_id == run)
    {
        t.pending_usage.push(TeamUsageLookup {
            run_id: run.into(),
            member_id: member.into(),
            phase: phase.into(),
        });
    }
    Ok(())
}

fn allowed_profile_ids(
    saved: Option<Vec<String>>,
    current: &Option<Vec<String>>,
) -> Option<Vec<String>> {
    match (saved, current) {
        (Some(list), Some(allowed)) => {
            Some(list.into_iter().filter(|id| allowed.contains(id)).collect())
        }
        (Some(list), None) => Some(list),
        (None, allowed) => allowed.clone(),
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
            if deps.iter().any(|j| {
                matches!(
                    j.status.as_str(),
                    "failed" | "blocked" | "cancelled" | "interrupted" | "superseded"
                )
            }) {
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
    t.status = if t.jobs.iter().any(|j| j.status == "superseded") {
        "superseded"
    } else if t.jobs.iter().any(|j| j.status == "interrupted") {
        "interrupted"
    } else if done == 0 {
        "failed"
    } else if done == t.jobs.len() {
        "done"
    } else {
        "partial"
    }
    .into();
    t.unread = true;
    t.summary = routing::summarize(t);
    if let Some(raw) = raw {
        if routing::apply_synthesis(t, &raw).is_err() {
            t.summary.clear();
        }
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
        let live = self.live().await?.lock().await;
        let owned = live
            .data
            .turns
            .iter()
            .filter(|t| {
                live.data.rooms.iter().any(|room| {
                    room.id == t.room_id
                        && room.generation == t.generation
                        && room.project_id == t.project_id
                })
            })
            .flat_map(|turn| &turn.jobs)
            .any(|job| {
                job.run_ids.iter().any(|id| id == run_id)
                    && job.attempts.iter().any(|message| {
                        message.id == message_id
                            && message.conversation_id == run_id
                            && message.tool_calls.iter().any(|call| call.id == call_id)
                    })
            });
        drop(live);
        require(owned, "所选记录不属于该团队运行")?;
        self.0.chat.team_host().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_waits_for_an_existing_step_without_polling_or_duplicating_work() {
        use super::super::{
            cooperation::Request,
            tests::{plan_for, post, setup},
        };
        let (mut s, _) = setup();
        let first = post(&mut s, "写预约页面和说明");
        let plan = plan_for(&s);
        s.coordinate(&first, &plan.to_string()).unwrap();
        let t = s.turn_mut(&first).unwrap();
        t.status = "running".into();
        t.jobs[0].status = "running".into();
        t.jobs[1].status = "failed".into();
        t.jobs[1].reply = "缺少文案".into();
        t.jobs[1].run_ids.push("waiter".into());
        let wait = |id: &str| Request::AwaitHandoff { job_id: id.into() };
        for id in ["ui", "review", "absent"] {
            assert!(t.collaborate(1, wait(id)).is_err());
            assert_eq!(t.plan_revision, 1);
            assert!(t.jobs[1].depends_on.is_empty());
        }
        t.collaborate(1, wait("copy")).unwrap();
        assert_eq!(t.jobs.len(), 3);
        assert_eq!(t.plan_revision, 2);
        assert!(ready_jobs(t).is_empty());
        assert_eq!(t.jobs[1].depends_on, ["copy"]);
        let mut blocked = t.clone();
        blocked.jobs[0].status = "failed".into();
        assert!(ready_jobs(&mut blocked).is_empty());
        assert_eq!(blocked.jobs[1].status, "blocked");
        assert_eq!(blocked.jobs[2].status, "blocked");
        t.jobs[0].status = "done".into();
        assert_eq!(ready_jobs(t), [1]);
        t.jobs[1].status = "failed".into();
        t.jobs[1].reply = "仍然等".into();
        t.jobs[1].run_ids.push("second".into());
        assert!(t.collaborate(1, wait("copy")).is_err());
        assert_eq!(t.plan_revision, 2);
    }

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

#[cfg(test)]
mod candidate_tests {
    use super::*;

    #[test]
    fn candidate_scope_does_not_follow_shared_goals_or_cross_project_boundaries() {
        let mut state = TeamState::default();
        let job = TeamJob {
            id: "j9".into(),
            member_id: "owner".into(),
            status: "running".into(),
            goal: "finish".into(),
            run_ids: vec!["now".into()],
            ..Default::default()
        };
        let now = TeamTurn {
            id: "current".into(),
            task_id: Some("one".into()),
            generation: 1,
            plan_revision: 2,
            room_id: "room".into(),
            project_id: Some("project".into()),
            mode: "dispatch".into(),
            jobs: vec![job.clone()],
            ..Default::default()
        };
        let mut earlier = now.clone();
        earlier.id = "previous".into();
        earlier.plan_revision = 1;
        earlier.jobs[0].run_ids = vec!["older".into()];
        earlier.jobs[0].status = "superseded".into();
        earlier.jobs[0].goal = "initial".into();
        state.turns = vec![earlier.clone(), now.clone()];
        assert_eq!(state.candidate_runs(&now, &job, "now"), vec!["older"]);
        for i in 0..9 {
            let mut other = earlier.clone();
            match i {
                0 => other.generation += 1,
                1 => other.room_id = "another".into(),
                2 => other.project_id = None,
                3 => other.task_id = Some("different".into()),
                4 => other.jobs[0].member_id = "other".into(),
                5 => {
                    other.jobs[0].id = "other".into();
                    other.jobs[0].goal = job.goal.clone();
                }
                6 => other.status = "cancelled".into(),
                7 => other.plan_revision += 1,
                _ => other.jobs[0].status = "done".into(),
            }
            state.turns[0] = other;
            assert!(state.candidate_runs(&now, &job, "now").is_empty(), "{i}");
        }
    }
}
