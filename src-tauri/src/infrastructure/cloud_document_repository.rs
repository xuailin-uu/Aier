//! Rebuildable local metadata index. No SQLite/WAL files enter the synced library.
//! A private in-memory database has a 128 MiB page budget and one connection.
use sqlx::{Row, SqlitePool, sqlite::SqlitePoolOptions};

use crate::error::AppResult;
use crate::modules::cloud_documents::domain::*;

#[derive(Clone)]
pub struct CloudDocumentRepository {
    pool: SqlitePool,
}

fn database_error(error: impl std::fmt::Display) -> crate::error::AppErrorDto {
    tracing::warn!(error = %error, "cloud document metadata index failed");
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
        sqlx::query("CREATE TABLE entries(id TEXT PRIMARY KEY, parent_id TEXT, name TEXT NOT NULL, deleted INTEGER NOT NULL, hidden INTEGER NOT NULL, pinned INTEGER NOT NULL, folder INTEGER NOT NULL, updated_at TEXT NOT NULL, metadata TEXT NOT NULL, path TEXT NOT NULL, search_path TEXT NOT NULL, ancestors TEXT NOT NULL, sort_path TEXT NOT NULL)").execute(&pool).await.map_err(database_error)?;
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
        let mut siblings = entries.iter().collect::<Vec<_>>();
        siblings.sort_by_key(|meta| {
            (
                meta.parent_id.as_deref(),
                !meta.pinned,
                meta.kind != CloudDocumentKind::Folder,
                meta.name.to_lowercase(),
                &meta.id,
            )
        });
        let ranks: std::collections::HashMap<_, _> = siblings
            .iter()
            .enumerate()
            .map(|(rank, meta)| (meta.id.as_str(), format!("{rank:05}")))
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
            let mut path_parts = vec![meta.name.clone()];
            let mut ancestors = Vec::new();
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
                path_parts.push(ancestor.name.clone());
                ancestors.push(ancestor.id.clone());
                parent = ancestor.parent_id.as_deref();
            }
            path_parts.reverse();
            ancestors.reverse();
            let sort_path = ancestors
                .iter()
                .chain(std::iter::once(&meta.id))
                .filter_map(|id| ranks.get(id.as_str()).cloned())
                .collect::<Vec<_>>()
                .join("/");
            let path = path_parts.join(" / ");
            let json = serde_json::to_string(meta).map_err(database_error)?;
            sqlx::query("INSERT INTO entries VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&meta.id)
                .bind(&meta.parent_id)
                .bind(meta.name.to_lowercase())
                .bind(meta.deleted)
                .bind(hidden)
                .bind(meta.pinned)
                .bind(meta.kind == CloudDocumentKind::Folder)
                .bind(&meta.updated_at)
                .bind(json)
                .bind(&path)
                .bind(path.to_lowercase())
                .bind(serde_json::to_string(&ancestors).map_err(database_error)?)
                .bind(sort_path)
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
        if let Some(expanded) = &request.expanded_ids {
            if expanded.len() > 2_000 {
                return Err(cloud_error("invalid_query", "展开目录超过 2,000 项"));
            }
            for id in expanded {
                validate_id(id)?;
            }
        }
        if let Some(id) = &request.reveal_id {
            validate_id(id)?;
        }
        let tree = request.expanded_ids.is_some()
            && search.is_empty()
            && !request.pinned_only
            && !request.deleted
            && !request.all_documents;
        let expanded = serde_json::to_string(&request.expanded_ids.as_deref().unwrap_or_default())
            .map_err(database_error)?;
        // Bound parameters, literal search, and SQL pagination keep WebView metadata bounded.
        let page_size = if request.folders_only { 40 } else { PAGE_SIZE };
        let query = "WITH visible AS (SELECT metadata, path, ancestors, id, ROW_NUMBER() OVER (ORDER BY CASE WHEN ? THEN sort_path END, pinned DESC, folder DESC, name, id) - 1 AS position FROM entries WHERE deleted = ? AND hidden = 0 AND (? IS NULL OR json_extract(metadata, '$.kind') = ?) AND (? = 0 OR pinned = 1) AND (? = 0 OR folder = 1) AND ((? = 1 AND NOT EXISTS (SELECT 1 FROM json_each(ancestors) a WHERE a.value NOT IN (SELECT value FROM json_each(?)))) OR (? = 0 AND ((? = '' AND (? = 1 OR parent_id IS ?)) OR (? != '' AND instr(search_path, ?) > 0))))) SELECT metadata, path, ancestors, position, EXISTS(SELECT 1 FROM entries child WHERE child.parent_id = visible.id AND child.deleted = 0 AND child.hidden = 0) AS has_children FROM visible WHERE position >= COALESCE((SELECT CAST(position / ? AS INTEGER) * ? FROM visible WHERE id = ?), ?) ORDER BY position LIMIT ?";
        let kind = request.kind.map(|kind| match kind {
            CloudDocumentKind::Folder => "folder",
            CloudDocumentKind::Text => "text",
            CloudDocumentKind::Markdown => "markdown",
            CloudDocumentKind::Board => "board",
            CloudDocumentKind::Sheet => "sheet",
            CloudDocumentKind::Document => "document",
            CloudDocumentKind::Slides => "slides",
            CloudDocumentKind::Binary => "binary",
        });
        let rows = sqlx::query(query)
            .bind(tree)
            .bind(request.deleted)
            .bind(kind)
            .bind(kind)
            .bind(request.pinned_only)
            .bind(request.folders_only)
            .bind(tree)
            .bind(expanded)
            .bind(tree)
            .bind(&search)
            .bind(request.pinned_only || request.all_documents)
            .bind(&request.parent_id)
            .bind(&search)
            .bind(&search)
            .bind(page_size as i64)
            .bind(page_size as i64)
            .bind(&request.reveal_id)
            .bind(request.offset as i64)
            .bind((page_size + 1) as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(database_error)?;
        let offset = rows
            .first()
            .map(|row| row.try_get::<i64, _>("position"))
            .transpose()
            .map_err(database_error)?
            .unwrap_or(request.offset as i64) as u32;
        let has_more = rows.len() > page_size;
        let mut entries = Vec::with_capacity(page_size);
        let mut folders_with_children = Vec::new();
        let mut paths = std::collections::BTreeMap::new();
        let mut ancestors = std::collections::BTreeMap::new();
        for row in rows.into_iter().take(page_size) {
            let value: String = row.try_get("metadata").map_err(database_error)?;
            let meta: CloudDocumentMeta = serde_json::from_str(&value).map_err(database_error)?;
            if meta.kind == CloudDocumentKind::Folder {
                let has_children: bool = row.try_get("has_children").map_err(database_error)?;
                if has_children {
                    folders_with_children.push(meta.id.clone());
                }
            }
            let path: String = row.try_get("path").map_err(database_error)?;
            paths.insert(meta.id.clone(), path);
            let lineage: String = row.try_get("ancestors").map_err(database_error)?;
            ancestors.insert(
                meta.id.clone(),
                serde_json::from_str(&lineage).map_err(database_error)?,
            );
            entries.push(meta);
        }
        Ok(CloudDocumentPage {
            activity: Default::default(),
            entries,
            folders_with_children,
            paths,
            ancestors,
            offset,
            next_offset: has_more.then_some(offset + page_size as u32),
        })
    }

    /// The synced library metadata remains the source of truth when the disposable
    /// in-memory SQLite index cannot be rebuilt or queried.
    pub fn list_catalog(
        entries: &[CloudDocumentMeta],
        request: &CloudListRequest,
    ) -> AppResult<CloudDocumentPage> {
        if request.offset as usize > MAX_ENTITIES || request.search.chars().count() > 160 {
            return Err(cloud_error("invalid_query", "分页或搜索条件超过限制"));
        }
        if let Some(id) = &request.parent_id {
            validate_id(id)?;
        }
        if let Some(id) = &request.reveal_id {
            validate_id(id)?;
        }
        if let Some(expanded) = &request.expanded_ids {
            if expanded.len() > 2_000 {
                return Err(cloud_error("invalid_query", "展开目录超过 2,000 项"));
            }
            for id in expanded {
                validate_id(id)?;
            }
        }
        let map = entries
            .iter()
            .map(|meta| (meta.id.as_str(), meta))
            .collect::<std::collections::HashMap<_, _>>();
        let mut siblings = entries.iter().collect::<Vec<_>>();
        siblings.sort_by_key(|meta| {
            (
                meta.parent_id.as_deref(),
                !meta.pinned,
                meta.kind != CloudDocumentKind::Folder,
                meta.name.to_lowercase(),
                &meta.id,
            )
        });
        let ranks = siblings
            .iter()
            .enumerate()
            .map(|(rank, meta)| (meta.id.as_str(), rank))
            .collect::<std::collections::HashMap<_, _>>();
        let tree = request.expanded_ids.is_some()
            && request.search.trim().is_empty()
            && !request.pinned_only
            && !request.deleted
            && !request.all_documents;
        let expanded = request
            .expanded_ids
            .as_ref()
            .map(|ids| {
                ids.iter()
                    .map(String::as_str)
                    .collect::<std::collections::HashSet<_>>()
            })
            .unwrap_or_default();
        let search = request.search.trim().to_lowercase();
        let mut visible = Vec::new();
        let mut child_parents = std::collections::HashSet::new();
        for meta in entries {
            let mut lineage = Vec::new();
            let mut names = vec![meta.name.as_str()];
            let mut parent = meta.parent_id.as_deref();
            let mut hidden = false;
            while let Some(id) = parent {
                if lineage.len() >= MAX_DEPTH || lineage.iter().any(|value| *value == id) {
                    hidden = true;
                    break;
                }
                let Some(ancestor) = map.get(id) else {
                    hidden = true;
                    break;
                };
                if ancestor.kind != CloudDocumentKind::Folder || ancestor.deleted {
                    hidden = true;
                    break;
                }
                lineage.push(id);
                names.push(&ancestor.name);
                parent = ancestor.parent_id.as_deref();
            }
            if hidden {
                continue;
            }
            if !meta.deleted {
                if let Some(parent) = &meta.parent_id {
                    child_parents.insert(parent.as_str());
                }
            }
            if meta.deleted != request.deleted
                || request.kind.is_some_and(|kind| kind != meta.kind)
                || (request.pinned_only && !meta.pinned)
                || (request.folders_only && meta.kind != CloudDocumentKind::Folder)
            {
                continue;
            }
            lineage.reverse();
            names.reverse();
            let path = names.join(" / ");
            if tree {
                if lineage.iter().any(|id| !expanded.contains(id)) {
                    continue;
                }
            } else if search.is_empty() {
                if !request.all_documents
                    && !request.pinned_only
                    && meta.parent_id != request.parent_id
                {
                    continue;
                }
            } else if !path.to_lowercase().contains(&search) {
                continue;
            }
            let mut sort_path = lineage
                .iter()
                .filter_map(|id| ranks.get(id).copied())
                .collect::<Vec<_>>();
            sort_path.push(*ranks.get(meta.id.as_str()).unwrap_or(&0));
            visible.push((meta, lineage, path, sort_path));
        }
        if tree {
            visible.sort_by(|a, b| a.3.cmp(&b.3));
        } else {
            visible.sort_by(|a, b| {
                (
                    !a.0.pinned,
                    a.0.kind != CloudDocumentKind::Folder,
                    a.0.name.to_lowercase(),
                    &a.0.id,
                )
                    .cmp(&(
                        !b.0.pinned,
                        b.0.kind != CloudDocumentKind::Folder,
                        b.0.name.to_lowercase(),
                        &b.0.id,
                    ))
            });
        }
        let page_size = if request.folders_only { 40 } else { PAGE_SIZE };
        let offset = request
            .reveal_id
            .as_ref()
            .and_then(|id| visible.iter().position(|row| row.0.id == *id))
            .map(|index| index / page_size * page_size)
            .unwrap_or(request.offset as usize);
        let has_more = visible.len() > offset.saturating_add(page_size);
        let mut page = CloudDocumentPage {
            activity: Default::default(),
            ancestors: Default::default(),
            offset: offset as u32,
            entries: Vec::new(),
            folders_with_children: Vec::new(),
            paths: Default::default(),
            next_offset: has_more.then_some((offset + page_size) as u32),
        };
        for (meta, lineage, path, _) in visible.into_iter().skip(offset).take(page_size) {
            if meta.kind == CloudDocumentKind::Folder && child_parents.contains(meta.id.as_str()) {
                page.folders_with_children.push(meta.id.clone());
            }
            page.ancestors.insert(
                meta.id.clone(),
                lineage.into_iter().map(str::to_owned).collect(),
            );
            page.paths.insert(meta.id.clone(), path);
            page.entries.push(meta.clone());
        }
        Ok(page)
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}
