//! Lightweight entity graph over notes and active memories.

use std::collections::{HashMap, HashSet};

use chrono::SecondsFormat;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::db::with_immediate_tx;
use crate::tokenizer::is_cjk_han;
use crate::vault::{extract_inline_tags, extract_wikilinks};
use crate::{KoraError, KoraResult};

const MAX_ENTITIES_PER_TARGET: usize = 16;

const STOPWORDS: &[&str] = &[
    "a", "about", "above", "across", "after", "again", "all", "also", "among", "an", "and", "any",
    "are", "as", "at", "be", "been", "before", "below", "between", "both", "but", "by", "can",
    "could", "did", "do", "does", "done", "during", "each", "few", "for", "from", "had", "has",
    "have", "here", "how", "if", "in", "into", "is", "it", "its", "just", "made", "make", "may",
    "might", "more", "most", "must", "new", "no", "not", "now", "of", "off", "old", "on", "once",
    "only", "or", "other", "our", "out", "over", "per", "please", "same", "see", "should", "since",
    "so", "some", "such", "than", "that", "the", "their", "them", "then", "there", "these", "they",
    "this", "those", "through", "to", "too", "under", "until", "up", "use", "used", "using",
    "very", "via", "was", "we", "were", "what", "when", "where", "which", "while", "who", "whom",
    "why", "will", "with", "within", "without", "would", "you", "your",
];

/// One graph node and the notes or memories that mention it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub space: String,
    pub mention_count: i64,
    pub doc_ids: Vec<String>,
    pub memory_ids: Vec<String>,
}

/// Co-occurrence edge between two entities.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GraphEdge {
    pub src_id: String,
    pub dst_id: String,
    pub relation: String,
    pub weight: f64,
}

/// Space-scoped slice of the entity graph.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GraphSnapshot {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

/// Neighborhood around one matched entity.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GraphNeighborhood {
    pub matched: GraphNode,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub doc_ids: Vec<String>,
    pub memory_ids: Vec<String>,
}

struct Candidate {
    name: String,
    kind: &'static str,
    rank: u8,
    index: usize,
}

struct EntityRow {
    id: String,
    name: String,
    norm_name: String,
    kind: String,
    space: String,
    mention_count: i64,
}

struct MentionRow {
    entity_id: String,
    target_kind: String,
    target_id: String,
    space: Option<String>,
}

/// Extract wikilinks, tags, technical terms, and short CJK spans.
pub fn extract_entities(
    text: &str,
    tags: &[String],
    wikilinks: &[String],
) -> Vec<(String, String)> {
    let mut found: HashMap<String, Candidate> = HashMap::new();
    let mut next_index = 0usize;
    scan_terms(text, &mut found, &mut next_index);
    scan_cjk(text, &mut found, &mut next_index);
    for tag in tags {
        consider(
            &mut found,
            tag_name(tag),
            "tag",
            1,
            next_index,
            &mut next_index,
        );
    }
    for tag in extract_inline_tags(text) {
        consider(&mut found, &tag, "tag", 1, next_index, &mut next_index);
    }
    for link in wikilinks {
        consider(
            &mut found,
            link.trim(),
            "wikilink",
            0,
            next_index,
            &mut next_index,
        );
    }
    for link in extract_wikilinks(text) {
        consider(
            &mut found,
            &link,
            "wikilink",
            0,
            next_index,
            &mut next_index,
        );
    }
    let mut items: Vec<Candidate> = found.into_values().collect();
    items.sort_by(|left, right| {
        left.rank
            .cmp(&right.rank)
            .then(left.index.cmp(&right.index))
            .then(left.name.cmp(&right.name))
    });
    items
        .into_iter()
        .map(|item| (item.name, item.kind.to_string()))
        .collect()
}

/// Replace the document's mentions and co-occurrence edges. Returns linked entities.
#[allow(clippy::too_many_arguments)]
pub fn sync_document_graph(
    conn: &Connection,
    doc_id: &str,
    space: &str,
    title: &str,
    body: &str,
    tags: &[String],
    wikilinks: &[String],
) -> KoraResult<usize> {
    let corpus = if title.trim().is_empty() {
        body.to_string()
    } else {
        format!("{title}\n{body}")
    };
    sync_target(conn, "doc", doc_id, space, &corpus, tags, wikilinks)
}

