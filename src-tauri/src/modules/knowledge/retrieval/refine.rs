use super::{KnowledgeHit, KnowledgeReceipt, ranking};
use std::collections::{HashMap, HashSet};

fn keywords(text: &str) -> HashSet<String> {
    let mut words = HashSet::new();
    ranking::terms(&text.to_lowercase(), |word, weight| {
        if weight > 1
            && !matches!(
                word,
                "什么"
                    | "是什"
                    | "如何"
                    | "多少"
                    | "哪个"
                    | "哪些"
                    | "需要"
                    | "可以"
                    | "怎么"
                    | "是否"
                    | "请问"
                    | "what"
                    | "why"
                    | "where"
                    | "the"
                    | "is"
                    | "are"
                    | "how"
                    | "do"
                    | "does"
            )
        {
            words.insert(word.to_owned());
        }
    });
    words
}

pub(super) fn focus<'a>(query: &'a str, passages: impl Iterator<Item = &'a str>) -> Option<String> {
    let asks = |part: &str| {
        [
            "何", "什么", "是否", "多少", "哪", "几", "怎么", "吗", "谁", "多久", "多长", "多高",
            "怎样", "为何",
        ]
        .iter()
        .any(|word| part.contains(word))
    };
    let mut clauses = Vec::new();
    for sentence in query
        .split(['？', '?', '；', ';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parts = sentence
            .split(['，', ','])
            .map(str::trim)
            .filter(|p| asks(p))
            .collect::<Vec<_>>();
        if parts.len() > 1 {
            clauses.extend(parts);
        } else {
            clauses.push(sentence);
        }
    }
    if clauses.len() < 2 {
        return None;
    }
    let mut covered = HashSet::new();
    for text in passages {
        covered.extend(keywords(text));
    }
    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    for clause in &clauses {
        let terms = keywords(clause);
        if !terms.is_empty() && terms.is_disjoint(&covered) && seen.insert(*clause) {
            missing.push(*clause);
        }
    }
    if missing.is_empty() || covered.is_disjoint(&keywords(query)) {
        return None;
    }
    Some(format!("{}\n{}", missing.join("；"), query))
}

fn key(h: &KnowledgeHit) -> (&str, &str, &str, u32) {
    (
        &h.knowledge_base_id,
        &h.document_id,
        &h.version,
        h.chunk_index,
    )
}

pub(super) fn combine(first: &mut KnowledgeReceipt, extra: KnowledgeReceipt, depth: usize) {
    let mut ranks = HashMap::new();
    for hit in first.hits.iter().chain(&extra.hits) {
        *ranks.entry(key(hit)).or_insert(0.0f64) += 1.0 / (depth as f64 + f64::from(hit.rank));
    }
    let mut seen = HashSet::new();
    let mut ordered: Vec<_> = first
        .hits
        .iter()
        .chain(&extra.hits)
        .filter(|h| seen.insert(key(h)))
        .map(|h| (ranks[&key(h)], h))
        .collect();
    ordered.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.rank.cmp(&b.1.rank)));
    first.hits = ordered
        .into_iter()
        .take(depth)
        .enumerate()
        .map(|(i, (_, h))| {
            let mut hit = h.clone();
            hit.rank = (i + 1) as u32;
            hit
        })
        .collect();
    first.embedding_ms += extra.embedding_ms;
    first.fetched_count = first.fetched_count.saturating_add(extra.fetched_count);
    for (a, b) in first.libraries.iter_mut().zip(extra.libraries) {
        a.fetched_count = a
            .fetched_count
            .zip(b.fetched_count)
            .map(|(i, j)| i.saturating_add(j));
    }
    for warning in extra.warnings {
        if !first.warnings.contains(&warning) {
            first.warnings.push(warning);
        }
    }
    first
        .warnings
        .push("多问中有未覆盖的主题，已保留原问题与过滤条件补查并按倒数排名融合。".into());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_missing_topics_lead_and_qualifiers_survive() {
        let question = "v2 限速是多少？夜班电台如何调频？";
        let result = focus(question, ["v2 限速为 40"].into_iter()).unwrap();
        assert!(result.starts_with("夜班电台如何调频"));
        assert!(result.ends_with(question));
        assert!(focus(question, ["v2 限速为 40", "夜班电台按调频键"].into_iter()).is_none());
        assert!(focus(question, std::iter::empty()).is_none());
        assert!(
            focus(
                "按旧版，水位是多少，谁参加复核？",
                ["水位 10 米"].into_iter()
            )
            .unwrap()
            .starts_with("谁参加复核")
        );
        assert!(focus("按旧版，水位是多少？", ["按旧版"].into_iter()).is_none());
        assert!(focus("v2 限速？", ["无"].into_iter()).is_none());
    }
}
