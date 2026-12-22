use super::*;

use crate::modules::ai::service::MAX_REPLAYABLE_CHAT_BYTES;

const STEERING_PAGE_ROWS: u32 = 32;

fn closed() -> AppErrorDto {
    AppErrorDto::new("ai.agent_steering_closed", "本轮即将结束")
}

impl AgentJournal {
    pub(crate) async fn append_steering(
        &self,
        id: &str,
        content: &str,
        stream_position: impl FnOnce() -> (usize, usize),
    ) -> AppResult<()> {
        uuid::Uuid::parse_str(id)
            .map_err(|_| AppErrorDto::new("ai.chat_invalid_message", "补充消息标识无效"))?;
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .app_error("ai.chat_write_failed", "无法开始保存补充消息")?;
        let previous: Option<String> = sqlx::query_scalar(
            "SELECT m.content FROM ai_chat_messages m JOIN ai_agent_runs r ON r.thread_id=m.conversation_id
             JOIN ai_chat_messages u ON u.id=r.user_id JOIN ai_chat_messages a ON a.id=r.assistant_id
             WHERE m.id=? AND r.thread_id=? AND r.task_id=? AND a.agent_task_id=r.task_id
               AND m.role='user' AND m.sequence BETWEEN u.sequence+1 AND a.sequence-1"
        ).bind(id).bind(&self.thread).bind(&self.task).fetch_optional(&mut *tx).await
            .app_error("ai.chat_read_failed", "无法读取补充消息")?;
        if let Some(previous) = previous {
            return if previous == content {
                Ok(())
            } else {
                Err(AppErrorDto::new(
                    "ai.chat_invalid_message",
                    "补充消息标识已用于其他内容",
                ))
            };
        }
        let (assistant_id, sequence, last_sequence): (String, i64, i64) = sqlx::query_as(
            "SELECT a.id, a.sequence,
                    (SELECT MAX(sequence) FROM ai_chat_messages WHERE conversation_id=r.thread_id)
             FROM ai_agent_runs r JOIN ai_chat_messages a ON r.assistant_id=a.id JOIN ai_chat_messages u ON r.user_id=u.id
             WHERE r.task_id=? AND r.thread_id=? AND a.conversation_id=r.thread_id
               AND a.agent_task_id=r.task_id AND a.status='streaming'
               AND COALESCE(json_extract(r.options,'$.steering_closed'),0)=0
               AND NOT EXISTS (SELECT 1 FROM ai_chat_messages WHERE conversation_id=r.thread_id
                               AND sequence>a.sequence AND is_context_compression=0)"
        ).bind(&self.task).bind(&self.thread).fetch_optional(&mut *tx).await
            .app_error("ai.chat_read_failed", "无法核对 Agent 轮次")?.ok_or_else(closed)?;
        let now = chrono::Utc::now().to_rfc3339();
        if sequence < last_sequence {
            let displacement = last_sequence.checked_add(2).ok_or_else(closed)?;
            if last_sequence.checked_add(displacement).is_none() {
                return Err(closed());
            }
            // A regenerated reply can have later compression records. Move them via unused
            // sequence values to avoid collisions on the unique conversation/sequence key.
            sqlx::query(
                "UPDATE ai_chat_messages SET sequence=sequence+? WHERE conversation_id=? AND sequence>?",
            )
            .bind(displacement)
            .bind(&self.thread)
            .bind(sequence)
            .execute(&mut *tx)
            .await
            .app_error("ai.chat_write_failed", "无法调整上下文压缩记录顺序")?;
            sqlx::query(
                "UPDATE ai_chat_messages SET sequence=sequence-?+1 WHERE conversation_id=? AND sequence>=?",
            )
            .bind(displacement)
            .bind(&self.thread)
            .bind(displacement)
            .execute(&mut *tx)
            .await
            .app_error("ai.chat_write_failed", "无法更新上下文压缩记录顺序")?;
        }
        let (text_offset, tool_count) = stream_position();
        sqlx::query(
            "UPDATE ai_chat_messages SET sequence=sequence+1,
                     steering_positions_json=json_insert(steering_positions_json,'$[#]',
                        json_object('sequence',?,'textOffsetUtf16',?,'toolCount',?,
                          'chartCount',json_array_length(charts_json))) WHERE id=?",
        )
        .bind(sequence)
        .bind(text_offset as i64)
        .bind(tool_count as i64)
        .bind(&assistant_id)
        .execute(&mut *tx)
        .await
        .app_error("ai.chat_write_failed", "无法更新回复顺序")?;
        sqlx::query("INSERT INTO ai_chat_messages(id,conversation_id,sequence,role,status,generation_kind,is_steering,content,created_at,updated_at)
                     VALUES(?,?,?,'user','completed','chat',1,?,?,?)")
            .bind(id).bind(&self.thread).bind(sequence).bind(content).bind(&now).bind(&now)
            .execute(&mut *tx).await.app_error("ai.chat_write_failed", "无法保存补充消息")?;
        sqlx::query("UPDATE ai_chat_conversations SET updated_at=? WHERE id=?")
            .bind(now)
            .bind(&self.thread)
            .execute(&mut *tx)
            .await
            .app_error("ai.chat_write_failed", "无法更新会话")?;
        crate::infrastructure::ai_memory_repository::steer(
            &mut tx,
            &self.thread,
            id,
            &assistant_id,
        )
        .await?;
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交补充消息")
    }

    pub(super) async fn steering_updates(&self, seen: u32, finish: bool) -> AppResult<Value> {
        // Serialize the final empty read with admission. Late messages return to the UI queue.
        let mut tx = self
            .pool
            .begin_with(if finish { "BEGIN IMMEDIATE" } else { "BEGIN" })
            .await
            .app_error("ai.chat_read_failed", "无法开始读取补充消息")?;
        // Bound each reply independently of how many rows the turn saved.
        // Include one oversized encoded row to keep advancing when it is first.
        let rows: Vec<(String, String)> = sqlx::query_as(
            "WITH page AS (
                SELECT m.id, m.content, m.sequence FROM ai_agent_runs r
                JOIN ai_chat_messages u ON u.id=r.user_id JOIN ai_chat_messages a ON a.id=r.assistant_id
                JOIN ai_chat_messages m ON m.conversation_id=r.thread_id
                  AND m.sequence BETWEEN u.sequence+1 AND a.sequence-1
                WHERE r.task_id=? AND r.thread_id=? AND m.role='user' AND m.is_steering=1
                ORDER BY m.sequence LIMIT ? OFFSET ?
             ), measured AS (
                SELECT *, ROW_NUMBER() OVER (ORDER BY sequence) AS position,
                       SUM(length(CAST(json_array(id,content) AS BLOB))+1)
                         OVER (ORDER BY sequence) AS bytes
                FROM page
             )
             SELECT id, content FROM measured WHERE position=1 OR bytes<? ORDER BY sequence",
        )
        .bind(&self.task)
        .bind(&self.thread)
        .bind(STEERING_PAGE_ROWS)
        .bind(seen)
        .bind(MAX_REPLAYABLE_CHAT_BYTES as i64)
        .fetch_all(&mut *tx)
        .await
        .app_error("ai.chat_read_failed", "无法读取补充消息")?;
        if finish && rows.is_empty() {
            sqlx::query("UPDATE ai_agent_runs SET options=json_set(options,'$.steering_closed',json('true')) WHERE task_id=? AND thread_id=?")
                .bind(&self.task).bind(&self.thread).execute(&mut *tx).await
                .app_error("ai.chat_write_failed", "无法结束本轮补充消息")?;
        }
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法确认本轮补充消息")?;
        Ok(json!(rows))
    }
}
