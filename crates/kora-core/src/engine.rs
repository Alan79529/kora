//! Process-safe facade over the vault, search, memory, graph, and glossary.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};

use crate::db::with_immediate_tx;
use crate::embedder::{encode_f32_le, Embedder};
use crate::glossary::{export_domain_glossary, DomainGlossary};
use crate::graph::{
    graph_neighbors, graph_snapshot_with_options as snapshot_with_options,
    rebuild_graph as rebuild_graph_store, sync_document_graph, sync_memory_graph, unlink_target,
    GraphNeighborhood, GraphRebuildReport, GraphSnapshot, GraphSnapshotOptions,
};
use crate::memory::{
    approve_inbox_item, compile_briefing, create_memory, delete_memory, find_conflict_candidates,
    list_inbox, list_memories, propose_memory, recall_memories, reject_inbox_item, set_pin,
    supersede_memory, ConflictCandidate, CreateMemoryInput, InboxItem, MemoryBriefing, MemoryHit,
    MemoryRecord, ProposeMemoryInput,
};
use crate::onnx_embedder::auto_embedder;
use crate::paths::KoraPaths;
use crate::search::{hybrid_search, SearchHit, SearchQuery};
use crate::vault::{
    self, extract_inline_tags, get_note, ingest_file, list_notes, list_spaces, NoteDetail,
    NoteInput, NoteRecord, SpaceSummary,
};
use crate::{open_db, KoraError, KoraResult};

pub use crate::vault::FolderImportReport;

/// Result of rewriting stored dense vectors with the active embedder.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EmbeddingReindexReport {
    pub chunks_reindexed: usize,
    pub memories_reindexed: usize,
    pub embedder_model: String,
    pub dim: usize,
}

/// Live background embedding-upgrade progress for `/health` and the desktop banner.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReindexProgress {
    pub active: bool,
    pub completed: usize,
    pub total: usize,
    pub embedder_model: String,
}

struct ReindexActiveGuard {
    progress: Arc<Mutex<ReindexProgress>>,
}

impl Drop for ReindexActiveGuard {
    fn drop(&mut self) {
        self.progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active = false;
    }
}

/// Counts and paths for one open Kora home.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KoraStatus {
    pub kora_home: String,
    pub note_count: i64,
    pub active_memory_count: i64,
    pub inbox_count: i64,
    pub entity_count: i64,
    pub edge_count: i64,
    pub spaces: Vec<SpaceSummary>,
    pub embedder_model: String,
}

/// Shared engine for the desktop app and `kora-mcp`.
///
/// The SQLite connection sits behind a mutex, opened with WAL and a 5s busy
/// timeout, so two processes can share one `$KORA_HOME`.
pub struct KoraEngine {
    paths: KoraPaths,
    embedder: Box<dyn Embedder>,
    conn: Mutex<Connection>,
    reindex_progress: Arc<Mutex<ReindexProgress>>,
}

impl KoraEngine {
    /// Open `root`, or the resolved default home when `root` is `None`.
    pub fn open(root: Option<&Path>, embedder: Box<dyn Embedder>) -> KoraResult<Self> {
        Self::open_with_embedder(root, embedder)
    }

    /// Open the vault with an explicit embedder.
    ///
    /// Opening is instant: dimension mismatches are reported by
    /// [`Self::needs_embedding_reindex`] and upgraded in the background via
    /// [`Self::spawn_background_reindex`] / [`Self::reindex_embeddings_batched`].
    pub fn open_with_embedder(
        root: Option<&Path>,
        embedder: Box<dyn Embedder>,
    ) -> KoraResult<Self> {
        let paths = KoraPaths::resolve(root)?;
        let conn = open_db(&paths)?;
        let embedder_model = embedder.model_name().to_string();
        Ok(Self {
            paths,
            embedder,
            conn: Mutex::new(conn),
            reindex_progress: Arc::new(Mutex::new(ReindexProgress {
                active: false,
                completed: 0,
                total: 0,
                embedder_model,
            })),
        })
    }