/// Link an active memory into the entity graph.
pub fn sync_memory_graph(
    conn: &Connection,
    memory_id: &str,
    space: &str,
    text: &str,
) -> KoraResult<usize> {
    sync_target(conn, "memory", memory_id, space, text, &[], &[])
}

pub fn graph_snapshot(
    conn: &Connection,
    space: Option<&str>,
    max_nodes: usize,
) -> KoraResult<GraphSnapshot> {
    if max_nodes == 0 {
        return Ok(GraphSnapshot {
            nodes: Vec::new(),
            edges: Vec::new(),
        });
    }
    let store = read_store(conn)?;
    let mut nodes: Vec<GraphNode> = store
        .entities
        .iter()
        .filter(|entity| entity_in_space(entity, space, &store.mentions))
        .map(|entity| node_from(entity, &store.mentions))
        .collect();
    nodes.sort_by(|left, right| {
        right
            .mention_count
            .cmp(&left.mention_count)
            .then(left.name.cmp(&right.name))
            .then(left.id.cmp(&right.id))
    });
    nodes.truncate(max_nodes);
    let ids: HashSet<&str> = nodes.iter().map(|node| node.id.as_str()).collect();
    let edges = store
        .edges
        .into_iter()
        .filter(|edge| ids.contains(edge.src_id.as_str()) && ids.contains(edge.dst_id.as_str()))
        .collect();
    Ok(GraphSnapshot { nodes, edges })
}

/// 1-hop or 2-hop traversal from a case-insensitive name or substring match.
pub fn graph_neighbors(
    conn: &Connection,
    entity_query: &str,
    hops: usize,
    limit: usize,
) -> KoraResult<GraphNeighborhood> {
    let needle = normalize_entity_name(entity_query);
    if needle.is_empty() {
        return Err(KoraError::invalid("entity query is empty"));
    }
    let store = read_store(conn)?;
    let Some(matched) = best_match(&store.entities, &needle) else {
        return Err(KoraError::NotFound {
            id: entity_query.to_string(),
        });
    };
    let adjacency = adjacency_map(&store.edges);
    let neighbor_ids = walk_neighbors(&matched.id, &adjacency, &store.entities, hops.min(2), limit);
    let neighbor_set: HashSet<&str> = neighbor_ids.iter().map(String::as_str).collect();
    let mut visited = neighbor_set.clone();
    visited.insert(matched.id.as_str());
    let nodes = neighbor_ids
        .iter()
        .filter_map(|id| {
            store
                .entities
                .iter()
                .find(|entity| entity.id == *id)
                .map(|entity| node_from(entity, &store.mentions))
        })
        .collect::<Vec<_>>();
    let edges = store
        .edges
        .iter()
        .filter(|edge| {
            visited.contains(edge.src_id.as_str()) && visited.contains(edge.dst_id.as_str())
        })
        .cloned()
        .collect();
    let matched_node = node_from(matched, &store.mentions);
    let (doc_ids, memory_ids) = union_links(&matched_node, &nodes);
    Ok(GraphNeighborhood {
        matched: matched_node,
        nodes,
        edges,
        doc_ids,
        memory_ids,
    })
}

pub(crate) fn unlink_target(
    conn: &Connection,
    target_kind: &str,
    target_id: &str,
) -> KoraResult<()> {
    with_immediate_tx(conn, |tx| {
        remove_target_rows(tx, target_kind, target_id)?;
        refresh_counts(tx)?;
        Ok(())
    })
}

pub(crate) fn normalize_entity_name(name: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in name.trim().chars() {
        if ch.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.extend(ch.to_lowercase());
    }
    out
}

