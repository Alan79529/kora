use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

use rusqlite::types::ValueRef;
use rusqlite::{params, Connection};

use crate::embedder::Embedder;
use crate::tokenizer::{is_cjk_han, tokenize_for_fts};
use crate::{build_fts_query, KoraResult};

const RRF_K: f64 = 60.0;
const SNIPPET_CHARS: usize = 220;

/// Which retrieval channels contribute to the fused ranking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    #[default]
    Hybrid,
    Bm25,
    Vector,
}

/// A hybrid search request.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SearchQuery {
    pub query: String,
    pub space: Option<String>,
    pub mode: SearchMode,
    pub limit: usize,
    pub dedup_by_doc: bool,
}

impl SearchQuery {
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            space: None,
            mode: SearchMode::Hybrid,
            limit: 10,
            dedup_by_doc: true,
        }
    }
}

/// One retrieved chunk after reciprocal-rank fusion.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SearchHit {
    pub doc_id: String,
    pub title: String,
    pub space: String,
    pub chunk_index: i64,
    pub heading: String,
    pub snippet: String,
    pub score: f64,
    pub bm25_rank: Option<usize>,
    pub vector_rank: Option<usize>,
    pub tags: Vec<String>,
}

/// Fuse FTS5 BM25 and local cosine similarity with reciprocal rank fusion (`k = 60`).
pub fn hybrid_search(
    conn: &Connection,
    embedder: &dyn Embedder,
    query: &SearchQuery,
) -> KoraResult<Vec<SearchHit>> {
    let query_vector = if query.limit == 0
        || query.query.trim().is_empty()
        || matches!(query.mode, SearchMode::Bm25)
    {
        Vec::new()
    } else {
        embedder.embed(&query.query)
    };
    hybrid_search_with_vector(conn, query, &query_vector, embedder.model_name())
}

/// Rank with a precomputed query vector so callers can embed outside a DB lock.
pub(crate) fn hybrid_search_with_vector(
    conn: &Connection,
    query: &SearchQuery,
    query_vector: &[f32],
    model: &str,
) -> KoraResult<Vec<SearchHit>> {
    if query.limit == 0 || query.query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let tx = conn.unchecked_transaction()?;
    let hits = search_tx(&tx, query, query_vector, model)?;
    tx.commit()?;
    Ok(hits)
}

struct Candidate {
    chunk_id: i64,
    doc_id: String,
    bm25_rank: Option<usize>,
    vector_rank: Option<usize>,
    score: f64,
}

fn search_tx(
    conn: &Connection,
    query: &SearchQuery,
    query_vector: &[f32],
    model: &str,
) -> KoraResult<Vec<SearchHit>> {
    let (bm25_weight, vector_weight) = channel_weights(query.mode);
    let pool = i64::try_from(query.limit.saturating_mul(4).max(40)).unwrap_or(i64::MAX);
    let mut merged: HashMap<i64, Candidate> = HashMap::new();
    if bm25_weight > 0.0 {
        for (chunk_id, doc_id, rank) in
            bm25_channel(conn, &query.query, query.space.as_deref(), pool)?
        {
            merged.insert(
                chunk_id,
                Candidate {
                    chunk_id,
                    doc_id,
                    bm25_rank: Some(rank),
                    vector_rank: None,
                    score: 0.0,
                },
            );
        }
    }
    if vector_weight > 0.0 {
        for (chunk_id, doc_id, rank) in
            vector_channel(conn, query_vector, model, query.space.as_deref(), pool)?
        {
            merged
                .entry(chunk_id)
                .and_modify(|candidate| candidate.vector_rank = Some(rank))
                .or_insert(Candidate {
                    chunk_id,
                    doc_id,
                    bm25_rank: None,
                    vector_rank: Some(rank),
                    score: 0.0,
                });
        }
    }
    let mut ranked: Vec<Candidate> = merged
        .into_values()
        .map(|mut candidate| {
            candidate.score = rrf_score(
                candidate.bm25_rank,
                candidate.vector_rank,
                bm25_weight,
                vector_weight,
            );
            candidate
        })
        .filter(|candidate| candidate.score > 0.0)
        .collect();
    for candidate in &mut ranked {
        candidate.score += heading_title_tag_boost(conn, candidate.chunk_id, &query.query)?;
    }
    ranked.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.doc_id.cmp(&right.doc_id))
            .then_with(|| left.chunk_id.cmp(&right.chunk_id))
    });
    let selected = select_hits(&ranked, query.dedup_by_doc, query.limit);
    let mut hits = Vec::with_capacity(selected.len());
    for candidate in selected {
        if let Some(hit) = load_hit(conn, candidate, &query.query)? {
            hits.push(hit);
        }
    }
    Ok(hits)
}

