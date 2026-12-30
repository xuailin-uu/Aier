use super::*;
use crate::modules::knowledge::settings::KnowledgeSettings;
use document_index::DocumentIndexTarget;
use futures::future::try_join_all;
use tokio::sync::Notify;

// A library's indexing jobs and query vectors share the same in-flight count.
// Each request uses its settings snapshot, including while older jobs drain.
#[derive(Default)]
pub(super) struct EmbeddingSlots {
    active: parking_lot::Mutex<HashMap<String, u8>>,
    available: Notify,
}

struct EmbeddingPermit<'a> {
    slots: &'a EmbeddingSlots,
    base: &'a str,
}

impl EmbeddingSlots {
    async fn acquire<'a>(&'a self, base: &'a str, limit: u8) -> EmbeddingPermit<'a> {
        loop {
            let available = self.available.notified();
            {
                let mut active = self.active.lock();
                let count = active.entry(base.to_owned()).or_default();
                if *count < limit {
                    *count += 1;
                    return EmbeddingPermit { slots: self, base };
                }
            }
            available.await;
        }
    }
}

impl Drop for EmbeddingPermit<'_> {
    fn drop(&mut self) {
        let mut active = self.slots.active.lock();
        if let Some(count) = active.get_mut(self.base) {
            *count -= 1;
            if *count == 0 {
                active.remove(self.base);
            }
        }
        drop(active);
        self.slots.available.notify_waiters();
    }
}

struct Batch {
    start: usize,
    chunks: Vec<String>,
    existing: HashMap<usize, Vec<f32>>,
}

impl KnowledgeDocumentService {
    pub(in crate::modules::knowledge) async fn embed(
        &self,
        base: &str,
        settings: &KnowledgeSettings,
        texts: &[&str],
        revision: &str,
    ) -> AppResult<Vec<Vec<f32>>> {
        let _permit = self
            .embedding_slots
            .acquire(base, settings.models.embedding_limit()?)
            .await;
        document_index::embed(&self.client, &self.models, settings, texts, revision).await
    }

    pub(in crate::modules::knowledge) async fn write_batches(
        &self,
        doc: &KnowledgeDocument,
        settings: &KnowledgeSettings,
        target: &DocumentIndexTarget,
        text: &str,
        reuse: Option<(&DocumentIndexTarget, &[Option<usize>])>,
        trace: &mut DocumentTrace,
    ) -> AppResult<()> {
        let missing = || document_error("index_missing", "文档索引版本缺失");
        let index = target.index.as_ref().ok_or_else(missing)?;
        let dimensions = index.dimensions as usize;
        let batch_size = (settings.models.embedding_batch_size as usize)
            .clamp(1, 16)
            .min((262144 / dimensions).max(1));
        let concurrency = usize::from(settings.models.embedding_limit()?);
        let reusable_key = |i: usize| reuse.and_then(|(_, matching)| matching[i]);

        // One group bounds retained vectors. A failed or cancelled group drops its
        // pending requests before cleanup. Only the owner writes, in source order.
        let mut batches = index.offsets.chunks(batch_size).enumerate();
        loop {
            let mut group = Vec::with_capacity(concurrency);
            for (batch, ranges) in batches.by_ref().take(concurrency) {
                let start = batch * batch_size;
                let chunks: Vec<_> = ranges.iter().map(|r| text[r.clone()].to_owned()).collect();
                let mut existing = HashMap::new();
                if let Some((previous, _)) = reuse {
                    let inputs = chunks
                        .iter()
                        .enumerate()
                        .filter_map(|(i, chunk)| {
                            reusable_key(start + i).map(|key| (key, chunk.as_str()))
                        })
                        .collect();
                    existing = document_index::read_reusable(
                        &self.client,
                        &self.storage,
                        previous,
                        doc,
                        &inputs,
                        dimensions,
                    )
                    .await?;
                }
                group.push(Batch {
                    start,
                    chunks,
                    existing,
                });
            }
            if group.is_empty() {
                return Ok(());
            }
            let requests: Vec<_> = group
                .iter()
                .filter_map(|batch| {
                    let changed: Vec<_> = batch
                        .chunks
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| reusable_key(batch.start + i).is_none())
                        .map(|(_, chunk)| chunk.as_str())
                        .collect();
                    (!changed.is_empty()).then_some(changed)
                })
                .collect();
            let encoded = if requests.is_empty() {
                Vec::new()
            } else {
                trace
                    .step(
                        KnowledgeTraceStage::Embedding,
                        vec![
                            detail(
                                "模型",
                                settings
                                    .models
                                    .embedding_model_id
                                    .as_deref()
                                    .unwrap_or_default(),
                            ),
                            detail("向量维度", dimensions),
                            detail("并发上限", concurrency),
                            detail("本组请求数", requests.len()),
                            detail("新增向量数", requests.iter().map(Vec::len).sum::<usize>()),
                        ],
                        try_join_all(requests.iter().map(|changed| {
                            self.embed(
                                &doc.knowledge_base_id,
                                settings,
                                changed,
                                &index.model_revision,
                            )
                        })),
                    )
                    .await?
            };
            let mut fresh = encoded.into_iter().flatten();
            for batch in group {
                let vectors = (0..batch.chunks.len())
                    .map(|i| {
                        match reusable_key(batch.start + i) {
                            Some(key) => batch.existing.get(&key).cloned(),
                            None => fresh.next(),
                        }
                        .ok_or_else(missing)
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                trace
                    .step(
                        KnowledgeTraceStage::Write,
                        vec![
                            detail("批次", batch.start / batch_size + 1),
                            detail("写入向量数", vectors.len()),
                        ],
                        document_index::write(
                            &self.client,
                            &self.storage,
                            target,
                            doc,
                            batch.start,
                            &batch.chunks,
                            &vectors,
                        ),
                    )
                    .await?;
            }
        }
    }
}
