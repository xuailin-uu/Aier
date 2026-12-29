use super::*;
use serde_json::json;

fn options(value: serde_json::Value) -> AppResult<KnowledgeSearchOptions> {
    serde_json::from_value::<KnowledgeSearchOptions>(value)
        .unwrap()
        .resolved()
}

#[test]
fn search_options_preserve_explicit_values_and_require_a_consistent_candidate_pool() {
    let request: KnowledgeSelection =
        serde_json::from_value(json!({"scope":{"kind":"all"},"options":{}})).unwrap();
    assert_eq!(serde_json::to_value(&request.options).unwrap(), json!({}));
    let defaults = request.options.resolved().unwrap();
    assert_eq!(defaults.mode, Some(KnowledgeSearchMode::Hybrid));
    assert_eq!(
        (defaults.candidate_count, defaults.top_k),
        (Some(20), Some(5))
    );
    assert_eq!(defaults.weight(), 0.7);
    assert_eq!(defaults.threshold, None);
    let explicit = options(json!({"candidateCount":2,"threshold":0,"vectorWeight":0,
        "rerank":false,"rerankCount":96,"rerankThreshold":0.5,"deduplicate":false,"neighborCount":0})).unwrap();
    assert_eq!(explicit.top_k, Some(2));
    assert_eq!(explicit.weight(), 0.0);
    assert_eq!(explicit.threshold, Some(0.0));
    assert_eq!(explicit.deduplicate, Some(false));
    assert_eq!(explicit.rerank_count, None);
    assert_eq!(explicit.rerank_threshold, None);
    assert_eq!(
        options(json!({"rerank":false,"rerankCount":96}))
            .unwrap()
            .candidate_count,
        Some(20)
    );
    assert_eq!(
        options(json!({"topK":31})).unwrap().candidate_count,
        Some(31)
    );
    assert_eq!(
        options(json!({"rerank":true,"rerankCount":31}))
            .unwrap()
            .candidate_count,
        Some(31)
    );
    for invalid in [
        json!({"topK":0}),
        json!({"topK":7,"candidateCount":6}),
        json!({"rerank":true,"rerankCount":4,"candidateCount":3}),
        json!({"candidateCount":0}),
        json!({"threshold":1.01}),
        json!({"vectorWeight":-1}),
    ] {
        assert!(options(invalid).is_err());
    }
    assert!(
        serde_json::from_value::<KnowledgeSelection>(
            json!({"scope":{"kind":"selected","ids":["a"]},"options":{},"query":"unauthorized"})
        )
        .is_err()
    );
    assert!(serde_json::from_value::<KnowledgeSearchOptions>(json!({"mode":"unknown"})).is_err());
}

fn hits(name: &str, scores: &[f64]) -> Vec<KnowledgeHit> {
    let source = "🚆调度\n巡检记录\n巡检记录\n业务调整\n";
    let doc = DocumentVersion {
        relative_path: String::new(),
        tags: Vec::new(),
        id: name.into(),
        name: name.into(),
        updated_at: "v1".into(),
        chunk_count: 4,
    };
    let mut offset = 0;
    let ranges = source
        .split_inclusive('\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            start..offset
        })
        .collect::<Vec<_>>();
    ranking::rank_document(
        "kb",
        &doc,
        source,
        &ranges,
        scores,
        &ranking::LexicalQuery::new("巡检记录"),
        if scores.is_empty() { 0.0 } else { 1.0 },
    )
    .unwrap()
}

#[test]
fn identical_quotes_have_distinct_utf16_locations_and_unrelated_keywords_do_not_match() {
    let raw = hits("手册", &[]);
    assert_eq!(raw.len(), 2);
    assert_eq!(raw[0].text, "巡检记录\n");
    assert_eq!(
        (raw[0].start_offset, raw[0].end_offset),
        (Some(5), Some(10))
    );
    assert_eq!(
        (raw[1].start_offset, raw[1].end_offset),
        (Some(10), Some(15))
    );
}

