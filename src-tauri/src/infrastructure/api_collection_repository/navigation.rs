use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};
use sqlx::{Sqlite, Transaction};

use super::*;

#[cfg(test)]
mod tests;

impl ApiCollectionRepository {
    pub(crate) async fn descendant_ids(&self, id: &str) -> AppResult<HashSet<String>> {
        let _operation = self.admit()?;
        validate_id(id)?;
        let mut tx = self.pool()?.begin().await.map_err(storage)?;
        tx_node(&mut tx, id).await?;
        Ok(subtree(&mut tx, id)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect())
    }
    pub async fn deletion_preview(&self, id: &str) -> AppResult<CollectionDeletionPreview> {
        let _operation = self.admit()?;
        validate_id(id)?;
        let mut tx = self.pool()?.begin().await.map_err(storage)?;
        let node = tx_node(&mut tx, id).await?;
        let count = subtree(&mut tx, id).await?.len() as u32;
        Ok(CollectionDeletionPreview { node, count })
    }
    pub(super) async fn path(&self, id: &str) -> AppResult<CollectionNodePath> {
        let node = self.node(id).await?;
        let mut ancestors = Vec::new();
        let mut cursor = node.parent_id.clone();
        while let Some(parent) = cursor {
            if ancestors.len() >= MAX_DEPTH {
                return Err(error("invalid_data", "目录层级无效"));
            }
            let ancestor = self.node(&parent).await?;
            cursor = ancestor.parent_id.clone();
            ancestors.push(ancestor);
        }
        ancestors.reverse();
        Ok(CollectionNodePath { node, ancestors })
    }

    pub async fn paths(&self, ids: Vec<String>) -> AppResult<Vec<CollectionNodePath>> {
        let _operation = self.admit()?;
        if ids.len() > 32 {
            return Err(error("tab_limit", "一次最多刷新 32 个标签路径"));
        }
        let mut paths = Vec::with_capacity(ids.len());
        for id in ids {
            validate_id(&id)?;
            match self.path(&id).await {
                Ok(path) => paths.push(path),
                Err(cause) if cause.code == "collection.not_found" => {}
                Err(cause) => return Err(cause),
            }
        }
        Ok(paths)
    }

    pub async fn search(
        &self,
        request: SearchCollectionNodesRequest,
    ) -> AppResult<CollectionSearchPage> {
        let _operation = self.admit()?;
        if request.query.len() > 1024
            || request.query.trim().is_empty()
            || request.query.chars().any(char::is_control)
        {
            return Err(error("invalid_search", "请输入 1–1024 字节的名称或 URL"));
        }
        if let Some(cursor) = &request.cursor {
            validate_id(cursor)?;
        }
        let query = request.query.trim().to_lowercase();
        // At most 200 small URL blobs and 50 matches per IPC, with a two-second scan budget.
        // A continuation cursor makes an incomplete scan visible rather than claiming no matches.
        let rows = sqlx::query("SELECT n.id,n.name,u.protected_url,CASE WHEN u.node_id IS NULL AND length(d.protected_payload)<=32768 THEN d.protected_payload END AS legacy_payload FROM api_collection_nodes n JOIN api_collection_definitions d ON d.node_id=n.id LEFT JOIN api_collection_urls u ON u.node_id=n.id WHERE n.id>? ORDER BY n.id LIMIT 201")
            .bind(request.cursor.as_deref().unwrap_or("")).fetch_all(self.pool()?).await.map_err(storage)?;
        let start = Instant::now();
        let mut items = Vec::new();
        let mut scanned = 0;
        let mut last = None;
        for row in rows.iter().take(200) {
            if start.elapsed() >= Duration::from_secs(2) && scanned > 0 {
                break;
            }
            let id: String = row.try_get("id").map_err(storage)?;
            let name: String = row.try_get("name").map_err(storage)?;
            let mut matches = name.to_lowercase().contains(&query);
            if !matches {
                if let Some(bytes) = row
                    .try_get::<Option<Vec<u8>>, _>("protected_url")
                    .map_err(storage)?
                {
                    if bytes.len() > 32768 {
                        return Err(error("invalid_data", "搜索地址大小无效"));
                    }
                    let protector = self.protector.clone();
                    let permit = self
                        .blocking
                        .clone()
                        .try_acquire_owned()
                        .map_err(|_| error("busy", "后台操作繁忙，请稍后重试").retryable())?;
                    matches = tokio::task::spawn_blocking(move || {
                        let _permit = permit;
                        let plain = zeroize::Zeroizing::new(protector.unprotect(&bytes)?);
                        let url = std::str::from_utf8(&plain)
                            .map_err(|_| error("invalid_data", "搜索地址内容无效"))?;
                        if url.len() > 8192 {
                            return Err(error("invalid_data", "搜索地址超过上限"));
                        }
                        Ok::<_, AppErrorDto>(url.to_lowercase())
                    })
                    .await
                    .map_err(|_| error("storage_failed", "无法读取搜索地址"))??
                    .contains(&query);
                } else if let Some(bytes) = row
                    .try_get::<Option<Vec<u8>>, _>("legacy_payload")
                    .map_err(storage)?
                {
                    matches = self
                        .decode(bytes)
                        .await?
                        .url
                        .to_lowercase()
                        .contains(&query);
                } else {
                    return Err(error(
                        "search_index_missing",
                        "地址索引缺失，请重新保存该接口后搜索",
                    ));
                }
            }
            scanned += 1;
            last = Some(id.clone());
            if matches {
                items.push(self.path(&id).await?);
            }
            if items.len() >= 50 {
                break;
            }
        }
        let more = (scanned as usize) < rows.len();
        Ok(CollectionSearchPage {
            items,
            next_cursor: if more { last } else { None },
            scanned,
        })
    }