fn sync_target(
    conn: &Connection,
    target_kind: &str,
    target_id: &str,
    space: &str,
    text: &str,
    tags: &[String],
    wikilinks: &[String],
) -> KoraResult<usize> {
    let mut extracted = extract_entities(text, tags, wikilinks);
    extracted.truncate(MAX_ENTITIES_PER_TARGET);
    let space = space_or_general(space).to_string();
    with_immediate_tx(conn, |tx| {
        remove_target_rows(tx, target_kind, target_id)?;
        for (name, kind) in &extracted {
            let entity_id = upsert_entity(tx, name, kind, &space)?;
            tx.execute(
                "INSERT OR IGNORE INTO entity_mentions (entity_id, target_kind, target_id)
                 VALUES (?1, ?2, ?3)",
                params![entity_id, target_kind, target_id],
            )?;
        }
        refresh_counts(tx)?;
        let ids = mention_ids(tx, target_kind, target_id)?;
        insert_pairs(tx, target_id, &ids)?;
        Ok(ids.len())
    })
}

fn upsert_entity(conn: &Connection, name: &str, kind: &str, space: &str) -> KoraResult<String> {
    let display = name.trim();
    let norm = normalize_entity_name(display);
    if norm.is_empty() {
        return Err(KoraError::invalid("entity name is empty"));
    }
    let id = entity_id(&norm);
    let now = utc_now();
    conn.execute(
        "INSERT INTO entities (id, name, norm_name, kind, space, mention_count, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)
         ON CONFLICT(norm_name) DO UPDATE SET updated_at = excluded.updated_at",
        params![id, display, norm, kind, space, now],
    )?;
    let Some((stored_id, stored_name, stored_kind)) = find_entity(conn, &norm)? else {
        return Err(KoraError::invalid("entity missing after upsert"));
    };
    let chosen_kind = prefer_kind(&stored_kind, kind);
    let chosen_name = prefer_name(&stored_name, display);
    if chosen_kind != stored_kind || chosen_name != stored_name {
        conn.execute(
            "UPDATE entities SET kind = ?1, name = ?2, updated_at = ?3 WHERE id = ?4",
            params![chosen_kind, chosen_name, now, stored_id],
        )?;
    }
    Ok(stored_id)
}

fn find_entity(conn: &Connection, norm: &str) -> KoraResult<Option<(String, String, String)>> {
    let mut stmt = conn.prepare("SELECT id, name, kind FROM entities WHERE norm_name = ?1")?;
    let mut rows = stmt.query(params![norm])?;
    if let Some(row) = rows.next()? {
        Ok(Some((row.get(0)?, row.get(1)?, row.get(2)?)))
    } else {
        Ok(None)
    }
}

fn remove_target_rows(conn: &Connection, target_kind: &str, target_id: &str) -> KoraResult<()> {
    conn.execute(
        "DELETE FROM entity_mentions WHERE target_kind = ?1 AND target_id = ?2",
        params![target_kind, target_id],
    )?;
    conn.execute("DELETE FROM edges WHERE doc_id = ?1", [target_id])?;
    Ok(())
}

fn refresh_counts(conn: &Connection) -> KoraResult<()> {
    conn.execute(
        "UPDATE entities
         SET mention_count = (
             SELECT COUNT(*) FROM entity_mentions WHERE entity_id = entities.id
         )",
        [],
    )?;
    conn.execute(
        "DELETE FROM entities
         WHERE NOT EXISTS (
             SELECT 1 FROM entity_mentions WHERE entity_id = entities.id
         )",
        [],
    )?;
    Ok(())
}

fn mention_ids(conn: &Connection, target_kind: &str, target_id: &str) -> KoraResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT entity_id FROM entity_mentions
         WHERE target_kind = ?1 AND target_id = ?2
         ORDER BY entity_id ASC",
    )?;
    let rows = stmt.query_map(params![target_kind, target_id], |row| row.get(0))?;
    let mut ids = rows.collect::<Result<Vec<String>, _>>()?;
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn insert_pairs(conn: &Connection, target_id: &str, ids: &[String]) -> KoraResult<()> {
    for index in 0..ids.len() {
        for other in (index + 1)..ids.len() {
            conn.execute(
                "INSERT OR IGNORE INTO edges (src_id, dst_id, relation, weight, doc_id)
                 VALUES (?1, ?2, 'co_occurs', 1.0, ?3)",
                params![ids[index], ids[other], target_id],
            )?;
        }
    }
    Ok(())
}

