use std::collections::HashSet;

use chrono::Utc;
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::error::{AppErrorDto, AppResult, ResultExt};

pub(crate) struct ChatBranchRepository<'a>(pub &'a SqlitePool);

#[derive(Serialize)]
pub(crate) struct BranchAttachment {
    pub source_key: String,
    pub key: String,
}

impl ChatBranchRepository<'_> {
    pub async fn cutoff(&self, source: &str, anchor: Option<&str>) -> AppResult<i64> {
        if let Some(anchor) = anchor {
            return sqlx::query_scalar(
                "SELECT sequence FROM ai_chat_messages WHERE conversation_id=? AND id=? AND role='assistant' AND status!='streaming'",
            )
            .bind(source).bind(anchor).fetch_optional(self.0).await
            .app_error("ai.chat_read_failed", "无法读取分支起点")?
            .ok_or_else(|| AppErrorDto::new("ai.chat_invalid_branch", "请选择此会话中已结束的 AI 回复"));
        }
        sqlx::query_scalar(
            "SELECT COALESCE(MAX(sequence),-1) FROM ai_chat_messages WHERE conversation_id=?",
        )
        .bind(source)
        .fetch_one(self.0)
        .await
        .app_error("ai.chat_read_failed", "无法读取会话记录")
    }

    pub async fn attachments(
        &self,
        source: &str,
        cutoff: i64,
        budget: i64,
    ) -> AppResult<Vec<BranchAttachment>> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT a.storage_key,a.byte_size FROM ai_chat_attachments a
             JOIN ai_chat_messages m ON m.id=a.message_id AND m.conversation_id=a.conversation_id
             WHERE a.conversation_id=? AND a.state='attached' AND m.sequence<=?",
        )
        .bind(source)
        .bind(cutoff)
        .fetch_all(self.0)
        .await
        .app_error("ai.chat_read_failed", "无法读取分支附件")?;
        if !rows.is_empty() {
            let used: i64 =
                sqlx::query_scalar("SELECT COALESCE(SUM(byte_size),0) FROM ai_chat_attachments")
                    .fetch_one(self.0)
                    .await
                    .app_error("ai.chat_read_failed", "无法读取附件存储用量")?;
            if used + rows.iter().map(|(_, size)| size).sum::<i64>() > budget {
                return Err(AppErrorDto::new(
                    "ai.attachment_storage_limit",
                    "聊天附件已达到 2GB 上限，请先删除旧会话",
                ));
            }
        }
        Ok(rows
            .into_iter()
            .map(|(source_key, _)| BranchAttachment {
                source_key,
                key: Uuid::new_v4().to_string(),
            })
            .collect())
    }

    pub async fn copy(
        &self,
        source: &str,
        target: &str,
        cutoff: i64,
        attachments: &[BranchAttachment],
        title_limit: usize,
    ) -> AppResult<()> {
        let mut tx = self
            .0
            .begin_with("BEGIN IMMEDIATE")
            .await
            .app_error("ai.chat_write_failed", "无法创建分支聊天")?;
        let original = sqlx::query("SELECT title,group_id FROM ai_chat_conversations WHERE id=?")
            .bind(source)
            .fetch_optional(&mut *tx)
            .await
            .app_error("ai.chat_read_failed", "无法读取原会话")?
            .ok_or_else(|| AppErrorDto::new("ai.chat_not_found", "原会话不存在"))?;
        let titles: Vec<String> =
            sqlx::query_scalar("SELECT title FROM ai_chat_conversations WHERE group_id IS ?")
                .bind(original.get::<Option<String>, _>("group_id"))
                .fetch_all(&mut *tx)
                .await
                .app_error("ai.chat_read_failed", "无法读取分支序号")?;
        let title = next_title(
            original.get("title"),
            titles.into_iter().collect(),
            title_limit,
        );
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO ai_chat_conversations
            (id,group_id,agent_mode,title,title_source,model_config_id,created_at,updated_at)
            SELECT ?,group_id,agent_mode,?,'manual',model_config_id,?,?
            FROM ai_chat_conversations WHERE id=?",
        )
        .bind(target)
        .bind(title)
        .bind(&now)
        .bind(&now)
        .bind(source)
        .execute(&mut *tx)
        .await
        .app_error("ai.chat_write_failed", "无法创建分支聊天")?;

        let source_ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM ai_chat_messages WHERE conversation_id=? AND sequence<=?",
        )
        .bind(source)
        .bind(cutoff)
        .fetch_all(&mut *tx)
        .await
        .app_error("ai.chat_read_failed", "无法读取分支消息")?;
        let message_ids: Vec<_> = source_ids
            .into_iter()
            .map(|id| (id, Uuid::new_v4().to_string()))
            .collect();
        let message_ids = serde_json::to_string(&message_ids)
            .app_error("ai.chat_write_failed", "无法分配分支消息标识")?;
        // Copy persisted history in SQL, keeping even large tool outputs out of host memory.
        // A running reply becomes a stopped snapshot. Its task and checkpoints belong to the source thread.
        sqlx::query("INSERT INTO ai_chat_messages
            (id,conversation_id,sequence,role,status,generation_kind,content,model_snapshot,input_tokens,output_tokens,
             context_limit,trimmed_turns,created_at,updated_at,web_search_json,is_context_compression,tool_calls_json,
             todos_json,agent_failure_code,agent_failure_message,retained_context_tokens,context_breakdown_json,is_steering,steering_positions_json,charts_json)
            SELECT ids.value ->> 1,?,sequence,role,CASE status WHEN 'streaming' THEN 'cancelled' ELSE status END,
             generation_kind,content,model_snapshot,input_tokens,output_tokens,context_limit,trimmed_turns,created_at,
             updated_at,CASE WHEN status='streaming' AND json_extract(web_search_json,'$.status')='searching'
                THEN json_set(web_search_json,'$.status','failed') ELSE web_search_json END,is_context_compression,
             CASE WHEN status='streaming' AND tool_calls_json<>'[]' THEN
               (SELECT json_group_array(json(CASE WHEN c.value ->> '$.status'='running' THEN json_set(c.value,'$.status','interrupted') ELSE c.value END))
                FROM json_each(tool_calls_json) c) ELSE tool_calls_json END,
             todos_json,agent_failure_code,agent_failure_message,retained_context_tokens,context_breakdown_json,is_steering,steering_positions_json,charts_json
             FROM json_each(?) ids JOIN ai_chat_messages m ON m.id=(ids.value ->> 0)")
            .bind(target).bind(message_ids).execute(&mut *tx).await.app_error("ai.chat_write_failed", "无法复制聊天记录")?;

        let keys = serde_json::to_string(attachments)
            .app_error("ai.chat_write_failed", "无法关联分支附件")?;
        let expected: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ai_chat_attachments a JOIN ai_chat_messages m
            ON m.id=a.message_id WHERE a.conversation_id=? AND a.state='attached' AND m.sequence<=?")
            .bind(source).bind(cutoff).fetch_one(&mut *tx).await.app_error("ai.chat_read_failed", "无法核对分支附件")?;
        let copied = sqlx::query("INSERT INTO ai_chat_attachments
            (id,conversation_id,message_id,storage_key,file_name,media_type,byte_size,kind,state,created_at,generation_quality)
            SELECT k.value ->> '$.key',?,n.id,k.value ->> '$.key',a.file_name,a.media_type,a.byte_size,a.kind,a.state,a.created_at,a.generation_quality
            FROM json_each(?) k JOIN ai_chat_attachments a ON a.storage_key=(k.value ->> '$.source_key')
            JOIN ai_chat_messages m ON m.id=a.message_id AND m.conversation_id=a.conversation_id
            JOIN ai_chat_messages n ON n.conversation_id=? AND n.sequence=m.sequence
            WHERE a.conversation_id=? AND a.state='attached' AND m.sequence<=?")
            .bind(target).bind(keys).bind(target).bind(source).bind(cutoff).execute(&mut *tx).await
            .app_error("ai.chat_write_failed", "无法复制聊天附件")?;
        if copied.rows_affected() != attachments.len() as u64
            || expected != attachments.len() as i64
        {
            return Err(AppErrorDto::new(
                "ai.chat_branch_changed",
                "原会话附件已变更，请重新创建分支",
            ));
        }
        sqlx::query("INSERT INTO ai_chat_context_summaries
            (conversation_id,summary,through_sequence,source_message_count,model_config_id,created_at,updated_at)
            SELECT ?,summary,through_sequence,source_message_count,model_config_id,created_at,updated_at
            FROM ai_chat_context_summaries WHERE conversation_id=? AND through_sequence<=?")
            .bind(target).bind(source).bind(cutoff).execute(&mut *tx).await.app_error("ai.chat_write_failed", "无法复制会话摘要")?;
        // A branch owns immutable receipts, never the source worker, grants,
        // operations, checkpoint cursor or billing records. Only copy the selected prefix.
        let snapshots: Vec<(String, String, String, i64)> = sqlx::query_as(
            "SELECT r.task_id, a.id, u.id,
                    COALESCE((SELECT sum(length(CAST(content AS BLOB))+length(CAST(call_id AS BLOB))+256)
                              FROM ai_agent_evidence WHERE task_id=r.task_id),0)
             FROM ai_chat_messages old JOIN ai_agent_runs r ON r.task_id=old.agent_task_id
               AND r.thread_id=old.conversation_id AND r.assistant_id=old.id
             JOIN ai_chat_messages question ON question.id=r.user_id AND question.conversation_id=r.thread_id
             JOIN ai_chat_messages a ON a.conversation_id=?1 AND a.sequence=old.sequence
             JOIN ai_chat_messages u ON u.conversation_id=?1 AND u.sequence=question.sequence
             WHERE old.conversation_id=?2 AND old.sequence<=?3 AND old.role='assistant'")
            .bind(target).bind(source).bind(cutoff).fetch_all(&mut *tx).await
            .app_error("ai.chat_read_failed","无法读取分支证据")?;
        for (old, assistant, user, bytes) in snapshots {
            let task = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO ai_agent_runs(task_id,thread_id,assistant_id,user_id,options)
                         VALUES(?,?,?,?,'{}')",
            )
            .bind(&task)
            .bind(target)
            .bind(&assistant)
            .bind(user)
            .execute(&mut *tx)
            .await
            .app_error("ai.chat_write_failed", "无法保存分支证据归属")?;
            if bytes > 0 {
                let journal = super::ai_agent_repository::AgentJournal::new(self.0, target, &task);
                // reserve_bytes already adds the first row's overhead.
                journal
                    .reserve_bytes(&mut tx, (bytes - 256) as usize)
                    .await?;
                sqlx::query(
                    "INSERT INTO ai_agent_evidence(task_id,call_id,content)
                             SELECT ?,call_id,content FROM ai_agent_evidence WHERE task_id=?",
                )
                .bind(&task)
                .bind(&old)
                .execute(&mut *tx)
                .await
                .app_error("ai.chat_write_failed", "无法复制分支证据")?;
                sqlx::query("UPDATE ai_chat_context_summaries SET summary=replace(summary,?,?) WHERE conversation_id=?")
                    .bind(&old).bind(&task).bind(target).execute(&mut *tx).await
                    .app_error("ai.chat_write_failed","无法关联分支摘要证据")?;
            }
            sqlx::query("UPDATE ai_chat_messages SET agent_task_id=?1,tool_calls_json=replace(tool_calls_json,?2,?1)
                         WHERE id=?3 AND conversation_id=?4")
                .bind(&task).bind(&old).bind(&assistant).bind(target).execute(&mut *tx).await
                .app_error("ai.chat_write_failed","无法关联分支工具记录")?;
            sqlx::query("UPDATE ai_chat_messages SET (input_tokens,output_tokens)=
                         (SELECT input_tokens,output_tokens FROM ai_agent_model_usage WHERE task_id=? AND is_summary=0
                          AND outcome='completed' ORDER BY step DESC LIMIT 1)
                         WHERE id=? AND input_tokens IS NULL AND output_tokens IS NULL AND context_breakdown_json IS NULL")
                .bind(&old).bind(&assistant).execute(&mut *tx).await
                .app_error("ai.chat_write_failed","无法复制分支上下文用量")?;
        }
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法保存分支聊天")
    }
}

fn next_title(original: &str, titles: HashSet<String>, limit: usize) -> String {
    let base = original
        .rsplit_once(" · 分支 ")
        .filter(|(_, number)| number.parse::<u32>().is_ok())
        .map_or(original, |(base, _)| base);
    let mut number = 1;
    loop {
        let suffix = format!(" · 分支 {number}");
        let prefix: String = base
            .chars()
            .take(limit.saturating_sub(suffix.chars().count()))
            .collect();
        let candidate = format!("{prefix}{suffix}");
        if !titles.contains(&candidate) {
            return candidate;
        }
        number += 1;
    }
}
