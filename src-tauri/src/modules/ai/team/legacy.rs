use super::*;
use crate::infrastructure::ai_scope_repository::LegacyMemberCall;
use crate::modules::ai::chat::{AiChatMessageStatus, AiChatService};
use serde_json::Value;

fn validated_call(turn: &TeamTurn, job: &TeamJob, input: &str) -> bool {
    let Some(data) = input
        .lines()
        .last()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return false;
    };
    data["roomId"] == turn.room_id
        && data["turnId"] == turn.id
        && data.get("projectId") == Some(&serde_json::json!(turn.project_id))
        && data["myMemberId"] == job.member_id
        && data["jobId"] == job.id
        && data["request"] == turn.text
        && data["mode"] == turn.mode
        && data["goal"] == job.goal
        && data["proof"] == job.proof
}

fn terminal_text<'a>(turn: &TeamTurn, job: &'a TeamJob, raw: &str) -> Option<&'a str> {
    if turn.status != "done"
        || turn.jobs.len() != 1
        || job.status != "done"
        || job.proof != "text"
        || job.report.trim().is_empty()
        || !turn.exchanges.is_empty()
    {
        return None;
    }
    let result = routing::decode::<Value>(raw).ok()?;
    (result["jobId"] == job.id
        && result["completed"] == true
        && result["blocker"] == ""
        && result["coordination"].is_null()
        && result["summary"].as_str()?.trim() == job.report.trim())
    .then_some(job.report.trim())
}

fn merge_call(
    turn: &TeamTurn,
    job: &TeamJob,
    source: &mut TeamMessage,
    call: LegacyMemberCall,
) -> bool {
    if !validated_call(turn, job, &call.input)
        || call.request_id.is_empty()
        || chrono::DateTime::parse_from_rfc3339(&call.at).is_err()
        || !source.target_ids.contains(&job.member_id)
    {
        return false;
    }
    if !source.receipts.iter().any(|r| r.member_id == job.member_id) {
        source.receipts.push(TeamReceipt {
            member_id: job.member_id.clone(),
            request_id: call.request_id,
            at: call.at,
        });
    }
    true
}

