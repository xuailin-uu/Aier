use super::*;
use crate::modules::{
    ai::domain::AiModelPurpose,
    knowledge::{chunks, document_parser, settings::KnowledgeSettings},
    vector_databases::domain::VectorDatabaseEngine,
};
use document_index::{DocumentIndexTarget, IndexRevision, Publication};

pub(super) type Change = (
    (ValidatedDocumentUpload, tokio::sync::OwnedSemaphorePermit),
    tokio::sync::oneshot::Sender<AppResult<KnowledgeDocument>>,
);

fn cancelled() -> crate::error::AppErrorDto {
    document_error("cancelled", "文档更新已取消")
}

fn index_missing() -> crate::error::AppErrorDto {
    document_error("index_missing", "缺少原始文档索引或分块位置，请先重建索引")
}

impl KnowledgeDocumentService {
    pub(super) async fn clear_pending(
        &self,
        base: &str,
        id: &str,
    ) -> AppResult<Option<DocumentIndexTarget>> {
        let Some(mut current) = self.repository.target(base, id).await? else {
            return Ok(None);
        };
        let Some(index) = current.index.as_mut() else {
            return Ok(Some(current));
        };
        let Some(obsolete) = index.publication.pending_cleanup.take() else {
            return Ok(Some(current));
        };
        let connection = current.connection.clone().ok_or_else(index_missing)?;
        let retired =
            document_index::target_from_connection(connection, id)?.with_generation(&obsolete)?;
        if current.collection == retired.collection || current.url != retired.url {
            return Err(document_error(
                "invalid_target",
                "文档清理位置与活动版本冲突",
            ));
        }
        tokio::time::timeout(
            Duration::from_secs(2),
            document_index::delete(&self.client, &self.storage, &retired),
        )
        .await
        .map_err(|_| document_error("cleanup_timeout", "清理旧版向量超时，请重试"))??;
        self.repository
            .save_target(base, id, Some(&current))
            .await?;
        Ok(Some(current))
    }

