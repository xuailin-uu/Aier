use super::*;
use crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum EvidenceTarget {
    End,
    Range { end: u32 },
    Until { literal: String },
}

impl AgentJournal {
    // Coalesce physical reads; a UI page or a model page is not a result limit.
    pub(crate) async fn read_target(
        &self,
        source: uuid::Uuid,
        call: String,
        offset: u32,
        limit: u32,
        target: EvidenceTarget,
        progress: Option<(&str, i64)>,
    ) -> AppResult<Value> {
        if call.is_empty() || call.len() > 128 || !(4..=2048).contains(&limit) {
            return Err(invalid());
        }
        let bad = || json!({"error":"ai.agent_evidence_invalid_offset","complete":false});
        let bound = match target {
            EvidenceTarget::Range { end } if end < offset => return Ok(bad()),
            EvidenceTarget::Range { end } => Some(end as usize),
            _ => None,
        };
        let needle = match &target {
            EvidenceTarget::Until { literal } if literal.is_empty() => return Ok(bad()),
            EvidenceTarget::Until { literal } => Some(literal.as_str()),
            _ => None,
        };
        let mut text = String::new();
        let mut cursor = offset as usize;
        let mut available = MAX_TOOL_RESULT_BYTES - 1024;
        let mut found = None;
        let label = format!("{source}/{call}/{offset}");
        // The source/call text is immutable. Confirm its current message binding
        // before accepting a saved prefix from an interrupted worker.
        if let Some((key, _)) = progress {
            self.verify_owner(true).await?;
            let accessible:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ai_agent_evidence e JOIN ai_chat_messages m ON m.agent_task_id=e.task_id WHERE m.conversation_id=? AND e.task_id=? AND e.call_id=?)")
            .bind(&self.thread).bind(source.to_string()).bind(&call).fetch_one(&self.pool).await.map_err(|_|invalid())?;
            if !accessible {
                return Ok(json!({"error":"ai.agent_evidence_unavailable","complete":false}));
            }
            while let Some((version, part)) = self.part(key, text.len() as i64).await? {
                if version != label {
                    return Ok(bad());
                }
                let part = std::str::from_utf8(&part).map_err(|_| invalid())?;
                let bytes = part.chars().map(encoded_size).sum::<usize>();
                if bytes > available {
                    return Ok(bad());
                }
                available -= bytes;
                cursor += part.len();
                text.push_str(part);
            }
        }
        let resumed = text.len();
        let total = loop {
            let row: Option<(i64, Vec<u8>)> = sqlx::query_as(
                "SELECT length(CAST(e.content AS BLOB)),substr(CAST(e.content AS BLOB),?,65536)
              FROM ai_agent_evidence e JOIN ai_chat_messages m ON m.agent_task_id=e.task_id
              WHERE m.conversation_id=? AND e.task_id=? AND e.call_id=?",
            )
            .bind(cursor as i64 + 1)
            .bind(&self.thread)
            .bind(source.to_string())
            .bind(&call)
            .fetch_optional(&self.pool)
            .await
            .app_error("ai.chat_read_failed", "无法读取工具证据")?;
            let Some((total, page)) = row else {
                return Ok(json!({"error":"ai.agent_evidence_unavailable","complete":false}));
            };
            let total = total as usize;
            if cursor > total || bound.is_some_and(|end| end > total || cursor > end) {
                return Ok(bad());
            }
            let stop = bound.unwrap_or(total);
            let len = page.len().min(stop - cursor);
            let part = match std::str::from_utf8(&page[..len]) {
                Ok(s) => s,
                Err(e) if e.error_len().is_none() && cursor + len < stop && e.valid_up_to() > 0 => {
                    std::str::from_utf8(&page[..e.valid_up_to()]).map_err(|_| invalid())?
                }
                _ => return Ok(bad()),
            };
            let mut used = 0;
            for ch in part.chars() {
                let size = encoded_size(ch);
                if size > available {
                    break;
                }
                available -= size;
                used += ch.len_utf8();
            }
            let start = text.len();
            text.push_str(&part[..used]);
            cursor += used;
            if let Some(pattern) = needle
                && let Some(at) = {
                    let from = text.floor_char_boundary(start.saturating_sub(pattern.len()));
                    text[from..].find(pattern).map(|at| from + at)
                }
            {
                found = Some(offset as usize + at);
                text.truncate(at + pattern.len());
                cursor = offset as usize + text.len();
                break total;
            }
            if cursor == stop || used < part.len() {
                break total;
            }
            if used == 0 {
                return Ok(bad());
            }
            self.verify_owner(true).await?;
            if let Some((key, epoch)) = progress {
                self.append_part(key, epoch, start as i64, &label, &part.as_bytes()[..used])
                    .await?;
            }
        };
        let complete = found.is_some() || cursor == bound.unwrap_or(total);
        let reason = if found.is_some() {
            "matched"
        } else if !complete {
            "resultBudget"
        } else if cursor == total {
            "eof"
        } else {
            "range"
        };
        Ok(
            json!({"source":source,"call":call,"offset":offset,"end":cursor,"total":total,"text":text,
          "next":(cursor<total).then_some(cursor),"complete":complete,"reason":reason,"matchOffset":found,"resumedBytes":resumed}),
        )
    }
}

fn encoded_size(ch: char) -> usize {
    match ch {
        '"' | '\\' => 2,
        c if c < ' ' => 6,
        _ => ch.len_utf8(),
    }
}