struct GraphStore {
    entities: Vec<EntityRow>,
    mentions: Vec<MentionRow>,
    edges: Vec<GraphEdge>,
}

fn read_store(conn: &Connection) -> KoraResult<GraphStore> {
    let mut entities_stmt = conn.prepare(
        "SELECT id, name, norm_name, kind, space, mention_count
         FROM entities
         ORDER BY mention_count DESC, name ASC, id ASC",
    )?;
    let entity_rows = entities_stmt.query_map([], |row| {
        Ok(EntityRow {
            id: row.get(0)?,
            name: row.get(1)?,
            norm_name: row.get(2)?,
            kind: row.get(3)?,
            space: row.get(4)?,
            mention_count: row.get(5)?,
        })
    })?;
    let entities = entity_rows.collect::<Result<Vec<_>, _>>()?;

    let mut mention_stmt = conn.prepare(
        "SELECT m.entity_id, m.target_kind, m.target_id,
                CASE
                    WHEN m.target_kind = 'doc' THEN (SELECT space FROM documents WHERE id = m.target_id)
                    WHEN m.target_kind = 'memory' THEN (SELECT space FROM memories WHERE id = m.target_id)
                    ELSE NULL
                END AS space
         FROM entity_mentions m
         ORDER BY m.entity_id ASC, m.target_id ASC",
    )?;
    let mention_rows = mention_stmt.query_map([], |row| {
        Ok(MentionRow {
            entity_id: row.get(0)?,
            target_kind: row.get(1)?,
            target_id: row.get(2)?,
            space: row.get(3)?,
        })
    })?;
    let mentions = mention_rows.collect::<Result<Vec<_>, _>>()?;

    let mut edge_stmt = conn.prepare(
        "SELECT src_id, dst_id, relation, weight
         FROM edges
         ORDER BY src_id ASC, dst_id ASC",
    )?;
    let edge_rows = edge_stmt.query_map([], |row| {
        Ok(GraphEdge {
            src_id: row.get(0)?,
            dst_id: row.get(1)?,
            relation: row.get(2)?,
            weight: row.get(3)?,
        })
    })?;
    let edges = edge_rows.collect::<Result<Vec<_>, _>>()?;
    Ok(GraphStore {
        entities,
        mentions,
        edges,
    })
}

fn entity_in_space(entity: &EntityRow, space: Option<&str>, mentions: &[MentionRow]) -> bool {
    let Some(space) = space else {
        return true;
    };
    entity.space == space
        || mentions.iter().any(|mention| {
            mention.entity_id == entity.id && mention.space.as_deref() == Some(space)
        })
}

fn node_from(entity: &EntityRow, mentions: &[MentionRow]) -> GraphNode {
    let mut doc_ids = Vec::new();
    let mut memory_ids = Vec::new();
    for mention in mentions.iter().filter(|item| item.entity_id == entity.id) {
        if mention.target_kind == "doc" {
            push_unique(&mut doc_ids, &mention.target_id);
        } else if mention.target_kind == "memory" {
            push_unique(&mut memory_ids, &mention.target_id);
        }
    }
    doc_ids.sort();
    memory_ids.sort();
    GraphNode {
        id: entity.id.clone(),
        name: entity.name.clone(),
        kind: entity.kind.clone(),
        space: entity.space.clone(),
        mention_count: entity.mention_count,
        doc_ids,
        memory_ids,
    }
}

fn best_match<'a>(entities: &'a [EntityRow], needle: &str) -> Option<&'a EntityRow> {
    let mut matches: Vec<&EntityRow> = entities
        .iter()
        .filter(|entity| entity.norm_name == needle || entity.norm_name.contains(needle))
        .collect();
    matches.sort_by(|left, right| {
        let left_exact = left.norm_name == needle;
        let right_exact = right.norm_name == needle;
        right_exact
            .cmp(&left_exact)
            .then(right.mention_count.cmp(&left.mention_count))
            .then(left.norm_name.len().cmp(&right.norm_name.len()))
            .then(left.name.cmp(&right.name))
    });
    matches.into_iter().next()
}

