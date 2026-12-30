use super::*;
use crate::modules::ai::{chat::AiChatRole, memory};

fn current_run(job: &TeamJob) -> Option<&str> {
    let id = job.run_ids.last()?;
    let message = job.attempts.last()?;
    (!id.is_empty()
        && message.conversation_id == *id
        && message.role == AiChatRole::Assistant
        && message.status == AiChatMessageStatus::Completed
        && message.agent_failure_code.is_none())
    .then_some(id.as_str())
}

const HOST_DELIVERY: &str = "host:delivery";

#[derive(Default)]
pub(in crate::modules::ai::team) struct ProjectFiles {
    pub(in crate::modules::ai::team) accepted: std::collections::BTreeMap<String, (String, String)>,
    pub(in crate::modules::ai::team) pending: Vec<String>,
    pub(in crate::modules::ai::team) uncertain: Vec<String>,
    pub(in crate::modules::ai::team) predecessors: HashMap<String, Vec<(String, String)>>,
}

pub(in crate::modules::ai::team) fn project_files(
    turn: &TeamTurn,
    jobs: &[&TeamJob],
) -> ProjectFiles {
    let mut paths = std::collections::BTreeMap::<String, Vec<_>>::new();
    for job in jobs {
        let Some(run) = current_run(job) else {
            continue;
        };
        if !matches!(job.status.as_str(), "done" | "failed")
            || !turn
                .roster
                .iter()
                .any(|member| member.id == job.member_id && !member.read_only)
        {
            continue;
        }
        let Some(receipts) = routing::project_readbacks(job) else {
            continue;
        };
        for (path, version) in receipts {
            paths
                .entry(path)
                .or_default()
                .push((version, run, job.status == "done"));
        }
    }
    let mut files = ProjectFiles::default();
    for (path, mut changes) in paths {
        changes.sort_unstable_by_key(|(version, ..)| version.start);
        let Some((last, run, done)) = changes.pop() else {
            continue;
        };
        if !changes.iter().all(|(other, ..)| {
            matches!((other.end, last.start), (Some(end), Some(start)) if end < start)
        }) {
            files.uncertain.push(path);
        } else if let Some(digest) = last.digest {
            if done {
                let mut end = last.start;
                for (prior, owner, verified) in changes.into_iter().rev() {
                    let (true, Some(hash), Some(finished), Some(start)) =
                        (verified, prior.digest, prior.end, end)
                    else {
                        break;
                    };
                    if finished >= start {
                        break;
                    }
                    files.predecessors.entry(path.clone()).or_default().push((owner.to_owned(), hash));
                    end = prior.start;
                }
                files.accepted.insert(path, (run.to_owned(), digest));
            } else {
                files.pending.push(path);
            }
        }
    }
    files
}

fn last_executor<'a>(
    turn: &'a TeamTurn,
    jobs: &[&'a TeamJob],
) -> Option<(&'a TeamMember, &'a str)> {
    jobs.iter()
        .filter_map(|job| {
            let run = current_run(job)?;
            let message = job.attempts.last()?;
            let at = chrono::DateTime::parse_from_rfc3339(&message.updated_at)
                .ok()
                .and_then(|at| u64::try_from(at.timestamp_millis()).ok())
                .or_else(|| {
                    message
                        .tool_calls
                        .iter()
                        .filter_map(|call| {
                            call.started_at_ms?
                                .checked_add(call.duration_ms.unwrap_or(0))
                        })
                        .max()
                });
            let member = turn.roster.iter().find(|m| m.id == job.member_id)?;
            Some((at, member, run))
        })
        .max_by_key(|(at, ..)| *at)
        .map(|(_, member, run)| (member, run))
}