fn channel_weights(mode: SearchMode) -> (f64, f64) {
    match mode {
        SearchMode::Hybrid => (0.5, 0.5),
        SearchMode::Bm25 => (1.0, 0.0),
        SearchMode::Vector => (0.0, 1.0),
    }
}

const HEADING_TITLE_BOOST: f64 = 0.008;
const TAG_BOOST: f64 = 0.004;

fn heading_title_tag_boost(conn: &Connection, chunk_id: i64, query: &str) -> KoraResult<f64> {
    let mut stmt = conn.prepare(
        "SELECT d.title, c.heading, d.tags_json
         FROM chunks c
         JOIN documents d ON d.id = c.doc_id
         WHERE c.id = ?1",
    )?;
    let mut rows = stmt.query(params![chunk_id])?;
    let Some(row) = rows.next()? else {
        return Ok(0.0);
    };
    let title: String = row.get(0)?;
    let heading: String = row.get(1)?;
    let tags_json: String = row.get(2)?;
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let mut boost = 0.0;
    if field_matches_query(&title, query) || field_matches_query(&heading, query) {
        boost += HEADING_TITLE_BOOST;
    }
    if tags.iter().any(|tag| field_matches_query(tag, query)) {
        boost += TAG_BOOST;
    }
    Ok(boost)
}

fn field_matches_query(field: &str, query: &str) -> bool {
    let field_lower = field.to_lowercase();
    let query_lower = query.trim().to_lowercase();
    if query_lower.is_empty() || field_lower.is_empty() {
        return false;
    }
    if field_lower.contains(&query_lower) {
        return true;
    }
    tokenize_for_fts(query)
        .split_whitespace()
        .any(|token| token.chars().count() >= 2 && field_lower.contains(&token.to_lowercase()))
}

/// Which collections [`unified_find`] should populate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindScope {
    #[default]
    All,
    Notes,
    Memories,
}

/// Unified notes + memories + graph lookup.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UnifiedFindQuery {
    pub query: Option<String>,
    pub scope: FindScope,
    pub space: Option<String>,
    pub related_to: Option<String>,
    pub limit: usize,
}

impl Default for UnifiedFindQuery {
    fn default() -> Self {
        Self {
            query: None,
            scope: FindScope::All,
            space: None,
            related_to: None,
            limit: 8,
        }
    }
}

/// Combined retrieval payload for Spotlight-style find.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UnifiedFindResult {
    pub notes: Vec<SearchHit>,
    pub recent_notes: Vec<crate::vault::NoteRecord>,
    pub memories: Vec<crate::memory::MemoryHit>,
    pub related_entities: Vec<crate::graph::GraphNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_decision: Option<crate::gate::GateDecision>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gate_abstained: bool,
}

fn rrf_score(
    bm25_rank: Option<usize>,
    vector_rank: Option<usize>,
    bm25_weight: f64,
    vector_weight: f64,
) -> f64 {
    let mut score = 0.0;
    if bm25_weight > 0.0 {
        if let Some(rank) = bm25_rank {
            score += bm25_weight / (RRF_K + rank as f64);
        }
    }
    if vector_weight > 0.0 {
        if let Some(rank) = vector_rank {
            score += vector_weight / (RRF_K + rank as f64);
        }
    }
    score
}

fn select_hits(ranked: &[Candidate], dedup_by_doc: bool, limit: usize) -> Vec<&Candidate> {
    let mut seen = HashSet::new();
    let mut selected = Vec::new();
    for candidate in ranked {
        if dedup_by_doc && !seen.insert(candidate.doc_id.clone()) {
            continue;
        }
        selected.push(candidate);
        if selected.len() == limit {
            break;
        }
    }
    selected
}

fn bm25_channel(
    conn: &Connection,
    raw_query: &str,
    space: Option<&str>,
    pool: i64,
) -> KoraResult<Vec<(i64, String, usize)>> {
    let fts_query = build_fts_query(raw_query);
    if fts_query.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT chunk_id, doc_id
         FROM chunks_fts
         WHERE chunks_fts MATCH ?1 AND (?2 IS NULL OR space = ?2)
         ORDER BY bm25(chunks_fts)
         LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![fts_query, space, pool], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for (offset, row) in rows.enumerate() {
        let (chunk_id, doc_id) = row?;
        out.push((chunk_id, doc_id, offset + 1));
    }
    Ok(out)
}

