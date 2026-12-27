//! Evolving memory: inbox triage, supersession, Ebbinghaus strength, and briefings.

use std::collections::HashSet;

use chrono::SecondsFormat;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use sha2::{Digest, Sha256};

use crate::db::with_immediate_tx;
use crate::embedder::{cosine_similarity, decode_f32_le, encode_f32_le, Embedder};
use crate::tokenizer::{estimate_tokens, tokenize_for_fts};
use crate::{KoraError, KoraResult};

/// Hash-embedder conflict cosine cutoff.
pub const HASH_CONFLICT_THRESHOLD: f32 = 0.55;
/// Neural-embedder conflict cosine cutoff (same-language unrelated text often scores 0.50–0.65).
pub const NEURAL_CONFLICT_THRESHOLD: f32 = 0.78;
/// Recommended conflict cosine cutoff for the hash embedder.
pub const DEFAULT_CONFLICT_THRESHOLD: f32 = HASH_CONFLICT_THRESHOLD;

/// Calibrated inbox conflict cutoff for the active embedder.
#[must_use]
pub fn default_conflict_threshold(embedder: &dyn Embedder) -> f32 {
    if embedder.is_neural() {
        NEURAL_CONFLICT_THRESHOLD
    } else {
        HASH_CONFLICT_THRESHOLD
    }
}
/// Recommended briefing token budget.
pub const DEFAULT_BRIEFING_TOKENS: usize = 500;
const DEFAULT_IMPORTANCE: f64 = 0.7;

const MEMORY_SELECT: &str = "\
SELECT id, text, kind, space, status, pinned, importance, decay_half_life_days,
       access_count, last_accessed_at, source_agent, source_doc_ids_json,
       superseded_by, search_tokens, vector, created_at, updated_at
FROM memories";

/// Distilled memory card kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Profile,
    Preference,
    Principle,
    Conclusion,
    Fact,
}

impl MemoryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Preference => "preference",
            Self::Principle => "principle",
            Self::Conclusion => "conclusion",
            Self::Fact => "fact",
        }
    }

    pub fn parse(value: &str) -> KoraResult<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "profile" => Ok(Self::Profile),
            "preference" => Ok(Self::Preference),
            "principle" => Ok(Self::Principle),
            "conclusion" => Ok(Self::Conclusion),
            "fact" => Ok(Self::Fact),
            other => Err(KoraError::invalid(format!("unknown memory kind: {other}"))),
        }
    }

    /// Profile, preference, and principle decay slower than conclusions and facts.
    pub fn half_life_days(self) -> f64 {
        match self {
            Self::Profile | Self::Preference | Self::Principle => 365.0,
            Self::Conclusion | Self::Fact => 90.0,
        }
    }
}

/// Lifecycle state stored in `memories.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryStatus {
    Inbox,
    Active,
    Superseded,
    Archived,
}

impl MemoryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Archived => "archived",
        }
    }

    pub fn parse(value: &str) -> KoraResult<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "inbox" => Ok(Self::Inbox),
            "active" => Ok(Self::Active),
            "superseded" => Ok(Self::Superseded),
            "archived" => Ok(Self::Archived),
            other => Err(KoraError::invalid(format!(
                "unknown memory status: {other}"
            ))),
        }
    }
}

/// Agent proposal. Always stored as `inbox` and unpinned.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct ProposeMemoryInput {
    pub text: String,
    pub kind: Option<String>,
    pub space: Option<String>,
    pub importance: Option<f64>,
    pub source_agent: Option<String>,
    pub source_doc_ids: Vec<String>,
    pub supersedes_hint: Option<String>,
}

/// Human-authored memory. Written directly as `active`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct CreateMemoryInput {
    pub text: String,
    pub kind: Option<String>,
    pub space: Option<String>,
    pub importance: Option<f64>,
    pub source_agent: Option<String>,
    pub source_doc_ids: Vec<String>,
    pub supersedes_hint: Option<String>,
    pub pinned: bool,
}

/// One stored memory plus its current effective strength.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryRecord {
    pub id: String,
    pub text: String,
    pub kind: MemoryKind,
    pub space: String,
    pub status: MemoryStatus,
    pub pinned: bool,
    pub importance: f64,
    pub decay_half_life_days: f64,
    pub access_count: i64,
    pub last_accessed_at: String,
    pub source_agent: String,
    pub source_doc_ids: Vec<String>,
    pub superseded_by: Option<String>,
    pub search_tokens: String,
    pub created_at: String,
    pub updated_at: String,
    pub effective_strength: f64,
}

/// Active memory that overlaps a proposed text.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ConflictCandidate {
    pub memory: MemoryRecord,
    pub similarity: f32,
}

/// Inbox row plus overlapping active memories.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InboxItem {
    pub memory: MemoryRecord,
    pub conflict_candidates: Vec<ConflictCandidate>,
    #[serde(default)]
    pub source_docs: Vec<SourceDocRef>,
}

/// Resolved source note for an inbox proposal.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SourceDocRef {
    pub id: String,
    pub title: String,
    pub space: String,
}

/// Partial update for an existing memory card.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UpdateMemoryInput {
    pub text: Option<String>,
    pub kind: Option<String>,
    pub space: Option<String>,
    pub pinned: Option<bool>,
}