fn adjacency_map(edges: &[GraphEdge]) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for edge in edges {
        map.entry(edge.src_id.clone())
            .or_default()
            .push(edge.dst_id.clone());
        map.entry(edge.dst_id.clone())
            .or_default()
            .push(edge.src_id.clone());
    }
    for neighbors in map.values_mut() {
        neighbors.sort();
        neighbors.dedup();
    }
    map
}

fn walk_neighbors(
    start: &str,
    adjacency: &HashMap<String, Vec<String>>,
    entities: &[EntityRow],
    hops: usize,
    limit: usize,
) -> Vec<String> {
    if hops == 0 || limit == 0 {
        return Vec::new();
    }
    let mut visited = HashSet::new();
    visited.insert(start.to_string());
    let mut frontier = vec![start.to_string()];
    let mut neighbors = Vec::new();
    for _ in 0..hops {
        let mut next = Vec::new();
        for node in &frontier {
            let Some(adjacent) = adjacency.get(node) else {
                continue;
            };
            let mut ordered = adjacent.clone();
            ordered.sort_by(|left, right| {
                display_name(entities, left).cmp(&display_name(entities, right))
            });
            for candidate in ordered {
                if !visited.insert(candidate.clone()) {
                    continue;
                }
                neighbors.push(candidate.clone());
                next.push(candidate);
                if neighbors.len() == limit {
                    return neighbors;
                }
            }
        }
        frontier = next;
    }
    neighbors
}

fn display_name(entities: &[EntityRow], id: &str) -> String {
    entities
        .iter()
        .find(|entity| entity.id == id)
        .map(|entity| entity.name.clone())
        .unwrap_or_else(|| id.to_string())
}

fn union_links(matched: &GraphNode, nodes: &[GraphNode]) -> (Vec<String>, Vec<String>) {
    let mut doc_ids = matched.doc_ids.clone();
    let mut memory_ids = matched.memory_ids.clone();
    for node in nodes {
        for id in &node.doc_ids {
            push_unique(&mut doc_ids, id);
        }
        for id in &node.memory_ids {
            push_unique(&mut memory_ids, id);
        }
    }
    doc_ids.sort();
    memory_ids.sort();
    (doc_ids, memory_ids)
}

fn scan_terms(text: &str, found: &mut HashMap<String, Candidate>, next_index: &mut usize) {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if is_token_char(chars[index]) {
            let start = index;
            index += 1;
            while index < chars.len() && is_token_char(chars[index]) {
                index += 1;
            }
            let raw: String = chars[start..index].iter().collect();
            let trimmed = raw.trim_matches(|ch| ch == '-' || ch == '_');
            if let Some(rank) = term_rank(trimmed) {
                consider(found, trimmed, "term", rank, *next_index, next_index);
            }
        } else {
            index += 1;
        }
    }
}

fn scan_cjk(text: &str, found: &mut HashMap<String, Candidate>, next_index: &mut usize) {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if is_cjk_han(chars[index]) {
            let start = index;
            index += 1;
            while index < chars.len() && is_cjk_han(chars[index]) {
                index += 1;
            }
            let trimmed = trim_particles(&chars[start..index]);
            if (2..=8).contains(&trimmed.len()) {
                let name: String = trimmed.iter().collect();
                consider(found, &name, "term", 4, *next_index, next_index);
            }
        } else {
            index += 1;
        }
    }
}

fn consider(
    found: &mut HashMap<String, Candidate>,
    name: &str,
    kind: &'static str,
    rank: u8,
    index: usize,
    next_index: &mut usize,
) {
    let display = name.trim();
    if display.is_empty() || display.chars().count() > 80 {
        return;
    }
    let norm = normalize_entity_name(display);
    if norm.is_empty() {
        return;
    }
    *next_index = next_index.saturating_add(1);
    match found.get_mut(&norm) {
        Some(existing) if rank < existing.rank => {
            existing.kind = kind;
            existing.rank = rank;
            existing.name = prefer_name(&existing.name, display);
        }
        Some(existing) => {
            existing.name = prefer_name(&existing.name, display);
        }
        None => {
            found.insert(
                norm,
                Candidate {
                    name: display.to_string(),
                    kind,
                    rank,
                    index,
                },
            );
        }
    }
}