fn vector_channel(
    conn: &Connection,
    query_vector: &[f32],
    model: &str,
    space: Option<&str>,
    pool: i64,
) -> KoraResult<Vec<(i64, String, usize)>> {
    let cap = usize::try_from(pool).unwrap_or(usize::MAX);
    if cap == 0 || query_vector.is_empty() {
        return Ok(Vec::new());
    }
    let expected_bytes = query_vector.len().saturating_mul(4);
    let mut stmt = conn.prepare(
        "SELECT c.id, c.doc_id, v.vector
         FROM chunk_vectors v
         JOIN chunks c ON c.id = v.chunk_id
         JOIN documents d ON d.id = c.doc_id
         WHERE v.model = ?1 AND (?2 IS NULL OR d.space = ?2)",
    )?;
    let mut rows = stmt.query(params![model, space])?;
    let mut heap = BinaryHeap::new();
    while let Some(row) = rows.next()? {
        let chunk_id: i64 = row.get(0)?;
        let blob = match row.get_ref(2)? {
            ValueRef::Blob(bytes) => bytes,
            _ => continue,
        };
        // Pending 0-byte (and other width-mismatched) vectors score as cosine 0
        // and are omitted from the vector top-k. FTS5 BM25 still matches them.
        if blob.is_empty() || blob.len() != expected_bytes {
            continue;
        }
        let similarity = cosine_from_le_blob(query_vector, blob);
        if !similarity.is_finite() {
            continue;
        }
        if heap.len() < cap
            || heap
                .peek()
                .is_some_and(|worst| vector_beats(similarity, chunk_id, worst))
        {
            if heap.len() == cap {
                heap.pop();
            }
            heap.push(RankedVector {
                similarity,
                chunk_id,
                doc_id: row.get(1)?,
            });
        }
    }
    let mut scored: Vec<RankedVector> = heap.into_vec();
    scored.sort_by(|left, right| {
        right
            .similarity
            .total_cmp(&left.similarity)
            .then_with(|| left.chunk_id.cmp(&right.chunk_id))
    });
    Ok(scored
        .into_iter()
        .enumerate()
        .map(|(offset, item)| (item.chunk_id, item.doc_id, offset + 1))
        .collect())
}

/// Cosine similarity against a little-endian `f32` blob without allocating a `Vec<f32>`.
fn cosine_from_le_blob(query: &[f32], blob: &[u8]) -> f32 {
    if query.is_empty() || blob.len() != query.len().saturating_mul(4) {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut query_norm = 0.0f32;
    let mut blob_norm = 0.0f32;
    for (lhs, chunk) in query.iter().zip(blob.chunks_exact(4)) {
        let rhs = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        dot += lhs * rhs;
        query_norm += lhs * lhs;
        blob_norm += rhs * rhs;
    }
    let denom = query_norm.sqrt() * blob_norm.sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        dot / denom
    }
}

/// Min-heap item: peek is the worst of the current top-`pool` (lowest cosine, then highest chunk id).
struct RankedVector {
    similarity: f32,
    chunk_id: i64,
    doc_id: String,
}