    /// Open the vault and auto-select a local ONNX embedder when model files exist.
    ///
    /// Falls back to [`crate::LocalBilingualEmbedder`] when
    /// `$KORA_HOME/models/embedder/` is empty or the model fails to load.
    pub fn open_auto(home: Option<&Path>) -> KoraResult<Self> {
        let paths = KoraPaths::resolve(home)?;
        let embedder = auto_embedder(&paths);
        Self::open_with_embedder(Some(paths.root.as_path()), embedder)
    }

    /// Recursively import Markdown / text / PDF files from an Obsidian vault or folder.
    pub fn import_folder(
        &self,
        dir: &Path,
        space: Option<&str>,
        max_files: usize,
    ) -> KoraResult<FolderImportReport> {
        let conn = self.lock()?;
        let report = vault::import_folder(
            &conn,
            &self.paths,
            self.embedder.as_ref(),
            dir,
            space,
            max_files,
        )?;
        for id in &report.doc_ids {
            self.attach_note(&conn, id)?;
        }
        Ok(report)
    }

    pub fn status(&self) -> KoraResult<KoraStatus> {
        let conn = self.lock()?;
        Ok(KoraStatus {
            kora_home: self.paths.root.display().to_string(),
            note_count: scalar(&conn, "SELECT COUNT(*) FROM documents")?,
            active_memory_count: scalar(
                &conn,
                "SELECT COUNT(*) FROM memories WHERE status = 'active'",
            )?,
            inbox_count: scalar(
                &conn,
                "SELECT COUNT(*) FROM memories WHERE status = 'inbox'",
            )?,
            entity_count: scalar(&conn, "SELECT COUNT(*) FROM entities")?,
            edge_count: scalar(&conn, "SELECT COUNT(*) FROM edges")?,
            spaces: list_spaces(&conn)?,
            embedder_model: self.embedder.model_name().to_string(),
        })
    }

    pub fn create_note(&self, input: &NoteInput) -> KoraResult<NoteRecord> {
        let conn = self.lock()?;
        let record = vault::create_note(&conn, &self.paths, self.embedder.as_ref(), input)?;
        self.attach_note(&conn, &record.id)?;
        Ok(record)
    }

    pub fn update_note(&self, id: &str, input: &NoteInput) -> KoraResult<NoteRecord> {
        let conn = self.lock()?;
        let record = vault::update_note(&conn, &self.paths, self.embedder.as_ref(), id, input)?;
        self.attach_note(&conn, &record.id)?;
        Ok(record)
    }

    pub fn get_note(&self, id: &str) -> KoraResult<NoteDetail> {
        let conn = self.lock()?;
        get_note(&conn, &self.paths, id)
    }