#[test]
fn different_embedding_spaces_are_interleaved_by_rank_not_raw_score() {
    let a = hits("A", &[0.32, 0.20, 0.15, 0.10]);
    let b = hits("B", &[0.98, 0.97, 0.96, 0.95]);
    let merged = ranking::merge([a, b], 4);
    let names = merged
        .iter()
        .map(|hit| hit.document_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["A", "B", "A", "B"]);
}

fn receipt() -> KnowledgeReceipt {
    let selection = KnowledgeSelection {
        scope: KnowledgeScope::Selected {
            ids: vec!["kb".into()],
        },
        options: serde_json::from_value(
            json!({"topK":2,"rerank":true,"rerankThreshold":0.5,"threshold":0.3}),
        )
        .unwrap(),
    };
    let prepared = PreparedKnowledgeSearch {
        all_libraries: false,
        effective: selection.options.resolved().unwrap(),
        selection,
        libraries: vec![],
        snapshots: vec![],
        rerank_revision: None,
    };
    let mut receipt = KnowledgeReceipt::empty(&prepared, "巡检");
    let mut raw = hits("手册", &[0.93, 0.82, 0.81, 0.13]);
    ranking::keep_candidates(&mut raw, 4);
    receipt.hits = ranking::merge([raw], 4);
    receipt
}

#[test]
fn deduplication_and_rerank_keep_initial_rank_and_cite_only_supported_results() {
    let mut receipt = receipt();
    let mut selected = ranking::shortlist(&mut receipt);
    assert_eq!(receipt.filtered_count, Some(3));
    assert_eq!(receipt.deduplicated_count, 2);
    let results =
        json!({"results":[{"index":1,"relevance_score":0.92},{"index":0,"relevance_score":0.1}]});
    ranking::apply_rerank(&mut receipt, &mut selected, &results).unwrap();
    let selected = ranking::evidence(&receipt, selected);
    ranking::cite(&mut receipt, selected);
    assert_eq!(receipt.evidence_count, Some(1));
    assert_eq!(receipt.hits[1].rank, 2);
    assert_eq!(receipt.hits[1].rerank_rank, Some(1));
    assert_eq!(receipt.hits[1].citation, Some(1));
    assert!(
        receipt
            .hits
            .iter()
            .filter(|h| h.chunk_index != 1)
            .all(|h| h.citation.is_none())
    );
}

#[test]
fn incomplete_or_duplicated_rerank_rows_cannot_be_accepted_as_a_complete_response() {
    for response in [
        json!({"results":[{"index":0,"score":0.9}]}),
        json!({"results":[{"index":0,"score":0.9},{"index":0,"score":0.8}]}),
        json!({"results":[{"index":1,"score":0.9},{"index":2,"score":0.8}]}),
    ] {
        let mut receipt = receipt();
        let mut selected = ranking::shortlist(&mut receipt);
        assert_eq!(
            ranking::apply_rerank(&mut receipt, &mut selected, &response)
                .unwrap_err()
                .code,
            "knowledge.document.rerank_response"
        );
    }
}

#[test]
fn conflicting_all_and_ids_cannot_broaden_an_empty_scope() {
    for scope in [
        json!({"kind":"all","ids":[]}),
        json!({"kind":"selected","ids":["a"],"all":true}),
    ] {
        assert!(
            serde_json::from_value::<KnowledgeSelection>(json!({"scope":scope,"options":{}}))
                .is_err()
        );
    }
    let valid = serde_json::from_value::<KnowledgeScope>(json!({"kind":"all"})).unwrap();
    assert_eq!(valid, KnowledgeScope::All {});
}

#[test]
fn generated_chunk_ordinals_are_not_index_terms() {
    let doc = DocumentVersion {
        relative_path: String::new(),
        tags: Vec::new(),
        id: "d".into(),
        name: "手册".into(),
        updated_at: "v1".into(),
        chunk_count: 1,
    };
    let source = "交通";
    let ranges = std::iter::once(0..source.len()).collect::<Vec<_>>();
    let hits = ranking::rank_document(
        "kb",
        &doc,
        source,
        &ranges,
        &[],
        &ranking::LexicalQuery::new("片段 1"),
        0.0,
    )
    .unwrap();
    assert!(hits.is_empty());
}

