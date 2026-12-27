//! Child branches belong to the conversation and its original authorized directory scope.
//! SQLite is authoritative. Notifications only wake waiters to read durable state again.
use super::*;
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, sqlite::SqliteRow};
use std::time::Duration;
use tokio::sync::Notify;

static CHANGED: Notify = Notify::const_new();

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
enum Context {
    Fork,
    Isolated { refs: Option<Vec<String>> },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Assignment {
    name: String,
    role: String,
    prompt: String,
    description: String,
    context: Context,
    seed: String,
    parent_call_id: Option<String>,
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wait {
    ids: Vec<String>,
    after_seq: u64,
    timeout_ms: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct ListOptions {
    pending_only: bool,
}

struct Scope<'a> {
    thread: &'a str,
    task: Option<&'a str>,
}

// Persist message state and a fingerprint of the provider, never its configuration.
// The runtime rebinds credentials from the active session on every invocation.
fn valid_seed(seed: &str, context: &Context) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(seed) else {
        return false;
    };
    let Some(object) = data.as_object() else {
        return false;
    };
    if data["modelKey"].as_str().is_none_or(str::is_empty) {
        return false;
    }
    match context {
        Context::Fork => {
            data["mode"] == "fork"
                && data["history"].is_array()
                && object.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "mode"
                            | "modelKey"
                            | "system"
                            | "memory"
                            | "capabilities"
                            | "history"
                            | "loaded"
                            | "schemas"
                            | "skills"
                            | "todos"
                    )
                })
        }
        Context::Isolated { .. } => {
            data["mode"] == "isolated"
                && object
                    .keys()
                    .all(|k| matches!(k.as_str(), "mode" | "modelKey" | "tier"))
        }
    }
}

fn valid_checkpoint(checkpoint: &str, run: &str) -> bool {
    let Ok(data) = serde_json::from_str::<Value>(checkpoint) else {
        return false;
    };
    data["version"] == 1
        && data["runId"] == run
        && data["history"].is_array()
        && data.as_object().is_some_and(|object| {
            object.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "history"
                        | "version"
                        | "uncertain"
                        | "todos"
                        | "loaded"
                        | "schemas"
                        | "skills"
                        | "runId"
                )
            })
        })
}