    pub async fn mutate_navigation(
        &self,
        request: MutateCollectionNavigationRequest,
    ) -> AppResult<CollectionNavigationResult> {
        let _operation = self.admit()?;
        validate_id(&request.mutation_id)?;
        validate_id(&request.node_id)?;
        if request.watched_ids.len() > 32 {
            return Err(error("tab_limit", "最多关联 32 个打开的标签"));
        }
        for id in &request.watched_ids {
            validate_id(id)?;
        }
        if request.expected_revision == u32::MAX {
            return Err(error("revision_limit", "目录修订号已达到上限"));
        }
        match &request.action {
            CollectionNavigationAction::Rename { name } => validate_name(name)?,
            CollectionNavigationAction::Copy { id } => validate_id(id)?,
            CollectionNavigationAction::Move { target_id, .. } => validate_id(target_id)?,
            CollectionNavigationAction::Delete { .. } => {}
        }
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_vec(&request)
                    .map_err(|_| error("invalid_definition", "目录操作无效"))?
            )
        );
        let _mutation = self
            .mutations
            .try_lock()
            .map_err(|_| error("busy", "目录正在更新，请稍后重试").retryable())?;
        let mut tx = self
            .pool()?
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(storage)?;
        if let Some(row) =
            sqlx::query("SELECT fingerprint,result_json FROM api_collection_mutations WHERE id=?")
                .bind(&request.mutation_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?
        {
            if row.try_get::<String, _>("fingerprint").map_err(storage)? != fingerprint {
                return Err(error("mutation_conflict", "操作标识已被其他目录变更使用"));
            }
            return serde_json::from_str(
                &row.try_get::<String, _>("result_json").map_err(storage)?,
            )
            .map_err(|_| error("invalid_data", "目录操作记录无效"));
        }
        let node = tx_node(&mut tx, &request.node_id).await?;
        if node.revision != request.expected_revision {
            return Err(error("revision_conflict", "目录已经更新，请刷新后重试"));
        }
        let mut result = CollectionNavigationResult {
            node: None,
            previous_revision: node.revision,
            deleted_count: 0,
            deleted_tabs: Vec::new(),
        };
        let mut deleted_ids = HashSet::new();
        match &request.action {
            CollectionNavigationAction::Rename { name } => {
                sqlx::query("UPDATE api_collection_nodes SET name=?,revision=revision+1,updated_at=? WHERE id=?")
                    .bind(name).bind(chrono::Utc::now().to_rfc3339()).bind(&node.id).execute(&mut *tx).await.map_err(storage)?;
                result.node = Some(tx_node(&mut tx, &node.id).await?);
            }
            CollectionNavigationAction::Copy { id } => {
                if node.kind.is_container() {
                    return Err(error("invalid_operation", "只支持复制接口"));
                }
                let count: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM api_collection_nodes WHERE collection_id=?",
                )
                .bind(&node.collection_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                if count >= MAX_NODES {
                    return Err(error("node_limit", "集合节点已达 10000 项上限"));
                }
                let base: String = node.name.chars().take(106).collect();
                let mut name = format!("{base} 副本");
                for attempt in 1..=17 {
                    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM api_collection_nodes WHERE parent_id IS ? AND name=? COLLATE NOCASE)").bind(&node.parent_id).bind(&name).fetch_one(&mut *tx).await.map_err(storage)?;
                    if !exists {
                        break;
                    }
                    name = if attempt == 17 {
                        format!("{base} 副本 {}", &id[..8])
                    } else {
                        format!("{base} 副本 {}", attempt + 1)
                    };
                }
                let now = chrono::Utc::now().to_rfc3339();
                sqlx::query("INSERT INTO api_collection_nodes(id,collection_id,parent_id,kind,name,method,position,revision,created_at,updated_at) SELECT ?,collection_id,parent_id,kind,?,method,(SELECT COALESCE(MAX(position),-1)+1 FROM api_collection_nodes WHERE parent_id IS ?),1,?,? FROM api_collection_nodes WHERE id=?")
                    .bind(id).bind(name).bind(&node.parent_id).bind(&now).bind(&now).bind(&node.id).execute(&mut *tx).await.map_err(storage)?;
                sqlx::query("INSERT INTO api_collection_definitions(node_id,schema_version,protected_payload) SELECT ?,schema_version,protected_payload FROM api_collection_definitions WHERE node_id=?")
                    .bind(id).bind(&node.id).execute(&mut *tx).await.map_err(storage)?;
                sqlx::query("INSERT INTO api_collection_urls(node_id,protected_url) SELECT ?,protected_url FROM api_collection_urls WHERE node_id=?")
                    .bind(id).bind(&node.id).execute(&mut *tx).await.map_err(storage)?;
                result.node = Some(tx_node(&mut tx, id).await?);
            }
            CollectionNavigationAction::Delete { expected_count } => {
                let descendants = subtree(&mut tx, &node.id).await?;
                if *expected_count as usize != descendants.len() {
                    return Err(error(
                        "revision_conflict",
                        "子目录数量已经变化，请重新确认删除范围",
                    ));
                }
                result.deleted_count = descendants.len() as u32;
                let ids: HashSet<_> = descendants.into_iter().map(|(id, _)| id).collect();
                result.deleted_tabs = request
                    .watched_ids
                    .iter()
                    .filter(|id| ids.contains(*id))
                    .cloned()
                    .collect();
                deleted_ids = ids;
                sqlx::query("DELETE FROM api_collection_nodes WHERE id=?")
                    .bind(&node.id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
            }
            CollectionNavigationAction::Move {
                target_id,
                placement,
            } => {
                if node.kind == CollectionNodeKind::Collection {
                    return Err(error("invalid_operation", "集合根节点不参与拖拽"));
                }
                let target = tx_node(&mut tx, target_id).await?;
                if target.collection_id != node.collection_id {
                    return Err(error("cross_collection", "只能在同一集合内移动"));
                }
                let (parent, position) = match placement {
                    CollectionPlacement::Inside => {
                        if !target.kind.is_container() {
                            return Err(error("invalid_parent", "接口不能包含子节点"));
                        }
                        let position: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(position),-1)+1 FROM api_collection_nodes WHERE parent_id=?").bind(target_id).fetch_one(&mut *tx).await.map_err(storage)?;
                        (target.id.clone(), position)
                    }
                    CollectionPlacement::Before | CollectionPlacement::After => {
                        let parent = target
                            .parent_id
                            .clone()
                            .ok_or_else(|| error("invalid_parent", "不能将接口移到集合之外"))?;
                        (
                            parent,
                            i64::from(target.position)
                                + i64::from(matches!(placement, CollectionPlacement::After)),
                        )
                    }
                };
                let descendants = subtree(&mut tx, &node.id).await?;
                if target.id == node.id || descendants.iter().any(|(id, _)| id == &parent) {
                    return Err(error("cycle", "不能移入自身或后代目录"));
                }
                let mut cursor = Some(parent.clone());
                let mut depth = 0;
                while let Some(id) = cursor {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err(error("depth_limit", "文件夹层级超过 32 层上限"));
                    }
                    cursor = tx_node(&mut tx, &id).await?.parent_id;
                }
                let subtree_depth = descendants
                    .iter()
                    .map(|(_, depth)| *depth)
                    .max()
                    .unwrap_or(0);
                if depth + subtree_depth > MAX_DEPTH {
                    return Err(error("depth_limit", "移动后文件夹层级超过 32 层上限"));
                }
                sqlx::query("UPDATE api_collection_nodes SET position=position+1 WHERE parent_id=? AND position>=? AND id<>?").bind(&parent).bind(position).bind(&node.id).execute(&mut *tx).await.map_err(storage)?;
                sqlx::query("UPDATE api_collection_nodes SET parent_id=?,position=?,revision=revision+1,updated_at=? WHERE id=?")
                    .bind(parent).bind(position).bind(chrono::Utc::now().to_rfc3339()).bind(&node.id).execute(&mut *tx).await.map_err(storage)?;
                result.node = Some(tx_node(&mut tx, &node.id).await?);
            }
        }
        let json = serde_json::to_string(&result)
            .map_err(|_| error("invalid_data", "无法保存目录操作记录"))?;
        if json.len() > 16384 {
            return Err(error("payload_limit", "目录操作记录超过上限"));
        }
        sqlx::query(
            "INSERT INTO api_collection_mutations(id,fingerprint,result_json) VALUES (?,?,?)",
        )
        .bind(&request.mutation_id)
        .bind(fingerprint)
        .bind(json)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
        sqlx::query("DELETE FROM api_collection_mutations WHERE rowid NOT IN (SELECT rowid FROM api_collection_mutations ORDER BY rowid DESC LIMIT 256)").execute(&mut *tx).await.map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        self.forget_secrets(&deleted_ids)?;
        Ok(result)
    }
}

