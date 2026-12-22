use crate::error::{AppErrorDto, AppResult};
use crate::modules::ai::memory::*;
use crate::modules::ai::memory_files::MemoryFiles;
use chrono::Utc;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

#[cfg(test)]
use sqlx::sqlite::SqliteRow;
#[cfg(test)]
mod changes;
mod recall;
#[cfg(test)]
mod review;
#[cfg(test)]
mod tests;

pub(crate) struct Memories<'a>(pub &'a SqlitePool);
fn now() -> i64 {
    Utc::now().timestamp()
}
fn db(_: sqlx::Error) -> AppErrorDto {
    AppErrorDto::new("ai.agent_memory_unavailable", "无法处理本地记忆").retryable()
}
fn fingerprint(scope: &str, key: &str) -> String {
    format!("{:x}", Sha256::digest(format!("{scope}\0{key}").as_bytes()))
}

async fn scope(conn: &mut SqliteConnection, thread: &str) -> AppResult<String> {
    let row=sqlx::query("SELECT g.id,g.directory_identity,g.project_directory FROM ai_chat_conversations c LEFT JOIN ai_chat_groups g ON g.id=c.group_id WHERE c.id=?")
        .bind(thread).fetch_one(conn).await.map_err(db)?;
    let Some(id) = row.get::<Option<String>, _>(0) else {
        return Ok(String::new());
    };
    let Some(directory) = row.get::<Option<String>, _>(2).filter(|directory| !directory.trim().is_empty()) else {
        return Ok(String::new());
    };
    let identity = row.get::<Option<String>, _>(1).unwrap_or(directory);
    Ok(project_scope(&id, &identity))
}

pub(crate) fn project_scope(id: &str, identity: &str) -> String {
    format!("{id}/{}", fingerprint(id, identity))
}