    pub fn list_notes(
        &self,
        space_filter: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> KoraResult<Vec<NoteRecord>> {
        let conn = self.lock()?;
        list_notes(&conn, space_filter, limit, offset)
    }

    pub fn delete_note(&self, id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        vault::delete_note(&conn, &self.paths, id)?;
        unlink_target(&conn, "doc", id)
    }

    pub fn list_spaces(&self) -> KoraResult<Vec<SpaceSummary>> {
        let conn = self.lock()?;
        list_spaces(&conn)
    }

    pub fn ingest_file(
        &self,
        src_path: &Path,
        space: &str,
        title_override: Option<&str>,
    ) -> KoraResult<NoteRecord> {
        let conn = self.lock()?;
        let record = ingest_file(
            &conn,
            &self.paths,
            self.embedder.as_ref(),
            src_path,
            space,
            title_override,
        )?;
        self.attach_note(&conn, &record.id)?;
        Ok(record)
    }

    pub fn reindex_document(&self, doc_id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        vault::reindex_document(&conn, &self.paths, self.embedder.as_ref(), doc_id)?;
        self.attach_note(&conn, doc_id)?;
        Ok(())
    }

    pub fn search(&self, query: &SearchQuery) -> KoraResult<Vec<SearchHit>> {
        let conn = self.lock()?;
        hybrid_search(&conn, self.embedder.as_ref(), query)
    }

    pub fn propose_memory(&self, input: &ProposeMemoryInput) -> KoraResult<MemoryRecord> {
        let conn = self.lock()?;
        propose_memory(&conn, self.embedder.as_ref(), input)
    }

    pub fn create_memory(&self, input: &CreateMemoryInput) -> KoraResult<MemoryRecord> {
        let conn = self.lock()?;
        let record = create_memory(&conn, self.embedder.as_ref(), input)?;
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn list_memories(
        &self,
        status_filter: Option<&str>,
        space_filter: Option<&str>,
        include_superseded: bool,
        limit: usize,
    ) -> KoraResult<Vec<MemoryRecord>> {
        let conn = self.lock()?;
        list_memories(
            &conn,
            status_filter,
            space_filter,
            include_superseded,
            limit,
        )
    }

    pub fn list_inbox(&self, space_filter: Option<&str>) -> KoraResult<Vec<InboxItem>> {
        let conn = self.lock()?;
        list_inbox(&conn, space_filter)
    }

    pub fn find_conflict_candidates(
        &self,
        text: &str,
        space: Option<&str>,
        threshold: f32,
        limit: usize,
    ) -> KoraResult<Vec<ConflictCandidate>> {
        let conn = self.lock()?;
        find_conflict_candidates(&conn, self.embedder.as_ref(), text, space, threshold, limit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn approve_inbox_item(
        &self,
        id: &str,
        edited_text: Option<&str>,
        space: Option<&str>,
        kind: Option<&str>,
        pinned: Option<bool>,
        supersedes_id: Option<&str>,
    ) -> KoraResult<MemoryRecord> {
        let conn = self.lock()?;
        let record = approve_inbox_item(
            &conn,
            self.embedder.as_ref(),
            id,
            edited_text,
            space,
            kind,
            pinned,
            supersedes_id,
        )?;
        if let Some(old_id) = supersedes_id {
            unlink_target(&conn, "memory", old_id)?;
        }
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn reject_inbox_item(&self, id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        reject_inbox_item(&conn, id)
    }

    pub fn supersede_memory(
        &self,
        old_id: &str,
        new_input: &CreateMemoryInput,
    ) -> KoraResult<MemoryRecord> {
        let conn = self.lock()?;
        let record = supersede_memory(&conn, self.embedder.as_ref(), old_id, new_input)?;
        unlink_target(&conn, "memory", old_id)?;
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn set_pin(&self, id: &str, pinned: bool) -> KoraResult<MemoryRecord> {
        let conn = self.lock()?;
        set_pin(&conn, id, pinned)
    }

    pub fn delete_memory(&self, id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        delete_memory(&conn, id)
    }

    pub fn recall_memories(
        &self,
        query: &str,
        space: Option<&str>,
        include_superseded: bool,
        limit: usize,
    ) -> KoraResult<Vec<MemoryHit>> {
        let conn = self.lock()?;
        recall_memories(
            &conn,
            self.embedder.as_ref(),
            query,
            space,
            include_superseded,
            limit,
        )
    }

    pub fn compile_briefing(
        &self,
        budget_tokens: usize,
        space: Option<&str>,
    ) -> KoraResult<MemoryBriefing> {
        let conn = self.lock()?;
        compile_briefing(&conn, budget_tokens, space)
    }

    pub fn graph_snapshot(
        &self,
        space: Option<&str>,
        max_nodes: usize,
    ) -> KoraResult<GraphSnapshot> {
        self.graph_snapshot_with_options(space, max_nodes, false, 1, None)
    }

    pub fn graph_snapshot_with_options(
        &self,
        space: Option<&str>,
        max_nodes: usize,
        include_notes: bool,
        min_mentions: i64,
        kinds: Option<&[String]>,
    ) -> KoraResult<GraphSnapshot> {
        let conn = self.lock()?;
        snapshot_with_options(
            &conn,
            GraphSnapshotOptions {
                space,
                max_nodes,
                include_notes,
                min_mentions,
                kinds,
            },
        )
    }

    pub fn rebuild_graph(&self) -> KoraResult<GraphRebuildReport> {
        let conn = self.lock()?;
        rebuild_graph_store(&conn, &self.paths)
    }

    pub fn kora_home(&self) -> &Path {
        &self.paths.root
    }

    pub fn graph_neighbors(
        &self,
        entity_query: &str,
        hops: usize,
        limit: usize,
    ) -> KoraResult<GraphNeighborhood> {
        let conn = self.lock()?;
        graph_neighbors(&conn, entity_query, hops, limit)
    }

    pub fn export_glossary(
        &self,
        space: Option<&str>,
        budget_tokens: usize,
    ) -> KoraResult<DomainGlossary> {
        let conn = self.lock()?;
        export_domain_glossary(&conn, space, budget_tokens)
    }

    /// Re-embed every live chunk and memory with the active embedder.
    pub fn reindex_embeddings(&self) -> KoraResult<EmbeddingReindexReport> {
        self.reindex_embeddings_batched(16)
    }

    /// True when stored chunk/memory vectors do not match the active embedder width.
    ///
    /// Hash fallback never reports a need to shrink a wider neural index.
    pub fn needs_embedding_reindex(&self) -> KoraResult<bool> {
        let expected = self.embedder.dim().saturating_mul(4);
        let mismatched = {
            let conn = self.lock()?;
            mismatched_embedding_byte_len(&conn, expected)?
        };
        let Some(stored) = mismatched else {
            return Ok(false);
        };
        if self.embedder.model_name() == crate::LocalBilingualEmbedder::MODEL && stored > expected {
            eprintln!(
                "kora-core: stored embeddings are {stored} bytes but hash embedder expects {expected} bytes; skipping reindex"
            );
            return Ok(false);
        }
        Ok(true)
    }

    /// Snapshot of background embedding-upgrade progress.
    #[must_use]
    pub fn reindex_progress(&self) -> ReindexProgress {
        self.reindex_progress
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Re-embed chunks and memories in small batches without holding the DB lock
    /// across ONNX / hash inference.
    pub fn reindex_embeddings_batched(
        &self,
        batch_size: usize,
    ) -> KoraResult<EmbeddingReindexReport> {
        let batch_size = batch_size.max(1);
        {
            let mut progress = self
                .reindex_progress
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if progress.active {
                return Ok(self.empty_reindex_report());
            }
            progress.active = true;
            progress.completed = 0;
            progress.total = 0;
            progress.embedder_model = self.embedder.model_name().to_string();
        }
        let _guard = ReindexActiveGuard {
            progress: Arc::clone(&self.reindex_progress),
        };

        let (chunks, memories) = {
            let conn = self.lock()?;
            (
                load_chunk_reindex_rows(&conn)?,
                load_memory_reindex_rows(&conn)?,
            )
        };
        let total = chunks.len() + memories.len();
        {
            let mut progress = self
                .reindex_progress
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            progress.total = total;
        }

        let dim = self.embedder.dim();
        let model = self.embedder.model_name().to_string();
        let mut chunks_reindexed = 0usize;
        for batch in chunks.chunks(batch_size) {
            let updates: Vec<(i64, Vec<u8>)> = batch
                .iter()
                .map(|row| {
                    let text = chunk_embed_text(&row.title, &row.heading, &row.text);
                    (row.id, encode_f32_le(&self.embedder.embed(&text)))
                })
                .collect();
            {
                let conn = self.lock()?;
                with_immediate_tx(&conn, |tx| {
                    for (chunk_id, vector) in &updates {
                        tx.execute(
                            "INSERT INTO chunk_vectors (chunk_id, dim, model, vector)
                             VALUES (?1, ?2, ?3, ?4)
                             ON CONFLICT(chunk_id) DO UPDATE SET
                                dim = excluded.dim,
                                model = excluded.model,
                                vector = excluded.vector",
                            params![chunk_id, dim as i64, model, vector],
                        )?;
                    }
                    Ok(())
                })?;
            }
            chunks_reindexed += updates.len();
            {
                let mut progress = self
                    .reindex_progress
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                progress.completed += updates.len();
            }
        }

        let mut memories_reindexed = 0usize;
        for batch in memories.chunks(batch_size) {
            let updates: Vec<(String, Vec<u8>)> = batch
                .iter()
                .map(|row| {
                    (
                        row.id.clone(),
                        encode_f32_le(&self.embedder.embed(&row.text)),
                    )
                })
                .collect();
            {
                let conn = self.lock()?;
                with_immediate_tx(&conn, |tx| {
                    for (id, vector) in &updates {
                        tx.execute(
                            "UPDATE memories SET vector = ?1 WHERE id = ?2",
                            params![vector, id],
                        )?;
                    }
                    Ok(())
                })?;
            }
            memories_reindexed += updates.len();
            {
                let mut progress = self
                    .reindex_progress
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                progress.completed += updates.len();
            }
        }

        Ok(EmbeddingReindexReport {
            chunks_reindexed,
            memories_reindexed,
            embedder_model: model,
            dim,
        })
    }

    /// If stored vectors don't match the active embedder, spawn one background
    /// upgrade thread. Concurrent HTTP / search traffic is not blocked.
    pub fn spawn_background_reindex(self: &Arc<Self>) {
        if !self.needs_embedding_reindex().unwrap_or(false) {
            return;
        }
        eprintln!(
            "kora-core: stored embeddings need upgrade to {} dim {}; spawning background reindex",
            self.embedder.model_name(),
            self.embedder.dim()
        );
        let engine = Arc::clone(self);
        if let Err(err) = std::thread::Builder::new()
            .name("kora-embed-reindex".to_string())
            .spawn(move || {
                if let Err(err) = engine.reindex_embeddings_batched(16) {
                    eprintln!("kora-core: background embedding reindex failed: {err}");
                }
            })
        {
            eprintln!("kora-core: failed to spawn background reindex: {err}");
        }
    }

    fn empty_reindex_report(&self) -> EmbeddingReindexReport {
        EmbeddingReindexReport {
            chunks_reindexed: 0,
            memories_reindexed: 0,
            embedder_model: self.embedder.model_name().to_string(),
            dim: self.embedder.dim(),
        }
    }

    fn attach_note(&self, conn: &Connection, id: &str) -> KoraResult<()> {
        let detail = get_note(conn, &self.paths, id)?;
        let mut tags = detail.meta.tags;
        for tag in extract_inline_tags(&detail.body) {
            if !tags.iter().any(|existing| existing == &tag) {
                tags.push(tag);
            }
        }
        sync_document_graph(
            conn,
            &detail.meta.id,
            &detail.meta.space,
            &detail.meta.title,
            &detail.body,
            &tags,
            &detail.wikilinks,
        )?;
        Ok(())
    }

    fn lock(&self) -> KoraResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| KoraError::invalid("kora database lock poisoned"))
    }
}

fn scalar(conn: &Connection, sql: &str) -> KoraResult<i64> {
    conn.query_row(sql, [], |row| row.get(0))
        .map_err(KoraError::from)
}

fn mismatched_embedding_byte_len(conn: &Connection, expected: usize) -> KoraResult<Option<usize>> {
    let expected = i64::try_from(expected).unwrap_or(i64::MAX);
    let chunk: Option<i64> = conn
        .query_row(
            "SELECT length(vector) FROM chunk_vectors WHERE length(vector) != ?1 LIMIT 1",
            [expected],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(len) = chunk {
        return Ok(usize::try_from(len).ok());
    }
    let memory: Option<i64> = conn
        .query_row(
            "SELECT length(vector) FROM memories WHERE vector IS NOT NULL AND length(vector) != ?1 LIMIT 1",
            [expected],
            |row| row.get(0),
        )
        .optional()?;
    Ok(memory.and_then(|len| usize::try_from(len).ok()))
}

struct ChunkReindexRow {
    id: i64,
    title: String,
    heading: String,
    text: String,
}

struct MemoryReindexRow {
    id: String,
    text: String,
}

fn load_chunk_reindex_rows(conn: &Connection) -> KoraResult<Vec<ChunkReindexRow>> {
    let mut stmt = conn.prepare(
        "SELECT c.id, d.title, c.heading, c.text
         FROM chunks c
         JOIN documents d ON d.id = c.doc_id
         ORDER BY c.id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(ChunkReindexRow {
            id: row.get(0)?,
            title: row.get(1)?,
            heading: row.get(2)?,
            text: row.get(3)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn load_memory_reindex_rows(conn: &Connection) -> KoraResult<Vec<MemoryReindexRow>> {
    let mut stmt = conn.prepare("SELECT id, text FROM memories ORDER BY id ASC")?;
    let rows = stmt.query_map([], |row| {
        Ok(MemoryReindexRow {
            id: row.get(0)?,
            text: row.get(1)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn chunk_embed_text(title: &str, heading: &str, text: &str) -> String {
    if heading.is_empty() {
        format!("{title}\n{text}")
    } else {
        format!("{title}\n{heading}\n{text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<KoraEngine>();
    }

    #[test]
    fn open_auto_falls_back_to_local_embedder() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let engine = KoraEngine::open_auto(Some(dir.path())).expect("open_auto");
        let status = engine.status().expect("status");
        assert_eq!(status.embedder_model, crate::LocalBilingualEmbedder::MODEL);
    }

    struct FixedDimEmbedder {
        dim: usize,
        name: &'static str,
    }

    impl Embedder for FixedDimEmbedder {
        fn model_name(&self) -> &str {
            self.name
        }

        fn dim(&self) -> usize {
            self.dim
        }

        fn embed(&self, text: &str) -> Vec<f32> {
            let mut vector = vec![0.0f32; self.dim];
            if self.dim == 0 {
                return vector;
            }
            let weight = (text.len() as f32) + 1.0;
            vector[0] = weight;
            if self.dim > 1 {
                vector[1] = weight.sqrt();
            }
            crate::embedder::l2_normalize(&mut vector);
            vector
        }
    }

    #[test]
    fn reindex_and_open_upgrade_stored_embedding_width() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        {
            let engine =
                KoraEngine::open(Some(dir.path()), Box::new(crate::LocalBilingualEmbedder))
                    .expect("open 384");
            engine
                .create_note(&crate::NoteInput {
                    title: "Reindex Note".to_string(),
                    body: "MAPPO 无人机轨迹规划".to_string(),
                    space: "general".to_string(),
                    tags: vec![],
                    source: "human".to_string(),
                })
                .expect("note");
            engine
                .create_memory(&crate::CreateMemoryInput {
                    text: "Prefer hybrid search for CJK queries.".to_string(),
                    kind: Some("preference".to_string()),
                    space: Some("general".to_string()),
                    importance: None,
                    source_agent: None,
                    source_doc_ids: vec![],
                    supersedes_hint: None,
                    pinned: false,
                })
                .expect("memory");
        }
        let engine = KoraEngine::open_with_embedder(
            Some(dir.path()),
            Box::new(FixedDimEmbedder {
                dim: 16,
                name: "fixed-dim-16",
            }),
        )
        .expect("open 16");
        assert!(
            engine.needs_embedding_reindex().expect("needs reindex"),
            "opening a wider/narrower embedder must not block on reindex"
        );
        assert!(!engine.reindex_progress().active);
        let conn = crate::open_db(&crate::KoraPaths::from_root(dir.path())).expect("db");
        let chunk_len: i64 = conn
            .query_row(
                "SELECT length(vector) FROM chunk_vectors LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("chunk bytes");
        assert_eq!(
            chunk_len,
            384 * 4,
            "open_with_embedder must not reindex synchronously"
        );
        let report = engine.reindex_embeddings().expect("reindex");
        assert_eq!(report.dim, 16);
        assert_eq!(report.embedder_model, "fixed-dim-16");
        assert!(report.chunks_reindexed >= 1);
        assert!(report.memories_reindexed >= 1);
        assert!(!engine.needs_embedding_reindex().expect("after reindex"));
        assert!(!engine.reindex_progress().active);
        let chunk_len: i64 = conn
            .query_row(
                "SELECT length(vector) FROM chunk_vectors LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("chunk bytes after");
        assert_eq!(chunk_len, 64);
    }

    #[test]
    fn hash_embedder_does_not_shrink_a_wider_neural_index() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        {
            let engine = KoraEngine::open_with_embedder(
                Some(dir.path()),
                Box::new(FixedDimEmbedder {
                    dim: 512,
                    name: "neural-512",
                }),
            )
            .expect("open 512");
            engine
                .create_note(&crate::NoteInput {
                    title: "Wide vectors".to_string(),
                    body: "MAPPO 无人机".to_string(),
                    space: "general".to_string(),
                    tags: vec![],
                    source: "human".to_string(),
                })
                .expect("note");
        }
        let engine = KoraEngine::open(Some(dir.path()), Box::new(crate::LocalBilingualEmbedder))
            .expect("open hash");
        assert!(
            !engine.needs_embedding_reindex().expect("needs"),
            "hash fallback must not shrink a wider neural index"
        );
    }
}
