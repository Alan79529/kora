//! Lightweight entity graph over notes and active memories.

use std::collections::{HashMap, HashSet};

use chrono::SecondsFormat;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::db::with_immediate_tx;
use crate::paths::KoraPaths;
use crate::tokenizer::is_cjk_han;
use crate::vault::{extract_inline_tags, extract_wikilinks, get_note};
use crate::{KoraError, KoraResult};

const MAX_ENTITIES_PER_TARGET: usize = 10;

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

const NOISE_STOPWORDS: &[&str] = &[
    "alpine",
    "args",
    "async",
    "await",
    "base",
    "bash",
    "bat",
    "bin",
    "branch",
    "celery",
    "check",
    "class",
    "client",
    "code",
    "conf",
    "config",
    "const",
    "control",
    "css",
    "ctrl",
    "data",
    "date",
    "db",
    "debug",
    "default",
    "delete",
    "deploy",
    "desktop",
    "developer",
    "docs",
    "draft",
    "edge",
    "entry",
    "env",
    "error",
    "export",
    "extractor",
    "false",
    "file",
    "files",
    "final",
    "fixme",
    "folders",
    "func",
    "functions",
    "get",
    "html",
    "http",
    "https",
    "id",
    "impl",
    "import",
    "info",
    "init",
    "item",
    "json",
    "lib",
    "list",
    "main",
    "manager",
    "mod",
    "module",
    "na",
    "name",
    "node",
    "none",
    "notes",
    "null",
    "number",
    "object",
    "ok",
    "option",
    "parser",
    "path",
    "pkg",
    "post",
    "private",
    "proc",
    "public",
    "put",
    "query",
    "redis",
    "result",
    "return",
    "router",
    "run",
    "server",
    "service",
    "session",
    "sop",
    "spec",
    "src",
    "static",
    "status",
    "string",
    "struct",
    "temp",
    "test",
    "tests",
    "text",
    "time",
    "tmp",
    "todo",
    "toml",
    "true",
    "type",
    "uri",
    "url",
    "user",
    "util",
    "v1",
    "v2",
    "v3",
    "warn",
    "xml",
    "xx",
    "yaml",
];

const PRESERVE_TERMS: &[&str] = &[
    "agent",
    "aoi",
    "api",
    "bm25",
    "cli",
    "cuda",
    "cursor",
    "docker",
    "dpo",
    "gpu",
    "graph",
    "grpo",
    "kora",
    "kubernetes",
    "llm",
    "lora",
    "mappo",
    "matd3",
    "mcp",
    "mec",
    "memory",
    "multi-uav",
    "onnx",
    "pytorch",
    "qwen",
    "rag",
    "rrf",
    "rtx",
    "rust",
    "sdk",
    "sft",
    "sqlite",
    "tauri",
    "transformer",
    "whisper",
];

/// A note that wikilinks to the current document.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BacklinkRef {
    pub doc_id: String,
    pub title: String,
    pub space: String,
}

/// Offline candidate for wrapping an existing term as a `[[wikilink]]`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WikilinkSuggestion {
    pub term: String,
    pub target_doc_id: Option<String>,
    pub occurrences: usize,
}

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

/// Counts after a full graph rebuild from notes and active memories.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GraphRebuildReport {
    pub notes_indexed: usize,
    pub memories_indexed: usize,
    pub entity_count: usize,
    pub edge_count: usize,
}

/// Filters for [`graph_snapshot_with_options`].
#[derive(Debug, Clone, Copy)]
pub struct GraphSnapshotOptions<'a> {
    pub space: Option<&'a str>,
    pub max_nodes: usize,
    pub include_notes: bool,
    pub min_mentions: i64,
    pub kinds: Option<&'a [String]>,
}

impl Default for GraphSnapshotOptions<'_> {
    fn default() -> Self {
        Self {
            space: None,
            max_nodes: 120,
            include_notes: false,
            min_mentions: 1,
            kinds: None,
        }
    }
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

