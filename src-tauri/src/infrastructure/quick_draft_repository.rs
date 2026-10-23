use chrono::Utc;
use sqlx::{Row, SqlitePool};

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::modules::quick_drafts::domain::{
    MAX_TOTAL_DRAFT_BYTES, QuickDraft, QuickDraftEncoding, QuickDraftFileState,
    ValidatedQuickDraftInput, detect_line_ending,
};

#[derive(Clone)]
pub struct QuickDraftRepository {
    pool: Option<SqlitePool>,
}

impl QuickDraftRepository {
    pub fn from_persistence(persistence: &Persistence) -> Self {
        Self {
            pool: persistence.pool_handle(),
        }
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地安全存储不可用"))
    }

    pub async fn list(&self) -> AppResult<Vec<QuickDraft>> {
        let rows = sqlx::query(
            "SELECT id, name, content, file_path, encoding, file_dirty, created_at, updated_at, saved_at \
             FROM quick_drafts ORDER BY updated_at DESC, id ASC",
        )
        .fetch_all(self.pool()?)
        .await
        .app_error("quick_draft.storage_read_failed", "无法读取快速草稿")?;
        rows.iter().map(draft_from_row).collect()
    }

    pub async fn get(&self, draft_id: &str) -> AppResult<QuickDraft> {
        let row = sqlx::query(
            "SELECT id, name, content, file_path, encoding, file_dirty, created_at, updated_at, saved_at \
             FROM quick_drafts WHERE id = ?",
        )
        .bind(draft_id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("quick_draft.storage_read_failed", "无法读取快速草稿")?
        .ok_or_else(|| AppErrorDto::new("quick_draft.not_found", "快速草稿不存在"))?;
        draft_from_row(&row)
    }

    pub async fn migration_batch(&self, offset: u32) -> AppResult<Vec<QuickDraft>> {
        if offset > 10_000 {
            return Err(AppErrorDto::new(
                "cloud_document.library_limit",
                "旧草稿数量超过迁移上限",
            ));
        }
        let rows = sqlx::query(
            "SELECT id, name, content, file_path, encoding, file_dirty, created_at, updated_at, saved_at \
             FROM quick_drafts ORDER BY id ASC LIMIT 25 OFFSET ?",
        ).bind(offset as i64).fetch_all(self.pool()?).await
            .app_error("quick_draft.storage_read_failed", "无法读取待迁移草稿")?;
        rows.iter().map(draft_from_row).collect()
    }

    pub async fn create_empty(&self) -> AppResult<QuickDraft> {
        let next_index: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(CAST(SUBSTR(name, 5, LENGTH(name) - 8) AS INTEGER)), 0) + 1 \
             FROM quick_drafts WHERE name GLOB '新草稿 [0-9]*.txt'",
        )
        .fetch_one(self.pool()?)
        .await
        .app_error("quick_draft.storage_read_failed", "无法生成快速草稿名称")?;
        let name = format!("新草稿 {next_index}.txt");
        self.insert(name, String::new(), None, QuickDraftEncoding::Utf8, false)
            .await
    }

    pub async fn create_from_file(
        &self,
        name: String,
        content: String,
        file_path: String,
        encoding: QuickDraftEncoding,
    ) -> AppResult<QuickDraft> {
        self.ensure_total_capacity(None, content.len()).await?;
        self.insert(name, content, Some(file_path), encoding, false)
            .await
    }

    async fn insert(
        &self,
        name: String,
        content: String,
        file_path: Option<String>,
        encoding: QuickDraftEncoding,
        file_dirty: bool,
    ) -> AppResult<QuickDraft> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO quick_drafts \
             (id, name, content, file_path, encoding, file_dirty, created_at, updated_at, saved_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(name)
        .bind(content)
        .bind(file_path.as_deref())
        .bind(encoding.as_storage_key())
        .bind(file_dirty)
        .bind(&now)
        .bind(&now)
        .bind(file_path.as_ref().map(|_| now.as_str()))
        .execute(self.pool()?)
        .await
        .app_error("quick_draft.storage_write_failed", "无法创建快速草稿")?;
        self.get(&id).await
    }

    pub async fn update(&self, input: &ValidatedQuickDraftInput) -> AppResult<QuickDraft> {
        let current = self.get(&input.id).await?;
        if current.name == input.name && current.content == input.content {
            return Ok(current);
        }
        self.ensure_total_capacity(Some(&input.id), input.content.len())
            .await?;
        let now = Utc::now().to_rfc3339();
        let dirty = current.file_path.is_some();
        sqlx::query(
            "UPDATE quick_drafts SET name = ?, content = ?, file_dirty = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&input.name)
        .bind(&input.content)
        .bind(dirty)
        .bind(now)
        .bind(&input.id)
        .execute(self.pool()?)
        .await
        .app_error("quick_draft.storage_write_failed", "无法自动保存快速草稿")?;
        self.get(&input.id).await
    }

    pub async fn mark_file_saved(
        &self,
        draft_id: &str,
        path: &str,
        name: &str,
    ) -> AppResult<QuickDraft> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE quick_drafts SET name = ?, file_path = ?, file_dirty = 0, updated_at = ?, saved_at = ? WHERE id = ?",
        )
        .bind(name)
        .bind(path)
        .bind(&now)
        .bind(&now)
        .bind(draft_id)
        .execute(self.pool()?)
        .await
        .app_error("quick_draft.storage_write_failed", "无法更新草稿文件状态")?;
        self.get(draft_id).await
    }

    pub async fn delete(&self, draft_id: &str) -> AppResult<()> {
        let result = sqlx::query("DELETE FROM quick_drafts WHERE id = ?")
            .bind(draft_id)
            .execute(self.pool()?)
            .await
            .app_error("quick_draft.storage_write_failed", "无法删除快速草稿")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new("quick_draft.not_found", "快速草稿不存在"));
        }
        Ok(())
    }

    async fn ensure_total_capacity(
        &self,
        excluded_id: Option<&str>,
        next_bytes: usize,
    ) -> AppResult<()> {
        let total: i64 = if let Some(excluded_id) = excluded_id {
            sqlx::query_scalar("SELECT COALESCE(SUM(LENGTH(CAST(content AS BLOB))), 0) FROM quick_drafts WHERE id != ?")
                .bind(excluded_id)
                .fetch_one(self.pool()?)
                .await
        } else {
            sqlx::query_scalar("SELECT COALESCE(SUM(LENGTH(CAST(content AS BLOB))), 0) FROM quick_drafts")
                .fetch_one(self.pool()?)
                .await
        }
        .app_error("quick_draft.storage_read_failed", "无法检查草稿存储空间")?;
        if total.saturating_add(next_bytes as i64) > MAX_TOTAL_DRAFT_BYTES {
            return Err(AppErrorDto::new(
                "quick_draft.total_limit_reached",
                "快速草稿总容量已达到 32 MiB 上限",
            ));
        }
        Ok(())
    }
}

