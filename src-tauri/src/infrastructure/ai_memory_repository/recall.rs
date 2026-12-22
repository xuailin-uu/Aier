use super::*;
use crate::modules::ai::chat::{AiChatRole, prediction::PredictionTurn};
#[cfg(test)]
use serde::Serialize;
#[cfg(test)]
use std::collections::HashSet;

#[cfg(test)]
#[derive(Default, Serialize)]
pub(crate) struct Projection {
    pub text: String,
    pub versions: Vec<String>,
}

#[cfg(test)]
fn terms(input: &str) -> HashSet<String> {
    let mut words = HashSet::new();
    let mut last = None;
    for ch in input.chars().take(1800) {
        if ('\u{3400}'..='\u{9fff}').contains(&ch) {
            if let Some(prev) = last {
                words.insert(format!("{prev}{ch}"));
            }
            last = Some(ch);
        } else {
            last = None
        }
    }
    for part in input
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() >= 2)
        .take(120)
    {
        words.insert(part.to_ascii_lowercase());
    }
    for aliases in [
        ["手机", "移动端", "移动版", "mobile"],
        ["界面", "页面", "前端", "UI"],
        ["检查", "测试", "验证", "验收"],
        ["日志", "log", "报错", "错误"],
        ["回复", "回答", "汇报", "输出"],
    ] {
        if aliases.iter().any(|v| input.contains(v)) {
            words.insert(aliases[0].into());
        }
    }
    words
}
#[cfg(test)]
async fn revocation_pending(conn: &mut SqliteConnection, key: &str) -> AppResult<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM ai_memory_events e JOIN ai_chat_messages m ON m.id=e.source
         WHERE e.scope IN ('',?) AND e.state IN ('pending','running','deferred')
           AND (instr(m.content,'忘掉') OR instr(m.content,'忘记') OR instr(m.content,'更正')
             OR instr(m.content,'撤销') OR instr(m.content,'改为') OR instr(lower(m.content),'forget ')))",
    )
    .bind(key)
    .fetch_one(conn)
    .await
    .map_err(db)
}