struct NoteRow {
    id: String,
    title: String,
    space: String,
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
    let prose = strip_non_prose(text);
    let link_source = strip_inline_code(&strip_yaml_and_fences(text));
    scan_terms(&prose, &mut found, &mut next_index);
    scan_cjk(&prose, &mut found, &mut next_index);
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
    for tag in extract_inline_tags(&link_source) {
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
    for link in extract_wikilinks(&link_source) {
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
    graph_snapshot_with_options(
        conn,
        GraphSnapshotOptions {
            space,
            max_nodes,
            include_notes: false,
            min_mentions: 1,
            kinds: None,
        },
    )
}

/// Snapshot with optional note nodes, mention floor, and kind filters.
pub fn graph_snapshot_with_options(
    conn: &Connection,
    options: GraphSnapshotOptions<'_>,
) -> KoraResult<GraphSnapshot> {
    if options.max_nodes == 0 {
        return Ok(GraphSnapshot {
            nodes: Vec::new(),
            edges: Vec::new(),
        });
    }
    let min_mentions = options.min_mentions.max(1);
    let kinds = options.kinds.filter(|list| !list.is_empty());
    let include_notes = options.include_notes
        || kinds
            .map(|list| list.iter().any(|kind| kind.eq_ignore_ascii_case("note")))
            .unwrap_or(false);
    let entity_kinds: Option<Vec<String>> = kinds.map(|list| {
        list.iter()
            .filter(|kind| !kind.eq_ignore_ascii_case("note"))
            .map(|kind| kind.to_ascii_lowercase())
            .collect()
    });
    let notes = if include_notes {
        load_snapshot_notes(conn, options.space, (options.max_nodes / 2).max(1))?
    } else {
        Vec::new()
    };
    let remaining = options.max_nodes.saturating_sub(notes.len());
    let entities = load_snapshot_entities(
        conn,
        options.space,
        remaining,
        min_mentions,
        entity_kinds.as_deref(),
    )?;
    let ids: Vec<String> = entities.iter().map(|entity| entity.id.clone()).collect();
    let included: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mentions = load_mentions_for(conn, &ids)?;
    let doc_ids: Vec<String> = notes.iter().map(|note| note.id.clone()).collect();
    let doc_mentions = load_doc_entity_ids(conn, &doc_ids)?;
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for note in &notes {
        let note_id = format!("note:{}", note.id);
        let linked = doc_mentions.get(&note.id).map(Vec::as_slice).unwrap_or(&[]);
        let mut mention_edges = 0_i64;
        for entity_id in linked {
            if included.contains(entity_id.as_str()) {
                edges.push(GraphEdge {
                    src_id: note_id.clone(),
                    dst_id: entity_id.clone(),
                    relation: "mentions".to_string(),
                    weight: 1.0,
                });
                mention_edges += 1;
            }
        }
        nodes.push(GraphNode {
            id: note_id,
            name: note.title.clone(),
            kind: "note".to_string(),
            space: note.space.clone(),
            mention_count: mention_edges,
            doc_ids: vec![note.id.clone()],
            memory_ids: Vec::new(),
        });
    }
    nodes.extend(
        entities
            .iter()
            .map(|entity| node_from_mentions(entity, &mentions)),
    );
    edges.extend(load_internal_edges(conn, &ids)?);
    Ok(GraphSnapshot { nodes, edges })
}

/// Clear the graph and re-index every stored note plus every active memory.
pub fn rebuild_graph(conn: &Connection, paths: &KoraPaths) -> KoraResult<GraphRebuildReport> {
    let doc_ids = {
        let mut stmt = conn.prepare("SELECT id FROM documents ORDER BY id ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut docs = Vec::new();
    for id in &doc_ids {
        let detail = get_note(conn, paths, id)?;
        let mut tags = detail.meta.tags;
        for tag in extract_inline_tags(&detail.body) {
            if !tags.iter().any(|existing| existing == &tag) {
                tags.push(tag);
            }
        }
        let corpus = if detail.meta.title.trim().is_empty() {
            detail.body
        } else {
            format!("{}\n{}", detail.meta.title, detail.body)
        };
        docs.push((
            detail.meta.id,
            detail.meta.space,
            corpus,
            tags,
            detail.wikilinks,
        ));
    }
    let memories = {
        let mut stmt = conn.prepare(
            "SELECT id, space, text FROM memories WHERE status = 'active' ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    with_immediate_tx(conn, |tx| {
        tx.execute("DELETE FROM edges", [])?;
        tx.execute("DELETE FROM entity_mentions", [])?;
        tx.execute("DELETE FROM entities", [])?;
        for (id, space, corpus, tags, wikilinks) in &docs {
            index_target(tx, "doc", id, space, corpus, tags, wikilinks)?;
        }
        for (id, space, text) in &memories {
            index_target(tx, "memory", id, space, text, &[], &[])?;
        }
        Ok(())
    })?;

    let entity_count = count_rows(conn, "SELECT COUNT(*) FROM entities")?;
    let edge_count = count_rows(conn, "SELECT COUNT(*) FROM edges")?;
    Ok(GraphRebuildReport {
        notes_indexed: docs.len(),
        memories_indexed: memories.len(),
        entity_count,
        edge_count,
    })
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
    with_immediate_tx(conn, |tx| {
        index_target(tx, target_kind, target_id, space, text, tags, wikilinks)
    })
}

fn index_target(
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
    let mut affected = mention_ids(conn, target_kind, target_id)?;
    remove_target_rows(conn, target_kind, target_id)?;
    for (name, kind) in &extracted {
        let entity_id = upsert_entity(conn, name, kind, &space)?;
        conn.execute(
            "INSERT OR IGNORE INTO entity_mentions (entity_id, target_kind, target_id)
             VALUES (?1, ?2, ?3)",
            params![entity_id, target_kind, target_id],
        )?;
    }
    let ids = mention_ids(conn, target_kind, target_id)?;
    for id in &ids {
        if !affected.iter().any(|existing| existing == id) {
            affected.push(id.clone());
        }
    }
    refresh_counts_for(conn, &affected)?;
    insert_pairs(conn, target_id, &ids)?;
    Ok(ids.len())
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
    min_mentions: i64,
    kinds: Option<&[String]>,
) -> KoraResult<Vec<EntityRow>> {
    if max_nodes == 0 {
        return Ok(Vec::new());
    }
    if let Some(kinds) = kinds {
        if kinds.is_empty() {
            return Ok(Vec::new());
        }
    }
    let limit = i64::try_from(max_nodes).unwrap_or(i64::MAX);
    let mut sql = String::from(
        "SELECT id, name, kind, space, mention_count
         FROM entities e
         WHERE e.mention_count >= ?1",
    );
    let mut values: Vec<rusqlite::types::Value> =
        vec![rusqlite::types::Value::Integer(min_mentions)];
    if let Some(kinds) = kinds {
        let start = values.len() + 1;
        sql.push_str(" AND lower(e.kind) IN (");
        sql.push_str(&sql_placeholders_from(start, kinds.len()));
        sql.push(')');
        for kind in kinds {
            values.push(rusqlite::types::Value::Text(kind.to_ascii_lowercase()));
        }
    }
    if let Some(space) = space {
        let idx = values.len() + 1;
        sql.push_str(&format!(
            " AND (
                e.space = ?{idx}
                OR EXISTS (
                    SELECT 1
                    FROM entity_mentions m
                    LEFT JOIN documents d
                      ON m.target_kind = 'doc' AND d.id = m.target_id
                    LEFT JOIN memories mem
                      ON m.target_kind = 'memory' AND mem.id = m.target_id
                    WHERE m.entity_id = e.id
                      AND (d.space = ?{idx} OR mem.space = ?{idx})
                )
             )"
        ));
        values.push(rusqlite::types::Value::Text(space.to_string()));
    }
    let limit_idx = values.len() + 1;
    sql.push_str(&format!(
        " ORDER BY mention_count DESC, name ASC, id ASC LIMIT ?{limit_idx}"
    ));
    values.push(rusqlite::types::Value::Integer(limit));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(values), entity_from_row)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn load_snapshot_notes(
    conn: &Connection,
    space: Option<&str>,
    limit: usize,
) -> KoraResult<Vec<NoteRow>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT d.id, d.title, d.space
         FROM documents d
         WHERE (?1 IS NULL OR d.space = ?1)
         ORDER BY (
             SELECT COUNT(*) FROM entity_mentions m
             WHERE m.target_kind = 'doc' AND m.target_id = d.id
         ) DESC, d.updated_at DESC, d.id ASC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![space, limit], |row| {
        Ok(NoteRow {
            id: row.get(0)?,
            title: row.get(1)?,
            space: row.get(2)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

fn load_doc_entity_ids(
    conn: &Connection,
    doc_ids: &[String],
) -> KoraResult<HashMap<String, Vec<String>>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    if doc_ids.is_empty() {
        return Ok(map);
    }
    let placeholders = sql_placeholders(doc_ids.len());
    let mut stmt = conn.prepare(&format!(
        "SELECT target_id, entity_id
         FROM entity_mentions
         WHERE target_kind = 'doc' AND target_id IN ({placeholders})
         ORDER BY target_id ASC, entity_id ASC"
    ))?;
    let rows = stmt.query_map(params_from_iter(doc_ids.iter()), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (doc_id, entity_id) = row?;
        map.entry(doc_id).or_default().push(entity_id);
    }
    Ok(map)
}

fn count_rows(conn: &Connection, sql: &str) -> KoraResult<usize> {
    let count: i64 = conn.query_row(sql, [], |row| row.get(0))?;
    Ok(usize::try_from(count.max(0)).unwrap_or(0))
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
    sql_placeholders_from(1, count)
}

fn sql_placeholders_from(start: usize, count: usize) -> String {
    (start..start.saturating_add(count))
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
    let preserved = is_preserved(&lower);
    if !preserved && is_noisy_term(token, &lower) {
        return None;
    }
    if (is_stopword(&lower) || is_noise_stopword(&lower)) && !preserved {
        return None;
    }
    if !token.chars().any(|ch| ch.is_ascii_alphabetic()) {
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
        if parts.iter().all(|part| {
            is_stopword(&part.to_ascii_lowercase()) || is_noise_stopword(&part.to_ascii_lowercase())
        }) && !preserved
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
    if preserved {
        return Some(2);
    }
    None
}

fn is_stopword(word: &str) -> bool {
    STOPWORDS.binary_search(&word).is_ok()
}

fn is_noise_stopword(word: &str) -> bool {
    NOISE_STOPWORDS.binary_search(&word).is_ok()
}

fn is_preserved(word: &str) -> bool {
    PRESERVE_TERMS.binary_search(&word).is_ok()
}

fn is_noisy_term(token: &str, lower: &str) -> bool {
    if is_preserved(lower) {
        return false;
    }
    let mut chars = token.chars();
    if chars.next().is_some_and(|ch| ch.is_ascii_digit()) {
        return true;
    }
    if token.contains('_') {
        return true;
    }
    if token.chars().filter(|ch| *ch == '-').count() >= 2 {
        return true;
    }
    false
}

/// Drop YAML, fenced/inline code, URLs, file paths, and markdown-link URLs.
pub fn strip_non_prose(text: &str) -> String {
    strip_inline_code_urls_paths_and_md_links(&strip_yaml_and_fences(text))
}

fn strip_yaml_and_fences(text: &str) -> String {
    strip_fenced_code(strip_leading_frontmatter(text))
}

fn strip_leading_frontmatter(text: &str) -> &str {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return text;
    };
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return text;
    }
    let mut consumed = first.len();
    for line in lines {
        consumed += line.len();
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return text.get(consumed..).unwrap_or("");
        }
    }
    text
}

fn strip_fenced_code(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    let mut at_line_start = true;
    while index < chars.len() {
        if at_line_start {
            let mut cursor = index;
            let mut indent = 0;
            while cursor < chars.len() && chars[cursor] == ' ' && indent < 3 {
                cursor += 1;
                indent += 1;
            }
            if let Some(fence_char) = chars
                .get(cursor)
                .copied()
                .filter(|ch| *ch == '`' || *ch == '~')
            {
                let mut fence_end = cursor;
                while fence_end < chars.len() && chars[fence_end] == fence_char {
                    fence_end += 1;
                }
                if fence_end - cursor >= 3 {
                    let mut scan = fence_end;
                    while scan < chars.len() && chars[scan] != '\n' {
                        scan += 1;
                    }
                    if scan < chars.len() {
                        scan += 1;
                    }
                    index = skip_closing_fence(&chars, scan, fence_char);
                    at_line_start = true;
                    out.push('\n');
                    continue;
                }
            }
        }
        let ch = chars[index];
        out.push(ch);
        at_line_start = ch == '\n';
        index += 1;
    }
    out
}

fn skip_closing_fence(chars: &[char], mut index: usize, fence_char: char) -> usize {
    let mut at_line_start = true;
    while index < chars.len() {
        if at_line_start {
            let mut cursor = index;
            let mut indent = 0;
            while cursor < chars.len() && chars[cursor] == ' ' && indent < 3 {
                cursor += 1;
                indent += 1;
            }
            let mut fence_end = cursor;
            while fence_end < chars.len() && chars[fence_end] == fence_char {
                fence_end += 1;
            }
            if fence_end - cursor >= 3 {
                let mut rest = fence_end;
                while rest < chars.len() && chars[rest] != '\n' {
                    if !chars[rest].is_whitespace() {
                        break;
                    }
                    rest += 1;
                }
                if rest >= chars.len() || chars[rest] == '\n' || rest == fence_end {
                    while rest < chars.len() && chars[rest] != '\n' {
                        rest += 1;
                    }
                    if rest < chars.len() {
                        rest += 1;
                    }
                    return rest;
                }
            }
        }
        at_line_start = chars[index] == '\n';
        index += 1;
    }
    chars.len()
}

fn strip_inline_code(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '`' {
            index += 1;
            while index < chars.len() && chars[index] != '`' && chars[index] != '\n' {
                index += 1;
            }
            if index < chars.len() && chars[index] == '`' {
                index += 1;
            }
            out.push(' ');
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn strip_inline_code_urls_paths_and_md_links(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '[' && chars.get(index + 1) != Some(&'[') {
            if let Some((label, end)) = parse_markdown_link(&chars, index) {
                out.push_str(&label);
                index = end;
                continue;
            }
        }
        if chars[index] == '`' {
            index += 1;
            while index < chars.len() && chars[index] != '`' && chars[index] != '\n' {
                index += 1;
            }
            if index < chars.len() && chars[index] == '`' {
                index += 1;
            }
            out.push(' ');
            continue;
        }
        if starts_with_ci(&chars, index, "https://") || starts_with_ci(&chars, index, "http://") {
            while index < chars.len() && !chars[index].is_whitespace() {
                index += 1;
            }
            out.push(' ');
            continue;
        }
        if is_path_token_start(&chars, index) {
            let end = token_end(&chars, index);
            let token: String = chars[index..end].iter().collect();
            if token.contains('/') || token.contains('\\') {
                index = end;
                out.push(' ');
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn parse_markdown_link(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut index = start + 1;
    while index < chars.len() && chars[index] != ']' && chars[index] != '\n' {
        index += 1;
    }
    if index >= chars.len() || chars[index] != ']' {
        return None;
    }
    let label: String = chars[start + 1..index].iter().collect();
    index += 1;
    if chars.get(index) != Some(&'(') {
        return None;
    }
    index += 1;
    while index < chars.len() && chars[index] != ')' && chars[index] != '\n' {
        index += 1;
    }
    if index >= chars.len() || chars[index] != ')' {
        return None;
    }
    Some((label, index + 1))
}

fn starts_with_ci(chars: &[char], start: usize, prefix: &str) -> bool {
    let prefix: Vec<char> = prefix.chars().collect();
    if start + prefix.len() > chars.len() {
        return false;
    }
    chars[start..start + prefix.len()]
        .iter()
        .zip(prefix)
        .all(|(ch, expected)| ch.eq_ignore_ascii_case(&expected))
}

fn is_path_token_start(chars: &[char], index: usize) -> bool {
    !chars[index].is_whitespace()
        && (index == 0 || chars[index - 1].is_whitespace() || matches!(chars[index - 1], '(' | '['))
}

fn token_end(chars: &[char], start: usize) -> usize {
    let mut index = start;
    while index < chars.len() && !chars[index].is_whitespace() {
        index += 1;
    }
    index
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

/// Notes that mention a wikilink matching this document's id or title.
pub fn get_backlinks(conn: &Connection, doc_id: &str) -> KoraResult<Vec<BacklinkRef>> {
    let title: Option<String> = conn
        .query_row(
            "SELECT title FROM documents WHERE id = ?1",
            [doc_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(title) = title else {
        return Err(KoraError::NotFound {
            id: doc_id.to_string(),
        });
    };
    let id_norm = normalize_entity_name(doc_id);
    let title_norm = normalize_entity_name(&title);
    let mut stmt = conn.prepare(
        "SELECT DISTINCT d.id, d.title, d.space, d.updated_at
         FROM documents d
         JOIN entity_mentions m
           ON m.target_kind = 'doc' AND m.target_id = d.id
         JOIN entities e ON e.id = m.entity_id
         WHERE d.id != ?1
           AND e.kind = 'wikilink'
           AND (e.norm_name = ?2 OR e.norm_name = ?3)
         ORDER BY d.updated_at DESC, d.title ASC, d.id ASC",
    )?;
    let rows = stmt.query_map(params![doc_id, id_norm, title_norm], |row| {
        Ok(BacklinkRef {
            doc_id: row.get(0)?,
            title: row.get(1)?,
            space: row.get(2)?,
        })
    })?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let item = row?;
        if seen.insert(item.doc_id.clone()) {
            out.push(item);
        }
    }
    Ok(out)
}

/// Suggest existing titles and high-signal terms that could become `[[wikilinks]]`.
pub fn suggest_wikilinks(
    conn: &Connection,
    doc_id: Option<&str>,
    body: &str,
    limit: usize,
) -> KoraResult<Vec<WikilinkSuggestion>> {
    let limit = if limit == 0 { 8 } else { limit };
    let prose = strip_for_wikilink_suggest(body);
    let existing: HashSet<String> = extract_wikilinks(body)
        .into_iter()
        .map(|link| link.to_lowercase())
        .collect();
    let mut candidates: HashMap<String, WikilinkCandidate> = HashMap::new();
    collect_title_candidates(conn, doc_id, &mut candidates)?;
    collect_entity_candidates(conn, &mut candidates)?;
    let mut ranked = Vec::new();
    for candidate in candidates.into_values() {
        if existing.contains(&candidate.term.to_lowercase()) {
            continue;
        }
        let occurrences = count_term_occurrences(&prose, &candidate.term);
        if occurrences == 0 {
            continue;
        }
        ranked.push(WikilinkSuggestion {
            term: candidate.term,
            target_doc_id: candidate.target_doc_id,
            occurrences,
        });
    }
    ranked.sort_by(|left, right| {
        right
            .target_doc_id
            .is_some()
            .cmp(&left.target_doc_id.is_some())
            .then_with(|| right.occurrences.cmp(&left.occurrences))
            .then_with(|| {
                right
                    .term
                    .chars()
                    .count()
                    .cmp(&left.term.chars().count())
            })
            .then_with(|| {
                left.term
                    .to_lowercase()
                    .cmp(&right.term.to_lowercase())
            })
    });
    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for item in ranked {
        if seen.insert(item.term.to_lowercase()) {
            deduped.push(item);
        }
        if deduped.len() == limit {
            break;
        }
    }
    Ok(deduped)
}

struct WikilinkCandidate {
    term: String,
    target_doc_id: Option<String>,
}

fn collect_title_candidates(
    conn: &Connection,
    doc_id: Option<&str>,
    candidates: &mut HashMap<String, WikilinkCandidate>,
) -> KoraResult<()> {
    let mut stmt = conn.prepare(
        "SELECT id, title FROM documents
         WHERE (?1 IS NULL OR id != ?1)
         ORDER BY updated_at DESC, id ASC",
    )?;
    let rows = stmt.query_map(params![doc_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, title) = row?;
        let term = title.trim();
        let len = term.chars().count();
        if !(2..=60).contains(&len) {
            continue;
        }
        let key = term.to_lowercase();
        candidates.entry(key).or_insert(WikilinkCandidate {
            term: term.to_string(),
            target_doc_id: Some(id),
        });
    }
    Ok(())
}

fn collect_entity_candidates(
    conn: &Connection,
    candidates: &mut HashMap<String, WikilinkCandidate>,
) -> KoraResult<()> {
    let mut stmt = conn.prepare(
        "SELECT name, kind, mention_count FROM entities
         WHERE kind IN ('wikilink', 'term') AND mention_count >= 2",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (name, _kind, _mention_count) = row?;
        let term = name.trim();
        let len = term.chars().count();
        if !(2..=50).contains(&len) {
            continue;
        }
        let lower = term.to_lowercase();
        if is_stopword(&lower) || is_noise_stopword(&lower) {
            continue;
        }
        candidates.entry(lower).or_insert(WikilinkCandidate {
            term: term.to_string(),
            target_doc_id: None,
        });
    }
    Ok(())
}

fn strip_for_wikilink_suggest(body: &str) -> String {
    let without_links = strip_wikilink_spans(body);
    let without_code = strip_inline_code(&strip_fenced_code(&without_links));
    strip_http_urls(&without_code)
}

fn strip_wikilink_spans(body: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if index + 1 < chars.len() && chars[index] == '[' && chars[index + 1] == '[' {
            let mut end = index + 2;
            while end + 1 < chars.len() && !(chars[end] == ']' && chars[end + 1] == ']') {
                end += 1;
            }
            if end + 1 < chars.len() {
                out.push(' ');
                index = end + 2;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn strip_http_urls(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::new();
    let mut index = 0;
    let bytes = text.as_bytes();
    while index < text.len() {
        let rest_lower = &lower[index..];
        let url_len = if rest_lower.starts_with("https://") {
            Some("https://".len())
        } else if rest_lower.starts_with("http://") {
            Some("http://".len())
        } else {
            None
        };
        if let Some(scheme_len) = url_len {
            let mut end = index + scheme_len;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            out.push(' ');
            index = end;
            continue;
        }
        let ch = text[index..].chars().next().unwrap_or('\0');
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn count_term_occurrences(prose: &str, term: &str) -> usize {
    if term.is_empty() || prose.is_empty() {
        return 0;
    }
    if term.is_ascii() {
        count_ascii_word_occurrences(prose, term)
    } else {
        count_substring_occurrences(prose, term)
    }
}

fn count_ascii_word_occurrences(prose: &str, term: &str) -> usize {
    let haystack: Vec<char> = prose.chars().collect();
    let needle: Vec<char> = term.chars().collect();
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    let mut count = 0usize;
    let mut index = 0usize;
    while index + needle.len() <= haystack.len() {
        let matched = haystack[index..index + needle.len()]
            .iter()
            .zip(needle.iter())
            .all(|(left, right)| left.eq_ignore_ascii_case(right));
        if matched {
            let before_ok = index == 0 || !haystack[index - 1].is_alphanumeric();
            let after = index + needle.len();
            let after_ok = after == haystack.len() || !haystack[after].is_alphanumeric();
            if before_ok && after_ok {
                count += 1;
                index = after;
                continue;
            }
        }
        index += 1;
    }
    count
}

fn count_substring_occurrences(prose: &str, term: &str) -> usize {
    let haystack = prose.to_lowercase();
    let needle = term.to_lowercase();
    if needle.is_empty() {
        return 0;
    }
    haystack.matches(&needle).count()
}

fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedder::LocalBilingualEmbedder;
    use crate::open_db;
    use crate::vault::{create_note, NoteInput};

    #[test]
    fn stopwords_stay_sorted_for_binary_search() {
        let mut words = STOPWORDS.to_vec();
        words.sort_unstable();
        words.dedup();
        assert_eq!(words, STOPWORDS);
        let mut noise = NOISE_STOPWORDS.to_vec();
        noise.sort_unstable();
        noise.dedup();
        assert_eq!(noise, NOISE_STOPWORDS);
        let mut preserve = PRESERVE_TERMS.to_vec();
        preserve.sort_unstable();
        preserve.dedup();
        assert_eq!(preserve, PRESERVE_TERMS);
    }

    #[test]
    fn sql_placeholders_are_one_based() {
        assert_eq!(sql_placeholders(0), "");
        assert_eq!(sql_placeholders(1), "?1");
        assert_eq!(sql_placeholders(3), "?1, ?2, ?3");
        assert_eq!(sql_placeholders_from(3, 2), "?3, ?4");
    }

    #[test]
    fn strip_non_prose_drops_frontmatter_fences_inline_code_and_urls() {
        let text = "---\ntitle: Secret\n---\nHello `JSON_RULES` and https://example.com/foo\n```\n8-jdk-alpine MAPPO\n```\n~~~rust\nhuashan_deploy_folders\n~~~\nSee [Multi-UAV](https://papers.example/uav) plus crates/kora-core/src/graph.rs done.\n";
        let prose = strip_non_prose(text);
        assert!(!prose.contains("title:"), "{prose}");
        assert!(!prose.contains("JSON_RULES"), "{prose}");
        assert!(!prose.contains("https://"), "{prose}");
        assert!(!prose.contains("8-jdk-alpine"), "{prose}");
        assert!(!prose.contains("huashan_deploy_folders"), "{prose}");
        assert!(!prose.contains("crates/kora-core"), "{prose}");
        assert!(prose.contains("Hello"), "{prose}");
        assert!(prose.contains("Multi-UAV"), "{prose}");
        assert!(prose.contains("done."), "{prose}");
    }

    #[test]
    fn scan_terms_rejects_noise_and_keeps_domain_terms() {
        let extracted = extract_entities(
            "8-jdk-alpine huashan_deploy_folders 4-clips JSON_RULES session_id Multi-UAV MEC MAPPO GRPO SQLite",
            &[],
            &[],
        );
        let names: Vec<&str> = extracted.iter().map(|(name, _)| name.as_str()).collect();
        for banned in [
            "8-jdk-alpine",
            "huashan_deploy_folders",
            "4-clips",
            "JSON_RULES",
            "session_id",
        ] {
            assert!(
                !names.contains(&banned),
                "expected {banned} rejected, got {names:?}"
            );
        }
        for kept in ["Multi-UAV", "MEC", "MAPPO", "GRPO", "SQLite"] {
            assert!(
                names.contains(&kept),
                "expected {kept} preserved, got {names:?}"
            );
        }
        let from_inline = extract_entities("see `[[HiddenLink]]` and [[GRPO]]", &[], &[]);
        let inline_names: Vec<&str> = from_inline.iter().map(|(name, _)| name.as_str()).collect();
        assert!(
            !inline_names.contains(&"HiddenLink"),
            "inline-code wikilink leaked: {inline_names:?}"
        );
        assert!(inline_names.contains(&"GRPO"), "{inline_names:?}");
    }

    #[test]
    fn rebuild_graph_clears_stale_entities_and_reindexes() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let paths = KoraPaths::from_root(dir.path());
        let conn = open_db(&paths).expect("open");
        let embedder = LocalBilingualEmbedder;
        create_note(
            &conn,
            &paths,
            &embedder,
            &NoteInput {
                title: "domain".to_string(),
                body: "MAPPO coordinates Multi-UAV MEC.".to_string(),
                space: "uav-mec-rl".to_string(),
                tags: Vec::new(),
                source: "human".to_string(),
            },
        )
        .expect("note");
        conn.execute(
            "INSERT INTO entities (id, name, norm_name, kind, space, mention_count, updated_at)
             VALUES ('ent_stale', 'JSON_RULES', 'json_rules', 'term', 'general', 99, '2020-01-01T00:00:00Z')",
            [],
        )
        .expect("stale");
        let report = rebuild_graph(&conn, &paths).expect("rebuild");
        assert_eq!(report.notes_indexed, 1);
        assert_eq!(report.memories_indexed, 0);
        assert!(report.entity_count >= 2, "{report:?}");
        let snapshot = graph_snapshot(&conn, None, 32).expect("snapshot");
        let names: Vec<&str> = snapshot
            .nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect();
        assert!(!names.contains(&"JSON_RULES"), "{names:?}");
        assert!(names.contains(&"MAPPO"), "{names:?}");
        assert!(names.contains(&"MEC"), "{names:?}");
        assert!(names.contains(&"Multi-UAV"), "{names:?}");
    }

    #[test]
    fn rebuild_graph_leaves_store_untouched_if_a_note_file_is_missing() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let paths = KoraPaths::from_root(dir.path());
        let conn = open_db(&paths).expect("open");
        let embedder = LocalBilingualEmbedder;
        create_note(
            &conn,
            &paths,
            &embedder,
            &NoteInput {
                title: "domain".to_string(),
                body: "MAPPO coordinates Multi-UAV MEC.".to_string(),
                space: "uav-mec-rl".to_string(),
                tags: Vec::new(),
                source: "human".to_string(),
            },
        )
        .expect("note");
        conn.execute(
            "INSERT INTO entities (id, name, norm_name, kind, space, mention_count, updated_at)
             VALUES ('ent_stale', 'JSON_RULES', 'json_rules', 'term', 'general', 99, '2020-01-01T00:00:00Z')",
            [],
        )
        .expect("stale");
        conn.execute(
            "INSERT INTO documents (id, title, space, kind, rel_path, content_hash, tags_json, source, char_count, created_at, updated_at)
             VALUES ('doc_missing', 'gone', 'general', 'note', 'notes/doc_missing.md', 'deadbeef', '[]', 'human', 0, '2020-01-01T00:00:00Z', '2020-01-01T00:00:00Z')",
            [],
        )
        .expect("orphan row");
        assert!(rebuild_graph(&conn, &paths).is_err());
        let stale: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM entities WHERE id = 'ent_stale'",
                [],
                |row| row.get(0),
            )
            .expect("count");
        assert_eq!(stale, 1);
    }

    #[test]
    fn snapshot_with_notes_kinds_and_min_mentions() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let paths = KoraPaths::from_root(dir.path());
        let conn = open_db(&paths).expect("open");
        let embedder = LocalBilingualEmbedder;
        let first = create_note(
            &conn,
            &paths,
            &embedder,
            &NoteInput {
                title: "shared terms".to_string(),
                body: "MAPPO and [[GRPO]] and UniqueOnce.".to_string(),
                space: "small-model-rl".to_string(),
                tags: Vec::new(),
                source: "human".to_string(),
            },
        )
        .expect("first");
        create_note(
            &conn,
            &paths,
            &embedder,
            &NoteInput {
                title: "repeat MAPPO".to_string(),
                body: "MAPPO appears again.".to_string(),
                space: "small-model-rl".to_string(),
                tags: Vec::new(),
                source: "human".to_string(),
            },
        )
        .expect("second");
        rebuild_graph(&conn, &paths).expect("rebuild");

        let with_notes = graph_snapshot_with_options(
            &conn,
            GraphSnapshotOptions {
                space: Some("small-model-rl"),
                max_nodes: 16,
                include_notes: true,
                min_mentions: 1,
                kinds: None,
            },
        )
        .expect("notes snapshot");
        let note_id = format!("note:{}", first.id);
        let note_node = with_notes
            .nodes
            .iter()
            .find(|node| node.id == note_id)
            .expect("note node");
        assert_eq!(note_node.kind, "note");
        assert_eq!(note_node.name, "shared terms");
        assert_eq!(note_node.doc_ids, vec![first.id.clone()]);
        let mappo = with_notes
            .nodes
            .iter()
            .find(|node| node.name == "MAPPO")
            .expect("MAPPO");
        assert!(
            with_notes.edges.iter().any(|edge| {
                edge.src_id == note_id
                    && edge.dst_id == mappo.id
                    && edge.relation == "mentions"
                    && edge.weight == 1.0
            }),
            "edges={:?}",
            with_notes.edges
        );

        let kinds = ["term".to_string()];
        let terms_only = graph_snapshot_with_options(
            &conn,
            GraphSnapshotOptions {
                space: None,
                max_nodes: 16,
                include_notes: false,
                min_mentions: 1,
                kinds: Some(&kinds),
            },
        )
        .expect("kinds");
        assert!(terms_only.nodes.iter().all(|node| node.kind == "term"));
        assert!(terms_only.nodes.iter().any(|node| node.name == "MAPPO"));
        assert!(terms_only.nodes.iter().all(|node| node.name != "GRPO"));

        let filtered = graph_snapshot_with_options(
            &conn,
            GraphSnapshotOptions {
                space: None,
                max_nodes: 16,
                include_notes: false,
                min_mentions: 2,
                kinds: None,
            },
        )
        .expect("min mentions");
        assert!(filtered.nodes.iter().any(|node| node.name == "MAPPO"));
        assert!(filtered
            .nodes
            .iter()
            .all(|node| node.name != "UniqueOnce" && node.mention_count >= 2));
    }

    #[test]
    fn ascii_wikilink_match_respects_word_boundaries() {
        assert_eq!(count_term_occurrences("main email domain", "AI"), 0);
        assert_eq!(count_term_occurrences("use AI for MAPPO", "AI"), 1);
        assert_eq!(count_term_occurrences("无人机轨迹规划", "轨迹"), 1);
    }
}