fn problem(code: &str) -> Value {
    json!({"error":code})
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn handle(id: &str, thread: &str, run: &str, state: &str, seq: i64) -> Value {
    json!({"id":id,"parentId":thread,"runId":run,"state":state,"seq":seq})
}

fn visible(row: &SqliteRow, thread: &str) -> Value {
    let mut item = handle(
        row.get("branch_id"),
        thread,
        row.get("run_id"),
        row.get("state"),
        row.get("seq"),
    );
    for (key, col) in [
        ("parentCallId", "parent_call"),
        ("name", "name"),
        ("role", "role"),
        ("description", "summary"),
        ("result", "result"),
    ] {
        item[key] = json!(row.get::<Option<&str>, _>(col));
    }
    for key in ["ordinal", "generation", "seen"] {
        item[key] = json!(row.get::<i64, _>(key));
    }
    item["context"] = json!({"mode":row.get::<&str,_>("mode")});
    item["pendingMessages"] = json!(row.get::<i64, _>("pending_messages"));
    item["delivered"] = json!(row.get::<bool, _>("delivered"));
    item
}

impl AgentJournal {
    pub(crate) async fn subagent_lease(
        &self,
        parent_call_id: &str,
    ) -> AppResult<Option<(String, bool)>> {
        sqlx::query_as(
            "SELECT b.role,json_extract(b.context,'$.mode')='fork'
            FROM ai_subagent_runs r JOIN ai_subagent_branches b ON r.branch_id=b.id
            JOIN ai_subagent_authorized_tasks origin ON origin.task_id=b.task_id
            JOIN ai_agent_runs a ON a.task_id=r.lease_task AND a.thread_id=origin.thread_id
            JOIN ai_chat_messages m ON m.id=a.assistant_id AND m.conversation_id=a.thread_id
            WHERE r.lease_task=? AND a.thread_id=? AND r.attempt=a.attempts AND r.parent_call=?
            AND m.agent_task_id=a.task_id AND m.status='streaming' AND r.state='running'",
        )
        .bind(&self.task)
        .bind(&self.thread)
        .bind(parent_call_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| invalid())
    }

    pub(crate) async fn subagent(&self, action: &str, data: Value) -> AppResult<Value> {
        self.verify_owner(true).await?;
        Scope {
            thread: &self.thread,
            task: Some(&self.task),
        }
        .apply(&self.pool, action, data)
        .await
    }
}

pub(crate) async fn subagent_ui(
    pool: &SqlitePool,
    conversation_id: &str,
    action: &str,
    data: Value,
) -> AppResult<Value> {
    if !matches!(action, "list" | "followup" | "send" | "interrupt") {
        return Ok(problem("invalid_request"));
    }
    Scope {
        thread: conversation_id,
        task: None,
    }
    .apply(pool, action, data)
    .await
}

impl Scope<'_> {
    async fn apply(&self, pool: &SqlitePool, action: &str, data: Value) -> AppResult<Value> {
        if !data.is_object() {
            return Ok(problem("invalid_request"));
        }
        let output = match action {
            "wait" => {
                let Ok(wait) = serde_json::from_value::<Wait>(data) else {
                    return Ok(problem("invalid_request"));
                };
                self.wait(pool, wait).await
            }
            "list" => {
                let Ok(opts) = serde_json::from_value::<ListOptions>(data) else {
                    return Ok(problem("invalid_request"));
                };
                self.list(pool, None, opts.pending_only).await
            }
            "mail" => self.mail(pool, &data).await,
            _ => self.write(pool, action, &data).await,
        };
        output.app_error("ai.chat_write_failed", "子智能体存储操作失败")
    }

    // Hold no transaction or worker permit over a wait. Register before checking
    // the clock so a commit racing the read cannot lose its wakeup.
    async fn wait(&self, pool: &SqlitePool, wait: Wait) -> sqlx::Result<Value> {
        if wait.ids.is_empty() || wait.ids.iter().any(|id| id == self.thread) {
            return Ok(problem("invalid_request"));
        }
        let started = tokio::time::Instant::now();
        loop {
            let wake = CHANGED.notified();
            tokio::pin!(wake);
            wake.as_mut().enable();
            let mut result = self.list(pool, Some(&wait), false).await?;
            if result.get("error").is_some()
                || result["items"].as_array().is_some_and(|a| !a.is_empty())
            {
                result["timedOut"] = json!(false);
                return Ok(result);
            }
            if let Some(ms) = wait.timeout_ms {
                let left = Duration::from_millis(ms).saturating_sub(started.elapsed());
                if left.is_zero() || tokio::time::timeout(left, wake).await.is_err() {
                    result["timedOut"] = json!(true);
                    return Ok(result);
                }
            } else {
                wake.await;
            }
        }
    }

    async fn list(
        &self,
        pool: &SqlitePool,
        wait: Option<&Wait>,
        pending_only: bool,
    ) -> sqlx::Result<Value> {
        let mut tx = pool.begin().await?;
        let seq: i64 = sqlx::query_scalar("SELECT seq FROM ai_subagent_clock WHERE thread_id=?")
            .bind(self.thread)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(0);
        if let Some(wait) = wait {
            let missing: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM json_each(?) ids WHERE NOT EXISTS (
                SELECT 1 FROM ai_subagent_branches b JOIN ai_subagent_authorized_tasks a ON a.task_id=b.task_id
                WHERE b.id=ids.value AND a.thread_id=?))",
            )
            .bind(json!(wait.ids).to_string())
            .bind(self.thread)
            .fetch_one(&mut *tx)
            .await?;
            if missing {
                return Ok(problem("not_found"));
            }
            if wait.after_seq > seq as u64 {
                return Ok(problem("invalid_cursor"));
            }
        }
        let selected = wait.map(|w| json!(w.ids).to_string());
        let rows=sqlx::query(
            "SELECT r.branch_id,r.ordinal,r.run_id,r.seq,r.parent_call,r.generation,r.seen,r.state,
            r.result,r.delivered,b.name,b.role,json_extract(b.context,'$.mode') AS mode,
            (SELECT count(*) FROM ai_subagent_mail m WHERE m.run_id=r.run_id AND m.seq>r.seen) AS pending_messages,
            COALESCE(r.description,b.description) AS summary
            FROM ai_subagent_runs r JOIN ai_subagent_branches b ON b.id=r.branch_id
            JOIN ai_subagent_authorized_tasks a ON a.task_id=b.task_id WHERE a.thread_id=? AND (0=? OR EXISTS(
                SELECT 1 FROM ai_subagent_events e WHERE e.run_id=r.run_id AND e.seq>?))
            AND (? IS NULL OR r.branch_id IN (SELECT value FROM json_each(?)))
            AND (NOT ? OR r.delivered=0)
            ORDER BY r.seq,r.ordinal")
            .bind(self.thread).bind(wait.is_some()).bind(wait.map_or(0,|w|w.after_seq as i64))
            .bind(&selected).bind(&selected).bind(pending_only)
            .fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let items = rows
            .iter()
            .map(|r| visible(r, self.thread))
            .collect::<Vec<_>>();
        Ok(json!({"seq":seq,"items":items}))
    }

    async fn mail(&self, pool: &SqlitePool, d: &Value) -> sqlx::Result<Value> {
        let mut tx = pool.begin().await?;
        let row=sqlx::query("SELECT r.state,r.seen FROM ai_subagent_runs r JOIN ai_subagent_authorized_tasks a
            ON a.task_id=r.lease_task AND a.attempts=r.attempt
            WHERE a.thread_id=? AND r.lease_task=? AND r.branch_id=? AND r.run_id=? AND r.generation=?")
            .bind(self.thread).bind(self.task).bind(d["id"].as_str()).bind(d["runId"].as_str()).bind(d["generation"].as_i64())
            .fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            return Ok(problem("stale_lease"));
        };
        let seen = d["seen"].as_i64().unwrap_or(0).max(row.get("seen"));
        let rows=sqlx::query("SELECT seq,message_id,body FROM ai_subagent_mail WHERE run_id=? AND seq>? ORDER BY seq")
            .bind(d["runId"].as_str()).bind(seen).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        let messages=rows.iter().map(|r|json!({"messageId":r.get::<&str,_>("message_id"),"seq":r.get::<i64,_>("seq"),"text":r.get::<&str,_>("body")})).collect::<Vec<_>>();
        Ok(json!({"messages":messages,"state":row.get::<&str,_>("state")}))
    }

    async fn write(&self, pool: &SqlitePool, action: &str, d: &Value) -> sqlx::Result<Value> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some(owner)=sqlx::query("SELECT a.task_id,a.attempts,a.options FROM ai_agent_runs a
            JOIN ai_chat_messages m ON a.assistant_id=m.id AND a.thread_id=m.conversation_id
            WHERE a.thread_id=? AND (? IS NULL OR (a.task_id=? AND m.status='streaming' AND m.agent_task_id=a.task_id))
            ORDER BY a.rowid DESC LIMIT 1")
            .bind(self.thread).bind(self.task).bind(self.task).fetch_optional(&mut *tx).await?
        else { return Ok(problem("not_found")) };
        if action == "spawn" {
            let authorized: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM ai_subagent_authorized_tasks WHERE task_id=?)",
            )
            .bind(self.task)
            .fetch_one(&mut *tx)
            .await?;
            if !authorized {
                return Ok(problem("scope_changed"));
            }
        }
        let operation = matches!(action, "spawn" | "followup" | "interrupt" | "send");
        let op = d["operationId"].as_str().unwrap_or_default();
        let mut digest = String::new();
        if operation {
            if op.trim().is_empty() {
                return Ok(problem("invalid_request"));
            }
            digest = format!("{:x}", Sha256::digest(json!([action, d]).to_string()));
            if let Some(row) = sqlx::query(
                "SELECT receipt.digest,receipt.response,a.task_id AS scope
                FROM ai_subagent_receipts receipt
                JOIN ai_subagent_runs r ON r.run_id=receipt.run_id
                JOIN ai_subagent_branches b ON b.id=r.branch_id
                LEFT JOIN ai_subagent_authorized_tasks a ON a.task_id=b.task_id
                WHERE receipt.thread_id=? AND receipt.operation_id=?",
            )
            .bind(self.thread)
            .bind(op)
            .fetch_optional(&mut *tx)
            .await?
            {
                if row.get::<Option<&str>, _>("scope").is_none() {
                    return Ok(problem("not_found"));
                }
                return Ok(if row.get::<&str, _>("digest") == digest {
                    serde_json::from_str(row.get("response"))
                        .map_err(|e| sqlx::Error::Decode(Box::new(e)))?
                } else {
                    problem("operation_conflict")
                });
            }
        }
        let seq: i64 = sqlx::query_scalar(
            "INSERT INTO ai_subagent_clock(thread_id,seq) VALUES (?,1)
            ON CONFLICT(thread_id) DO UPDATE SET seq=seq+1 RETURNING seq",
        )
        .bind(self.thread)
        .fetch_one(&mut *tx)
        .await?;
        let response = self.transition(&mut tx, action, d, &owner, seq).await?;
        if response.get("error").is_some() || response["seq"] != seq {
            return Ok(response);
        }
        if operation {
            sqlx::query("INSERT INTO ai_subagent_receipts(thread_id,operation_id,digest,run_id,response) VALUES (?,?,?,?,?)")
                .bind(self.thread).bind(op).bind(digest).bind(response["runId"].as_str()).bind(response.to_string())
                .execute(&mut *tx).await?;
        }
        let bytes = d
            .as_object()
            .into_iter()
            .flat_map(|o| o.values())
            .filter_map(Value::as_str)
            .map(str::len)
            .sum::<usize>() as i64;
        sqlx::query("UPDATE ai_agent_runs SET charged_bytes=charged_bytes+? WHERE task_id=?")
            .bind(bytes)
            .bind(owner.get::<&str, _>("task_id"))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        CHANGED.notify_waiters();
        Ok(response)
    }

    async fn transition(
        &self,
        db: &mut SqliteConnection,
        action: &str,
        d: &Value,
        owner: &SqliteRow,
        seq: i64,
    ) -> sqlx::Result<Value> {
        let task: &str = owner.get("task_id");
        let attempt: i64 = owner.get("attempts");
        let options: Value = serde_json::from_str(owner.get("options"))
            .map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
        let limit = options["runtime_parameters"]["MAX_SUBAGENTS"].as_u64();
        if limit == Some(0) && matches!(action, "spawn" | "claim" | "followup") {
            return Ok(problem("delegation_disabled"));
        }
        if action == "spawn" {
            let Ok(spec) = Assignment::deserialize(d) else {
                return Ok(problem("invalid_request"));
            };
            if [
                spec.name.as_str(),
                spec.description.as_str(),
                spec.prompt.as_str(),
                spec.operation_id.as_str(),
                spec.seed.as_str(),
            ]
            .iter()
            .any(|v| v.trim().is_empty())
                || !matches!(
                    spec.role.as_str(),
                    "researcher" | "context-reader" | "verifier" | "general-purpose"
                )
                || !valid_seed(&spec.seed, &spec.context)
                || matches!(spec.context,Context::Isolated{refs:Some(ref refs)} if refs.iter().any(|v|v.trim().is_empty()))
            {
                return Ok(problem("invalid_request"));
            }
            if let Some(limit) = limit {
                let count:i64=sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM ai_subagent_branches WHERE task_id=?)
                    + (SELECT COUNT(*) FROM ai_agent_jobs WHERE task_id=? AND json_extract(spec,'$.kind')<>'hostCommand')")
                    .bind(task).bind(task).fetch_one(&mut *db).await?;
                if count as u64 >= limit {
                    return Ok(problem("delegation_limit"));
                }
            }
            let id = new_id();
            let run = new_id();
            sqlx::query(
                "INSERT INTO ai_subagent_branches(id,task_id,name,description,role,context,seed)
                VALUES (?,?,?,?,?,?,?)",
            )
            .bind(&id)
            .bind(task)
            .bind(spec.name)
            .bind(spec.description)
            .bind(spec.role)
            .bind(d["context"].to_string())
            .bind(spec.seed)
            .execute(&mut *db)
            .await?;
            sqlx::query("INSERT INTO ai_subagent_runs(run_id,branch_id,ordinal,state,prompt,seq,parent_call)
                VALUES(?,?,1,'queued',?,?,?)")
                .bind(&run).bind(&id).bind(spec.prompt).bind(seq).bind(spec.parent_call_id)
                .execute(&mut *db).await?;
            return Ok(handle(&id, self.thread, &run, "queued", seq));
        }
        let Some(id) = d["id"].as_str() else {
            return Ok(problem("invalid_request"));
        };
        let Some(branch) = sqlx::query(
            "SELECT b.role,b.name,b.context,b.description,a.options FROM ai_subagent_branches b
            JOIN ai_subagent_authorized_tasks a ON a.task_id=b.task_id WHERE b.id=? AND a.thread_id=?",
        )
        .bind(id)
        .bind(self.thread)
        .fetch_optional(&mut *db)
        .await?
        else {
            return Ok(problem("not_found"));
        };
        let original: Value = serde_json::from_str(branch.get("options"))
            .map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
        if (original["directories"] != options["directories"]
            || original["group"] != options["group"])
            && !matches!(action, "interrupt" | "settle")
        {
            return Ok(problem("scope_changed"));
        }
        if action == "followup" {
            let Some(prompt) = d["prompt"].as_str().filter(|s| !s.trim().is_empty()) else {
                return Ok(problem("invalid_request"));
            };
            let run = new_id();
            sqlx::query("UPDATE ai_subagent_runs SET state='queued',seq=? WHERE branch_id=? AND state='paused'")
                .bind(seq).bind(id).execute(&mut *db).await?;
            sqlx::query("INSERT INTO ai_subagent_runs(run_id,branch_id,ordinal,state,prompt,description,seq,parent_call)
                SELECT ?,?,max(ordinal)+1,'queued',?,?,?,? FROM ai_subagent_runs WHERE branch_id=?")
                .bind(&run).bind(id).bind(prompt).bind(d["description"].as_str()).bind(seq)
                .bind(d["parentCallId"].as_str()).bind(id).execute(&mut *db).await?;
            return Ok(handle(id, self.thread, &run, "queued", seq));
        }
        let Some(run) = d["runId"].as_str() else {
            return Ok(problem("invalid_request"));
        };
        let Some(row) =
            sqlx::query("SELECT state,seq,generation,lease_task,attempt,ordinal,parent_call,prompt,description,seen,delivered FROM ai_subagent_runs WHERE run_id=? AND branch_id=?")
                .bind(run)
                .bind(id)
                .fetch_optional(&mut *db)
                .await?
        else {
            return Ok(problem("not_found"));
        };
        let state: &str = row.get("state");
        let old = || handle(id, self.thread, run, state, row.get("seq"));
        let generation: i64 = row.get("generation");
        let current = row.get::<Option<&str>, _>("lease_task") == Some(task)
            && row.get::<Option<i64>, _>("attempt") == Some(attempt);
        let ordinal: i64 = row.get("ordinal");
        match action {
            "send" => {
                if !matches!(state, "running" | "queued") {
                    return Ok(problem("run_closed"));
                }
                let Some(text) = d["text"].as_str().filter(|s| !s.trim().is_empty()) else {
                    return Ok(problem("invalid_request"));
                };
                let mail = new_id();
                sqlx::query(
                    "INSERT INTO ai_subagent_mail(run_id,seq,message_id,body) VALUES(?,?,?,?)",
                )
                .bind(run)
                .bind(seq)
                .bind(&mail)
                .bind(text)
                .execute(&mut *db)
                .await?;
                sqlx::query("UPDATE ai_subagent_runs SET seq=? WHERE run_id=?")
                    .bind(seq)
                    .bind(run)
                    .execute(&mut *db)
                    .await?;
                let mut response = handle(id, self.thread, run, state, seq);
                response["messageId"] = json!(mail);
                response["delivery"] = json!("accepted");
                Ok(response)
            }
            "claim" => {
                let Some(parent) = d["parentCallId"].as_str().filter(|s| !s.trim().is_empty())
                else {
                    return Ok(problem("invalid_request"));
                };
                let recorded = row.get::<Option<&str>, _>("parent_call");
                if recorded.is_some_and(|v| v != parent) {
                    return Ok(problem("operation_conflict"));
                }
                let replay = current && recorded == Some(parent);
                if !matches!(state, "running" | "queued" | "cancelling") {
                    return Ok(problem("run_closed"));
                }
                if !replay {
                    let collision: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM ai_subagent_runs
                        WHERE lease_task=? AND attempt=? AND parent_call=? AND run_id<>?)",
                    )
                    .bind(task)
                    .bind(attempt)
                    .bind(parent)
                    .bind(run)
                    .fetch_one(&mut *db)
                    .await?;
                    if collision {
                        return Ok(problem("operation_conflict"));
                    }
                    let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ai_subagent_runs r
                        WHERE r.branch_id=? AND r.ordinal<? AND r.state IN ('queued','running','cancelling','paused'))
                        OR EXISTS(SELECT 1 FROM ai_agent_runs a JOIN ai_chat_messages m ON a.assistant_id=m.id
                        WHERE a.task_id=? AND a.attempts=? AND m.agent_task_id=a.task_id AND m.status='streaming')")
                        .bind(id).bind(ordinal).bind(row.get::<Option<&str>,_>("lease_task"))
                        .bind(row.get::<Option<i64>,_>("attempt")).fetch_one(&mut *db).await?;
                    if blocked {
                        return Ok(problem("busy"));
                    }
                    sqlx::query("UPDATE ai_subagent_runs SET state=CASE WHEN state='cancelling' THEN 'cancelling' ELSE 'running' END,
                        lease_task=?,attempt=?,generation=generation+1,parent_call=?,seq=? WHERE run_id=?")
                        .bind(task).bind(attempt).bind(parent).bind(seq).bind(run).execute(&mut *db).await?;
                }
                let mut out = if replay {
                    old()
                } else {
                    handle(
                        id,
                        self.thread,
                        run,
                        if state == "cancelling" {
                            "cancelling"
                        } else {
                            "running"
                        },
                        seq,
                    )
                };
                out["generation"] = json!(generation + i64::from(!replay));
                out["seen"] = json!(row.get::<i64, _>("seen"));
                out["ordinal"] = json!(ordinal);
                out["prompt"] = json!(row.get::<&str, _>("prompt"));
                out["description"] = json!(
                    row.get::<Option<&str>, _>("description")
                        .unwrap_or_else(|| branch.get("description"))
                );
                out["name"] = json!(branch.get::<&str, _>("name"));
                out["role"] = json!(branch.get::<&str, _>("role"));
                out["context"] = serde_json::from_str(branch.get("context"))
                    .map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
                out["seed"] = json!(
                    sqlx::query_scalar::<_, String>(
                        "SELECT seed FROM ai_subagent_branches WHERE id=?"
                    )
                    .bind(id)
                    .fetch_one(&mut *db)
                    .await?
                );
                out["checkpoint"]=json!(sqlx::query_scalar::<_,String>("SELECT checkpoint FROM ai_subagent_runs
                    WHERE branch_id=? AND ordinal<=? AND checkpoint IS NOT NULL ORDER BY ordinal DESC LIMIT 1")
                    .bind(id).bind(ordinal).fetch_optional(&mut *db).await?);
                Ok(out)
            }
            "ack" => {
                if !matches!(state, "succeeded" | "failed" | "interrupted") {
                    return Ok(problem("busy"));
                }
                if row.get::<bool, _>("delivered") {
                    return Ok(old());
                }
                sqlx::query("UPDATE ai_subagent_runs SET delivered=1,seq=? WHERE run_id=?")
                    .bind(seq)
                    .bind(run)
                    .execute(&mut *db)
                    .await?;
                Ok(handle(id, self.thread, run, state, seq))
            }
            "interrupt" => {
                let next = match state {
                    "running" => "cancelling",
                    "queued" | "paused" => "interrupted",
                    _ => return Ok(old()),
                };
                sqlx::query("UPDATE ai_subagent_runs SET state=?,seq=? WHERE run_id=?")
                    .bind(next)
                    .bind(seq)
                    .bind(run)
                    .execute(&mut *db)
                    .await?;
                if next == "interrupted" {
                    pause_successors(db, id, ordinal, seq).await?;
                }
                Ok(handle(id, self.thread, run, next, seq))
            }
            "save" | "settle" => {
                if !current || d["generation"].as_i64() != Some(generation) {
                    return Ok(problem("stale_lease"));
                }
                let checkpoint = d["checkpoint"].as_str();
                if checkpoint.is_some_and(|value| !valid_checkpoint(value, run)) {
                    return Ok(problem("invalid_request"));
                }
                let previous = row.get::<i64, _>("seen");
                let Some(seen) = d["seen"].as_i64().filter(|s| *s >= previous) else {
                    return Ok(problem("invalid_request"));
                };
                let latest: i64 = sqlx::query_scalar(
                    "SELECT coalesce(max(seq),0) FROM ai_subagent_mail WHERE run_id=?",
                )
                .bind(run)
                .fetch_one(&mut *db)
                .await?;
                if seen != previous && seen != latest {
                    let acknowledged: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM ai_subagent_mail WHERE run_id=? AND seq=?)",
                    )
                    .bind(run)
                    .bind(seen)
                    .fetch_one(&mut *db)
                    .await?;
                    if !acknowledged {
                        return Ok(problem("invalid_request"));
                    }
                }
                if seen > latest {
                    return Ok(problem("invalid_request"));
                }
                if action == "save" {
                    if checkpoint.is_none() || state != "running" {
                        return Ok(problem("run_closed"));
                    }
                    sqlx::query(
                        "UPDATE ai_subagent_runs SET checkpoint=?,seq=CASE WHEN seen<>? THEN ? ELSE seq END,seen=? WHERE run_id=?",
                    )
                    .bind(checkpoint)
                    .bind(seen)
                    .bind(seq)
                    .bind(seen)
                    .bind(run)
                    .execute(&mut *db)
                    .await?;
                    return Ok(handle(id, self.thread, run, state, seq));
                }
                let Some(next) = d["state"]
                    .as_str()
                    .filter(|s| matches!(*s, "succeeded" | "failed" | "interrupted"))
                else {
                    return Ok(problem("invalid_request"));
                };
                if state == next {
                    return Ok(old());
                }
                if state == "cancelling" && next != "interrupted" {
                    return Ok(problem("cancelling"));
                }
                if !matches!(state, "running" | "cancelling") {
                    return Ok(problem("run_closed"));
                }
                if next == "succeeded" && latest != seen {
                    return Ok(json!({"state":"mail_pending"}));
                }
                sqlx::query("UPDATE ai_subagent_runs SET state=?,seq=?,seen=?,result=?,checkpoint=coalesce(?,checkpoint) WHERE run_id=?")
                    .bind(next).bind(seq).bind(seen).bind(d["result"].as_str()).bind(checkpoint).bind(run).execute(&mut *db).await?;
                if next != "succeeded" {
                    pause_successors(db, id, ordinal, seq).await?;
                }
                Ok(handle(id, self.thread, run, next, seq))
            }
            _ => Ok(problem("invalid_request")),
        }
    }
}

