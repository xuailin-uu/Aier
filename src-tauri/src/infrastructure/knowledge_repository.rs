use chrono::Utc;
use sqlx::{Row, SqlitePool, sqlite::SqliteRow};

use crate::error::{AppErrorDto, AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::modules::knowledge::domain::{
    KnowledgeBase, KnowledgeCoverKind, MAX_KNOWLEDGE_BASES, ValidatedKnowledgeInput,
};
use crate::modules::knowledge::settings::{
    KnowledgeSettings, KnowledgeSettingsPatch, KnowledgeStorageSettings,
};

#[derive(Clone)]
pub struct KnowledgeRepository {
    pool: Option<SqlitePool>,
}

impl KnowledgeRepository {
    pub fn from_persistence(persistence: &Persistence) -> Self {
        Self {
            pool: persistence.pool_handle(),
        }
    }

    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| AppErrorDto::new("storage.unavailable", "本地存储不可用"))
    }

    pub async fn list(&self) -> AppResult<Vec<KnowledgeBase>> {
        let rows = sqlx::query("SELECT id, name, description, favorite, cover_kind, CASE WHEN cover_kind = 'remote' THEN cover_value ELSE NULL END AS cover_url, created_at, updated_at FROM knowledge_bases ORDER BY updated_at DESC, id ASC LIMIT ?")
            .bind(MAX_KNOWLEDGE_BASES)
            .fetch_all(self.pool()?).await.app_error("knowledge.read_failed", "无法读取知识库列表")?;
        rows.iter().map(from_row).collect()
    }

    async fn get(&self, id: &str) -> AppResult<KnowledgeBase> {
        let row = sqlx::query("SELECT id, name, description, favorite, cover_kind, CASE WHEN cover_kind = 'remote' THEN cover_value ELSE NULL END AS cover_url, created_at, updated_at FROM knowledge_bases WHERE id = ?")
            .bind(id).fetch_optional(self.pool()?).await.app_error("knowledge.read_failed", "无法读取知识库")?
            .ok_or_else(not_found)?;
        from_row(&row)
    }

    pub async fn create(&self, input: ValidatedKnowledgeInput) -> AppResult<KnowledgeBase> {
        let now = Utc::now().to_rfc3339();
        let (kind, value) = input
            .cover
            .as_ref()
            .map_or(("none", ""), |cover| (cover.kind, cover.value.as_str()));
        // Capacity check and insert are one atomic SQLite statement, including concurrent creates.
        sqlx::query("INSERT INTO knowledge_bases (id, name, description, cover_kind, cover_value, created_at, updated_at) \
            SELECT ?, ?, ?, ?, ?, ?, ? WHERE (SELECT COUNT(*) FROM knowledge_bases) < ? \
            ON CONFLICT(id) DO NOTHING")
            .bind(&input.id).bind(input.name).bind(input.description).bind(kind).bind(value)
            .bind(&now).bind(&now).bind(MAX_KNOWLEDGE_BASES)
            .execute(self.pool()?).await.app_error("knowledge.write_failed", "无法创建知识库")?;
        match self.get(&input.id).await {
            Err(error) if error.code == "knowledge.not_found" => Err(AppErrorDto::new(
                "knowledge.limit_reached",
                "最多创建 256 个知识库",
            )),
            result => result,
        }
    }

    pub async fn duplicate(&self, source: &str, target: &str) -> AppResult<KnowledgeBase> {
        let mut tx = self
            .pool()?
            .begin_with("BEGIN IMMEDIATE")
            .await
            .app_error("knowledge.write_failed", "无法创建知识库副本")?;
        // Validate source before resolving an idempotent retry; never overwrite an existing target.
        let name: String = sqlx::query_scalar("SELECT name FROM knowledge_bases WHERE id = ?")
            .bind(source)
            .fetch_optional(&mut *tx)
            .await
            .app_error("knowledge.read_failed", "无法读取知识库")?
            .ok_or_else(not_found)?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_bases WHERE id = ?)")
                .bind(target)
                .fetch_one(&mut *tx)
                .await
                .app_error("knowledge.read_failed", "无法读取知识库")?;
        if !exists {
            let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_bases")
                .fetch_one(&mut *tx)
                .await
                .app_error("knowledge.read_failed", "无法读取知识库")?;
            if count >= MAX_KNOWLEDGE_BASES {
                return Err(AppErrorDto::new(
                    "knowledge.limit_reached",
                    "最多创建 256 个知识库",
                ));
            }
            let copy_name = format!("{}（副本）", name.chars().take(116).collect::<String>());
            let now = Utc::now().to_rfc3339();
            sqlx::query("INSERT INTO knowledge_bases (id, name, description, cover_kind, cover_value, created_at, updated_at) SELECT ?, ?, description, cover_kind, cover_value, ?, ? FROM knowledge_bases WHERE id = ?")
                .bind(target).bind(copy_name).bind(&now).bind(&now).bind(source)
                .execute(&mut *tx).await.app_error("knowledge.write_failed", "无法创建知识库副本")?;
            sqlx::query("INSERT INTO knowledge_base_settings (knowledge_base_id, schema_version, settings_json, updated_at) SELECT ?, schema_version, settings_json, ? FROM knowledge_base_settings WHERE knowledge_base_id = ?")
                .bind(target).bind(&now).bind(source).execute(&mut *tx).await
                .app_error("knowledge.write_failed", "无法复制知识库配置")?;
        }
        tx.commit()
            .await
            .app_error("knowledge.write_failed", "无法提交知识库副本")?;
        self.get(target).await
    }

    pub async fn update(&self, input: ValidatedKnowledgeInput) -> AppResult<KnowledgeBase> {
        let has_cover = input.cover.is_some();
        let (kind, value) = input
            .cover
            .as_ref()
            .map_or(("none", ""), |cover| (cover.kind, cover.value.as_str()));
        let result = sqlx::query(
            "UPDATE knowledge_bases SET name = ?, description = ?, \
            cover_kind = CASE WHEN ? THEN ? ELSE cover_kind END, \
            cover_value = CASE WHEN ? THEN ? ELSE cover_value END, updated_at = ? WHERE id = ?",
        )
        .bind(input.name)
        .bind(input.description)
        .bind(has_cover)
        .bind(kind)
        .bind(has_cover)
        .bind(value)
        .bind(Utc::now().to_rfc3339())
        .bind(&input.id)
        .execute(self.pool()?)
        .await
        .app_error("knowledge.write_failed", "无法保存知识库")?;
        if result.rows_affected() == 0 {
            return Err(not_found());
        }
        self.get(&input.id).await
    }

    pub async fn rename(&self, id: &str, name: &str) -> AppResult<KnowledgeBase> {
        let result =
            sqlx::query("UPDATE knowledge_bases SET name = ?, updated_at = ? WHERE id = ?")
                .bind(name)
                .bind(Utc::now().to_rfc3339())
                .bind(id)
                .execute(self.pool()?)
                .await
                .app_error("knowledge.write_failed", "无法重命名知识库")?;
        if result.rows_affected() == 0 {
            return Err(not_found());
        }
        self.get(id).await
    }

    pub async fn set_favorite(&self, id: &str, favorite: bool) -> AppResult<KnowledgeBase> {
        let result = sqlx::query("UPDATE knowledge_bases SET favorite = ? WHERE id = ?")
            .bind(favorite)
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("knowledge.write_failed", "无法更新收藏状态")?;
        if result.rows_affected() == 0 {
            return Err(not_found());
        }
        self.get(id).await
    }

    pub async fn read_cover(&self, id: &str) -> AppResult<Option<String>> {
        let value: String =
            sqlx::query_scalar("SELECT cover_value FROM knowledge_bases WHERE id = ?")
                .bind(id)
                .fetch_optional(self.pool()?)
                .await
                .app_error("knowledge.read_failed", "无法读取知识库封面")?
                .ok_or_else(not_found)?;
        Ok((!value.is_empty()).then_some(value))
    }

    pub async fn delete(&self, id: &str) -> AppResult<()> {
        // Idempotent: deleting an already removed base is a completed operation.
        sqlx::query("DELETE FROM knowledge_bases WHERE id = ?")
            .bind(id)
            .execute(self.pool()?)
            .await
            .app_error("knowledge.write_failed", "无法删除知识库")?;
        Ok(())
    }

    pub async fn get_settings(&self, id: &str) -> AppResult<KnowledgeSettings> {
        self.get(id).await?;
        let json: Option<String> = sqlx::query_scalar(
            "SELECT settings_json FROM knowledge_base_settings WHERE knowledge_base_id = ?",
        )
        .bind(id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("knowledge.read_failed", "无法读取知识库配置")?;
        match json {
            Some(json) => {
                let settings = KnowledgeSettings::from_storage(&json)
                    .app_error("knowledge.invalid_stored_settings", "知识库配置无效")?;
                settings.validate()?;
                Ok(settings)
            }
            None => Ok(KnowledgeSettings::default()),
        }
    }

    pub async fn save_settings(
        &self,
        id: &str,
        patch: KnowledgeSettingsPatch,
    ) -> AppResult<KnowledgeSettings> {
        self.save_settings_with_default(id, patch, None).await
    }

    pub async fn save_settings_with_default(
        &self,
        id: &str,
        patch: KnowledgeSettingsPatch,
        default_storage: Option<KnowledgeStorageSettings>,
    ) -> AppResult<KnowledgeSettings> {
        // Acquire the write lock before reading to merge independent sections without lost updates.
        let mut tx = self
            .pool()?
            .begin_with("BEGIN IMMEDIATE")
            .await
            .app_error("knowledge.write_failed", "无法保存知识库配置")?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_bases WHERE id = ?)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .app_error("knowledge.read_failed", "无法读取知识库")?;
        if !exists {
            return Err(not_found());
        }
        let json: Option<String> = sqlx::query_scalar(
            "SELECT settings_json FROM knowledge_base_settings WHERE knowledge_base_id = ?",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .app_error("knowledge.read_failed", "无法读取知识库配置")?;
        let mut settings = match json {
            Some(json) => KnowledgeSettings::from_storage(&json)
                .app_error("knowledge.invalid_stored_settings", "知识库配置无效")?,
            None => KnowledgeSettings::default(),
        };
        settings.apply(patch);
        if settings.storage.engine.is_none()
            && let Some(storage) = default_storage
        {
            settings.storage = storage;
        }
        settings.validate()?;
        let json = serde_json::to_string(&settings)
            .app_error("knowledge.write_failed", "无法编码知识库配置")?;
        sqlx::query("INSERT INTO knowledge_base_settings (knowledge_base_id, schema_version, settings_json, updated_at) VALUES (?, 1, ?, ?) ON CONFLICT(knowledge_base_id) DO UPDATE SET settings_json = excluded.settings_json, updated_at = excluded.updated_at")
            .bind(id).bind(json).bind(Utc::now().to_rfc3339()).execute(&mut *tx).await.app_error("knowledge.write_failed", "无法保存知识库配置")?;
        tx.commit()
            .await
            .app_error("knowledge.write_failed", "无法提交知识库配置")?;
        Ok(settings)
    }
}

