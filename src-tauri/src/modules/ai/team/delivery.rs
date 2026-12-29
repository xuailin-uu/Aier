use super::*;
use crate::modules::ai::chat::AiChatMessageStatus;

impl TeamState {
    pub(super) fn record_plan(&mut self, id: &str) -> AppResult<()> {
        let turn = self.turn(id)?;
        let mut participants = vec![];
        for job in &turn.jobs {
            if !participants.contains(&job.member_id) {
                participants.push(job.member_id.clone());
            }
        }
        let task_id = turn.task_id.clone();
        let source = turn.source_id.clone();
        let request = turn.request_ids.last().cloned();
        let clarification = if turn.status == "clarify" {
            Some((turn.clone(), routing::planner_id(turn)?))
        } else {
            None
        };
        let m = self
            .messages
            .iter_mut()
            .find(|m| m.id == source)
            .ok_or_else(|| invalid("原消息已失效"))?;
        if m.mentions.is_empty() {
            for member in participants {
                if !m.target_ids.contains(&member) {
                    m.target_ids.push(member);
                }
            }
        }
        if let Some(task) = task_id {
            if !m.task_ids.contains(&task) {
                m.task_ids.push(task);
            }
        }
        if let Some((t, speaker)) = clarification {
            let member = t
                .roster
                .iter()
                .find(|m| m.id == speaker)
                .ok_or_else(|| invalid("发言人不在群内"))?;
            self.append_reply(
                &t,
                member,
                &t.summary,
                request.as_deref().unwrap_or("question"),
                &[],
            )?;
        }
        Ok(())
    }

    pub(super) fn receive(&mut self, turn_id: &str, index: usize) -> AppResult<()> {
        let turn = self.turn(turn_id)?.clone();
        if turn.legacy || !active(&turn.status) || turn.status == "cancelling" {
            return Ok(());
        }
        let job = turn
            .jobs
            .get(index)
            .ok_or_else(|| invalid("执行步骤不存在"))?;
        let Some(run_id) = job.run_ids.last() else {
            return Ok(());
        };
        let Some(response) = job.attempts.last().filter(|m| m.conversation_id == *run_id) else {
            return Ok(());
        };
        let internal = turn.exchanges.iter().any(|e| e.run_id == *run_id);
        if response.status != AiChatMessageStatus::Completed
            || response.agent_failure_code.is_some()
            || !internal
                && (job.reply.trim().is_empty()
                    || !matches!(job.status.as_str(), "done" | "failed"))
        {
            return Ok(());
        }
        let member = turn
            .roster
            .iter()
            .find(|m| m.id == job.member_id)
            .ok_or_else(|| invalid("原成员已不可用"))?;
        self.record_read_from_completed_call(&turn, &member.id, run_id);
        let terminal_step = !turn.jobs.iter().any(|j| j.depends_on.contains(&job.id));
        if !job.reply.trim().is_empty()
            && (turn.task_id.is_none() || terminal_step || job.status != "done")
        {
            let forwarded = self.forwarded_file(&turn)?.map(|file| file.id.clone());
            self.append_reply(
                &turn,
                member,
                job.reply.trim(),
                run_id,
                forwarded.as_slice(),
            )?;
        }
        Ok(())
    }

    pub(super) fn insert_read(
        &mut self,
        source_id: &str,
        member_id: &str,
        request_id: String,
        at: String,
    ) -> bool {
        let Some(source) = self
            .messages
            .iter_mut()
            .find(|m| m.id == source_id && !m.legacy && m.author.is_none())
        else {
            return false;
        };
        if !source.target_ids.iter().any(|id| id == member_id)
            || source.receipts.iter().any(|r| r.member_id == member_id)
        {
            return false;
        }
        source.receipts.push(TeamReceipt {
            member_id: member_id.to_owned(),
            at,
            request_id,
        });
        true
    }

    fn record_read_from_completed_call(&mut self, turn: &TeamTurn, member_id: &str, run_id: &str) {
        let expected = super::super::call_log::team_digest(&turn.source_id, &turn.text);
        if let Some(request) = turn.usage.iter().find(|u| {
            u.run_id == run_id
                && u.member_id == member_id
                && u.status == "completed"
                && u.parent_call_id.is_none()
                && matches!(u.phase.as_str(), "reply" | "work")
                && u.source_proof.as_ref() == Some(&expected)
        }) {
            self.insert_read(
                &turn.source_id,
                member_id,
                request.request_id.clone(),
                request.created_at.clone(),
            );
        }
    }

    pub(super) fn apply_usage(
        &mut self,
        id: &str,
        run: &str,
        entries: Vec<TeamRequestUsage>,
    ) -> AppResult<()> {
        let turn = self.turn(id)?;
        let rows: Vec<_> = entries
            .into_iter()
            .filter(|r| r.run_id == run)
            .map(|r| self.priced_usage(turn, r))
            .collect();
        let turn = self.turn_mut(id)?;
        for row in rows {
            if !turn.usage.iter().any(|r| r.request_id == row.request_id) {
                turn.usage.push(row);
            }
        }
        turn.pending_usage.retain(|u| u.run_id != run);
        Ok(())
    }

    pub(super) fn recover_read(&mut self, id: &str, query: &TeamUsageLookup) -> AppResult<()> {
        let t = self.turn(id)?;
        if t.legacy
            || !self.rooms.iter().any(|r| {
                r.id == t.room_id && r.generation == t.generation && r.project_id == t.project_id
            })
        {
            return Ok(());
        }
        let Some(job) = t
            .jobs
            .iter()
            .find(|j| j.member_id == query.member_id && j.run_ids.contains(&query.run_id))
        else {
            return Ok(());
        };
        let Some(reply) = job.attempts.iter().find(|m| {
            m.conversation_id == query.run_id
                && m.status == AiChatMessageStatus::Completed
                && m.agent_failure_code.is_none()
        }) else {
            return Ok(());
        };
        let mut attempt = job.clone();
        attempt.attempts = vec![reply.clone()];
        routing::finish(&mut attempt);
        if !attempt.reply.trim().is_empty() || t.exchanges.iter().any(|e| e.run_id == query.run_id)
        {
            self.record_read_from_completed_call(&t.clone(), &query.member_id, &query.run_id);
        }
        Ok(())
    }

    pub(super) fn terminal_updates(&mut self, previous: &TeamState) {
        let was_active: HashSet<_> = previous
            .turns
            .iter()
            .filter(|t| active(&t.status))
            .map(|t| t.id.as_str())
            .collect();
        let changes: Vec<_> = self
            .turns
            .iter()
            .filter(|t| {
                !t.legacy
                    && t.task_id.is_some()
                    && !active(&t.status)
                    && was_active.contains(t.id.as_str())
            })
            .cloned()
            .collect();
        for t in changes {
            if !self
                .turns
                .iter()
                .any(|newer| newer.task_id == t.task_id && newer.plan_revision > t.plan_revision)
            {
                self.remember_result(&t);
            }
        }
    }
}
