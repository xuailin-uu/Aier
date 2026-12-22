use chrono::Utc;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::error::{AppErrorDto, AppResult, ResultExt};

#[derive(Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(crate) struct BoundDirectory {
    pub group_id: String,
    pub path: String,
    pub identity: Option<String>,
}

pub(crate) struct AiScopeRepository<'a>(pub &'a SqlitePool);

impl AiScopeRepository<'_> {
    pub async fn save_project(
        &self,
        id: &str,
        name: &str,
        path: Option<&str>,
        identity: Option<&str>,
        marker: Option<&str>,
        attach: bool,
    ) -> AppResult<()> {
        let occupied = || AppErrorDto::new("ai.project_directory_in_use", "此目录已绑定到其他项目");
        if let Some(owner) = marker.filter(|owner| *owner != id) {
            // Managed projects may still be registered under a different spelling or path.
            let bound: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ai_chat_groups WHERE id=? AND project_directory IS NOT NULL)")
                .bind(owner).fetch_one(self.0).await.app_error("ai.chat_read_failed", "无法核对目录归属")?;
            if bound {
                return Err(occupied());
            }
        }
        let now = Utc::now().to_rfc3339();
        let result = if attach {
            sqlx::query("UPDATE ai_chat_groups SET name=?,project_directory=?,directory_identity=?,updated_at=? WHERE id=? AND project_directory IS NULL")
                .bind(name).bind(path).bind(identity).bind(&now).bind(id).execute(self.0).await
        } else {
            sqlx::query("INSERT INTO ai_chat_groups(id,name,project_directory,directory_identity,sort_order,created_at,updated_at) SELECT ?,?,?,?,COALESCE(MAX(sort_order)+1,0),?,? FROM ai_chat_groups")
                .bind(id).bind(name).bind(path).bind(identity).bind(&now).bind(&now).execute(self.0).await
        };
        match result {
            Ok(result) if result.rows_affected() == 1 => Ok(()),
            Err(sqlx::Error::Database(error)) if error.is_unique_violation() => Err(occupied()),
            _ => Err(AppErrorDto::new("ai.chat_write_failed", "无法保存项目")),
        }
    }

    pub async fn directory(&self, group: &str) -> AppResult<Option<BoundDirectory>> {
        let row = sqlx::query(
            "SELECT project_directory,directory_identity FROM ai_chat_groups WHERE id=?",
        )
        .bind(group)
        .fetch_optional(self.0)
        .await
        .app_error("ai.chat_read_failed", "无法读取工作范围")?
        .ok_or_else(|| AppErrorDto::new("ai.chat_group_not_found", "项目不存在"))?;
        Ok(row
            .get::<Option<String>, _>("project_directory")
            .map(|path| BoundDirectory {
                group_id: group.into(),
                path,
                identity: row.get("directory_identity"),
            }))
    }

    pub async fn detach(&self, group: &str) -> AppResult<()> {
        sqlx::query("UPDATE ai_chat_groups SET project_directory=NULL,directory_identity=NULL,updated_at=? WHERE id=?")
            .bind(Utc::now().to_rfc3339()).bind(group).execute(self.0).await
            .app_error("ai.chat_write_failed", "无法移除项目目录关联")?;
        Ok(())
    }

    pub async fn additional(&self, conversation: &str) -> AppResult<Option<BoundDirectory>> {
        let row = sqlx::query("SELECT additional_directory,additional_directory_identity FROM ai_chat_conversations WHERE id=?")
            .bind(conversation).fetch_one(self.0).await.app_error("ai.chat_read_failed", "无法读取会话操作目录")?;
        Ok(row
            .get::<Option<String>, _>("additional_directory")
            .map(|path| BoundDirectory {
                group_id: conversation.into(),
                path,
                identity: row.get("additional_directory_identity"),
            }))
    }

    pub async fn set_additional(
        &self,
        conversation: &str,
        directory: Option<(&str, &str)>,
    ) -> AppResult<()> {
        let (path, identity) = directory.unzip();
        sqlx::query("UPDATE ai_chat_conversations SET additional_directory=?,additional_directory_identity=? WHERE id=?")
            .bind(path).bind(identity).bind(conversation).execute(self.0).await
            .app_error("ai.chat_write_failed", "无法保存会话操作目录")?;
        Ok(())
    }

    pub async fn bind(
        &self,
        path: &str,
        identity: &str,
        leaf: &str,
        marker: Option<&str>,
        limit: usize,
    ) -> AppResult<String> {
        let mut tx = self
            .0
            .begin()
            .await
            .app_error("ai.chat_write_failed", "无法绑定工作范围")?;
        let rows=sqlx::query("SELECT id,name,project_directory,directory_identity FROM ai_chat_groups ORDER BY sort_order")
            .fetch_all(&mut *tx).await.app_error("ai.chat_read_failed","无法读取已有工作范围")?;
        let mut existing = None;
        for row in &rows {
            let group: String = row.get("id");
            let stored: Option<String> = row.get("directory_identity");
            if stored.as_deref() == Some(identity) {
                existing = Some(group.clone());
            }
            let recorded_path: Option<String> = row.get("project_directory");
            if !recorded_path.as_deref().is_some_and(|recorded| {
                recorded == path || (cfg!(windows) && recorded.eq_ignore_ascii_case(path))
            }) {
                continue;
            }
            if stored.is_none() && marker == Some(group.as_str()) {
                return Ok(group);
            }
            if stored.as_deref() != Some(identity) {
                // The name now points to another directory. Its previous conversations
                // retain their group and cannot reach the replacement directory.
                sqlx::query("UPDATE ai_chat_groups SET project_directory=NULL WHERE id=?")
                    .bind(group)
                    .execute(&mut *tx)
                    .await
                    .app_error("ai.chat_write_failed", "无法更新已替换的目录")?;
            }
        }
        let now = Utc::now().to_rfc3339();
        let id = if let Some(group) = existing {
            sqlx::query("UPDATE ai_chat_groups SET project_directory=? WHERE id=?")
                .bind(path)
                .bind(&group)
                .execute(&mut *tx)
                .await
                .app_error("ai.chat_write_failed", "无法更新目录绑定")?;
            group
        } else {
            if rows.len() >= limit {
                return Err(AppErrorDto::new(
                    "ai.chat_group_limit",
                    "项目数量已达到上限",
                ));
            }
            let mut display = leaf.to_owned();
            for suffix in 2..=rows.len() + 2 {
                if !rows
                    .iter()
                    .any(|row| row.get::<&str, _>("name").eq_ignore_ascii_case(&display))
                {
                    break;
                }
                display = format!("{leaf} ({suffix})");
            }
            let group = Uuid::new_v4().to_string();
            sqlx::query("INSERT INTO ai_chat_groups(id,name,project_directory,directory_identity,sort_order,created_at,updated_at) SELECT ?,?,?,?,COALESCE(MAX(sort_order)+1,0),?,? FROM ai_chat_groups")
                .bind(&group).bind(display).bind(path).bind(identity).bind(&now).bind(&now)
                .execute(&mut *tx).await.app_error("ai.chat_write_failed","无法保存目录范围")?;
            group
        };
        tx.commit()
            .await
            .app_error("ai.chat_write_failed", "无法提交工作范围")?;
        Ok(id)
    }

    pub async fn remember(&self, group: &str, conversation: &str) -> AppResult<()> {
        // An ordinary chat must not displace the last resumable Agent conversation.
        sqlx::query("UPDATE ai_chat_groups SET last_agent_conversation_id=? WHERE id=? AND last_agent_conversation_id IS NOT ? AND EXISTS (SELECT 1 FROM ai_chat_conversations WHERE id=? AND group_id=? AND agent_mode=1)")
            .bind(conversation).bind(group).bind(conversation).bind(conversation).bind(group)
            .execute(self.0).await.app_error("ai.chat_write_failed","无法保存最近会话")?;
        Ok(())
    }

    pub async fn resume(
        &self,
        group: &str,
        preferred: Option<&str>,
        agent_only: bool,
    ) -> AppResult<Option<sqlx::sqlite::SqliteRow>> {
        sqlx::query(
            "SELECT c.*, (SELECT COUNT(*) FROM ai_chat_messages WHERE conversation_id=c.id) AS message_count
             FROM ai_chat_conversations c JOIN ai_chat_groups g ON g.id=c.group_id
             WHERE g.id=? AND (?=0 OR c.agent_mode=1)
             ORDER BY (c.id IS ?) DESC, (? AND c.id IS g.last_agent_conversation_id) DESC,
                      c.updated_at DESC, c.id DESC LIMIT 1",
        )
        .bind(group)
        .bind(agent_only)
        .bind(preferred)
        .bind(agent_only)
        .fetch_optional(self.0)
        .await
        .app_error("ai.chat_read_failed", "无法读取项目最近会话")
    }
}
