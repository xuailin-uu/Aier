use crate::error::{AppResult, ResultExt};
use crate::infrastructure::database::Persistence;
use crate::modules::knowledge::document_index::DocumentIndexTarget;
use crate::modules::knowledge::documents::*;
use chrono::Utc;
use sqlx::{Row, SqlitePool};

fn trace_duration(started_at: &str, finished_at: Option<&str>, stored_ms: u32) -> u32 {
    if finished_at.is_none()
        && let Ok(start) = chrono::DateTime::parse_from_rfc3339(started_at)
    {
        return Utc::now()
            .signed_duration_since(start)
            .num_milliseconds()
            .clamp(0, i64::from(u32::MAX)) as u32;
    }
    stored_ms
}

#[derive(Clone)]
pub struct KnowledgeDocumentRepository {
    pool: Option<SqlitePool>,
}
impl KnowledgeDocumentRepository {
    pub fn new(persistence: &Persistence) -> Self {
        Self {
            pool: persistence.pool_handle(),
        }
    }
    fn pool(&self) -> AppResult<&SqlitePool> {
        self.pool
            .as_ref()
            .ok_or_else(|| document_error("storage_unavailable", "本地文档存储不可用"))
    }
    pub async fn list(&self, base: &str) -> AppResult<Vec<KnowledgeDocument>> {
        let rows = sqlx::query("SELECT metadata_json FROM knowledge_documents WHERE knowledge_base_id=? ORDER BY rowid ASC LIMIT 4096").bind(base).fetch_all(self.pool()?).await.app_error("knowledge.document.read_failed", "无法加载文档列表")?;
        rows.iter()
            .map(|row| {
                serde_json::from_str(
                    &row.try_get::<String, _>("metadata_json")
                        .app_error("knowledge.document.read_failed", "无法读取文档元数据")?,
                )
                .map_err(|_| document_error("corrupt_metadata", "文档元数据无效"))
            })
            .collect()
    }
    pub async fn get(&self, base: &str, id: &str) -> AppResult<KnowledgeDocument> {
        let json: Option<String> = sqlx::query_scalar(
            "SELECT metadata_json FROM knowledge_documents WHERE knowledge_base_id=? AND id=?",
        )
        .bind(base)
        .bind(id)
        .fetch_optional(self.pool()?)
        .await
        .app_error("knowledge.document.read_failed", "无法读取文档")?;
        serde_json::from_str(&json.ok_or_else(|| document_error("not_found", "文档不存在"))?)
            .map_err(|_| document_error("corrupt_metadata", "文档元数据无效"))
    }
    pub async fn upload(&self, request: ValidatedDocumentUpload) -> AppResult<KnowledgeDocument> {
        if let Ok(existing) = self
            .get(&request.knowledge_base_id, &request.document_id)
            .await
        {
            return Ok(existing);
        }
        let now = Utc::now().to_rfc3339();
        let doc = KnowledgeDocument {
            id: request.document_id,
            knowledge_base_id: request.knowledge_base_id,
            name: request
                .relative_path
                .rsplit('/')
                .next()
                .unwrap_or("")
                .into(),
            file_type: file_type(&request.relative_path)?,
            relative_path: request.relative_path,
            tags: request.tags,
            size: request.bytes.len() as u32,
            status: if request.process_after_upload {
                KnowledgeDocumentStatus::Waiting
            } else {
                KnowledgeDocumentStatus::Uploaded
            },
            stage: "uploaded".into(),
            engine: request.engine,
            error_code: None,
            error_message: None,
            chunk_count: 0,
            updated_at: now.clone(),
        };
        let json = serde_json::to_string(&doc)
            .app_error("knowledge.document.write_failed", "无法编码文档信息")?;
        // Single-statement limits serialize concurrent uploads. 1 GiB is a global hard budget.
        let inserted = sqlx::query("INSERT INTO knowledge_documents (id,knowledge_base_id,relative_path,size,metadata_json,content,updated_at) SELECT ?,?,?,?,?,?,? WHERE (SELECT COUNT(*) FROM knowledge_documents WHERE knowledge_base_id=?) < ? AND (SELECT COALESCE(SUM(size + COALESCE(length(CAST(parsed_text AS BLOB)),0)),0) FROM knowledge_documents)+? <= 1073741824 ON CONFLICT(id) DO NOTHING")
            .bind(&doc.id).bind(&doc.knowledge_base_id).bind(&doc.relative_path).bind(doc.size as i64).bind(json).bind(request.bytes).bind(&now).bind(&doc.knowledge_base_id).bind(MAX_KNOWLEDGE_DOCUMENTS).bind(doc.size as i64).execute(self.pool()?).await.app_error("knowledge.document.write_failed", "无法保存文档，路径可能已存在")?;
        if inserted.rows_affected() == 0 {
            return Err(document_error(
                "capacity",
                "文档数量或 1 GiB 总存储额度已达上限",
            ));
        }
        Ok(doc)
    }
    pub async fn save(&self, doc: &KnowledgeDocument) -> AppResult<()> {
        let json = serde_json::to_string(doc)
            .app_error("knowledge.document.write_failed", "无法编码文档信息")?;
        sqlx::query("UPDATE knowledge_documents SET metadata_json=?,updated_at=? WHERE id=? AND knowledge_base_id=?").bind(json).bind(&doc.updated_at).bind(&doc.id).bind(&doc.knowledge_base_id).execute(self.pool()?).await.app_error("knowledge.document.write_failed", "无法更新文档")?;
        Ok(())
    }
    pub async fn bytes(&self, base: &str, id: &str) -> AppResult<Vec<u8>> {
        sqlx::query_scalar(
            "SELECT content FROM knowledge_documents WHERE id=? AND knowledge_base_id=?",
        )
        .bind(id)
        .bind(base)
        .fetch_optional(self.pool()?)
        .await
        .app_error("knowledge.document.read_failed", "无法读取文档内容")?
        .ok_or_else(|| document_error("not_found", "文档不存在"))
    }
    pub async fn parsed(&self, base: &str, id: &str) -> AppResult<Option<String>> {
        sqlx::query_scalar(
            "SELECT parsed_text FROM knowledge_documents WHERE id=? AND knowledge_base_id=?",
        )
        .bind(id)
        .bind(base)
        .fetch_optional(self.pool()?)
        .await
        .app_error("knowledge.document.read_failed", "无法读取解析文本")
        .map(|value: Option<Option<String>>| value.flatten())
    }
    /// A single read prevents a move or re-import between version check and text lookup.
    pub async fn versioned_text(&self, base: &str, id: &str, version: &str) -> AppResult<String> {
        sqlx::query_scalar(
            "SELECT parsed_text FROM knowledge_documents WHERE id=? AND knowledge_base_id=? AND updated_at=? AND json_extract(metadata_json,'$.status')='completed' AND parsed_text IS NOT NULL"
        )
        .bind(id)
        .bind(base)
        .bind(version)
        .fetch_optional(self.pool()?)
        .await
        .app_error("knowledge.document.read_failed", "无法读取证据原文")?
        .ok_or_else(|| document_error("evidence_stale", "来源文档已更新、移动或移除，请重新检索"))
    }
    /// Switch all locally observable state in one CAS. An interrupted remote
    /// write leaves the previous text, timestamp and collection readable.
    pub async fn publish_revision(
        &self,
        expected: &str,
        doc: &KnowledgeDocument,
        bytes: Vec<u8>,
        text: String,
        target: &DocumentIndexTarget,
    ) -> AppResult<()> {
        let metadata = serde_json::to_string(doc)
            .app_error("knowledge.document.write_failed", "无法编码文档信息")?;
        let vector = serde_json::to_string(target)
            .app_error("knowledge.document.write_failed", "无法编码向量位置")?;
        let size = (bytes.len() + text.len()) as i64;
        let result = sqlx::query(
            "UPDATE knowledge_documents
                SET content=?, size=?, parsed_text=?, metadata_json=?, updated_at=?, vector_target=?
              WHERE knowledge_base_id=? AND id=? AND updated_at=?
                AND json_extract(metadata_json,'$.status')='completed'
                AND (SELECT COALESCE(SUM(size + COALESCE(length(CAST(parsed_text AS BLOB)),0)),0)
                       FROM knowledge_documents WHERE id<>?) + ? <= 1073741824",
        )
        .bind(bytes)
        .bind(i64::from(doc.size))
        .bind(text)
        .bind(metadata)
        .bind(&doc.updated_at)
        .bind(vector)
        .bind(&doc.knowledge_base_id)
        .bind(&doc.id)
        .bind(expected)
        .bind(&doc.id)
        .bind(size)
        .execute(self.pool()?)
        .await
        .app_error("knowledge.document.write_failed", "无法发布文档新版本")?;
        if result.rows_affected() == 0 {
            let actual = self.get(&doc.knowledge_base_id, &doc.id).await?;
            if actual.updated_at != expected || actual.status != KnowledgeDocumentStatus::Completed
            {
                return Err(revision_conflict());
            }
            return Err(document_error(
                "capacity",
                "原文与解析文本已达 1 GiB 总存储上限",
            ));
        }
        Ok(())
    }
    pub async fn save_parsed(&self, base: &str, id: &str, text: &str) -> AppResult<()> {
        let updated = sqlx::query("UPDATE knowledge_documents SET parsed_text=? WHERE id=? AND knowledge_base_id=? AND (SELECT COALESCE(SUM(size + COALESCE(length(CAST(parsed_text AS BLOB)),0)),0) FROM knowledge_documents) + ? - COALESCE(length(CAST(parsed_text AS BLOB)),0) <= 1073741824").bind(text).bind(id).bind(base).bind(text.len() as i64).execute(self.pool()?).await.app_error("knowledge.document.write_failed", "无法保存解析文本")?;
        if updated.rows_affected() == 0 {
            return Err(document_error(
                "capacity",
                "原文与解析文本已达 1 GiB 总存储上限",
            ));
        }
        Ok(())
    }
    pub async fn delete(&self, base: &str, id: &str) -> AppResult<()> {
        sqlx::query("DELETE FROM knowledge_documents WHERE id=? AND knowledge_base_id=?")
            .bind(id)
            .bind(base)
            .execute(self.pool()?)
            .await
            .app_error("knowledge.document.delete_failed", "无法删除文档")?;
        Ok(())
    }
    pub async fn target(&self, base: &str, id: &str) -> AppResult<Option<DocumentIndexTarget>> {
        let json: Option<Option<String>> = sqlx::query_scalar(
            "SELECT vector_target FROM knowledge_documents WHERE id=? AND knowledge_base_id=?",
        )
        .bind(id)
        .bind(base)
        .fetch_optional(self.pool()?)
        .await
        .app_error("knowledge.document.read_failed", "无法读取向量位置")?;
        json.flatten()
            .map(|value| {
                serde_json::from_str(&value)
                    .map_err(|_| document_error("invalid_target", "向量位置无效"))
            })
            .transpose()
    }
    pub async fn save_target(
        &self,
        base: &str,
        id: &str,
        target: Option<&DocumentIndexTarget>,
    ) -> AppResult<()> {
        let json = target
            .map(serde_json::to_string)
            .transpose()
            .app_error("knowledge.document.write_failed", "无法编码向量位置")?;
        sqlx::query(
            "UPDATE knowledge_documents SET vector_target=? WHERE id=? AND knowledge_base_id=?",
        )
        .bind(json)
        .bind(id)
        .bind(base)
        .execute(self.pool()?)
        .await
        .app_error("knowledge.document.write_failed", "无法保存向量位置")?;
        Ok(())
    }
    pub async fn trace_page(
        &self,
        offset: i64,
        limit: u32,
    ) -> AppResult<KnowledgeDocumentTracePage> {
        // Count and page must see the same attempts even while uploads prune older traces.
        let mut tx = self.pool()?.begin().await.app_error(
            "knowledge.document.trace_read_failed",
            "无法打开 Trace 列表",
        )?;
        let total = sqlx::query_scalar("SELECT COUNT(*) FROM knowledge_document_traces")
            .fetch_one(&mut *tx)
            .await
            .app_error("knowledge.document.trace_read_failed", "无法统计 Trace")?;
        let rows = sqlx::query_scalar::<_, sqlx::types::Json<KnowledgeDocumentTraceSummary>>(
            "WITH page AS (
                SELECT rowid FROM knowledge_document_traces
                ORDER BY created_at DESC, rowid DESC LIMIT ? OFFSET ?
             )
             SELECT json_object(
                'id', t.id, 'knowledgeBaseId', b.id, 'knowledgeBaseName', b.name,
                'documentId', d.id, 'documentName', json_extract(d.metadata_json, '$.name'),
                'attempt', t.attempt, 'status', t.status, 'startedAt', t.created_at,
                'finishedAt', json_extract(t.trace_json, '$.finishedAt'),
                'durationMs', json_extract(t.trace_json, '$.durationMs')
             )
             FROM page
             JOIN knowledge_document_traces t ON t.rowid = page.rowid
             JOIN knowledge_documents d ON d.id = t.document_id
             JOIN knowledge_bases b ON b.id = d.knowledge_base_id
             ORDER BY t.created_at DESC, t.rowid DESC",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await
        .app_error(
            "knowledge.document.trace_read_failed",
            "无法读取 Trace 列表",
        )?;
        tx.commit().await.app_error(
            "knowledge.document.trace_read_failed",
            "无法结束 Trace 查询",
        )?;
        let items = rows
            .into_iter()
            .map(|sqlx::types::Json(mut item)| {
                item.duration_ms = trace_duration(
                    &item.started_at,
                    item.finished_at.as_deref(),
                    item.duration_ms,
                );
                item
            })
            .collect();
        Ok(KnowledgeDocumentTracePage { total, items })
    }