impl TeamState {
    pub(super) async fn recover_legacy_messages(&mut self, chat: &AiChatService) {
        let mut indices = HashMap::new();
        for (i, m) in self.messages.iter().enumerate().filter(|(_, m)| m.legacy) {
            indices.insert((m.turn_id.clone(), m.author.is_some()), i);
        }
        for turn in self.turns.iter().filter(|t| t.legacy && !t.jobs.is_empty()) {
            if !self.rooms.iter().any(|r| {
                r.id == turn.room_id
                    && r.generation == turn.generation
                    && r.project_id == turn.project_id
            }) {
                continue;
            }
            let Some(&index) = indices.get(&(turn.id.clone(), false)) else {
                continue;
            };
            let source = &mut self.messages[index];
            if source.id != turn.source_id
                || source.body != turn.text
                || source.room_id != turn.room_id
                || source.generation != turn.generation
            {
                continue;
            }
            if source.target_ids.is_empty() {
                let targets = if turn.mentions.is_empty() {
                    turn.jobs.iter().map(|j| &j.member_id).collect::<Vec<_>>()
                } else {
                    turn.mentions.iter().collect()
                };
                for id in targets {
                    if turn.roster.iter().any(|m| m.id == *id) && !source.target_ids.contains(id) {
                        source.target_ids.push(id.clone());
                    }
                }
            }
            let mut original = None;
            for job in &turn.jobs {
                if !source.target_ids.contains(&job.member_id)
                    || source.receipts.iter().any(|r| r.member_id == job.member_id)
                {
                    continue;
                }
                for message in job.attempts.iter().rev() {
                    if message.status != AiChatMessageStatus::Completed
                        || message.agent_failure_code.is_some()
                        || !job.run_ids.contains(&message.conversation_id)
                    {
                        continue;
                    }
                    let call = match chat.legacy_member_call(message).await {
                        Ok(Some(call)) => call,
                        Ok(None) => continue,
                        Err(error) => {
                            tracing::warn!(code=%error.code, "legacy team receipt unavailable");
                            continue;
                        }
                    };
                    if merge_call(turn, job, source, call) {
                        if job.run_ids.last() == Some(&message.conversation_id) {
                            original = terminal_text(turn, job, &message.content)
                                .map(|text| (&job.member_id, text));
                        }
                        break;
                    }
                }
            }
            let Some(&index) = indices.get(&(turn.id.clone(), true)) else {
                continue;
            };
            let reply = &mut self.messages[index];
            let done = turn.jobs.iter().filter(|j| j.status == "done").count();
            let header = format!("已验收 {done}/{}\n", turn.jobs.len());
            let stripped = turn
                .summary
                .strip_prefix(&header)
                .filter(|s| !s.trim().is_empty());
            if reply.room_id != turn.room_id
                || reply.generation != turn.generation
                || (reply.body != turn.summary && Some(reply.body.as_str()) != stripped)
            {
                continue;
            }
            if let Some((id, text)) = original
                && reply.author.as_ref().is_some_and(|a| &a.id == id)
            {
                reply.body = text.to_owned();
            } else if let Some(body) = stripped {
                reply.body = body.to_owned();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (TeamTurn, Value) {
        let job = TeamJob {
            id: "j".into(),
            member_id: "speaker".into(),
            goal: "answer".into(),
            proof: "text".into(),
            status: "done".into(),
            report: "我的意见".into(),
            ..Default::default()
        };
        let turn = TeamTurn {
            id: "t".into(),
            room_id: "r".into(),
            mode: "dispatch".into(),
            text: "请回答".into(),
            status: "done".into(),
            jobs: vec![job],
            ..Default::default()
        };
        (
            turn,
            json!({"roomId":"r","turnId":"t","projectId":null,"myMemberId":"speaker","jobId":"j","request":"请回答","mode":"dispatch","goal":"answer","proof":"text"}),
        )
    }

    #[test]
    fn legacy_read_requires_original_envelope_a_target_and_identifiable_call() {
        let (turn, data) = fixture();
        let job = &turn.jobs[0];
        let mut source = TeamMessage::default();
        let call = || LegacyMemberCall {
            input: format!("instructions\n{data}"),
            request_id: "call".into(),
            at: "2026-12-25T10:04:00Z".into(),
        };
        assert!(!merge_call(&turn, job, &mut source, call()));
        source.target_ids.push(job.member_id.clone());
        for key in data.as_object().unwrap().keys() {
            let mut different = data.clone();
            different[key] = json!("other");
            assert!(
                !merge_call(
                    &turn,
                    job,
                    &mut source,
                    LegacyMemberCall {
                        input: different.to_string(),
                        ..call()
                    }
                ),
                "{key}"
            );
        }
        assert!(!merge_call(
            &turn,
            job,
            &mut source,
            LegacyMemberCall {
                input: format!("{data}\n{{}}"),
                ..call()
            }
        ));
        assert!(!merge_call(
            &turn,
            job,
            &mut source,
            LegacyMemberCall {
                request_id: String::new(),
                ..call()
            }
        ));
        assert!(!merge_call(
            &turn,
            job,
            &mut source,
            LegacyMemberCall {
                at: "?".into(),
                ..call()
            }
        ));
        assert!(source.receipts.is_empty());
        for _ in 0..2 {
            assert!(merge_call(&turn, job, &mut source, call()));
        }
        assert_eq!(source.receipts.len(), 1);
        assert_eq!(source.receipts[0].request_id, "call");
    }

    #[test]
    fn keep_coordinated_partial_and_unconfirmed_results_intact() {
        let (mut turn, _) = fixture();
        let result = json!({"jobId":"j","completed":true,"blocker":"","coordination":null,"summary":"我的意见"});
        let original = |t: &TeamTurn, v: &Value| {
            terminal_text(t, &t.jobs[0], &v.to_string()).map(str::to_owned)
        };
        assert_eq!(original(&turn, &result).as_deref(), Some("我的意见"));
        for (key, value) in [
            ("completed", json!(false)),
            ("coordination", json!({})),
            ("jobId", json!("x")),
            ("summary", json!("other")),
            ("blocker", json!("缺文件")),
        ] {
            let mut bad = result.clone();
            bad[key] = value;
            assert_eq!(original(&turn, &bad), None);
        }
        turn.status = "partial".into();
        assert_eq!(original(&turn, &result), None);
        turn.status = "done".into();
        turn.jobs.push(TeamJob::default());
        assert_eq!(original(&turn, &result), None);
    }
}