async fn pause_successors(
    db: &mut SqliteConnection,
    id: &str,
    ordinal: i64,
    seq: i64,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE ai_subagent_runs SET state='paused',seq=? WHERE branch_id=? AND ordinal>? AND state='queued'")
        .bind(seq).bind(id).bind(ordinal).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn fixture() -> AgentJournal {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE ai_chat_conversations(id TEXT PRIMARY KEY,group_id TEXT,additional_directory TEXT,additional_directory_identity TEXT);
            CREATE TABLE ai_chat_groups(id TEXT PRIMARY KEY,project_directory TEXT,directory_identity TEXT,remote_project TEXT);
            CREATE TABLE ai_agent_runs(task_id TEXT PRIMARY KEY, thread_id TEXT, assistant_id TEXT,
                attempts INTEGER, options TEXT, charged_bytes INTEGER DEFAULT 0);
            CREATE TABLE ai_chat_messages(id TEXT PRIMARY KEY,conversation_id TEXT,status TEXT,agent_task_id TEXT);
            CREATE TABLE ai_agent_jobs(task_id TEXT, spec TEXT);
            INSERT INTO ai_chat_conversations(id) VALUES('thread'),('other');
            INSERT INTO ai_chat_messages VALUES('a','thread','streaming','t'),('b','other','streaming','u');
            INSERT INTO ai_agent_runs VALUES('t','thread','a',1,'{}',0),('u','other','b',1,'{}',0);")
            .execute(&pool).await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations/0057_ai_subagents.sql"))
            .execute(&pool)
            .await
            .unwrap();
        AgentJournal::new(&pool, "thread", "t")
    }

    fn assignment() -> Value {
        json!({"operationId":"op","name":"核对进程","description":"验证释放","role":"verifier","prompt":"hidden",
            "context":{"mode":"fork"},"seed":json!({"mode":"fork","modelKey":"sealed","history":[]}).to_string()})
    }

    async fn create(store: &AgentJournal) -> Value {
        let first = store.subagent("spawn", assignment()).await.unwrap();
        assert_eq!(first["state"], "queued", "{first}");
        let claim = json!({"id":first["id"],"runId":first["runId"],"parentCallId":"parent"});
        let lease = store.subagent("claim", claim.clone()).await.unwrap();
        assert_eq!(lease["state"], "running", "{lease}");
        assert_eq!(lease, store.subagent("claim", claim).await.unwrap());
        assert_eq!(lease["seed"], assignment()["seed"]);
        lease
    }

    #[tokio::test]
    async fn subagent_scope_and_idempotence() {
        let store = fixture().await;
        let lease = create(&store).await;
        let repeated = store.subagent("spawn", assignment()).await.unwrap();
        assert_eq!(lease["id"], repeated["id"]);
        let mut diff = assignment();
        diff["prompt"] = json!("other");
        assert_eq!(
            store.subagent("spawn", diff).await.unwrap()["error"],
            "operation_conflict"
        );
        let other = AgentJournal::new(&store.pool, "other", "u");
        assert_eq!(
            other.subagent("list", json!({})).await.unwrap()["items"],
            json!([])
        );
        let interrupt = json!({"id":lease["id"],"runId":lease["runId"],"operationId":"stop"});
        assert_eq!(
            other.subagent("interrupt", interrupt).await.unwrap()["error"],
            "not_found"
        );
        let list = store.subagent("list", json!({})).await.unwrap();
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert!(!list.to_string().contains("hidden"));
        assert!(!list.to_string().contains("sealed"));
        assert_eq!(
            store.subagent_lease("parent").await.unwrap(),
            Some(("verifier".into(), true))
        );
        assert!(other.subagent_lease("parent").await.unwrap().is_none());
        sqlx::query("UPDATE ai_chat_conversations SET group_id='changed' WHERE id='thread'")
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(
            subagent_ui(&store.pool, "thread", "list", json!({}))
                .await
                .unwrap()["items"],
            json!([])
        );
        assert!(store.subagent_lease("parent").await.unwrap().is_none());
        assert_eq!(
            store
                .subagent(
                    "followup",
                    json!({"id":lease["id"],"prompt":"again","operationId":"new"})
                )
                .await
                .unwrap()["error"],
            "not_found"
        );
    }

    #[tokio::test]
    async fn subagent_mail_fences_settlement_and_wakes_wait() {
        let store = fixture().await;
        let lease = create(&store).await;
        let after = json!({"ids":[lease["id"]],"afterSeq":lease["seq"],"timeoutMs":2000});
        let (wait, send) = tokio::join!(
            store.subagent("wait", after),
            subagent_ui(
                &store.pool,
                "thread",
                "send",
                json!({"id":lease["id"],"runId":lease["runId"],"operationId":"send","text":"include tray"})
            )
        );
        let send = send.unwrap();
        let wait = wait.unwrap();
        assert_eq!(wait["timedOut"], false);
        assert_eq!(wait["items"][0]["pendingMessages"], 1);
        assert_eq!(wait["seq"], send["seq"]);
        let mut finish = json!({"id":lease["id"],"runId":lease["runId"],"generation":lease["generation"],"state":"succeeded","seen":0,"result":"OK","checkpoint":json!({"version":1,"runId":lease["runId"],"history":[]}).to_string()});
        assert_eq!(
            store.subagent("settle", finish.clone()).await.unwrap()["state"],
            "mail_pending"
        );
        let messages = store.subagent("mail", finish.clone()).await.unwrap();
        assert_eq!(messages["messages"][0]["text"], "include tray");
        finish["seen"] = send["seq"].clone();
        let done = store.subagent("settle", finish).await.unwrap();
        assert_eq!(done["state"], "succeeded");
        let pending = json!({"pendingOnly":true});
        let unread = store.subagent("list", pending.clone()).await.unwrap();
        assert_eq!(unread["items"][0]["pendingMessages"], 0);
        assert_eq!(unread["items"][0]["result"], "OK");
        store
            .subagent("ack", json!({"id":lease["id"],"runId":lease["runId"]}))
            .await
            .unwrap();
        assert_eq!(
            store.subagent("list", pending).await.unwrap()["items"],
            json!([])
        );
        let done = store.subagent("list", json!({})).await.unwrap();
        assert_eq!(done["items"][0]["delivered"], true);
        let late =
            json!({"id":lease["id"],"runId":lease["runId"],"operationId":"late","text":"more"});
        assert_eq!(
            store.subagent("send", late).await.unwrap()["error"],
            "run_closed"
        );
        let poll = store
            .subagent(
                "wait",
                json!({"ids":[lease["id"]],"afterSeq":done["seq"],"timeoutMs":0}),
            )
            .await
            .unwrap();
        assert_eq!(poll["timedOut"], true);
    }

    #[tokio::test]
    async fn subagent_continuation_after_recovery_uses_last_checkpoint() {
        let store = fixture().await;
        let lease = create(&store).await;
        let next = store
            .subagent(
                "followup",
                json!({"id":lease["id"],"operationId":"f","prompt":"again"}),
            )
            .await
            .unwrap();
        let second = json!({"id":lease["id"],"runId":next["runId"],"parentCallId":"second"});
        assert_eq!(
            store.subagent("claim", second.clone()).await.unwrap()["error"],
            "busy"
        );
        let mut current = json!({"id":lease["id"],"runId":lease["runId"],"parentCallId":"parent","generation":lease["generation"],"checkpoint":json!({"version":1,"runId":lease["runId"],"history":["first"]}).to_string(),"seen":0});
        store.subagent("save", current.clone()).await.unwrap();
        sqlx::query("UPDATE ai_agent_runs SET attempts=attempts+1 WHERE task_id='t'")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store.subagent_lease("parent").await.unwrap().is_none());
        let resumed = store.subagent("claim", current.clone()).await.unwrap();
        assert_eq!(resumed["checkpoint"], current["checkpoint"]);
        assert_eq!(
            store.subagent("save", current.clone()).await.unwrap()["error"],
            "stale_lease"
        );
        current["generation"] = resumed["generation"].clone();
        current["state"] = json!("succeeded");
        current["checkpoint"] =
            json!(json!({"version":1,"runId":lease["runId"],"history":["last"]}).to_string());
        current["result"] = json!("verified");
        assert_eq!(
            store.subagent("settle", current).await.unwrap()["state"],
            "succeeded"
        );
        sqlx::raw_sql(
            "UPDATE ai_chat_messages SET status='completed' WHERE id='a';
            INSERT INTO ai_chat_messages VALUES ('c','thread','streaming','new');
            INSERT INTO ai_agent_runs VALUES('new','thread','c',1,'{}',0);",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        let new = AgentJournal::new(&store.pool, "thread", "new");
        let continuation = new.subagent("claim", second).await.unwrap();
        assert!(
            continuation["checkpoint"]
                .as_str()
                .unwrap()
                .contains("last")
        );
        assert_eq!(continuation["generation"], 1);
        assert_eq!(continuation["id"], lease["id"]);
        assert_eq!(continuation["prompt"], "again");
        let old_cancel = json!({"id":lease["id"],"runId":lease["runId"],"operationId":"again"});
        assert_eq!(
            new.subagent("interrupt", old_cancel).await.unwrap()["state"],
            "succeeded"
        );
        assert!(new.subagent_lease("second").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn subagent_cancellation_pauses_queue_and_does_not_touch_siblings() {
        let store = fixture().await;
        let lease = create(&store).await;
        let mut other = assignment();
        other["operationId"] = json!("other");
        let peer = store.subagent("spawn", other).await.unwrap();
        let peer_claim = json!({"id":peer["id"],"runId":peer["runId"],"parentCallId":"peer"});
        let sibling = store.subagent("claim", peer_claim).await.unwrap();
        assert_eq!(sibling["state"], "running");
        let follow = json!({"id":lease["id"],"operationId":"f","prompt":"again"});
        let queued = store.subagent("followup", follow.clone()).await.unwrap();
        assert_eq!(store.subagent("followup", follow).await.unwrap(), queued);
        let stop = json!({"id":lease["id"],"runId":lease["runId"],"operationId":"cancel"});
        let (first, second) = tokio::join!(
            store.subagent("interrupt", stop.clone()),
            store.subagent("interrupt", stop)
        );
        let first = first.unwrap();
        assert_eq!(first, second.unwrap());
        assert_eq!(first["state"], "cancelling");
        assert!(store.subagent_lease("parent").await.unwrap().is_none());
        assert!(store.subagent_lease("peer").await.unwrap().is_some());
        let mut finish = json!({"id":lease["id"],"runId":lease["runId"],"generation":1,"seen":0,"state":"succeeded","result":"race"});
        assert_eq!(
            store.subagent("settle", finish.clone()).await.unwrap()["error"],
            "cancelling"
        );
        finish["state"] = json!("interrupted");
        let interrupted = store.subagent("settle", finish).await.unwrap();
        assert_eq!(interrupted["state"], "interrupted");
        let view = store.subagent("list", json!({})).await.unwrap();
        let items = view["items"].as_array().unwrap();
        assert!(
            items
                .iter()
                .any(|v| v["runId"] == queued["runId"] && v["state"] == "paused")
        );
        assert!(
            items
                .iter()
                .any(|v| v["runId"] == sibling["runId"] && v["state"] == "running")
        );
        let ack = json!({"id":lease["id"],"runId":lease["runId"]});
        let a = store.subagent("ack", ack.clone()).await.unwrap();
        assert_eq!(a, store.subagent("ack", ack).await.unwrap());
        let added = json!({"id":lease["id"],"operationId":"resume","prompt":"continue"});
        store.subagent("followup", added).await.unwrap();
        let claim = json!({"id":lease["id"],"runId":queued["runId"],"parentCallId":"continued"});
        assert_eq!(
            store.subagent("claim", claim).await.unwrap()["state"],
            "running"
        );
    }

    #[tokio::test]
    async fn subagent_credential_envelope_and_delegation_limit() {
        let store = fixture().await;
        let mut bad = assignment();
        bad["seed"] = json!(
            json!({"mode":"fork","history":[],"modelKey":"hash","apiKey":"invalid"}).to_string()
        );
        assert_eq!(
            store.subagent("spawn", bad).await.unwrap()["error"],
            "invalid_request"
        );
        let opts = |n| json!({"runtime_parameters":{"MAX_SUBAGENTS":n}}).to_string();
        sqlx::query("UPDATE ai_agent_runs SET options=? WHERE task_id='t'")
            .bind(opts(0))
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(
            store.subagent("spawn", assignment()).await.unwrap()["error"],
            "delegation_disabled"
        );
        sqlx::query("UPDATE ai_agent_runs SET options=? WHERE task_id='t'")
            .bind(opts(1))
            .execute(&store.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO ai_agent_jobs VALUES('t','{\"kind\":\"command\"}')")
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(
            store.subagent("spawn", assignment()).await.unwrap()["error"],
            "delegation_limit"
        );
        sqlx::query("UPDATE ai_agent_runs SET options=? WHERE task_id='t'")
            .bind(opts(2))
            .execute(&store.pool)
            .await
            .unwrap();
        let lease = create(&store).await;
        let mut bad = assignment();
        bad["operationId"] = json!("forged");
        bad["parentId"] = lease["id"].clone();
        assert_eq!(
            store.subagent("spawn", bad).await.unwrap()["error"],
            "invalid_request"
        );
        let save = json!({"id":lease["id"],"runId":lease["runId"],"generation":1,"seen":0,
            "checkpoint":json!({"version":1,"runId":"other","history":[]}).to_string()});
        assert_eq!(
            store.subagent("save", save).await.unwrap()["error"],
            "invalid_request"
        );
        let wait = json!({"ids":[lease["id"]],"afterSeq":0,"timeoutMs":0});
        assert_eq!(
            store.subagent("wait", wait).await.unwrap()["items"][0]["state"],
            "running"
        );
        let forged = json!({"ids":["other"],"afterSeq":0,"timeoutMs":0});
        assert_eq!(
            store.subagent("wait", forged).await.unwrap()["error"],
            "not_found"
        );
    }
}