/// One recalled memory and its combined score.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryHit {
    pub memory: MemoryRecord,
    pub score: f64,
}

/// Token-budgeted active-memory briefing. Inbox text is never included.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryBriefing {
    pub markdown: String,
    pub token_estimate: usize,
    pub pinned_count: usize,
    pub active_included: usize,
    pub inbox_pending: usize,
    #[serde(default)]
    pub memory_ids: Vec<String>,
    /// SHA-256 hex of [`Self::markdown`] for prefix-stability checks.
    #[serde(default)]
    pub prefix_hash: String,
}

/// One of the four memory-relation views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryView {
    Semantic,
    Temporal,
    Causal,
    Entity,
}

impl MemoryView {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Semantic => "semantic",
            Self::Temporal => "temporal",
            Self::Causal => "causal",
            Self::Entity => "entity",
        }
    }

    pub fn parse(value: &str) -> KoraResult<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "semantic" => Ok(Self::Semantic),
            "temporal" => Ok(Self::Temporal),
            "causal" => Ok(Self::Causal),
            "entity" => Ok(Self::Entity),
            other => Err(KoraError::invalid(format!("unknown memory view: {other}"))),
        }
    }
}

/// Directed typed edge between two memories.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryRelationEdge {
    pub src_id: String,
    pub dst_id: String,
    pub view: MemoryView,
    pub relation: String,
    pub confidence: f64,
    pub created_at: String,
}

/// Token-budgeted agent context: briefing plus topic-relevant active memories.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AgentContext {
    pub profile_markdown: String,
    pub relevant_memories: Vec<MemoryHit>,
    pub spaces: Vec<crate::vault::SpaceSummary>,
    pub pending_inbox_count: i64,
    pub token_estimate: usize,
}

/// Default `compile_context` token budget.
pub const DEFAULT_CONTEXT_TOKENS: usize = 600;

struct LoadedMemory {
    record: MemoryRecord,
    vector: Vec<f32>,
}

pub(crate) struct Draft {
    text: String,
    kind: MemoryKind,
    space: String,
    status: MemoryStatus,
    pinned: bool,
    importance: f64,
    source_agent: String,
    source_doc_ids_json: String,
    search_tokens: String,
    vector: Vec<u8>,
}

pub(crate) struct Revision {
    text: Option<(String, String, Vec<u8>)>,
    space: Option<String>,
    kind: Option<MemoryKind>,
}

/// Ebbinghaus retention in `0.05..=1.0`. Pinned memories stay at `1.0`.
pub fn effective_strength(
    importance: f64,
    half_life_days: f64,
    access_count: i64,
    days_since_access: f64,
    pinned: bool,
) -> f64 {
    if pinned {
        return 1.0;
    }
    (importance
        * 2.0_f64.powf(-days_since_access.max(0.0) / half_life_days.max(1.0))
        * (1.0 + 0.15 * (1.0 + access_count.max(0) as f64).ln()))
    .clamp(0.05, 1.0)
}

/// Store an agent proposal in the inbox. Proposals never become active here.
pub fn propose_memory(
    conn: &Connection,
    embedder: &dyn Embedder,
    input: &ProposeMemoryInput,
) -> KoraResult<MemoryRecord> {
    let draft = prepare_proposal(embedder, input)?;
    commit_draft(conn, &draft)
}

pub(crate) fn prepare_proposal(
    embedder: &dyn Embedder,
    input: &ProposeMemoryInput,
) -> KoraResult<Draft> {
    prepare_draft(
        embedder,
        &input.text,
        input.kind.as_deref(),
        input.space.as_deref(),
        input.importance,
        input.source_agent.as_deref(),
        &input.source_doc_ids,
        MemoryStatus::Inbox,
        false,
        "agent",
    )
}

pub(crate) fn commit_draft(conn: &Connection, draft: &Draft) -> KoraResult<MemoryRecord> {
    with_immediate_tx(conn, |tx| insert_draft(tx, draft))
}

/// Store a human memory as active.
pub fn create_memory(
    conn: &Connection,
    embedder: &dyn Embedder,
    input: &CreateMemoryInput,
) -> KoraResult<MemoryRecord> {
    let draft = prepare_creation(embedder, input)?;
    commit_draft(conn, &draft)
}

pub(crate) fn prepare_creation(
    embedder: &dyn Embedder,
    input: &CreateMemoryInput,
) -> KoraResult<Draft> {
    prepare_draft(
        embedder,
        &input.text,
        input.kind.as_deref(),
        input.space.as_deref(),
        input.importance,
        input.source_agent.as_deref(),
        &input.source_doc_ids,
        MemoryStatus::Active,
        input.pinned,
        "human",
    )
}

pub fn list_memories(
    conn: &Connection,
    status_filter: Option<&str>,
    space_filter: Option<&str>,
    include_superseded: bool,
    limit: usize,
) -> KoraResult<Vec<MemoryRecord>> {
    Ok(
        load_memories(conn, status_filter, space_filter, include_superseded, limit)?
            .into_iter()
            .map(|item| item.record)
            .collect(),
    )
}