fn draft_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<QuickDraft> {
    let content: String = row.try_get("content").map_err(invalid_row)?;
    let file_path: Option<String> = row.try_get("file_path").map_err(invalid_row)?;
    let file_dirty: bool = row.try_get("file_dirty").map_err(invalid_row)?;
    let encoding_key: String = row.try_get("encoding").map_err(invalid_row)?;
    let encoding = QuickDraftEncoding::from_storage_key(&encoding_key)
        .ok_or_else(|| AppErrorDto::new("quick_draft.invalid_storage", "草稿编码记录无效"))?;
    let file_state = if file_path.is_none() {
        QuickDraftFileState::Unbound
    } else if file_dirty {
        QuickDraftFileState::Dirty
    } else {
        QuickDraftFileState::Saved
    };
    Ok(QuickDraft {
        id: row.try_get("id").map_err(invalid_row)?,
        name: row.try_get("name").map_err(invalid_row)?,
        line_ending: detect_line_ending(&content),
        content,
        file_path,
        encoding,
        file_state,
        created_at: row.try_get("created_at").map_err(invalid_row)?,
        updated_at: row.try_get("updated_at").map_err(invalid_row)?,
        saved_at: row.try_get("saved_at").map_err(invalid_row)?,
    })
}

fn invalid_row(error: sqlx::Error) -> AppErrorDto {
    tracing::error!(%error, "invalid quick draft storage row");
    AppErrorDto::new("quick_draft.invalid_storage", "草稿存储记录无效")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::infrastructure::protection::{DataProtector, TestDataProtector};

    #[tokio::test]
    async fn recovery_copy_survives_reopening_the_database() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database_path = directory.path().join("quick-drafts.sqlite");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence = Persistence::for_test(&database_path, protector.clone()).await;
        let repository = QuickDraftRepository::from_persistence(&persistence);
        let created = repository.create_empty().await.expect("create draft");
        repository
            .update(&ValidatedQuickDraftInput {
                id: created.id.clone(),
                name: "恢复测试.md".into(),
                content: "# 自动恢复\n未保存内容".into(),
            })
            .await
            .expect("write recovery copy");
        persistence.close().await;
        drop(repository);
        drop(persistence);

        let reopened = Persistence::for_test(&database_path, protector).await;
        let restored = QuickDraftRepository::from_persistence(&reopened)
            .list()
            .await
            .expect("restore drafts");

        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].name, "恢复测试.md");
        assert_eq!(restored[0].content, "# 自动恢复\n未保存内容");
        assert_eq!(restored[0].file_state, QuickDraftFileState::Unbound);
    }

    #[tokio::test]
    async fn draft_list_is_not_truncated_at_two_hundred_items() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database_path = directory.path().join("quick-drafts.sqlite");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence = Persistence::for_test(&database_path, protector).await;
        let repository = QuickDraftRepository::from_persistence(&persistence);

        for _ in 0..201 {
            repository.create_empty().await.expect("create draft");
        }

        let drafts = repository.list().await.expect("list drafts");
        assert_eq!(drafts.len(), 201);
        assert!(drafts.iter().any(|draft| draft.name == "新草稿 201.txt"));
    }
}
