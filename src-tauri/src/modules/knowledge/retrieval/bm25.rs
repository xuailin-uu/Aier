use super::{AppResult, DocumentVersion, KnowledgeHit, metadata::Metadata, ranking, stale};
use crate::modules::knowledge::chunks::Markdown;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

const K1: f64 = 1.2;
const B: f64 = 0.75;

fn terms(text: &str, mut emit: impl FnMut(&str, u32)) {
    ranking::terms(text, &mut emit);
    let separators = ['-', '_', '.'];
    for word in text.split(|c: char| !c.is_ascii_alphanumeric() && !separators.contains(&c)) {
        let code = word.trim_matches(separators);
        if code.contains(separators) && code.bytes().any(|b| b.is_ascii_digit()) {
            emit(code, 4);
        }
    }
}

pub(super) struct Terms {
    ids: HashMap<String, usize>,
    weights: Vec<f64>,
}

impl Terms {
    pub(super) fn new(query: &str) -> Self {
        let mut ids = HashMap::new();
        let mut weights = Vec::new();
        terms(&query.to_lowercase(), |token, weight| {
            if !ids.contains_key(token) {
                ids.insert(token.to_owned(), weights.len());
                weights.push(f64::from(weight));
            }
        });
        Self { ids, weights }
    }

    fn count(&self, text: &str, lengths: &mut usize, frequencies: &mut HashMap<usize, u32>) {
        terms(&text.to_lowercase(), |token, _| {
            *lengths += 1;
            if let Some(&term) = self.ids.get(token) {
                *frequencies.entry(term).or_default() += 1;
            }
        });
    }
}

#[derive(Default)]
struct Postings {
    common: u32,
    rows: Vec<(u32, u32)>,
}

pub(super) struct Document {
    base: String,
    doc: DocumentVersion,
    ranges: Vec<Range<usize>>,
    lengths: Vec<usize>,
    inverted: BTreeMap<usize, Postings>,
    vectors: Vec<f64>,
    matches: usize,
}

impl Document {
    pub(super) fn scan(
        query: &Terms,
        base: String,
        doc: DocumentVersion,
        route: Option<&str>,
        source: &str,
        ranges: Vec<Range<usize>>,
    ) -> AppResult<Self> {
        if ranges.len() != doc.chunk_count as usize {
            return Err(stale());
        }
        let mut counts = HashMap::new();
        let mut shared = 0;
        Metadata::read(&doc, source)
            .terms(&doc, |value| query.count(value, &mut shared, &mut counts));
        if let Some(name) = route {
            query.count(name, &mut shared, &mut counts);
        }
        let mut inverted = BTreeMap::<usize, Postings>::new();
        for (term, tf) in counts.drain() {
            inverted.entry(term).or_default().common = tf;
        }
        let shared_match = !inverted.is_empty();
        let mut matches = 0;
        let mut lengths = Vec::with_capacity(ranges.len());
        let outline = Markdown::scan(source);
        for (index, range) in ranges.iter().enumerate() {
            let text = source.get(range.clone()).ok_or_else(stale)?;
            if text.is_empty() || (index > 0 && ranges[index - 1].start > range.start) {
                return Err(stale());
            }
            let mut length = shared;
            query.count(
                &outline.heading(range.start, range.end),
                &mut length,
                &mut counts,
            );
            query.count(text, &mut length, &mut counts);
            lengths.push(length);
            if shared_match || !counts.is_empty() {
                matches += 1;
            }
            for (term, tf) in counts.drain() {
                inverted
                    .entry(term)
                    .or_default()
                    .rows
                    .push((index as u32, tf));
            }
        }
        Ok(Self {
            base,
            doc,
            ranges,
            lengths,
            inverted,
            vectors: Vec::new(),
            matches,
        })
    }

    pub(super) fn with_vectors(mut self, vectors: Vec<f64>, weight: f64) -> AppResult<Self> {
        if weight > 0.0 && vectors.len() != self.lengths.len() {
            return Err(stale());
        }
        self.vectors = vectors;
        Ok(self)
    }

    pub(super) fn fetched(&self) -> usize {
        self.matches.max(self.vectors.len())
    }

    pub(super) fn id(&self) -> &str {
        &self.doc.id
    }

