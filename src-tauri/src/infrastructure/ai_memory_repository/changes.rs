use super::*;

async fn forget(c: &mut SqliteConnection, row: &SqliteRow) -> AppResult<()> {
    let key = fingerprint(row.get("scope"), row.get("topic"));
    sqlx::query("INSERT OR REPLACE INTO ai_memory_barriers VALUES(?,(SELECT COALESCE(max(seq),0) FROM ai_memory_events))")
        .bind(key).execute(&mut *c).await.map_err(db)?;
    sqlx::query("DELETE FROM ai_memory_entries WHERE id=?")
        .bind(row.get::<&str, _>("id"))
        .execute(c)
        .await
        .map_err(db)?;
    Ok(())
}
impl Memories<'_> {
    pub async fn change(&self, change: AiMemoryChange) -> AppResult<()> {
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let t = now();
        match change {
            AiMemoryChange::Configure { recall, contribute } => {
                sqlx::query("UPDATE ai_memory_settings SET recall=?,contribute=?")
                    .bind(recall)
                    .bind(contribute)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                if !contribute {
                    sqlx::query("UPDATE ai_memory_usage SET state='unknown' WHERE state IN ('sent','reviewing','selected')").execute(&mut *tx).await.map_err(db)?;
                    sqlx::query("UPDATE ai_memory_events SET state='cancelled',lease=NULL WHERE state IN ('running','pending','deferred','failed')").execute(&mut *tx).await.map_err(db)?;
                }
            }
            AiMemoryChange::Retry => {
                sqlx::query("UPDATE ai_memory_events SET state='pending',due=0,attempts=0,error=NULL WHERE state='failed' AND (SELECT contribute FROM ai_memory_settings)=1").execute(&mut *tx).await.map_err(db)?;
            }
            op => {
                let (id, rev) = match &op {
                    AiMemoryChange::Edit { id, revision, .. }
                    | AiMemoryChange::Lock { id, revision, .. }
                    | AiMemoryChange::Forget { id, revision } => (id, *revision),
                    _ => return Err(invalid()),
                };
                let row = sqlx::query("SELECT * FROM ai_memory_entries WHERE id=? AND revision=?")
                    .bind(id)
                    .bind(rev)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(db)?
                    .ok_or_else(conflict)?;
                match &op {
                    AiMemoryChange::Forget { .. } => forget(&mut tx, &row).await?,
                    AiMemoryChange::Edit { rule, .. } if valid_rule(rule) => {
                        sqlx::query("UPDATE ai_memory_entries SET rule=?,state='active',kind='explicit',revision=revision+1,cycle=cycle+1,uses=0,unused=0,last_use=NULL,archived=NULL,expires=NULL,confirmed=?,updated=?,last_seq=(SELECT COALESCE(max(seq),0) FROM ai_memory_events) WHERE id=?")
                          .bind(rule.trim()).bind(t).bind(t).bind(id).execute(&mut *tx).await.map_err(db)?;
                    }
                    AiMemoryChange::Lock { locked, .. } => {
                        sqlx::query("UPDATE ai_memory_entries SET locked=?,revision=revision+1,updated=?,last_seq=(SELECT COALESCE(max(seq),0) FROM ai_memory_events) WHERE id=?").bind(locked).bind(t).bind(id).execute(&mut *tx).await.map_err(db)?;
                    }
                    _ => return Err(invalid()),
                }
            }
        }
        sqlx::query("UPDATE ai_memory_settings SET epoch=epoch+1")
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)
    }

    pub async fn commit(
        &self,
        j: &Job,
        peers: &[Candidate],
        judgment: &Judgment,
        next: Option<i64>,
    ) -> AppResult<()> {
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        let current:Option<String>=sqlx::query_scalar("SELECT m.conversation_id FROM ai_memory_events e JOIN ai_chat_messages m ON m.id=e.source, ai_memory_settings s WHERE e.seq=? AND e.lease=? AND e.state='running' AND s.epoch=? AND s.contribute=1")
            .bind(j.seq).bind(&j.lease).bind(j.epoch).fetch_optional(&mut *tx).await.map_err(db)?;
        let Some(thread) = current else {
            return Err(conflict());
        };
        if !judgment.items.is_empty() && scope(&mut tx, &thread).await? != j.scope {
            return Err(conflict());
        }
        // The same transaction makes classified ignores idempotent too. Only
        // count comparable new requests, never a model retry or a new chunk.
        if j.cursor == 0
            && judgment.items.is_empty()
            && !sensitive(&j.content)
            && !prohibited(&j.content)
            && !temporary(&j.content)
        {
            for c in peers.iter().filter(|c| {
                c.state == "candidate"
                    && c.topic.chars().count() >= 2
                    && j.content.contains(&c.topic)
            }) {
                sqlx::query("UPDATE ai_memory_entries SET unused=unused+1 WHERE id=? AND revision=? AND kind='correction' AND locked=0")
                  .bind(&c.id).bind(c.revision).execute(&mut *tx).await.map_err(db)?;
            }
        }
        for (index, item) in judgment.items.iter().enumerate() {
            let (id, result) = apply(&mut tx, j, peers, item).await?;
            sqlx::query("INSERT INTO ai_memory_operations(event,part,item,entry,revision,result) VALUES(?,?,?,?,(SELECT revision FROM ai_memory_entries WHERE id=?),?)")
               .bind(j.seq).bind(j.cursor).bind(index as i64).bind(&id).bind(&id).bind(result).execute(&mut *tx).await.map_err(db)?;
        }
        if !judgment.items.is_empty() {
            // Count payloads independently of the chat database. Keep deletion available at capacity.
            let bytes:i64=sqlx::query_scalar("SELECT coalesce(sum(length(cast(topic AS blob))+length(cast(rule AS blob))+256),0)
                +(SELECT count(*)*128 FROM ai_memory_evidence)+(SELECT count(*)*128 FROM ai_memory_operations)
                +(SELECT count(*)*128 FROM ai_memory_usage)+(SELECT coalesce(sum(length(block)),0) FROM ai_memory_search_data)
                FROM ai_memory_entries").fetch_one(&mut *tx).await.map_err(db)?;
            if bytes >= 64 * 1024 * 1024
                && judgment.items.iter().any(|i| i.intent != Intent::Forget)
            {
                return Err(AppErrorDto::new("ai.memory_full", "本地记忆已满，请先清理"));
            }
            sqlx::query("UPDATE ai_memory_settings SET epoch=epoch+1")
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        sqlx::query("UPDATE ai_memory_events SET state=?,cursor=?,due=0,attempts=0,error=NULL,lease=NULL WHERE seq=?")
            .bind(if next.is_some(){"pending"}else{"done"}).bind(next.unwrap_or(j.cursor)).bind(j.seq).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)
    }
}