#[test]
fn full_document_neighbor_windows_are_emitted_once_when_deduplication_is_enabled() {
    let mut receipt = receipt();
    let mut selected = vec![1, 0, 2, 3];
    let sizes = HashMap::from([("手册", 4)]);
    ranking::deduplicate_windows(&mut receipt, &mut selected, usize::MAX, &sizes).unwrap();
    assert_eq!(selected, [1]);
    assert_eq!(receipt.warnings.len(), 1);
}

#[test]
fn evidence_offsets_cannot_split_surrogate_pairs_or_point_past_the_document() {
    let text = "简😀繁";
    assert!(valid_evidence_offsets(text, 0, 1));
    assert!(valid_evidence_offsets(text, 1, 3));
    assert!(valid_evidence_offsets(text, 0, 4));
    for (start, end) in [(1, 2), (2, 3), (3, 3), (0, 5), (4, 0)] {
        assert!(!valid_evidence_offsets(text, start, end));
    }
}

#[test]
fn adaptive_respects_explicit_zero_and_parent_origins() {
    let mut config = KnowledgeSearchOptions::default();
    assert_eq!(config.window(false), None);
    assert_eq!(config.window(true), Some(Window::Parent));
    config.adaptive = Some(true);
    assert_eq!(config.window(false), Some(Window::Sentence));
    assert_eq!(config.window(true), Some(Window::Parent));
    config.neighbor_count = Some(0);
    assert_eq!(config.window(true), None);
    assert_eq!(config.window(false), None);
    config.neighbor_count = Some(1);
    assert_eq!(config.window(true), Some(Window::Neighbors(1)));
    let source = "🚗ABCDE";
    let children = [4..6, 5..7, 6..8, 8..9];
    let parents = [4..7, 4..7, 6..9, 6..9];
    assert_eq!(
        Window::Parent
            .range(source, 1, &children, &parents)
            .unwrap(),
        4..7
    );
    assert_eq!(
        Window::Neighbors(1)
            .range(source, 1, &children, &parents)
            .unwrap(),
        4..8
    );
    assert!(
        Window::Parent
            .range(source, 1, &children, &[4..7, 6..9])
            .is_err()
    );
}

#[test]
fn dynamic_evidence_keeps_other_subjects_and_missing_terms_but_not_noise() {
    let mut row = receipt();
    row.query = "状态码和回调地址".into();
    let mut input = hits("手册", &[0.95, 0.48, 0.46, 0.41]);
    for (hit, text) in
        input
            .iter_mut()
            .zip(["状态码定义", "无关信息", "回调地址示例", "另一个对象"])
    {
        hit.text = text.into();
    }
    input[3].document_name = "状态码指南".into();
    row.hits = ranking::merge([input], 4);
    for (options, expected) in [
        (json!({"adaptive":true}), vec![0, 2, 3]),
        (json!({"adaptive":false}), vec![0, 1, 2, 3]),
        (json!({}), vec![0, 1, 2, 3]),
        (json!({"adaptive":true, "topK":2}), vec![0, 1]),
    ] {
        row.selection.options = serde_json::from_value(options).unwrap();
        row.effective = row.selection.options.resolved().unwrap();
        let mut actual = row.clone();
        let chosen = ranking::evidence(&actual, vec![0, 1, 2, 3]);
        ranking::cite(&mut actual, chosen);
        assert_eq!(
            actual
                .hits
                .iter()
                .enumerate()
                .filter(|(_, h)| h.citation.is_some())
                .map(|(i, _)| i)
                .collect::<Vec<_>>(),
            expected
        );
    }
}

fn article(id: &str) -> DocumentVersion {
    DocumentVersion {
        id: id.to_owned(),
        name: "资料.md".into(),
        updated_at: "2025-05-01".into(),
        relative_path: "手册/资料.md".into(),
        tags: vec!["巡检".into()],
        chunk_count: 1,
    }
}