impl PartialEq for RankedVector {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for RankedVector {}

impl PartialOrd for RankedVector {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedVector {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.similarity.total_cmp(&other.similarity) {
            Ordering::Equal => self.chunk_id.cmp(&other.chunk_id),
            ord => ord.reverse(),
        }
    }
}

fn vector_beats(similarity: f32, chunk_id: i64, worst: &RankedVector) -> bool {
    match similarity.total_cmp(&worst.similarity) {
        Ordering::Greater => true,
        Ordering::Equal => chunk_id < worst.chunk_id,
        Ordering::Less => false,
    }
}

fn load_hit(
    conn: &Connection,
    candidate: &Candidate,
    query: &str,
) -> KoraResult<Option<SearchHit>> {
    let mut stmt = conn.prepare(
        "SELECT c.chunk_index, c.heading, c.text, d.id, d.title, d.space, d.tags_json
         FROM chunks c
         JOIN documents d ON d.id = c.doc_id
         WHERE c.id = ?1",
    )?;
    let mut rows = stmt.query(params![candidate.chunk_id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let text: String = row.get(2)?;
    let tags_json: String = row.get(6)?;
    let title: String = row.get(4)?;
    let snippet_source = if text.trim().is_empty() {
        &title
    } else {
        &text
    };
    let snippet = make_snippet(snippet_source, query);
    Ok(Some(SearchHit {
        doc_id: row.get(3)?,
        title,
        space: row.get(5)?,
        chunk_index: row.get(0)?,
        heading: row.get(1)?,
        snippet,
        score: candidate.score,
        bm25_rank: candidate.bm25_rank,
        vector_rank: candidate.vector_rank,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
    }))
}

fn make_snippet(text: &str, query: &str) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
        .collect();
    let chars: Vec<char> = flat.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    let (start, end) = snippet_window(chars.len(), find_needle(&chars, query));
    let snippet: String = chars[start..end].iter().collect();
    let highlighted = highlight_snippet(&snippet, query);
    highlighted.chars().take(SNIPPET_CHARS).collect()
}

fn snippet_window(len: usize, at: Option<usize>) -> (usize, usize) {
    if len <= SNIPPET_CHARS {
        return (0, len);
    }
    let at = at.unwrap_or(0).min(len.saturating_sub(1));
    let mut start = at.saturating_sub(40);
    let end = (start + SNIPPET_CHARS).min(len);
    if end - start < SNIPPET_CHARS {
        start = end.saturating_sub(SNIPPET_CHARS);
    }
    (start, end)
}

fn find_needle(chars: &[char], query: &str) -> Option<usize> {
    let mut best = None;
    for token in tokenize_for_fts(query).split_whitespace() {
        let needle: Vec<char> = token.chars().collect();
        if needle.len() < 2 && !needle.iter().any(|ch| is_cjk_han(*ch)) {
            continue;
        }
        if needle.is_empty() {
            continue;
        }
        if let Some(pos) = find_char_slice(chars, &needle) {
            best = Some(best.map_or(pos, |current: usize| current.min(pos)));
        }
    }
    best
}

fn find_char_slice(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|window| {
        window
            .iter()
            .zip(needle.iter())
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
    })
}

fn highlight_snippet(snippet: &str, query: &str) -> String {
    let chars: Vec<char> = snippet.chars().collect();
    let Some((start, end)) = first_match(&chars, query) else {
        return snippet.to_string();
    };
    if chars.len() + 4 > SNIPPET_CHARS {
        return snippet.to_string();
    }
    let mut out = String::new();
    out.extend(chars[..start].iter());
    out.push_str("**");
    out.extend(chars[start..end].iter());
    out.push_str("**");
    out.extend(chars[end..].iter());
    out
}

fn first_match(chars: &[char], query: &str) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for token in tokenize_for_fts(query).split_whitespace() {
        let needle: Vec<char> = token.chars().collect();
        if needle.len() < 2 {
            continue;
        }
        if let Some(pos) = find_char_slice(chars, &needle) {
            if best.is_none_or(|(current, _)| pos < current) {
                best = Some((pos, needle.len()));
            }
        }
    }
    best.map(|(start, len)| (start, start + len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedder::{cosine_similarity, decode_f32_le, encode_f32_le};

    #[test]
    fn blob_cosine_matches_decoded_vectors() {
        let query = vec![0.1, -0.2, 0.3, 0.4];
        let stored = vec![0.4, 0.1, -0.5, 0.2];
        let blob = encode_f32_le(&stored);
        assert_eq!(
            cosine_from_le_blob(&query, &blob),
            cosine_similarity(&query, &decode_f32_le(&blob))
        );
    }

    #[test]
    fn vector_beats_prefers_higher_similarity_then_lower_chunk_id() {
        let worst = RankedVector {
            similarity: 0.5,
            chunk_id: 10,
            doc_id: String::new(),
        };
        assert!(vector_beats(0.6, 99, &worst));
        assert!(vector_beats(0.5, 9, &worst));
        assert!(!vector_beats(0.5, 10, &worst));
        assert!(!vector_beats(0.4, 1, &worst));
    }

    #[test]
    fn pending_zero_byte_blob_scores_zero_without_error() {
        let query = vec![0.1, -0.2, 0.3];
        assert_eq!(cosine_from_le_blob(&query, &[]), 0.0);
        assert_eq!(cosine_similarity(&query, &decode_f32_le(&[])), 0.0);
        assert_eq!(cosine_from_le_blob(&[], &encode_f32_le(&query)), 0.0);
    }
}
