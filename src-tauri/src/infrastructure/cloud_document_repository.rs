//! Rebuildable local metadata index. No SQLite/WAL files enter the synced library.
//! A private in-memory database has a 128 MiB page budget and one connection.
use sqlx::{Row, SqlitePool, sqlite::SqlitePoolOptions};

use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;

#[derive(Clone)]
pub struct CloudDocumentRepository {
    pool: SqlitePool,
}

fn database_error(_: impl std::fmt::Display) -> crate::error::AppErrorDto {
    cloud_error(
        "index_failed",
        "本机文档索引不可用，请重新打开文档库；文件内容保持不变",
    )
}

impl CloudDocumentRepository {
    pub async fn new() -> AppResult<Self> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .map_err(database_error)?;
        sqlx::query("PRAGMA max_page_count = 32768")
            .execute(&pool)
            .await
            .map_err(database_error)?;
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&pool)
            .await
            .map_err(database_error)?;
        sqlx::query("PRAGMA busy_timeout = 5000")
            .execute(&pool)
            .await
            .map_err(database_error)?;
        sqlx::query("CREATE TABLE entries(id TEXT PRIMARY KEY, parent_id TEXT, name TEXT NOT NULL, deleted INTEGER NOT NULL, hidden INTEGER NOT NULL, pinned INTEGER NOT NULL, folder INTEGER NOT NULL, updated_at TEXT NOT NULL, metadata TEXT NOT NULL)").execute(&pool).await.map_err(database_error)?;
        sqlx::query("CREATE INDEX by_parent ON entries(parent_id, deleted, hidden)")
            .execute(&pool)
            .await
            .map_err(database_error)?;
        Ok(Self { pool })
    }

    pub async fn rebuild(&self, entries: &[CloudDocumentMeta]) -> AppResult<()> {
        if entries.len() > MAX_ENTITIES {
            return Err(cloud_error("library_limit", "文档数量超过上限"));
        }
        let map: std::collections::HashMap<_, _> = entries
            .iter()
            .map(|meta| (meta.id.as_str(), meta))
            .collect();
        let mut transaction = self.pool.begin().await.map_err(database_error)?;
        sqlx::query("DELETE FROM entries")
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
        for meta in entries {
            meta.validate()?;
            let mut parent = meta.parent_id.as_deref();
            let mut hidden = false;
            for depth in 0..=MAX_DEPTH {
                let Some(id) = parent else {
                    break;
                };
                if depth == MAX_DEPTH {
                    return Err(cloud_error("invalid_parent", "目录存在循环或超过层级限制"));
                }
                let Some(ancestor) = map.get(id) else {
                    hidden = true;
                    break;
                };
                if ancestor.kind != CloudDocumentKind::Folder {
                    return Err(cloud_error("invalid_parent", "文档父项不是目录"));
                }
                hidden |= ancestor.deleted;
                parent = ancestor.parent_id.as_deref();
            }
            let json = serde_json::to_string(meta).map_err(database_error)?;
            sqlx::query("INSERT INTO entries VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&meta.id)
                .bind(&meta.parent_id)
                .bind(meta.name.to_lowercase())
                .bind(meta.deleted)
                .bind(hidden)
                .bind(meta.pinned)
                .bind(meta.kind == CloudDocumentKind::Folder)
                .bind(&meta.updated_at)
                .bind(json)
                .execute(&mut *transaction)
                .await
                .map_err(database_error)?;
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(())
    }

    pub async fn list(&self, request: CloudListRequest) -> AppResult<CloudDocumentPage> {
        if let Some(id) = &request.parent_id {
            validate_id(id)?;
        }
        if request.offset as usize > MAX_ENTITIES || request.search.chars().count() > 160 {
            return Err(cloud_error("invalid_query", "分页或搜索条件超过限制"));
        }
        let search = request.search.trim().to_lowercase();
        // instr treats '%' and '_' literally. Search doesn't accept SQL patterns.
        let rows = sqlx::query("SELECT metadata FROM entries WHERE deleted = ? AND hidden = 0 AND ((? = '' AND parent_id IS ?) OR (? != '' AND instr(name, ?) > 0)) ORDER BY pinned DESC, folder DESC, name, id LIMIT ? OFFSET ?")
            .bind(request.deleted).bind(&search).bind(&request.parent_id).bind(&search).bind(&search)
            .bind((PAGE_SIZE + 1) as i64).bind(request.offset as i64)
            .fetch_all(&self.pool).await.map_err(database_error)?;
        let has_more = rows.len() > PAGE_SIZE;
        let entries = rows
            .into_iter()
            .take(PAGE_SIZE)
            .map(|row| {
                let value: String = row.try_get("metadata").map_err(database_error)?;
                serde_json::from_str(&value).map_err(database_error)
            })
            .collect::<AppResult<Vec<CloudDocumentMeta>>>()?;
        Ok(CloudDocumentPage {
            entries,
            next_offset: has_more.then_some(request.offset + PAGE_SIZE as u32),
        })
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}
