use super::*;

macro_rules! prior_operations {
    () => { "
    FROM ai_agent_operations o JOIN ai_agent_runs r ON r.task_id=o.task_id
    WHERE r.thread_id IN (SELECT value FROM json_each(?))
      AND o.name NOT IN ('sandbox.origin','sandbox.source','sandbox.verify','sandbox.payload',
        'sandbox.clarification','skills.browse','skills.activation')
      AND NOT CASE WHEN o.name='manage_mcp' AND json_valid(o.arguments)
          THEN COALESCE(json_extract(o.arguments,'$.action') IN ('search','inspect','list','describe'), false)
          ELSE false END" };
}

macro_rules! receipt_state {
    () => {
        "
    CASE
      WHEN json_valid(o.receipt) IS NOT 1 THEN 'unknown'
      WHEN json_type(o.receipt) IS NOT 'array' OR json_array_length(o.receipt) <> 2
        OR json_type(o.receipt,'$[0]') IS NOT 'text'
        OR json_type(o.receipt,'$[1]') NOT IN ('true','false') THEN 'unknown'
      WHEN json_type(o.receipt,'$[1]')='true' THEN 'failed'
      WHEN o.name='ssh_bash' THEN CASE
        WHEN json_valid(json_extract(o.receipt,'$[0]')) IS NOT 1 THEN 'unknown'
        WHEN json_extract(json_extract(o.receipt,'$[0]'),'$.status')='completed'
          AND json_type(json_extract(o.receipt,'$[0]'),'$.exitCode')='integer'
          AND json_type(json_extract(o.receipt,'$[0]'),'$.operationId')='text'
          THEN 'confirmed' ELSE 'unknown' END
      ELSE 'confirmed' END"
    };
}

impl AgentJournal {
    pub(crate) fn with_team_priors(mut self, runs: &[String]) -> Self {
        self.team_priors = runs.to_vec();
        self
    }

    pub(crate) async fn team_handoff_receipts(
        &self,
        runs: &[String],
    ) -> AppResult<Option<(String, Vec<(String, String)>)>> {
        if runs.is_empty() {
            return Ok(None);
        }
        self.verify_owner(true).await?;
        if runs
            .iter()
            .any(|id| id == &self.thread || !self.team_priors.contains(id))
        {
            return Err(uncertain_operation());
        }
        let selected: Option<(String, String)> = sqlx::query_as(
            "SELECT prior.thread_id, prior.task_id
             FROM ai_agent_runs prior
             JOIN ai_chat_messages message ON message.id=prior.assistant_id
                 AND message.conversation_id=prior.thread_id AND message.agent_task_id=prior.task_id
             JOIN ai_agent_runs current ON current.task_id=? AND current.thread_id=?
             WHERE prior.thread_id IN (SELECT value FROM json_each(?))
               AND message.status IN ('cancelled','failed','interrupted','completed')
               AND json_extract(current.options,'$.group')=json_extract(prior.options,'$.group')
               AND json_extract(current.options,'$.group')=json_extract(prior.options,'$.directories.project.group_id')
               AND json_extract(current.options,'$.directories.project')=json_extract(prior.options,'$.directories.project')
               AND EXISTS(SELECT 1 FROM ai_agent_operations o WHERE o.task_id=prior.task_id
                          AND o.name='sandbox.change' AND json_type(o.receipt)='array' AND o.receipt->>1=0)
             ORDER BY prior.rowid DESC LIMIT 1",
        )
        .bind(&self.task)
        .bind(&self.thread)
        .bind(json!(runs).to_string())
        .fetch_optional(&self.pool)
        .await
        .app_error("ai.chat_read_failed", "无法核对交接任务与项目目录")?;
        let Some((thread, task)) = selected else {
            return Ok(None);
        };
        let prior = Self::new(&self.pool, &thread, &task);
        let rows = prior.read_sandbox_receipts(true).await?;
        Ok(Some((thread, rows)))
    }

    pub(crate) fn has_team_priors(&self) -> bool {
        !self.team_priors.is_empty()
    }

    pub(crate) async fn check_team_prior_operations(
        pool: &SqlitePool,
        runs: &[String],
    ) -> AppResult<()> {
        if runs.is_empty() {
            return Ok(());
        }
        let uncertain: bool = sqlx::query_scalar(concat!(
            "SELECT EXISTS(SELECT 1 ",
            prior_operations!(),
            " AND (",
            receipt_state!(),
            ")='unknown')"
        ))
        .bind(json!(runs).to_string())
        .fetch_one(pool)
        .await
        .app_error("ai.chat_read_failed", "无法核对前次群组操作")?;
        if uncertain {
            return Err(uncertain_operation());
        }
        Ok(())
    }

    pub(super) async fn team_operation_receipt(
        &self,
        tx: &mut sqlx::SqliteConnection,
        name: &str,
        args: &str,
    ) -> AppResult<Option<sqlx::sqlite::SqliteRow>> {
        let row = sqlx::query(concat!(
            "SELECT o.receipt, ", receipt_state!(), " AS state ", prior_operations!(),
            " AND o.name=? AND o.arguments=?
              ORDER BY state='unknown' DESC, state='confirmed' DESC, r.rowid DESC, o.rowid DESC LIMIT 1"
        ))
            .bind(json!(&self.team_priors).to_string())
            .bind(name)
            .bind(args)
            .fetch_optional(tx)
            .await
            .app_error("ai.chat_read_failed", "无法核对群组步骤的工具回执")?;
        match row.as_ref().map(|r| r.get::<&str, _>("state")) {
            Some("confirmed") => Ok(row),
            Some("failed") | None => Ok(None),
            _ => Err(uncertain_operation()),
        }
    }

    pub(crate) async fn previous_team_command(
        &self,
        id: &str,
        key: &Value,
    ) -> AppResult<Option<String>> {
        self.verify_owner(true).await?;
        let mut connection = self
            .pool
            .acquire()
            .await
            .app_error("ai.chat_read_failed", "无法核对群组命令")?;
        let recorded: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM ai_agent_operations WHERE task_id=? AND call_id=?)",
        )
        .bind(&self.task)
        .bind(id)
        .fetch_one(&mut *connection)
        .await
        .app_error("ai.chat_read_failed", "无法核对当前命令")?;
        if recorded {
            return Ok(None);
        }
        let Some(prior) = self
            .team_operation_receipt(&mut connection, "sandbox.change", &key.to_string())
            .await?
        else {
            return Ok(None);
        };
        let (record, _): (String, bool) =
            serde_json::from_str(prior.get("receipt")).map_err(|_| uncertain_operation())?;
        Ok(Some(record))
    }
}

