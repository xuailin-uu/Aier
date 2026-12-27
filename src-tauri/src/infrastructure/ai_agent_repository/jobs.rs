//! Durable receipts scoped to a running conversation. Each transition compares
//! the previous state and the run generation before committing its result.
use super::*;
use sha2::{Digest, Sha256};

impl AgentJournal {
    pub(crate) async fn generation(&self) -> AppResult<i64> {
        sqlx::query_scalar("SELECT attempts FROM ai_agent_runs WHERE task_id=? AND thread_id=?")
            .bind(&self.task)
            .bind(&self.thread)
            .fetch_one(&self.pool)
            .await
            .map_err(|_| invalid())
    }

    pub(crate) async fn register_job(
        &self,
        parent: &str,
        spec: &Value,
        limit: u32,
        generation: i64,
    ) -> AppResult<Value> {
        self.verify_owner(true).await?;
        let encoded = spec.to_string();
        if encoded.len() > MAX_TOOL_ARGUMENT_BYTES || parent.is_empty() || limit == 0 {
            return Err(invalid());
        }
        let key = format!("{:x}", Sha256::digest(json!([self.task, spec]).to_string()));
        let mut tx = self.pool.begin().await.map_err(|_| invalid())?;
        let inserted=sqlx::query("INSERT INTO ai_agent_jobs(task_id,handle,parent_call,spec,state)
         SELECT task_id,?,?,?,'accepted' FROM ai_agent_runs r WHERE task_id=? AND thread_id=? AND attempts=?
         AND (? OR (SELECT count(*) FROM ai_agent_jobs j WHERE j.task_id=r.task_id
             AND json_extract(j.spec,'$.kind')<>'hostCommand')
             + (SELECT COUNT(*) FROM ai_subagent_branches b WHERE b.task_id=r.task_id) < ?) ON CONFLICT DO NOTHING")
         .bind(&key).bind(parent).bind(&encoded).bind(&self.task).bind(&self.thread).bind(generation).bind(spec["kind"] == "hostCommand").bind(limit)
         .execute(&mut *tx).await.map_err(|_|invalid())?;
        if inserted.rows_affected() == 1 {
            self.reserve_bytes(&mut tx, encoded.len() + key.len() + parent.len())
                .await?;
        }
        tx.commit().await.map_err(|_| invalid())?;
        self.job(&key).await
    }

    #[cfg(test)]
    pub(crate) async fn recorded_job_states(&self) -> AppResult<Vec<String>> {
        self.verify_owner(false).await?;
        sqlx::query_scalar("SELECT state FROM ai_agent_jobs WHERE task_id=? ORDER BY rowid")
            .bind(&self.task)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| invalid())
    }

    pub(crate) async fn host_command_job(&self, parent: &str) -> AppResult<Option<Value>> {
        self.verify_owner(true).await?;
        let handle: Option<String> = sqlx::query_scalar(
            "SELECT handle FROM ai_agent_jobs WHERE task_id=? AND parent_call=?
             AND json_extract(spec,'$.kind')='hostCommand'",
        ).bind(&self.task).bind(parent).fetch_optional(&self.pool).await.map_err(|_| invalid())?;
        match handle {
            Some(handle) => self.job(&handle).await.map(Some),
            None => Ok(None),
        }
    }

    pub(crate) async fn open_jobs(&self) -> AppResult<Vec<String>> {
        self.verify_owner(true).await?;
        sqlx::query_scalar("SELECT handle FROM ai_agent_jobs WHERE task_id=? AND state NOT IN ('consumed','cancelled') ORDER BY rowid")
        .bind(&self.task).fetch_all(&self.pool).await.map_err(|_|invalid())
    }

    pub(crate) async fn job(&self, key: &str) -> AppResult<Value> {
        self.verify_owner(true).await?;
        let row=sqlx::query("SELECT parent_call,spec,state,payload,report,created_at FROM ai_agent_jobs WHERE task_id=? AND handle=?")
        .bind(&self.task).bind(key).fetch_optional(&self.pool).await.map_err(|_|invalid())?.ok_or_else(invalid)?;
        let parse = |column: &str| {
            serde_json::from_str::<Value>(row.get::<Option<&str>, _>(column).unwrap_or("null"))
                .map_err(|_| invalid())
        };
        Ok(
            json!({"handle":key,"parent":row.get::<&str,_>("parent_call"),"spec":parse("spec")?,
            "state":row.get::<&str,_>("state"),"payload":parse("payload")?,"report":parse("report")?,
            "createdAt":row.get::<i64,_>("created_at")}),
        )
    }

