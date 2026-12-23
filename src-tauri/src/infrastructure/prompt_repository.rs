use std::collections::BTreeMap;

use chrono::Utc;
use sqlx::{Row, SqliteConnection, SqlitePool};

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::modules::prompts::domain::{
    MAX_PROMPT_CATEGORIES, MAX_PROMPT_TAGS, MAX_PROMPTS, PromptCategory, PromptEntry,
    PromptLibrary, PromptTag, ValidatedPromptInput,
};

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(crate) mod portable;

#[derive(Clone)]
pub struct PromptRepository {
    pool: Option<SqlitePool>,
}

impl PromptRepository {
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

    pub async fn list_library(&self) -> AppResult<PromptLibrary> {
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("prompt.storage_read_failed", "无法读取提示词库")?;
        let library = Self::list_library_on(&mut transaction).await?;
        transaction
            .commit()
            .await
            .app_error("prompt.storage_read_failed", "无法完成提示词库读取")?;
        Ok(library)
    }

    async fn list_library_on(connection: &mut SqliteConnection) -> AppResult<PromptLibrary> {
        let categories = Self::list_categories(connection).await?;
        let tags = Self::list_tags(connection).await?;
        let rows = sqlx::query(
            "SELECT p.id, p.title, p.content, p.created_at, p.updated_at, \
             c.id AS category_id, c.name AS category_name, \
             c.created_at AS category_created_at, c.updated_at AS category_updated_at \
             FROM prompts p LEFT JOIN prompt_categories c ON c.id = p.category_id \
             ORDER BY p.sort_order ASC, p.id ASC LIMIT 1000",
        )
        .fetch_all(&mut *connection)
        .await
        .app_error("prompt.storage_read_failed", "无法读取提示词")?;
        let tag_rows = sqlx::query(
            "SELECT l.prompt_id, t.id, t.name, t.created_at, t.updated_at \
             FROM prompt_tag_links l JOIN prompt_tags t ON t.id = l.tag_id \
             ORDER BY t.name COLLATE NOCASE ASC",
        )
        .fetch_all(connection)
        .await
        .app_error("prompt.storage_read_failed", "无法读取提示词标签")?;
        let mut tags_by_prompt: BTreeMap<String, Vec<PromptTag>> = BTreeMap::new();
        for row in tag_rows {
            let prompt_id: String = row.try_get("prompt_id").map_err(invalid_row)?;
            tags_by_prompt
                .entry(prompt_id)
                .or_default()
                .push(tag_from_row(&row)?);
        }
        let prompts = rows
            .iter()
            .map(|row| {
                let id: String = row.try_get("id").map_err(invalid_row)?;
                prompt_from_row(row, tags_by_prompt.remove(&id).unwrap_or_default())
            })
            .collect::<AppResult<Vec<_>>>()?;

        Ok(PromptLibrary {
            prompts,
            categories,
            tags,
        })
    }

