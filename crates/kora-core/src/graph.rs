//! Lightweight entity graph over notes and active memories.

use std::collections::{HashMap, HashSet};

use chrono::SecondsFormat;
use rusqlite::{params, params_from_iter, Connection};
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

#[derive(Clone)]
struct EntityRow {
    id: String,
    name: String,
    kind: String,
    space: String,
    mention_count: i64,
}

type MentionMap = HashMap<String, (Vec<String>, Vec<String>)>;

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
    let entities = load_snapshot_entities(conn, space, max_nodes)?;
    let ids: Vec<String> = entities.iter().map(|entity| entity.id.clone()).collect();
    let mentions = load_mentions_for(conn, &ids)?;
    let nodes = entities
        .iter()
        .map(|entity| node_from_mentions(entity, &mentions))
        .collect();
    let edges = load_internal_edges(conn, &ids)?;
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
    let Some(matched) = match_entity(conn, &needle)? else {
        return Err(KoraError::NotFound {
            id: entity_query.to_string(),
        });
    };
    let neighbor_ids = walk_neighbors_sql(conn, &matched.id, hops.min(2), limit)?;
    let mut visited_ids = neighbor_ids.clone();
    visited_ids.push(matched.id.clone());
    let mentions = load_mentions_for(conn, &visited_ids)?;
    let entity_map = load_entities_by_ids(conn, &visited_ids)?;
    let nodes = neighbor_ids
        .iter()
        .filter_map(|id| {
            entity_map
                .get(id)
                .map(|entity| node_from_mentions(entity, &mentions))
        })
        .collect::<Vec<_>>();
    let edges = load_internal_edges(conn, &visited_ids)?;
    let matched_node = node_from_mentions(&matched, &mentions);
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
        let affected = mention_ids(tx, target_kind, target_id)?;
        remove_target_rows(tx, target_kind, target_id)?;
        refresh_counts_for(tx, &affected)?;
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
        let mut affected = mention_ids(tx, target_kind, target_id)?;
        remove_target_rows(tx, target_kind, target_id)?;
        for (name, kind) in &extracted {
            let entity_id = upsert_entity(tx, name, kind, &space)?;
            tx.execute(
                "INSERT OR IGNORE INTO entity_mentions (entity_id, target_kind, target_id)
                 VALUES (?1, ?2, ?3)",
                params![entity_id, target_kind, target_id],
            )?;
        }
        let ids = mention_ids(tx, target_kind, target_id)?;
        for id in &ids {
            if !affected.iter().any(|existing| existing == id) {
                affected.push(id.clone());
            }
        }
        refresh_counts_for(tx, &affected)?;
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