async fn apply(
    c: &mut SqliteConnection,
    j: &Job,
    peers: &[Candidate],
    p: &Proposal,
) -> AppResult<(String, &'static str)> {
    let scope = if p.personal { "" } else { &j.scope };
    if !p.personal && scope.is_empty() {
        return Err(invalid());
    }
    let peer = p
        .target
        .as_ref()
        .and_then(|id| peers.iter().find(|x| x.id == *id));
    let topic = peer.map_or(p.topic.trim(), |x| x.topic.as_str());
    let stale: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ai_memory_barriers WHERE fingerprint=? AND through_seq>=?)",
    )
    .bind(fingerprint(scope, topic))
    .bind(j.seq)
    .fetch_one(&mut *c)
    .await
    .map_err(db)?;
    if stale {
        return Ok((String::new(), "已忽略撤销前的旧请求"));
    }
    let row = sqlx::query("SELECT * FROM ai_memory_entries WHERE scope=? AND topic=?")
        .bind(scope)
        .bind(topic)
        .fetch_optional(&mut *c)
        .await
        .map_err(db)?;
    let id = row
        .as_ref()
        .map(|r| r.get::<String, _>("id"))
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let t = now();
    let expires = p
        .expires
        .as_ref()
        .map(|x| {
            chrono::DateTime::parse_from_rfc3339(x)
                .map(|d| d.timestamp())
                .map_err(|_| invalid())
        })
        .transpose()?;
    if expires.is_some_and(|v| v <= t) {
        return Ok((id, "该要求已过期"));
    }
    let explicit = matches!(p.intent, Intent::Remember | Intent::Replace);
    let mut cycle = 1;
    let mut opposite = false;
    let mut active = false;
    let mut prior_kind = "hint";
    if let Some(r) = &row {
        if r.get::<i64, _>("last_seq") >= j.seq && r.get::<&str, _>("kind") == "explicit"
            || r.get::<i64, _>("last_seq") > j.seq
        {
            return Ok((id, "已保留更新的记忆"));
        }
        if peer.is_some_and(|x| x.id != id || x.revision != r.get::<i64, _>("revision")) {
            return Err(conflict());
        }
        if r.get::<bool, _>("locked") {
            return Ok((id, "该记忆已锁定，请先在设置中解锁"));
        }
        if p.intent == Intent::Forget {
            if peer.is_none() {
                return Err(invalid());
            }
            forget(c, r).await?;
            return Ok((id, "已忘记"));
        }
        active = r.get::<&str, _>("state") == "active";
        prior_kind = r.get("kind");
        cycle = r.get("cycle");
        opposite = p.relation == Relation::Opposite
            || (p.relation == Relation::New && r.get::<&str, _>("rule") != p.rule)
            || p.intent == Intent::Replace;
        if opposite && explicit {
            cycle += 1;
        }
    } else {
        if p.target.is_some() || p.intent == Intent::Forget {
            return Err(conflict());
        }
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ai_memory_entries")
            .fetch_one(&mut *c)
            .await
            .map_err(db)?;
        if count >= 8192 {
            return Err(AppErrorDto::new(
                "ai.memory_full",
                "记忆容量不足，请清理后重试",
            ));
        }
        sqlx::query("INSERT INTO ai_memory_entries(id,scope,topic,rule,kind,state,confirmed,updated,last_seq) VALUES(?,?,?,?,?,'candidate',?,?,?)")
            .bind(&id).bind(scope).bind(topic).bind(&p.rule).bind("hint").bind(t).bind(t).bind(j.seq).execute(&mut *c).await.map_err(db)?;
    }
    if p.intent == Intent::Hint && (opposite || active) {
        return Ok((id, "已保留原有偏好"));
    }
    let direction = if opposite && !explicit {
        "opposite"
    } else if p.intent == Intent::Hint {
        "hint"
    } else {
        "same"
    };
    let added = sqlx::query("INSERT OR IGNORE INTO ai_memory_evidence VALUES(?,?,?,?)")
        .bind(&id)
        .bind(cycle)
        .bind(&j.source)
        .bind(direction)
        .execute(&mut *c)
        .await
        .map_err(db)?;
    if added.rows_affected() == 0 {
        return Ok((id, "同一来源已处理"));
    }
    let votes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_memory_evidence WHERE entry=? AND cycle=? AND direction=?",
    )
    .bind(&id)
    .bind(cycle)
    .bind(direction)
    .fetch_one(&mut *c)
    .await
    .map_err(db)?;
    let consensus = votes >= 2 && p.intent != Intent::Hint;
    if opposite && !explicit && !consensus {
        return Ok((id, "已记录不同意见，保留原规则"));
    }
    if opposite && !explicit {
        // Carry only the two new direction votes across the version boundary.
        sqlx::query("UPDATE ai_memory_evidence SET cycle=cycle+1,direction='same' WHERE entry=? AND cycle=? AND direction='opposite'").bind(&id).bind(cycle).execute(&mut *c).await.map_err(db)?;
        cycle += 1;
    }
    let promote =
        explicit || consensus || active || p.intent == Intent::Hint && votes >= 2 && !opposite;
    let replace = row.is_none() || opposite || explicit;
    let kind = if explicit {
        "explicit"
    } else if active && !opposite {
        prior_kind
    } else if consensus {
        "confirmed"
    } else if p.intent == Intent::Correct || prior_kind == "correction" {
        "correction"
    } else {
        "hint"
    };
    let changed = row.is_some()
        && (opposite
            || !active && promote
            || explicit
                && row.as_ref().is_some_and(|r| {
                    r.get::<&str, _>("rule") != p.rule
                        || r.get::<Option<i64>, _>("expires") != expires
                }));
    sqlx::query("UPDATE ai_memory_entries SET rule=CASE WHEN ? THEN ? ELSE rule END,kind=?,state=?,cycle=?,revision=revision+?,
        last_seq=?,updated=?,confirmed=?,unused=0,archived=NULL,expires=CASE WHEN ? THEN ? ELSE expires END,
        uses=CASE WHEN ? THEN 0 ELSE uses END,last_use=CASE WHEN ? THEN NULL ELSE last_use END WHERE id=?")
        .bind(replace).bind(&p.rule).bind(kind).bind(if promote{"active"}else{"candidate"}).bind(cycle).bind(i64::from(changed)).bind(j.seq).bind(t).bind(t)
        .bind(replace).bind(expires).bind(changed).bind(changed).bind(&id).execute(c).await.map_err(db)?;
    Ok((
        id,
        if !promote {
            "已记录候选"
        } else if opposite || changed && active {
            "已更新记忆"
        } else {
            "已记住"
        },
    ))
}