fn summary(
    turn: &TeamTurn,
    room: &TeamRoom,
    jobs: &[&TeamJob],
    files: &ProjectFiles,
    executor: &TeamMember,
) -> String {
    let ProjectFiles {
        accepted,
        pending,
        uncertain,
        ..
    } = files;
    let done = jobs.iter().filter(|job| job.status == "done").count();
    let outcome = match turn.status.as_str() {
        "done" => "本轮已完成",
        "failed" => "本轮未通过验收",
        _ => "本轮部分交付",
    };
    let mut lines = vec![format!("{outcome}，已验收 {done}/{} 步。", jobs.len())];
    let who = if room.show_names {
        &executor.name
    } else {
        &executor.position
    };
    lines.push(format!(
        "工具箱自动汇总。最后执行人：{who}。文件以写回时的读回记录为准。"
    ));
    if !accepted.is_empty() {
        lines.push(format!(
            "已写回项目并已验收：{}。",
            accepted
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if !pending.is_empty() {
        lines.push(format!("已写回项目，待核验：{}。", pending.join("、")));
    }
    if !uncertain.is_empty() {
        lines.push(format!(
            "待复核，最终版本尚未核实：{}。",
            uncertain.join("、")
        ));
    }
    for job in jobs.iter().filter(|job| job.status != "done") {
        let Some(member) = turn.roster.iter().find(|m| m.id == job.member_id) else {
            continue;
        };
        let who = if room.show_names {
            &member.name
        } else {
            &member.position
        };
        let goal = if memory::sensitive(&job.goal) {
            "当前步骤"
        } else {
            job.goal.trim_end_matches(['。', '，'])
        };
        match job.status.as_str() {
            "failed" | "interrupted" => {
                let issue = routing::public_issue(job);
                let reason = if !job.reply.trim().is_empty() {
                    String::new()
                } else if issue.is_empty() || memory::sensitive(issue) {
                    "缺少可核对的验收结果。".into()
                } else {
                    format!("{}。", issue.trim_end_matches('。'))
                };
                lines.push(format!(
                    "「{goal}」未通过。{reason}下一步由{who}核对并补齐验收依据。"
                ));
            }
            "blocked" if turn.page_exchange(job).is_some() && !job.report.is_empty() => {
                lines.push(format!("「{goal}」未通过。{}", job.report));
            }
            "blocked" if job.report == RECHECK_DEPENDENCY || !job.run_ids.is_empty() => {
                lines.push(format!("待复核：{who}负责「{goal}」。"));
            }
            "blocked" => lines.push(format!("未开始：{who}负责「{goal}」。")),
            "cancelled" => lines.push(format!("已取消：{goal}。")),
            _ => {}
        }
    }
    lines.join("\n")
}

impl TeamState {
    pub(in crate::modules::ai::team) fn delivery_jobs<'a>(
        &self,
        turn: &'a TeamTurn,
    ) -> Option<(&TeamRoom, Vec<&'a TeamJob>)> {
        if turn.project_id.is_none()
            || !matches!(turn.mode.as_str(), "dispatch" | "selected")
            || !matches!(turn.status.as_str(), "partial" | "failed" | "done")
        {
            return None;
        }
        let room = self.rooms.iter().find(|r| {
            r.id == turn.room_id
                && r.generation == turn.generation
                && r.project_id == turn.project_id
        })?;
        if !self.messages.iter().any(|m| {
            m.id == turn.source_id
                && m.author.is_none()
                && !m.legacy
                && m.room_id == room.id
                && m.generation == room.generation
        }) {
            return None;
        }
        let jobs: Vec<_> = turn
            .jobs
            .iter()
            .filter(|job| {
                !turn.is_support(job)
                    && !turn.excluded_ids.contains(&job.member_id)
                    && room.member_ids.contains(&job.member_id)
                    && turn.roster.iter().any(|member| member.id == job.member_id)
            })
            .collect();
        Some((room, jobs))
    }

    pub(in crate::modules::ai::team) fn publish_result(
        &mut self,
        turn: &TeamTurn,
    ) -> AppResult<()> {
        let Some((room, jobs)) = self.delivery_jobs(turn) else {
            return Ok(());
        };
        let public = self.messages.iter().rev().any(|m| {
            !m.legacy
                && m.turn_id == turn.id
                && m.room_id == room.id
                && m.generation == room.generation
                && m.author.as_ref().is_some_and(|author| {
                    jobs.iter().any(|job| {
                        job.member_id == author.id
                            && current_run(job).is_some_and(|run| m.run_id.as_deref() == Some(run))
                    }) || turn.synthesize
                        && turn.leader_id == author.id
                        && m.run_id.is_some()
                        && m.run_id.as_ref() == turn.request_ids.last()
                })
        });
        let prior = self.messages.iter().rposition(|m| m.is_delivery_for(turn));
        if turn.status == "done" && public && prior.is_none() {
            return Ok(());
        }
        let mut project = project_files(turn, &jobs);
        if project.accepted.is_empty() && project.pending.is_empty() && project.uncertain.is_empty()
        {
            return Ok(());
        }
        let Some((executor, run)) = last_executor(turn, &jobs) else {
            return Ok(());
        };
        let mut files = Vec::new();
        for file in &self.files {
            let Some(reference) = &file.artifact else {
                continue;
            };
            if !file.belongs_to(room)
                || file.source != TeamFileSource::Artifact
                || self.artifact_removed(room, reference)
                || !jobs.iter().any(|job| job.owns_delivery(turn, reference))
            {
                continue;
            }
            if reference.path.starts_with("/project/") {
                let Some((owner, hash)) = project.accepted.get(&reference.path) else {
                    continue;
                };
                if owner != &reference.conversation_id {
                    continue;
                }
                if !hash.eq_ignore_ascii_case(&file.sha256) {
                    project.accepted.remove(&reference.path);
                    project.uncertain.push(reference.path.clone());
                    continue;
                }
            }
            files.push(file.id.clone());
        }
        let body = summary(turn, room, &jobs, &project, executor);
        if let Some(index) = prior {
            let message = &mut self.messages[index];
            message.body = body.clone();
            message.run_id = Some(run.to_owned());
            message.file_ids = files;
        } else {
            let seq = increment(self.watermark(&turn.room_id, turn.generation))?;
            self.messages.push(TeamMessage {
                id: uuid::Uuid::new_v4().to_string(),
                room_id: turn.room_id.clone(),
                generation: turn.generation,
                seq,
                turn_id: turn.id.clone(),
                run_id: Some(run.to_owned()),
                created_at: chrono::Utc::now().to_rfc3339(),
                author: Some(TeamIdentity {
                    id: HOST_DELIVERY.into(),
                    name: "交付汇总".into(),
                    position: "工具箱".into(),
                    avatar: String::new(),
                }),
                file_ids: files,
                task_ids: turn.task_id.iter().cloned().collect(),
                body: body.clone(),
                unread: !public,
                ..Default::default()
            });
        }
        self.turn_mut(&turn.id)?.summary = body;
        Ok(())
    }
}

impl TeamMessage {
    pub(in crate::modules::ai::team) fn is_delivery_for(&self, turn: &TeamTurn) -> bool {
        !self.legacy
            && self.turn_id == turn.id
            && self.room_id == turn.room_id
            && self.generation == turn.generation
            && self.author.as_ref().is_some_and(|a| a.id == HOST_DELIVERY)
    }
}