    pub(crate) async fn transition_job(
        &self,
        key: &str,
        generation: i64,
        from: &str,
        to: &str,
        value: Option<&Value>,
    ) -> AppResult<Value> {
        self.verify_owner(true).await?;
        if !matches!(
            (from, to),
            ("accepted", "received" | "failed" | "cancelled")
                | ("received", "completed" | "failed" | "cancelled")
                | ("completed" | "failed", "consumed")
        ) {
            return Err(invalid());
        }
        let encoded = value.map(Value::to_string);
        let len = encoded.as_ref().map_or(0, String::len);
        if len > crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES {
            return Err(invalid());
        }
        let mut tx = self.pool.begin().await.map_err(|_| invalid())?;
        let result=sqlx::query("UPDATE ai_agent_jobs SET state=?,
        payload=CASE WHEN ?='received' THEN ? ELSE payload END,
        report=CASE WHEN ? IN ('completed','failed') THEN ? ELSE report END
        WHERE task_id=? AND handle=? AND state=? AND EXISTS(SELECT 1 FROM ai_agent_runs WHERE task_id=? AND thread_id=? AND attempts=?)")
        .bind(to).bind(to).bind(&encoded).bind(to).bind(&encoded).bind(&self.task).bind(key).bind(from)
        .bind(&self.task).bind(&self.thread).bind(generation).execute(&mut *tx).await.map_err(|_|invalid())?;
        if result.rows_affected() != 1 {
            return Err(invalid());
        }
        if len > 0 {
            self.reserve_bytes(&mut tx, len).await?;
        }
        tx.commit().await.map_err(|_| invalid())?;
        self.job(key).await
    }
}

impl AgentJournal {
    // Partial bytes never enter the model protocol, graph checkpoint or workspace.
    pub(crate) async fn part(
        &self,
        key: &str,
        offset: i64,
    ) -> AppResult<Option<(String, Vec<u8>)>> {
        self.verify_owner(true).await?;
        let row=sqlx::query("SELECT etag,digest,content FROM ai_agent_download_parts WHERE task_id=? AND handle=? AND offset=?")
        .bind(&self.task).bind(key).bind(offset).fetch_optional(&self.pool).await.map_err(|_|invalid())?;
        row.map(|r| {
            let bytes: Vec<u8> = r.get("content");
            if bytes.is_empty()
                || format!("{:x}", Sha256::digest(&bytes)) != r.get::<String, _>("digest")
            {
                return Err(invalid());
            }
            Ok((r.get("etag"), bytes))
        })
        .transpose()
    }
    pub(crate) async fn append_part(
        &self,
        key: &str,
        epoch: i64,
        offset: i64,
        etag: &str,
        bytes: &[u8],
    ) -> AppResult<()> {
        self.verify_owner(true).await?;
        let mut tx = self.pool.begin().await.map_err(|_| invalid())?;
        let result=sqlx::query("INSERT INTO ai_agent_download_parts(task_id,handle,offset,etag,digest,content)
        SELECT j.task_id,j.handle,?,?,?,? FROM ai_agent_jobs j JOIN ai_agent_runs r ON j.task_id=r.task_id
        WHERE j.task_id=? AND j.handle=? AND j.state='accepted' AND r.attempts=? AND r.thread_id=? AND
        COALESCE((SELECT offset+length(content) FROM ai_agent_download_parts WHERE task_id=j.task_id AND handle=j.handle ORDER BY offset DESC LIMIT 1),0)=?")
        .bind(offset).bind(etag).bind(format!("{:x}",Sha256::digest(bytes))).bind(bytes)
        .bind(&self.task).bind(key).bind(epoch).bind(&self.thread).bind(offset).execute(&mut *tx).await.map_err(|_|invalid())?;
        if result.rows_affected() != 1 || bytes.is_empty() {
            return Err(invalid());
        }
        self.reserve_bytes(&mut tx, bytes.len() + etag.len() + 64)
            .await?;
        tx.commit().await.map_err(|_| invalid())
    }
    pub(crate) async fn discard_parts(&self, key: &str, epoch: i64) -> AppResult<()> {
        self.verify_owner(true).await?;
        sqlx::query("DELETE FROM ai_agent_download_parts WHERE task_id=? AND handle=? AND EXISTS(
        SELECT 1 FROM ai_agent_jobs j JOIN ai_agent_runs r ON r.task_id=j.task_id
        WHERE j.task_id=? AND j.handle=? AND j.state IN ('accepted','cancelled','failed') AND r.attempts=?)")
        .bind(&self.task).bind(key).bind(&self.task).bind(key).bind(epoch).execute(&self.pool).await.map_err(|_|invalid())?;
        Ok(())
    }
}

impl AgentJournal {
    pub(crate) async fn download_bytes(&self, key: &str, limit: usize) -> AppResult<Vec<u8>> {
        let job = self.job(key).await?;
        if !matches!(job["state"].as_str(), Some("completed" | "consumed"))
            || job["spec"]["kind"] != "download"
            || job["report"].get("error").is_some()
        {
            return Err(invalid());
        }
        let payload = &job["payload"];
        let len = payload["bytes"].as_u64().ok_or_else(invalid)?;
        if len > limit as u64 {
            return Err(AppErrorDto::new(
                "ai.agent_tool_result_too_large",
                "已验证下载超过单文件读取预算，原件仍保留",
            ));
        }
        let mut output = Vec::new();
        while let Some((_, bytes)) = self.part(key, output.len() as i64).await? {
            if output.len() + bytes.len() > limit {
                return Err(invalid());
            }
            output.extend_from_slice(&bytes);
        }
        if output.len() as u64 != len
            || payload["sha256"] != format!("{:x}", Sha256::digest(&output))
        {
            return Err(invalid());
        }
        Ok(output)
    }
}
