use super::*;
use tokio::sync::SemaphorePermit;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkKind {
    Plan,
    Member(usize),
    Summary,
}

impl WorkKind {
    pub fn index(self) -> Option<usize> {
        match self {
            Self::Member(index) => Some(index),
            _ => None,
        }
    }
}

pub(super) struct Ticket {
    pub kind: WorkKind,
    pub run_id: String,
    turn_id: String,
    member: String,
    correction: Option<String>,
}

impl Ticket {
    pub fn reserve(
        t: &mut TeamTurn,
        kind: WorkKind,
        correction: Option<String>,
    ) -> AppResult<Self> {
        let run_id = uuid::Uuid::new_v4().to_string();
        let member = match kind {
            WorkKind::Member(i) => {
                let job = t.jobs.get_mut(i).ok_or_else(|| invalid("分工已失效"))?;
                job.status = "running".into();
                job.run_ids.push(run_id.clone());
                job.member_id.clone()
            }
            WorkKind::Plan => {
                let planner = routing::planner_id(t)?;
                t.planner_id = Some(planner.clone());
                planner
            }
            WorkKind::Summary => t.leader_id.clone(),
        };
        if kind.index().is_none() {
            t.request_ids.push(run_id.clone());
        }
        Ok(Self {
            kind,
            run_id,
            turn_id: t.id.clone(),
            member,
            correction,
        })
    }

    fn check(&self, live: &mut Live) -> AppResult<Option<TeamMember>> {
        let index = self.kind.index();
        let profile =
            live.data
                .dispatch_profile(&self.turn_id, &self.member, &self.run_id, index)?;
        if let Some(i) = index {
            let paused = live.data.effective_pause(&self.run_id);
            let turn = live.data.turn_mut(&self.turn_id)?;
            let state = if paused { "paused" } else { "running" };
            if turn.jobs[i].status != state {
                turn.jobs[i].status = state.into();
                if paused
                    && turn
                        .jobs
                        .iter()
                        .all(|j| !matches!(j.status.as_str(), "running" | "pausing"))
                {
                    turn.status = "paused".into();
                }
                live.data.revision = increment(live.data.revision)?;
                live.notify();
                live.wake_successors(&self.turn_id);
            }
            if paused {
                return Ok(None);
            }
        }
        Ok(Some(profile))
    }

    fn prompt(&self, turn: &mut TeamTurn, threshold: Option<usize>) -> (String, Option<String>) {
        let mut source = None;
        let prompt = match self.kind {
            WorkKind::Member(idx) => {
                let size: usize = turn
                    .materials
                    .iter()
                    .chain(&turn.history)
                    .map(String::len)
                    .sum();
                if threshold.is_some_and(|limit| size > limit) {
                    source = Some(format!(
                        "群资料\n{}\n历史摘要\n{}",
                        turn.materials.join("\n"),
                        turn.history.join("\n")
                    ));
                    turn.materials = vec!["完整资料和历史摘要已转存至 /conversation/team.txt。请用 context-reader 只读检索，必要时按行读取原文。".into()];
                    turn.history.retain(|line| {
                        serde_json::from_str::<serde_json::Value>(line).is_ok_and(|v| {
                            v["pinned"] == true
                                || v["quoted"] == true
                                || v.get("room").is_some()
                                || v.get("currentFiles").is_some()
                                || v["type"] == "重要决策"
                                || v["type"] == "用户决定"
                                || v["taskId"]
                                    .as_str()
                                    .is_some_and(|key| turn.task_id.as_deref() == Some(key))
                        })
                    });
                }
                prompts::member(turn, &turn.jobs[idx])
            }
            WorkKind::Summary => prompts::synthesis(turn),
            WorkKind::Plan => {
                let mut prompt = prompts::plan(turn);
                if let Some(reason) = &self.correction {
                    prompt.push_str(&format!(
                        "\n上次分工未执行。请根据校验错误修正提案。{reason}"
                    ));
                }
                prompt
            }
        };
        (prompt, source)
    }