    pub async fn traces(&self, base: &str, id: &str) -> AppResult<Vec<KnowledgeDocumentTrace>> {
        self.get(base, id).await?;
        let rows: Vec<String> = sqlx::query_scalar("SELECT trace_json FROM knowledge_document_traces WHERE document_id=? ORDER BY attempt DESC LIMIT 5").bind(id).fetch_all(self.pool()?).await.app_error("knowledge.document.trace_read_failed", "无法读取文档 Trace")?;
        rows.into_iter().map(|json| {
            let mut trace: KnowledgeDocumentTrace=serde_json::from_str(&json).map_err(|_| document_error("invalid_trace", "文档 Trace 数据无效"))?;
            trace.duration_ms = trace_duration(&trace.started_at, trace.finished_at.as_deref(), trace.duration_ms);
            for span in &mut trace.spans {
                if span.status==crate::modules::knowledge::documents::KnowledgeTraceStatus::Running {
                    span.end_ms=trace.duration_ms;
                    if trace.finished_at.is_some() {span.status=crate::modules::knowledge::documents::KnowledgeTraceStatus::Cancelled;}
                }
            }
            Ok(trace)
        }).collect()
    }

    pub async fn begin_trace(&self, trace: &mut KnowledgeDocumentTrace) -> AppResult<()> {
        let mut tx = self.pool()?.begin().await.app_error(
            "knowledge.document.trace_write_failed",
            "无法创建文档 Trace",
        )?;
        let attempt: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(attempt),0)+1 FROM knowledge_document_traces WHERE document_id=?",
        )
        .bind(&trace.document_id)
        .fetch_one(&mut *tx)
        .await
        .app_error("knowledge.document.trace_write_failed", "无法读取处理次数")?;
        trace.attempt = u32::try_from(attempt)
            .map_err(|_| document_error("trace_limit", "文档处理次数已达上限"))?;
        sqlx::query("DELETE FROM knowledge_document_traces WHERE document_id=? AND id IN (SELECT id FROM knowledge_document_traces WHERE document_id=? ORDER BY attempt DESC LIMIT -1 OFFSET 4)").bind(&trace.document_id).bind(&trace.document_id).execute(&mut *tx).await.app_error("knowledge.document.trace_write_failed", "无法回收历史 Trace")?;
        sqlx::query("DELETE FROM knowledge_document_traces WHERE id IN (SELECT id FROM knowledge_document_traces WHERE status IN ('completed','failed','cancelled') ORDER BY created_at ASC LIMIT MAX(0,(SELECT COUNT(*) FROM knowledge_document_traces)-1023))").execute(&mut *tx).await.app_error("knowledge.document.trace_write_failed", "无法回收过期 Trace")?;
        let json = serde_json::to_string(trace)
            .app_error("knowledge.document.trace_write_failed", "无法编码 Trace")?;
        sqlx::query("INSERT INTO knowledge_document_traces(id,document_id,attempt,status,trace_json,created_at,updated_at) VALUES (?,?,?,'waiting',?,?,?)").bind(&trace.id).bind(&trace.document_id).bind(attempt).bind(json).bind(&trace.started_at).bind(&trace.started_at).execute(&mut *tx).await.app_error("knowledge.document.trace_write_failed", "无法保存 Trace")?;
        tx.commit()
            .await
            .app_error("knowledge.document.trace_write_failed", "无法提交 Trace")?;
        Ok(())
    }
    pub async fn save_trace(&self, trace: &KnowledgeDocumentTrace) -> AppResult<()> {
        let json = serde_json::to_string(trace)
            .app_error("knowledge.document.trace_write_failed", "无法编码 Trace")?;
        let status = match trace.status {
            KnowledgeDocumentStatus::Uploaded => {
                return Err(document_error("invalid_state", "尚未处理的文档没有 Trace"));
            }
            KnowledgeDocumentStatus::Waiting => "waiting",
            KnowledgeDocumentStatus::Processing => "processing",
            KnowledgeDocumentStatus::Completed => "completed",
            KnowledgeDocumentStatus::Failed => "failed",
            KnowledgeDocumentStatus::Cancelled => "cancelled",
        };
        sqlx::query("UPDATE knowledge_document_traces SET trace_json=?,status=?,updated_at=? WHERE id=? AND document_id=?").bind(json).bind(status).bind(Utc::now().to_rfc3339()).bind(&trace.id).bind(&trace.document_id).execute(self.pool()?).await.app_error("knowledge.document.trace_write_failed", "无法更新 Trace")?;
        Ok(())
    }
    pub async fn move_document(&self, doc: &KnowledgeDocument) -> AppResult<()> {
        let json = serde_json::to_string(doc)
            .app_error("knowledge.document.write_failed", "无法编码文档信息")?;
        let changed = sqlx::query("UPDATE knowledge_documents SET knowledge_base_id=?,relative_path=?,metadata_json=?,updated_at=? WHERE id=? AND ((SELECT COUNT(*) FROM knowledge_documents WHERE knowledge_base_id=?) < 4096 OR knowledge_base_id=?)").bind(&doc.knowledge_base_id).bind(&doc.relative_path).bind(json).bind(&doc.updated_at).bind(&doc.id).bind(&doc.knowledge_base_id).bind(&doc.knowledge_base_id).execute(self.pool()?).await.app_error("knowledge.document.move_failed", "无法移动文档，请检查目标是否存在同名文件")?;
        if changed.rows_affected() == 0 {
            return Err(document_error("capacity", "目标知识库文档数量已达上限"));
        }
        Ok(())
    }
    pub async fn move_documents(
        &self,
        base: &str,
        documents: &[KnowledgeDocument],
    ) -> AppResult<()> {
        let mut tx = self
            .pool()?
            .begin()
            .await
            .app_error("knowledge.document.move_failed", "无法开始移动文档")?;
        // Temporary unique paths allow selected files to exchange their old paths atomically.
        for doc in documents {
            let changed = sqlx::query(
                "UPDATE knowledge_documents SET relative_path=? WHERE id=? AND knowledge_base_id=?",
            )
            .bind(format!("__move_{}", uuid::Uuid::new_v4()))
            .bind(&doc.id)
            .bind(base)
            .execute(&mut *tx)
            .await
            .app_error("knowledge.document.move_failed", "无法移动所选文档")?;
            if changed.rows_affected() != 1 {
                return Err(document_error("not_found", "所选文档已不存在"));
            }
        }
        for doc in documents {
            let json = serde_json::to_string(doc)
                .app_error("knowledge.document.move_failed", "无法编码文档信息")?;
            sqlx::query("UPDATE knowledge_documents SET relative_path=?,metadata_json=?,updated_at=? WHERE id=? AND knowledge_base_id=?").bind(&doc.relative_path).bind(json).bind(&doc.updated_at).bind(&doc.id).bind(base).execute(&mut *tx).await.app_error("knowledge.document.move_failed","目录中存在同名文档，未移动任何文件")?;
        }
        tx.commit()
            .await
            .app_error("knowledge.document.move_failed", "无法提交文档移动")?;
        Ok(())
    }
    pub async fn recover(&self) -> AppResult<()> {
        // Restart never silently invokes external models again: unfinished work becomes cancelled.
        sqlx::query("UPDATE knowledge_document_traces SET status='cancelled',trace_json=json_set(trace_json,'$.status','cancelled','$.errorCode','knowledge.document.interrupted','$.errorMessage','应用关闭中断了处理','$.finishedAt',?) WHERE status IN ('waiting','processing')").bind(Utc::now().to_rfc3339()).execute(self.pool()?).await.app_error("knowledge.document.recovery_failed", "无法恢复文档 Trace")?;
        sqlx::query("UPDATE knowledge_documents SET metadata_json=json_set(metadata_json,'$.status','cancelled','$.stage','cancelled','$.errorCode','knowledge.document.interrupted','$.errorMessage','应用关闭中断了处理，可手动重新处理') WHERE json_extract(metadata_json,'$.status') IN ('waiting','processing')").execute(self.pool()?).await.app_error("knowledge.document.recovery_failed", "无法恢复文档队列")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        infrastructure::{knowledge_repository::KnowledgeRepository, protection::DataProtector},
        modules::{
            knowledge::domain::{SaveKnowledgeBaseRequest, validate_input},
            parser_engines::domain::ParserEngineKind,
        },
    };
    use std::sync::Arc;
    struct TestProtector;
    impl DataProtector for TestProtector {
        fn protect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            Ok(value.to_vec())
        }
        fn unprotect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            Ok(value.to_vec())
        }
        fn is_available(&self) -> bool {
            true
        }
    }
    #[tokio::test]
    async fn changing_a_revision_rejects_late_writers_without_mixing_content_and_target() {
        let directory = tempfile::tempdir().unwrap();
        let db = Persistence::for_test(
            &directory.path().join("revisions.sqlite"),
            Arc::new(TestProtector),
        )
        .await;
        let repository = KnowledgeDocumentRepository::new(&db);
        let base = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        KnowledgeRepository::from_persistence(&db)
            .create(
                validate_input(SaveKnowledgeBaseRequest {
                    knowledge_base_id: base.clone(),
                    name: "版本校验".into(),
                    description: String::new(),
                    cover: None,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let mut original = repository
            .upload(ValidatedDocumentUpload {
                process_after_upload: true,
                knowledge_base_id: base.clone(),
                document_id: id.clone(),
                relative_path: "货架.md".into(),
                tags: vec![],
                engine: ParserEngineKind::MarkItDown,
                bytes: b"A".to_vec(),
            })
            .await
            .unwrap();
        original.status = KnowledgeDocumentStatus::Completed;
        original.chunk_count = 1;
        original.stage = "completed".into();
        repository.save(&original).await.unwrap();
        repository.save_parsed(&base, &id, "A").await.unwrap();
        let publish = |content: &'static str| {
            let mut next = original.clone();
            next.updated_at = format!("revision-{content}");
            let repository = repository.clone();
            let previous = original.updated_at.clone();
            async move {
                let target = DocumentIndexTarget {
                    connection: None,
                    index: None,
                    url: String::new(),
                    collection: content.into(),
                };
                repository
                    .publish_revision(
                        &previous,
                        &next,
                        content.as_bytes().to_vec(),
                        content.into(),
                        &target,
                    )
                    .await
            }
        };
        let (left, right) = tokio::join!(publish("B"), publish("C"));
        let (value, late) = if left.is_ok() {
            ("B", right)
        } else {
            ("C", left)
        };
        assert_eq!(
            late.unwrap_err().code,
            "knowledge.document.revision_conflict"
        );
        assert_eq!(
            repository.bytes(&base, &id).await.unwrap(),
            value.as_bytes()
        );
        assert_eq!(
            repository
                .versioned_text(&base, &id, &format!("revision-{value}"))
                .await
                .unwrap(),
            value
        );
        assert_eq!(
            repository
                .target(&base, &id)
                .await
                .unwrap()
                .unwrap()
                .collection,
            value
        );
        assert_eq!(
            repository
                .versioned_text(&base, &id, &original.updated_at)
                .await
                .unwrap_err()
                .code,
            "knowledge.document.evidence_stale"
        );
        db.close().await;
    }

    #[tokio::test]
    async fn migration_upload_isolation_recovery_and_cascade() {
        let directory = tempfile::tempdir().unwrap();
        let persistence = Persistence::for_test(
            &directory.path().join("documents.sqlite"),
            Arc::new(TestProtector),
        )
        .await;
        let bases = KnowledgeRepository::from_persistence(&persistence);
        let repository = KnowledgeDocumentRepository::new(&persistence);
        let base = uuid::Uuid::new_v4().to_string();
        let other = uuid::Uuid::new_v4().to_string();
        for id in [&base, &other] {
            bases
                .create(
                    validate_input(SaveKnowledgeBaseRequest {
                        knowledge_base_id: id.clone(),
                        name: "测试知识库".into(),
                        description: String::new(),
                        cover: None,
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
        }
        let id = uuid::Uuid::new_v4().to_string();
        let upload = || ValidatedDocumentUpload {
            process_after_upload: true,
            knowledge_base_id: base.clone(),
            document_id: id.clone(),
            relative_path: "文件夹/规范.md".into(),
            tags: vec!["规范".into()],
            engine: ParserEngineKind::MarkItDown,
            bytes: "内容".as_bytes().to_vec(),
        };
        repository.upload(upload()).await.unwrap();
        repository.upload(upload()).await.unwrap();
        assert_eq!(repository.list(&base).await.unwrap().len(), 1);
        assert_eq!(
            repository.get(&other, &id).await.unwrap_err().code,
            "knowledge.document.not_found"
        );
        assert!(repository.bytes(&other, &id).await.is_err());
        assert_eq!(
            repository.bytes(&base, &id).await.unwrap(),
            "内容".as_bytes()
        );
        let mut duplicate_path = upload();
        duplicate_path.document_id = uuid::Uuid::new_v4().to_string();
        assert!(repository.upload(duplicate_path).await.is_err());
        repository
            .save_parsed(&base, &id, "解析结果")
            .await
            .unwrap();
        assert_eq!(
            repository.parsed(&base, &id).await.unwrap().as_deref(),
            Some("解析结果")
        );
        repository.recover().await.unwrap();
        assert_eq!(
            repository.get(&base, &id).await.unwrap().status,
            KnowledgeDocumentStatus::Cancelled
        );
        bases.delete(&base).await.unwrap();
        assert!(repository.list(&base).await.unwrap().is_empty());
        persistence.close().await;
    }
}