/// Inbox rows with active-memory conflicts scored from stored vectors.
///
/// Conflict lookup is scoped to the inbox item's domain `space` so unrelated
/// cards in other spaces never false-positive.
pub fn list_inbox(
    conn: &Connection,
    embedder: &dyn Embedder,
    space_filter: Option<&str>,
) -> KoraResult<Vec<InboxItem>> {
    let threshold = default_conflict_threshold(embedder);
    let inbox = load_memories(conn, Some("inbox"), space_filter, true, 10_000)?;
    let active = load_memories(conn, Some("active"), None, false, 10_000)?;
    let mut items = Vec::with_capacity(inbox.len());
    for item in inbox {
        let candidates = rank_conflicts(
            &item.vector,
            Some(item.record.space.as_str()),
            &active,
            threshold,
        );
        let source_docs = resolve_source_docs(conn, &item.record.source_doc_ids)?;
        items.push(InboxItem {
            memory: item.record,
            conflict_candidates: candidates,
            source_docs,
        });
    }
    Ok(items)
}

pub fn find_conflict_candidates(
    conn: &Connection,
    embedder: &dyn Embedder,
    text: &str,
    space: Option<&str>,
    threshold: f32,
    limit: usize,
) -> KoraResult<Vec<ConflictCandidate>> {
    if limit == 0 || text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let vector = embedder.embed(text);
    find_conflict_candidates_from_vector(conn, &vector, space, threshold, limit)
}

