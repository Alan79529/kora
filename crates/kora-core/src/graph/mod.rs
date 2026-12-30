//! Lightweight entity graph over notes and active memories.

mod extract;
mod query;
mod wikilinks;

use chrono::SecondsFormat;
use rusqlite::{params, params_from_iter, Connection};
use sha2::{Digest, Sha256};

use crate::db::with_immediate_tx;
use crate::paths::KoraPaths;
use crate::vault::{extract_inline_tags, get_note};
use crate::{KoraError, KoraResult};

use extract::prefer_name;
use query::sql_placeholders;

pub use extract::{extract_entities, strip_non_prose};
pub use query::{graph_neighbors, graph_snapshot, graph_snapshot_with_options};
pub use wikilinks::{get_backlinks, suggest_wikilinks};

pub(crate) use extract::normalize_entity_name;

const MAX_ENTITIES_PER_TARGET: usize = 10;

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

fn count_rows(conn: &Connection, sql: &str) -> KoraResult<usize> {
    let count: i64 = conn.query_row(sql, [], |row| row.get(0))?;
    Ok(usize::try_from(count.max(0)).unwrap_or(0))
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
}