    pub async fn get_prompt(&self, prompt_id: &str) -> AppResult<PromptEntry> {
        let row = sqlx::query(
            "SELECT p.id, p.title, p.content, p.created_at, p.updated_at, \
             c.id AS category_id, c.name AS category_name, \
             c.created_at AS category_created_at, c.updated_at AS category_updated_at \
             FROM prompts p LEFT JOIN prompt_categories c ON c.id = p.category_id \
             WHERE p.id = ?",
        )
        .bind(prompt_id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("prompt.storage_read_failed", "无法读取提示词")?
        .ok_or_else(|| AppErrorDto::new("prompt.not_found", "提示词不存在"))?;
        let tag_rows = sqlx::query(
            "SELECT t.id, t.name, t.created_at, t.updated_at \
             FROM prompt_tag_links l JOIN prompt_tags t ON t.id = l.tag_id \
             WHERE l.prompt_id = ? ORDER BY t.name COLLATE NOCASE ASC",
        )
        .bind(prompt_id)
        .fetch_all(self.pool()?)
        .await
        .app_error("prompt.storage_read_failed", "无法读取提示词标签")?;
        let tags = tag_rows
            .iter()
            .map(tag_from_row)
            .collect::<AppResult<_>>()?;
        prompt_from_row(&row, tags)
    }

    pub async fn create_prompt(&self, input: &ValidatedPromptInput) -> AppResult<PromptEntry> {
        self.ensure_prompt_relations(input).await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prompts")
            .fetch_one(self.pool()?)
            .await
            .app_error("prompt.storage_read_failed", "无法检查提示词数量")?;
        if count >= MAX_PROMPTS {
            return Err(AppErrorDto::new(
                "prompt.limit_reached",
                "提示词数量已达到 1000 条上限",
            ));
        }

        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("prompt.storage_write_failed", "无法创建提示词")?;
        sqlx::query("UPDATE prompts SET sort_order = sort_order + 1")
            .execute(&mut *transaction)
            .await
            .app_error("prompt.storage_write_failed", "无法创建提示词")?;
        sqlx::query(
            "INSERT INTO prompts \
             (id, title, content, category_id, sort_order, created_at, updated_at) \
             VALUES (?, ?, ?, ?, 0, ?, ?)",
        )
        .bind(&id)
        .bind(&input.title)
        .bind(&input.content)
        .bind(&input.category_id)
        .bind(&now)
        .bind(&now)
        .execute(&mut *transaction)
        .await
        .app_error("prompt.storage_write_failed", "无法创建提示词")?;
        insert_prompt_tags(&mut transaction, &id, &input.tag_ids, &now).await?;
        transaction
            .commit()
            .await
            .app_error("prompt.storage_write_failed", "无法创建提示词")?;
        self.get_prompt(&id).await
    }

    pub async fn update_prompt(
        &self,
        prompt_id: &str,
        input: &ValidatedPromptInput,
    ) -> AppResult<PromptEntry> {
        self.get_prompt(prompt_id).await?;
        self.ensure_prompt_relations(input).await?;
        let now = Utc::now().to_rfc3339();
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("prompt.storage_write_failed", "无法更新提示词")?;
        sqlx::query(
            "UPDATE prompts SET title = ?, content = ?, category_id = ?, updated_at = ? \
             WHERE id = ?",
        )
        .bind(&input.title)
        .bind(&input.content)
        .bind(&input.category_id)
        .bind(&now)
        .bind(prompt_id)
        .execute(&mut *transaction)
        .await
        .app_error("prompt.storage_write_failed", "无法更新提示词")?;
        sqlx::query("DELETE FROM prompt_tag_links WHERE prompt_id = ?")
            .bind(prompt_id)
            .execute(&mut *transaction)
            .await
            .app_error("prompt.storage_write_failed", "无法更新提示词标签")?;
        insert_prompt_tags(&mut transaction, prompt_id, &input.tag_ids, &now).await?;
        transaction
            .commit()
            .await
            .app_error("prompt.storage_write_failed", "无法更新提示词")?;
        self.get_prompt(prompt_id).await
    }

    pub async fn delete_prompt(&self, prompt_id: &str) -> AppResult<()> {
        let result = sqlx::query("DELETE FROM prompts WHERE id = ?")
            .bind(prompt_id)
            .execute(self.pool()?)
            .await
            .app_error("prompt.storage_write_failed", "无法删除提示词")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new("prompt.not_found", "提示词不存在"));
        }
        Ok(())
    }

    pub async fn reorder_prompts(&self, prompt_ids: &[String]) -> AppResult<()> {
        let mut transaction = self
            .pool()?
            .begin()
            .await
            .app_error("prompt.storage_write_failed", "无法保存提示词排序")?;
        let stored_ids = sqlx::query_scalar::<_, String>("SELECT id FROM prompts")
            .fetch_all(&mut *transaction)
            .await
            .app_error("prompt.storage_read_failed", "无法检查提示词排序")?;
        let stored_set = stored_ids.iter().collect::<std::collections::BTreeSet<_>>();
        let requested_set = prompt_ids.iter().collect::<std::collections::BTreeSet<_>>();
        if stored_set != requested_set {
            return Err(AppErrorDto::new(
                "prompt.order_conflict",
                "提示词列表已发生变化，请刷新后重试",
            ));
        }
        for (position, prompt_id) in prompt_ids.iter().enumerate() {
            sqlx::query("UPDATE prompts SET sort_order = ? WHERE id = ?")
                .bind(position as i64)
                .bind(prompt_id)
                .execute(&mut *transaction)
                .await
                .app_error("prompt.storage_write_failed", "无法保存提示词排序")?;
        }
        transaction
            .commit()
            .await
            .app_error("prompt.storage_write_failed", "无法保存提示词排序")?;
        Ok(())
    }

    pub async fn create_category(&self, name: &str) -> AppResult<PromptCategory> {
        self.ensure_category_name_available(name, None).await?;
        self.ensure_category_limit().await?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO prompt_categories (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(name)
        .bind(&now)
        .bind(&now)
        .execute(self.pool()?)
        .await
        .app_error("prompt.storage_write_failed", "无法创建分类")?;
        self.get_category(&id).await
    }

    pub async fn update_category(
        &self,
        category_id: &str,
        name: &str,
    ) -> AppResult<PromptCategory> {
        self.get_category(category_id).await?;
        self.ensure_category_name_available(name, Some(category_id))
            .await?;
        sqlx::query("UPDATE prompt_categories SET name = ?, updated_at = ? WHERE id = ?")
            .bind(name)
            .bind(Utc::now().to_rfc3339())
            .bind(category_id)
            .execute(self.pool()?)
            .await
            .app_error("prompt.storage_write_failed", "无法更新分类")?;
        self.get_category(category_id).await
    }

    pub async fn delete_category(&self, category_id: &str) -> AppResult<()> {
        let result = sqlx::query("DELETE FROM prompt_categories WHERE id = ?")
            .bind(category_id)
            .execute(self.pool()?)
            .await
            .app_error("prompt.storage_write_failed", "无法删除分类")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new("prompt.category_not_found", "分类不存在"));
        }
        Ok(())
    }

    pub async fn create_tag(&self, name: &str) -> AppResult<PromptTag> {
        self.ensure_tag_name_available(name, None).await?;
        self.ensure_tag_limit().await?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO prompt_tags (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(name)
        .bind(&now)
        .bind(&now)
        .execute(self.pool()?)
        .await
        .app_error("prompt.storage_write_failed", "无法创建标签")?;
        self.get_tag(&id).await
    }

    pub async fn update_tag(&self, tag_id: &str, name: &str) -> AppResult<PromptTag> {
        self.get_tag(tag_id).await?;
        self.ensure_tag_name_available(name, Some(tag_id)).await?;
        sqlx::query("UPDATE prompt_tags SET name = ?, updated_at = ? WHERE id = ?")
            .bind(name)
            .bind(Utc::now().to_rfc3339())
            .bind(tag_id)
            .execute(self.pool()?)
            .await
            .app_error("prompt.storage_write_failed", "无法更新标签")?;
        self.get_tag(tag_id).await
    }

    pub async fn delete_tag(&self, tag_id: &str) -> AppResult<()> {
        let result = sqlx::query("DELETE FROM prompt_tags WHERE id = ?")
            .bind(tag_id)
            .execute(self.pool()?)
            .await
            .app_error("prompt.storage_write_failed", "无法删除标签")?;
        if result.rows_affected() == 0 {
            return Err(AppErrorDto::new("prompt.tag_not_found", "标签不存在"));
        }
        Ok(())
    }

    async fn list_categories(connection: &mut SqliteConnection) -> AppResult<Vec<PromptCategory>> {
        let rows = sqlx::query(
            "SELECT id, name, created_at, updated_at FROM prompt_categories \
             ORDER BY name COLLATE NOCASE ASC",
        )
        .fetch_all(connection)
        .await
        .app_error("prompt.storage_read_failed", "无法读取提示词分类")?;
        rows.iter().map(category_from_row).collect()
    }

    async fn list_tags(connection: &mut SqliteConnection) -> AppResult<Vec<PromptTag>> {
        let rows = sqlx::query(
            "SELECT id, name, created_at, updated_at FROM prompt_tags \
             ORDER BY name COLLATE NOCASE ASC",
        )
        .fetch_all(connection)
        .await
        .app_error("prompt.storage_read_failed", "无法读取提示词标签")?;
        rows.iter().map(tag_from_row).collect()
    }

    async fn get_category(&self, category_id: &str) -> AppResult<PromptCategory> {
        let row = sqlx::query(
            "SELECT id, name, created_at, updated_at FROM prompt_categories WHERE id = ?",
        )
        .bind(category_id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("prompt.storage_read_failed", "无法读取分类")?
        .ok_or_else(|| AppErrorDto::new("prompt.category_not_found", "分类不存在"))?;
        category_from_row(&row)
    }

    async fn get_tag(&self, tag_id: &str) -> AppResult<PromptTag> {
        let row =
            sqlx::query("SELECT id, name, created_at, updated_at FROM prompt_tags WHERE id = ?")
                .bind(tag_id)
                .fetch_optional(self.pool()?)
                .await
                .app_error("prompt.storage_read_failed", "无法读取标签")?
                .ok_or_else(|| AppErrorDto::new("prompt.tag_not_found", "标签不存在"))?;
        tag_from_row(&row)
    }

    async fn ensure_prompt_relations(&self, input: &ValidatedPromptInput) -> AppResult<()> {
        if let Some(category_id) = &input.category_id {
            self.get_category(category_id).await?;
        }
        for tag_id in &input.tag_ids {
            self.get_tag(tag_id).await?;
        }
        Ok(())
    }

    async fn ensure_category_limit(&self) -> AppResult<()> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prompt_categories")
            .fetch_one(self.pool()?)
            .await
            .app_error("prompt.storage_read_failed", "无法检查元数据数量")?;
        if count >= MAX_PROMPT_CATEGORIES {
            return Err(AppErrorDto::new(
                "prompt.metadata_limit_reached",
                "分类数量已达到上限",
            ));
        }
        Ok(())
    }

    async fn ensure_tag_limit(&self) -> AppResult<()> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prompt_tags")
            .fetch_one(self.pool()?)
            .await
            .app_error("prompt.storage_read_failed", "无法检查元数据数量")?;
        if count >= MAX_PROMPT_TAGS {
            return Err(AppErrorDto::new(
                "prompt.metadata_limit_reached",
                "标签数量已达到上限",
            ));
        }
        Ok(())
    }

    async fn ensure_category_name_available(
        &self,
        name: &str,
        excluding_id: Option<&str>,
    ) -> AppResult<()> {
        let existing: Option<String> = if let Some(id) = excluding_id {
            sqlx::query_scalar(
                "SELECT id FROM prompt_categories \
                 WHERE name = ? COLLATE NOCASE AND id <> ?",
            )
            .bind(name)
            .bind(id)
            .fetch_optional(self.pool()?)
            .await
        } else {
            sqlx::query_scalar("SELECT id FROM prompt_categories WHERE name = ? COLLATE NOCASE")
                .bind(name)
                .fetch_optional(self.pool()?)
                .await
        }
        .app_error("prompt.storage_read_failed", "无法检查元数据名称")?;
        if existing.is_some() {
            return Err(
                AppErrorDto::new("prompt.metadata_name_conflict", "分类名称已存在")
                    .with_field("name"),
            );
        }
        Ok(())
    }

    async fn ensure_tag_name_available(
        &self,
        name: &str,
        excluding_id: Option<&str>,
    ) -> AppResult<()> {
        let existing: Option<String> = if let Some(id) = excluding_id {
            sqlx::query_scalar(
                "SELECT id FROM prompt_tags WHERE name = ? COLLATE NOCASE AND id <> ?",
            )
            .bind(name)
            .bind(id)
            .fetch_optional(self.pool()?)
            .await
        } else {
            sqlx::query_scalar("SELECT id FROM prompt_tags WHERE name = ? COLLATE NOCASE")
                .bind(name)
                .fetch_optional(self.pool()?)
                .await
        }
        .app_error("prompt.storage_read_failed", "无法检查元数据名称")?;
        if existing.is_some() {
            return Err(
                AppErrorDto::new("prompt.metadata_name_conflict", "标签名称已存在")
                    .with_field("name"),
            );
        }
        Ok(())
    }
}