pub(crate) fn find_conflict_candidates_from_vector(
    conn: &Connection,
    vector: &[f32],
    space: Option<&str>,
    threshold: f32,
    limit: usize,
) -> KoraResult<Vec<ConflictCandidate>> {
    let active = load_memories(conn, Some("active"), None, false, 10_000)?;
    Ok(rank_conflicts_with(
        vector, space, &active, threshold, limit,
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn approve_inbox_item(
    conn: &Connection,
    embedder: &dyn Embedder,
    id: &str,
    edited_text: Option<&str>,
    space: Option<&str>,
    kind: Option<&str>,
    pinned: Option<bool>,
    supersedes_id: Option<&str>,
) -> KoraResult<MemoryRecord> {
    let revision = prepare_revision(embedder, edited_text, space, kind)?;
    approve_prepared(conn, id, pinned, supersedes_id, &revision)
}

pub(crate) fn approve_prepared(
    conn: &Connection,
    id: &str,
    pinned: Option<bool>,
    supersedes_id: Option<&str>,
    revision: &Revision,
) -> KoraResult<MemoryRecord> {
    validate_supersede_request(id, supersedes_id)?;
    with_immediate_tx(conn, |tx| {
        apply_approval(tx, id, pinned, supersedes_id, revision)
    })
}

/// Delete an inbox row. Active memories are left untouched.
pub fn reject_inbox_item(conn: &Connection, id: &str) -> KoraResult<()> {
    with_immediate_tx(conn, |tx| {
        let current = fetch_required(tx, id)?;
        if current.record.status != MemoryStatus::Inbox {
            return Err(KoraError::invalid(format!(
                "memory {id} is not in the inbox"
            )));
        }
        tx.execute(
            "DELETE FROM entity_mentions WHERE target_kind = 'memory' AND target_id = ?1",
            [id],
        )?;
        tx.execute(
            "DELETE FROM memories WHERE id = ?1 AND status = 'inbox'",
            [id],
        )?;
        Ok(())
    })
}

pub fn supersede_memory(
    conn: &Connection,
    embedder: &dyn Embedder,
    old_id: &str,
    new_input: &CreateMemoryInput,
) -> KoraResult<MemoryRecord> {
    let draft = prepare_creation(embedder, new_input)?;
    supersede_with_draft(conn, old_id, &draft)
}

pub(crate) fn supersede_with_draft(
    conn: &Connection,
    old_id: &str,
    draft: &Draft,
) -> KoraResult<MemoryRecord> {
    with_immediate_tx(conn, |tx| {
        let _old = fetch_required(tx, old_id)?;
        let created = insert_draft(tx, draft)?;
        let timestamp = utc_now();
        tx.execute(
            "UPDATE memories
             SET status = 'superseded', superseded_by = ?1, pinned = 0, updated_at = ?2
             WHERE id = ?3",
            params![created.id, timestamp, old_id],
        )?;
        Ok(created)
    })
}

pub fn set_pin(conn: &Connection, id: &str, pinned: bool) -> KoraResult<MemoryRecord> {
    with_immediate_tx(conn, |tx| {
        let now = utc_now();
        let updated = tx.execute(
            "UPDATE memories SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
            params![i64::from(pinned), now, id],
        )?;
        if updated == 0 {
            return Err(not_found(id));
        }
        Ok(fetch_required(tx, id)?.record)
    })
}

pub fn delete_memory(conn: &Connection, id: &str) -> KoraResult<()> {
    if fetch_memory(conn, id)?.is_none() {
        return Err(not_found(id));
    }
    crate::graph::unlink_target(conn, "memory", id)?;
    with_immediate_tx(conn, |tx| {
        tx.execute(
            "UPDATE memories SET superseded_by = NULL WHERE superseded_by = ?1",
            [id],
        )?;
        let deleted = tx.execute("DELETE FROM memories WHERE id = ?1", [id])?;
        if deleted == 0 {
            return Err(not_found(id));
        }
        Ok(())
    })
}

/// Recall active memories. Inbox and archived rows are always excluded.
pub fn recall_memories(
    conn: &Connection,
    embedder: &dyn Embedder,
    query: &str,
    space: Option<&str>,
    include_superseded: bool,
    limit: usize,
) -> KoraResult<Vec<MemoryHit>> {
    if limit == 0 || query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let query_vector = embedder.embed(query);
    recall_memories_from_vector(conn, query, &query_vector, space, include_superseded, limit)
}

pub(crate) fn recall_memories_from_vector(
    conn: &Connection,
    query: &str,
    query_vector: &[f32],
    space: Option<&str>,
    include_superseded: bool,
    limit: usize,
) -> KoraResult<Vec<MemoryHit>> {
    if limit == 0 || query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let tokenized = tokenize_for_fts(query);
    let query_tokens: HashSet<&str> = tokenized.split_whitespace().collect();
    let candidates = load_recall(conn, space, include_superseded)?;
    let mut scored = Vec::new();
    for candidate in candidates {
        let score = recall_score(&query_tokens, query_vector, &candidate);
        if score <= 0.0 {
            continue;
        }
        scored.push((score, candidate.record));
    }
    scored.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then(right.1.updated_at.cmp(&left.1.updated_at))
            .then(left.1.id.cmp(&right.1.id))
    });
    scored.truncate(limit);
    let now = utc_now();
    let touched: Vec<String> = scored
        .iter()
        .filter(|(_, record)| record.status == MemoryStatus::Active)
        .map(|(_, record)| record.id.clone())
        .collect();
    if !touched.is_empty() {
        with_immediate_tx(conn, |tx| {
            for id in &touched {
                tx.execute(
                    "UPDATE memories
                     SET access_count = access_count + 1, last_accessed_at = ?1
                     WHERE id = ?2 AND status = 'active'",
                    params![now, id],
                )?;
            }
            Ok(())
        })?;
    }
    let hits = scored
        .into_iter()
        .map(|(score, mut memory)| {
            if memory.status == MemoryStatus::Active {
                memory.access_count += 1;
                memory.last_accessed_at = now.clone();
                memory.effective_strength = strength_of(&memory);
            }
            MemoryHit { memory, score }
        })
        .collect();
    Ok(hits)
}

/// Compile active memories into Markdown. `0` selects the default budget of 500.
pub fn compile_briefing(
    conn: &Connection,
    budget_tokens: usize,
    space: Option<&str>,
) -> KoraResult<MemoryBriefing> {
    let budget = if budget_tokens == 0 {
        DEFAULT_BRIEFING_TOKENS
    } else {
        budget_tokens
    };
    let mut active = load_memories(conn, Some("active"), space, false, 10_000)?;
    active.sort_by(|left, right| briefing_order(&left.record, &right.record));
    let mut profile_lines = Vec::new();
    let mut other_lines = Vec::new();
    let mut pinned_count = 0usize;
    let mut active_included = 0usize;
    let mut memory_ids = Vec::new();
    for item in &active {
        let line = one_line(&item.record.text);
        let profile_section = matches!(
            item.record.kind,
            MemoryKind::Profile | MemoryKind::Preference
        );
        if profile_section {
            profile_lines.push(line);
        } else {
            other_lines.push(line);
        }
        let markdown = render_briefing(&profile_lines, &other_lines);
        if estimate_tokens(&markdown) > budget {
            if profile_section {
                profile_lines.pop();
            } else {
                other_lines.pop();
            }
            break;
        }
        active_included += 1;
        memory_ids.push(item.record.id.clone());
        if item.record.pinned {
            pinned_count += 1;
        }
    }
    let markdown = render_briefing(&profile_lines, &other_lines);
    Ok(MemoryBriefing {
        token_estimate: estimate_tokens(&markdown),
        prefix_hash: sha256_hex(markdown.as_bytes()),
        markdown,
        pinned_count,
        active_included,
        inbox_pending: count_inbox(conn, space)?,
        memory_ids,
    })
}

/// Insert a 4-view memory relation. Duplicate primary keys are ignored.
pub fn add_memory_relation(
    conn: &Connection,
    src_id: &str,
    dst_id: &str,
    view: MemoryView,
    relation: &str,
    confidence: f64,
) -> KoraResult<MemoryRelationEdge> {
    let relation = relation.trim();
    if relation.is_empty() {
        return Err(KoraError::invalid("memory relation is empty"));
    }
    if src_id == dst_id {
        return Err(KoraError::invalid(
            "a memory relation cannot point at itself",
        ));
    }
    if !confidence.is_finite() {
        return Err(KoraError::invalid("confidence must be a finite number"));
    }
    if fetch_memory(conn, src_id)?.is_none() {
        return Err(not_found(src_id));
    }
    if fetch_memory(conn, dst_id)?.is_none() {
        return Err(not_found(dst_id));
    }
    let confidence = confidence.clamp(0.0, 1.0);
    with_immediate_tx(conn, |tx| {
        let now = utc_now();
        tx.execute(
            "INSERT OR IGNORE INTO memory_relations
                (src_id, dst_id, view, relation, confidence, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![src_id, dst_id, view.as_str(), relation, confidence, now],
        )?;
        fetch_relation(tx, src_id, dst_id, view, relation)
    })
}

/// Relations touching `memory_id`, optionally filtered by view.
pub fn list_memory_relations(
    conn: &Connection,
    memory_id: &str,
    view_filter: Option<MemoryView>,
) -> KoraResult<Vec<MemoryRelationEdge>> {
    let view = view_filter.map(MemoryView::as_str);
    let mut stmt = conn.prepare(
        "SELECT src_id, dst_id, view, relation, confidence, created_at
         FROM memory_relations
         WHERE (src_id = ?1 OR dst_id = ?1)
           AND (?2 IS NULL OR view = ?2)
         ORDER BY view ASC, relation ASC, src_id ASC, dst_id ASC",
    )?;
    let rows = stmt.query_map(params![memory_id, view], map_relation)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(KoraError::from)
}

/// Compile briefing plus optional topic recall. Inbox/superseded text never leaks.
pub(crate) fn compile_context_from_vector(
    conn: &Connection,
    space: Option<&str>,
    topic: Option<&str>,
    topic_vector: &[f32],
    budget_tokens: usize,
) -> KoraResult<AgentContext> {
    let budget = if budget_tokens == 0 {
        DEFAULT_CONTEXT_TOKENS
    } else {
        budget_tokens
    };
    let briefing = compile_briefing(conn, budget, space)?;
    let mut relevant_memories = Vec::new();
    if let Some(topic) = topic.map(str::trim).filter(|value| !value.is_empty()) {
        let recalled = recall_memories_from_vector(conn, topic, topic_vector, space, false, 5)?;
        let included: HashSet<&str> = briefing.memory_ids.iter().map(String::as_str).collect();
        relevant_memories = recalled
            .into_iter()
            .filter(|hit| !included.contains(hit.memory.id.as_str()))
            .collect();
    }
    let spaces = crate::vault::list_spaces(conn)?;
    let mut token_estimate = briefing.token_estimate;
    for hit in &relevant_memories {
        token_estimate = token_estimate.saturating_add(estimate_tokens(&hit.memory.text));
    }
    Ok(AgentContext {
        profile_markdown: briefing.markdown,
        relevant_memories,
        spaces,
        pending_inbox_count: i64::try_from(briefing.inbox_pending).unwrap_or(i64::MAX),
        token_estimate,
    })
}

pub(crate) struct PreparedMemoryUpdate {
    pub text: Option<(String, String, Vec<u8>)>,
    pub kind: Option<MemoryKind>,
    pub space: Option<String>,
    pub pinned: Option<bool>,
}

pub(crate) fn prepare_memory_update(
    embedder: &dyn Embedder,
    input: &UpdateMemoryInput,
) -> KoraResult<PreparedMemoryUpdate> {
    let text = match input.text.as_deref() {
        Some(value) => {
            let text = require_text(value)?;
            let tokens = tokenize_for_fts(&text);
            let vector = encode_f32_le(&embedder.embed(&text));
            Some((text, tokens, vector))
        }
        None => None,
    };
    let kind = match input.kind.as_deref() {
        Some(value) => Some(MemoryKind::parse(value)?),
        None => None,
    };
    let space = match input.space.as_deref() {
        Some(value) => Some(clean_space(value)?),
        None => None,
    };
    Ok(PreparedMemoryUpdate {
        text,
        kind,
        space,
        pinned: input.pinned,
    })
}

pub(crate) fn apply_memory_update(
    conn: &Connection,
    id: &str,
    prepared: &PreparedMemoryUpdate,
) -> KoraResult<MemoryRecord> {
    with_immediate_tx(conn, |tx| {
        let current = fetch_required(tx, id)?;
        let text = prepared
            .text
            .as_ref()
            .map(|(text, _, _)| text.clone())
            .unwrap_or_else(|| current.record.text.clone());
        let tokens = prepared
            .text
            .as_ref()
            .map(|(_, tokens, _)| tokens.clone())
            .unwrap_or_else(|| current.record.search_tokens.clone());
        let vector = prepared
            .text
            .as_ref()
            .map(|(_, _, vector)| vector.clone())
            .unwrap_or_else(|| encode_f32_le(&current.vector));
        let kind = prepared.kind.unwrap_or(current.record.kind);
        let space = prepared
            .space
            .clone()
            .unwrap_or_else(|| current.record.space.clone());
        let pinned = prepared.pinned.unwrap_or(current.record.pinned);
        let now = utc_now();
        tx.execute(
            "UPDATE memories
             SET text = ?1, kind = ?2, space = ?3, pinned = ?4,
                 decay_half_life_days = ?5, search_tokens = ?6, vector = ?7, updated_at = ?8
             WHERE id = ?9",
            params![
                text,
                kind.as_str(),
                space,
                i64::from(pinned),
                kind.half_life_days(),
                tokens,
                vector,
                now,
                id,
            ],
        )?;
        Ok(fetch_required(tx, id)?.record)
    })
}

fn resolve_source_docs(conn: &Connection, ids: &[String]) -> KoraResult<Vec<SourceDocRef>> {
    let mut out = Vec::new();
    for id in ids {
        let found = conn
            .query_row(
                "SELECT id, title, space FROM documents WHERE id = ?1",
                [id],
                |row| {
                    Ok(SourceDocRef {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        space: row.get(2)?,
                    })
                },
            )
            .optional()?;
        if let Some(doc) = found {
            out.push(doc);
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_draft(
    embedder: &dyn Embedder,
    text: &str,
    kind: Option<&str>,
    space: Option<&str>,
    importance: Option<f64>,
    source_agent: Option<&str>,
    source_doc_ids: &[String],
    status: MemoryStatus,
    pinned: bool,
    default_agent: &str,
) -> KoraResult<Draft> {
    let text = require_text(text)?;
    let kind = resolve_kind(kind)?;
    let space = match space {
        Some(value) => clean_space(value)?,
        None => "general".to_string(),
    };
    let vector = encode_f32_le(&embedder.embed(&text));
    Ok(Draft {
        search_tokens: tokenize_for_fts(&text),
        text,
        kind,
        space,
        status,
        pinned,
        importance: resolve_importance(importance)?,
        source_agent: resolve_agent(source_agent, default_agent),
        source_doc_ids_json: serde_json::to_string(source_doc_ids).unwrap_or_else(|_| "[]".into()),
        vector,
    })
}

pub(crate) fn prepare_revision(
    embedder: &dyn Embedder,
    edited_text: Option<&str>,
    space: Option<&str>,
    kind: Option<&str>,
) -> KoraResult<Revision> {
    let text = match edited_text {
        Some(value) => {
            let text = require_text(value)?;
            let tokens = tokenize_for_fts(&text);
            let vector = encode_f32_le(&embedder.embed(&text));
            Some((text, tokens, vector))
        }
        None => None,
    };
    let space = match space {
        Some(value) => Some(clean_space(value)?),
        None => None,
    };
    let kind = match kind {
        Some(value) => Some(MemoryKind::parse(value)?),
        None => None,
    };
    Ok(Revision { text, space, kind })
}

fn apply_approval(
    conn: &Connection,
    id: &str,
    pinned: Option<bool>,
    supersedes_id: Option<&str>,
    revision: &Revision,
) -> KoraResult<MemoryRecord> {
    let current = fetch_required(conn, id)?;
    if current.record.status != MemoryStatus::Inbox {
        return Err(KoraError::invalid(format!(
            "memory {id} is not in the inbox"
        )));
    }
    if let Some(target) = supersedes_id {
        if fetch_memory(conn, target)?.is_none() {
            return Err(not_found(target));
        }
    }
    let now = utc_now();
    let kind = revision.kind.unwrap_or(current.record.kind);
    let space = revision
        .space
        .clone()
        .unwrap_or_else(|| current.record.space.clone());
    let pinned_flag = pinned.unwrap_or(current.record.pinned);
    let (text, tokens, vector) = match &revision.text {
        Some((text, tokens, vector)) => (text.clone(), tokens.clone(), vector.clone()),
        None => (
            current.record.text.clone(),
            current.record.search_tokens.clone(),
            encode_f32_le(&current.vector),
        ),
    };
    conn.execute(
        "UPDATE memories
         SET text = ?1, kind = ?2, space = ?3, status = 'active', pinned = ?4,
             decay_half_life_days = ?5, search_tokens = ?6, vector = ?7, updated_at = ?8
         WHERE id = ?9 AND status = 'inbox'",
        params![
            text,
            kind.as_str(),
            space,
            i64::from(pinned_flag),
            kind.half_life_days(),
            tokens,
            vector,
            now,
            id,
        ],
    )?;
    if let Some(target) = supersedes_id {
        conn.execute(
            "UPDATE memories
             SET status = 'superseded', superseded_by = ?1, pinned = 0, updated_at = ?2
             WHERE id = ?3",
            params![id, now, target],
        )?;
    }
    Ok(fetch_required(conn, id)?.record)
}

pub(crate) fn insert_draft(conn: &Connection, draft: &Draft) -> KoraResult<MemoryRecord> {
    let now = utc_now();
    for _ in 0..4 {
        let id = new_memory_id();
        let inserted = conn.execute(
            "INSERT INTO memories (
                id, text, kind, space, status, pinned, importance, decay_half_life_days,
                access_count, last_accessed_at, source_agent, source_doc_ids_json,
                superseded_by, search_tokens, vector, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                0, ?9, ?10, ?11,
                NULL, ?12, ?13, ?14, ?15
             )",
            params![
                id,
                draft.text,
                draft.kind.as_str(),
                draft.space,
                draft.status.as_str(),
                i64::from(draft.pinned),
                draft.importance,
                draft.kind.half_life_days(),
                now,
                draft.source_agent,
                draft.source_doc_ids_json,
                draft.search_tokens,
                draft.vector,
                now,
                now,
            ],
        );
        match inserted {
            Ok(_) => return Ok(fetch_required(conn, &id)?.record),
            Err(err) => {
                let wrapped = KoraError::from(err);
                if wrapped.is_constraint() {
                    continue;
                }
                return Err(wrapped);
            }
        }
    }
    Err(KoraError::invalid("could not allocate a memory id"))
}

fn load_memories(
    conn: &Connection,
    status_filter: Option<&str>,
    space_filter: Option<&str>,
    include_superseded: bool,
    limit: usize,
) -> KoraResult<Vec<LoadedMemory>> {
    if let Some(status) = status_filter {
        MemoryStatus::parse(status)?;
    }
    let hide_superseded = i64::from(!(include_superseded || status_filter == Some("superseded")));
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let sql = format!(
        "{MEMORY_SELECT}
         WHERE (?1 IS NULL OR status = ?1)
           AND (?2 IS NULL OR space = ?2)
           AND (?3 = 0 OR status != 'superseded')
         ORDER BY pinned DESC, updated_at DESC, id ASC
         LIMIT ?4"
    );
    collect_memories(
        conn,
        &sql,
        params![status_filter, space_filter, hide_superseded, limit],
    )
}

fn load_recall(
    conn: &Connection,
    space: Option<&str>,
    include_superseded: bool,
) -> KoraResult<Vec<LoadedMemory>> {
    let include_flag = i64::from(include_superseded);
    let sql = format!(
        "{MEMORY_SELECT}
         WHERE status NOT IN ('inbox', 'archived')
           AND (?1 = 1 OR status != 'superseded')
           AND (?2 IS NULL OR space = ?2)"
    );
    collect_memories(conn, &sql, params![include_flag, space])
}

fn collect_memories(
    conn: &Connection,
    sql: &str,
    params: &[&dyn rusqlite::types::ToSql],
) -> KoraResult<Vec<LoadedMemory>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params, map_loaded)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(KoraError::from)
}

fn fetch_memory(conn: &Connection, id: &str) -> KoraResult<Option<LoadedMemory>> {
    let sql = format!("{MEMORY_SELECT} WHERE id = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![id])?;
    if let Some(row) = rows.next()? {
        Ok(Some(map_loaded(row)?))
    } else {
        Ok(None)
    }
}

fn fetch_required(conn: &Connection, id: &str) -> KoraResult<LoadedMemory> {
    fetch_memory(conn, id)?.ok_or_else(|| not_found(id))
}

fn map_loaded(row: &rusqlite::Row<'_>) -> rusqlite::Result<LoadedMemory> {
    let kind_raw: String = row.get(2)?;
    let status_raw: String = row.get(4)?;
    let pinned_flag: i64 = row.get(5)?;
    let importance: f64 = row.get(6)?;
    let half_life: f64 = row.get(7)?;
    let access_count: i64 = row.get(8)?;
    let last_accessed_at: String = row.get(9)?;
    let source_json: String = row.get(11)?;
    let vector_blob: Option<Vec<u8>> = row.get(14)?;
    let kind = MemoryKind::parse(&kind_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let status = MemoryStatus::parse(&status_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let pinned = pinned_flag != 0;
    let days = days_since(&last_accessed_at);
    let record = MemoryRecord {
        id: row.get(0)?,
        text: row.get(1)?,
        kind,
        space: row.get(3)?,
        status,
        pinned,
        importance,
        decay_half_life_days: half_life,
        access_count,
        last_accessed_at,
        source_agent: row.get(10)?,
        source_doc_ids: serde_json::from_str(&source_json).unwrap_or_default(),
        superseded_by: row.get(12)?,
        search_tokens: row.get(13)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
        effective_strength: effective_strength(importance, half_life, access_count, days, pinned),
    };
    let vector = vector_blob
        .as_deref()
        .map(decode_f32_le)
        .unwrap_or_default();
    Ok(LoadedMemory { record, vector })
}

fn rank_conflicts(
    vector: &[f32],
    space: Option<&str>,
    active: &[LoadedMemory],
    threshold: f32,
) -> Vec<ConflictCandidate> {
    rank_conflicts_with(vector, space, active, threshold, 8)
}

fn rank_conflicts_with(
    vector: &[f32],
    space: Option<&str>,
    active: &[LoadedMemory],
    threshold: f32,
    limit: usize,
) -> Vec<ConflictCandidate> {
    if vector.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut ranked = Vec::new();
    for other in active {
        if other.vector.is_empty() {
            continue;
        }
        if space.is_some_and(|value| other.record.space != value) {
            continue;
        }
        let similarity = cosine_similarity(vector, &other.vector);
        if similarity < threshold {
            continue;
        }
        ranked.push((similarity, other.record.clone()));
    }
    ranked.sort_by(|left, right| right.0.total_cmp(&left.0).then(left.1.id.cmp(&right.1.id)));
    ranked.truncate(limit);
    ranked
        .into_iter()
        .map(|(similarity, memory)| ConflictCandidate { memory, similarity })
        .collect()
}

fn recall_score(query_tokens: &HashSet<&str>, query_vector: &[f32], memory: &LoadedMemory) -> f64 {
    let overlap = token_overlap(query_tokens, &memory.record.search_tokens);
    let cosine = f64::from(cosine_similarity(query_vector, &memory.vector).max(0.0));
    if overlap <= 0.0 && cosine < 0.15 {
        return 0.0;
    }
    let mut score = (overlap + cosine) * memory.record.effective_strength;
    if memory.record.pinned {
        score += 0.25;
    }
    score
}

fn token_overlap(query_tokens: &HashSet<&str>, memory_tokens: &str) -> f64 {
    if query_tokens.is_empty() {
        return 0.0;
    }
    let matched = memory_tokens
        .split_whitespace()
        .filter(|token| query_tokens.contains(token))
        .count();
    matched as f64 / query_tokens.len() as f64
}

fn briefing_order(left: &MemoryRecord, right: &MemoryRecord) -> std::cmp::Ordering {
    right.pinned.cmp(&left.pinned).then_with(|| {
        if left.pinned && right.pinned {
            kind_rank(left.kind)
                .cmp(&kind_rank(right.kind))
                .then(left.id.cmp(&right.id))
        } else {
            profile_rank(&right.kind)
                .cmp(&profile_rank(&left.kind))
                .then(right.effective_strength.total_cmp(&left.effective_strength))
                .then(right.updated_at.cmp(&left.updated_at))
                .then(left.id.cmp(&right.id))
        }
    })
}

fn kind_rank(kind: MemoryKind) -> u8 {
    match kind {
        MemoryKind::Profile => 0,
        MemoryKind::Preference => 1,
        MemoryKind::Principle => 2,
        MemoryKind::Conclusion => 3,
        MemoryKind::Fact => 4,
    }
}

fn profile_rank(kind: &MemoryKind) -> u8 {
    u8::from(*kind == MemoryKind::Profile)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn fetch_relation(
    conn: &Connection,
    src_id: &str,
    dst_id: &str,
    view: MemoryView,
    relation: &str,
) -> KoraResult<MemoryRelationEdge> {
    conn.query_row(
        "SELECT src_id, dst_id, view, relation, confidence, created_at
         FROM memory_relations
         WHERE src_id = ?1 AND dst_id = ?2 AND view = ?3 AND relation = ?4",
        params![src_id, dst_id, view.as_str(), relation],
        map_relation,
    )
    .map_err(KoraError::from)
}

fn map_relation(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryRelationEdge> {
    let view_raw: String = row.get(2)?;
    let view = MemoryView::parse(&view_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(MemoryRelationEdge {
        src_id: row.get(0)?,
        dst_id: row.get(1)?,
        view,
        relation: row.get(3)?,
        confidence: row.get(4)?,
        created_at: row.get(5)?,
    })
}

fn render_briefing(profile_lines: &[String], other_lines: &[String]) -> String {
    let mut out = String::new();
    push_section(&mut out, "## Core Profile & Preferences", profile_lines);
    if !profile_lines.is_empty() && !other_lines.is_empty() {
        out.push('\n');
    }
    push_section(&mut out, "## Active Principles & Conclusions", other_lines);
    out
}

fn push_section(out: &mut String, header: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    out.push_str(header);
    out.push('\n');
    for line in lines {
        out.push_str("- ");
        out.push_str(line);
        out.push('\n');
    }
}

fn count_inbox(conn: &Connection, space: Option<&str>) -> KoraResult<usize> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM memories WHERE status = 'inbox' AND (?1 IS NULL OR space = ?1)",
        params![space],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(count.max(0)).unwrap_or(usize::MAX))
}

fn strength_of(memory: &MemoryRecord) -> f64 {
    effective_strength(
        memory.importance,
        memory.decay_half_life_days,
        memory.access_count,
        days_since(&memory.last_accessed_at),
        memory.pinned,
    )
}

fn days_since(timestamp: &str) -> f64 {
    let Ok(then) = chrono::DateTime::parse_from_rfc3339(timestamp) else {
        return 0.0;
    };
    let elapsed = chrono::Utc::now().signed_duration_since(then.with_timezone(&chrono::Utc));
    elapsed.num_milliseconds() as f64 / 86_400_000.0
}

fn resolve_kind(kind: Option<&str>) -> KoraResult<MemoryKind> {
    match kind.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(MemoryKind::Conclusion),
        Some(value) => MemoryKind::parse(value),
    }
}

fn resolve_importance(value: Option<f64>) -> KoraResult<f64> {
    let Some(value) = value else {
        return Ok(DEFAULT_IMPORTANCE);
    };
    if !value.is_finite() {
        return Err(KoraError::invalid("importance must be a finite number"));
    }
    Ok(value.clamp(0.1, 1.0))
}

fn resolve_agent(value: Option<&str>, default_agent: &str) -> String {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .unwrap_or(default_agent)
        .to_string()
}

fn require_text(text: &str) -> KoraResult<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(KoraError::invalid("memory text is empty"));
    }
    Ok(text.to_string())
}

fn validate_supersede_request(id: &str, supersedes_id: Option<&str>) -> KoraResult<()> {
    let Some(target) = supersedes_id else {
        return Ok(());
    };
    if target.trim().is_empty() {
        return Err(KoraError::invalid("supersedes_id is empty"));
    }
    if target == id {
        return Err(KoraError::invalid("a memory cannot supersede itself"));
    }
    Ok(())
}

fn clean_space(space: &str) -> KoraResult<String> {
    let space = space.trim();
    let space = if space.is_empty() { "general" } else { space };
    let ok = space.len() <= 64
        && space
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        && !space.starts_with('-');
    if ok {
        Ok(space.to_string())
    } else {
        Err(KoraError::invalid(format!("invalid space: {space}")))
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn new_memory_id() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    format!("mem_{}", &hex[..8])
}

fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn not_found(id: &str) -> KoraError {
    KoraError::NotFound { id: id.to_string() }
}
