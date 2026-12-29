//! The host resolves a request scope once. A model can only supply the search text.
use super::{
    document_index,
    document_service::KnowledgeDocumentService,
    documents::{KnowledgeDocumentPreview, KnowledgeDocumentStatus, document_error},
    domain::validate_id,
};
use crate::{
    error::{AppErrorDto, AppResult},
    modules::ai::domain::AiModelPurpose,
};
use futures::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};
use tokio_util::sync::CancellationToken;

mod bm25;
mod metadata;
mod ranking;
mod refine;
pub(super) const DOCUMENT_PARALLELISM: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum KnowledgeScope {
    // A unit variant discards extra fields even under deny_unknown_fields.
    All {},
    Selected { ids: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeSearchMode {
    Vector,
    Keyword,
    Hybrid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeSelection {
    pub scope: KnowledgeScope,
    pub options: KnowledgeSearchOptions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeSearchOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub adaptive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub candidate_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub top_k: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub mode: Option<KnowledgeSearchMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub vector_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub threshold: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub rerank: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub rerank_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub rerank_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub rerank_threshold: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub deduplicate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub neighbor_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeLibrarySnapshot {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub embedding_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub embedding_dimensions: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub fetched_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeHit {
    pub knowledge_base_id: String,
    pub document_id: String,
    pub document_name: String,
    pub version: String,
    pub chunk_index: u32,
    pub location: String,
    pub score: f64,
    pub rank: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub rerank_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub rerank_rank: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub citation: Option<u32>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub start_offset: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub end_offset: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeReceipt {
    pub query: String,
    pub selection: KnowledgeSelection,
    pub libraries: Vec<KnowledgeLibrarySnapshot>,
    pub effective: KnowledgeSearchOptions,
    pub hits: Vec<KnowledgeHit>,
    pub fetched_count: u32,
    pub deduplicated_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub filtered_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub reranked_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub evidence_count: Option<u32>,
    pub embedding_ms: u64,
    pub search_ms: u64,
    pub rerank_ms: u64,
    pub elapsed_ms: u64,
    pub warnings: Vec<String>,
}

/// Contains metadata only. Provider credentials and parsed text never enter the checkpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreparedKnowledgeSearch {
    pub selection: KnowledgeSelection,
    pub libraries: Vec<KnowledgeLibrarySnapshot>,
    pub effective: KnowledgeSearchOptions,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    all_libraries: bool,
    snapshots: Vec<LibraryVersion>,
    rerank_revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LibraryVersion {
    id: String,
    settings: super::settings::KnowledgeSettings,
    documents: Vec<DocumentVersion>,
    not_ready: u32,
    embedding_revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DocumentVersion {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    relative_path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    id: String,
    name: String,
    updated_at: String,
    chunk_count: u32,
}

impl KnowledgeReceipt {
    pub fn failed(prepared: &PreparedKnowledgeSearch, query: &str, error: &AppErrorDto) -> Self {
        let mut receipt = Self::empty(prepared, query);
        receipt.warnings.push(error.message.clone());
        receipt
    }

    pub fn rejected(selection: KnowledgeSelection, query: &str, error: &AppErrorDto) -> Self {
        // The request has not been resolved. Do not present the requested
        // settings or library names as if they were already authorized.
        let mut receipt = Self::unresolved(selection, query);
        receipt.warnings.push(error.message.clone());
        receipt
    }

    fn empty(prepared: &PreparedKnowledgeSearch, query: &str) -> Self {
        Self {
            libraries: prepared.libraries.clone(),
            effective: prepared.effective.clone(),
            ..Self::unresolved(prepared.selection.clone(), query)
        }
    }

    fn unresolved(selection: KnowledgeSelection, query: &str) -> Self {
        Self {
            query: query.into(),
            selection,
            libraries: vec![],
            effective: KnowledgeSearchOptions::default(),
            hits: vec![],
            fetched_count: 0,
            deduplicated_count: 0,
            filtered_count: None,
            reranked_count: None,
            evidence_count: Some(0),
            embedding_ms: 0,
            search_ms: 0,
            rerank_ms: 0,
            elapsed_ms: 0,
            warnings: vec![],
        }
    }
}

impl KnowledgeSearchOptions {
    fn resolved(&self) -> AppResult<Self> {
        let mut options = self.clone();
        let rerank = self.rerank.unwrap_or(false);
        let n = self.candidate_count.unwrap_or(
            20.max(self.top_k.unwrap_or_default())
                .max(self.rerank_count.filter(|_| rerank).unwrap_or_default()),
        );
        let k = self.top_k.unwrap_or(5.min(n));
        if n == 0 || k == 0 || k > n {
            return Err(document_error(
                "search_count",
                "候选数与 Top K 必须为正整数，候选数不能小于 Top K",
            ));
        }
        if rerank && self.rerank_count.is_some_and(|r| r == 0 || r > n) {
            return Err(document_error(
                "rerank_count",
                "参与重排的数量必须为正整数且不能大于候选数",
            ));
        }
        if self
            .vector_weight
            .is_some_and(|w| !(0.0..=1.0).contains(&w))
        {
            return Err(document_error(
                "search_weight",
                "向量权重必须在 0 到 1 之间",
            ));
        }
        if self.threshold.is_some_and(|t| !(-1.0..=1.0).contains(&t))
            || self.rerank_threshold.is_some_and(|t| !t.is_finite())
        {
            return Err(document_error(
                "search_threshold",
                "相似度阈值须在 -1 到 1 之间，重排阈值须为有限数值",
            ));
        }
        options.mode.get_or_insert(KnowledgeSearchMode::Hybrid);
        options.vector_weight.get_or_insert(0.7);
        options.deduplicate.get_or_insert(true);
        options.neighbor_count.get_or_insert(0);
        options.candidate_count = Some(n);
        options.top_k = Some(k);
        options.rerank = Some(rerank);
        if rerank {
            options.rerank_count.get_or_insert(n);
        } else {
            options.rerank_model_id = None;
            options.rerank_count = None;
            options.rerank_threshold = None;
        }
        Ok(options)
    }

    fn weight(&self) -> f64 {
        match self.mode {
            Some(KnowledgeSearchMode::Vector) => 1.0,
            Some(KnowledgeSearchMode::Keyword) => 0.0,
            _ => self.vector_weight.unwrap_or(0.7),
        }
    }
}

fn stale() -> AppErrorDto {
    document_error("evidence_stale", "来源文档已更新、移动或移除，请重新检索")
}

fn valid_evidence_offsets(text: &str, start: u32, end: u32) -> bool {
    if start >= end {
        return false;
    }
    let (start, end) = (start as usize, end as usize);
    let mut offset = 0;
    let mut seen_start = start == 0;
    for ch in text.chars() {
        offset += ch.len_utf16();
        seen_start |= offset == start;
        if offset >= end {
            return seen_start && offset == end;
        }
    }
    false
}

impl KnowledgeDocumentService {
    pub async fn read_evidence_at(
        &self,
        base: &str,
        id: &str,
        version: &str,
        start: Option<u32>,
        end: Option<u32>,
    ) -> AppResult<KnowledgeDocumentPreview> {
        let document = self.read_evidence(base, id, version).await?;
        let invalid = || AppErrorDto::new("knowledge.evidence_invalid", "证据位置与当前文档不符");
        match (start, end) {
            (None, None) => Ok(document),
            (Some(left), Some(right)) => {
                let permit = self
                    .blocking
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| document_error("shutdown", "应用正在退出"))?;
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    if valid_evidence_offsets(&document.content, left, right) {
                        Ok(document)
                    } else {
                        Err(invalid())
                    }
                })
                .await
                .map_err(|_| document_error("evidence_failed", "无法核验原文位置"))?
            }
            _ => Err(invalid()),
        }
    }

    pub async fn read_evidence(
        &self,
        base: &str,
        id: &str,
        version: &str,
    ) -> AppResult<KnowledgeDocumentPreview> {
        self.ready().await?;
        let base = validate_id(base.into())?;
        let id = validate_id(id.into())?;
        let _slot = self
            .preview_slots
            .acquire()
            .await
            .map_err(|_| document_error("shutdown", "应用正在退出"))?;
        self.bases.get_settings(&base).await?;
        let content = self.repository.versioned_text(&base, &id, version).await?;
        Ok(KnowledgeDocumentPreview {
            content,
            truncated: false,
            format: "text".into(),
        })
    }

    pub async fn prepare_search(
        &self,
        selection: KnowledgeSelection,
    ) -> AppResult<PreparedKnowledgeSearch> {
        self.ready().await?;
        let mut effective = selection.options.resolved()?;
        let bases = self.bases.list().await?;
        let adaptive = effective.adaptive == Some(true);
        let all_libraries = adaptive && matches!(&selection.scope, KnowledgeScope::All {});
        let ids = match selection.scope {
            KnowledgeScope::All {} => bases.iter().map(|b| b.id.clone()).collect::<Vec<_>>(),
            KnowledgeScope::Selected { ids } => ids
                .into_iter()
                .map(validate_id)
                .collect::<AppResult<Vec<_>>>()?,
        };
        if ids.is_empty() || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
            return Err(document_error(
                "search_scope",
                "请选择至少一个知识库，且不能重复选择",
            ));
        }
        let mut libraries = Vec::new();
        let mut snapshots = Vec::new();
        let mut rerank_models = HashSet::new();
        let mut revisions = HashMap::new();
        for id in &ids {
            let base = bases
                .iter()
                .find(|base| &base.id == id)
                .ok_or_else(|| document_error("search_scope", "所选知识库已不可用，请重新选择"))?;
            let settings = self.bases.get_settings(id).await?;
            let mut not_ready = 0;
            let mut documents = Vec::new();
            for doc in self.repository.list(id).await? {
                if doc.status != KnowledgeDocumentStatus::Completed {
                    not_ready += 1;
                    continue;
                }
                documents.push(DocumentVersion {
                    relative_path: if adaptive {
                        doc.relative_path
                    } else {
                        String::new()
                    },
                    tags: if adaptive { doc.tags } else { Vec::new() },
                    id: doc.id,
                    name: doc.name,
                    updated_at: doc.updated_at,
                    chunk_count: doc.chunk_count,
                });
            }
            // A library without a default did not authorize another library's reranker.
            rerank_models.insert(settings.models.rerank_model_id.clone());
            let embedding_revision = if effective.weight() > 0.0 && !documents.is_empty() {
                let model = settings
                    .models
                    .embedding_model_id
                    .as_deref()
                    .ok_or_else(|| {
                        document_error("embedding_required", "所选知识库需要设置 Embedding 模型")
                    })?;
                if !revisions.contains_key(model) {
                    revisions.insert(
                        model.to_owned(),
                        document_index::model_revision(
                            &self.models,
                            model,
                            AiModelPurpose::Embedding,
                        )
                        .await?,
                    );
                }
                revisions.get(model).cloned()
            } else {
                None
            };
            libraries.push(KnowledgeLibrarySnapshot {
                id: base.id.clone(),
                name: base.name.clone(),
                embedding_model_id: settings.models.embedding_model_id.clone(),
                embedding_dimensions: settings.models.embedding_dimensions,
                fetched_count: None,
            });
            snapshots.push(LibraryVersion {
                id: id.clone(),
                settings,
                documents,
                not_ready,
                embedding_revision,
            });
        }
        let rerank_revision = if effective.rerank == Some(true) {
            if effective.rerank_model_id.is_none() && rerank_models.len() == 1 {
                effective.rerank_model_id = rerank_models.into_iter().next().flatten();
            }
            let id = effective.rerank_model_id.as_deref().ok_or_else(|| {
                document_error(
                    "rerank_required",
                    "已开启重排，请为本轮检索指定统一的重排模型",
                )
            })?;
            Some(document_index::model_revision(&self.models, id, AiModelPurpose::Rerank).await?)
        } else {
            None
        };
        Ok(PreparedKnowledgeSearch {
            all_libraries,
            selection: KnowledgeSelection {
                scope: KnowledgeScope::Selected { ids },
                options: selection.options,
            },
            effective,
            libraries,
            snapshots,
            rerank_revision,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    Parent,
    Sentence,
    Neighbors(usize),
}

impl KnowledgeSearchOptions {
    fn window(&self, parent: bool) -> Option<Window> {
        match self.neighbor_count {
            Some(0) => None,
            Some(n) => Some(Window::Neighbors(n as usize)),
            None if parent => Some(Window::Parent),
            None if self.adaptive == Some(true) => Some(Window::Sentence),
            None => None,
        }
    }
}

impl Window {
    fn range(
        self,
        source: &str,
        i: usize,
        offsets: &[std::ops::Range<usize>],
        parents: &[std::ops::Range<usize>],
    ) -> AppResult<std::ops::Range<usize>> {
        let child = offsets.get(i).ok_or_else(stale)?;
        if child.is_empty() || source.get(child.clone()).is_none() {
            return Err(stale());
        }
        let range = match self {
            Self::Parent => parents.get(i).cloned().ok_or_else(stale)?,
            Self::Sentence => {
                super::chunks::Markdown::scan(source).indexed_window(source, child, offsets)
            }
            Self::Neighbors(n) => {
                let first = i.saturating_sub(n);
                let last = i.saturating_add(n).min(offsets.len() - 1);
                let end = offsets[first..=last]
                    .iter()
                    .map(|r| r.end)
                    .max()
                    .ok_or_else(stale)?;
                offsets[first].start..end
            }
        };
        if range.start > child.start || range.end < child.end || source.get(range.clone()).is_none()
        {
            return Err(stale());
        }
        Ok(range)
    }
}

struct DocumentQuery {
    lexical: ranking::LexicalQuery,
    terms: Option<bm25::Terms>,
    filters: metadata::Filters,
    weight: f64,
}

enum DocumentMatches {
    Ranked(Vec<KnowledgeHit>),
    Indexed(Box<bm25::Document>),
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn shutdown() -> AppErrorDto {
    document_error("shutdown", "应用正在退出")
}

impl KnowledgeDocumentService {
    pub async fn search(
        &self,
        prepared: &PreparedKnowledgeSearch,
        query: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<KnowledgeReceipt> {
        tokio::select! {
            biased;
            _ = self.retrieval_shutdown.cancelled() => Err(shutdown()),
            _ = cancellation.cancelled() => Err(document_error("cancelled", "知识库检索已取消")),
            result = self.run_search(prepared, query) => result,
        }
    }

    async fn run_search(
        &self,
        prepared: &PreparedKnowledgeSearch,
        query: &str,
    ) -> AppResult<KnowledgeReceipt> {
        self.ready().await?;
        let started = Instant::now();
        if query.trim().is_empty() {
            return Err(document_error("search_empty", "请输入知识库查询内容"));
        }
        let KnowledgeScope::Selected { ids } = &prepared.selection.scope else {
            return Err(stale());
        };
        if ids.is_empty()
            || ids.iter().ne(prepared.snapshots.iter().map(|s| &s.id))
            || ids.iter().ne(prepared.libraries.iter().map(|s| &s.id))
        {
            return Err(stale());
        }
        let options = &prepared.effective;
        let adaptive = options.adaptive == Some(true);
        let raw_query = query;
        let (query, filters) = metadata::Filters::parse(query, adaptive)?;
        let (mut receipt, mut parent_docs) = self.candidates(prepared, query, filters).await?;
        let mut supplemented = false;
        if adaptive && query.contains(['，', ',', '？', '?', '；', ';', '\n']) {
            let initial = ranking::shortlist(&mut receipt);
            let limit = options.top_k.ok_or_else(stale)? as usize;
            let passages = initial
                .iter()
                .take(limit)
                .map(|&i| receipt.hits[i].text.as_str());
            if let Some(focused) = refine::focus(query, passages) {
                let (_, same_filters) = metadata::Filters::parse(raw_query, true)?;
                let (extra, parents) = self.candidates(prepared, &focused, same_filters).await?;
                parent_docs.extend(parents);
                refine::combine(
                    &mut receipt,
                    extra,
                    options.candidate_count.ok_or_else(stale)? as usize,
                );
                supplemented = true;
            }
        }
        let mut selected = ranking::shortlist(&mut receipt);
        receipt.search_ms = elapsed(started).saturating_sub(receipt.embedding_ms);
        if let Some(model) = &options.rerank_model_id {
            let start = Instant::now();
            let count = selected
                .len()
                .min(options.rerank_count.ok_or_else(stale)? as usize);
            if count > 0 {
                let response = self
                    .rerank(
                        model,
                        prepared.rerank_revision.as_deref().ok_or_else(stale)?,
                        &receipt,
                        &selected[..count],
                    )
                    .await?;
                ranking::apply_rerank(&mut receipt, &mut selected[..count], &response)?;
            } else {
                receipt.reranked_count = Some(0);
            }
            receipt.rerank_ms = elapsed(start);
        }
        let neighbors = options.neighbor_count.unwrap_or(0) as usize;
        if neighbors != 0 && options.deduplicate == Some(true) {
            let sizes = prepared
                .snapshots
                .iter()
                .flat_map(|s| {
                    s.documents
                        .iter()
                        .map(|d| (d.id.as_str(), d.chunk_count as usize))
                })
                .collect::<HashMap<_, _>>();
            ranking::deduplicate_windows(&mut receipt, &mut selected, neighbors, &sizes)?;
        }
        let mut evidence_bytes = 0;
        let mut windows = HashSet::new();
        let mut chosen = Vec::new();
        let evidence = if supplemented && options.rerank_model_id.is_none() {
            selected
        } else {
            ranking::evidence(&receipt, selected)
        };
        for index in evidence {
            if chosen.len() == options.top_k.ok_or_else(stale)? as usize {
                break;
            }
            let hit = &mut receipt.hits[index];
            let doc = self
                .repository
                .get(&hit.knowledge_base_id, &hit.document_id)
                .await?;
            if doc.status != KnowledgeDocumentStatus::Completed || doc.updated_at != hit.version {
                return Err(stale());
            }
            if let Some(window) = prepared
                .selection
                .options
                .window(parent_docs.contains(&hit.document_id))
            {
                let snapshot = prepared
                    .snapshots
                    .iter()
                    .find(|s| s.id == hit.knowledge_base_id)
                    .ok_or_else(stale)?;
                self.expand(hit, snapshot, window).await?;
                if options.deduplicate == Some(true)
                    && !windows.insert((
                        hit.document_id.clone(),
                        hit.version.clone(),
                        hit.start_offset,
                        hit.end_offset,
                    ))
                {
                    continue;
                }
            }
            chosen.push(index);
            evidence_bytes += hit.text.len();
            // The tool transport cannot carry a larger result. Report the conflict
            // rather than truncating passages or silently reducing Top K.
            if evidence_bytes > crate::modules::mcp_plugins::MAX_TOOL_RESULT_BYTES {
                return Err(document_error(
                    "evidence_too_large",
                    "证据正文超过工具回执容量，请缩小 Top K 或邻段范围后重试",
                ));
            }
        }
        ranking::cite(&mut receipt, chosen);
        if raw_query != query {
            receipt.query = raw_query.to_owned();
        }
        receipt.elapsed_ms = elapsed(started);
        Ok(receipt)
    }

    async fn candidates(
        &self,
        prepared: &PreparedKnowledgeSearch,
        query: &str,
        filters: metadata::Filters,
    ) -> AppResult<(KnowledgeReceipt, HashSet<String>)> {
        let options = &prepared.effective;
        let adaptive = options.adaptive == Some(true);
        let mut receipt = KnowledgeReceipt::empty(prepared, query);
        let n = options.candidate_count.ok_or_else(stale)? as usize;
        let weight = options.weight();
        let request = Arc::new(DocumentQuery {
            lexical: ranking::LexicalQuery::new(if weight < 1.0 { query } else { "" }),
            terms: (adaptive && weight < 1.0).then(|| bm25::Terms::new(query)),
            filters,
            weight,
        });
        let mut postings = HashMap::new();
        let mut vectors = HashMap::new();
        let mut groups: HashMap<_, Vec<KnowledgeHit>> = HashMap::new();
        let mut legacy = false;
        let mut parent_docs = HashSet::new();
        let route_all = prepared.all_libraries && request.terms.is_some();
        for (lib, snapshot) in receipt.libraries.iter_mut().zip(&prepared.snapshots) {
            let route = route_all.then(|| Arc::<str>::from(lib.name.as_str()));
            // Re-authorize each library without extending the original snapshot to later documents.
            self.bases.get_settings(&lib.id).await?;
            lib.fetched_count = Some(0);
            if snapshot.not_ready != 0 {
                receipt.warnings.push(format!(
                    "{} 有 {} 份文档未完成索引，本轮未纳入",
                    lib.name, snapshot.not_ready
                ));
            }
            if snapshot.documents.is_empty() {
                receipt
                    .warnings
                    .push(format!("{} 没有可检索的文档", lib.name));
                continue;
            }

            let mut connection = None;
            let mut group = None;
            if weight > 0.0 {
                let revision = snapshot.embedding_revision.as_deref().ok_or_else(stale)?;
                let dims = snapshot
                    .settings
                    .models
                    .embedding_dimensions
                    .ok_or_else(stale)?;
                // Distinct model-pool entries can point at different authorized API keys.
                // Share the query vector only for the exact same model configuration.
                let model_id = snapshot
                    .settings
                    .models
                    .embedding_model_id
                    .as_deref()
                    .ok_or_else(stale)?;
                let key = (model_id, revision, dims);
                if let std::collections::hash_map::Entry::Vacant(entry) = vectors.entry(key) {
                    let embed_started = Instant::now();
                    let _slot = self
                        .retrieval_slots
                        .acquire()
                        .await
                        .map_err(|_| shutdown())?;
                    let mut encoded = document_index::embed(
                        &self.client,
                        &self.models,
                        &snapshot.settings,
                        &[query.to_string()],
                        revision,
                    )
                    .await?;
                    entry.insert(encoded.pop().ok_or_else(stale)?);
                    receipt.embedding_ms += elapsed(embed_started);
                }
                connection = document_index::resolve_target(
                    &self.storage,
                    &snapshot.settings,
                    &snapshot.documents[0].id,
                )
                .await?
                .connection;
                group = Some(key);
            }
            let vector = group.and_then(|key| vectors.get(&key)).map(Vec::as_slice);
            let candidates = groups.entry(group).or_default();
            let mut results = stream::iter(snapshot.documents.iter().cloned())
                .map(|document| {
                    self.search_document(
                        snapshot,
                        document,
                        connection.as_ref(),
                        vector,
                        request.clone(),
                        route.clone(),
                    )
                })
                .buffer_unordered(DOCUMENT_PARALLELISM);
            let mut count = 0;
            while let Some(result) = results.next().await {
                let Some((matches, old_index, has_parents)) = result? else {
                    continue;
                };
                legacy |= old_index;
                match matches {
                    DocumentMatches::Ranked(hits) => {
                        if has_parents && let Some(hit) = hits.first() {
                            parent_docs.insert(hit.document_id.clone());
                        }
                        count += hits.len() as u32;
                        candidates.extend(hits);
                        ranking::keep_candidates(candidates, n);
                    }
                    DocumentMatches::Indexed(doc) => {
                        if has_parents {
                            parent_docs.insert(doc.id().to_owned());
                        }
                        count += doc.fetched() as u32;
                        postings.entry(group).or_insert_with(Vec::new).push(*doc);
                    }
                }
            }
            lib.fetched_count = Some(count);
            receipt.fetched_count += count;
        }
        for (space, docs) in postings {
            let request = request.clone();
            let chosen = self
                .score_task(move || {
                    Ok(bm25::select(
                        docs,
                        request.terms.as_ref().ok_or_else(stale)?,
                        weight,
                        n,
                    ))
                })
                .await?;
            let candidates = groups.get_mut(&space).ok_or_else(stale)?;
            let mut results = stream::iter(chosen)
                .map(|selection| self.resolve_selection(selection))
                .buffer_unordered(DOCUMENT_PARALLELISM);
            while let Some(hits) = results.next().await {
                candidates.extend(hits?);
            }
            ranking::keep_candidates(candidates, n);
        }
        if legacy {
            receipt.warnings.push(
                "旧索引缺少模型版本与原始分块位置，仅按旧分块规则校验了数量。请重建索引后复核精确位置。".into(),
            );
        }
        if groups.len() > 1 {
            receipt
                .warnings
                .push("不同向量空间按各自排名交替合并，分数仅在各组内可比。".into());
        }
        receipt.hits = if route_all && groups.len() > 1 {
            let priority = receipt
                .libraries
                .iter()
                .map(|lib| (lib.id.as_str(), request.lexical.score(&lib.name)))
                .collect::<HashMap<_, _>>();
            ranking::merge_routed(groups.into_values(), n, &priority)
        } else {
            ranking::merge(groups.into_values(), n)
        };
        Ok((receipt, parent_docs))
    }

    async fn search_document(
        &self,
        library: &LibraryVersion,
        doc: DocumentVersion,
        connection: Option<&crate::modules::vector_databases::domain::VectorDatabaseConnection>,
        vector: Option<&[f32]>,
        request: Arc<DocumentQuery>,
        route: Option<Arc<str>>,
    ) -> AppResult<Option<(DocumentMatches, bool, bool)>> {
        let _slot = self
            .retrieval_slots
            .acquire()
            .await
            .map_err(|_| shutdown())?;
        let text = self
            .repository
            .versioned_text(&library.id, &doc.id, &doc.updated_at)
            .await?;
        let (doc, text) = if request.filters.is_empty() {
            (doc, text)
        } else {
            let check = request.clone();
            let Some(eligible) = self
                .score_task(move || {
                    let allowed = check
                        .filters
                        .accepts(&metadata::Metadata::read(&doc, &text));
                    Ok(allowed.then_some((doc, text)))
                })
                .await?
            else {
                return Ok(None);
            };
            eligible
        };
        let target = self
            .repository
            .target(&library.id, &doc.id)
            .await?
            .ok_or_else(stale)?;
        let expected = if let Some(vector) = vector {
            let expected =
                target.expected_resource(connection.ok_or_else(stale)?.clone(), &doc.id)?;
            if target.url != expected.url
                || target.collection != expected.collection
                || target
                    .connection
                    .as_ref()
                    .is_some_and(|s| Some(s) != connection)
            {
                return Err(document_error(
                    "storage_changed",
                    "向量存储与入库时不同，请检查连接或重新入库",
                ));
            }
            if let Some(index) = &target.index
                && (Some(&index.model_revision) != library.embedding_revision.as_ref()
                    || index.dimensions as usize != vector.len())
            {
                return Err(document_error(
                    "model_changed",
                    "所选向量模型或维度与入库时不一致，请重新入库",
                ));
            }
            Some((expected, vector))
        } else {
            None
        };
        let id = doc.id.clone();
        let count = doc.chunk_count as usize;
        let scores = async {
            if let Some((expected, vector)) = expected {
                document_index::score_chunks(
                    &self.client,
                    &self.storage,
                    &expected,
                    &library.id,
                    &id,
                    count,
                    vector,
                )
                .await
            } else {
                Ok(Vec::new())
            }
        };
        let base = library.id.clone();
        let chunking = library.settings.chunking.clone();
        let legacy = target.index.is_none();
        let has_parents = target.index.as_ref().is_some_and(|x| !x.parents.is_empty());
        let prepare = move || {
            let ranges = match target.index {
                Some(index) => index.offsets,
                None => super::chunks::split(&text, &chunking, false)?,
            };
            Ok::<_, AppErrorDto>((text, ranges))
        };
        let weight = request.weight;
        let matches = if request.terms.is_some() {
            let lexical = self.score_task(move || {
                let (text, ranges) = prepare()?;
                bm25::Document::scan(
                    request.terms.as_ref().ok_or_else(stale)?,
                    base,
                    doc,
                    route.as_deref(),
                    &text,
                    ranges,
                )
            });
            let (indexed, scores) = tokio::try_join!(lexical, scores)?;
            DocumentMatches::Indexed(Box::new(indexed.with_vectors(scores, weight)?))
        } else {
            let scores = scores.await?;
            let hits = self
                .score_task(move || {
                    let (text, ranges) = prepare()?;
                    ranking::rank_document(
                        &base,
                        &doc,
                        &text,
                        &ranges,
                        &scores,
                        &request.lexical,
                        weight,
                    )
                })
                .await?;
            DocumentMatches::Ranked(hits)
        };
        Ok(Some((matches, legacy, has_parents)))
    }

    async fn resolve_selection(&self, selected: bm25::Selection) -> AppResult<Vec<KnowledgeHit>> {
        let _slot = self
            .retrieval_slots
            .acquire()
            .await
            .map_err(|_| shutdown())?;
        let text = self
            .repository
            .versioned_text(&selected.base, &selected.doc.id, &selected.doc.updated_at)
            .await?;
        self.score_task(move || selected.resolve(&text)).await
    }

    async fn score_task<T: Send + 'static>(
        &self,
        run: impl FnOnce() -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| shutdown())?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            run()
        })
        .await
        .map_err(|_| document_error("search_failed", "无法处理文档匹配结果"))?
    }

    async fn rerank(
        &self,
        id: &str,
        revision: &str,
        receipt: &KnowledgeReceipt,
        selected: &[usize],
    ) -> AppResult<serde_json::Value> {
        let _slot = self
            .retrieval_slots
            .acquire()
            .await
            .map_err(|_| shutdown())?;
        let model = self.models.get_model(id).await?;
        let credentials = self
            .models
            .provider_credentials_for_key(&model.provider_id, model.api_key_id.as_deref())
            .await?;
        if model.purpose != AiModelPurpose::Rerank
            || document_index::revision(&credentials.provider, &model.model_id) != revision
        {
            return Err(document_error(
                "model_changed",
                "本轮指定的重排模型已改变，请重新选择",
            ));
        }
        let documents = selected
            .iter()
            .map(|i| receipt.hits[*i].text.as_str())
            .collect::<Vec<_>>();
        let response = self.client.post(format!("{}/rerank", credentials.provider.base_url.trim_end_matches('/')))
            .bearer_auth(credentials.api_key.as_str())
            .json(&serde_json::json!({
                "model": model.model_id, "query":receipt.query, "documents":documents, "top_n":selected.len()
            }))
            .send().await.map_err(|_|document_error("rerank_unreachable", "无法连接重排模型，未改用其他模型"))?;
        document_index::bounded_json(response, 16 * 1024 * 1024).await
    }

    async fn expand(
        &self,
        hit: &mut KnowledgeHit,
        library: &LibraryVersion,
        window: Window,
    ) -> AppResult<()> {
        let _slot = self
            .retrieval_slots
            .acquire()
            .await
            .map_err(|_| shutdown())?;
        let target = self
            .repository
            .target(&library.id, &hit.document_id)
            .await?
            .ok_or_else(stale)?;
        let text = self
            .repository
            .versioned_text(&library.id, &hit.document_id, &hit.version)
            .await?;
        let chunking = library.settings.chunking.clone();
        let i = hit.chunk_index as usize;
        let permit = self
            .blocking
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| shutdown())?;
        let (start, end, expanded) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let (ranges, parents) = match target.index {
                Some(index) => (index.offsets, index.parents),
                None => (super::chunks::split(&text, &chunking, false)?, Vec::new()),
            };
            let range = window.range(&text, i, &ranges, &parents)?;
            let start = text[..range.start].encode_utf16().count() as u32;
            let expanded = &text[range];
            Ok::<_, AppErrorDto>((
                start,
                start + expanded.encode_utf16().count() as u32,
                expanded.to_owned(),
            ))
        })
        .await
        .map_err(|_| document_error("search_failed", "无法读取相邻片段"))??;
        hit.start_offset = Some(start);
        hit.end_offset = Some(end);
        hit.text = expanded;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