#[test]
fn filters_use_typed_metadata_and_only_an_explicit_quoted_prefix() {
    let doc = article("a");
    let source = "\u{feff}---\r\nauthor: 陈立\r\nversion: v2\r\ndate: 2024-02-29\r\nsource: 季刊\r\ntags: [风电, '沿海']\r\n---\r\n标签：库存";
    let fields = metadata::Metadata::read(&doc, source);
    let (text, filters) = metadata::Filters::parse(
        "作者为“陈立”的资料中，标签是“巡检”的文档中，日期:\"2024-02-29\" 版本:「v2」 来源:“季刊” 标签:“沿海” 叶片多长？", true
    ).unwrap();
    assert_eq!(text, "叶片多长？");
    assert!(filters.accepts(&fields));
    assert!(!filters.accepts(&metadata::Metadata::read(&doc, "author: 陈立")));
    for input in [
        "标签是“库存”的资料中，叶片多长？",
        "日期:“2025-05-01” 叶片多长？",
        "作者:“陈” 长度",
    ] {
        assert!(
            !metadata::Filters::parse(input, true)
                .unwrap()
                .1
                .accepts(&fields)
        );
    }
    let prose = "作者是“陈立”吗？";
    assert!(metadata::Filters::parse(prose, true).unwrap().1.is_empty());
    let raw = "标签:“巡检” 打开";
    let (original, disabled) = metadata::Filters::parse(raw, false).unwrap();
    assert_eq!(original, raw);
    assert!(disabled.is_empty());
}

#[test]
fn invalid_metadata_filters_never_expand_the_search() {
    for bad in [
        "日期:“2025-02-29” 检查",
        "标签:\"\" 测试",
        "版本:“未闭合",
        "作者:“张三”",
        "库:“越权” 解释",
    ] {
        assert!(metadata::Filters::parse(bad, true).is_err(), "{bad}");
    }
    let doc = article("x");
    let (_, filter) = metadata::Filters::parse("作者:“张三” 解释", true).unwrap();
    for bad in [
        "# 普通正文\nauthor: 张三",
        "---\nauthor: 张三",
        "---\nmeta:\n  author: 张三\n---",
    ] {
        assert!(!filter.accepts(&metadata::Metadata::read(&doc, bad)));
    }
}

fn indexed(terms: &bm25::Terms, id: &str, text: &str, route: Option<&str>) -> bm25::Document {
    let offsets = std::iter::once(0..text.len()).collect();
    bm25::Document::scan(terms, "lib".into(), article(id), route, text, offsets).unwrap()
}

#[test]
fn bm25_counts_eligible_chunks_and_matches_metadata_and_chinese_pairs() {
    let terms = bm25::Terms::new("长江");
    let docs = [("a", "江水长"), ("b", "长江水"), ("c", "长江水长江水")]
        .into_iter()
        .map(|(id, body)| indexed(&terms, id, body, None))
        .collect();
    let chosen = bm25::select(docs, &terms, 0.0, 2);
    assert_eq!(chosen.len(), 2);
    assert!(chosen.iter().all(|s| s.doc.id != "a"));
    for word in ["巡检", "手册", "资料", "季度", "北方", "T502"] {
        let q = bm25::Terms::new(word);
        let body = "---\ntitle: 季度\n---\nT502";
        let doc = indexed(&q, "a", body, Some("北方"));
        let chosen = bm25::select(vec![doc], &q, 0.0, 1);
        let hits = chosen.into_iter().next().unwrap().resolve(body).unwrap();
        assert_eq!(hits[0].text, body);
        assert!((0.0..=1.0).contains(&hits[0].score));
    }
    let miss = bm25::Terms::new("南方");
    let doc = indexed(&miss, "a", "本地", None);
    assert!(bm25::select(vec![doc], &miss, 0.0, 5).is_empty());
}

#[test]
fn independent_candidate_arms_then_explicit_weight_and_deterministic_ties() {
    let terms = bm25::Terms::new("E417");
    let find = |weight: f64| {
        let docs = [("z", "E417", 0.0), ("b", "E419", 0.9), ("a", "E420", 0.9)]
            .into_iter()
            .map(|(id, body, cosine)| {
                indexed(&terms, id, body, None)
                    .with_vectors(vec![cosine], weight)
                    .unwrap()
            })
            .collect();
        let mut chosen = bm25::select(docs, &terms, weight, 1);
        assert_eq!(chosen.len(), 1);
        chosen.pop().unwrap()
    };
    let best = find(0.2);
    assert_eq!(best.doc.id, "z");
    assert!((best.resolve("E417").unwrap()[0].score - 0.8).abs() < 1e-10);
    let semantic = find(0.8);
    assert_eq!(semantic.doc.id, "a");
    assert!((semantic.resolve("E420").unwrap()[0].score - 0.72).abs() < 1e-10);
    let body = "E417";
    let indexed = indexed(&terms, "same", body, None)
        .with_vectors(vec![0.9], 0.7)
        .unwrap();
    let chosen = bm25::select(vec![indexed], &terms, 0.7, 2);
    assert_eq!(chosen.len(), 1);
}

