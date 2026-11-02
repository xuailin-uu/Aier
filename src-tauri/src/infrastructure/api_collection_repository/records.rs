use super::*;
use crate::modules::api_collections::history::*;
use serde::{Serialize, de::DeserializeOwned};

impl ApiCollectionRepository {
    pub async fn all_history_page(
        &self,
        offset: u32,
        limit: u16,
    ) -> AppResult<CollectionRequestHistoryPage> {
        let _operation = self.admit()?;
        if limit == 0 || limit > 50 || offset > MAX_HISTORY_ENTRIES {
            return Err(error("invalid_page", "历史分页范围无效"));
        }
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_history")
            .fetch_one(self.pool()?)
            .await
            .map_err(storage)?;
        let rows = sqlx::query("SELECT id,collection_id,node_id,node_name,method,target,state,status,started_at,duration_ms,received_bytes,protected_payload FROM api_collection_history ORDER BY started_at DESC,id DESC LIMIT ? OFFSET ?")
            .bind(i64::from(limit)).bind(i64::from(offset)).fetch_all(self.pool()?).await.map_err(storage)?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            let payload: StoredHistory = self
                .unprotect_record(
                    row.try_get("protected_payload").map_err(storage)?,
                    MAX_HISTORY_RECORD_BYTES,
                )
                .await?;
            if payload.schema_version != 1 {
                return Err(error("invalid_data", "历史记录版本无效"));
            }
            items.push(CollectionRequestHistoryEntry {
                collection_id: row.try_get("collection_id").map_err(storage)?,
                entry: history_entry(&row)?,
                url: payload.public_request_url,
            });
        }
        let end = offset + items.len() as u32;
        Ok(CollectionRequestHistoryPage {
            items,
            total: total as u32,
            next_offset: (end < total as u32).then_some(end),
        })
    }
    pub async fn delete_history(&self, ids: Vec<String>) -> AppResult<()> {
        let _operation = self.admit()?;
        if ids.is_empty() || ids.len() > 50 {
            return Err(error("invalid_selection", "请选择 1–50 条历史记录"));
        }
        for id in &ids {
            validate_id(id)?;
        }
        let _mutation = self
            .mutations
            .try_lock()
            .map_err(|_| error("busy", "历史记录正在更新").retryable())?;
        let mut tx = self.pool()?.begin().await.map_err(storage)?;
        for id in ids {
            sqlx::query("DELETE FROM api_collection_history WHERE id=?")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
        }
        tx.commit().await.map_err(storage)?;
        Ok(())
    }
    pub(super) async fn protect_record<T: Serialize + Send + 'static>(
        &self,
        value: T,
        plain_limit: usize,
        encrypted_limit: usize,
    ) -> AppResult<Vec<u8>> {
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| error("closing", "后台操作正在关闭"))?;
        let protector = self.protector.clone();
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let plain = encode_bounded(&value, plain_limit)?;
                let protected = protector.protect(&plain)?;
                if protected.len() > encrypted_limit {
                    return Err(error("record_limit", "受保护记录超过大小上限"));
                }
                Ok(protected)
            })
            .await
            .map_err(|_| error("storage_failed", "无法保护集合记录"))?
    }
    pub(super) async fn unprotect_record<T: DeserializeOwned + Send + 'static>(
        &self,
        bytes: Vec<u8>,
        limit: usize,
    ) -> AppResult<T> {
        if bytes.len() > limit {
            return Err(error("invalid_data", "受保护记录超过大小上限"));
        }
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| error("closing", "后台操作正在关闭"))?;
        let protector = self.protector.clone();
        self.jobs
            .spawn_blocking(move || {
                let _permit = permit;
                let plain = zeroize::Zeroizing::new(protector.unprotect(&bytes)?);
                if plain.len() > limit {
                    return Err(error("invalid_data", "集合记录解码后超出范围"));
                }
                serde_json::from_slice(&plain)
                    .map_err(|_| error("invalid_data", "集合记录版本或内容无效"))
            })
            .await
            .map_err(|_| error("storage_failed", "无法读取受保护集合记录"))?
    }

    pub(crate) async fn append_history(
        &self,
        collection: &str,
        entry: CollectionHistoryEntry,
        payload: StoredHistory,
    ) -> AppResult<()> {
        let _operation = self.finalizer_permit().await?;
        validate_id(collection)?;
        validate_id(&entry.id)?;
        if payload.schema_version != 1
            || entry.target.len() > 1024
            || entry.name.is_empty()
            || entry.name.len() > 512
        {
            return Err(error("invalid_history", "历史记录无效"));
        }
        let protected_url = self
            .protect_record(
                payload.suggestion_url.clone().unwrap_or_default(),
                32770,
                49152,
            )
            .await?;
        let bytes = self
            .protect_record(
                payload,
                MAX_HISTORY_RECORD_BYTES - 16384,
                MAX_HISTORY_RECORD_BYTES,
            )
            .await?;
        let _mutation = self.mutations.lock().await;
        let mut tx = self.pool()?.begin().await.map_err(storage)?;
        sqlx::query("DELETE FROM api_collection_history WHERE id IN (SELECT id FROM api_collection_history WHERE collection_id=? ORDER BY started_at DESC,id DESC LIMIT -1 OFFSET ?)")
            .bind(collection).bind(i64::from(MAX_HISTORY_PER_COLLECTION-1)).execute(&mut *tx).await.map_err(storage)?;
        sqlx::query("DELETE FROM api_collection_history WHERE id IN (SELECT id FROM (SELECT id,ROW_NUMBER() OVER (ORDER BY started_at DESC,id DESC) AS n,SUM(length(protected_payload)+length(protected_url)) OVER (ORDER BY started_at DESC,id DESC) AS bytes FROM api_collection_history) WHERE n>? OR bytes>?)")
            .bind(i64::from(MAX_HISTORY_ENTRIES-1)).bind((MAX_HISTORY_BYTES-bytes.len()) as i64).execute(&mut *tx).await.map_err(storage)?;
        sqlx::query("INSERT INTO api_collection_history(id,collection_id,node_id,node_name,method,target,state,status,started_at,duration_ms,received_bytes,schema_version,protected_url,protected_payload) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(entry.id).bind(collection).bind(entry.node_id).bind(entry.name).bind(entry.method.wire_method().as_str()).bind(entry.target)
            .bind(match entry.state { crate::modules::api_collections::http_domain::CollectionHttpState::Completed=>"completed", crate::modules::api_collections::http_domain::CollectionHttpState::Cancelled=>"cancelled", _=>"failed" })
            .bind(entry.status.map(i64::from)).bind(entry.started_at).bind(i64::from(entry.duration_ms)).bind(i64::from(entry.received_bytes)).bind(1i64).bind(protected_url).bind(bytes)
            .execute(&mut *tx).await.map_err(storage)?;
        tx.commit().await.map_err(storage)?;
        Ok(())
    }

    pub async fn history_page(
        &self,
        request: ListCollectionHistoryRequest,
    ) -> AppResult<CollectionHistoryPage> {
        let _operation = self.admit()?;
        validate_id(&request.collection_id)?;
        if request.limit == 0 || request.limit > 50 || request.offset > MAX_HISTORY_ENTRIES {
            return Err(error("invalid_page", "历史分页范围无效"));
        }
        if self.node(&request.collection_id).await?.kind != CollectionNodeKind::Collection {
            return Err(error("invalid_parent", "请选择集合查看历史"));
        }
        let total: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM api_collection_history WHERE collection_id=?")
                .bind(&request.collection_id)
                .fetch_one(self.pool()?)
                .await
                .map_err(storage)?;
        let rows=sqlx::query("SELECT id,node_id,node_name,method,target,state,status,started_at,duration_ms,received_bytes FROM api_collection_history WHERE collection_id=? ORDER BY started_at DESC,id DESC LIMIT ? OFFSET ?")
            .bind(&request.collection_id).bind(i64::from(request.limit)).bind(i64::from(request.offset)).fetch_all(self.pool()?).await.map_err(storage)?;
        let items = rows
            .iter()
            .map(history_entry)
            .collect::<AppResult<Vec<_>>>()?;
        let end = request.offset + items.len() as u32;
        Ok(CollectionHistoryPage {
            items,
            total: total as u32,
            next_offset: (end < total as u32).then_some(end),
        })
    }

    pub async fn history_detail(
        &self,
        collection: String,
        id: String,
    ) -> AppResult<CollectionHistoryDetail> {
        let _operation = self.admit()?;
        validate_id(&collection)?;
        validate_id(&id)?;
        let row=sqlx::query("SELECT id,node_id,node_name,method,target,state,status,started_at,duration_ms,received_bytes,protected_payload FROM api_collection_history WHERE collection_id=? AND id=?").bind(collection).bind(id).fetch_optional(self.pool()?).await.map_err(storage)?.ok_or_else(||error("history_not_found", "历史记录已回收"))?;
        let entry = history_entry(&row)?;
        let payload: StoredHistory = self
            .unprotect_record(
                row.try_get("protected_payload").map_err(storage)?,
                MAX_HISTORY_RECORD_BYTES,
            )
            .await?;
        if payload.schema_version != 1 {
            return Err(error("invalid_data", "历史记录版本无效"));
        }
        Ok(CollectionHistoryDetail {
            entry,
            request_url: payload.public_request_url,
            request_headers: payload
                .request_headers
                .into_iter()
                .map(
                    |h| crate::modules::api_collections::http_domain::CollectionHttpHeader {
                        name: h.name,
                        value: if h.secret {
                            "<redacted>".into()
                        } else {
                            h.value
                        },
                    },
                )
                .collect(),
            request_body: payload.request_body,
            request_truncated: payload.request_truncated,
            response_headers: payload.response_headers,
            response_body: payload.response_body,
            response_encoding: payload.response_encoding,
            response_truncated: payload.response_truncated,
            failure: payload.failure,
        })
    }

    pub async fn history_urls(
        &self,
        collection: String,
        prefix: String,
    ) -> AppResult<Vec<CollectionUrlSuggestion>> {
        let _operation = self.admit()?;
        validate_id(&collection)?;
        if prefix.len() > 8192 || prefix.chars().any(char::is_control) {
            return Err(error("invalid_url", "URL 提示输入无效"));
        }
        let rows=sqlx::query("SELECT started_at,protected_url FROM api_collection_history WHERE collection_id=? ORDER BY started_at DESC,id DESC LIMIT 50").bind(collection).fetch_all(self.pool()?).await.map_err(storage)?;
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for row in rows {
            let request_url: String = self
                .unprotect_record(row.try_get("protected_url").map_err(storage)?, 49152)
                .await?;
            let Ok(url) =
                crate::modules::api_collections::protocol::validate_target(&request_url, false)
            else {
                continue;
            };
            // Credential-bearing URLs remain in protected history, never suggestion caches.
            if url
                .query_pairs()
                .any(|(key, _)| crate::modules::api_collections::configuration::sensitive_key(&key))
            {
                continue;
            }
            if request_url.starts_with(&prefix) && seen.insert(request_url.clone()) {
                items.push(CollectionUrlSuggestion {
                    url: request_url,
                    last_used_at: row.try_get("started_at").map_err(storage)?,
                });
                if items.len() == 12 {
                    break;
                }
            }
        }
        Ok(items)
    }
}

