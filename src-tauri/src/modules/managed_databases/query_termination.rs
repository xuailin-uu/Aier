use super::*;

fn unconfirmed() -> AppErrorDto {
    AppErrorDto::new(
        "database.cancel_unconfirmed",
        "客户端会话已关闭，无法确认服务器执行已终止；请检查服务器连接状态",
    )
    .retryable()
}

// This is bounded cleanup inside the session worker, never a detached task.
// Only its backend-issued thread id is accepted; verify the instance before
// issuing KILL because DNS/proxies can route physical connections differently.
pub(super) async fn terminate_remote(
    inner: &Inner,
    session: &Session,
    identity: &ServerIdentity,
) -> AppResult<()> {
    let parent = inner
        .connections
        .read()
        .get(&session.view.connection_id)
        .cloned()
        .ok_or_else(unconfirmed)?;
    let terminate = async {
        let _operation = inner
            .operation_slots
            .acquire()
            .await
            .map_err(|_| unconfirmed())?;
        let _metadata = parent
            .metadata_slot
            .acquire()
            .await
            .map_err(|_| unconfirmed())?;
        // Detach while the metadata gate is held. A timeout must drop the raw
        // socket, not return a dirty control connection to SQLx's idle pool.
        // min_idle=0 and this gate prevent a replacement from overlapping it.
        let mut control = parent
            .pool
            .acquire()
            .await
            .map_err(|_| unconfirmed())?
            .detach();
        let server_uuid: String = sqlx::query_scalar("SELECT @@server_uuid")
            .fetch_one(&mut control)
            .await
            .map_err(|_| unconfirmed())?;
        if uuid::Uuid::parse_str(&server_uuid).ok() != Some(identity.server_uuid) {
            return Err(unconfirmed());
        }
        // UUID persists across server restarts and thread ids may be reused.
        // A private, session-owned named lock proves this exact live connection
        // still owns the target id before any KILL is sent.
        let owner: Option<u64> = sqlx::query_scalar("SELECT CAST(IS_USED_LOCK(?) AS UNSIGNED)")
            .bind(identity.lock_name.as_str())
            .fetch_one(&mut control)
            .await
            .map_err(|_| unconfirmed())?;
        if owner != Some(u64::from(identity.thread_id)) {
            // A server-closed session has already released its private lock.
            // Confirm absence without sending KILL to a potentially reused id.
            if owner.is_none() {
                let count: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID=?",
                )
                .bind(identity.thread_id)
                .fetch_one(&mut control)
                .await
                .map_err(|_| unconfirmed())?;
                if count == 0 {
                    return Ok(());
                }
            }
            return Err(unconfirmed());
        }
        // Interpolation is only a u32 read from the owned server session; this
        // backend control path never accepts SQL or process ids from WebView.
        let kill = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "KILL CONNECTION {}",
            identity.thread_id
        )))
        .execute(&mut control)
        .await;
        if let Err(error) = kill {
            let missing = error
                .as_database_error()
                .and_then(|error| error.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
                .is_some_and(|error| error.number() == 1094);
            return if missing { Ok(()) } else { Err(unconfirmed()) };
        }
        // KILL acknowledgement only sets the server's kill flag. Wait for
        // actual thread removal with at most 20 delayed checks, not busy polling.
        for _ in 0..20 {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM information_schema.PROCESSLIST WHERE ID=?",
            )
            .bind(identity.thread_id)
            .fetch_one(&mut control)
            .await
            .map_err(|_| unconfirmed())?;
            if count == 0 {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(unconfirmed())
    };
    tokio::time::timeout(Duration::from_millis(1200), terminate)
        .await
        .unwrap_or_else(|_| Err(unconfirmed()))
}