pub(crate) async fn active_scope(pool: &SqlitePool, thread: &str) -> AppResult<String> {
    let mut conn = pool.acquire().await.map_err(db)?;
    scope(&mut conn, thread).await
}
pub(crate) async fn enqueue(
    conn: &mut SqliteConnection,
    thread: &str,
    source: &str,
    reply: &str,
    model: &str,
    provider: &str,
) -> AppResult<bool> {
    let enabled: bool = sqlx::query_scalar("SELECT contribute FROM ai_memory_settings")
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    if !enabled {
        return Ok(false);
    }
    let key = scope(conn, thread).await?;
    let t = now();
    // Overflow rows contain only message references. Do not record or replay unconsented history.
    let change=sqlx::query("INSERT OR IGNORE INTO ai_memory_events(source,reply,scope,model,provider,state,due,created)
        SELECT ?,?,?,?,?,CASE WHEN (SELECT count(*) FROM ai_memory_events WHERE state IN ('pending','running'))>=2048 THEN 'deferred' ELSE 'pending' END,?,?
        WHERE EXISTS(SELECT 1 FROM ai_chat_messages WHERE id=? AND conversation_id=? AND role='user' AND is_context_compression=0 AND generation_kind='chat')")
        .bind(source).bind(reply).bind(key).bind(model).bind(provider).bind(t).bind(t).bind(source).bind(thread).execute(conn).await.map_err(db)?;
    Ok(change.rows_affected() == 1)
}
pub(crate) async fn steer(
    conn: &mut SqliteConnection,
    thread: &str,
    source: &str,
    reply: &str,
) -> AppResult<()> {
    if let Some((model,provider))=sqlx::query_as::<_,(String,String)>("SELECT model,provider FROM ai_memory_events WHERE reply=? AND state!='cancelled' ORDER BY seq LIMIT 1")
        .bind(reply).fetch_optional(&mut *conn).await.map_err(db)?{
        enqueue(conn,thread,source,reply,&model,&provider).await?;
    }
    Ok(())
}
impl Memories<'_> {
    pub async fn flags(&self) -> AppResult<(bool, bool)> {
        sqlx::query_as("SELECT recall,contribute FROM ai_memory_settings WHERE id=1")
            .fetch_one(self.0).await.map_err(db)
    }

    pub async fn file_view(&self) -> AppResult<(bool, i64, bool)> {
        sqlx::query_as("SELECT recall,file_revision,EXISTS(SELECT 1 FROM ai_memory_revoked_sources) FROM ai_memory_settings WHERE id=1")
            .fetch_one(self.0).await.map_err(db)
    }

    pub async fn refresh_files(&self, files: &MemoryFiles, force: bool) -> AppResult<()> {
        let (_, revision, _) = self.file_view().await?;
        if !force && files.revision() == Some(revision) { return Ok(()); }
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        files.refresh().await?;
        publish_revision(&mut tx, files).await?;
        tx.commit().await.map_err(db)
    }

    pub async fn file_commit(&self, files: &MemoryFiles, job: &Job, peers: Vec<Candidate>, judgment: Judgment, next: Option<i64>) -> AppResult<()> {
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let thread: Option<String> = sqlx::query_scalar("SELECT m.conversation_id FROM ai_memory_events e JOIN ai_chat_messages m ON m.id=e.source, ai_memory_settings s WHERE e.seq=? AND e.lease=? AND e.state='running' AND s.epoch=? AND s.contribute=1")
            .bind(job.seq).bind(&job.lease).bind(job.epoch).fetch_optional(&mut *tx).await.map_err(db)?;
        let thread = thread.ok_or_else(conflict)?;
        if !judgment.items.is_empty() && scope(&mut tx, &thread).await? != job.scope {
            return Err(conflict());
        }
        let through = sqlx::query_scalar("SELECT coalesce(max(seq),0) FROM ai_memory_events")
            .fetch_one(&mut *tx).await.map_err(db)?;
        let unfinished: Vec<String> = sqlx::query_scalar("SELECT cast(seq AS TEXT)||':'||cast(cursor AS TEXT) FROM ai_memory_events WHERE state IN ('pending','deferred','running','failed')")
            .fetch_all(&mut *tx).await.map_err(db)?;
        let results = files.commit(job, peers, judgment, through, unfinished).await?;
        publish_revision(&mut tx, files).await?;
        for (index, result) in results.into_iter().enumerate() {
            sqlx::query("INSERT INTO ai_memory_operations(event,part,item,result) VALUES(?,?,?,?)")
                .bind(job.seq).bind(job.cursor).bind(index as i64).bind(result).execute(&mut *tx).await.map_err(db)?;
        }
        sqlx::query("UPDATE ai_memory_events SET state=?,cursor=?,due=0,attempts=0,error=NULL,lease=NULL WHERE seq=?")
            .bind(if next.is_some() { "pending" } else { "done" }).bind(next.unwrap_or(job.cursor)).bind(job.seq)
            .execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)
    }

    pub async fn file_change(&self, files: &MemoryFiles, change: AiMemoryChange) -> AppResult<()> {
        if let AiMemoryChange::Configure { recall, contribute } = change {
            let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
            sqlx::query("UPDATE ai_memory_settings SET recall=?,contribute=?,epoch=epoch+1 WHERE id=1")
                .bind(recall).bind(contribute).execute(&mut *tx).await.map_err(db)?;
            if !contribute {
                sqlx::query("UPDATE ai_memory_events SET state='cancelled',lease=NULL WHERE state IN ('running','pending','deferred','failed')")
                    .execute(&mut *tx).await.map_err(db)?;
            }
            return tx.commit().await.map_err(db);
        }
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let through = sqlx::query_scalar("SELECT coalesce(max(seq),0) FROM ai_memory_events")
            .fetch_one(&mut *tx).await.map_err(db)?;
        files.change(change, through).await?;
        publish_revision(&mut tx, files).await?;
        sqlx::query("UPDATE ai_memory_settings SET epoch=epoch+1 WHERE id=1").execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)
    }

    pub async fn withdraw_files(&self, files: &MemoryFiles) -> AppResult<()> {
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let sources: Vec<String> = sqlx::query_scalar("SELECT source FROM ai_memory_revoked_sources")
            .fetch_all(&mut *tx).await.map_err(db)?;
        if !sources.is_empty() {
            files.withdraw(sources.into_iter().collect()).await?;
            publish_revision(&mut tx, files).await?;
            sqlx::query("DELETE FROM ai_memory_revoked_sources").execute(&mut *tx).await.map_err(db)?;
        }
        tx.commit().await.map_err(db)
    }

    pub async fn claim(&self) -> AppResult<Option<Job>> {
        let t = now();
        let lease = Uuid::new_v4().to_string();
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let row=sqlx::query("UPDATE ai_memory_events SET state='running',lease=?,due=? WHERE seq=(
           SELECT seq FROM ai_memory_events WHERE state IN ('pending','deferred','running') AND due<=?
           AND (SELECT contribute FROM ai_memory_settings)=1 AND NOT EXISTS(SELECT 1 FROM ai_memory_events WHERE state='running' AND due>?)
           ORDER BY seq LIMIT 1) RETURNING *").bind(&lease).bind(t+90).bind(t).bind(t).fetch_optional(&mut *tx).await.map_err(db)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db)?;
            return Ok(None);
        };
        let source: String = row.get("source");
        let data=sqlx::query("SELECT m.content,m.conversation_id,(SELECT epoch FROM ai_memory_settings) AS epoch,
         (SELECT substr(a.content,-512) FROM ai_chat_messages a WHERE a.conversation_id=m.conversation_id AND a.role='assistant' AND a.sequence<m.sequence AND a.status='completed' ORDER BY sequence DESC LIMIT 1) AS previous
         FROM ai_chat_messages m WHERE m.id=? AND role='user'").bind(&source).fetch_one(&mut *tx).await.map_err(db)?;
        let mut job = Job {
            seq: row.get("seq"),
            source,
            lease,
            model: row.get("model"),
            provider: row.get("provider"),
            scope: row.get("scope"),
            content: data.get("content"),
            previous: data
                .get::<Option<String>, _>("previous")
                .unwrap_or_default(),
            cursor: row.get("cursor"),
            attempts: row.get("attempts"),
            epoch: data.get("epoch"),
        };
        if scope(&mut tx, data.get("conversation_id")).await? != job.scope {
            job.content.clear();
        }
        tx.commit().await.map_err(db)?;
        Ok(Some(job))
    }
    pub async fn next_delay(&self) -> AppResult<Option<u64>> {
        let due:Option<i64>=sqlx::query_scalar("SELECT COALESCE((SELECT max(due) FROM ai_memory_events WHERE state='running'),min(due)) FROM ai_memory_events WHERE state IN ('pending','running','deferred') AND (SELECT contribute FROM ai_memory_settings)=1").fetch_one(self.0).await.map_err(db)?;
        Ok(due.map(|v| (v - now()).clamp(1, 90) as u64))
    }
    pub async fn fail(&self, j: &Job, error: &AppErrorDto) -> AppResult<()> {
        let busy = error.code == "ai.background_request_deferred";
        let retry = busy
            || ((error.retryable
                || error.code == "ai.agent_memory_conflict"
                || error.code == "ai.memory_invalid" && j.attempts == 0)
                && j.attempts < 3);
        let delay = if busy {
            5
        } else {
            match j.attempts {
                0 => 5,
                1 => 30,
                _ => 120,
            }
        };
        let delay = if error.code == "ai.rate_limited" {
            delay.max(
                error
                    .field
                    .as_deref()
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or_default()
                    .clamp(0, 86400),
            )
        } else {
            delay
        };
        sqlx::query("UPDATE ai_memory_events SET state=?,error=?,attempts=attempts+?,due=?,lease=NULL WHERE seq=? AND lease=?")
            .bind(if retry{"pending"}else{"failed"}).bind(&error.code).bind(i64::from(!busy)).bind(now()+delay).bind(j.seq).bind(&j.lease).execute(self.0).await.map_err(db)?;
        Ok(())
    }
    pub async fn release(&self, lease: &str) -> AppResult<()> {
        sqlx::query("UPDATE ai_memory_events SET state='pending',lease=NULL,due=0 WHERE lease=?")
            .bind(lease)
            .execute(self.0)
            .await
            .map_err(db)?;
        Ok(())
    }
    pub async fn record_cost(&self, input: u32, output: u32) -> AppResult<()> {
        sqlx::query("UPDATE ai_memory_settings SET requests=requests+1,input_tokens=input_tokens+?,output_tokens=output_tokens+?")
            .bind(input).bind(output).execute(self.0).await.map_err(db)?;
        Ok(())
    }
    pub async fn receipt(&self, source: &str) -> AppResult<Option<String>> {
        let rows=sqlx::query("SELECT e.state,o.result FROM ai_memory_events e LEFT JOIN ai_memory_operations o ON o.event=e.seq WHERE e.source=?")
            .bind(source).fetch_all(self.0).await.map_err(db)?;
        let Some(row) = rows.first() else {
            // Only explicit, standalone requests await a receipt. No job means
            // this message was never accepted for background processing.
            return Ok(Some("这条请求未保存。请在设置 → AI → 通用 → 长期记忆中开启「自动判断并保存」后重新提出。".into()));
        };
        let status = match row.get::<&str, _>(0) {
            "failed" => "记忆未保存，请重新提出这条请求。".into(),
            "cancelled" => "已取消记忆判断。".into(),
            "done" => {
                let actions: Vec<_> = rows
                    .iter()
                    .filter_map(|r| r.get::<Option<&str>, _>(1))
                    .collect();
                if actions.is_empty() {
                    "没有找到可保存或可修改的明确记忆。".to_string()
                } else {
                    actions.join("，") + "。"
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(status))
    }
    #[cfg(test)]
    pub async fn page(&self, offset: u32) -> AppResult<AiMemoryPage> {
        let settings=sqlx::query("SELECT *,
          (SELECT count(*) FROM ai_memory_events WHERE state IN ('pending','running','deferred')) pending,
          (SELECT count(*) FROM ai_memory_events WHERE state='failed') failed,
          (SELECT count(*) FROM ai_memory_entries) total FROM ai_memory_settings").fetch_one(self.0).await.map_err(db)?;
        let rows=sqlx::query("SELECT e.*,g.name AS project,
          (SELECT count(*) FROM ai_memory_evidence v WHERE v.entry=e.id AND v.cycle=e.cycle) AS evidence,
          (SELECT c.title FROM ai_memory_evidence v JOIN ai_chat_messages m ON m.id=v.source JOIN ai_chat_conversations c ON c.id=m.conversation_id WHERE v.entry=e.id AND v.cycle=e.cycle ORDER BY v.rowid DESC LIMIT 1) origin
          FROM ai_memory_entries e LEFT JOIN ai_chat_groups g ON g.id=substr(e.scope,1,instr(e.scope,'/')-1)
          ORDER BY e.updated DESC,e.rowid DESC LIMIT 10 OFFSET ?").bind(offset).fetch_all(self.0).await.map_err(db)?;
        let entries = rows
            .into_iter()
            .map(|r| AiMemoryEntry {
                id: r.get("id"),
                topic: r.get("topic"),
                rule: r.get("rule"),
                project: if r.get::<&str, _>("scope").is_empty() {
                    None
                } else {
                    Some(
                        r.get::<Option<String>, _>("project")
                            .unwrap_or_else(|| "原项目".into()),
                    )
                },
                revision: r.get("revision"),
                locked: r.get("locked"),
                state: r.get("state"),
                kind: r.get("kind"),
                evidence: r.get("evidence"),
                uses: r.get("uses"),
                origin: r.get("origin"),
                expires: r
                    .get::<Option<i64>, _>("expires")
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                    .map(|t| t.to_rfc3339()),
            })
            .collect();
        let count = |k: &str| settings.get::<i64, _>(k).clamp(0, u32::MAX as i64) as u32;
        Ok(AiMemoryPage {
            recall: settings.get("recall"),
            contribute: settings.get("contribute"),
            pending: count("pending"),
            failed: count("failed"),
            requests: count("requests"),
            input_tokens: count("input_tokens"),
            output_tokens: count("output_tokens"),
            total: count("total"),
            entries,
        })
    }
}

async fn publish_revision(conn: &mut SqliteConnection, files: &MemoryFiles) -> AppResult<()> {
    let revision = files.revision().ok_or_else(conflict)?;
    sqlx::query("UPDATE ai_memory_settings SET file_revision=? WHERE id=1 AND file_revision<>?")
        .bind(revision).bind(revision).execute(conn).await.map_err(db)?;
    Ok(())
}