    pub(super) async fn revise(
        &self,
        doc: &KnowledgeDocument,
        request: ValidatedDocumentUpload,
        cancellation: &CancellationToken,
        trace: &mut DocumentTrace,
    ) -> AppResult<KnowledgeDocument> {
        let base = &doc.knowledge_base_id;
        let id = &doc.id;
        let mut previous = self
            .clear_pending(base, id)
            .await?
            .ok_or_else(index_missing)?;
        let settings = self.bases.get_settings(base).await?;
        settings.validate()?;
        if settings.chunking.generate_questions {
            return Err(document_error(
                "chunking_adapter_unavailable",
                "该分块配置尚不支持文档更新",
            ));
        }
        let target = document_index::resolve_target(&self.storage, &settings, id).await?;
        let expected =
            previous.expected_resource(target.connection.clone().ok_or_else(index_missing)?, id)?;
        if previous.url != expected.url
            || previous.collection != expected.collection
            || previous.connection != expected.connection
        {
            return Err(document_error(
                "storage_changed",
                "向量存储已变化，请先重建索引",
            ));
        }
        let (Some(model), Some(dimensions)) = (
            settings.models.embedding_model_id.as_deref(),
            settings.models.embedding_dimensions,
        ) else {
            return Err(document_error(
                "embedding_required",
                "请先配置向量模型与维度",
            ));
        };
        let revision =
            document_index::model_revision(&self.models, model, AiModelPurpose::Embedding).await?;
        let preprocessing = document_index::preprocessing(&settings)?;
        let old = previous.index.as_ref().ok_or_else(index_missing)?;
        let compatible = old.model_revision == revision && old.dimensions == dimensions;
        let same_input = doc.engine == request.engine
            && old.publication.preprocessing == preprocessing
            && self.repository.bytes(base, id).await? == request.bytes;
        let mut next = doc.clone();
        next.tags = request.tags;
        next.engine = request.engine;
        next.size = request.bytes.len() as u32;
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        if compatible && same_input {
            let _guard = self.mutations.lock().await;
            if self.repository.get(base, id).await?.updated_at != doc.updated_at {
                return Err(revision_conflict());
            }
            if next.tags != doc.tags {
                next.updated_at = Utc::now().to_rfc3339();
                self.repository.save(&next).await?;
            }
            return Ok(next);
        }
        let text = if same_input {
            self.repository
                .versioned_text(base, id, &doc.updated_at)
                .await?
        } else {
            trace
                .step(
                    KnowledgeTraceStage::Parsing,
                    vec![detail("解析引擎", format!("{:?}", next.engine))],
                    document_parser::parse_document(
                        &self.parsers,
                        &self.mineru_batches,
                        &settings.parsing.miner_u,
                        &self.app_data,
                        &next,
                        &request.bytes,
                        cancellation,
                        self.blocking.clone(),
                    ),
                )
                .await?
        };
        let reuse = compatible && settings.storage.engine == Some(VectorDatabaseEngine::Qdrant);
        let source = if reuse {
            Some(
                self.repository
                    .versioned_text(base, id, &doc.updated_at)
                    .await?,
            )
        } else {
            None
        };
        let old_ranges = old.offsets.clone();
        let options = settings.chunking.clone();
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| cancelled())?;
        let (text, offsets, parents, matching) = trace
            .step(KnowledgeTraceStage::Chunking, vec![], async {
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    let chunks::ChunkPlan { offsets, parents } =
                        chunks::index_plan(&text, &options)?;
                    let mut old_by_text = HashMap::new();
                    if let Some(source) = source.as_deref() {
                        for (i, range) in old_ranges.into_iter().enumerate() {
                            old_by_text.insert(source.get(range).ok_or_else(index_missing)?, i);
                        }
                    }
                    let matches = offsets
                        .iter()
                        .map(|range| old_by_text.get(&text[range.clone()]).copied())
                        .collect::<Vec<_>>();
                    Ok::<_, crate::error::AppErrorDto>((text, offsets, parents, matches))
                })
                .await
                .map_err(|_| document_error("chunking_failed", "文档分块失败"))?
            })
            .await?;
        next.chunk_count = offsets.len() as u32;
        let generation = uuid::Uuid::new_v4().simple().to_string()[..24].to_owned();
        let mut target = target.with_generation(&generation)?;
        target.index = Some(IndexRevision {
            model_revision: revision,
            dimensions,
            offsets,
            parents,
            publication: Publication {
                generation: generation.clone(),
                preprocessing,
                pending_cleanup: Some(old.publication.generation.clone()),
            },
        });
        previous
            .index
            .as_mut()
            .ok_or_else(index_missing)?
            .publication
            .pending_cleanup = Some(generation);
        self.repository
            .save_target(base, id, Some(&previous))
            .await?;
        let result = async {
            if cancellation.is_cancelled() { return Err(cancelled()); }
            trace.step(KnowledgeTraceStage::Storage,vec![detail("复用分块",matching.iter().flatten().count()),
                detail("共计分块",matching.len())],document_index::create(&self.client,&self.storage,&target,dimensions)).await?;
            let batches = self.write_revision(&next,&settings,&previous,&target,&text,&matching,trace);
            tokio::select! { _ = cancellation.cancelled() => return Err(cancelled()), result = batches => result? };
            let _guard = self.mutations.lock().await;
            if cancellation.is_cancelled() { return Err(cancelled()); }
            if self.bases.get_settings(base).await? != settings ||
                document_index::model_revision(&self.models,model,AiModelPurpose::Embedding).await? !=
                    target.index.as_ref().ok_or_else(index_missing)?.model_revision {
                return Err(document_error("settings_changed","更新时知识库配置已改变，请重新确认"));
            }
            next.updated_at = Utc::now().to_rfc3339();
            self.repository.publish_revision(&doc.updated_at,&next,request.bytes,text,&target).await?;
            Ok(next)
        }.await;
        if let Err(error) = trace
            .step(
                KnowledgeTraceStage::Cleanup,
                vec![],
                self.clear_pending(base, id),
            )
            .await
        {
            tracing::warn!(code = error.code, "inactive revision cleanup pending");
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn write_revision(
        &self,
        doc: &KnowledgeDocument,
        settings: &KnowledgeSettings,
        previous: &DocumentIndexTarget,
        target: &DocumentIndexTarget,
        text: &str,
        matching: &[Option<usize>],
        trace: &mut DocumentTrace,
    ) -> AppResult<()> {
        let index = target.index.as_ref().ok_or_else(index_missing)?;
        let dimensions = index.dimensions as usize;
        let batch_size = (settings.models.embedding_batch_size as usize)
            .clamp(1, 16)
            .min((262144 / dimensions).max(1));
        for (batch, ranges) in index.offsets.chunks(batch_size).enumerate() {
            let start = batch * batch_size;
            let chunks: Vec<_> = ranges.iter().map(|r| text[r.clone()].to_owned()).collect();
            let mut reused = HashMap::new();
            let mut changed = vec![];
            for (i, chunk) in chunks.iter().enumerate() {
                if let Some(key) = matching[start + i] {
                    reused.insert(key, chunk.as_str());
                } else {
                    changed.push(chunk.clone());
                }
            }
            let existing = document_index::read_reusable(
                &self.client,
                &self.storage,
                previous,
                doc,
                &reused,
                dimensions,
            )
            .await?;
            let mut fresh = if changed.is_empty() {
                Vec::new()
            } else {
                trace
                    .step(
                        KnowledgeTraceStage::Embedding,
                        vec![
                            detail("批次", batch + 1),
                            detail("新增向量数", changed.len()),
                        ],
                        document_index::embed(
                            &self.client,
                            &self.models,
                            settings,
                            &changed,
                            &index.model_revision,
                        ),
                    )
                    .await?
            }
            .into_iter();
            let mut vectors = Vec::with_capacity(chunks.len());
            for i in 0..chunks.len() {
                vectors.push(
                    match matching[start + i] {
                        Some(key) => existing.get(&key).cloned(),
                        None => fresh.next(),
                    }
                    .ok_or_else(index_missing)?,
                );
            }
            trace
                .step(
                    KnowledgeTraceStage::Write,
                    vec![
                        detail("批次", batch + 1),
                        detail("写入向量数", vectors.len()),
                    ],
                    document_index::write(
                        &self.client,
                        &self.storage,
                        target,
                        doc,
                        start,
                        &chunks,
                        &vectors,
                    ),
                )
                .await?;
        }
        Ok(())
    }
}