async fn insert_prompt_tags(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    prompt_id: &str,
    tag_ids: &[String],
    now: &str,
) -> AppResult<()> {
    for tag_id in tag_ids {
        sqlx::query(
            "INSERT INTO prompt_tag_links (prompt_id, tag_id, created_at) VALUES (?, ?, ?)",
        )
        .bind(prompt_id)
        .bind(tag_id)
        .bind(now)
        .execute(&mut **transaction)
        .await
        .app_error("prompt.storage_write_failed", "无法保存提示词标签")?;
    }
    Ok(())
}

fn prompt_from_row(row: &sqlx::sqlite::SqliteRow, tags: Vec<PromptTag>) -> AppResult<PromptEntry> {
    let category_id: Option<String> = row.try_get("category_id").map_err(invalid_row)?;
    let category = category_id
        .map(|id| {
            Ok(PromptCategory {
                id,
                name: row.try_get("category_name").map_err(invalid_row)?,
                created_at: row.try_get("category_created_at").map_err(invalid_row)?,
                updated_at: row.try_get("category_updated_at").map_err(invalid_row)?,
            })
        })
        .transpose()?;
    Ok(PromptEntry {
        id: row.try_get("id").map_err(invalid_row)?,
        title: row.try_get("title").map_err(invalid_row)?,
        content: row.try_get("content").map_err(invalid_row)?,
        category,
        tags,
        created_at: row.try_get("created_at").map_err(invalid_row)?,
        updated_at: row.try_get("updated_at").map_err(invalid_row)?,
    })
}