pub(super) fn replay(name: &str, receipt: String) -> AppResult<String> {
    if !matches!(name, "sandbox.change" | "host.windows.execute" | "ssh_bash") {
        return Ok(receipt);
    }
    let (payload, _): (String, bool) =
        serde_json::from_str(&receipt).map_err(|_| uncertain_operation())?;
    let mut value: Value = serde_json::from_str(&payload).map_err(|_| uncertain_operation())?;
    let result = if name == "sandbox.change" {
        if let Some(change) = value.as_object_mut() {
            change.remove("work_blocks");
        }
        value.get_mut("result").ok_or_else(uncertain_operation)?
    } else {
        &mut value
    };
    if name == "ssh_bash" {
        if !result.is_object() {
            return Err(uncertain_operation());
        }
        result["reused"] = json!(true);
    } else if result["receipt"].get("exitCode").is_some() {
        result["receipt"]["reused"] = json!(true);
        if let Some(text) = result["output"].as_str() {
            result["output"] = json!(format!("[沿用历史回执，本轮未重新执行]\n{text}"));
        }
    } else {
        return Ok(receipt);
    }
    Ok(json!([value.to_string(), false]).to_string())
}

#[cfg(test)]
impl AgentJournal {
    pub(crate) async fn team_test_journals() -> (SqlitePool, AgentJournal, AgentJournal) {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE ai_agent_runs(task_id TEXT PRIMARY KEY, thread_id TEXT, assistant_id TEXT, charged_bytes INTEGER);
             CREATE TABLE ai_chat_messages(id TEXT PRIMARY KEY, conversation_id TEXT, agent_task_id TEXT, status TEXT);
             CREATE TABLE ai_agent_operations(task_id TEXT, call_id TEXT, name TEXT, arguments TEXT, receipt TEXT, PRIMARY KEY(task_id,call_id));
             INSERT INTO ai_agent_runs VALUES('first','history','m1',0),('next','retry','m2',0);
             INSERT INTO ai_chat_messages VALUES('m1','history','first','streaming'),('m2','retry','next','streaming');"
        ).execute(&pool).await.unwrap();
        let previous = vec!["history".to_owned()];
        let first = AgentJournal::new(&pool, "history", "first");
        let next = AgentJournal::new(&pool, "retry", "next").with_team_priors(&previous);
        (pool, first, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn team_handoff_requires_a_terminal_matching_task_and_the_same_bound_project() {
        let (pool, first, next) = AgentJournal::team_test_journals().await;
        sqlx::query("ALTER TABLE ai_agent_runs ADD COLUMN options TEXT")
            .execute(&pool)
            .await
            .unwrap();
        let root = json!({"group":"p","directories":{"project":{"group_id":"p","path":"safe","identity":"one"}}});
        sqlx::query("UPDATE ai_agent_runs SET options=?")
            .bind(root.to_string())
            .execute(&pool)
            .await
            .unwrap();
        let history = ["history".to_owned()];
        let key = json!({"tool":"edit_file"});
        first
            .begin_operation("change", "sandbox.change", &key)
            .await
            .unwrap();
        first
            .finish_operation("change", "saved", false)
            .await
            .unwrap();
        first
            .begin_operation("pending", "sandbox.change", &json!({"tool":"execute"}))
            .await
            .unwrap();
        assert!(
            next.team_handoff_receipts(&history)
                .await
                .unwrap()
                .is_none()
        );
        sqlx::query("UPDATE ai_chat_messages SET status='cancelled' WHERE id='m1'")
            .execute(&pool)
            .await
            .unwrap();
        let (id, rows) = next.team_handoff_receipts(&history).await.unwrap().unwrap();
        assert_eq!(id, "history");
        assert_eq!(rows, vec![("sandbox.change".into(), "saved".into())]);
        assert!(
            next.team_handoff_receipts(&["other".to_owned()])
                .await
                .is_err()
        );
        assert!(
            AgentJournal::check_team_prior_operations(&pool, &history)
                .await
                .is_err()
        );
        sqlx::query("UPDATE ai_agent_runs SET options=json_set(options,'$.directories.project.identity','two') WHERE task_id='next'")
            .execute(&pool).await.unwrap();
        assert!(
            next.team_handoff_receipts(&history)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn team_retries_do_not_redispatch_unknown_or_completed_writes() {
        let (pool, first, next) = AgentJournal::team_test_journals().await;
        let previous = vec!["history".into()];
        let args = json!({"path":"fixture","version":1});
        AgentJournal::check_team_prior_operations(&pool, &previous)
            .await
            .unwrap();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("write-count");
        if first
            .begin_mcp_operation("a", "write", &args)
            .await
            .unwrap()
            .is_none()
        {
            std::fs::write(&file, b"1").unwrap();
        }
        assert_eq!(
            AgentJournal::check_team_prior_operations(&pool, &previous)
                .await
                .unwrap_err()
                .code,
            "ai.agent_operation_uncertain"
        );
        AgentJournal::check_team_prior_operations(&pool, &["unrelated".to_owned()])
            .await
            .unwrap();
        first
            .finish_operation("a", "published", false)
            .await
            .unwrap();
        AgentJournal::check_team_prior_operations(&pool, &previous)
            .await
            .unwrap();
        let recovered = next.begin_mcp_operation("b", "write", &args).await.unwrap();
        if recovered.is_none() {
            std::fs::write(&file, b"2").unwrap();
        }
        assert_eq!(recovered, Some(("published".into(), false)));
        assert_eq!(std::fs::read(&file).unwrap(), b"1");
        assert!(
            next.begin_mcp_operation("changed", "write", &json!({"path":"fixture","version":2}))
                .await
                .unwrap()
                .is_none()
        );
        let fresh = AgentJournal::new(&pool, "retry", "next");
        assert!(
            fresh
                .begin_mcp_operation("independent", "write", &args)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn team_retries_reject_partial_receipts_even_at_the_point_of_dispatch() {
        let (pool, first, next) = AgentJournal::team_test_journals().await;
        let args = json!({"document":"fixture"});
        first
            .begin_mcp_operation("original", "write", &args)
            .await
            .unwrap();
        for broken in [
            "not json",
            "null",
            "{}",
            "[]",
            r#"["missing flag"]"#,
            r#"["ok",0]"#,
            r#"[null,false]"#,
            r#"["ok",false,1]"#,
        ] {
            sqlx::query("UPDATE ai_agent_operations SET receipt=? WHERE task_id='first'")
                .bind(broken)
                .execute(&pool)
                .await
                .unwrap();
            let error = AgentJournal::check_team_prior_operations(&pool, &["history".into()])
                .await
                .unwrap_err();
            assert_eq!(error.code, "ai.agent_operation_uncertain", "{broken}");
            let error = next
                .begin_mcp_operation("retry", "write", &args)
                .await
                .unwrap_err();
            assert_eq!(error.code, "ai.agent_operation_uncertain", "{broken}");
        }
        let submitted: i64 =
            sqlx::query_scalar("SELECT count(*) FROM ai_agent_operations WHERE task_id='next'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(submitted, 0);
    }

    #[tokio::test]
    async fn team_queries_read_new_host_values_and_external_calls_keep_prior_receipts() {
        let (_pool, first, next) = AgentJournal::team_test_journals().await;
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("state");
        for action in ["inspect", "search", "list", "describe"] {
            let args = json!({"action":action});
            for (journal, state) in [(&first, "before"), (&next, "after")] {
                std::fs::write(&source, state).unwrap();
                let value = match journal
                    .begin_mcp_operation(action, "manage_mcp", &args)
                    .await
                    .unwrap()
                {
                    Some((out, _)) => out,
                    None => {
                        let out = std::fs::read_to_string(&source).unwrap();
                        journal.finish_operation(action, &out, false).await.unwrap();
                        out
                    }
                };
                assert_eq!(value, state);
            }
        }
        for (id, name, args) in [
            ("external", "read_file", json!({"action":"list"})),
            (
                "plugin",
                "manage_mcp",
                json!({"action":"call","tool":"get_data"}),
            ),
        ] {
            first.begin_mcp_operation(id, name, &args).await.unwrap();
            first
                .finish_operation(id, "confirmed", false)
                .await
                .unwrap();
            assert_eq!(
                next.begin_mcp_operation(id, name, &args).await.unwrap(),
                Some(("confirmed".into(), false))
            );
        }
    }

    #[tokio::test]
    async fn team_incomplete_remote_execution_cannot_trigger_a_second_call() {
        let (pool, first, next) = AgentJournal::team_test_journals().await;
        let args = json!({"request":{"operation":"run","command":"test"}});
        first.begin_ssh_operation("old", &args).await.unwrap();
        for status in ["running", "executionUnknown", "completed", "unexpected"] {
            let output = json!({"status":status,"operationId":"a"}).to_string();
            sqlx::query("UPDATE ai_agent_operations SET receipt=? WHERE task_id='first'")
                .bind(json!([output, false]).to_string())
                .execute(&pool)
                .await
                .unwrap();
            assert_eq!(
                AgentJournal::check_team_prior_operations(&pool, &["history".into()])
                    .await
                    .unwrap_err()
                    .code,
                "ai.agent_operation_uncertain",
                "{status}"
            );
            assert_eq!(
                next.begin_ssh_operation("new", &args)
                    .await
                    .unwrap_err()
                    .code,
                "ai.agent_operation_uncertain",
                "{status}"
            );
        }
    }

    #[tokio::test]
    async fn team_reused_remote_and_windows_results_are_marked_as_historical() {
        let (_pool, first, retry) = AgentJournal::team_test_journals().await;
        let args = json!({"command":"published"});
        for (name, output) in [
            (
                "ssh_bash",
                json!({"operationId":"1","status":"completed","exitCode":0}),
            ),
            (
                "host.windows.execute",
                json!({"output":"done","receipt":{"exitCode":0}}),
            ),
        ] {
            first.begin_operation(name, name, &args).await.unwrap();
            first
                .finish_operation(name, &output.to_string(), false)
                .await
                .unwrap();
            let (raw, failed) = retry
                .begin_operation(name, name, &args)
                .await
                .unwrap()
                .unwrap();
            let value: Value = serde_json::from_str(&raw).unwrap();
            let receipt = value.get("receipt").unwrap_or(&value);
            assert!(!failed);
            assert_eq!(receipt["reused"], true);
            assert_eq!(receipt["exitCode"], 0);
        }
    }
}