    pub(super) async fn prepare<'a>(
        &self,
        service: &'a TeamService,
        token: &CancellationToken,
    ) -> AppResult<(SemaphorePermit<'a>, TeamRunInput, &'static str)> {
        let index = self.kind.index();
        let lock = service.live().await?;
        let mut changes = lock.lock().await.dispatch_changed.subscribe();
        loop {
            changes.borrow_and_update();
            let slot = tokio::select! {
                biased;
                _ = token.cancelled() => return Err(invalid("已取消")),
                slot = service.0.slots.acquire() => slot.map_err(|_|invalid("任务队列已关闭"))?,
            };
            let snapshot = {
                let mut live = lock.lock().await;
                if self.check(&mut live)?.is_none() {
                    None
                } else {
                    let t = live.data.turn(&self.turn_id)?;
                    if index.is_some() {
                        live.data.forwarded_file(t)?;
                    }
                    let prior = index
                        .map(|i| live.data.prior_attempts(t, &t.jobs[i], &self.run_id))
                        .unwrap_or_default();
                    let review_runs = index
                        .and_then(|i| t.page_exchange(&t.jobs[i]))
                        .filter(|e| e.kind == "recheckPage")
                        .map(|e| t.recheck_runs(e))
                        .transpose()?;
                    Some((
                        TeamTurn {
                            room_id: t.room_id.clone(),
                            generation: t.generation,
                            project_id: t.project_id.clone(),
                            mode: t.mode.clone(),
                            file_ids: t.file_ids.clone(),
                            forward_file_id: t.forward_file_id.clone(),
                            ..Default::default()
                        },
                        prior,
                        review_runs,
                        index
                            .map(|i| live.data.candidate_runs(t, &t.jobs[i], &self.run_id))
                            .unwrap_or_default(),
                    ))
                }
            };
            let Some((info, previous_runs, review_runs, mut candidate_runs)) = snapshot else {
                drop(slot);
                changes
                    .changed()
                    .await
                    .map_err(|_| invalid("任务队列已关闭"))?;
                continue;
            };
            // Check the original journal for unknown writes, but do not import
            // its failed browser receipt as the result of this fresh check.
            if let Some(runs) = review_runs {
                service.0.chat.verify_team_retry(&runs).await?;
            }
            let retry = service.0.chat.verify_team_retry(&previous_runs).await;
            if let Err(error) = &retry
                && (error.code != "ai.agent_operation_uncertain" || candidate_runs.is_empty())
            {
                return Err(error.clone());
            }
            let speaking = info.mode == "reply" && index.is_some();
            let files = if index.is_some() {
                service.run_files(&info).await?
            } else {
                vec![]
            };
            if let Some(id) = &info.forward_file_id {
                let room = lock
                    .lock()
                    .await
                    .data
                    .file_room(&info.room_id, info.generation)?
                    .clone();
                service.read_files(&room, std::slice::from_ref(id)).await?;
            }
            let discussion = info.mode == "discuss";
            let phase = match self.kind {
                WorkKind::Plan => "routing",
                WorkKind::Summary => "summary",
                WorkKind::Member(_) if speaking || discussion => "reply",
                WorkKind::Member(_) => "work",
            };
            let mut project_id = if index.is_some() && !speaking {
                info.project_id
            } else {
                None
            };
            let planning = speaking || index.is_none();
            let remote = if let Some(id) = &project_id {
                service
                    .0
                    .chat
                    .groups()
                    .await?
                    .iter()
                    .any(|group| &group.id == id && group.remote_project_directory.is_some())
            } else {
                false
            };
            let threshold = if phase == "work" {
                Some(
                    service
                        .0
                        .chat
                        .agent_settings()
                        .await?
                        .host_parameters()?
                        .evidence_threshold_bytes as usize,
                )
            } else {
                None
            };
            let (profile, mut turn) = {
                let mut live = lock.lock().await;
                let Some(profile) = self.check(&mut live)? else {
                    drop(live);
                    drop(slot);
                    changes
                        .changed()
                        .await
                        .map_err(|_| invalid("任务队列已关闭"))?;
                    continue;
                };
                live.data.refresh_context(&self.turn_id)?;
                let t = live.data.turn_mut(&self.turn_id)?;
                for key in t.context_refs.iter().filter(|k| k.starts_with("note:")) {
                    if !t.consumed_notes.contains(key) {
                        t.consumed_notes.push(key.clone());
                    }
                }
                let snapshot = t.clone();
                t.history.clear();
                (profile, snapshot)
            };
            let (mut prompt, source) = self.prompt(&mut turn, threshold);
            let support = index.is_some_and(|i| turn.is_support(&turn.jobs[i]));
            let review = index
                .map(|i| turn.page_review(&turn.jobs[i]))
                .transpose()?
                .flatten();
            if review.is_some() {
                require(
                    !remote && !profile.read_only && !support && project_id.is_some(),
                    "网页检查需要仍有执行授权的本地团队成员和原项目",
                )?;
            }
            if remote || planning || discussion || support || profile.read_only || review.is_some()
            {
                candidate_runs.clear();
            }
            let inspect_only = retry.is_err();
            if candidate_runs.is_empty() {
                retry?;
            } else {
                prompt.push_str("\n同任务同成员的候选交接清单在 /work/team-handoff.json。先读取，核对文件摘要和当前项目，仅使用符合最新要求的候选。相同内容不用重写，遇到冲突先核对，禁止直接覆盖。没有可交接的候选时清单为空。");
            }
            if inspect_only {
                prompt.push_str("\n前次操作没有终态回执。本轮仅允许只读核对，禁止重放、验证、写入或宣称完成。completed 必须为 false。在 blocker 写出核对结果、待确认的操作和安全的后续步骤。");
            }
            let read_only = inspect_only
                || profile.read_only
                || planning
                || discussion
                || support
                || review.is_some();
            if remote && read_only {
                project_id = None;
                prompt.push_str("\n本轮为远程项目只读讨论。仅参考已授权的群资料，无法读取远程目录，不要声称已检查远程文件。");
            }
            return Ok((
                slot,
                TeamRunInput {
                    page_review: review,
                    previous_runs,
                    candidate_runs,
                    inspect_only,
                    read_proof: index.map(|_| {
                        crate::modules::ai::call_log::team_digest(&turn.source_id, &turn.text)
                    }),
                    files,
                    source,
                    run_id: self.run_id.clone(),
                    model_id: profile.model_id,
                    skill_ids: profile.skill_ids,
                    mcp_plugin_ids: profile.mcp_plugin_ids,
                    project_id,
                    prompt,
                    read_only,
                    planner: planning,
                },
                phase,
            ));
        }
    }
    pub fn into_parts(self) -> (String, String, String) {
        (self.turn_id, self.member, self.run_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        infrastructure::{
            protection::TestDataProtector, web_search_repository::WebSearchRepository,
        },
        modules::ai::{
            chat::agent_tests::fixture,
            team::tests::{plan_for, post, setup},
        },
    };
    use std::time::Duration;

    #[tokio::test]
    async fn team_progress_delivers_without_any_free_worker_or_fabricated_read() {
        let (dir, chat, ai, _, _) = fixture("http://127.0.0.1:1/v1").await;
        let db = Persistence::for_test(
            &dir.path().join("scheduler-test.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let web =
            Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(&db)).unwrap());
        let service = TeamService::new(
            &db,
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
            chat.clone(),
            ai,
            web,
        );
        let (mut state, _) = setup();
        let id = post(&mut state, "开发取餐");
        let mut plan = plan_for(&state);
        plan["jobs"][0]["goal"] = serde_json::json!("前台点单");
        plan["jobs"][1]["goal"] = serde_json::json!("厨房出单");
        state.coordinate(&id, &plan.to_string()).unwrap();
        let t = state.turn_mut(&id).unwrap();
        t.status = "running".into();
        t.jobs[0].status = "running".into();
        t.jobs[1].status = "failed".into();
        let room_id = t.room_id.clone();
        let hold = service.0.slots.acquire_many(4).await.unwrap();
        let lock = service.live().await.unwrap();
        lock.lock().await.data = state;
        for text in [
            "现在做到哪儿了？哪块还没跑通？",
            "前台和厨房现在接上了吗？我就问下进度。",
            "进度呢",
        ] {
            let key = uuid::Uuid::new_v4().to_string();
            let started = std::time::Instant::now();
            let snapshot = tokio::time::timeout(
                Duration::from_secs(5),
                service.change(TeamAction::Send {
                    id: key.clone(),
                    room_id: room_id.clone(),
                    generation: 0,
                    text: text.into(),
                    mentions: vec![],
                    materials: vec![],
                    file_ids: vec![],
                    quote_id: None,
                    quote_file_id: None,
                }),
            )
            .await
            .unwrap()
            .unwrap();
            println!(
                "progress_reply_us={} slots_free={}",
                started.elapsed().as_micros(),
                service.0.slots.available_permits()
            );
            assert_eq!(service.0.slots.available_permits(), 0);
            let receipt = snapshot.turn(&key).unwrap();
            assert!(receipt.summary.contains("进行中") && receipt.summary.contains("未通过"));
            assert!(receipt.request_ids.is_empty() && receipt.usage.is_empty());
            assert!(
                snapshot
                    .messages
                    .iter()
                    .find(|m| m.id == key)
                    .unwrap()
                    .receipts
                    .is_empty()
            );
            assert!(!lock.lock().await.running.contains_key(&key));
        }
        drop(hold);
        service.shutdown();
        service.join().await;
    }

    #[tokio::test]
    async fn team_slot_wait_uses_current_memory_and_observes_pause_before_host_request() {
        let (dir, chat, ai, _, _) = fixture("http://127.0.0.1:1/v1").await;
        let db = Persistence::for_test(
            &dir.path().join("scheduler-test.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let web =
            Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(&db)).unwrap());
        let service = TeamService::new(
            &db,
            Arc::new(Semaphore::new(4)),
            TaskRegistry::default(),
            chat.clone(),
            ai,
            web,
        );
        let (mut state, _) = setup();
        let mut note = TeamNoteEdit {
            id: uuid::Uuid::new_v4().to_string(),
            room_id: state.rooms[0].id.clone(),
            generation: 0,
            version: 0,
            tag: "技术约定".into(),
            text: "待撤销的群约定".into(),
            source_id: None,
            pinned: true,
            delete: false,
        };
        state.revise_note(note.clone()).unwrap();
        let id = post(&mut state, "设计首页");
        state
            .coordinate(&id, &plan_for(&state).to_string())
            .unwrap();
        state.refresh_context(&id).unwrap();
        assert!(
            state
                .turn(&id)
                .unwrap()
                .history
                .join("")
                .contains(&note.text)
        );
        let ticket =
            Ticket::reserve(state.turn_mut(&id).unwrap(), WorkKind::Member(0), None).unwrap();
        let hold = service.0.slots.acquire_many(4).await.unwrap();
        let token = CancellationToken::new();
        let lock = service.live().await.unwrap();
        lock.lock().await.data = state;
        let pending = ticket.prepare(&service, &token);
        tokio::pin!(pending);
        assert!(futures::poll!(&mut pending).is_pending());
        {
            let mut live = lock.lock().await;
            live.data
                .change(TeamAction::Pause {
                    turn_id: id.clone(),
                    paused: true,
                })
                .unwrap();
            note.version = 1;
            note.text = "新版本群约定".into();
            live.data.revise_note(note.clone()).unwrap();
        }
        drop(hold);
        assert!(futures::poll!(&mut pending).is_pending());
        assert_eq!(service.0.slots.available_permits(), 4);
        {
            let mut live = lock.lock().await;
            assert_eq!(live.data.turn(&id).unwrap().jobs[0].status, "paused");
            live.data
                .change(TeamAction::Pause {
                    turn_id: id.clone(),
                    paused: false,
                })
                .unwrap();
            live.dispatch_changed.send_replace(());
        }
        let (slot, input, phase) = tokio::time::timeout(Duration::from_secs(5), pending)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(phase, "work");
        assert!(!input.prompt.contains("待撤销的群约定"));
        assert!(input.prompt.contains("新版本群约定"));
        drop(slot);
        {
            let mut live = lock.lock().await;
            note.version = 2;
            note.delete = true;
            live.data.revise_note(note).unwrap();
            live.data.refresh_context(&id).unwrap();
            let turn = live.data.turn_mut(&id).unwrap();
            turn.materials.push("原始材料目录".into());
            let (short, source) = ticket.prompt(turn, Some(1));
            assert!(short.contains("/conversation/team.txt"));
            let text = source.unwrap();
            assert!(text.contains("原始材料目录"));
            assert!(!text.contains("待撤销的群约定"));
            assert!(!text.contains("新版本群约定"));
            let late = Arc::new(Notify::new());
            let current = Arc::new(Notify::new());
            live.running
                .insert(id.clone(), (token.clone(), current.clone()));
            live.leases.insert(
                "new".into(),
                ExecutionLease {
                    owner: id.clone(),
                    cancel: token.clone(),
                },
            );
            assert!(!live.release(&id, &late));
            assert!(live.leases.contains_key("new"));
            assert!(live.release(&id, &current));
            assert!(live.leases.is_empty());
        }
        service.shutdown();
        service.join().await;
        chat.shutdown();
        chat.wait_for_shutdown().await;
    }

    #[test]
    fn team_revised_job_key_waits_for_previous_work_and_refuses_unknown_release() {
        let (mut s, _) = setup();
        let first = post(&mut s, "设计首页");
        let mut plan = plan_for(&s);
        s.coordinate(&first, &plan.to_string()).unwrap();
        let owner = s.turn_mut(&first).unwrap();
        owner.status = "paused".into();
        owner.paused = true;
        let keep = Ticket::reserve(owner, WorkKind::Member(1), None).unwrap();
        let revoked = Ticket::reserve(owner, WorkKind::Member(0), None).unwrap();
        let second = post(&mut s, "调整文案负责人，界面保留");
        plan["taskId"] = serde_json::json!(first);
        plan["baseVersion"] = serde_json::json!(1);
        plan["jobs"][0]["id"] = serde_json::json!("copy2");
        plan["jobs"][0]["memberId"] = serde_json::json!(s.members[0].id);
        plan["jobs"][2]["dependsOn"] = serde_json::json!(["copy2", "ui"]);
        let actions = s.coordinate(&second, &plan.to_string()).unwrap();
        assert_eq!(actions.revoke, [revoked.run_id.clone()]);
        assert!(!s.turn(&first).unwrap().paused);
        assert!(!s.is_current_plan(s.turn(&first).unwrap()));
        assert!(s.is_current_plan(s.turn(&second).unwrap()));
        assert!(s.effective_pause(&keep.run_id));
        let mut leases = HashMap::from([(
            revoked.run_id.clone(),
            ExecutionLease {
                owner: first.clone(),
                cancel: CancellationToken::new(),
            },
        )]);
        assert!(
            s.reconcile_prior_runs(&second, &leases)
                .unwrap()
                .contains("copy2")
        );
        s.stop_unreleased(&first, &[0]).unwrap();
        leases.clear();
        assert!(s.reconcile_prior_runs(&second, &leases).unwrap().is_empty());
        assert_eq!(s.turn(&second).unwrap().jobs[0].status, "interrupted");
        s.change(TeamAction::Pause {
            turn_id: second.clone(),
            paused: false,
        })
        .unwrap();
        assert!(!s.effective_pause(&keep.run_id));
        s.turn_mut(&first).unwrap().jobs[1].status = "done".into();
        s.inherit_jobs(&second).unwrap();
        let t = s.turn_mut(&second).unwrap();
        assert_eq!(t.jobs[1].status, "done");
        assert!(ready_jobs(t).is_empty());
        assert_eq!(t.jobs[2].status, "blocked");
    }
}

#[cfg(test)]
mod recovery;
