pub(crate) mod context_files;
mod evidence;
mod images;
mod jobs;
mod steering;
mod subagents;
use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::modules::ai::{
    agent::AgentTodo,
    agent_reply_ui::{AgentReplySurface, MAX_REPLY_SURFACE_BYTES, MAX_REPLY_SURFACES, basic_surfaces},
    chat::AgentCommandPermission,
    domain::ExtraBodySelection,
};
use crate::modules::mcp_plugins::MAX_TOOL_ARGUMENT_BYTES;
pub(crate) use evidence::EvidenceTarget;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Row, SqlitePool};
pub(crate) use subagents::subagent_ui;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge: Option<crate::modules::knowledge::retrieval::PreparedKnowledgeSearch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<crate::modules::ai::domain::GenerationDefaults>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_parameters: Option<std::collections::BTreeMap<String, u32>>,
    #[serde(default)]
    pub steering_closed: bool,
    pub model: String,
    pub group: Option<String>,
    #[serde(default)]
    pub directories: Option<RunDirectories>,
    pub trace_order: Option<String>,
    #[serde(default)]
    pub recover_tool_traces: bool,
    pub plugins: Vec<String>,
    pub selections: Vec<ExtraBodySelection>,
    #[serde(default, skip_serializing_if = "is_default_command_permission")]
    pub command_permission: AgentCommandPermission,
}

