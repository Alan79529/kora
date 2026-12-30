use std::collections::{HashMap, HashSet};

use rusqlite::{params, params_from_iter, Connection};

use crate::{KoraError, KoraResult};

use super::{
    normalize_entity_name, GraphEdge, GraphNeighborhood, GraphNode, GraphSnapshot,
    GraphSnapshotOptions,
};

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

pub(super) fn sql_placeholders(count: usize) -> String {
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

fn push_unique(out: &mut Vec<String>, value: &str) {
    if !out.iter().any(|existing| existing == value) {
        out.push(value.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedder::LocalBilingualEmbedder;
    use crate::graph::rebuild_graph;
    use crate::open_db;
    use crate::paths::KoraPaths;
    use crate::vault::{create_note, NoteInput};

    #[test]
    fn sql_placeholders_are_one_based() {
        assert_eq!(sql_placeholders(0), "");
        assert_eq!(sql_placeholders(1), "?1");
        assert_eq!(sql_placeholders(3), "?1, ?2, ?3");
        assert_eq!(sql_placeholders_from(3, 2), "?3, ?4");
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
}