fn term_rank(token: &str) -> Option<u8> {
    if token.is_empty() || token.chars().count() > 64 {
        return None;
    }
    let lower = token.to_ascii_lowercase();
    if is_stopword(&lower) || !token.chars().any(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    if token.contains('-') || token.contains('_') {
        let parts: Vec<&str> = token
            .split(['-', '_'])
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() < 2 {
            return None;
        }
        if parts
            .iter()
            .all(|part| is_stopword(&part.to_ascii_lowercase()))
        {
            return None;
        }
        let alnum = token
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .count();
        return (alnum >= 3).then_some(2);
    }
    let chars: Vec<char> = token.chars().collect();
    if chars.len() < 2 {
        return None;
    }
    let has_upper = chars.iter().any(|ch| ch.is_ascii_uppercase());
    let has_lower = chars.iter().any(|ch| ch.is_ascii_lowercase());
    let has_digit = chars.iter().any(|ch| ch.is_ascii_digit());
    let all_upperish = chars
        .iter()
        .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit());
    let internal_cap = chars
        .windows(2)
        .any(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase());
    if all_upperish && has_upper {
        return Some(2);
    }
    if internal_cap || (has_upper && has_lower && has_digit) {
        return Some(2);
    }
    if chars[0].is_ascii_uppercase()
        && chars[1..].iter().all(|ch| ch.is_ascii_lowercase())
        && chars.len() >= 4
    {
        return Some(3);
    }
    None
}

fn is_stopword(word: &str) -> bool {
    STOPWORDS.binary_search(&word).is_ok()
}

fn is_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
}

fn is_cjk_particle(ch: char) -> bool {
    matches!(
        ch,
        '的' | '了'
            | '和'
            | '与'
            | '在'
            | '是'
            | '为'
            | '及'
            | '或'
            | '等'
            | '中'
            | '对'
            | '将'
            | '把'
            | '被'
            | '从'
            | '到'
            | '以'
            | '而'
            | '但'
            | '并'
            | '其'
            | '这'
            | '那'
            | '就'
            | '也'
            | '都'
            | '还'
            | '很'
            | '更'
            | '最'
            | '个'
            | '之'
    )
}

fn trim_particles(run: &[char]) -> &[char] {
    let mut start = 0;
    let mut end = run.len();
    while start < end && is_cjk_particle(run[start]) {
        start += 1;
    }
    while end > start && is_cjk_particle(run[end - 1]) {
        end -= 1;
    }
    &run[start..end]
}

fn tag_name(tag: &str) -> &str {
    tag.trim().trim_start_matches('#')
}

fn prefer_kind<'a>(current: &'a str, incoming: &'a str) -> &'a str {
    if kind_rank(incoming) < kind_rank(current) {
        incoming
    } else {
        current
    }
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "wikilink" => 0,
        "tag" => 1,
        "term" => 2,
        _ => 3,
    }
}

fn prefer_name(current: &str, incoming: &str) -> String {
    let incoming_caps = uppercase_count(incoming);
    let current_caps = uppercase_count(current);
    if incoming_caps > current_caps
        || (incoming_caps == current_caps && incoming.chars().count() > current.chars().count())
    {
        incoming.to_string()
    } else {
        current.to_string()
    }
}

fn uppercase_count(name: &str) -> usize {
    name.chars().filter(|ch| ch.is_uppercase()).count()
}

fn entity_id(norm: &str) -> String {
    let digest = Sha256::digest(norm.as_bytes());
    let encoded = hex::encode(&digest[..8]);
    format!("ent_{encoded}")
}

fn space_or_general(space: &str) -> &str {
    let trimmed = space.trim();
    if trimmed.is_empty() {
        "general"
    } else {
        trimmed
    }
}

fn push_unique(out: &mut Vec<String>, value: &str) {
    if !out.iter().any(|existing| existing == value) {
        out.push(value.to_string());
    }
}

fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwords_stay_sorted_for_binary_search() {
        let mut words = STOPWORDS.to_vec();
        words.sort_unstable();
        words.dedup();
        assert_eq!(words, STOPWORDS);
    }
}
