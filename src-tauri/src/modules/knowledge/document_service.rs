use super::{
    document_index,
    document_trace::{DocumentTrace, detail},
    documents::*,
    domain::{KnowledgeBaseIdRequest, validate_id},
};
use crate::{
    contracts::EmptyResponse,
    error::AppResult,
    infrastructure::{
        ai_repository::AiRepository, database::Persistence,
        knowledge_document_repository::KnowledgeDocumentRepository,
        knowledge_repository::KnowledgeRepository,
        parser_engine_repository::ParserEngineRepository,
        vector_database_repository::VectorDatabaseRepository,
    },
    tasks::{TaskRegistry, TaskState},
};
use chrono::Utc;
use reqwest::Client;
#[cfg(test)]
use serde_json::json;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Mutex, OnceCell, RwLock, Semaphore, watch};
use tokio_util::sync::CancellationToken;

mod embedding;
mod revision;

struct ActiveDocument {
    cancellation: CancellationToken,
    done: watch::Receiver<bool>,
}
pub struct KnowledgeDocumentService {
    pub(super) repository: KnowledgeDocumentRepository,
    pub(super) bases: KnowledgeRepository,
    pub(super) models: AiRepository,
    pub(super) storage: VectorDatabaseRepository,
    parsers: ParserEngineRepository,
    mineru_batches: Arc<super::document_parser::MinerUBatchCoordinator>,
    tasks: TaskRegistry,
    pub(super) blocking: Arc<Semaphore>,
    processing: Arc<Semaphore>,
    embedding_slots: embedding::EmbeddingSlots,
    pub(super) retrieval_slots: Semaphore,
    pub(super) retrieval_shutdown: CancellationToken,
    pub(super) preview_slots: Semaphore,
    #[cfg(feature = "desktop")]
    dialog_app: parking_lot::Mutex<Option<tauri::AppHandle>>,
    #[cfg(feature = "desktop")]
    download_slots: Semaphore,
    active: Mutex<HashMap<String, ActiveDocument>>,
    queue: parking_lot::Mutex<KnowledgeDocumentQueueProgress>,
    mutations: Mutex<()>,
    base_lifecycle: RwLock<()>,
    initialized: OnceCell<()>,
    closing: AtomicBool,
    app_data: PathBuf,
    pub(super) client: Client,
}
impl KnowledgeDocumentService {
    pub fn new(
        persistence: &Persistence,
        root: &Path,
        tasks: TaskRegistry,
        blocking: Arc<Semaphore>,
    ) -> AppResult<Arc<Self>> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|_| document_error("client", "无法初始化文档处理客户端"))?;
        Ok(Arc::new(Self {
            repository: KnowledgeDocumentRepository::new(persistence),
            bases: KnowledgeRepository::from_persistence(persistence),
            models: AiRepository::from_persistence(persistence),
            storage: VectorDatabaseRepository::from_persistence(persistence),
            parsers: ParserEngineRepository::from_persistence(persistence),
            mineru_batches: Arc::new(super::document_parser::MinerUBatchCoordinator::new()),
            tasks,
            blocking,
            processing: Arc::new(Semaphore::new(2)),
            embedding_slots: embedding::EmbeddingSlots::default(),
            retrieval_slots: Semaphore::new(super::retrieval::DOCUMENT_PARALLELISM),
            retrieval_shutdown: CancellationToken::new(),
            preview_slots: Semaphore::new(1),
            #[cfg(feature = "desktop")]
            dialog_app: parking_lot::Mutex::new(None),
            #[cfg(feature = "desktop")]
            download_slots: Semaphore::new(1),
            active: Mutex::new(HashMap::new()),
            queue: parking_lot::Mutex::new(KnowledgeDocumentQueueProgress::default()),
            mutations: Mutex::new(()),
            base_lifecycle: RwLock::new(()),
            initialized: OnceCell::new(),
            closing: AtomicBool::new(false),
            app_data: root.to_owned(),
            client,
        }))
    }
    #[cfg(feature = "desktop")]
    pub fn set_app_handle(&self, app: tauri::AppHandle) {
        *self.dialog_app.lock() = Some(app);
    }
    #[cfg(feature = "desktop")]
    pub async fn download(&self, request: KnowledgeDocumentRequest) -> AppResult<bool> {
        use tauri_plugin_dialog::DialogExt;
        self.ready().await?;
        let _slot = self
            .download_slots
            .try_acquire()
            .map_err(|_| document_error("download_busy", "已有文件保存窗口打开"))?;
        let base = validate_id(request.knowledge_base_id)?;
        let id = validate_id(request.document_id)?;
        let doc = self.repository.get(&base, &id).await?;
        let app = self
            .dialog_app
            .lock()
            .clone()
            .ok_or_else(|| document_error("dialog_unavailable", "文件保存窗口尚未就绪"))?;
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| document_error("shutdown", "应用正在退出"))?;
        let path = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            app.dialog()
                .file()
                .set_file_name(doc.name)
                .blocking_save_file()
        })
        .await
        .map_err(|_| document_error("download_dialog", "无法打开保存窗口"))?;
        let Some(path) = path else { return Ok(false) };
        let path = path
            .into_path()
            .map_err(|_| document_error("invalid_path", "保存路径无效"))?;
        let bytes = self.repository.bytes(&base, &id).await?;
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| document_error("shutdown", "应用正在退出"))?;
        tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let _permit = permit;
            if !path.is_absolute()
                || std::fs::symlink_metadata(&path)
                    .is_ok_and(|m| m.file_type().is_symlink() || m.is_dir())
            {
                return Err(document_error("invalid_path", "保存目标必须为普通文件"));
            }
            let parent = path
                .parent()
                .ok_or_else(|| document_error("invalid_path", "保存目录无效"))?;
            let temporary =
                parent.join(format!(".knowledge-download-{}.tmp", uuid::Uuid::new_v4()));
            let backup = parent.join(format!(".knowledge-download-{}.bak", uuid::Uuid::new_v4()));
            let result = (|| {
                let mut file = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&temporary)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                if path.exists() {
                    std::fs::rename(&path, &backup)?;
                }
                if let Err(error) = std::fs::rename(&temporary, &path) {
                    if backup.exists() {
                        let _ = std::fs::rename(&backup, &path);
                    }
                    return Err(error);
                }
                if backup.exists() {
                    let _ = std::fs::remove_file(&backup);
                }
                Ok(())
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(&temporary);
            }
            result
                .map_err(|_| document_error("download_failed", "无法保存文档，请检查目标目录权限"))
        })
        .await
        .map_err(|_| document_error("download_failed", "保存文档任务失败"))??;
        Ok(true)
    }
    #[cfg(not(feature = "desktop"))]
    pub async fn download(&self, _request: KnowledgeDocumentRequest) -> AppResult<bool> {
        Err(document_error(
            "dialog_unavailable",
            "当前环境不支持文件保存窗口",
        ))
    }
    pub(super) async fn ready(&self) -> AppResult<()> {
        if self.closing.load(Ordering::Acquire) {
            return Err(document_error("shutdown", "应用正在退出"));
        }
        self.initialized
            .get_or_try_init(|| async { self.repository.recover().await })
            .await?;
        Ok(())
    }
    pub async fn queue_progress(&self) -> AppResult<KnowledgeDocumentQueueProgress> {
        self.ready().await?;
        Ok(self.queue.lock().clone())
    }
    pub async fn list(&self, request: KnowledgeBaseIdRequest) -> AppResult<Vec<KnowledgeDocument>> {
        self.ready().await?;
        let base = validate_id(request.knowledge_base_id)?;
        self.bases.get_settings(&base).await?;
        self.repository.list(&base).await
    }
    pub async fn upload(
        self: &Arc<Self>,
        request: UploadKnowledgeDocumentRequest,
    ) -> AppResult<KnowledgeDocument> {
        self.ready().await?;
        let _base_guard = self.base_lifecycle.read().await;
        let permit = self
            .blocking
            .clone()
            .try_acquire_owned()
            .map_err(|_| document_error("busy", "后台文件操作繁忙，请稍后重试"))?;
        let mut request = request;
        let expected_revision = request.expected_revision.take();
        let request = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            validate_upload(request)
        })
        .await
        .map_err(|_| document_error("invalid_upload", "无法校验上传文件"))??;
        let _guard = self.mutations.lock().await;
        self.bases.get_settings(&request.knowledge_base_id).await?;
        if expected_revision.is_some() && !request.process_after_upload {
            return Err(document_error(
                "invalid_state",
                "更新文档版本需要完成处理后才能发布",
            ));
        }
        if request.process_after_upload && self.active.lock().await.len() >= 64 {
            return Err(document_error(
                "queue_full",
                "处理队列已满（64 项），请稍后重试",
            ));
        }
        if let Some(expected) = expected_revision {
            let current = self
                .repository
                .get(&request.knowledge_base_id, &request.document_id)
                .await?;
            if current.status != KnowledgeDocumentStatus::Completed
                || current.updated_at != expected
                || current.relative_path != request.relative_path
            {
                return Err(revision_conflict());
            }
            let (reply, result) = tokio::sync::oneshot::channel();
            let permit = self
                .processing
                .clone()
                .try_acquire_owned()
                .map_err(|_| document_error("busy", "文档仍在处理中，请稍后更新"))?;
            self.begin(&current, Some(((request, permit), reply)))
                .await?;
            drop(_guard);
            drop(_base_guard);
            return result
                .await
                .map_err(|_| document_error("interrupted", "文档更新中断，请重新检查文档版本"))?;
        }
        let process = request.process_after_upload;
        let doc = self.repository.upload(request).await?;
        if process && doc.status == KnowledgeDocumentStatus::Waiting {
            self.enqueue(&doc).await?;
        }
        Ok(doc)
    }
    async fn enqueue(self: &Arc<Self>, doc: &KnowledgeDocument) -> AppResult<()> {
        self.begin(doc, None).await
    }
    async fn begin(
        self: &Arc<Self>,
        doc: &KnowledgeDocument,
        update: Option<revision::Change>,
    ) -> AppResult<()> {
        let mut active = self.active.lock().await;
        if self.closing.load(Ordering::Acquire) {
            return Err(document_error("shutdown", "应用正在退出"));
        }
        if active.contains_key(&doc.id) {
            if update.is_some() {
                return Err(document_error("busy", "文档仍在处理中"));
            }
            return Ok(());
        }
        if active.len() >= 64 {
            return Err(document_error("queue_full", "处理队列已满（64 项）"));
        }
        let mut trace = DocumentTrace::new(self.repository.clone(), doc.id.clone()).await?;
        let registration = self.tasks.register(
            format!("knowledge:{}:{}", doc.knowledge_base_id, doc.id),
            "knowledge-document",
        );
        self.tasks.set_completion_target(
            &registration.id,
            crate::tasks::TaskCompletionTarget::KnowledgeDocument {
                knowledge_base_id: doc.knowledge_base_id.clone(),
                document_id: doc.id.clone(),
            },
        );
        let cancellation = registration.cancellation.clone();
        let (done_tx, done_rx) = watch::channel(false);
        active.insert(
            doc.id.clone(),
            ActiveDocument {
                cancellation: cancellation.clone(),
                done: done_rx,
            },
        );
        self.queue.lock().enqueue();
        let service = self.clone();
        let doc = doc.clone();
        tauri::async_runtime::spawn(async move {
            let (change, reply) = update.unzip();
            let mut started = false;
            let result = async {
                let (change, permit) = if let Some((request, permit)) = change {
                    (Some(request), permit)
                } else {
                    let permit = tokio::select! {
                        _ = cancellation.cancelled() => return Err(document_error("cancelled", "文档处理已取消")),
                        permit = service.processing.clone().acquire_owned() => permit.map_err(|_| document_error("shutdown", "应用正在退出"))?
                    };
                    (None, permit)
                };
                service.tasks.set_state(&registration.id, TaskState::Running);
                service.queue.lock().start();
                started = true;
                trace.start().await?;
                let pipeline = async {
                    if let Some(request) = change {
                        service.revise(&doc, request, &cancellation, &mut trace).await.map(Some)
                    } else {
                        service.process(&doc, &cancellation, &mut trace).await.map(|_| None)
                    }
                };
                tokio::pin!(pipeline);
                let result = tokio::select! { result = &mut pipeline => result, _ = tokio::time::sleep(Duration::from_secs(600)) => { cancellation.cancel(); pipeline.await } };
                drop(permit); result
            }.await;
            let (mut status, mut error) = match &result {
                Ok(_) => (KnowledgeDocumentStatus::Completed, None),
                Err(error)
                    if cancellation.is_cancelled()
                        || error.code == "knowledge.document.cancelled" =>
                {
                    (KnowledgeDocumentStatus::Cancelled, Some(error.clone()))
                }
                Err(error) => (KnowledgeDocumentStatus::Failed, Some(error.clone())),
            };
            if reply.is_none() {
                if status != KnowledgeDocumentStatus::Completed {
                    // Keep a target on cleanup failure; deletion/retry must remove those vectors first.
                    if let Err(error) = trace
                        .step(
                            KnowledgeTraceStage::Cleanup,
                            vec![],
                            service.clear_index(&doc.knowledge_base_id, &doc.id),
                        )
                        .await
                    {
                        tracing::warn!(code = error.code, "document index cleanup failed");
                    }
                }
                let persisted = trace
                    .step(
                        KnowledgeTraceStage::Finalize,
                        vec![],
                        service.transition(
                            &doc,
                            status,
                            if status == KnowledgeDocumentStatus::Completed {
                                "completed"
                            } else if status == KnowledgeDocumentStatus::Cancelled {
                                "cancelled"
                            } else {
                                "failed"
                            },
                            error.clone(),
                            None,
                        ),
                    )
                    .await;
                if let Err(save_error) = persisted {
                    if error.is_none() {
                        status = KnowledgeDocumentStatus::Failed;
                        error = Some(save_error);
                    } else {
                        tracing::warn!(
                            code = save_error.code,
                            "document final state persistence failed"
                        );
                    }
                }
            }
            if let Err(error) = trace.finish(status, error.as_ref()).await {
                tracing::warn!(code = error.code, "document trace finalization failed");
            }
            service.tasks.set_state(
                &registration.id,
                match status {
                    KnowledgeDocumentStatus::Completed => TaskState::Completed,
                    KnowledgeDocumentStatus::Cancelled => TaskState::Cancelled,
                    _ => TaskState::Failed,
                },
            );
            service.queue.lock().finish(started, status);
            service.tasks.remove(&registration.id);
            service.active.lock().await.remove(&doc.id);
            let _ = done_tx.send(true);
            if let Some(reply) = reply {
                let _ = reply.send(result.and_then(|doc| doc.ok_or_else(revision_conflict)));
            }
        });
        Ok(())
    }
    async fn transition(
        &self,
        doc: &KnowledgeDocument,
        status: KnowledgeDocumentStatus,
        stage: &str,
        error: Option<crate::error::AppErrorDto>,
        chunks: Option<u32>,
    ) -> AppResult<()> {
        let _guard = self.mutations.lock().await;
        let mut current = self.repository.get(&doc.knowledge_base_id, &doc.id).await?;
        current.status = status;
        current.stage = stage.into();
        current.updated_at = Utc::now().to_rfc3339();
        current.error_code = error.as_ref().map(|e| e.code.clone());
        current.error_message = error.map(|e| e.message);
        if let Some(chunks) = chunks {
            current.chunk_count = chunks;
        }
        self.repository.save(&current).await
    }
    async fn process(
        &self,
        doc: &KnowledgeDocument,
        cancellation: &CancellationToken,
        trace: &mut DocumentTrace,
    ) -> AppResult<()> {
        self.transition(
            doc,
            KnowledgeDocumentStatus::Processing,
            "parsing",
            None,
            Some(0),
        )
        .await?;
        let settings = trace
            .step(
                KnowledgeTraceStage::Prepare,
                vec![
                    detail("文件类型", &doc.file_type),
                    detail("文件字节", doc.size),
                ],
                async {
                    let settings = self.bases.get_settings(&doc.knowledge_base_id).await?;
                    settings.validate()?;
                    if settings.chunking.generate_questions {
                        return Err(document_error(
                            "chunking_adapter_unavailable",
                            "文档入库暂不支持 AI 问题生成，请关闭后重试",
                        ));
                    }
                    self.clear_index(&doc.knowledge_base_id, &doc.id).await?;
                    Ok(settings)
                },
            )
            .await?;
        let text = trace
            .step(
                KnowledgeTraceStage::Parsing,
                vec![detail("解析引擎", format!("{:?}", doc.engine))],
                async {
                    let bytes = self
                        .repository
                        .bytes(&doc.knowledge_base_id, &doc.id)
                        .await?;
                    let text = super::document_parser::parse_document(
                        &self.parsers,
                        &self.mineru_batches,
                        &settings.parsing.miner_u,
                        &self.app_data,
                        doc,
                        &bytes,
                        cancellation,
                        self.blocking.clone(),
                    )
                    .await?;
                    self.repository
                        .save_parsed(&doc.knowledge_base_id, &doc.id, &text)
                        .await?;
                    Ok(text)
                },
            )
            .await?;
        self.transition(
            doc,
            KnowledgeDocumentStatus::Processing,
            "chunking",
            None,
            None,
        )
        .await?;
        let options = settings.chunking.clone();
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| document_error("shutdown", "应用正在退出"))?;
        let (text, offsets, parents) = trace
            .step(KnowledgeTraceStage::Chunking, vec![], async {
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    let super::chunks::ChunkPlan { offsets, parents } =
                        super::chunks::index_plan(&text, &options)?;
                    Ok::<_, crate::error::AppErrorDto>((text, offsets, parents))
                })
                .await
                .map_err(|_| document_error("chunking_failed", "文档分块失败"))?
            })
            .await?;
        if cancellation.is_cancelled() {
            return Err(document_error("cancelled", "文档处理已取消"));
        }
        let chunk_count = offsets.len() as u32;
        let target = trace.step(KnowledgeTraceStage::Storage,
            vec![detail("存储类型", format!("{:?}",settings.storage.engine)), detail("向量维度",settings.models.embedding_dimensions.unwrap_or(0))], async {
                let mut target=document_index::resolve_target(&self.storage,&settings,&doc.id).await?;
                let dimensions=settings.models.embedding_dimensions.ok_or_else(||document_error("embedding_required","请配置向量维度"))?;
                let model_id = settings.models.embedding_model_id.as_deref().ok_or_else(|| document_error("embedding_required", "请先配置 Embedding 模型"))?;
                let model_revision = document_index::model_revision(&self.models, model_id, crate::modules::ai::domain::AiModelPurpose::Embedding).await?;
                target.index = Some(document_index::IndexRevision { model_revision, dimensions, offsets, parents, publication: document_index::Publication {
                    preprocessing: document_index::preprocessing(&settings)?,
                    ..Default::default()
                } });
                self.repository.save_target(&doc.knowledge_base_id,&doc.id,Some(&target)).await?;
                tokio::select!{_ = cancellation.cancelled()=>return Err(document_error("cancelled","文档处理已取消")), result=document_index::create(&self.client,&self.storage,&target,dimensions)=>result?};
                Ok(target)
            }).await?;
        self.transition(
            doc,
            KnowledgeDocumentStatus::Processing,
            "embedding",
            None,
            Some(chunk_count),
        )
        .await?;
        tokio::select! {
            _ = cancellation.cancelled() => Err(document_error("cancelled", "文档处理已取消")),
            result = self.write_batches(doc, &settings, &target, &text, None, trace) => result,
        }
    }
    async fn clear_index(&self, base: &str, id: &str) -> AppResult<()> {
        if let Some(target) = self.clear_pending(base, id).await? {
            tokio::time::timeout(
                Duration::from_secs(2),
                document_index::delete(&self.client, &self.storage, &target),
            )
            .await
            .map_err(|_| document_error("cleanup_timeout", "清理向量超时，请稍后重试"))??;
            self.repository.save_target(base, id, None).await?;
        }
        Ok(())
    }
    pub async fn move_many(
        &self,
        request: MoveKnowledgeDocumentsRequest,
    ) -> AppResult<EmptyResponse> {
        self.ready().await?;
        let _base_guard = self.base_lifecycle.read().await;
        let base = validate_id(request.knowledge_base_id)?;
        let ids = validate_document_ids(request.document_ids)?;
        validate_document_folder(&request.folder)?;
        let _guard = self.mutations.lock().await;
        let existing = self.repository.list(&base).await?;
        let selected: std::collections::HashSet<_> = ids.iter().collect();
        let mut paths: std::collections::HashSet<_> = existing
            .iter()
            .filter(|doc| !selected.contains(&doc.id))
            .map(|doc| doc.relative_path.clone())
            .collect();
        let active = self.active.lock().await;
        let mut documents = Vec::new();
        for id in &ids {
            if active.contains_key(id) {
                return Err(document_error(
                    "busy",
                    "所选文档包含处理中的文件，请取消处理后移动",
                ));
            }
            let mut doc = existing
                .iter()
                .find(|doc| &doc.id == id)
                .cloned()
                .ok_or_else(|| document_error("not_found", "所选文档不存在或不属于当前知识库"))?;
            doc.relative_path = if request.folder.is_empty() {
                doc.name.clone()
            } else {
                format!("{}/{}", request.folder, doc.name)
            };
            if doc.relative_path.len() > 1024 || !paths.insert(doc.relative_path.clone()) {
                return Err(document_error(
                    "path_exists",
                    "目标目录存在同名文档或路径过长，未移动任何文件",
                ));
            }
            doc.updated_at = Utc::now().to_rfc3339();
            documents.push(doc);
        }
        drop(active);
        self.repository.move_documents(&base, &documents).await?;
        Ok(EmptyResponse { ok: true })
    }
    #[cfg(feature = "desktop")]
    pub async fn download_many(&self, request: KnowledgeDocumentsRequest) -> AppResult<bool> {
        use tauri_plugin_dialog::DialogExt;
        self.ready().await?;
        let _slot = self
            .download_slots
            .try_acquire()
            .map_err(|_| document_error("download_busy", "已有文档正在下载"))?;
        let base = validate_id(request.knowledge_base_id)?;
        let ids = validate_document_ids(request.document_ids)?;
        for id in &ids {
            self.repository.get(&base, id).await?;
        }
        let app = self
            .dialog_app
            .lock()
            .clone()
            .ok_or_else(|| document_error("dialog_unavailable", "文件保存窗口尚未就绪"))?;
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| document_error("shutdown", "应用正在退出"))?;
        let path = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            app.dialog()
                .file()
                .set_file_name("知识库文档.zip")
                .add_filter("ZIP 压缩包", &["zip"])
                .blocking_save_file()
        })
        .await
        .map_err(|_| document_error("download_dialog", "无法打开保存窗口"))?;
        let Some(path) = path else { return Ok(false) };
        let path = path
            .into_path()
            .map_err(|_| document_error("invalid_path", "保存路径无效"))?;
        let key = uuid::Uuid::new_v4().to_string();
        let mut active = self.active.lock().await;
        if active.len() >= 64 || self.closing.load(Ordering::Acquire) {
            return Err(document_error("busy", "应用正在退出或任务已满"));
        }
        let registration = self
            .tasks
            .register(format!("knowledge-download:{key}"), "knowledge-download");
        let cancellation = registration.cancellation.clone();
        let (done_tx, done) = watch::channel(false);
        active.insert(
            key.clone(),
            ActiveDocument {
                cancellation: cancellation.clone(),
                done,
            },
        );
        drop(active);
        self.tasks.set_state(&registration.id, TaskState::Running);
        let result = super::document_download::archive(
            self.repository.clone(),
            base,
            ids,
            path,
            self.blocking.clone(),
            cancellation.clone(),
        )
        .await;
        self.tasks.set_state(
            &registration.id,
            if cancellation.is_cancelled() {
                TaskState::Cancelled
            } else if result.is_ok() {
                TaskState::Completed
            } else {
                TaskState::Failed
            },
        );
        self.tasks.remove(&registration.id);
        self.active.lock().await.remove(&key);
        let _ = done_tx.send(true);
        result.map(|_| true)
    }
    #[cfg(not(feature = "desktop"))]
    pub async fn download_many(&self, _request: KnowledgeDocumentsRequest) -> AppResult<bool> {
        Err(document_error(
            "dialog_unavailable",
            "当前环境不支持文件保存窗口",
        ))
    }
    pub async fn list_traces(
        &self,
        request: ListKnowledgeDocumentTracesRequest,
    ) -> AppResult<KnowledgeDocumentTracePage> {
        if request.page == 0 || !(1..=50).contains(&request.page_size) {
            return Err(document_error(
                "invalid_trace_page",
                "Trace 页码从 1 开始，每页可读取 1 至 50 条记录",
            ));
        }
        self.ready().await?;
        let offset = i64::from(request.page - 1) * i64::from(request.page_size);
        self.repository.trace_page(offset, request.page_size).await
    }
    pub async fn traces(
        &self,
        request: KnowledgeDocumentRequest,
    ) -> AppResult<Vec<KnowledgeDocumentTrace>> {
        self.ready().await?;
        self.repository
            .traces(
                &validate_id(request.knowledge_base_id)?,
                &validate_id(request.document_id)?,
            )
            .await
    }
    pub async fn move_document(
        self: &Arc<Self>,
        request: MoveKnowledgeDocumentRequest,
    ) -> AppResult<EmptyResponse> {
        self.ready().await?;
        let _base_guard = self.base_lifecycle.read().await;
        let base = validate_id(request.knowledge_base_id)?;
        let target = validate_id(request.target_knowledge_base_id)?;
        let id = validate_id(request.document_id)?;
        validate_document_folder(&request.folder)?;
        let folder = request.folder;
        let _guard = self.mutations.lock().await;
        let mut doc = self.repository.get(&base, &id).await?;
        if self.active.lock().await.contains_key(&id) {
            return Err(document_error("busy", "请等待处理结束或取消后移动"));
        }
        self.bases.get_settings(&target).await?;
        let path = if folder.is_empty() {
            doc.name.clone()
        } else {
            format!("{folder}/{}", doc.name)
        };
        let existing = self.repository.list(&target).await?;
        if existing
            .iter()
            .any(|d| d.id != id && d.relative_path == path)
        {
            return Err(document_error("path_exists", "目标目录已有同名文件"));
        }
        let reprocess = target != base && doc.status != KnowledgeDocumentStatus::Uploaded;
        if target != base && existing.len() >= 4096 {
            return Err(document_error("capacity", "目标知识库已满"));
        }
        if reprocess {
            if self.active.lock().await.len() >= 64 {
                return Err(document_error("capacity", "目标知识库或处理队列已满"));
            }
            self.clear_index(&base, &id).await?;
            doc.status = KnowledgeDocumentStatus::Waiting;
            doc.stage = "uploaded".into();
            doc.chunk_count = 0;
            doc.error_code = None;
            doc.error_message = None;
        }
        doc.knowledge_base_id = target;
        doc.relative_path = path;
        doc.updated_at = Utc::now().to_rfc3339();
        self.repository.move_document(&doc).await?;
        if reprocess {
            self.enqueue(&doc).await?;
        }
        Ok(EmptyResponse { ok: true })
    }
    pub async fn cancel(&self, request: KnowledgeDocumentRequest) -> AppResult<EmptyResponse> {
        let base = validate_id(request.knowledge_base_id)?;
        let id = validate_id(request.document_id)?;
        self.repository.get(&base, &id).await?;
        let done = {
            let active = self.active.lock().await;
            active.get(&id).map(|entry| {
                entry.cancellation.cancel();
                entry.done.clone()
            })
        };
        if let Some(mut done) = done {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !*done.borrow_and_update() {
                    if done.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await
            .map_err(|_| document_error("cancelling", "取消仍在清理资源，请稍后重试"))?;
        }
        Ok(EmptyResponse { ok: true })
    }
    pub async fn retry(
        self: &Arc<Self>,
        request: KnowledgeDocumentRequest,
    ) -> AppResult<EmptyResponse> {
        self.ready().await?;
        let _base_guard = self.base_lifecycle.read().await;
        let base = validate_id(request.knowledge_base_id)?;
        let id = validate_id(request.document_id)?;
        let _guard = self.mutations.lock().await;
        let mut doc = self.repository.get(&base, &id).await?;
        if self.active.lock().await.contains_key(&id) {
            return Err(document_error("busy", "文档仍在处理中"));
        }
        if !matches!(
            doc.status,
            KnowledgeDocumentStatus::Uploaded
                | KnowledgeDocumentStatus::Failed
                | KnowledgeDocumentStatus::Cancelled
                | KnowledgeDocumentStatus::Completed
        ) {
            return Err(document_error(
                "invalid_state",
                "等待或处理中的文档不能重新处理",
            ));
        }
        doc.status = KnowledgeDocumentStatus::Waiting;
        doc.stage = "uploaded".into();
        doc.error_code = None;
        doc.error_message = None;
        doc.updated_at = Utc::now().to_rfc3339();
        self.enqueue(&doc).await?;
        self.repository.save(&doc).await?;
        Ok(EmptyResponse { ok: true })
    }
    pub async fn delete(&self, request: KnowledgeDocumentRequest) -> AppResult<EmptyResponse> {
        self.ready().await?;
        let base = validate_id(request.knowledge_base_id)?;
        let id = validate_id(request.document_id)?;
        self.cancel(KnowledgeDocumentRequest {
            knowledge_base_id: base.clone(),
            document_id: id.clone(),
        })
        .await?;
        let _guard = self.mutations.lock().await;
        if self.active.lock().await.contains_key(&id) {
            return Err(document_error("busy", "文档仍在处理中，请稍后重试"));
        }
        self.clear_index(&base, &id).await?;
        self.repository.delete(&base, &id).await?;
        Ok(EmptyResponse { ok: true })
    }
    pub async fn set_tags(
        &self,
        request: KnowledgeDocumentTagsRequest,
    ) -> AppResult<EmptyResponse> {
        self.ready().await?;
        let base = validate_id(request.knowledge_base_id)?;
        let tags = validate_tags(request.tags)?;
        if request.document_ids.is_empty() || request.document_ids.len() > MAX_UPLOAD_FILES {
            return Err(document_error("invalid_selection", "请选择 1–256 份文档"));
        }
        let _guard = self.mutations.lock().await;
        let mut documents = Vec::new();
        for id in request.document_ids {
            documents.push(self.repository.get(&base, &validate_id(id)?).await?);
        }
        for mut doc in documents {
            doc.tags = tags.clone();
            doc.updated_at = Utc::now().to_rfc3339();
            self.repository.save(&doc).await?;
        }
        Ok(EmptyResponse { ok: true })
    }
    pub async fn preview(
        &self,
        request: KnowledgeDocumentRequest,
    ) -> AppResult<KnowledgeDocumentPreview> {
        self.ready().await?;
        let base = validate_id(request.knowledge_base_id)?;
        let id = validate_id(request.document_id)?;
        let _preview_permit = self
            .preview_slots
            .try_acquire()
            .map_err(|_| document_error("preview_busy", "已有文档正在预览，请稍后重试"))?;
        let doc = self.repository.get(&base, &id).await?;
        if matches!(doc.file_type.as_str(), "image" | "pdf") {
            if doc.file_type == "image" && doc.size > 8 * 1024 * 1024 {
                return Err(document_error("preview_limit", "图片预览上限为 8 MiB"));
            }
            let bytes = self.repository.bytes(&base, &id).await?;
            let extension = doc
                .name
                .rsplit('.')
                .next()
                .unwrap_or("png")
                .to_ascii_lowercase();
            let mime = if doc.file_type == "pdf" {
                "application/pdf"
            } else if matches!(extension.as_str(), "jpg" | "jpeg") {
                "image/jpeg"
            } else if extension == "webp" {
                "image/webp"
            } else {
                "image/png"
            };
            let permit = self
                .blocking
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| document_error("shutdown", "应用正在退出"))?;
            let content = tokio::task::spawn_blocking(move || {
                use base64::Engine;
                let _permit = permit;
                let mut url = format!("data:{mime};base64,");
                base64::engine::general_purpose::STANDARD.encode_string(bytes, &mut url);
                url
            })
            .await
            .map_err(|_| document_error("preview_failed", "无法生成文档预览"))?;
            return Ok(KnowledgeDocumentPreview {
                content,
                truncated: false,
                format: doc.file_type,
            });
        }
        let text = if let Some(text) = self.repository.parsed(&base, &id).await? {
            text
        } else if [
            "txt", "md", "csv", "json", "jsonl", "xml", "html", "htm", "code",
        ]
        .contains(&doc.file_type.as_str())
        {
            String::from_utf8_lossy(&self.repository.bytes(&base, &id).await?).into_owned()
        } else {
            return Ok(KnowledgeDocumentPreview {
                content: "该文件需完成解析后预览正文。".into(),
                truncated: false,
                format: "text".into(),
            });
        };
        let truncated = text.len() > 256 * 1024;
        let mut end = text.len().min(256 * 1024);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Ok(KnowledgeDocumentPreview {
            content: text[..end].into(),
            truncated,
            format: "text".into(),
        })
    }
    pub async fn delete_base(&self, request: KnowledgeBaseIdRequest) -> AppResult<EmptyResponse> {
        self.ready().await?;
        let id = validate_id(request.knowledge_base_id)?;
        let _base_guard = self.base_lifecycle.write().await;
        for doc in self.repository.list(&id).await? {
            self.delete(KnowledgeDocumentRequest {
                knowledge_base_id: id.clone(),
                document_id: doc.id,
            })
            .await?;
        }
        self.bases.delete(&id).await?;
        Ok(EmptyResponse { ok: true })
    }
    pub fn shutdown(&self) {
        self.closing.store(true, Ordering::Release);
        self.retrieval_shutdown.cancel();
    }
    pub async fn wait_for_shutdown(&self) {
        let receivers: Vec<_> = {
            let active = self.active.lock().await;
            active
                .values()
                .map(|entry| {
                    entry.cancellation.cancel();
                    entry.done.clone()
                })
                .collect()
        };
        for mut receiver in receivers {
            while !*receiver.borrow_and_update() {
                if receiver.changed().await.is_err() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
use super::settings::KnowledgeChunkSettings;

#[cfg(test)]
fn chunk_document(text: &str, settings: &KnowledgeChunkSettings) -> AppResult<Vec<String>> {
    Ok(super::chunks::split(text, settings, true)?
        .into_iter()
        .map(|r| text[r].to_owned())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunking_preserves_unicode_and_overlap() {
        let options = KnowledgeChunkSettings {
            chunk_size: 100,
            overlap: 20,
            ..Default::default()
        };
        let chunks = chunk_document(&"知".repeat(250), &options).unwrap();
        assert_eq!(
            chunks.iter().map(|s| s.chars().count()).collect::<Vec<_>>(),
            vec![100, 100, 90]
        );
    }
    #[test]
    fn empty_and_invalid_chunks_fail() {
        assert!(chunk_document(" ", &KnowledgeChunkSettings::default()).is_err());
        assert!(
            chunk_document(
                "text",
                &KnowledgeChunkSettings {
                    chunk_size: 0,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;
    use crate::{
        infrastructure::{ai_repository::AiModelInput, protection::DataProtector},
        modules::{
            ai::domain::{AiApiFormat, AiModelCategory, AiModelConfig},
            knowledge::{
                domain::{SaveKnowledgeBaseRequest, validate_input},
                settings::{
                    KnowledgeModelSettings, KnowledgeSettingsPatch, KnowledgeStorageSettings,
                },
            },
            parser_engines::domain::ParserEngineKind,
            vector_databases::domain::{
                VectorDatabaseConnection, VectorDatabaseEngine, VectorDatabaseTestResult,
                VectorDatabaseTestStatus,
            },
        },
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    struct Protector;
    impl DataProtector for Protector {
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

    async fn install_fixture_parser(service: &KnowledgeDocumentService) {
        use crate::modules::parser_engines::domain::MarkItDownConfig;
        #[cfg(unix)]
        let (name, script) = (
            "markitdown",
            "#!/bin/sh\nset -e\ntest \"$2\" = -o\ncase \"$1\" in *.doc) exit 1;; esac\ncat \"$1\" > \"$3\"\ntouch \"$0.called\"\n",
        );
        #[cfg(windows)]
        let (name, script) = (
            "markitdown.cmd",
            "@echo off\r\nif not \"%~2\"==\"-o\" exit /b 1\r\nif \"%~x1\"==\".doc\" exit /b 1\r\ntype \"%~1\" > \"%~3\"\r\ntype nul > \"%~f0.called\"\r\n",
        );
        let path = service.app_data.join(name);
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        service
            .parsers
            .save_markitdown(&MarkItDownConfig {
                executable_path: path.to_string_lossy().into_owned(),
                ..Default::default()
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn saved_documents_stay_in_upload_order_and_process_only_on_request() {
        let root = tempfile::tempdir().unwrap();
        let persistence =
            Persistence::for_test(&root.path().join("save-only.sqlite"), Arc::new(Protector)).await;
        let service = KnowledgeDocumentService::new(
            &persistence,
            root.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        let base = uuid::Uuid::new_v4().to_string();
        service
            .bases
            .create(
                validate_input(SaveKnowledgeBaseRequest {
                    knowledge_base_id: base.clone(),
                    name: "仅上传".into(),
                    description: String::new(),
                    cover: None,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let request = || KnowledgeDocumentRequest {
            knowledge_base_id: base.clone(),
            document_id: id.clone(),
        };
        let original = STANDARD.encode(b"%PDF-1.7\n%\xff\xfe\n%%EOF");
        let mut input = json!({
            "knowledgeBaseId": base,
            "documentId": id,
            "relativePath": "资料/原件.pdf",
            "tags": [],
            "engine": "markitdown",
            "contentBase64": original
        });
        assert!(
            serde_json::from_value::<UploadKnowledgeDocumentRequest>(input.clone())
                .unwrap()
                .process_after_upload
        );
        input["processAfterUpload"] = json!(false);
        let upload =
            || serde_json::from_value::<UploadKnowledgeDocumentRequest>(input.clone()).unwrap();
        for _ in 0..2 {
            let doc = service.upload(upload()).await.unwrap();
            assert_eq!(doc.status, KnowledgeDocumentStatus::Uploaded);
        }
        let preview = service.preview(request()).await.unwrap();
        assert_eq!(
            preview.content,
            format!("data:application/pdf;base64,{original}")
        );
        assert_eq!(preview.format, "pdf");
        assert!(!preview.truncated);
        let mut conflict = upload();
        conflict.expected_revision = Some("old".into());
        assert_eq!(
            service.upload(conflict).await.unwrap_err().code,
            "knowledge.document.invalid_state"
        );
        let mut other = upload();
        other.document_id = uuid::Uuid::new_v4().to_string();
        other.relative_path = "资料/附件.pdf".into();
        service.upload(other).await.unwrap();
        service.repository.recover().await.unwrap();
        let list = || {
            service.list(KnowledgeBaseIdRequest {
                knowledge_base_id: base.clone(),
            })
        };
        let docs = list().await.unwrap();
        assert_eq!(docs.len(), 2);
        assert_eq!(docs[0].id, id);
        assert_eq!(docs[0].status, KnowledgeDocumentStatus::Uploaded);
        assert_eq!(service.queue_progress().await.unwrap().total, 0);
        assert!(service.traces(request()).await.unwrap().is_empty());
        let permits = service.processing.acquire_many(2).await.unwrap();
        service.retry(request()).await.unwrap();
        assert_eq!(service.queue_progress().await.unwrap().waiting, 1);
        assert_eq!(service.traces(request()).await.unwrap().len(), 1);
        service.cancel(request()).await.unwrap();
        drop(permits);
        let docs = list().await.unwrap();
        assert_eq!(docs[0].id, id);
        assert_eq!(docs[0].status, KnowledgeDocumentStatus::Cancelled);
        assert_eq!(docs[1].status, KnowledgeDocumentStatus::Uploaded);
        assert_eq!(service.queue_progress().await.unwrap().cancelled, 1);
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn global_queue_counts_other_bases_and_excludes_historical_rows() {
        let root = tempfile::tempdir().unwrap();
        let persistence = Persistence::for_test(
            &root.path().join("global-queue.sqlite"),
            Arc::new(Protector),
        )
        .await;
        let service = KnowledgeDocumentService::new(
            &persistence,
            root.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        install_fixture_parser(&service).await;
        let first = uuid::Uuid::new_v4().to_string();
        let second = uuid::Uuid::new_v4().to_string();
        for base in [&first, &second] {
            service
                .bases
                .create(
                    validate_input(SaveKnowledgeBaseRequest {
                        knowledge_base_id: base.clone(),
                        name: base.clone(),
                        description: String::new(),
                        cover: None,
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
        }
        service
            .repository
            .upload(ValidatedDocumentUpload {
                process_after_upload: true,
                knowledge_base_id: first.clone(),
                document_id: uuid::Uuid::new_v4().to_string(),
                relative_path: "old.txt".into(),
                tags: vec![],
                engine: ParserEngineKind::MarkItDown,
                bytes: b"historical".to_vec(),
            })
            .await
            .unwrap();
        assert_eq!(service.queue_progress().await.unwrap().total, 0);
        let permits = service.processing.acquire_many(2).await.unwrap();
        for (base, name) in [(&first, "new.txt"), (&second, "legacy.doc")] {
            service
                .upload(UploadKnowledgeDocumentRequest {
                    process_after_upload: true,
                    expected_revision: None,
                    knowledge_base_id: base.clone(),
                    document_id: uuid::Uuid::new_v4().to_string(),
                    relative_path: name.into(),
                    tags: vec![],
                    engine: ParserEngineKind::MarkItDown,
                    content_base64: STANDARD.encode("new work"),
                })
                .await
                .unwrap();
        }
        let queued = service.queue_progress().await.unwrap();
        assert_eq!(queued.total, 2);
        assert_eq!(queued.waiting, 2);
        assert_eq!(queued.processing, 0);
        assert_eq!(service.repository.list(&second).await.unwrap().len(), 1);
        drop(permits);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if service.active.lock().await.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let ended = service.queue_progress().await.unwrap();
        assert_eq!(ended.total, 2);
        assert_eq!(ended.failed, 2);
        assert_eq!(ended.waiting + ended.processing, 0);
        let failed = service
            .repository
            .list(&second)
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(
            failed.error_code.as_deref(),
            Some("knowledge.document.parser_failed")
        );
        assert!(failed.error_message.as_deref().unwrap().contains(".docx"));
        assert!(
            service
                .repository
                .parsed(&second, &failed.id)
                .await
                .unwrap()
                .is_none()
        );
        let permits = service.processing.acquire_many(2).await.unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        service
            .upload(UploadKnowledgeDocumentRequest {
                process_after_upload: true,
                expected_revision: None,
                knowledge_base_id: first.clone(),
                document_id: id.clone(),
                relative_path: "cancel.txt".into(),
                tags: vec![],
                engine: ParserEngineKind::MarkItDown,
                content_base64: STANDARD.encode("cancel work"),
            })
            .await
            .unwrap();
        service
            .cancel(KnowledgeDocumentRequest {
                knowledge_base_id: first.clone(),
                document_id: id,
            })
            .await
            .unwrap();
        drop(permits);
        let ended = service.queue_progress().await.unwrap();
        assert_eq!(ended.total, 3);
        assert_eq!(ended.failed, 2);
        assert_eq!(ended.cancelled, 1);
        assert_eq!(ended.waiting + ended.processing, 0);
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn batch_move_is_atomic_and_archive_preserves_paths_and_rolls_back_failures() {
        use std::io::Read;
        let root = tempfile::tempdir().unwrap();
        let persistence =
            Persistence::for_test(&root.path().join("batch.sqlite"), Arc::new(Protector)).await;
        let service = KnowledgeDocumentService::new(
            &persistence,
            root.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        let base = uuid::Uuid::new_v4().to_string();
        service
            .bases
            .create(
                validate_input(SaveKnowledgeBaseRequest {
                    knowledge_base_id: base.clone(),
                    name: "批量测试".into(),
                    description: String::new(),
                    cover: None,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let mut ids = vec![];
        for path in ["first/a.md", "second/b.md", "other/a.md"] {
            let id = uuid::Uuid::new_v4().to_string();
            service
                .repository
                .upload(ValidatedDocumentUpload {
                    process_after_upload: true,
                    knowledge_base_id: base.clone(),
                    document_id: id.clone(),
                    relative_path: path.into(),
                    tags: vec![],
                    engine: ParserEngineKind::MarkItDown,
                    bytes: format!("内容:{path}").into_bytes(),
                })
                .await
                .unwrap();
            ids.push(id);
        }
        let conflict = service
            .move_many(MoveKnowledgeDocumentsRequest {
                knowledge_base_id: base.clone(),
                document_ids: ids.clone(),
                folder: "target".into(),
            })
            .await
            .unwrap_err();
        assert_eq!(conflict.code, "knowledge.document.path_exists");
        assert_eq!(
            service
                .repository
                .get(&base, &ids[0])
                .await
                .unwrap()
                .relative_path,
            "first/a.md"
        );
        assert_eq!(
            service
                .repository
                .get(&base, &ids[1])
                .await
                .unwrap()
                .relative_path,
            "second/b.md"
        );
        assert!(
            service
                .move_many(MoveKnowledgeDocumentsRequest {
                    knowledge_base_id: uuid::Uuid::new_v4().to_string(),
                    document_ids: ids[..2].to_vec(),
                    folder: "target".into()
                })
                .await
                .is_err()
        );
        service
            .move_many(MoveKnowledgeDocumentsRequest {
                knowledge_base_id: base.clone(),
                document_ids: ids[..2].to_vec(),
                folder: "target".into(),
            })
            .await
            .unwrap();
        assert_eq!(
            service
                .repository
                .get(&base, &ids[0])
                .await
                .unwrap()
                .relative_path,
            "target/a.md"
        );
        let first = service.repository.get(&base, &ids[0]).await.unwrap();
        let mut second = service.repository.get(&base, &ids[1]).await.unwrap();
        second.relative_path = first.relative_path.clone();
        assert!(
            service
                .repository
                .move_documents(&base, &[first, second])
                .await
                .is_err()
        );
        assert_eq!(
            service
                .repository
                .get(&base, &ids[1])
                .await
                .unwrap()
                .relative_path,
            "target/b.md"
        );
        let destination = root.path().join("documents.zip");
        super::super::document_download::archive(
            service.repository.clone(),
            base.clone(),
            ids[..2].to_vec(),
            destination.clone(),
            service.blocking.clone(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let file = std::fs::File::open(&destination).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert_eq!(archive.len(), 2);
        let mut text = String::new();
        archive
            .by_name("target/a.md")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "内容:first/a.md");
        drop(archive);
        let original = std::fs::read(&destination).unwrap();
        assert!(
            super::super::document_download::archive(
                service.repository.clone(),
                base.clone(),
                vec![ids[0].clone(), uuid::Uuid::new_v4().to_string()],
                destination.clone(),
                service.blocking.clone(),
                CancellationToken::new()
            )
            .await
            .is_err()
        );
        assert_eq!(std::fs::read(&destination).unwrap(), original);
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert!(
            super::super::document_download::archive(
                service.repository.clone(),
                base.clone(),
                ids[..2].to_vec(),
                root.path().join("cancelled.zip"),
                service.blocking.clone(),
                cancelled
            )
            .await
            .is_err()
        );
        assert!(!root.path().join("cancelled.zip").exists());
        assert!(!std::fs::read_dir(root.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".knowledge-download-")
        }));
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn cross_base_move_requeues_under_target_settings_and_preserves_source_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let persistence =
            Persistence::for_test(&directory.path().join("move.sqlite"), Arc::new(Protector)).await;
        let service = KnowledgeDocumentService::new(
            &persistence,
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        install_fixture_parser(&service).await;
        let source = uuid::Uuid::new_v4().to_string();
        let target = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        for base in [&source, &target] {
            service
                .bases
                .create(
                    validate_input(SaveKnowledgeBaseRequest {
                        knowledge_base_id: base.clone(),
                        name: base.clone(),
                        description: String::new(),
                        cover: None,
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
        }
        service
            .repository
            .upload(ValidatedDocumentUpload {
                process_after_upload: true,
                knowledge_base_id: source.clone(),
                document_id: id.clone(),
                relative_path: "old/test.txt".into(),
                tags: vec!["资料".into()],
                engine: ParserEngineKind::MarkItDown,
                bytes: b"move test".to_vec(),
            })
            .await
            .unwrap();
        service
            .move_document(MoveKnowledgeDocumentRequest {
                knowledge_base_id: source.clone(),
                document_id: id.clone(),
                target_knowledge_base_id: target.clone(),
                folder: "new".into(),
            })
            .await
            .unwrap();
        assert!(service.repository.get(&source, &id).await.is_err());
        assert_eq!(
            service.repository.bytes(&target, &id).await.unwrap(),
            b"move test"
        );
        let doc = service.repository.get(&target, &id).await.unwrap();
        assert_eq!(doc.relative_path, "new/test.txt");
        assert_eq!(doc.tags, vec!["资料"]);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !service.active.lock().await.contains_key(&id) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let trace = service.repository.traces(&target, &id).await.unwrap();
        assert_eq!(trace.len(), 1);
        // The target has no configured model/storage. It must fail explicitly rather than reuse source configuration or report success.
        assert_eq!(trace[0].status, KnowledgeDocumentStatus::Failed);
        assert!(trace[0].error_code.is_some());
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[tokio::test]
    async fn keyword_scope_is_frozen_and_neighbor_windows_match_utf16_source_after_a_restart() {
        use super::super::retrieval::{
            KnowledgeScope, KnowledgeSearchMode, KnowledgeSearchOptions, KnowledgeSelection,
        };
        let root = tempfile::tempdir().unwrap();
        let db =
            Persistence::for_test(&root.path().join("scope.sqlite"), Arc::new(Protector)).await;
        let service = KnowledgeDocumentService::new(
            &db,
            root.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        service.ready().await.unwrap();
        let scope = KnowledgeSelection {
            scope: KnowledgeScope::All {},
            options: KnowledgeSearchOptions {
                mode: Some(KnowledgeSearchMode::Keyword),
                neighbor_count: Some(1),
                top_k: Some(1),
                ..Default::default()
            },
        };
        let contents = ["🚆起点\n", "邻段甲\n", "核对 RV367\n", "邻段乙\n", "终点\n"];
        let full = contents.concat();
        let mut keys = vec![];
        let mut frozen = None;
        for label in ["选中的库", "稍后新增的库"] {
            let base = uuid::Uuid::new_v4().to_string();
            let doc_id = uuid::Uuid::new_v4().to_string();
            service
                .bases
                .create(
                    validate_input(SaveKnowledgeBaseRequest {
                        knowledge_base_id: base.clone(),
                        name: label.into(),
                        description: String::new(),
                        cover: None,
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
            let mut doc = service
                .repository
                .upload(ValidatedDocumentUpload {
                    process_after_upload: true,
                    knowledge_base_id: base.clone(),
                    document_id: doc_id.clone(),
                    relative_path: "同名.md".into(),
                    tags: vec![],
                    engine: ParserEngineKind::MarkItDown,
                    bytes: full.as_bytes().to_owned(),
                })
                .await
                .unwrap();
            let mut offset = 0;
            let offsets = contents
                .iter()
                .map(|chunk| {
                    let start = offset;
                    offset += chunk.len();
                    start..offset
                })
                .collect();
            let target = document_index::DocumentIndexTarget {
                url: String::new(),
                collection: String::new(),
                connection: None,
                index: Some(document_index::IndexRevision {
                    model_revision: "unused".into(),
                    parents: Vec::new(),
                    publication: Default::default(),
                    dimensions: 3,
                    offsets,
                }),
            };
            service
                .repository
                .save_parsed(&base, &doc_id, &full)
                .await
                .unwrap();
            service
                .repository
                .save_target(&base, &doc_id, Some(&target))
                .await
                .unwrap();
            doc.status = KnowledgeDocumentStatus::Completed;
            doc.chunk_count = contents.len() as u32;
            service.repository.save(&doc).await.unwrap();
            if frozen.is_none() {
                frozen = Some(service.prepare_search(scope.clone()).await.unwrap());
            }
            keys.push((base, doc_id));
        }
        service.shutdown();
        service.wait_for_shutdown().await;
        let service = KnowledgeDocumentService::new(
            &db,
            root.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        let cancel = CancellationToken::new();
        let saved = serde_json::to_vec(&frozen.unwrap()).unwrap();
        let original = serde_json::from_slice(&saved).unwrap();
        let result = service.search(&original, "RV367", &cancel).await.unwrap();
        assert_eq!(result.libraries.len(), 1);
        assert_eq!(result.hits.len(), 1);
        let hit = &result.hits[0];
        assert_eq!(hit.document_id, keys[0].1);
        assert_eq!(hit.chunk_index, 2);
        assert_eq!(hit.text, contents[1..4].concat());
        let source = service
            .read_evidence(&keys[0].0, &keys[0].1, &hit.version)
            .await
            .unwrap();
        let source = source.content.encode_utf16().collect::<Vec<u16>>();
        let selected =
            &source[hit.start_offset.unwrap() as usize..hit.end_offset.unwrap() as usize];
        assert_eq!(String::from_utf16(selected).unwrap(), hit.text);
        assert!(
            service
                .read_evidence(&keys[1].0, &keys[0].1, &hit.version)
                .await
                .is_err()
        );
        let all = service.prepare_search(scope.clone()).await.unwrap();
        let result = service.search(&all, "RV367", &cancel).await.unwrap();
        assert_eq!(result.fetched_count, 2);
        assert_eq!(result.hits.len(), 2);
        assert_eq!(result.deduplicated_count, 1);
        let only_second = service
            .prepare_search(KnowledgeSelection {
                scope: KnowledgeScope::Selected {
                    ids: vec![keys[1].0.clone()],
                },
                ..scope
            })
            .await
            .unwrap();
        let result = service
            .search(&only_second, "RV367", &cancel)
            .await
            .unwrap();
        assert_eq!(result.hits[0].document_id, keys[1].1);
        let mut changed = service
            .repository
            .get(&keys[0].0, &keys[0].1)
            .await
            .unwrap();
        changed.updated_at = Utc::now().to_rfc3339();
        service.repository.save(&changed).await.unwrap();
        assert_eq!(
            service
                .search(&original, "RV367", &cancel)
                .await
                .unwrap_err()
                .code,
            "knowledge.document.evidence_stale"
        );
        service.shutdown();
        service.wait_for_shutdown().await;
        db.close().await;
    }

    #[tokio::test]
    async fn confirmed_upload_embeds_previews_and_deletes_with_local_fake_services() {
        use super::super::retrieval::{
            KnowledgeScope, KnowledgeSearchMode, KnowledgeSearchOptions, KnowledgeSelection,
            PreparedKnowledgeSearch,
        };
        let directory = tempfile::tempdir().unwrap();
        let persistence = Persistence::for_test(
            &directory.path().join("pipeline.sqlite"),
            Arc::new(Protector),
        )
        .await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let fake = tokio::spawn(async move {
            let mut paths = Vec::new();
            for _ in 0..7 {
                let (mut socket, _) =
                    tokio::time::timeout(Duration::from_secs(8), listener.accept())
                        .await
                        .unwrap()
                        .unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let count = socket.read(&mut buffer).await.unwrap();
                    if count == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buffer[..count]);
                    assert!(bytes.len() < 65536);
                    if let Some(end) = bytes.windows(4).position(|value| value == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..end]);
                        let length = header
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8_lossy(&bytes);
                let path = request.lines().next().unwrap().to_owned();
                let body = if path.starts_with("POST /v1/embeddings") {
                    assert!(request.contains("embedding-test"));
                    assert!(!request.contains("dimensions"));
                    json!({"data":[{"index":0,"embedding":[0.25,0.5,0.75]}]})
                } else if path.contains("/points/query") {
                    let body: serde_json::Value =
                        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                    assert_eq!(body["query"], json!([0.25, 0.5, 0.75]));
                    assert_eq!(body["filter"]["must"][0]["key"], "knowledgeBaseId");
                    assert_eq!(body["filter"]["must"][1]["key"], "documentId");
                    assert_eq!(body["with_payload"], false);
                    json!({"result":{"points":[{"id":0,"score":0.92}]}})
                } else if path.starts_with("POST /v1/rerank") {
                    let body: serde_json::Value =
                        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                    assert_eq!(body["model"], "rerank-test");
                    assert_eq!(body["query"], "完整处理链");
                    assert_eq!(body["documents"], json!(["用于验证完整处理链的文档"]));
                    assert_eq!(body["top_n"], 1);
                    json!({"results":[{"index":0,"relevance_score":0.88}]})
                } else {
                    json!({"status":"ok","result":true})
                }
                .to_string();
                paths.push(path);
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await.unwrap();
            }
            paths
        });
        let service = KnowledgeDocumentService::new(
            &persistence,
            directory.path(),
            TaskRegistry::default(),
            Arc::new(Semaphore::new(4)),
        )
        .unwrap();
        install_fixture_parser(&service).await;
        let base = uuid::Uuid::new_v4().to_string();
        service
            .bases
            .create(
                validate_input(SaveKnowledgeBaseRequest {
                    knowledge_base_id: base.clone(),
                    name: "文档测试".into(),
                    description: String::new(),
                    cover: None,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let provider = service
            .models
            .create_provider(
                "本地模拟",
                None,
                &format!("http://{address}/v1"),
                AiApiFormat::ChatCompletions,
                "isolated-test-key",
            )
            .await
            .unwrap();
        let model = service
            .models
            .create_model(AiModelInput {
                provider_id: &provider.id,
                api_key_id: None,
                model_id: "embedding-test",
                display_name: "Embedding",
                icon: None,
                category: AiModelCategory::Embedding,
                is_default: false,
                config: &AiModelConfig {
                    embedding_dimensions: vec![3],
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let result = VectorDatabaseTestResult {
            engine: VectorDatabaseEngine::Qdrant,
            status: VectorDatabaseTestStatus::Healthy,
            latency_ms: 1,
            tested_at: Utc::now().to_rfc3339(),
            code: "test".into(),
            message: "test".into(),
            warnings: vec![],
            pgvector_version: None,
            receipt_id: uuid::Uuid::new_v4().to_string(),
        };
        let connection = service
            .storage
            .save_config(
                "隔离模拟",
                &VectorDatabaseConnection::Qdrant {
                    host: address.ip().to_string(),
                    port: Some(address.port()),
                    use_tls: false,
                    collection_prefix: "test_".into(),
                    shard_number: None,
                    replication_factor: None,
                },
                None,
                Some(&result),
            )
            .await
            .unwrap();
        service
            .bases
            .save_settings(
                &base,
                KnowledgeSettingsPatch::Models(KnowledgeModelSettings {
                    embedding_model_id: Some(model.id),
                    embedding_dimensions: Some(3),
                    embedding_batch_size: 2,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        service
            .bases
            .save_settings(
                &base,
                KnowledgeSettingsPatch::Storage(KnowledgeStorageSettings {
                    engine: Some(VectorDatabaseEngine::Qdrant),
                    dimensions: Some(3),
                    connection_updated_at: Some(connection.updated_at),
                }),
            )
            .await
            .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        service
            .upload(UploadKnowledgeDocumentRequest {
                process_after_upload: true,
                expected_revision: None,
                knowledge_base_id: base.clone(),
                document_id: id.clone(),
                relative_path: "文档/说明.txt".into(),
                tags: vec!["测试".into()],
                engine: ParserEngineKind::MarkItDown,
                content_base64: STANDARD.encode("用于验证完整处理链的文档"),
            })
            .await
            .unwrap();
        let doc = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let doc = service.repository.get(&base, &id).await.unwrap();
                if matches!(
                    doc.status,
                    KnowledgeDocumentStatus::Completed | KnowledgeDocumentStatus::Failed
                ) {
                    break doc;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            doc.status,
            KnowledgeDocumentStatus::Completed,
            "{:?}",
            doc.error_message
        );
        let parser = service.parsers.get_markitdown().await.unwrap().config;
        assert!(Path::new(&format!("{}.called", parser.executable_path)).exists());
        assert_eq!(doc.chunk_count, 1);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if !service.active.lock().await.contains_key(&id) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let traces = service
            .traces(KnowledgeDocumentRequest {
                knowledge_base_id: base.clone(),
                document_id: id.clone(),
            })
            .await
            .unwrap();
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0].status, KnowledgeDocumentStatus::Completed);
        assert_eq!(traces[0].attempt, 1);
        for stage in [
            KnowledgeTraceStage::Parsing,
            KnowledgeTraceStage::Chunking,
            KnowledgeTraceStage::Storage,
            KnowledgeTraceStage::Embedding,
            KnowledgeTraceStage::Write,
            KnowledgeTraceStage::Finalize,
        ] {
            assert_eq!(
                traces[0]
                    .spans
                    .iter()
                    .find(|s| s.stage == stage)
                    .unwrap()
                    .status,
                KnowledgeTraceStatus::Completed
            );
        }
        let selection = KnowledgeSelection {
            scope: KnowledgeScope::All {},
            options: KnowledgeSearchOptions {
                mode: Some(KnowledgeSearchMode::Keyword),
                candidate_count: Some(1),
                neighbor_count: Some(1),
                rerank: Some(false),
                ..Default::default()
            },
        };
        let keyword = service.prepare_search(selection.clone()).await.unwrap();
        assert_eq!(
            keyword.selection.scope,
            KnowledgeScope::Selected {
                ids: vec![base.clone()]
            }
        );
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert_eq!(
            service
                .search(&keyword, "完整处理链", &cancelled)
                .await
                .unwrap_err()
                .code,
            "knowledge.document.cancelled"
        );
        let cancel = CancellationToken::new();
        let none = service
            .search(&keyword, "no-such-identifier", &cancel)
            .await
            .unwrap();
        assert_eq!(none.evidence_count, Some(0));
        let matched = service
            .search(&keyword, "完整处理链", &cancel)
            .await
            .unwrap();
        assert_eq!(matched.evidence_count, Some(1));
        assert_eq!(matched.hits[0].text, "用于验证完整处理链的文档");
        let ranker = service
            .models
            .create_model(AiModelInput {
                provider_id: &provider.id,
                api_key_id: None,
                model_id: "rerank-test",
                display_name: "Reranker",
                icon: None,
                category: AiModelCategory::Reranker,
                is_default: false,
                config: &AiModelConfig::default(),
            })
            .await
            .unwrap();
        let selected = service
            .prepare_search(KnowledgeSelection {
                scope: KnowledgeScope::Selected {
                    ids: vec![base.clone()],
                },
                options: KnowledgeSearchOptions {
                    mode: Some(KnowledgeSearchMode::Vector),
                    candidate_count: Some(1),
                    rerank: Some(true),
                    rerank_model_id: Some(ranker.id),
                    rerank_threshold: Some(0.5),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let json = serde_json::to_string(&selected).unwrap();
        assert!(!json.contains("isolated-test-key"));
        assert!(!json.contains("用于验证完整处理链的文档"));
        let restored: PreparedKnowledgeSearch = serde_json::from_str(&json).unwrap();
        let receipt = service
            .search(&restored, "完整处理链", &cancel)
            .await
            .unwrap();
        assert_eq!(receipt.libraries[0].fetched_count, Some(1));
        assert_eq!(receipt.hits[0].score, 0.92);
        assert_eq!(receipt.hits[0].rerank_score, Some(0.88));
        assert_eq!(receipt.hits[0].rerank_rank, Some(1));
        assert_eq!(receipt.hits[0].citation, Some(1));
        let source = service
            .read_evidence(&base, &id, &doc.updated_at)
            .await
            .unwrap();
        assert_eq!(source.content, receipt.hits[0].text);
        assert!(!source.truncated);
        assert!(
            service
                .read_evidence(&base, &id, "wrong-version")
                .await
                .is_err()
        );
        assert!(
            service
                .read_evidence(&uuid::Uuid::new_v4().to_string(), &id, &doc.updated_at)
                .await
                .is_err()
        );
        assert!(
            service
                .prepare_search(KnowledgeSelection {
                    scope: KnowledgeScope::Selected { ids: vec![] },
                    ..selection
                })
                .await
                .is_err()
        );
        service
            .move_document(MoveKnowledgeDocumentRequest {
                knowledge_base_id: base.clone(),
                document_id: id.clone(),
                target_knowledge_base_id: base.clone(),
                folder: "新目录/分类".into(),
            })
            .await
            .unwrap();
        assert_eq!(
            service
                .repository
                .get(&base, &id)
                .await
                .unwrap()
                .relative_path,
            "新目录/分类/说明.txt"
        );
        assert!(
            service
                .move_document(MoveKnowledgeDocumentRequest {
                    knowledge_base_id: base.clone(),
                    document_id: id.clone(),
                    target_knowledge_base_id: base.clone(),
                    folder: "../越界".into()
                })
                .await
                .is_err()
        );

        let preview = service
            .preview(KnowledgeDocumentRequest {
                knowledge_base_id: base.clone(),
                document_id: id.clone(),
            })
            .await
            .unwrap();
        assert!(preview.content.contains("完整处理链"));
        service
            .delete(KnowledgeDocumentRequest {
                knowledge_base_id: base.clone(),
                document_id: id,
            })
            .await
            .unwrap();
        assert!(service.repository.list(&base).await.unwrap().is_empty());
        assert!(
            service
                .search(&keyword, "完整处理链", &cancel)
                .await
                .is_err()
        );
        let paths = fake.await.unwrap();
        assert!(paths[0].starts_with("PUT /collections/"));
        assert!(paths[1].starts_with("POST /v1/embeddings"));
        assert!(paths[2].contains("/points?wait=true"));
        assert!(paths[3].starts_with("POST /v1/embeddings"));
        assert!(paths[4].contains("/points/query"));
        assert!(paths[5].starts_with("POST /v1/rerank"));
        assert!(paths[6].starts_with("DELETE /collections/"));
        service.shutdown();
        service.wait_for_shutdown().await;
        assert!(service.active.lock().await.is_empty());
        persistence.close().await;
    }
}