    fn scores(&self, idf: &[f64], avg: f64) -> Vec<f64> {
        let mut scores = vec![0.0; self.lengths.len()];
        for (&term, postings) in &self.inverted {
            let mut add = |chunk: usize, frequency: u32| {
                let tf = f64::from(frequency) + f64::from(postings.common);
                let norm = 1.0 - B + B * self.lengths[chunk] as f64 / avg;
                scores[chunk] += idf[term] * tf * (K1 + 1.0) / (tf + K1 * norm);
            };
            if postings.common == 0 {
                for &(chunk, tf) in &postings.rows {
                    add(chunk as usize, tf);
                }
            } else {
                let mut rows = postings.rows.iter().copied().peekable();
                for index in 0..self.lengths.len() {
                    let tf = rows
                        .next_if(|(i, _)| *i as usize == index)
                        .map_or(0, |(_, tf)| tf);
                    add(index, tf);
                }
            }
        }
        scores
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    document: usize,
    chunk: usize,
    lexical: f64,
    vector: f64,
}

fn top(
    docs: &[Document],
    candidates: &mut Vec<Candidate>,
    n: usize,
    score: impl Fn(Candidate) -> f64,
) {
    if candidates.len() > n {
        candidates.select_nth_unstable_by(n, |&a, &b| {
            let left = &docs[a.document];
            let right = &docs[b.document];
            score(b)
                .total_cmp(&score(a))
                .then_with(|| left.doc.name.cmp(&right.doc.name))
                .then_with(|| a.chunk.cmp(&b.chunk))
                .then_with(|| left.doc.id.cmp(&right.doc.id))
                .then_with(|| left.base.cmp(&right.base))
        });
        candidates.truncate(n);
    }
}

pub(super) struct Selection {
    pub(super) base: String,
    pub(super) doc: DocumentVersion,
    ranges: Vec<Range<usize>>,
    scores: HashMap<usize, f64>,
}

impl Selection {
    pub(super) fn resolve(self, text: &str) -> AppResult<Vec<KnowledgeHit>> {
        ranking::read_hits(&self.base, &self.doc, text, &self.ranges, |i, _, _| {
            self.scores.get(&i).copied()
        })
    }
}

pub(super) fn select(docs: Vec<Document>, query: &Terms, weight: f64, n: usize) -> Vec<Selection> {
    let mut chunks = 0;
    let mut length = 0;
    let mut df = vec![0; query.weights.len()];
    for doc in &docs {
        chunks += doc.lengths.len();
        length += doc.lengths.iter().sum::<usize>();
        for (&id, postings) in &doc.inverted {
            df[id] += if postings.common > 0 {
                doc.lengths.len()
            } else {
                postings.rows.len()
            };
        }
    }
    let average = (length as f64 / chunks.max(1) as f64).max(1.0);
    let idf = df
        .iter()
        .zip(&query.weights)
        .map(|(&count, importance)| {
            importance * (((chunks - count) as f64 + 0.5) / (count as f64 + 0.5)).ln_1p()
        })
        .collect::<Vec<_>>();
    let mut scale = idf.iter().sum::<f64>().max(f64::EPSILON);
    let mut lexical = Vec::new();
    let mut semantic = Vec::new();
    for (document, doc) in docs.iter().enumerate() {
        for (chunk, score) in doc.scores(&idf, average).into_iter().enumerate() {
            let candidate = Candidate {
                document,
                chunk,
                lexical: score,
                vector: doc.vectors.get(chunk).copied().unwrap_or_default(),
            };
            if score > 0.0 {
                scale = scale.max(score);
                lexical.push(candidate);
            }
            if weight > 0.0 {
                semantic.push(candidate);
            }
        }
        top(&docs, &mut lexical, n, |c| c.lexical);
        top(&docs, &mut semantic, n, |c| c.vector);
    }
    let fused = |c: Candidate| weight * c.vector + (1.0 - weight) * (c.lexical / scale);
    lexical.append(&mut semantic);
    lexical.sort_unstable_by_key(|c| (c.document, c.chunk));
    lexical.dedup_by_key(|c| (c.document, c.chunk));
    top(&docs, &mut lexical, n, fused);
    let mut by_document = HashMap::<usize, HashMap<usize, f64>>::new();
    for c in lexical {
        by_document
            .entry(c.document)
            .or_default()
            .insert(c.chunk, fused(c));
    }
    docs.into_iter()
        .enumerate()
        .filter_map(|(index, doc)| {
            let scores = by_document.remove(&index)?;
            Some(Selection {
                base: doc.base,
                doc: doc.doc,
                ranges: doc.ranges,
                scores,
            })
        })
        .collect()
}
