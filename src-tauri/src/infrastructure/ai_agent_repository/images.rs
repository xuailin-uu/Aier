use super::*;
use futures::TryStreamExt;
use sha2::{Digest, Sha256};

fn image_key(call: &str) -> String {
    format!("image-{:x}", Sha256::digest(call.as_bytes()))
}

impl AgentJournal {
    // Sandbox files and screenshots already have durable bytes. Only drive downloads
    // need a separate copy. Record the exact version without inflating tool_calls_json.
    pub(crate) async fn record_image(
        &self,
        call: &str,
        path: &str,
        encoded: &str,
        drive: bool,
    ) -> AppResult<()> {
        self.verify_owner(true).await?;
        let key = image_key(call);
        let args = json!({"path":path,"hash":format!("{:x}",Sha256::digest(encoded.as_bytes()))})
            .to_string();
        let receipt = json!([if drive { encoded } else { "" }, false]).to_string();
        let mut tx = self
            .pool
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法登记图片预览")?;
        let inserted = sqlx::query(
            "INSERT INTO ai_agent_operations(task_id,call_id,name,arguments,receipt)
            VALUES(?,?,'preview.image',?,?) ON CONFLICT DO NOTHING",
        )
        .bind(&self.task)
        .bind(&key)
        .bind(&args)
        .bind(&receipt)
        .execute(&mut *tx)
        .await
        .app_error("ai.chat_write_failed", "无法保存图片预览")?;
        if inserted.rows_affected() == 1 {
            self.reserve_bytes(
                &mut tx,
                key.len() + args.len() + receipt.len() + "preview.image".len(),
            )
            .await?;
        }
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交图片预览")
    }

    pub(crate) async fn reply_image(
        pool: &SqlitePool,
        thread: &str,
        message: &str,
        call: &str,
    ) -> AppResult<Option<(String, String)>> {
        if call.is_empty() || call.len() > 128 || call.starts_with("context-reader:") {
            return Ok(None);
        }
        let row:Option<(String,Option<String>,Option<String>,Option<String>)>=sqlx::query_as(
            "SELECT r.task_id, p.arguments->>'path',p.arguments->>'hash',p.receipt->>0
             FROM ai_chat_messages m JOIN ai_agent_runs r ON r.task_id=m.agent_task_id
              AND r.assistant_id=m.id AND r.thread_id=m.conversation_id
             LEFT JOIN ai_agent_operations p ON p.task_id=r.task_id AND p.call_id=? AND p.name='preview.image'
             WHERE m.conversation_id=? AND m.id=? AND m.role='assistant'")
            .bind(image_key(call)).bind(thread).bind(message).fetch_optional(pool).await
            .app_error("ai.chat_read_failed","无法定位图片预览")?;
        let Some((task, path, hash, data)) = row else {
            return Ok(None);
        };
        let path = if let Some(path) = path {
            path
        } else {
            // Historical read_file calls persisted the image descriptor but no digest.
            let output: Option<String>=sqlx::query_scalar(
                "SELECT c.value->>'output' FROM ai_chat_messages m,json_each(m.tool_calls_json) c
                 WHERE m.id=? AND m.agent_task_id=? AND c.value->>'id'=? AND c.value->>'name'='read_file'
                 AND c.value->>'status'='completed' AND json_type(c.value,'$.output')='text'")
                .bind(message).bind(&task).bind(call).fetch_optional(pool).await
                .app_error("ai.chat_read_failed","无法读取图片记录")?;
            let Some(blocks) = output.and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            else {
                return Ok(None);
            };
            let Some(path) = blocks
                .iter()
                .find(|b| b["type"] == "image")
                .and_then(|b| b["path"].as_str())
            else {
                return Ok(None);
            };
            path.to_owned()
        };
        if let Some(data) = data.filter(|s| !s.is_empty()) {
            return Ok(Some((path, data)));
        }
        if let Some(digest) = path
            .strip_prefix("/screenshots/")
            .and_then(|p| p.strip_suffix(".png"))
        {
            let png:Option<String>=sqlx::query_scalar("SELECT json_extract(receipt->>0,'$.png')
                FROM ai_agent_operations WHERE task_id=? AND name='skills.browse' AND call_id=? AND receipt->>1=0")
                .bind(task).bind(format!("skill-browse-{digest}")).fetch_optional(pool).await
                .app_error("ai.chat_read_failed","无法读取截图")?;
            return Ok(png.map(|data| (path, data)));
        }
        // Only exact keys from this reply's receipts. Never open a model-provided OS path.
        let mut versions = sqlx::query_scalar::<_, String>(
            "SELECT f.value FROM ai_agent_operations o, json_each(CASE o.name
             WHEN 'sandbox.origin' THEN json_extract(o.receipt->>0,'$.files')
             WHEN 'sandbox.change' THEN json_extract(o.receipt->>0,'$.delta')
             WHEN 'sandbox.source' THEN o.receipt->>0 END) f
             WHERE o.task_id=? AND o.name IN ('sandbox.origin','sandbox.change','sandbox.source')
             AND o.receipt->>1=0 AND f.key=? AND f.type='text' ORDER BY o.rowid DESC",
        )
        .bind(task)
        .bind(&path)
        .fetch(pool);
        let mut found = None;
        while let Some(data) = versions
            .try_next()
            .await
            .app_error("ai.chat_read_failed", "无法读取图片快照")?
        {
            if let Some(hash) = &hash {
                if format!("{:x}", Sha256::digest(data.as_bytes())) == *hash {
                    found = Some(data);
                    break;
                }
            } else if found.as_ref().is_some_and(|previous| previous != &data) {
                return Ok(None);
            } else {
                found = Some(data);
            }
        }
        drop(versions);
        Ok(found.map(|data| (path, data)))
    }
}