fn history_entry(row: &SqliteRow) -> AppResult<CollectionHistoryEntry> {
    use crate::modules::api_collections::http_domain::CollectionHttpState;
    let method: String = row.try_get("method").map_err(storage)?;
    let method = serde_json::from_value(serde_json::Value::String(method))
        .map_err(|_| error("invalid_data", "历史方法无效"))?;
    let state: String = row.try_get("state").map_err(storage)?;
    Ok(CollectionHistoryEntry {
        id: row.try_get("id").map_err(storage)?,
        node_id: row.try_get("node_id").map_err(storage)?,
        name: row.try_get("node_name").map_err(storage)?,
        method,
        target: row.try_get("target").map_err(storage)?,
        state: match state.as_str() {
            "completed" => CollectionHttpState::Completed,
            "cancelled" => CollectionHttpState::Cancelled,
            _ => CollectionHttpState::Failed,
        },
        status: row
            .try_get::<Option<i64>, _>("status")
            .map_err(storage)?
            .map(|v| v as u16),
        started_at: row.try_get("started_at").map_err(storage)?,
        duration_ms: row.try_get::<i64, _>("duration_ms").map_err(storage)? as u32,
        received_bytes: row.try_get::<i64, _>("received_bytes").map_err(storage)? as u32,
    })
}