async fn tx_node(tx: &mut Transaction<'_, Sqlite>, id: &str) -> AppResult<CollectionNode> {
    let row = sqlx::query("SELECT n.id,n.collection_id,n.parent_id,n.kind,n.name,n.method,n.position,n.revision,(SELECT COUNT(*) FROM api_collection_nodes c WHERE c.parent_id=n.id) AS child_count FROM api_collection_nodes n WHERE n.id=?")
        .bind(id).fetch_optional(&mut **tx).await.map_err(storage)?.ok_or_else(|| error("not_found", "集合节点不存在或已删除"))?;
    parse_node(&row)
}

async fn subtree(tx: &mut Transaction<'_, Sqlite>, id: &str) -> AppResult<Vec<(String, usize)>> {
    let rows: Vec<(String, i64)> = sqlx::query_as("WITH RECURSIVE tree(id,depth) AS (SELECT id,0 FROM api_collection_nodes WHERE id=? UNION ALL SELECT n.id,t.depth+1 FROM api_collection_nodes n JOIN tree t ON n.parent_id=t.id WHERE t.depth<32) SELECT id,depth FROM tree LIMIT 10001")
        .bind(id).fetch_all(&mut **tx).await.map_err(storage)?;
    if rows.len() > MAX_NODES as usize {
        return Err(error("node_limit", "目录节点超过上限"));
    }
    Ok(rows
        .into_iter()
        .map(|(id, depth)| (id, depth as usize))
        .collect())
}