fn category_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<PromptCategory> {
    Ok(PromptCategory {
        id: row.try_get("id").map_err(invalid_row)?,
        name: row.try_get("name").map_err(invalid_row)?,
        created_at: row.try_get("created_at").map_err(invalid_row)?,
        updated_at: row.try_get("updated_at").map_err(invalid_row)?,
    })
}

fn tag_from_row(row: &sqlx::sqlite::SqliteRow) -> AppResult<PromptTag> {
    Ok(PromptTag {
        id: row.try_get("id").map_err(invalid_row)?,
        name: row.try_get("name").map_err(invalid_row)?,
        created_at: row.try_get("created_at").map_err(invalid_row)?,
        updated_at: row.try_get("updated_at").map_err(invalid_row)?,
    })
}

fn invalid_row(error: sqlx::Error) -> AppErrorDto {
    tracing::error!(%error, "invalid prompt storage row");
    AppErrorDto::new("prompt.invalid_stored_data", "本地提示词数据无效")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tempfile::TempDir;

    use super::*;
    use crate::infrastructure::protection::{DataProtector, TestDataProtector};

    async fn repository() -> (TempDir, PromptRepository) {
        let directory = tempfile::tempdir().expect("tempdir");
        let protector: Arc<dyn DataProtector> = Arc::new(TestDataProtector);
        let persistence =
            Persistence::for_test(&directory.path().join("prompts.sqlite"), protector).await;
        let repository = PromptRepository::from_persistence(&persistence);
        (directory, repository)
    }

    #[tokio::test]
    async fn prompt_crud_keeps_category_and_tags_consistent() {
        let (_directory, repository) = repository().await;
        let category = repository
            .create_category("开发")
            .await
            .expect("create category");
        let first_tag = repository.create_tag("Rust").await.expect("create tag");
        let second_tag = repository.create_tag("审查").await.expect("create tag");
        let input = ValidatedPromptInput {
            title: "代码审查".into(),
            content: "# Role\n审查以下代码".into(),
            category_id: Some(category.id.clone()),
            tag_ids: vec![first_tag.id.clone(), second_tag.id.clone()],
        };
        let created = repository
            .create_prompt(&input)
            .await
            .expect("create prompt");
        assert_eq!(
            created.category.as_ref().map(|value| value.name.as_str()),
            Some("开发")
        );
        assert_eq!(created.tags.len(), 2);

        repository
            .delete_category(&category.id)
            .await
            .expect("delete category");
        repository
            .delete_tag(&first_tag.id)
            .await
            .expect("delete tag");
        let refreshed = repository
            .get_prompt(&created.id)
            .await
            .expect("read prompt");
        assert!(refreshed.category.is_none());
        assert_eq!(refreshed.tags, vec![second_tag]);

        repository
            .delete_prompt(&created.id)
            .await
            .expect("delete prompt");
        assert!(repository.get_prompt(&created.id).await.is_err());
    }

    #[tokio::test]
    async fn metadata_names_are_case_insensitively_unique() {
        let (_directory, repository) = repository().await;
        repository.create_tag("Workflow").await.expect("create tag");
        let error = repository
            .create_tag("workflow")
            .await
            .expect_err("duplicate tag must fail");
        assert_eq!(error.code, "prompt.metadata_name_conflict");
    }

    #[tokio::test]
    async fn prompt_order_is_persisted_and_requires_the_complete_library() {
        let (_directory, repository) = repository().await;
        let input = |title: &str| ValidatedPromptInput {
            title: title.into(),
            content: format!("# {title}"),
            category_id: None,
            tag_ids: vec![],
        };
        let first = repository
            .create_prompt(&input("第一条"))
            .await
            .expect("create first prompt");
        let second = repository
            .create_prompt(&input("第二条"))
            .await
            .expect("create second prompt");

        repository
            .reorder_prompts(&[first.id.clone(), second.id.clone()])
            .await
            .expect("persist prompt order");
        let library = repository.list_library().await.expect("list prompts");
        assert_eq!(
            library
                .prompts
                .iter()
                .map(|prompt| prompt.id.as_str())
                .collect::<Vec<_>>(),
            vec![first.id.as_str(), second.id.as_str()]
        );

        let error = repository
            .reorder_prompts(std::slice::from_ref(&first.id))
            .await
            .expect_err("partial order must fail");
        assert_eq!(error.code, "prompt.order_conflict");
    }
}
