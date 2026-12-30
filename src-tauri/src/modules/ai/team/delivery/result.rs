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

enum Outcome {
    Accepted,
    Pending,
    Removed,
}

struct Change {
    start: Option<u64>,
    end: Option<u64>,
    outcome: Outcome,
}

#[derive(Default)]
struct ProjectFiles {
    accepted: Vec<String>,
    pending: Vec<String>,
    uncertain: Vec<String>,
}

fn project_files(turn: &TeamTurn, jobs: &[&TeamJob]) -> ProjectFiles {
    let mut paths = std::collections::BTreeMap::<String, Vec<Change>>::new();
    for job in jobs {
        if !matches!(job.status.as_str(), "done" | "failed")
            || current_run(job).is_none()
            || !turn
                .roster
                .iter()
                .any(|member| member.id == job.member_id && !member.read_only)
        {
            continue;
        }
        let Some(receipt) = routing::project_readback(job) else {
            continue;
        };
        let mut record = |path, outcome| {
            paths.entry(path).or_default().push(Change {
                start: receipt.start,
                end: receipt.end,
                outcome,
            });
        };
        for path in receipt.files.into_keys() {
            record(
                path,
                if job.status == "done" {
                    Outcome::Accepted
                } else {
                    Outcome::Pending
                },
            );
        }
        for path in receipt.removed {
            record(path, Outcome::Removed);
        }
    }
    let mut files = ProjectFiles::default();
    for (path, mut changes) in paths {
        changes.sort_unstable_by_key(|entry| entry.start);
        let Some(last) = changes.pop() else { continue };
        if !changes
            .iter()
            .all(|other| matches!((other.end, last.start), (Some(end), Some(start)) if end < start))
        {
            files.uncertain.push(path);
            continue;
        }
        match last.outcome {
            Outcome::Accepted => files.accepted.push(path),
            Outcome::Pending => files.pending.push(path),
            Outcome::Removed => {}
        }
    }
    files
}

fn summary(
    turn: &TeamTurn,
    room: &TeamRoom,
    jobs: &[&TeamJob],
    files: &ProjectFiles,
    published: &str,
) -> String {
    let ProjectFiles {
        accepted,
        pending,
        uncertain,
    } = files;
    let done = turn.jobs.iter().filter(|job| job.status == "done").count();
    let outcome = match turn.status.as_str() {
        "done" => "本轮已完成",
        "failed" => "本轮未通过验收",
        _ => "本轮部分交付",
    };
    let mut lines = vec![format!("{outcome}，已验收 {done}/{} 步。", turn.jobs.len())];
    if !accepted.is_empty() {
        lines.push(format!("已写回项目并已验收：{}。", accepted.join("、")));
    }
    if !pending.is_empty() {
        lines.push(format!("已写回项目，待核验：{}。", pending.join("、")));
    }
    if !uncertain.is_empty() {
        lines.push(format!(
            "多次修改，最终版本尚未核实：{}。",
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
                let reason = if issue.is_empty() || memory::sensitive(issue) {
                    "缺少可核对的验收结果"
                } else {
                    issue.trim_end_matches('。')
                };
                let detail = if published.contains(reason) {
                    String::new()
                } else {
                    format!("{reason}。")
                };
                lines.push(format!(
                    "「{goal}」未通过。{detail}下一步由{who}核对并补齐验收依据。"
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
    pub(super) fn publish_result(&mut self, turn: &TeamTurn) -> AppResult<()> {
        if turn.project_id.is_none()
            || !matches!(turn.mode.as_str(), "dispatch" | "selected")
            || !matches!(turn.status.as_str(), "partial" | "failed" | "done")
        {
            return Ok(());
        }
        let Some(room) = self.rooms.iter().find(|r| {
            r.id == turn.room_id
                && r.generation == turn.generation
                && r.project_id == turn.project_id
        }) else {
            return Ok(());
        };
        if !self.messages.iter().any(|m| {
            m.id == turn.source_id
                && m.author.is_none()
                && !m.legacy
                && m.room_id == room.id
                && m.generation == room.generation
        }) {
            return Ok(());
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
        let public = self.messages.iter().rposition(|m| {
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
        if turn.status == "done" && public.is_some() {
            return Ok(());
        }
        let project = project_files(turn, &jobs);
        if project.accepted.is_empty() && project.pending.is_empty() && project.uncertain.is_empty()
        {
            return Ok(());
        }
        let published = public.map_or("", |index| self.messages[index].body.as_str());
        let body = summary(turn, room, &jobs, &project, published);
        let files = self
            .files
            .iter()
            .filter(|file| {
                file.belongs_to(room)
                    && file.source == TeamFileSource::Artifact
                    && file.artifact.as_ref().is_some_and(|reference| {
                        !self.artifact_removed(room, reference)
                            && jobs.iter().any(|job| job.owns_delivery(turn, reference))
                    })
            })
            .map(|f| f.id.clone())
            .collect::<Vec<_>>();
        if let Some(index) = public {
            let message = &mut self.messages[index];
            let reported = project
                .accepted
                .iter()
                .chain(&project.pending)
                .chain(&project.uncertain)
                .all(|path| message.body.contains(path))
                && jobs
                    .iter()
                    .filter(|job| job.status == "blocked")
                    .all(|job| message.body.contains(job.goal.trim_end_matches('。')));
            if !reported && !message.body.ends_with(&body) {
                message.body.push_str("\n\n");
                message.body.push_str(&body);
            }
            for file in files {
                if !message.file_ids.contains(&file) {
                    message.file_ids.push(file);
                }
            }
        } else {
            let Some((job, run)) = jobs
                .iter()
                .filter_map(|job| current_run(job).map(|run| (*job, run)))
                .min_by_key(|(job, _)| job.status != "failed")
            else {
                return Ok(());
            };
            let Some(member) = turn.roster.iter().find(|m| m.id == job.member_id) else {
                return Ok(());
            };
            if let Some(existing) = self.messages.iter_mut().rev().find(|m| {
                !m.legacy
                    && m.turn_id == turn.id
                    && m.room_id == room.id
                    && m.generation == room.generation
                    && m.author.as_ref().is_some_and(|a| a.id == member.id)
                    && m.run_id.as_ref().is_some_and(|id| job.run_ids.contains(id))
                    && m.body == body
                    && m.file_ids == files
            }) {
                existing.run_id = Some(run.into());
            } else {
                self.append_reply(turn, member, &body, run, &files)?;
            }
        }
        self.turn_mut(&turn.id)?.summary = body;
        Ok(())
    }
}