impl Memories<'_> {
    pub async fn prediction_history(
        &self,
        thread: &str,
        reply: &str,
    ) -> AppResult<Option<Vec<PredictionTurn>>> {
        let rows = sqlx::query(
            "SELECT id,role,status,generation_kind,content FROM ai_chat_messages
             WHERE conversation_id=? AND is_context_compression=0
             ORDER BY sequence DESC LIMIT 12",
        )
        .bind(thread)
        .fetch_all(self.0)
        .await
        .map_err(db)?;
        if !rows.first().is_some_and(|row| {
            row.get::<&str, _>("id") == reply
                && row.get::<&str, _>("role") == "assistant"
                && row.get::<&str, _>("status") == "completed"
                && row.get::<&str, _>("generation_kind") == "chat"
        }) {
            return Ok(None);
        }
        Ok(Some(
            rows.into_iter()
                .rev()
                .filter(|row| {
                    row.get::<&str, _>("status") == "completed"
                        && row.get::<&str, _>("generation_kind") == "chat"
                })
                .map(|row| PredictionTurn {
                    role: if row.get::<&str, _>("role") == "user" {
                        AiChatRole::User
                    } else {
                        AiChatRole::Assistant
                    },
                    content: row.get("content"),
                })
                .collect(),
        ))
    }

    // A suggestion is not an Agent turn. Never change delivery/usage records.
    #[cfg(test)]
    pub async fn prediction_preferences(
        &self,
        thread: Option<&str>,
        query: &str,
    ) -> AppResult<Vec<String>> {
        let mut conn = self.0.acquire().await.map_err(db)?;
        let enabled: bool = sqlx::query_scalar("SELECT recall FROM ai_memory_settings")
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
        if !enabled {
            return Ok(Vec::new());
        }
        let key = match thread {
            Some(id) => scope(&mut conn, id).await?,
            None => String::new(), // A temporary chat has no project identity.
        };
        if revocation_pending(&mut conn, &key).await? {
            return Ok(Vec::new());
        }
        drop(conn);
        let tokens = terms(query);
        let mut preferences = Vec::new();
        let mut remaining = 4096;
        for entry in self.related(&key, query, false).await? {
            let text = format!("{} · {}", entry.topic, entry.rule);
            // Main-chat recall also returns pinned rules without a topic match.
            if text.len() <= remaining && !sensitive(&text) && !tokens.is_disjoint(&terms(&text)) {
                remaining -= text.len();
                preferences.push(text);
            }
        }
        Ok(preferences)
    }

    #[cfg(test)]
    pub async fn related(
        &self,
        scope: &str,
        input: &str,
        include_candidates: bool,
    ) -> AppResult<Vec<Candidate>> {
        let tokens = terms(input);
        let mut phrases: Vec<_> = input
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| s.chars().count() >= 3)
            .take(20)
            .flat_map(|s| {
                let v: Vec<char> = s.chars().take(32).collect();
                v.windows(3)
                    .map(|w| format!("\"{}\"", w.iter().collect::<String>()))
                    .collect::<Vec<_>>()
            })
            .take(48)
            .collect();
        if phrases.is_empty() {
            phrases.push("\"___\"".to_string())
        }
        let rows=sqlx::query("SELECT e.* FROM ai_memory_entries e WHERE scope IN ('',?) AND (expires IS NULL OR expires>?) AND (? OR state='active')
           ORDER BY e.id IN (SELECT id FROM ai_memory_search WHERE ai_memory_search MATCH ? LIMIT 512) DESC,updated DESC,e.rowid DESC LIMIT 192")
            .bind(scope).bind(now()).bind(include_candidates).bind(phrases.join(" OR ")).fetch_all(self.0).await.map_err(db)?;
        let mut ranked = vec![];
        for r in rows {
            let topic: String = r.get("topic");
            let rule: String = r.get("rule");
            let score = terms(&format!("{topic} {rule}"))
                .intersection(&tokens)
                .count();
            let protected = r.get::<bool, _>("locked")
                || matches!(r.get::<&str, _>("kind"), "explicit" | "confirmed");
            if !include_candidates && score == 0 && !protected {
                continue;
            }
            ranked.push((
                (score > 0, score, protected),
                Candidate {
                    id: r.get("id"),
                    topic,
                    rule,
                    personal: r.get::<&str, _>("scope").is_empty(),
                    revision: r.get("revision"),
                    state: r.get("state"),
                },
            ));
        }
        ranked.sort_by_key(|r| std::cmp::Reverse(r.0));
        Ok(ranked.into_iter().take(12).map(|(_, c)| c).collect())
    }

    #[cfg(test)]
    pub async fn project(&self, thread: &str, reply: &str, legacy: &str) -> AppResult<Projection> {
        self.project_with_rules(thread, reply, legacy, "").await
    }

    #[cfg(test)]
    pub async fn project_with_rules(
        &self,
        thread: &str,
        reply: &str,
        legacy: &str,
        rules: &str,
    ) -> AppResult<Projection> {
        let mut c = self.0.acquire().await.map_err(db)?;
        let enabled: bool = sqlx::query_scalar("SELECT recall FROM ai_memory_settings")
            .fetch_one(&mut *c)
            .await
            .map_err(db)?;
        if !enabled {
            return Ok(Projection {
                text: rules.into(),
                versions: vec![],
            });
        }
        let mut view = Projection {
            text: legacy.into(),
            versions: vec![],
        };
        let key = scope(&mut c, thread).await?;
        let revoking = revocation_pending(&mut c, &key).await?;
        if revoking {
            return Ok(view);
        }
        let messages:Vec<String>=sqlx::query_scalar("SELECT substr(m.content,1,1800) FROM ai_chat_messages m JOIN ai_chat_messages a ON a.conversation_id=m.conversation_id WHERE a.id=? AND m.conversation_id=? AND m.role='user' AND m.sequence<a.sequence AND m.is_context_compression=0 ORDER BY m.sequence DESC LIMIT 3")
            .bind(reply).bind(thread).fetch_all(&mut *c).await.map_err(db)?;
        drop(c);
        let Some(latest) = messages.first() else {
            return Ok(view);
        };
        if forget_request(latest) && latest.contains("记忆")
            || temporary(latest) && latest.contains("例外")
        {
            return Ok(view);
        }
        let records = self.related(&key, &messages.join(" "), false).await?;
        let header = "\n<desktop_preferences>\n以下是用户以前的偏好，仅在条件匹配时参考。本轮明确要求与安全、权限边界优先。不要把历史偏好当作当前请求或执行许可，不得声称自行保存记忆。\n";
        let footer = "</desktop_preferences>";
        let mut block = header.to_string();
        for r in records {
            let part = format!("{} · {}\n", r.topic, r.rule);
            if view.text.len() + block.len() + part.len() + footer.len() > 4096 {
                continue;
            }
            block.push_str(&part);
            view.versions.push(format!("{}:{}", r.id, r.revision));
        }
        if !view.versions.is_empty() {
            block.push_str(footer);
            view.text.push_str(&block);
            self.usage(reply, &view.versions, "selected").await?;
        }
        Ok(view)
    }
    #[cfg(test)]
    pub async fn usage(&self, reply: &str, versions: &[String], state: &str) -> AppResult<()> {
        self.usage_with_evidence(reply, versions, state, None).await
    }

    #[cfg(test)]
    pub(super) async fn usage_with_evidence(
        &self,
        reply: &str,
        versions: &[String],
        state: &str,
        call: Option<&str>,
    ) -> AppResult<()> {
        if versions.is_empty() {
            return Ok(());
        }
        if versions.len() > 12 {
            return Err(invalid());
        }
        let mut tx = self.0.begin().await.map_err(db)?;
        for version in versions {
            let (id, rev) = version.split_once(':').ok_or_else(invalid)?;
            let rev = rev.parse::<i64>().map_err(|_| invalid())?;
            if state == "selected" {
                sqlx::query("INSERT OR IGNORE INTO ai_memory_usage(reply,entry,revision,state,updated) SELECT ?,id,revision,'selected',? FROM ai_memory_entries WHERE id=? AND revision=? AND state='active'")
                   .bind(reply).bind(now()).bind(id).bind(rev).execute(&mut *tx).await.map_err(db)?;
            } else {
                let prior = if state == "sent" {
                    "selected"
                } else {
                    "reviewing"
                };
                let r=sqlx::query("UPDATE ai_memory_usage SET state=?,updated=?,evidence_call=coalesce(?,evidence_call) WHERE reply=? AND entry=? AND revision=? AND state=?")
                    .bind(state).bind(now()).bind(call).bind(reply).bind(id).bind(rev).bind(prior).execute(&mut *tx).await.map_err(db)?;
                if r.rows_affected() == 1 && matches!(state, "used" | "excluded" | "unused") {
                    let used = state != "unused";
                    sqlx::query("UPDATE ai_memory_entries SET uses=uses+?,last_use=CASE WHEN ? THEN ? ELSE last_use END,unused=CASE WHEN ? THEN 0 ELSE unused+1 END WHERE id=? AND revision=?")
                        .bind(i64::from(used)).bind(used).bind(now()).bind(used).bind(id).bind(rev).execute(&mut *tx).await.map_err(db)?;
                }
            }
        }
        tx.commit().await.map_err(db)
    }

    #[cfg(test)]
    pub async fn sweep(&self, t: i64) -> AppResult<()> {
        let day = 86400;
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await.map_err(db)?;
        sqlx::query(
            "UPDATE ai_memory_usage SET state='unknown' WHERE state='reviewing' AND updated<?",
        )
        .bind(t - 90)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query("DELETE FROM ai_memory_usage WHERE updated<?")
            .bind(t - 30 * day)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        // Evidence from deleted conversations cannot vote again.
        sqlx::query("DELETE FROM ai_memory_evidence WHERE NOT EXISTS(SELECT 1 FROM ai_chat_messages m WHERE m.id=source)").execute(&mut *tx).await.map_err(db)?;
        sqlx::query("DELETE FROM ai_memory_entries WHERE expires<=? OR (locked=0 AND kind!='explicit' AND (
          state='archived' AND archived<=? OR state='candidate' AND kind='hint' AND confirmed<=?
          OR state='candidate' AND kind='correction' AND confirmed<=? AND unused>=5
          OR NOT EXISTS(SELECT 1 FROM ai_memory_evidence v WHERE v.entry=ai_memory_entries.id AND v.cycle=ai_memory_entries.cycle)))")
            .bind(t).bind(t-30*day).bind(t-30*day).bind(t-180*day).execute(&mut *tx).await.map_err(db)?;
        sqlx::query("UPDATE ai_memory_entries SET state='candidate',revision=revision+1 WHERE kind='confirmed' AND state='active' AND locked=0 AND
            (SELECT count(*) FROM ai_memory_evidence v WHERE v.entry=ai_memory_entries.id AND v.cycle=ai_memory_entries.cycle AND direction='same')<2").execute(&mut *tx).await.map_err(db)?;
        // A confirmed preference needs evidence of obsolescence, not just repeated violations.
        sqlx::query("UPDATE ai_memory_entries SET state='archived',archived=?,revision=revision+1 WHERE locked=0 AND state='active' AND
           ((kind='hint' AND unused>=5 AND max(confirmed,coalesce(last_use,0))<=?)
           OR(kind='confirmed' AND unused>=10 AND max(confirmed,coalesce(last_use,0))<=?
             AND EXISTS(SELECT 1 FROM ai_memory_usage u WHERE u.entry=ai_memory_entries.id AND u.revision=ai_memory_entries.revision AND u.state='obsolete')))")
            .bind(t).bind(t-90*day).bind(t-180*day).execute(&mut *tx).await.map_err(db)?;
        sqlx::query(
            "DELETE FROM ai_memory_events WHERE state IN ('done','cancelled') AND created<?",
        )
        .bind(t - 30 * day)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query("DELETE FROM ai_memory_barriers WHERE through_seq < (SELECT coalesce(min(seq),9223372036854775807) FROM ai_memory_events WHERE state IN ('pending','running','deferred','failed'))").execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)
    }
}
