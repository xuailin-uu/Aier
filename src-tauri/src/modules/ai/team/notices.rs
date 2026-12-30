use super::*;
use crate::tasks::{TaskCompletion, TaskCompletionTarget};

fn mentions_user(body: &str) -> bool {
    let boundary = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '@');
    body.match_indices('@').any(|(index, _)| {
        body[..index].chars().next_back().is_none_or(boundary)
            && ["@我", "@用户"].iter().any(|tag| {
                body[index..]
                    .strip_prefix(tag)
                    .is_some_and(|rest| rest.chars().next().is_none_or(boundary))
            })
    })
}

fn public_message(turn: &TeamTurn, message: &TeamMessage) -> bool {
    !message.legacy
        && message.room_id == turn.room_id
        && message.generation == turn.generation
        && turn
            .task_id
            .as_ref()
            .is_none_or(|id| message.task_ids.contains(id))
        && match &message.author {
            Some(author) => {
                message.turn_id == turn.id
                    && (turn.roster.iter().any(|m| m.id == author.id)
                        || message.is_delivery_for(turn))
                    && (!message.body.trim().is_empty() || !message.file_ids.is_empty())
            }
            None => message.id == turn.source_id,
        }
}

impl TeamState {
    fn notice(
        &self,
        turn: &TeamTurn,
        key: String,
        message: &TeamMessage,
        important: bool,
    ) -> Option<TaskCompletion> {
        let room = self.rooms.iter().find(|r| {
            r.id == turn.room_id
                && r.generation == turn.generation
                && r.project_id == turn.project_id
        })?;
        if turn.legacy
            || !(room.notice == "全部消息" || important && room.notice == "仅重要消息")
            || !public_message(turn, message)
        {
            return None;
        }
        Some(TaskCompletion {
            task_id: key,
            target: TaskCompletionTarget::Team {
                room_id: room.id.clone(),
                generation: room.generation,
                message_id: message.id.clone(),
                task_id: turn.task_id.clone(),
            },
        })
    }

    fn source_notice(&self, turn: &TeamTurn, key: String) -> Option<TaskCompletion> {
        let message = self
            .messages
            .iter()
            .find(|m| m.author.is_none() && m.id == turn.source_id)?;
        self.notice(turn, key, message, true)
    }

    pub(super) fn decision_notice(&self, id: &str, key: &str) -> Option<TaskCompletion> {
        let turn = self.turn(id).ok()?;
        self.source_notice(turn, format!("team-question:{id}:{key}"))
    }

    fn terminal_already_reported(&self, turn: &TeamTurn) -> bool {
        if self
            .messages
            .iter()
            .any(|m| m.is_delivery_for(turn) && m.body == turn.summary)
        {
            return true;
        }
        let complete = turn.status == "done";
        let mut attempts = HashSet::new();
        for job in &turn.jobs {
            if (complete && job.status == "done")
                || (!complete && matches!(job.status.as_str(), "failed" | "interrupted"))
            {
                if let Some(run) = job.run_ids.last() {
                    attempts.insert((run, &job.member_id));
                } else if !complete {
                    return false;
                }
            }
        }
        if attempts.is_empty() {
            return false;
        }
        for message in self.messages.iter().rev() {
            let (Some(run), Some(author)) = (&message.run_id, &message.author) else {
                continue;
            };
            if !attempts.contains(&(run, &author.id)) {
                continue;
            }
            let Ok(owner) = self.turn(&message.turn_id) else {
                continue;
            };
            if owner.room_id != turn.room_id
                || owner.generation != turn.generation
                || owner.project_id != turn.project_id
                || owner.task_id != turn.task_id
                || owner.legacy
                || !public_message(owner, message)
            {
                continue;
            }
            attempts.remove(&(run, &author.id));
            if complete || attempts.is_empty() {
                return true;
            }
        }
        false
    }

    pub(super) fn new_notices(&self, previous: &TeamState) -> Vec<TaskCompletion> {
        let mut result = vec![];
        let mut existing: HashSet<_> = previous.messages.iter().map(|m| m.id.as_str()).collect();
        let mut delivered = HashSet::new();
        for message in self
            .messages
            .iter()
            .filter(|m| m.author.is_some() && m.unread)
        {
            if !existing.insert(message.id.as_str()) {
                continue;
            }
            let Ok(turn) = self.turn(&message.turn_id) else {
                continue;
            };
            let important =
                turn.task_id.is_some() || turn.status == "clarify" || mentions_user(&message.body);
            if let Some(item) = self.notice(
                turn,
                format!("team-message:{}", message.id),
                message,
                important,
            ) {
                result.push(item);
                delivered.insert(turn.id.as_str());
            }
        }
        let pending: HashSet<_> = previous
            .turns
            .iter()
            .filter(|t| active(&t.status))
            .map(|t| t.id.as_str())
            .collect();
        for t in self.turns.iter().filter(|t| {
            pending.contains(t.id.as_str())
                && !delivered.contains(t.id.as_str())
                && (matches!(t.status.as_str(), "partial" | "failed" | "interrupted")
                    || t.status == "done" && t.task_id.is_some())
        }) {
            if !self.is_current_plan(t) || self.terminal_already_reported(t) {
                continue;
            }
            let attempt = t.jobs.iter().map(|j| j.run_ids.len()).sum::<usize>();
            let outcome = if t.status == "done" { "done" } else { "block" };
            let key = format!(
                "team-{outcome}:{}:{}:{}:{attempt}",
                t.id,
                t.plan_revision,
                t.request_ids.len()
            );
            if let Some(item) = self.source_notice(t, key) {
                result.push(item);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests;