fn is_default_command_permission(value: &AgentCommandPermission) -> bool {
    *value == AgentCommandPermission::default()
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct RunDirectories {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_project: Option<crate::modules::terminal_connections::RemoteProjectBinding>,
    pub project: Option<super::ai_scope_repository::BoundDirectory>,
    pub additional: Option<super::ai_scope_repository::BoundDirectory>,
}

#[derive(Clone)]
pub(crate) struct AgentJournal {
    team_priors: Vec<String>,
    pool: SqlitePool,
    pub task: String,
    pub thread: String,
}

mod team_receipts;
mod work_chunks;

type Packed = (String, String);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum StorageRequest {
    Subagent {
        action: String,
        data: Value,
    },
    Background {
        action: String,
        active: Option<String>,
        handle: Option<String>,
        data: Option<Value>,
    },
    MemorySnapshot,
    DirectoryRules,
    MemorySearch { query: String, offset: usize },
    MemoryRead { id: String },
    PublishSurface { call: String, surface: Value },
    Steering {
        seen: u32,
        finish: bool,
    },
    PutEvidence {
        call: String,
        #[serde(skip)]
        content: String,
    },
    ReadEvidence {
        source: uuid::Uuid,
        call: String,
        offset: u32,
        limit: u32,
        target: Option<EvidenceTarget>,
        active: Option<String>,
    },
    Admit {
        kind: StepKind,
    },
    Get {
        id: Option<String>,
    },
    Put {
        id: String,
        parent: Option<String>,
        data: Packed,
        todos: Option<Value>,
    },
    Writes {
        id: String,
        task: String,
        path: String,
        rows: Vec<(i32, String, Packed)>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StepKind {
    Model,
    Tool,
}

pub(crate) struct StorageCommit {
    pub reply: Value,
    pub todos: Option<Vec<AgentTodo>>,
}

fn uncertain_operation() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_operation_uncertain",
        "上次工具调用的结果待核对，已停止重复执行",
    )
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new("ai.agent_checkpoint_invalid", "Agent 检查点版本或内容无效")
}

fn checkpoint_id(id: &str) -> AppResult<()> {
    uuid::Uuid::parse_str(id).map(|_| ()).map_err(|_| invalid())
}

impl AgentJournal {

    pub fn new(pool: &SqlitePool, thread: &str, task: &str) -> Self {
        Self {
            team_priors: Vec::new(),
            pool: pool.clone(),
            task: task.into(),
            thread: thread.into(),
        }
    }

    pub(crate) async fn verify_owner(&self, writing: bool) -> AppResult<()> {
        let allowed: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM ai_agent_runs r
                JOIN ai_chat_messages m ON m.id = r.assistant_id
                WHERE r.task_id = ? AND r.thread_id = ? AND m.conversation_id = r.thread_id
                  AND (? = 0 OR (m.agent_task_id = r.task_id AND m.status = 'streaming'))
            )",
        )
        .bind(&self.task)
        .bind(&self.thread)
        .bind(writing)
        .fetch_one(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法核对任务归属")?;
        if !allowed {
            return Err(AppErrorDto::new(
                "ai.agent_task_mismatch",
                "任务与当前会话或轮次不匹配",
            ));
        }
        Ok(())
    }

    pub(super) async fn reserve_bytes(
        &self,
        tx: &mut sqlx::SqliteConnection,
        bytes: usize,
    ) -> AppResult<()> {
        // Accounting only. Historical write volume must not reject a new checkpoint.
        let bytes = i64::try_from(bytes.saturating_add(256)).map_err(|_| invalid())?;
        let updated = sqlx::query(
            "UPDATE ai_agent_runs SET charged_bytes = charged_bytes + ?
            WHERE task_id = ?",
        )
        .bind(bytes)
        .bind(&self.task)
        .execute(tx)
        .await
        .app_error("ai.chat_write_failed", "无法登记检查点存储用量")?;
        if updated.rows_affected() != 1 {
            return Err(AppErrorDto::new(
                "ai.agent_task_mismatch",
                "检查点所属任务不存在",
            ));
        }
        Ok(())
    }

    pub async fn start(&self, user: &str, assistant: &str, options: &RunOptions) -> AppResult<()> {
        let options = serde_json::to_string(options).map_err(|_| invalid())?;
        let mut tx = self
            .pool
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法开始 Agent 任务")?;
        let inserted=sqlx::query("INSERT INTO ai_agent_runs(task_id, thread_id, assistant_id, user_id, options)
            SELECT ?, u.conversation_id, a.id, u.id, ? FROM ai_chat_messages a
            JOIN ai_chat_messages u ON u.conversation_id = a.conversation_id AND u.sequence + 1 = a.sequence
            WHERE a.conversation_id = ? AND a.id = ? AND a.role = 'assistant' AND a.status = 'streaming'
              AND u.id = ? AND u.role = 'user'")
            .bind(&self.task).bind(&options).bind(&self.thread).bind(assistant).bind(user)
            .execute(&mut *tx).await.app_error("ai.chat_write_failed","无法登记 Agent 任务")?;
        if inserted.rows_affected() != 1 {
            return Err(invalid());
        }
        self.reserve_bytes(&mut tx, options.len()).await?;
        sqlx::query("UPDATE ai_chat_messages SET agent_task_id=? WHERE id=? AND conversation_id=?")
            .bind(&self.task)
            .bind(assistant)
            .bind(&self.thread)
            .execute(&mut *tx)
            .await
            .app_error("ai.chat_write_failed", "无法绑定本轮任务")?;
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交 Agent 任务")
    }

    pub async fn claim_resume(&self, expected: i32, max: u32) -> AppResult<()> {
        self.claim_attempt(false, expected, max).await.map(drop)
    }

    pub async fn claim_worker_recovery(&self, expected: i32, max: u32) -> AppResult<bool> {
        self.claim_attempt(true, expected, max).await
    }

    async fn claim_attempt(&self, allow_restart: bool, expected: i32, max: u32) -> AppResult<bool> {
        // Without a checkpoint, only the original, undispatched input can be restarted.
        let resume = sqlx::query_scalar::<_, bool>(
            "UPDATE ai_agent_runs SET attempts = attempts + 1
             WHERE task_id = ? AND thread_id = ? AND attempts = ? AND attempts - 1 < ?
               AND (EXISTS(SELECT 1 FROM ai_agent_checkpoints WHERE task_id = ?)
                    OR (? AND model_calls = 0 AND tool_calls = 0
                        AND NOT EXISTS(SELECT 1 FROM ai_agent_operations WHERE task_id = ?)))
               AND EXISTS(SELECT 1 FROM ai_chat_messages m WHERE m.id=assistant_id
                          AND m.conversation_id=thread_id AND m.agent_task_id=task_id AND m.status='streaming')
             RETURNING EXISTS(SELECT 1 FROM ai_agent_checkpoints WHERE task_id = ?)",
        )
        .bind(&self.task)
        .bind(&self.thread)
        .bind(expected).bind(max)
        .bind(&self.task)
        .bind(allow_restart)
        .bind(&self.task)
        .bind(&self.task)
        .fetch_optional(&self.pool)
        .await
        .app_error("ai.chat_write_failed", "无法登记恢复尝试")?;
        resume.ok_or_else(|| {
            AppErrorDto::new(
                "ai.agent_recovery_unavailable",
                "缺少可恢复的检查点，或已用完本轮恢复次数",
            )
        })
    }

    pub async fn model_usage(
        &self,
        step: u32,
        summary: bool,
        completed: bool,
        input: Option<u32>,
        output: Option<u32>,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE ai_agent_model_usage SET is_summary=?,outcome=?,input_tokens=?,output_tokens=?
                     WHERE task_id=? AND step=? AND outcome='started'",
        )
        .bind(summary)
        .bind(if completed { "completed" } else { "failed" })
        .bind(input)
        .bind(output)
        .bind(&self.task)
        .bind(step)
        .execute(&self.pool)
        .await
        .app_error("ai.chat_write_failed", "无法保存模型用量")?;
        Ok(())
    }

    pub async fn latest_context_usage(&self) -> AppResult<Option<(Option<u32>, Option<u32>)>> {
        sqlx::query_as("SELECT input_tokens,output_tokens FROM ai_agent_model_usage
                        WHERE task_id=? AND is_summary=0 AND outcome='completed' ORDER BY step DESC LIMIT 1")
            .bind(&self.task).fetch_optional(&self.pool).await.app_error("ai.chat_read_failed", "无法读取上下文用量")
    }

    pub async fn admit_model(&self) -> AppResult<u32> {
        let result = self
            .storage(StorageRequest::Admit {
                kind: StepKind::Model,
            })
            .await?;
        serde_json::from_value(result.reply).map_err(|_| invalid())
    }

    pub async fn evidence_previews(
        pool: &SqlitePool,
        message: &str,
    ) -> AppResult<Vec<(String, String, String)>> {
        sqlx::query_as(
            "SELECT e.task_id,e.call_id,substr(e.content,1,512) FROM ai_agent_evidence e
                        JOIN ai_chat_messages m ON e.task_id=m.agent_task_id WHERE m.id=?",
        )
        .bind(message)
        .fetch_all(pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取历史证据引用")
    }

    pub async fn evidence_previews_batch(
        pool: &SqlitePool,
        message_ids: &[String],
    ) -> AppResult<std::collections::HashMap<String, Vec<(String, String, String)>>> {
        let mut grouped = std::collections::HashMap::new();
        if message_ids.is_empty() {
            return Ok(grouped);
        }
        let ids_json = serde_json::to_string(message_ids)
            .map_err(|_| AppErrorDto::new("ai.chat_invalid_data", "历史证据索引无效"))?;
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT m.id,e.task_id,e.call_id,substr(e.content,1,512) FROM ai_agent_evidence e \
             JOIN ai_chat_messages m ON e.task_id=m.agent_task_id \
             WHERE m.id IN (SELECT value FROM json_each(?))",
        )
        .bind(ids_json)
        .fetch_all(pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取历史证据引用")?;
        for (message_id, task_id, call_id, content) in rows {
            grouped
                .entry(message_id)
                .or_insert_with(Vec::new)
                .push((task_id, call_id, content));
        }
        Ok(grouped)
    }

    pub async fn persist_tools(&self, calls: String, text: &str) -> AppResult<()> {
        let start = std::time::Instant::now();
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(|error| self.tool_storage_error("acquire", start, error))?;
        let statement = std::time::Instant::now();
        let saved = sqlx::query(
            "UPDATE ai_chat_messages SET tool_calls_json = ?, content = ?
            WHERE agent_task_id = ? AND conversation_id = ? AND status = 'streaming'",
        )
        .bind(calls)
        .bind(text)
        .bind(&self.task)
        .bind(&self.thread)
        .execute(&mut *conn)
        .await
        .map_err(|error| self.tool_storage_error("update", statement, error))?;
        if saved.rows_affected() != 1 {
            return Err(AppErrorDto::new(
                "ai.agent_task_mismatch",
                "当前任务已结束或归属已变化，未保存本次工具记录",
            ));
        }
        Ok(())
    }

    fn tool_storage_error(
        &self,
        stage: &'static str,
        start: std::time::Instant,
        error: sqlx::Error,
    ) -> AppErrorDto {
        let (cause, message) = match error {
            sqlx::Error::PoolTimedOut => ("pool_timeout", "等待记录存储连接超时，未提交工具记录"),
            sqlx::Error::PoolClosed => ("pool_closed", "记录存储已关闭，未提交工具记录"),
            sqlx::Error::Database(db) => {
                const SQLITE_BUSY: i32 = 5;
                const SQLITE_LOCKED: i32 = 6;
                const SQLITE_IOERR: i32 = 10;
                const SQLITE_FULL: i32 = 13;
                match db
                    .code()
                    .and_then(|c| c.parse::<i32>().ok())
                    .map(|n| n & 0xff)
                {
                    Some(SQLITE_BUSY | SQLITE_LOCKED) => {
                        ("sqlite_busy", "记录存储正被占用，未提交工具记录")
                    }
                    Some(SQLITE_FULL) => ("sqlite_full", "记录存储空间不足，未提交工具记录"),
                    Some(SQLITE_IOERR) => ("sqlite_io", "记录存储读写失败，未提交工具记录"),
                    _ => ("database", "无法提交工具记录"),
                }
            }
            sqlx::Error::Io(_) => ("io", "记录存储读写失败，未提交工具记录"),
            _ => ("other", "无法提交工具记录"),
        };
        let result = AppErrorDto::new("ai.chat_write_failed", message);
        tracing::warn!(
            target: "ai_agent::diagnostics",
            request_id = %result.request_id, stage, cause,
            elapsed_ms = start.elapsed().as_millis() as u64,
            pool_size = self.pool.size(), idle = self.pool.num_idle(),
            "Tool receipt persistence failed"
        );
        result
    }

    pub(crate) async fn persist_reply_surface(
        &self,
        surface: AgentReplySurface,
        text: &str,
    ) -> AppResult<Vec<AgentReplySurface>> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .app_error("ai.chat_write_failed", "无法开始保存回复组件")?;
        let existing: String = sqlx::query_scalar(
            "SELECT m.charts_json FROM ai_chat_messages m JOIN ai_agent_runs r ON r.assistant_id=m.id
             WHERE r.task_id=? AND r.thread_id=? AND m.conversation_id=r.thread_id
               AND m.agent_task_id=r.task_id AND m.status='streaming'",
        ).bind(&self.task).bind(&self.thread).fetch_optional(&mut *tx).await
            .app_error("ai.chat_read_failed", "无法读取当前回复的组件")?
            .ok_or_else(|| AppErrorDto::new("ai.agent_task_mismatch", "回复组件不属于当前任务"))?;
        let mut saved: Vec<Value> = serde_json::from_str(&existing)
            .app_error("ai.chat_read_failed", "无法读取已保存的回复组件")?;
        let mut reply_surfaces: Vec<_> = basic_surfaces(saved.clone()).map(|(_, item)| item).collect();
        if let Some(previous) = reply_surfaces
            .iter()
            .find(|item| item.surface.id() == surface.surface.id())
        {
            if previous.surface != surface.surface {
                return Err(AppErrorDto::new(
                    "ai.agent_ui_conflict",
                    "同一调用已保存了不同的回复组件",
                ));
            }
            return Ok(reply_surfaces);
        }
        if reply_surfaces.len() >= MAX_REPLY_SURFACES {
            return Err(AppErrorDto::new(
                "ai.agent_ui_limit",
                "每条回复最多显示两组交互界面",
            ));
        }
        saved.push(serde_json::to_value(&surface)
            .app_error("ai.chat_write_failed", "无法编码回复组件")?);
        reply_surfaces.push(surface);
        let snapshot = serde_json::to_string(&saved)
            .app_error("ai.chat_write_failed", "无法编码回复组件快照")?;
        if snapshot.len() > MAX_REPLY_SURFACE_BYTES {
            return Err(AppErrorDto::new(
                "ai.agent_ui_limit",
                "本条回复的组件数据超过上限",
            ));
        }
        sqlx::query("UPDATE ai_chat_messages SET charts_json=?,content=? WHERE agent_task_id=? AND conversation_id=? AND status='streaming'")
            .bind(snapshot).bind(text).bind(&self.task).bind(&self.thread)
            .execute(&mut *tx).await.app_error("ai.chat_write_failed", "无法保存回复组件")?;
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交回复组件")?;
        Ok(reply_surfaces)
    }

    pub async fn fail(&self, assistant: &str, error: &AppErrorDto) -> AppResult<()> {
        sqlx::query("UPDATE ai_chat_messages SET status = 'failed', agent_failure_code = ?, agent_failure_message = ?, updated_at = ?,
                tool_calls_json = (
                    SELECT json_group_array(json(CASE WHEN json_extract(value, '$.status') = 'running'
                        THEN json_set(value, '$.status', 'interrupted') ELSE value END))
                    FROM json_each(tool_calls_json)
                )
            WHERE id = ? AND conversation_id = ? AND role = 'assistant' AND status = 'streaming'
              AND agent_task_id IS (SELECT task_id FROM ai_agent_runs WHERE task_id = ?)")
            .bind(&error.code).bind(&error.message).bind(chrono::Utc::now().to_rfc3339())
            .bind(assistant).bind(&self.thread).bind(&self.task).execute(&self.pool).await.app_error("ai.chat_write_failed","无法保存 Agent 失败状态")?;
        Ok(())
    }

    pub async fn interrupted(pool: &SqlitePool) -> AppResult<Vec<sqlx::sqlite::SqliteRow>> {
        sqlx::query(
            "SELECT r.* FROM ai_chat_messages m
            JOIN ai_agent_runs r ON r.task_id = m.agent_task_id
            WHERE m.status = 'streaming' ORDER BY r.created_at",
        )
        .fetch_all(pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取中断的 Agent 任务")
    }

    pub async fn storage(&self, request: StorageRequest) -> AppResult<StorageCommit> {
        self.verify_owner(!matches!(request, StorageRequest::Get { .. }))
            .await?;
        let mut commit = StorageCommit {
            reply: Value::Null,
            todos: None,
        };
        match request {
            StorageRequest::Subagent { action, data } => {
                commit.reply = self.subagent(&action, data).await?;
            }
            StorageRequest::Background { .. } => return Err(invalid()),
            StorageRequest::Steering { seen, finish } => {
                commit.reply = self.steering_updates(seen, finish).await?;
            }
            StorageRequest::MemorySnapshot
            | StorageRequest::DirectoryRules
            | StorageRequest::MemoryRead { .. }
            | StorageRequest::MemorySearch { .. }
            | StorageRequest::PublishSurface { .. } => {
                return Err(invalid());
            }
            StorageRequest::PutEvidence { call, content } => {
                if call.is_empty()
                    || call.len() > 128
                    || content.len() > crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES
                {
                    return Err(invalid());
                }
                let mut tx = self
                    .pool
                    .begin()
                    .await
                    .app_error("ai.chat_write_failed", "无法创建证据事务")?;
                let inserted = sqlx::query("INSERT INTO ai_agent_evidence(task_id,call_id,content) VALUES(?,?,?) ON CONFLICT DO NOTHING")
                    .bind(&self.task).bind(&call).bind(&content).execute(&mut *tx).await
                    .app_error("ai.chat_write_failed", "无法写入工具证据")?;
                if inserted.rows_affected() == 1 {
                    self.reserve_bytes(&mut tx, content.len() + call.len())
                        .await?;
                } else {
                    let same: bool = sqlx::query_scalar(
                        "SELECT content=? FROM ai_agent_evidence WHERE task_id=? AND call_id=?",
                    )
                    .bind(&content)
                    .bind(&self.task)
                    .bind(&call)
                    .fetch_one(&mut *tx)
                    .await
                    .app_error("ai.chat_read_failed", "无法核对工具证据")?;
                    if !same {
                        return Err(invalid());
                    }
                }
                tx.commit()
                    .await
                    .app_error("ai.chat_write_failed", "无法提交工具证据")?;
                commit.reply = json!(content.chars().take(512).collect::<String>());
            }
            StorageRequest::ReadEvidence {
                source,
                call,
                offset,
                limit,
                target,
                ..
            } => {
                if let Some(target) = target {
                    commit.reply = self
                        .read_target(source, call, offset, limit, target, None)
                        .await?;
                    return Ok(commit);
                }
                if call.is_empty() || call.len() > 128 || !(4..=2048).contains(&limit) {
                    return Err(invalid());
                }
                // Only the current version of an assistant message is visible after regeneration.
                let page: Option<Vec<u8>> = sqlx::query_scalar(
                    "SELECT substr(CAST(e.content AS BLOB),?,?) FROM ai_agent_evidence e
                    JOIN ai_chat_messages m ON m.agent_task_id=e.task_id
                    WHERE m.conversation_id=? AND e.task_id=? AND e.call_id=?",
                )
                .bind(i64::from(offset) + 1)
                .bind(limit + 1)
                .bind(&self.thread)
                .bind(source.to_string())
                .bind(&call)
                .fetch_optional(&self.pool)
                .await
                .app_error("ai.chat_read_failed", "无法读取工具证据")?;
                commit.reply = match page {
                    None => json!({"error":"ai.agent_evidence_unavailable"}),
                    Some(page) => {
                        let bytes = &page[..page.len().min(limit as usize)];
                        match std::str::from_utf8(bytes) {
                            Err(e) if e.error_len().is_some() => {
                                json!({"error":"ai.agent_evidence_invalid_offset"})
                            }
                            result => {
                                let end = result.err().map_or(bytes.len(), |e| e.valid_up_to());
                                let text =
                                    std::str::from_utf8(&bytes[..end]).map_err(|_| invalid())?;
                                let next =
                                    (end < page.len()).then_some(u64::from(offset) + end as u64);
                                json!({"source":source,"call":call,"offset":offset,"text":text,"next":next})
                            }
                        }
                    }
                };
            }
            StorageRequest::Admit { kind } => {
                let sql = match kind {
                    StepKind::Model => {
                        "UPDATE ai_agent_runs SET model_calls=model_calls+1 WHERE task_id=? RETURNING model_calls"
                    }
                    StepKind::Tool => {
                        "UPDATE ai_agent_runs SET tool_calls=tool_calls+1 WHERE task_id=? RETURNING tool_calls"
                    }
                };
                let mut tx = self
                    .pool
                    .begin()
                    .await
                    .app_error("ai.chat_write_failed", "无法登记运行步骤")?;
                let count: i64 = sqlx::query_scalar(sql)
                    .bind(&self.task)
                    .fetch_one(&mut *tx)
                    .await
                    .app_error("ai.chat_write_failed", "无法登记运行步骤")?;
                if matches!(kind, StepKind::Model) {
                    sqlx::query("INSERT INTO ai_agent_model_usage(task_id,step) VALUES(?,?)")
                        .bind(&self.task)
                        .bind(count)
                        .execute(&mut *tx)
                        .await
                        .app_error("ai.chat_write_failed", "无法登记模型用量")?;
                    self.reserve_bytes(&mut tx, 64).await?;
                }
                tx.commit()
                    .await
                    .app_error("ai.chat_write_failed", "无法提交运行步骤")?;
                commit.reply = json!(count);
            }
            StorageRequest::Get { id } => {
                if let Some(id) = &id {
                    checkpoint_id(id)?;
                }
                let mut tx = self
                    .pool
                    .begin()
                    .await
                    .app_error("ai.chat_read_failed", "无法读取检查点")?;
                let row = sqlx::query(
                    "SELECT id, parent, data FROM ai_agent_checkpoints
                    WHERE task_id = ? AND (? IS NULL OR id = ?) ORDER BY id DESC LIMIT 1",
                )
                .bind(&self.task)
                .bind(&id)
                .bind(&id)
                .fetch_optional(&mut *tx)
                .await
                .app_error("ai.chat_read_failed", "无法读取检查点")?;
                if let Some(row) = row {
                    let id: String = row.get("id");
                    let data: Packed =
                        serde_json::from_str(row.get("data")).map_err(|_| invalid())?;
                    let writes = sqlx::query(
                        "SELECT graph_task, channel, data FROM ai_agent_pending_writes
                        WHERE task_id = ? AND checkpoint_id = ? ORDER BY path, graph_task, idx",
                    )
                    .bind(&self.task)
                    .bind(&id)
                    .fetch_all(&mut *tx)
                    .await
                    .app_error("ai.chat_read_failed", "无法读取检查点待处理写入")?;
                    let writes = writes
                        .iter()
                        .map(|r| {
                            let data: Packed =
                                serde_json::from_str(r.get("data")).map_err(|_| invalid())?;
                            Ok((
                                r.get::<String, _>("graph_task"),
                                r.get::<String, _>("channel"),
                                data,
                            ))
                        })
                        .collect::<AppResult<Vec<_>>>()?;
                    commit.reply = json!({"id":id,"data":data,"parent":row.get::<Option<String>,_>("parent"),"writes":writes});
                }
                tx.commit()
                    .await
                    .app_error("ai.chat_read_failed", "无法结束检查点读取")?;
            }
            StorageRequest::Put {
                id,
                parent,
                data,
                todos,
            } => {
                checkpoint_id(&id)?;
                if let Some(parent) = &parent {
                    checkpoint_id(parent)?;
                }
                let mut tx = self
                    .pool
                    .begin()
                    .await
                    .app_error("ai.chat_write_failed", "无法开始检查点写入")?;
                let data = serde_json::to_string(&data).map_err(|_| invalid())?;
                let inserted = sqlx::query(
                    "INSERT INTO ai_agent_checkpoints(task_id, id, parent, data)
                    VALUES(?, ?, ?, ?) ON CONFLICT DO NOTHING",
                )
                .bind(&self.task)
                .bind(&id)
                .bind(parent)
                .bind(&data)
                .execute(&mut *tx)
                .await
                .app_error("ai.chat_write_failed", "无法写入检查点")?;
                if inserted.rows_affected() == 1 {
                    self.reserve_bytes(&mut tx, data.len()).await?;
                }
                if inserted.rows_affected() == 1
                    && let Some(todos) = todos.and_then(AgentTodo::validated)
                {
                    let encoded = serde_json::to_string(&todos).map_err(|_| invalid())?;
                    let updated=sqlx::query("UPDATE ai_chat_messages SET todos_json = ?
                        WHERE agent_task_id = ? AND todos_json <> ? AND status = 'streaming'
                          AND NOT EXISTS(SELECT 1 FROM ai_agent_checkpoints WHERE task_id = ? AND id > ?)")
                        .bind(&encoded).bind(&self.task).bind(&encoded).bind(&self.task).bind(&id)
                        .execute(&mut *tx).await.app_error("ai.chat_write_failed","无法保存待办进度")?;
                    if updated.rows_affected() == 1 {
                        commit.todos = Some(todos);
                    }
                }
                tx.commit()
                    .await
                    .app_error("ai.chat_write_failed", "无法提交检查点")?;
            }
            StorageRequest::Writes {
                id,
                task,
                path,
                rows,
            } => {
                checkpoint_id(&id)?;
                if task.len() > 128 || path.len() > 2048 {
                    return Err(invalid());
                }
                let mut tx = self
                    .pool
                    .begin()
                    .await
                    .app_error("ai.chat_write_failed", "无法开始待处理写入")?;
                let size = rows
                    .iter()
                    .map(|(_, ch, (format, bytes))| {
                        ch.len() + format.len() + bytes.len() + task.len() + path.len() + 128
                    })
                    .sum();
                self.reserve_bytes(&mut tx, size).await?;
                for (idx, channel, data) in rows {
                    if channel.len() > 256 {
                        return Err(invalid());
                    }
                    sqlx::query("INSERT INTO ai_agent_pending_writes(task_id, checkpoint_id, graph_task, idx, path, channel, data)
                        VALUES(?, ?, ?, ?, ?, ?, ?)
                        ON CONFLICT(task_id, checkpoint_id, graph_task, idx) DO UPDATE
                        SET path = excluded.path, channel = excluded.channel, data = excluded.data
                        WHERE excluded.idx < 0")
                        .bind(&self.task).bind(&id).bind(&task).bind(idx).bind(&path).bind(channel)
                        .bind(serde_json::to_string(&data).map_err(|_|invalid())?).execute(&mut *tx).await.app_error("ai.chat_write_failed","无法保存待处理写入")?;
                }
                tx.commit()
                    .await
                    .app_error("ai.chat_write_failed", "无法提交待处理写入")?;
            }
        }
        Ok(commit)
    }

    pub async fn operation_count(&self, name: &str) -> AppResult<i64> {
        self.verify_owner(true).await?;
        sqlx::query_scalar("SELECT COUNT(*) FROM ai_agent_operations WHERE task_id=? AND name=?")
            .bind(&self.task)
            .bind(name)
            .fetch_one(&self.pool)
            .await
            .app_error("ai.chat_read_failed", "无法读取验证次数")
    }

    #[cfg(windows)]
    pub async fn prepare_writeback(&self, id: &str, manifest: &serde_json::Value) -> AppResult<()> {
        self.verify_owner(true).await?;
        let intent = serde_json::to_string(manifest).map_err(|_| invalid())?;
        let mut tx = self
            .pool
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法创建写回事务")?;
        self.reserve_bytes(&mut tx, intent.len()).await?;
        let result = sqlx::query(
            "UPDATE ai_agent_operations SET receipt=?
             WHERE task_id=? AND call_id=? AND name='sandbox.change' AND receipt IS NULL",
        )
        .bind(intent)
        .bind(&self.task)
        .bind(id)
        .execute(&mut *tx)
        .await
        .app_error("ai.chat_write_failed", "无法登记验证清单")?;
        if result.rows_affected() != 1 {
            return Err(invalid());
        }
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法保存验证清单")
    }

    #[cfg(windows)]
    pub async fn pending_writeback(
        &self,
        id: &str,
        args: &Value,
    ) -> AppResult<Option<serde_json::Value>> {
        self.verify_owner(true).await?;
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT receipt FROM ai_agent_operations WHERE task_id=? AND call_id=?
            AND name='sandbox.change' AND arguments=? AND json_type(receipt)='object'",
        )
        .bind(&self.task)
        .bind(id)
        .bind(args.to_string())
        .fetch_optional(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取验证清单")?;
        raw.map(|s| serde_json::from_str(&s).map_err(|_| invalid()))
            .transpose()
    }

    pub(crate) async fn screenshot(&self, digest: &str) -> AppResult<Option<String>> {
        self.verify_owner(true).await?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        // Read only completed browser receipts owned by this task. Never reserve
        // an operation on a lookup, even for a missing or guessed reference.
        sqlx::query_scalar(
            "SELECT json_extract(json_extract(receipt, '$[0]'), '$.png')
             FROM ai_agent_operations WHERE task_id=? AND call_id=? AND name='skills.browse'
             AND json_extract(receipt, '$[1]')=0",
        )
        .bind(&self.task)
        .bind(format!("skill-browse-{digest}"))
        .fetch_optional(&self.pool)
        .await
        .map(Option::flatten)
        .app_error("ai.chat_read_failed", "无法读取当前任务的网页截图")
    }

    pub(crate) async fn reply_screenshot(
        pool: &SqlitePool,
        thread: &str,
        message: &str,
        call: &str,
    ) -> AppResult<Option<String>> {
        use sha2::{Digest, Sha256};
        checkpoint_id(thread)?;
        checkpoint_id(message)?;
        if call.is_empty() || call.len() > 128 || call.starts_with("context-reader:") {
            return Ok(None);
        }
        let task: Option<String> = sqlx::query_scalar(
            "SELECT r.task_id FROM ai_chat_messages m JOIN ai_agent_runs r
             ON r.task_id=m.agent_task_id AND r.assistant_id=m.id AND r.thread_id=m.conversation_id
             WHERE m.id=? AND m.conversation_id=?",
        )
        .bind(message)
        .bind(thread)
        .fetch_optional(pool)
        .await
        .app_error("ai.chat_read_failed", "无法定位这条回复的截图任务")?;
        let Some(task) = task else { return Ok(None) };
        let key = format!(
            "skill-browse-{:x}",
            Sha256::digest(format!("{task}\0{call}").as_bytes())
        );
        sqlx::query_scalar(
            "SELECT json_extract(json_extract(receipt, '$[0]'), '$.png')
             FROM ai_agent_operations WHERE task_id=? AND call_id=? AND name='skills.browse'
             AND json_extract(receipt, '$[1]')=0",
        )
        .bind(task)
        .bind(key)
        .fetch_optional(pool)
        .await
        .map(Option::flatten)
        .app_error("ai.chat_read_failed", "无法读取这条回复的网页截图")
    }

    pub(crate) async fn completed_sandbox_command(&self, operation: &str) -> AppResult<Option<Value>> {
        self.verify_owner(true).await?;
        let result: Option<String> = sqlx::query_scalar(
            "SELECT json_extract(json_extract(receipt, '$[0]'), '$.result')
             FROM ai_agent_operations WHERE task_id=? AND call_id=? AND name='sandbox.change'
             AND json_type(receipt)='array' AND json_extract(receipt,'$[1]')=0",
        )
        .bind(&self.task).bind(operation).fetch_optional(&self.pool).await
        .app_error("ai.chat_read_failed", "无法读取命令终态回执")?.flatten();
        result.map(|data| serde_json::from_str(&data).map_err(|_| invalid())).transpose()
    }

    pub async fn sandbox_receipts(&self, include_origin: bool) -> AppResult<Vec<(String, String)>> {
        self.verify_owner(true).await?;
        self.read_sandbox_receipts(include_origin).await
    }

    async fn read_sandbox_receipts(
        &self,
        include_origin: bool,
    ) -> AppResult<Vec<(String, String)>> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT CASE WHEN name='sandbox.change' AND call_id GLOB 'skill-sync-*'
                         THEN 'skills.sync' ELSE name END, receipt FROM ai_agent_operations
            WHERE task_id=? AND (name IN ('sandbox.source','sandbox.change') OR (? AND name='sandbox.origin'))
            AND json_type(receipt)='array' ORDER BY rowid",
        )
        .bind(&self.task)
        .bind(include_origin)
        .fetch_all(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取任务文件回执")?;
        let mut results = Vec::new();
        for (name, row) in rows {
            let (output, failed): (String, bool) =
                serde_json::from_str(&row).map_err(|_| invalid())?;
            if !failed {
                results.push((name, output));
            }
        }
        Ok(results)
    }

    pub(crate) fn message_diff_receipts<'a>(
        pool: &'a SqlitePool,
        conversation: String,
        message: String,
        anchor: String,
    ) -> impl futures::Stream<Item = Result<Packed, sqlx::Error>> + 'a {
        sqlx::query_as(
            "SELECT CASE WHEN entry.name='sandbox.change' AND entry.call_id GLOB 'skill-sync-*'
                         THEN 'skills.sync' ELSE entry.name END,
                 CASE entry.name WHEN 'sandbox.change' THEN json_set(entry.receipt->>0,'$.result',NULL)
                   ELSE entry.receipt->>0 END
             FROM ai_chat_messages m
             JOIN ai_agent_runs r ON r.task_id=m.agent_task_id
                AND r.assistant_id=m.id AND r.thread_id=m.conversation_id
             JOIN ai_agent_operations boundary ON boundary.task_id=r.task_id AND boundary.call_id=?
                AND boundary.name='sandbox.change' AND json_type(boundary.receipt)='array'
                AND boundary.receipt->>1=0
             JOIN ai_agent_operations entry ON entry.task_id=r.task_id AND entry.rowid<=boundary.rowid
             WHERE m.conversation_id=? AND m.id=? AND m.role='assistant'
               AND entry.name IN ('sandbox.origin','sandbox.source','sandbox.change')
               AND json_type(entry.receipt)='array' AND entry.receipt->>1=0
             ORDER BY entry.rowid",
        )
        .bind(anchor)
        .bind(conversation)
        .bind(message)
        .fetch(pool)
    }

    pub(crate) fn skill_activations(&self) -> impl futures::Stream<Item = Result<(String, String), sqlx::Error>> + '_ {
        sqlx::query_as(
            "SELECT call_id, receipt FROM ai_agent_operations WHERE task_id=? AND name='skills.activation'
             AND receipt IS NOT NULL ORDER BY rowid",
        )
        .bind(&self.task)
        .fetch(&self.pool)
    }

    pub(crate) async fn skill_activation(&self, call: &str) -> AppResult<String> {
        self.verify_owner(false).await?;
        sqlx::query_scalar(
            "SELECT receipt FROM ai_agent_operations WHERE task_id=? AND name='skills.activation'
             AND call_id=? AND receipt IS NOT NULL",
        )
        .bind(&self.task)
        .bind(call)
        .fetch_optional(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取 Skill 激活记录")?
        .ok_or_else(invalid)
    }

    pub(crate) async fn clarification_calls(&self) -> AppResult<Vec<String>> {
        self.verify_owner(false).await?;
        sqlx::query_scalar(
            "SELECT call_id FROM ai_agent_operations WHERE task_id=? AND name='sandbox.clarification'",
        )
        .bind(&self.task)
        .fetch_all(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取已发起的澄清问题")
    }

    pub(crate) async fn clarification_progress(&self, id: &str) -> AppResult<Option<String>> {
        self.verify_owner(false).await?;
        sqlx::query_scalar(
            "SELECT receipt FROM ai_agent_operations WHERE task_id=? AND call_id=?
             AND name='sandbox.clarification' AND json_type(receipt)='object'",
        )
        .bind(&self.task)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法恢复澄清进度")
    }

    pub(crate) async fn save_clarification_progress(&self, id: &str, progress: &str) -> AppResult<()> {
        self.verify_owner(true).await?;
        let mut tx = self.pool.begin().await.app_error("ai.chat_write_failed", "无法保存澄清进度")?;
        let changed = sqlx::query(
            "UPDATE ai_agent_operations SET receipt=? WHERE task_id=? AND call_id=?
             AND name='sandbox.clarification' AND (receipt IS NULL OR json_type(receipt)='object')",
        )
        .bind(progress)
        .bind(&self.task)
        .bind(id)
        .execute(&mut *tx)
        .await
        .app_error("ai.chat_write_failed", "无法保存澄清进度")?;
        if changed.rows_affected() != 1 {
            return Err(invalid());
        }
        self.reserve_bytes(&mut tx, progress.len()).await?;
        tx.commit().await.app_error("ai.chat_write_failed", "无法提交澄清进度")
    }

    // Reserve before dispatch. A crash after dispatch but before receipt must never repeat an unknown effect.
    pub async fn begin_operation(
        &self,
        id: &str,
        name: &str,
        args: &Value,
    ) -> AppResult<Option<(String, bool)>> {
        self.reserve_operation(id, name, args, false, false).await
    }

    pub(crate) async fn begin_mcp_operation(
        &self,
        id: &str,
        name: &str,
        args: &Value,
    ) -> AppResult<Option<(String, bool)>> {
        self.reserve_operation(id, name, args, false, true).await
    }

    pub(crate) async fn sandbox_origin(&self) -> AppResult<Option<(String, bool)>> {
        match self
            .begin_operation("sandbox-origin", "sandbox.origin", &json!({}))
            .await
        {
            // An interrupted snapshot read never publishes project changes. Re-read it
            // under the same task and let the first committed receipt win.
            Err(error) if error.code == "ai.agent_operation_uncertain" => Ok(None),
            result => result,
        }
    }

    pub(crate) async fn begin_ssh_operation(
        &self,
        id: &str,
        args: &Value,
    ) -> AppResult<Option<(String, bool)>> {
        self.reserve_operation(id, "ssh_bash", args, false, true).await
    }

    pub(crate) async fn resolve_ssh_operation(
        &self,
        operation_id: &str,
        output: &str,
        failed: bool,
    ) -> AppResult<()> {
        self.verify_owner(true).await?;
        let receipt = json!([output, failed]).to_string();
        let mut tx = self.pool.begin().await
            .app_error("ai.chat_write_failed", "无法保存 SSH 回执")?;
        // A status check only settles receipts originally recorded as running.
        let changed = sqlx::query(
            "UPDATE ai_agent_operations SET receipt=?
             WHERE task_id=? AND CASE WHEN name='ssh_bash' AND json_valid(json_extract(receipt,'$[0]'))
               THEN json_extract(json_extract(receipt,'$[0]'),'$.status')='running'
                AND json_extract(json_extract(receipt,'$[0]'),'$.operationId')=? ELSE false END",
        ).bind(&receipt).bind(&self.task).bind(operation_id)
            .execute(&mut *tx).await.app_error("ai.chat_write_failed", "无法保存 SSH 回执")?;
        if changed.rows_affected() != 0 {
            self.reserve_bytes(&mut tx, receipt.len().saturating_mul(changed.rows_affected() as usize)).await?;
        }
        tx.commit().await.app_error("ai.chat_write_failed", "无法提交 SSH 回执")
    }

    pub(crate) async fn begin_project_git_operation(
        &self,
        id: &str,
        args: &Value,
    ) -> AppResult<Option<(String, bool)>> {
        self.reserve_operation(id, "project_git", args, true, false)
            .await
    }

    #[cfg(windows)]
    pub(crate) async fn begin_windows_operation(
        &self,
        id: &str,
        args: &Value,
        requires_confirmation: bool,
    ) -> AppResult<Option<(String, bool)>> {
        self.reserve_operation(
            id,
            "host.windows.execute",
            args,
            requires_confirmation,
            false,
        )
        .await
    }

    async fn reserve_operation(
        &self,
        id: &str,
        name: &str,
        args: &Value,
        reuse_in_task: bool,
        block_unresolved_in_task: bool,
    ) -> AppResult<Option<(String, bool)>> {
        self.verify_owner(true).await?;
        if id.is_empty() || id.len() > 128 {
            return Err(invalid());
        }
        let args = args.to_string();
        if name.len() > 64 {
            return Err(invalid());
        }
        if args.len() > MAX_TOOL_ARGUMENT_BYTES {
            return Err(AppErrorDto::new(
                "ai.agent_tool_arguments_too_large",
                "Agent 单次工具调用参数超过 2 MiB 上限",
            ));
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法登记工具操作")?;
        let inserted = sqlx::query(
            "INSERT INTO ai_agent_operations(task_id, call_id, name, arguments)
            VALUES(?, ?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(&self.task)
        .bind(id)
        .bind(name)
        .bind(&args)
        .execute(&mut *tx)
        .await
        .app_error("ai.chat_write_failed", "无法登记工具操作")?;
        if inserted.rows_affected() == 1 {
            if name == "sandbox.verify" {
                let count: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM ai_agent_operations WHERE task_id=? AND name=?",
                )
                .bind(&self.task)
                .bind(name)
                .fetch_one(&mut *tx)
                .await
                .app_error("ai.chat_read_failed", "无法读取验证次数")?;
                if count > 4 {
                    return Err(AppErrorDto::new(
                        "ai.task_writeback_attempt_limit",
                        "已用完四次项目验证机会",
                    ));
                }
            }
            self.reserve_bytes(&mut tx, args.len() + name.len() + id.len())
                .await?;
            let prior = sqlx::query(
                "SELECT o.receipt FROM ai_agent_operations o
                JOIN ai_agent_runs r ON o.task_id = r.task_id
                JOIN ai_agent_runs current ON current.assistant_id = r.assistant_id
                WHERE current.task_id = ?
                  AND (r.task_id <> current.task_id OR (o.call_id <> ? AND (? OR (? AND (
                      o.receipt IS NULL OR CASE WHEN o.name='ssh_bash' AND json_valid(json_extract(o.receipt,'$[0]'))
                        THEN json_extract(json_extract(o.receipt,'$[0]'),'$.status')
                            IN ('running', 'executionUnknown') ELSE false END
                  )))))
                  AND o.name = ? AND o.arguments = ? AND o.name NOT LIKE 'sandbox.%' AND o.name NOT IN ('mcp__task_bash','mcp__task_writeback')
                ORDER BY r.rowid DESC, o.rowid DESC LIMIT 1",
            )
            .bind(&self.task)
            .bind(id)
            .bind(reuse_in_task)
            .bind(block_unresolved_in_task)
            .bind(name)
            .bind(&args)
            .fetch_optional(&mut *tx)
            .await
            .app_error("ai.chat_read_failed", "无法核对旧轮次回执")?;
            let previous = if prior.is_none() && !self.team_priors.is_empty() {
                self.team_operation_receipt(&mut tx, name, &args).await?
            } else { None };
            let team_replay = previous.is_some();
            if let Some(row) = prior.or(previous) {
                let mut receipt = row.get::<Option<String>, _>("receipt");
                if team_replay {
                    receipt = receipt.map(|data| team_receipts::replay(name, data)).transpose()?;
                }
                if block_unresolved_in_task && receipt.is_none() {
                    tx.rollback()
                        .await
                        .app_error("ai.chat_write_failed", "无法撤销未派发的操作")?;
                    return Err(uncertain_operation());
                }
                self.reserve_bytes(&mut tx, receipt.as_ref().map_or(0, String::len))
                    .await?;
                sqlx::query(
                    "UPDATE ai_agent_operations SET receipt=? WHERE task_id=? AND call_id=?",
                )
                .bind(&receipt)
                .bind(&self.task)
                .bind(id)
                .execute(&mut *tx)
                .await
                .app_error("ai.chat_write_failed", "无法关联已执行操作")?;
            } else {
                tx.commit()
                    .await
                    .app_error("ai.chat_write_failed", "无法登记操作意图")?;
                return Ok(None);
            }
        }
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法核对操作意图")?;
        let row = sqlx::query(
            "SELECT name,arguments,receipt FROM ai_agent_operations WHERE task_id=? AND call_id=?",
        )
        .bind(&self.task)
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法读取工具回执")?;
        if row.get::<&str, _>("name") != name || row.get::<&str, _>("arguments") != args {
            return Err(invalid());
        }
        let receipt = row
            .get::<Option<String>, _>("receipt")
            .ok_or_else(uncertain_operation)?;
        if name == "sandbox.clarification" && receipt.starts_with('{') {
            return Ok(None);
        }
        serde_json::from_str(&receipt)
            .map(Some)
            .map_err(|_| invalid())
    }

    pub async fn finish_operation(&self, id: &str, output: &str, failed: bool) -> AppResult<()> {
        self.finish_with_chunks(id, output, failed, Default::default())
            .await
    }

    pub(crate) async fn finish_with_chunks(
        &self,
        id: &str,
        output: &str,
        failed: bool,
        chunks: std::collections::BTreeMap<String, String>,
    ) -> AppResult<()> {
        self.verify_owner(true).await?;
        let receipt = json!([output, failed]).to_string();
        let mut tx = self
            .pool
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法保存工具回执")?;
        let changed = sqlx::query(
            "UPDATE ai_agent_operations SET receipt=? WHERE task_id=? AND call_id=?
             AND (receipt IS NULL OR (name IN ('sandbox.change','sandbox.clarification') AND json_type(receipt)='object'))",
        )
        .bind(&receipt)
        .bind(&self.task)
        .bind(id)
        .execute(&mut *tx)
        .await
        .app_error("ai.chat_write_failed", "无法保存工具回执")?;
        if changed.rows_affected() != 0 {
            let stored = self.write_chunks(&mut tx, chunks).await?;
            self.reserve_bytes(&mut tx, receipt.len().saturating_add(stored))
                .await?;
        }
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交工具回执")
    }
}

#[cfg(test)]
mod agent_storage_tests {
    use super::*;

    #[tokio::test]
    async fn tool_snapshot_distinguishes_pool_wait_database_locks_and_full_storage() {
        use sqlx::{
            Connection,
            sqlite::{SqliteConnectOptions, SqliteConnection, SqlitePoolOptions},
        };
        use std::time::Duration;
        let dir = tempfile::tempdir().unwrap();
        let options = SqliteConnectOptions::new()
            .filename(dir.path().join("fixture.sqlite"))
            .create_if_missing(true)
            .busy_timeout(Duration::from_millis(60));
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(1))
            .connect_with(options.clone())
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE ai_chat_messages(agent_task_id TEXT, conversation_id TEXT, status TEXT,
            tool_calls_json TEXT, content TEXT);
            INSERT INTO ai_chat_messages VALUES('job','room','streaming','[1]','saved');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let journal = AgentJournal::new(&pool, "room", "job");
        let assert_failure = |error: AppErrorDto, reason: &str| {
            assert_eq!(error.code, "ai.chat_write_failed");
            assert!(error.message.contains(reason), "{}", error.message);
            assert!(!error.message.contains("private"));
            assert!(!error.message.contains("fixture.sqlite"));
        };
        let held = pool.acquire().await.unwrap();
        assert_failure(
            journal
                .persist_tools("[2]".into(), "private")
                .await
                .unwrap_err(),
            "连接超时",
        );
        drop(held);
        let mut writer = SqliteConnection::connect_with(&options).await.unwrap();
        let locked = writer.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert_failure(
            journal
                .persist_tools("[2]".into(), "private")
                .await
                .unwrap_err(),
            "占用",
        );
        locked.rollback().await.unwrap();
        writer.close().await.unwrap();
        let limit: i64 = sqlx::query_scalar("PRAGMA max_page_count=2")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(limit >= 2);
        assert_failure(
            journal
                .persist_tools("[2]".into(), &"private".repeat(20000))
                .await
                .unwrap_err(),
            "空间不足",
        );
        let row: (String, String) =
            sqlx::query_as("SELECT tool_calls_json,content FROM ai_chat_messages")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(row, ("[1]".into(), "saved".into()));
        journal
            .persist_tools("[2]".into(), "updated")
            .await
            .unwrap();
        let row: (String, String) =
            sqlx::query_as("SELECT tool_calls_json,content FROM ai_chat_messages")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(row, ("[2]".into(), "updated".into()));
        pool.close().await;
    }

    #[tokio::test]
    async fn tool_snapshot_is_bound_to_its_active_message() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE ai_chat_messages(agent_task_id TEXT, conversation_id TEXT, status TEXT,
                tool_calls_json TEXT, content TEXT);
             INSERT INTO ai_chat_messages VALUES('job','room','streaming','[]','old');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let journal = AgentJournal::new(&pool, "room", "job");
        let other = AgentJournal::new(&pool, "other", "job");
        let rejected = other.persist_tools("[]".into(), "other").await.unwrap_err();
        assert_eq!(rejected.code, "ai.agent_task_mismatch");
        journal.persist_tools("[1]".into(), "first").await.unwrap();
        sqlx::query("UPDATE ai_chat_messages SET status='completed'")
            .execute(&pool)
            .await
            .unwrap();
        let rejected = journal
            .persist_tools("[]".into(), "stale")
            .await
            .unwrap_err();
        assert_eq!(rejected.code, "ai.agent_task_mismatch");
        let row: (String, String) =
            sqlx::query_as("SELECT tool_calls_json,content FROM ai_chat_messages")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(row, ("[1]".into(), "first".into()));
        pool.close().await;
        let error = journal
            .persist_tools("[]".into(), "private")
            .await
            .unwrap_err();
        assert_eq!(error.code, "ai.chat_write_failed");
        assert!(!error.message.contains("private"));
    }

    #[tokio::test]
    async fn ssh_operation_replays_uncertain_or_running_and_allows_fresh_observations() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE ai_agent_runs(task_id TEXT PRIMARY KEY, thread_id TEXT, assistant_id TEXT, charged_bytes INTEGER);
             CREATE TABLE ai_chat_messages(id TEXT PRIMARY KEY, conversation_id TEXT, agent_task_id TEXT, status TEXT);
             CREATE TABLE ai_agent_operations(task_id TEXT, call_id TEXT, name TEXT, arguments TEXT, receipt TEXT,
               PRIMARY KEY(task_id, call_id));
             INSERT INTO ai_agent_runs VALUES('task', 'thread', 'reply', 0);
             INSERT INTO ai_chat_messages VALUES('reply', 'thread', 'task', 'streaming');",
        )
        .execute(&pool).await.unwrap();

        let journal = AgentJournal::new(&pool, "thread", "task");
        let args = json!({"command":"pwd"});
        let completed = json!({"status":"completed","operationId":"operation","stdout":"/fixture"}).to_string();
        assert!(journal.begin_ssh_operation("first", &args).await.unwrap().is_none());
        journal.finish_operation("first", &completed, false).await.unwrap();
        assert_eq!(journal.begin_ssh_operation("first", &args).await.unwrap(), Some((completed.clone(), false)));
        assert!(journal.begin_ssh_operation("fresh", &args).await.unwrap().is_none());
        journal.finish_operation("fresh", "connection refused before sending", true).await.unwrap();
        assert!(journal.begin_ssh_operation("retry", &args).await.unwrap().is_none());
        assert_eq!(journal.begin_ssh_operation("retry-without-receipt", &args).await.unwrap_err().code,
            "ai.agent_operation_uncertain");
        journal.finish_operation("retry", &completed, false).await.unwrap();

        let background = json!({"command":"sleep 1","background":true});
        let running = json!({"status":"running","operationId":"background"}).to_string();
        assert!(journal.begin_ssh_operation("background", &background).await.unwrap().is_none());
        journal.finish_operation("background", &running, false).await.unwrap();
        assert_eq!(journal.begin_ssh_operation("duplicate", &background).await.unwrap(), Some((running, false)));
        let settled = json!({"status":"completed","operationId":"background","exitCode":0}).to_string();
        journal.resolve_ssh_operation("background", &settled, false).await.unwrap();
        assert_eq!(journal.begin_ssh_operation("background", &background).await.unwrap(), Some((settled, false)));
        assert!(journal.begin_ssh_operation("new-background", &background).await.unwrap().is_none());

        let uncertain = json!({"status":"executionUnknown","operationId":"operation","reason":"connectionLost"}).to_string();
        assert!(journal.begin_ssh_operation("disconnected", &args).await.unwrap().is_none());
        journal.finish_operation("disconnected", &uncertain, false).await.unwrap();
        assert_eq!(journal.begin_ssh_operation("after-disconnect", &args).await.unwrap(), Some((uncertain.clone(), false)));

        sqlx::raw_sql(
            "INSERT INTO ai_agent_runs VALUES('regenerated', 'thread', 'reply', 0);
             UPDATE ai_chat_messages SET agent_task_id='regenerated' WHERE id='reply';",
        ).execute(&pool).await.unwrap();
        let replay = AgentJournal::new(&pool, "thread", "regenerated");
        assert_eq!(replay.begin_ssh_operation("regenerated", &args).await.unwrap(), Some((uncertain, false)));
    }

    #[tokio::test]
    async fn reply_surface_receipt_is_durable_idempotent_and_task_owned() {
        use crate::modules::ai::agent_reply_ui::BasicSurface;
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE ai_agent_runs(task_id TEXT PRIMARY KEY, thread_id TEXT, assistant_id TEXT);
             CREATE TABLE ai_chat_messages(id TEXT PRIMARY KEY, conversation_id TEXT, agent_task_id TEXT, status TEXT, content TEXT, charts_json TEXT);
             INSERT INTO ai_agent_runs VALUES('task', 'thread', 'reply');
             INSERT INTO ai_chat_messages VALUES('reply', 'thread', 'task', 'streaming', '', '[]');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let journal = AgentJournal::new(&pool, "thread", "task");
        let make_surface = |text| AgentReplySurface {
            surface: BasicSurface::admit(json!({
                "version": "1.0",
                "createSurface": {
                    "surfaceId": "view",
                    "catalogId": "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json",
                    "components": [{"id": "root", "component": "Text", "text": text}],
                    "dataModel": {}
                }
            }), "view-stable-call".into()).unwrap(),
            text_offset_utf16: 2,
            tool_count: 1,
        };
        let surface = make_surface("content");
        let unauthorized = AgentJournal::new(&pool, "another-thread", "task");
        assert_eq!(unauthorized.persist_reply_surface(surface.clone(), "bad").await.unwrap_err().code, "ai.agent_task_mismatch");
        assert_eq!(journal.persist_reply_surface(surface.clone(), "🙂").await.unwrap(), [surface.clone()]);
        assert_eq!(journal.persist_reply_surface(surface.clone(), "ignored replay").await.unwrap(), [surface.clone()]);
        assert_eq!(journal.persist_reply_surface(make_surface("different content"), "bad").await.unwrap_err().code,
            "ai.agent_ui_conflict");
        let (raw, text): (String, String) = sqlx::query_as("SELECT charts_json,content FROM ai_chat_messages WHERE id='reply'")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(basic_surfaces(serde_json::from_str(&raw).unwrap()).collect::<Vec<_>>(), [(0, surface)]);
        assert_eq!(text, "🙂");
    }

    #[tokio::test]
    async fn agent_checkpoint_accounting_crosses_both_former_quotas_and_requires_its_owner() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE ai_agent_runs(task_id TEXT PRIMARY KEY, charged_bytes INTEGER);
             CREATE TABLE ai_agent_storage_budget(id INTEGER PRIMARY KEY, used_bytes INTEGER);
             INSERT INTO ai_agent_runs VALUES('task',134217727);
             INSERT INTO ai_agent_storage_budget VALUES(1,1073741823);
             CREATE TRIGGER account AFTER UPDATE OF charged_bytes ON ai_agent_runs BEGIN
             UPDATE ai_agent_storage_budget SET used_bytes=used_bytes+NEW.charged_bytes-OLD.charged_bytes;
             END;",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        let journal = AgentJournal::new(&pool, "thread", "task");
        journal.reserve_bytes(&mut tx, 1).await.unwrap();
        let totals: (i64, i64) = sqlx::query_as(
            "SELECT charged_bytes,used_bytes FROM ai_agent_runs CROSS JOIN ai_agent_storage_budget",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert_eq!(totals, (134217984, 1073742080));
        let missing = AgentJournal::new(&pool, "thread", "missing");
        assert_eq!(
            missing.reserve_bytes(&mut tx, 1).await.unwrap_err().code,
            "ai.agent_task_mismatch"
        );
        tx.rollback().await.unwrap();
    }
}