#[test]
fn bm25_rehydrates_the_selected_original_chunk_and_rejects_bad_bounds() {
    let terms = bm25::Terms::new("C012");
    let mut doc = article("d");
    doc.chunk_count = 2;
    let source = "🌉站点。C012 维修";
    let start = source.find("C012").unwrap();
    let offsets = vec![0..start, start..source.len()];
    let indexed =
        bm25::Document::scan(&terms, "lib".into(), doc.clone(), None, source, offsets).unwrap();
    let hit = bm25::select(vec![indexed], &terms, 0.0, 1)
        .pop()
        .unwrap()
        .resolve(source)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(hit.chunk_index, 1);
    assert_eq!(hit.start_offset, Some(5));
    assert_eq!(hit.text, "C012 维修");
    assert!(
        bm25::Document::scan(
            &terms,
            "lib".into(),
            doc,
            None,
            source,
            vec![0..1, 1..source.len()]
        )
        .is_err()
    );
}

#[test]
fn older_checkpoints_work_without_new_fields_or_new_scope() {
    let old = json!({
        "selection": {"scope":{"kind":"selected","ids":["one"]}, "options":{}},
        "libraries": [],"effective":{},"snapshots":[],"rerankRevision":null
    });
    let prepared: PreparedKnowledgeSearch = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(prepared).unwrap(), old);
    let old = json!({"id":"a","name":"手册","updatedAt":"v1","chunkCount":1});
    let doc: DocumentVersion = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(doc).unwrap(), old);
}

#[test]
fn bm25_prefers_rare_terms_and_matched_short_passages() {
    let q = bm25::Terms::new("guide processor");
    let docs = [
        ("a", "guide"),
        ("b", "guide guide"),
        ("c", "processor"),
        ("d", "guide"),
    ]
    .into_iter()
    .map(|(id, text)| indexed(&q, id, text, None))
    .collect();
    let best = bm25::select(docs, &q, 0.0, 1).pop().unwrap();
    assert_eq!(best.doc.id, "c");
    let q = bm25::Terms::new("guide");
    let docs = [("a", "guide other terms"), ("b", "guide")]
        .into_iter()
        .map(|(id, text)| indexed(&q, id, text, None))
        .collect();
    let best = bm25::select(docs, &q, 0.0, 1).pop().unwrap();
    assert_eq!(best.doc.id, "b");
}

#[test]
fn an_exact_dotted_version_or_error_code_beats_scattered_parts() {
    for (id, scattered) in [("AB-507", "AB 507"), ("v2.4.8", "v2 4 8")] {
        let q = bm25::Terms::new(id);
        let docs = vec![
            indexed(&q, "a", scattered, None),
            indexed(&q, "z", id, None),
        ];
        let best = bm25::select(docs, &q, 0.0, 1).pop().unwrap();
        assert_eq!(best.doc.id, "z");
    }
}

#[test]
fn soft_routing_changes_ties_without_dropping_the_other_space() {
    let a = hits("A", &[0.9, 0.8, 0.7, 0.6]);
    let mut b = hits("B", &[0.5, 0.4, 0.3, 0.2]);
    for hit in &mut b {
        hit.knowledge_base_id = "wind".into();
    }
    let query = ranking::LexicalQuery::new("风力发电");
    let priority = HashMap::from([("kb", query.score("潮汐")), ("wind", query.score("风力"))]);
    let merged = ranking::merge_routed([a, b], 4, &priority);
    let names = merged
        .iter()
        .map(|hit| hit.document_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["B", "A", "B", "A"]);
}