fn not_found() -> AppErrorDto {
    AppErrorDto::new("knowledge.not_found", "知识库不存在或已删除")
}

fn from_row(row: &SqliteRow) -> AppResult<KnowledgeBase> {
    let decode = || -> Result<KnowledgeBase, sqlx::Error> {
        let kind: String = row.try_get("cover_kind")?;
        let cover_kind = match kind.as_str() {
            "remote" => KnowledgeCoverKind::Remote,
            "local" => KnowledgeCoverKind::Local,
            _ => KnowledgeCoverKind::None,
        };
        Ok(KnowledgeBase {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            description: row.try_get("description")?,
            favorite: row.try_get("favorite")?,
            cover_kind,
            cover_url: row.try_get("cover_url")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
        })
    };
    decode().app_error("knowledge.invalid_stored_data", "知识库数据无效")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::knowledge::domain::{SaveKnowledgeBaseRequest, validate_input};

    async fn repository(path: &std::path::Path) -> KnowledgeRepository {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        KnowledgeRepository { pool: Some(pool) }
    }

    fn input(id: &str, name: &str, cover: Option<&str>) -> ValidatedKnowledgeInput {
        validate_input(SaveKnowledgeBaseRequest {
            knowledge_base_id: id.into(),
            name: name.into(),
            description: "说明".into(),
            cover: cover.map(str::to_owned),
        })
        .unwrap()
    }

    #[tokio::test]
    async fn duplicate_copies_cover_settings_and_is_independent_and_idempotent() {
        use crate::modules::knowledge::settings::{KnowledgeChunkSettings, KnowledgeSettingsPatch};
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(&dir.path().join("copies.sqlite")).await;
        let source = uuid::Uuid::new_v4().to_string();
        let target = uuid::Uuid::new_v4().to_string();
        let cover = "data:image/png;base64,iVBORw0KGgo=";
        repo.create(input(&source, &"名".repeat(120), Some(cover)))
            .await
            .unwrap();
        repo.set_favorite(&source, true).await.unwrap();
        repo.save_settings(
            &source,
            KnowledgeSettingsPatch::Chunking(KnowledgeChunkSettings {
                chunk_size: 1000,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        let copy = repo.duplicate(&source, &target).await.unwrap();
        assert_eq!(copy.name.chars().count(), 120);
        assert!(copy.name.ends_with("（副本）"));
        assert!(!copy.favorite);
        assert_eq!(
            repo.read_cover(&target).await.unwrap().as_deref(),
            Some(cover)
        );
        assert_eq!(
            repo.get_settings(&target)
                .await
                .unwrap()
                .chunking
                .chunk_size,
            1000
        );
        repo.duplicate(&source, &target).await.unwrap();
        assert_eq!(repo.list().await.unwrap().len(), 2);
        repo.delete(&source).await.unwrap();
        assert_eq!(
            repo.get_settings(&target)
                .await
                .unwrap()
                .chunking
                .chunk_size,
            1000
        );
        assert_eq!(
            repo.duplicate(&source, &uuid::Uuid::new_v4().to_string())
                .await
                .unwrap_err()
                .code,
            "knowledge.not_found"
        );
        repo.pool().unwrap().close().await;
    }

    #[tokio::test]
    async fn duplicate_rolls_back_if_settings_copy_fails_and_enforces_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(&dir.path().join("rollback.sqlite")).await;
        let source = uuid::Uuid::new_v4().to_string();
        let target = uuid::Uuid::new_v4().to_string();
        repo.create(input(&source, "原库", None)).await.unwrap();
        repo.save_settings(
            &source,
            crate::modules::knowledge::settings::KnowledgeSettingsPatch::Models(
                crate::modules::knowledge::settings::KnowledgeSettings::default().models,
            ),
        )
        .await
        .unwrap();
        sqlx::query("CREATE TRIGGER reject_copy BEFORE INSERT ON knowledge_base_settings BEGIN SELECT RAISE(ABORT, 'test rollback'); END")
            .execute(repo.pool().unwrap()).await.unwrap();
        assert!(repo.duplicate(&source, &target).await.is_err());
        assert_eq!(repo.list().await.unwrap().len(), 1);
        sqlx::query("DROP TRIGGER reject_copy")
            .execute(repo.pool().unwrap())
            .await
            .unwrap();
        for _ in 1..MAX_KNOWLEDGE_BASES {
            repo.create(input(&uuid::Uuid::new_v4().to_string(), "库", None))
                .await
                .unwrap();
        }
        assert_eq!(
            repo.duplicate(&source, &target).await.unwrap_err().code,
            "knowledge.limit_reached"
        );
        assert_eq!(
            repo.list().await.unwrap().len(),
            MAX_KNOWLEDGE_BASES as usize
        );
        repo.pool().unwrap().close().await;
    }

    #[tokio::test]
    async fn crud_preserves_cover_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("knowledge.sqlite");
        let repo = repository(&path).await;
        let id = uuid::Uuid::new_v4().to_string();
        let cover = "https://example.com/image.png";
        repo.create(input(&id, "手册", Some(cover))).await.unwrap();
        repo.create(input(&id, "重复请求", None)).await.unwrap();
        assert_eq!(repo.list().await.unwrap().len(), 1);
        repo.set_favorite(&id, true).await.unwrap();
        repo.rename(&id, "重命名").await.unwrap();
        repo.update(input(&id, "新名称", None)).await.unwrap();
        assert_eq!(repo.read_cover(&id).await.unwrap().as_deref(), Some(cover));
        repo.pool().unwrap().close().await;
        let reopened = repository(&path).await;
        let base = reopened.get(&id).await.unwrap();
        assert_eq!(base.name, "新名称");
        assert!(base.favorite);
        reopened
            .update(input(&id, "新名称", Some("")))
            .await
            .unwrap();
        assert!(reopened.read_cover(&id).await.unwrap().is_none());
        reopened.delete(&id).await.unwrap();
        reopened.delete(&id).await.unwrap();
        assert!(reopened.list().await.unwrap().is_empty());
        assert_eq!(
            reopened.rename(&id, "不存在").await.unwrap_err().code,
            "knowledge.not_found"
        );
        reopened.pool().unwrap().close().await;
    }

    #[tokio::test]
    async fn capacity_and_missing_ids_are_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(&dir.path().join("limit.sqlite")).await;
        for _ in 0..MAX_KNOWLEDGE_BASES {
            repo.create(input(&uuid::Uuid::new_v4().to_string(), "知识库", None))
                .await
                .unwrap();
        }
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            repo.create(input(&id, "超出上限", None))
                .await
                .unwrap_err()
                .code,
            "knowledge.limit_reached"
        );
        assert_eq!(
            repo.update(input(&id, "不存在", None))
                .await
                .unwrap_err()
                .code,
            "knowledge.not_found"
        );
        assert_eq!(
            repo.read_cover(&id).await.unwrap_err().code,
            "knowledge.not_found"
        );
        repo.pool().unwrap().close().await;
    }

    #[tokio::test]
    async fn upgrade_preserves_existing_data_and_local_payload_is_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upgrade.sqlite");
        let pool = SqlitePool::connect(&format!("sqlite://{}?mode=rwc", path.display()))
            .await
            .unwrap();
        let migrator = sqlx::migrate!("./migrations");
        let previous = sqlx::migrate::Migrator {
            migrations: std::borrow::Cow::Owned(
                migrator
                    .iter()
                    .filter(|migration| migration.version < 22)
                    .cloned()
                    .collect(),
            ),
            ..sqlx::migrate::Migrator::DEFAULT
        };
        previous.run(&pool).await.unwrap();
        sqlx::query("INSERT INTO quick_drafts (id, name, content, encoding, file_dirty, created_at, updated_at) VALUES ('existing', 'existing.txt', 'keep', 'utf8', 0, 'now', 'now')")
            .execute(&pool).await.unwrap();
        migrator.run(&pool).await.unwrap();
        let content: String =
            sqlx::query_scalar("SELECT content FROM quick_drafts WHERE id = 'existing'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(content, "keep");
        let repo = KnowledgeRepository { pool: Some(pool) };
        let id = uuid::Uuid::new_v4().to_string();
        let cover = "data:image/png;base64,iVBORw0KGgo=";
        repo.create(input(&id, "本地封面", Some(cover)))
            .await
            .unwrap();
        let list = repo.list().await.unwrap();
        assert_eq!(list[0].cover_kind, KnowledgeCoverKind::Local);
        assert!(list[0].cover_url.is_none());
        assert_eq!(repo.read_cover(&id).await.unwrap().as_deref(), Some(cover));
        repo.pool().unwrap().close().await;
    }
    #[tokio::test]
    async fn settings_merge_isolate_reopen_and_rollback_invalid_changes() {
        use crate::modules::knowledge::settings::{
            KnowledgeChunkSettings, KnowledgeModelSettings, KnowledgeSettingsPatch,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.sqlite");
        let repo = repository(&path).await;
        let first = uuid::Uuid::new_v4().to_string();
        let second = uuid::Uuid::new_v4().to_string();
        repo.create(input(&first, "第一库", None)).await.unwrap();
        repo.create(input(&second, "第二库", None)).await.unwrap();
        let models = KnowledgeSettingsPatch::Models(KnowledgeModelSettings {
            embedding_batch_size: 64,
            ..Default::default()
        });
        let chunks = KnowledgeSettingsPatch::Chunking(KnowledgeChunkSettings {
            chunk_size: 1000,
            overlap: 120,
            ..Default::default()
        });
        let (a, b) = tokio::join!(
            repo.save_settings(&first, models),
            repo.save_settings(&first, chunks)
        );
        a.unwrap();
        b.unwrap();
        let saved = repo.get_settings(&first).await.unwrap();
        assert_eq!(saved.models.embedding_batch_size, 64);
        assert_eq!(saved.chunking.chunk_size, 1000);
        assert_eq!(
            repo.get_settings(&second)
                .await
                .unwrap()
                .chunking
                .chunk_size,
            512
        );
        let invalid = KnowledgeSettingsPatch::Chunking(KnowledgeChunkSettings {
            overlap: 999,
            ..Default::default()
        });
        assert!(repo.save_settings(&first, invalid).await.is_err());
        assert_eq!(
            repo.get_settings(&first).await.unwrap().chunking.chunk_size,
            1000
        );
        repo.pool().unwrap().close().await;
        let reopened = repository(&path).await;
        assert_eq!(reopened.get_settings(&first).await.unwrap(), saved);
        reopened.delete(&first).await.unwrap();
        assert_eq!(
            reopened.get_settings(&first).await.unwrap_err().code,
            "knowledge.not_found"
        );
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM knowledge_base_settings WHERE knowledge_base_id = ?",
        )
        .bind(&first)
        .fetch_one(reopened.pool().unwrap())
        .await
        .unwrap();
        assert_eq!(count, 0);
        reopened.pool().unwrap().close().await;
    }

    #[tokio::test]
    async fn large_cover_is_saved_without_the_old_size_limit() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(&dir.path().join("cover.sqlite")).await;
        let id = uuid::Uuid::new_v4().to_string();
        let mut bytes = vec![0_u8; 1024 * 1024];
        bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        let cover = format!("data:image/png;base64,{}", STANDARD.encode(bytes));
        repo.create(input(&id, "大封面", Some(&cover)))
            .await
            .unwrap();
        assert_eq!(
            repo.read_cover(&id).await.unwrap().as_deref(),
            Some(cover.as_str())
        );
        assert!(repo.list().await.unwrap()[0].cover_url.is_none());
        repo.pool().unwrap().close().await;
    }
}
