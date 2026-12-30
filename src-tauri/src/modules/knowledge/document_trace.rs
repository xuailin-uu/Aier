use super::documents::*;
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::knowledge_document_repository::KnowledgeDocumentRepository,
};
use chrono::Utc;
use std::{future::Future, time::Instant};

pub struct DocumentTrace {
    repository: KnowledgeDocumentRepository,
    clock: Instant,
    last_flush: Instant,
    value: KnowledgeDocumentTrace,
}
impl DocumentTrace {
    pub async fn new(
        repository: KnowledgeDocumentRepository,
        document_id: String,
    ) -> AppResult<Self> {
        let spans = [
            KnowledgeTraceStage::Queue,
            KnowledgeTraceStage::Prepare,
            KnowledgeTraceStage::Parsing,
            KnowledgeTraceStage::Chunking,
            KnowledgeTraceStage::Storage,
            KnowledgeTraceStage::Embedding,
            KnowledgeTraceStage::Write,
            KnowledgeTraceStage::Finalize,
            KnowledgeTraceStage::Cleanup,
        ]
        .into_iter()
        .map(|stage| KnowledgeTraceSpan {
            stage,
            status: KnowledgeTraceStatus::Pending,
            start_ms: 0,
            end_ms: 0,
            duration_ms: 0,
            runs: 0,
            details: vec![],
            error_code: None,
            error_message: None,
            request_id: None,
        })
        .collect();
        let mut value = KnowledgeDocumentTrace {
            schema_version: 1,
            id: uuid::Uuid::new_v4().to_string(),
            document_id,
            attempt: 0,
            status: KnowledgeDocumentStatus::Waiting,
            started_at: Utc::now().to_rfc3339(),
            finished_at: None,
            duration_ms: 0,
            spans,
            error_code: None,
            error_message: None,
            request_id: None,
        };
        value.spans[0].status = KnowledgeTraceStatus::Running;
        repository.begin_trace(&mut value).await?;
        let now = Instant::now();
        Ok(Self {
            repository,
            clock: now,
            last_flush: now,
            value,
        })
    }
    fn elapsed(&self) -> u32 {
        self.clock.elapsed().as_millis().min(u32::MAX as u128) as u32
    }
    pub async fn start(&mut self) -> AppResult<()> {
        let elapsed = self.elapsed();
        self.value.spans[0].status = KnowledgeTraceStatus::Completed;
        self.value.spans[0].end_ms = elapsed;
        self.value.spans[0].duration_ms = elapsed;
        self.value.spans[0].runs = 1;
        self.value.status = KnowledgeDocumentStatus::Processing;
        self.flush(true).await
    }
    pub async fn step<T>(
        &mut self,
        stage: KnowledgeTraceStage,
        details: Vec<KnowledgeTraceDetail>,
        work: impl Future<Output = AppResult<T>>,
    ) -> AppResult<T> {
        let index = self
            .value
            .spans
            .iter()
            .position(|span| span.stage == stage)
            .ok_or_else(|| document_error("trace_stage", "处理阶段无效"))?;
        let offset = self.elapsed();
        let first = self.value.spans[index].runs == 0;
        {
            let span = &mut self.value.spans[index];
            if first {
                span.start_ms = offset;
            }
            span.status = KnowledgeTraceStatus::Running;
            span.runs = span.runs.saturating_add(1);
            span.details = details
                .into_iter()
                .take(8)
                .map(|d| KnowledgeTraceDetail {
                    label: d.label.chars().take(32).collect(),
                    value: d.value.chars().take(128).collect(),
                })
                .collect();
        }
        tracing::info!(document_id = self.value.document_id, trace_id = self.value.id, stage = ?stage, "document stage started");
        self.flush(first).await?;
        let started = Instant::now();
        let result = work.await;
        let offset = self.elapsed();
        {
            let span = &mut self.value.spans[index];
            span.end_ms = offset;
            span.duration_ms = span
                .duration_ms
                .saturating_add(started.elapsed().as_millis().min(u32::MAX as u128) as u32);
            match &result {
                Ok(_) => span.status = KnowledgeTraceStatus::Completed,
                Err(error) => {
                    span.status = if error.code == "knowledge.document.cancelled" {
                        KnowledgeTraceStatus::Cancelled
                    } else {
                        KnowledgeTraceStatus::Failed
                    };
                    span.error_code = Some(error.code.clone());
                    span.error_message = Some(error.message.chars().take(512).collect());
                    span.request_id = Some(error.request_id.clone());
                }
            }
        }
        tracing::info!(document_id = self.value.document_id, trace_id = self.value.id, stage = ?stage, success = result.is_ok(), duration_ms = self.value.spans[index].duration_ms, request_id = ?self.value.spans[index].request_id, error_code = ?self.value.spans[index].error_code, "document stage finished");
        self.flush(result.is_err()).await?;
        result
    }
    pub async fn finish(
        &mut self,
        status: KnowledgeDocumentStatus,
        error: Option<&AppErrorDto>,
    ) -> AppResult<()> {
        let elapsed = self.elapsed();
        self.value.status = status;
        self.value.finished_at = Some(Utc::now().to_rfc3339());
        self.value.duration_ms = elapsed;
        if let Some(error) = error {
            self.value.error_code = Some(error.code.clone());
            self.value.error_message = Some(error.message.chars().take(1024).collect());
            self.value.request_id = Some(error.request_id.clone());
        }
        for span in &mut self.value.spans {
            if span.status == KnowledgeTraceStatus::Pending {
                span.status = KnowledgeTraceStatus::Skipped;
            } else if span.status == KnowledgeTraceStatus::Running {
                span.end_ms = elapsed;
                span.duration_ms = elapsed.saturating_sub(span.start_ms);
                span.status = if status == KnowledgeDocumentStatus::Cancelled {
                    KnowledgeTraceStatus::Cancelled
                } else if status == KnowledgeDocumentStatus::Failed {
                    KnowledgeTraceStatus::Failed
                } else {
                    KnowledgeTraceStatus::Completed
                };
            }
        }
        tracing::info!(document_id = self.value.document_id, trace_id = self.value.id, status = ?status, duration_ms = elapsed, error_code = ?self.value.error_code, request_id = ?self.value.request_id, "document processing finished");
        self.flush(true).await
    }
    async fn flush(&mut self, force: bool) -> AppResult<()> {
        if force || self.last_flush.elapsed().as_millis() >= 250 {
            self.value.duration_ms = self.elapsed();
            self.repository.save_trace(&self.value).await?;
            self.last_flush = Instant::now();
        }
        Ok(())
    }
}
pub fn detail(label: &str, value: impl ToString) -> KnowledgeTraceDetail {
    KnowledgeTraceDetail {
        label: label.into(),
        value: value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        infrastructure::{
            database::Persistence, knowledge_repository::KnowledgeRepository,
            protection::DataProtector,
        },
        modules::{
            knowledge::domain::{SaveKnowledgeBaseRequest, validate_input},
            parser_engines::domain::ParserEngineKind,
        },
    };
    use std::sync::Arc;
    struct Protector;
    impl DataProtector for Protector {
        fn is_available(&self) -> bool {
            true
        }
        fn protect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            Ok(value.to_vec())
        }
        fn unprotect(&self, value: &[u8]) -> AppResult<Vec<u8>> {
            Ok(value.to_vec())
        }
    }
    #[tokio::test]
    async fn trace_pages_include_each_attempt_across_bases_and_link_to_scoped_details() {
        use crate::{
            modules::knowledge::document_service::KnowledgeDocumentService, tasks::TaskRegistry,
        };
        use tokio::sync::Semaphore;

        let root = tempfile::tempdir().unwrap();
        let persistence =
            Persistence::for_test(&root.path().join("pages.sqlite"), Arc::new(Protector)).await;
        let service = KnowledgeDocumentService::new(
            &persistence,
            root.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        let page = |page, page_size| {
            service.list_traces(ListKnowledgeDocumentTracesRequest { page, page_size })
        };
        for (index, size) in [(0, 1), (1, 0), (1, 51)] {
            assert_eq!(
                page(index, size).await.unwrap_err().code,
                "knowledge.document.invalid_trace_page"
            );
        }
        assert_eq!(page(1, 50).await.unwrap().total, 0);
        for name in ["资料", "项目"] {
            let base = uuid::Uuid::new_v4().to_string();
            service
                .bases
                .create(
                    validate_input(SaveKnowledgeBaseRequest {
                        knowledge_base_id: base.clone(),
                        name: name.into(),
                        description: String::new(),
                        cover: None,
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
            let id = uuid::Uuid::new_v4().to_string();
            service
                .repository
                .upload(ValidatedDocumentUpload {
                    process_after_upload: true,
                    knowledge_base_id: base,
                    document_id: id.clone(),
                    relative_path: format!("{name}.md"),
                    tags: vec![],
                    engine: ParserEngineKind::MarkItDown,
                    bytes: b"text".to_vec(),
                })
                .await
                .unwrap();
            let mut trace = DocumentTrace::new(service.repository.clone(), id.clone())
                .await
                .unwrap();
            trace
                .finish(KnowledgeDocumentStatus::Failed, None)
                .await
                .unwrap();
            if name == "项目" {
                DocumentTrace::new(service.repository.clone(), id)
                    .await
                    .unwrap()
                    .start()
                    .await
                    .unwrap();
            }
        }

        let first = page(1, 2).await.unwrap();
        assert_eq!(first.total, 3);
        assert_eq!(first.items.len(), 2);
        let active = &first.items[0];
        assert_eq!(active.status, KnowledgeDocumentStatus::Processing);
        assert!(active.finished_at.is_none());
        assert_eq!(active.knowledge_base_name, "项目");
        assert_eq!(active.document_name, "项目.md");
        assert_eq!(active.attempt, 2);
        let old = &first.items[1];
        assert_eq!(old.attempt, 1);
        assert_eq!(old.status, KnowledgeDocumentStatus::Failed);
        let details = service
            .traces(KnowledgeDocumentRequest {
                knowledge_base_id: old.knowledge_base_id.clone(),
                document_id: old.document_id.clone(),
            })
            .await
            .unwrap();
        assert_eq!(details[0].id, active.id);
        assert_eq!(details[1].id, old.id);
        assert_eq!(details[1].finished_at, old.finished_at);
        assert_eq!(details[1].duration_ms, old.duration_ms);
        assert!(serde_json::to_value(old).unwrap().get("spans").is_none());

        let last = page(2, 2).await.unwrap();
        assert_eq!(last.total, 3);
        assert_eq!(last.items.len(), 1);
        assert_eq!(last.items[0].knowledge_base_name, "资料");
        assert_eq!(last.items[0].document_name, "资料.md");
        let beyond = page(u32::MAX, 50).await.unwrap();
        assert_eq!(beyond.total, 3);
        assert!(beyond.items.is_empty());
        service
            .bases
            .delete(&active.knowledge_base_id)
            .await
            .unwrap();
        assert_eq!(page(1, 1).await.unwrap().total, 1);
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn trace_persists_failure_stage_history_scope_recovery_and_cascade() {
        let root = tempfile::tempdir().unwrap();
        let persistence =
            Persistence::for_test(&root.path().join("trace.sqlite"), Arc::new(Protector)).await;
        let bases = KnowledgeRepository::from_persistence(&persistence);
        let base = uuid::Uuid::new_v4().to_string();
        bases
            .create(
                validate_input(SaveKnowledgeBaseRequest {
                    knowledge_base_id: base.clone(),
                    name: "Trace 测试".into(),
                    description: String::new(),
                    cover: None,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let repo = KnowledgeDocumentRepository::new(&persistence);
        let id = uuid::Uuid::new_v4().to_string();
        repo.upload(ValidatedDocumentUpload {
            process_after_upload: true,
            knowledge_base_id: base.clone(),
            document_id: id.clone(),
            relative_path: "trace.md".into(),
            tags: vec![],
            engine: ParserEngineKind::MarkItDown,
            bytes: b"trace".to_vec(),
        })
        .await
        .unwrap();
        let mut trace = DocumentTrace::new(repo.clone(), id.clone()).await.unwrap();
        trace.start().await.unwrap();
        trace
            .step(
                KnowledgeTraceStage::Parsing,
                vec![detail("engine", "local")],
                async { Ok(()) },
            )
            .await
            .unwrap();
        let error = document_error("write_failed", "模拟写入失败");
        let result: AppResult<()> = trace
            .step(KnowledgeTraceStage::Write, vec![], async {
                Err(error.clone())
            })
            .await;
        assert!(result.is_err());
        trace
            .finish(KnowledgeDocumentStatus::Failed, Some(&error))
            .await
            .unwrap();
        let stored = repo.traces(&base, &id).await.unwrap();
        let stored = &stored[0];
        assert_eq!(
            stored.error_code.as_deref(),
            Some("knowledge.document.write_failed")
        );
        assert_eq!(stored.request_id.as_ref(), Some(&error.request_id));
        assert_eq!(
            stored
                .spans
                .iter()
                .find(|s| s.stage == KnowledgeTraceStage::Parsing)
                .unwrap()
                .status,
            KnowledgeTraceStatus::Completed
        );
        assert_eq!(
            stored
                .spans
                .iter()
                .find(|s| s.stage == KnowledgeTraceStage::Write)
                .unwrap()
                .status,
            KnowledgeTraceStatus::Failed
        );
        assert_eq!(
            stored
                .spans
                .iter()
                .find(|s| s.stage == KnowledgeTraceStage::Embedding)
                .unwrap()
                .status,
            KnowledgeTraceStatus::Skipped
        );
        assert!(
            repo.traces(&uuid::Uuid::new_v4().to_string(), &id)
                .await
                .is_err()
        );
        for _ in 0..6 {
            let mut trace = DocumentTrace::new(repo.clone(), id.clone()).await.unwrap();
            trace
                .finish(KnowledgeDocumentStatus::Cancelled, None)
                .await
                .unwrap();
        }
        let history = repo.traces(&base, &id).await.unwrap();
        assert_eq!(history.len(), 5);
        assert_eq!(history[0].attempt, 7);
        assert_eq!(history[4].attempt, 3);
        let _trace = DocumentTrace::new(repo.clone(), id.clone()).await.unwrap();
        repo.recover().await.unwrap();
        assert_eq!(
            repo.traces(&base, &id).await.unwrap()[0].status,
            KnowledgeDocumentStatus::Cancelled
        );
        bases.delete(&base).await.unwrap();
        assert!(repo.traces(&base, &id).await.is_err());
        persistence.close().await;
    }
}
