use super::*;
use crate::modules::knowledge::chunks::Markdown;
use serde_json::Value;
use std::ops::Range;

fn chinese(ch: char) -> bool {
    matches!(ch, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{323af}')
}

pub(super) fn terms(text: &str, mut emit: impl FnMut(&str, u32)) {
    let mut previous = None;
    let mut word = None;
    for (offset, ch) in text.char_indices() {
        let han = chinese(ch);
        if ch.is_alphanumeric() && !han {
            word.get_or_insert(offset);
        } else if let Some(start) = word.take() {
            emit(&text[start..offset], 4);
        }
        if han {
            let end = offset + ch.len_utf8();
            emit(&text[offset..end], 1);
            if let Some(start) = previous {
                emit(&text[start..end], 3);
            }
            previous = Some(offset);
        } else {
            previous = None;
        }
    }
    if let Some(start) = word {
        emit(&text[start..], 4);
    }
}

/// Weighted coverage keeps identifiers intact and gives adjacent Chinese characters
/// more influence than isolated matches. Scores do not depend on corpus size.
pub(super) struct LexicalQuery {
    words: HashMap<String, u32>,
    total: u64,
}

impl LexicalQuery {
    pub fn new(query: &str) -> Self {
        let mut words = HashMap::new();
        terms(&query.to_lowercase(), |token, weight| {
            words.insert(token.to_owned(), weight);
        });
        let total = words.values().map(|w| u64::from(*w)).sum::<u64>().max(1);
        Self { words, total }
    }

    pub(super) fn score(&self, text: &str) -> f64 {
        let mut seen = HashSet::new();
        let mut overlap = 0u64;
        terms(&text.to_lowercase(), |token, _| {
            if let Some((key, weight)) = self.words.get_key_value(token)
                && seen.insert(key)
            {
                overlap += u64::from(*weight);
            }
        });
        overlap as f64 / self.total as f64
    }
}

pub(super) fn rank_document(
    base: &str,
    document: &DocumentVersion,
    source: &str,
    offsets: &[Range<usize>],
    scores: &[f64],
    query: &LexicalQuery,
    weight: f64,
) -> AppResult<Vec<KnowledgeHit>> {
    if weight > 0.0 && offsets.len() != scores.len() {
        return Err(stale());
    }
    read_hits(base, document, source, offsets, |index, text, heading| {
        let mut score = scores.get(index).copied().unwrap_or(0.0) * weight;
        if weight < 1.0 {
            let lexical = query.score(&format!("{}\n{}\n{}", document.name, heading, text));
            if weight == 0.0 && lexical == 0.0 {
                return None;
            }
            score += lexical * (1.0 - weight);
        }
        Some(score)
    })
}

pub(super) fn read_hits(
    base: &str,
    document: &DocumentVersion,
    source: &str,
    offsets: &[Range<usize>],
    score_for: impl Fn(usize, &str, &str) -> Option<f64>,
) -> AppResult<Vec<KnowledgeHit>> {
    if offsets.len() != document.chunk_count as usize {
        return Err(stale());
    }
    let outline = Markdown::scan(source);
    let mut hits = Vec::new();
    let mut previous = 0;
    let mut utf16 = 0u32;
    for (index, range) in offsets.iter().enumerate() {
        let Some(text) = source.get(range.clone()) else {
            return Err(stale());
        };
        if range.start < previous || text.is_empty() {
            return Err(stale());
        }
        utf16 += source[previous..range.start].encode_utf16().count() as u32;
        previous = range.start;
        let heading = outline.heading(range.start, range.end);
        let Some(score) = score_for(index, text, &heading) else {
            continue;
        };
        let location = if heading.is_empty() {
            format!("片段 {}", index + 1)
        } else {
            format!("{heading} › 片段 {}", index + 1)
        };
        hits.push(KnowledgeHit {
            knowledge_base_id: base.to_owned(),
            document_id: document.id.clone(),
            document_name: document.name.clone(),
            version: document.updated_at.clone(),
            chunk_index: index as u32,
            location,
            score,
            rank: 0,
            rerank_score: None,
            rerank_rank: None,
            citation: None,
            text: text.to_owned(),
            start_offset: Some(utf16),
            end_offset: Some(utf16 + text.encode_utf16().count() as u32),
        });
    }
    Ok(hits)
}

fn tie(a: &KnowledgeHit, b: &KnowledgeHit) -> std::cmp::Ordering {
    a.document_name
        .cmp(&b.document_name)
        .then_with(|| a.chunk_index.cmp(&b.chunk_index))
        .then_with(|| a.document_id.cmp(&b.document_id))
        .then_with(|| a.knowledge_base_id.cmp(&b.knowledge_base_id))
}

pub(super) fn keep_candidates(hits: &mut Vec<KnowledgeHit>, count: usize) {
    let order =
        |a: &KnowledgeHit, b: &KnowledgeHit| b.score.total_cmp(&a.score).then_with(|| tie(a, b));
    if hits.len() > count {
        hits.select_nth_unstable_by(count, order);
        hits.truncate(count);
    }
    hits.sort_unstable_by(order);
}

/// Cosine scores from different embedding spaces have no common scale. Interleave
/// equal within-space ranks by stable source identity, without comparing raw scores.
pub(super) fn merge(
    groups: impl IntoIterator<Item = Vec<KnowledgeHit>>,
    count: usize,
) -> Vec<KnowledgeHit> {
    merge_routed(groups, count, &HashMap::new())
}

pub(super) fn merge_routed(
    groups: impl IntoIterator<Item = Vec<KnowledgeHit>>,
    count: usize,
    priority: &HashMap<&str, f64>,
) -> Vec<KnowledgeHit> {
    let route = |h: &KnowledgeHit| {
        priority
            .get(h.knowledge_base_id.as_str())
            .copied()
            .unwrap_or_default()
    };
    let mut ranked = groups
        .into_iter()
        .flat_map(|hits| hits.into_iter().enumerate())
        .collect::<Vec<_>>();
    ranked.sort_unstable_by(|(i, a), (j, b)| {
        i.cmp(j)
            .then_with(|| route(b).total_cmp(&route(a)))
            .then_with(|| tie(a, b))
    });
    ranked
        .into_iter()
        .take(count)
        .enumerate()
        .map(|(rank, (_, mut hit))| {
            hit.rank = rank as u32 + 1;
            hit
        })
        .collect()
}

pub(super) fn shortlist(receipt: &mut KnowledgeReceipt) -> Vec<usize> {
    let options = &receipt.effective;
    let mut seen = HashSet::new();
    let accepted = receipt
        .hits
        .iter()
        .enumerate()
        .filter(|(_, h)| options.threshold.is_none_or(|minimum| h.score >= minimum))
        .collect::<Vec<_>>();
    receipt.filtered_count = Some(accepted.len() as u32);
    let selected = accepted
        .into_iter()
        .filter(|(_, hit)| options.deduplicate != Some(true) || seen.insert(hit.text.trim()))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    receipt.deduplicated_count = selected.len() as u32;
    selected
}

pub(super) fn apply_rerank(
    receipt: &mut KnowledgeReceipt,
    selected: &mut [usize],
    response: &Value,
) -> AppResult<()> {
    let invalid = || {
        document_error(
            "rerank_response",
            "重排响应缺少完整、有序号且分数有效的候选结果",
        )
    };
    let results = response["results"].as_array().ok_or_else(invalid)?;
    if results.len() != selected.len() {
        return Err(invalid());
    }
    for row in results {
        let index = row["index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(invalid)?;
        let score = row
            .get("relevance_score")
            .or_else(|| row.get("relevanceScore"))
            .or_else(|| row.get("score"))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(invalid)?;
        let hit = &mut receipt.hits[*selected.get(index).ok_or_else(invalid)?];
        if hit.rerank_score.replace(score).is_some() {
            return Err(invalid());
        }
    }
    selected.sort_by(|a, b| {
        receipt.hits[*b]
            .rerank_score
            .partial_cmp(&receipt.hits[*a].rerank_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (i, index) in selected.iter().enumerate() {
        receipt.hits[*index].rerank_rank = Some(i as u32 + 1);
    }
    receipt.reranked_count = Some(selected.len() as u32);
    Ok(())
}

pub(super) fn deduplicate_windows(
    receipt: &mut KnowledgeReceipt,
    selected: &mut Vec<usize>,
    neighbors: usize,
    sizes: &HashMap<&str, usize>,
) -> AppResult<()> {
    let mut windows = HashSet::new();
    let mut unique = Vec::new();
    for index in selected.iter().copied() {
        let hit = &receipt.hits[index];
        let chunk = hit.chunk_index as usize;
        let count = *sizes.get(hit.document_id.as_str()).ok_or_else(stale)?;
        if chunk >= count {
            return Err(stale());
        }
        let first = chunk.saturating_sub(neighbors);
        let last = chunk.saturating_add(neighbors).min(count - 1);
        if windows.insert((&hit.document_id, first, last)) {
            unique.push(index);
        }
    }
    if unique.len() < selected.len() {
        receipt.warnings.push(format!(
            "邻段扩展后有 {} 条证据指向相同原文区间，已合并",
            selected.len() - unique.len()
        ));
    }
    *selected = unique;
    Ok(())
}

pub(super) fn evidence(receipt: &KnowledgeReceipt, mut selected: Vec<usize>) -> Vec<usize> {
    if let Some(floor) = receipt.effective.rerank_threshold {
        selected.retain(|&i| receipt.hits[i].rerank_score.is_some_and(|s| s >= floor));
    }
    let requested = &receipt.selection.options;
    if requested.adaptive != Some(true) || requested.top_k.is_some() {
        return selected;
    }
    let limit = receipt.effective.top_k.unwrap_or_default() as usize;
    let pool = &selected[..selected.len().min(limit + 1)];
    let reranked = pool.iter().all(|&i| receipt.hits[i].rerank_score.is_some());
    if !reranked
        && (pool.iter().any(|&i| receipt.hits[i].rerank_score.is_some())
            || receipt.libraries.windows(2).any(|pair| {
                pair[0].embedding_model_id != pair[1].embedding_model_id
                    || pair[0].embedding_dimensions != pair[1].embedding_dimensions
            }))
    {
        return selected;
    }
    if pool.len() < 3 {
        return selected;
    }
    let score = |i: usize| {
        receipt.hits[i]
            .rerank_score
            .unwrap_or(receipt.hits[i].score)
    };
    let spread = score(pool[0]) - score(pool[pool.len() - 1]);
    let Some((cut, _)) = pool.windows(2).enumerate().find(|(_, pair)| {
        let drop = score(pair[0]) - score(pair[1]);
        drop > spread - drop
    }) else {
        return selected;
    };
    if cut + 1 >= limit {
        return selected;
    }
    let query = LexicalQuery::new(&receipt.query);
    let mut covered = HashSet::new();
    let mut keep = Vec::new();
    for (position, index) in selected.into_iter().take(limit).enumerate() {
        let hit = &receipt.hits[index];
        let mut new_term = false;
        let mut title_match = false;
        for (text, title) in [(&hit.document_name, true), (&hit.text, false)] {
            terms(&text.to_lowercase(), |word, weight| {
                if weight > 1
                    && let Some((token, _)) = query.words.get_key_value(word)
                {
                    title_match |= title;
                    new_term |= covered.insert(token);
                }
            });
        }
        if position <= cut || new_term || title_match {
            keep.push(index);
        }
    }
    keep
}

pub(super) fn cite(receipt: &mut KnowledgeReceipt, selected: Vec<usize>) {
    let limit = receipt.effective.top_k.unwrap_or_default();
    let mut next = 0;
    for index in selected {
        let hit = &mut receipt.hits[index];
        if next == limit {
            break;
        }
        next += 1;
        hit.citation = Some(next);
    }
    receipt.evidence_count = Some(next);
    if next < limit
        && receipt.selection.options.adaptive == Some(true)
        && receipt.selection.options.top_k.is_none()
    {
        receipt.warnings.push(format!(
            "按候选得分和问题覆盖选择了 {next} 条证据，本轮 Top K 上界为 {limit}。"
        ));
    } else if next < limit {
        receipt.warnings.push(format!(
            "本轮 Top K 为 {limit}，实际取得 {next} 条证据。请查看召回、筛选、去重和重排数量。"
        ));
    }
}