fn refresh_counts_for(conn: &Connection, ids: &[String]) -> KoraResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let placeholders = sql_placeholders(ids.len());
    conn.execute(
        &format!(
            "UPDATE entities
             SET mention_count = (
                 SELECT COUNT(*) FROM entity_mentions WHERE entity_id = entities.id
             )
             WHERE id IN ({placeholders})"
        ),
        params_from_iter(ids.iter()),
    )?;
    conn.execute(
        &format!(
            "DELETE FROM entities
             WHERE id IN ({placeholders})
               AND NOT EXISTS (
                   SELECT 1 FROM entity_mentions WHERE entity_id = entities.id
               )"
        ),
        params_from_iter(ids.iter()),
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

fn load_snapshot_entities(
    conn: &Connection,
    space: Option<&str>,
    max_nodes: usize,
) -> KoraResult<Vec<EntityRow>> {
    let limit = i64::try_from(max_nodes).unwrap_or(i64::MAX);
    if let Some(space) = space {
        let mut stmt = conn.prepare(
            "SELECT id, name, kind, space, mention_count
             FROM entities e
             WHERE e.space = ?1
                OR EXISTS (
                    SELECT 1
                    FROM entity_mentions m
                    LEFT JOIN documents d
                      ON m.target_kind = 'doc' AND d.id = m.target_id
                    LEFT JOIN memories mem
                      ON m.target_kind = 'memory' AND mem.id = m.target_id
                    WHERE m.entity_id = e.id
                      AND (d.space = ?1 OR mem.space = ?1)
                )
             ORDER BY mention_count DESC, name ASC, id ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![space, limit], entity_from_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, name, kind, space, mention_count
             FROM entities
             ORDER BY mention_count DESC, name ASC, id ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], entity_from_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}

fn load_mentions_for(conn: &Connection, ids: &[String]) -> KoraResult<MentionMap> {
    let mut mentions = MentionMap::new();
    if ids.is_empty() {
        return Ok(mentions);
    }
    let placeholders = sql_placeholders(ids.len());
    let mut stmt = conn.prepare(&format!(
        "SELECT entity_id, target_kind, target_id
         FROM entity_mentions
         WHERE entity_id IN ({placeholders})
         ORDER BY entity_id ASC, target_id ASC"
    ))?;
    let rows = stmt.query_map(params_from_iter(ids.iter()), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (entity_id, target_kind, target_id) = row?;
        let entry = mentions.entry(entity_id).or_default();
        if target_kind == "doc" {
            push_unique(&mut entry.0, &target_id);
        } else if target_kind == "memory" {
            push_unique(&mut entry.1, &target_id);
        }
    }
    for (doc_ids, memory_ids) in mentions.values_mut() {
        doc_ids.sort();
        memory_ids.sort();
    }
    Ok(mentions)
}

fn node_from_mentions(entity: &EntityRow, mentions: &MentionMap) -> GraphNode {
    let (doc_ids, memory_ids) = mentions.get(&entity.id).cloned().unwrap_or_default();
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

fn load_internal_edges(conn: &Connection, ids: &[String]) -> KoraResult<Vec<GraphEdge>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = sql_placeholders(ids.len());
    let mut stmt = conn.prepare(&format!(
        "SELECT src_id, dst_id, relation, weight
         FROM edges
         WHERE src_id IN ({placeholders}) AND dst_id IN ({placeholders})
         ORDER BY src_id ASC, dst_id ASC"
    ))?;
    let rows = stmt.query_map(params_from_iter(ids.iter()), |row| {
        Ok(GraphEdge {
            src_id: row.get(0)?,
            dst_id: row.get(1)?,
            relation: row.get(2)?,
            weight: row.get(3)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn match_entity(conn: &Connection, needle: &str) -> KoraResult<Option<EntityRow>> {
    let mut exact = conn.prepare(
        "SELECT id, name, kind, space, mention_count
         FROM entities
         WHERE norm_name = ?1",
    )?;
    let mut rows = exact.query(params![needle])?;
    if let Some(row) = rows.next()? {
        return Ok(Some(entity_from_row(row)?));
    }
    let mut fuzzy = conn.prepare(
        "SELECT id, name, kind, space, mention_count
         FROM entities
         WHERE instr(norm_name, ?1) > 0
         ORDER BY mention_count DESC, length(norm_name) ASC, name ASC
         LIMIT 1",
    )?;
    let mut rows = fuzzy.query(params![needle])?;
    if let Some(row) = rows.next()? {
        Ok(Some(entity_from_row(row)?))
    } else {
        Ok(None)
    }
}

fn walk_neighbors_sql(
    conn: &Connection,
    start: &str,
    hops: usize,
    limit: usize,
) -> KoraResult<Vec<String>> {
    if hops == 0 || limit == 0 {
        return Ok(Vec::new());
    }
    let mut visited = HashSet::new();
    visited.insert(start.to_string());
    let mut frontier = vec![start.to_string()];
    let mut neighbors = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for _ in 0..hops {
        let adjacency = load_adjacency_for(conn, &frontier)?;
        fill_entity_names(conn, adjacency.values().flatten(), &mut names)?;
        let mut next = Vec::new();
        for node in &frontier {
            let Some(adjacent) = adjacency.get(node) else {
                continue;
            };
            let mut ordered = adjacent.clone();
            ordered.sort_by(|left, right| {
                entity_display_name(&names, left).cmp(entity_display_name(&names, right))
            });
            for candidate in ordered {
                if !visited.insert(candidate.clone()) {
                    continue;
                }
                neighbors.push(candidate.clone());
                next.push(candidate);
                if neighbors.len() == limit {
                    return Ok(neighbors);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    Ok(neighbors)
}

fn load_adjacency_for(
    conn: &Connection,
    frontier: &[String],
) -> KoraResult<HashMap<String, Vec<String>>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    if frontier.is_empty() {
        return Ok(map);
    }
    let placeholders = sql_placeholders(frontier.len());
    let mut stmt = conn.prepare(&format!(
        "SELECT src_id, dst_id
         FROM edges
         WHERE src_id IN ({placeholders}) OR dst_id IN ({placeholders})"
    ))?;
    let frontier_set: HashSet<&str> = frontier.iter().map(String::as_str).collect();
    let mut rows = stmt.query(params_from_iter(frontier.iter()))?;
    while let Some(row) = rows.next()? {
        let src: String = row.get(0)?;
        let dst: String = row.get(1)?;
        if frontier_set.contains(src.as_str()) {
            map.entry(src.clone()).or_default().push(dst.clone());
        }
        if frontier_set.contains(dst.as_str()) {
            map.entry(dst).or_default().push(src);
        }
    }
    for adjacent in map.values_mut() {
        adjacent.sort();
        adjacent.dedup();
    }
    Ok(map)
}

fn fill_entity_names<'a, I>(
    conn: &Connection,
    ids: I,
    names: &mut HashMap<String, String>,
) -> KoraResult<()>
where
    I: IntoIterator<Item = &'a String>,
{
    let missing: Vec<String> = ids
        .into_iter()
        .filter(|id| !names.contains_key(*id))
        .cloned()
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let mut unique = missing;
    unique.sort();
    unique.dedup();
    let placeholders = sql_placeholders(unique.len());
    let mut stmt = conn.prepare(&format!(
        "SELECT id, name FROM entities WHERE id IN ({placeholders})"
    ))?;
    let rows = stmt.query_map(params_from_iter(unique.iter()), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, name) = row?;
        names.insert(id, name);
    }
    Ok(())
}

fn entity_display_name<'a>(names: &'a HashMap<String, String>, id: &'a str) -> &'a str {
    names.get(id).map(String::as_str).unwrap_or(id)
}

fn load_entities_by_ids(
    conn: &Connection,
    ids: &[String],
) -> KoraResult<HashMap<String, EntityRow>> {
    let mut map = HashMap::new();
    if ids.is_empty() {
        return Ok(map);
    }
    let placeholders = sql_placeholders(ids.len());
    let mut stmt = conn.prepare(&format!(
        "SELECT id, name, kind, space, mention_count
         FROM entities
         WHERE id IN ({placeholders})"
    ))?;
    let rows = stmt.query_map(params_from_iter(ids.iter()), entity_from_row)?;
    for row in rows {
        let entity = row?;
        map.insert(entity.id.clone(), entity);
    }
    Ok(map)
}

fn entity_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<EntityRow> {
    Ok(EntityRow {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        space: row.get(3)?,
        mention_count: row.get(4)?,
    })
}

fn sql_placeholders(count: usize) -> String {
    (1..=count)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ")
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

    #[test]
    fn sql_placeholders_are_one_based() {
        assert_eq!(sql_placeholders(0), "");
        assert_eq!(sql_placeholders(1), "?1");
        assert_eq!(sql_placeholders(3), "?1, ?2, ?3");
    }
}
