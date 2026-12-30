use super::*;
use std::collections::BTreeMap;

const KIND: &str = "sandbox.payload";
fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_work_data_invalid",
        "任务临时文件块缺失或内容冲突，请先核对原任务",
    )
}

impl AgentJournal {
    pub(super) async fn write_chunks(
        &self,
        tx: &mut sqlx::SqliteConnection,
        chunks: BTreeMap<String, String>,
    ) -> AppResult<usize> {
        let mut stored = 0usize;
        for (key, body) in chunks {
            let receipt = serde_json::to_string(&(body, false)).map_err(|_| invalid())?;
            let id = format!("work-z1-{key}");
            let result = sqlx::query(
                "INSERT INTO ai_agent_operations(task_id,call_id,name,arguments,receipt)
                 VALUES(?,?,?,'{}',?) ON CONFLICT(task_id,call_id) DO NOTHING",
            )
            .bind(&self.task)
            .bind(&id)
            .bind(KIND)
            .bind(&receipt)
            .execute(&mut *tx)
            .await
            .app_error("ai.chat_write_failed", "无法保存临时文件块")?;
            if result.rows_affected() == 1 {
                stored = stored.saturating_add(id.len() + KIND.len() + 2 + receipt.len());
            } else {
                let same: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM ai_agent_operations
                     WHERE task_id=? AND call_id=? AND name=? AND receipt=?)",
                )
                .bind(&self.task)
                .bind(&id)
                .bind(KIND)
                .bind(&receipt)
                .fetch_one(&mut *tx)
                .await
                .app_error("ai.chat_read_failed", "无法核对任务文件块")?;
                if !same {
                    return Err(unavailable());
                }
            }
        }
        Ok(stored)
    }

    pub(crate) async fn work_chunks(&self, keys: &[&str]) -> AppResult<BTreeMap<String, String>> {
        self.verify_owner(true).await?;
        read_chunks(&self.pool, &self.thread, Some(&self.task), None, keys).await
    }
    pub(crate) async fn diff_chunks(
        pool: &SqlitePool,
        thread: &str,
        message: &str,
        keys: &[&str],
    ) -> AppResult<BTreeMap<String, String>> {
        read_chunks(pool, thread, None, Some(message), keys).await
    }
}

async fn read_chunks(
    pool: &SqlitePool,
    thread: &str,
    task: Option<&str>,
    message: Option<&str>,
    keys: &[&str],
) -> AppResult<BTreeMap<String, String>> {
    let rows:Vec<(String,String)>=sqlx::query_as(
        "SELECT k.value, o.receipt->>0 FROM ai_agent_runs r
         JOIN ai_chat_messages m ON m.id=r.assistant_id AND m.conversation_id=r.thread_id AND m.agent_task_id=r.task_id
         CROSS JOIN json_each(?) k
         JOIN ai_agent_operations o ON o.task_id=r.task_id AND o.call_id='work-z1-'||k.value
         WHERE r.thread_id=? AND (r.task_id=? OR r.assistant_id=?)
           AND o.name=? AND o.receipt->>1=0"
    ).bind(serde_json::to_string(keys).map_err(|_|invalid())?).bind(thread).bind(task)
    .bind(message).bind(KIND).fetch_all(pool).await.app_error("ai.chat_read_failed","无法读取任务文件块")?;
    if rows.len() != keys.len() {
        return Err(unavailable());
    }
    Ok(rows.into_iter().collect())
}
