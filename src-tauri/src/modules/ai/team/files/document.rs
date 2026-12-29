use super::super::{TeamJob, TeamTurn, require};
use super::{TeamFile, TeamFileArtifact, TeamFileSource, TeamState};
use crate::{error::AppResult, modules::ai::chat::AiChatMessageStatus};

pub(in crate::modules::ai::team) fn document_title(report: &str) -> Option<&str> {
    let (line, body) = report.trim().split_once('\n')?;
    let title = line.strip_prefix("# ")?.trim();
    (!title.is_empty() && !body.trim().is_empty()).then_some(title)
}

fn markdown_name(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|ch| {
            if ch.is_control() || r#"<>:"/\|?*"#.contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let stem = name.trim_matches([' ', '.']);
    let path = if stem.to_ascii_lowercase().ends_with(".md") {
        stem.into()
    } else {
        format!("{stem}.md")
    };
    if stem.is_empty()
        || !crate::modules::ai::projects::browser::valid_component(&path)
        || path.encode_utf16().count() > 255
        || path.len() > 255
    {
        return "文档.md".into();
    }
    path
}

fn names_document(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["文档", "prd", "markdown", ".md"]
        .iter()
        .any(|label| text.contains(label))
}

impl TeamJob {
    pub(in crate::modules::ai::team) fn document_reference(
        &self,
        turn: &TeamTurn,
    ) -> Option<TeamFileArtifact> {
        if turn.legacy
            || turn.task_id.is_none()
            || self.status != "done"
            || turn.is_support(self)
            || turn
                .jobs
                .iter()
                .any(|next| next.depends_on.contains(&self.id))
        {
            return None;
        }
        let title = document_title(&self.report)?;
        let old_document = self.proof == "text"
            && names_document(&turn.text)
            && (names_document(&self.goal) || names_document(&self.acceptance))
            && !self
                .attempts
                .last()?
                .tool_calls
                .iter()
                .any(|call| call.change_summary.is_some());
        if self.proof != "markdown" && !old_document {
            return None;
        }
        let message = self.attempts.last()?;
        if self.run_ids.last() != Some(&message.conversation_id)
            || message.status != AiChatMessageStatus::Completed
            || message.agent_failure_code.is_some()
            || !super::super::routing::confirmed_report(self, message)
        {
            return None;
        }
        Some(TeamFileArtifact {
            conversation_id: message.conversation_id.clone(),
            message_id: message.id.clone(),
            call_id: String::new(),
            path: markdown_name(title),
        })
    }
}

impl TeamState {
    pub(in crate::modules::ai::team) fn forwarded_file(
        &self,
        turn: &TeamTurn,
    ) -> AppResult<Option<&TeamFile>> {
        let Some(id) = &turn.forward_file_id else {
            return Ok(None);
        };
        let room = self.file_room(&turn.room_id, turn.generation)?;
        let file = self.room_file(room, id)?;
        require(
            turn.mode == "reply"
                && turn.jobs.len() == 1
                && turn.project_id == room.project_id
                && file.source == TeamFileSource::Artifact
                && self.messages.iter().any(|m| {
                    m.author.is_some()
                        && m.room_id == turn.room_id
                        && m.generation == turn.generation
                        && m.file_ids.contains(id)
                        && turn.context_ids.contains(&m.id)
                }),
            "请从本群已公开的交付文件中选择原件",
        )?;
        Ok(Some(file))
    }

    pub(in crate::modules::ai::team) fn missing_document(
        &self,
        turn: &TeamTurn,
        job: &TeamJob,
    ) -> Option<TeamFileArtifact> {
        let room = self.file_room(&turn.room_id, turn.generation).ok()?;
        if room.project_id != turn.project_id || !self.is_current_plan(turn) {
            return None;
        }
        let reference = job.document_reference(turn)?;
        if self.artifact_removed(room, &reference)
            || self.known_artifact(room, &reference).is_some()
        {
            return None;
        }
        self.messages
            .iter()
            .any(|m| {
                m.turn_id == turn.id
                    && m.run_id.as_ref() == Some(&reference.conversation_id)
                    && m.author.as_ref().is_some_and(|a| a.id == job.member_id)
            })
            .then_some(reference)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_requires_content_and_keeps_title_out_of_directories() {
        assert_eq!(document_title("# 只有标题\n\n"), None);
        assert_eq!(document_title("已经写好了。"), None);
        assert_eq!(document_title("# 标题\r\n正文"), Some("标题"));
        assert_eq!(
            markdown_name("健身房管理系统｜首版 PRD v1.0"),
            "健身房管理系统｜首版 PRD v1.0.md"
        );
        assert_eq!(markdown_name("导出.md"), "导出.md");
        assert_eq!(markdown_name("../../a:b"), "_.._a_b.md");
        assert_eq!(markdown_name(&"文".repeat(300)), "文档.md");
    }
}
