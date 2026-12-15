//! Process-safe facade over the vault, search, memory, graph, and glossary.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::Connection;

use crate::embedder::Embedder;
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
}

impl KoraEngine {
    /// Open `root`, or the resolved default home when `root` is `None`.
    pub fn open(root: Option<&Path>, embedder: Box<dyn Embedder>) -> KoraResult<Self> {
        let paths = KoraPaths::resolve(root)?;
        let conn = open_db(&paths)?;
        Ok(Self {
            paths,
            embedder,
            conn: Mutex::new(conn),
        })
    }

    /// Open the vault and auto-select a local ONNX embedder when model files exist.
    ///
    /// Falls back to [`crate::LocalBilingualEmbedder`] when
    /// `$KORA_HOME/models/embedder/` is empty or the `onnx` feature is off.
    pub fn open_auto(home: Option<&Path>) -> KoraResult<Self> {
        let paths = KoraPaths::resolve(home)?;
        let embedder = auto_embedder(&paths);
        Self::open(Some(paths.root.as_path()), embedder)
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
}
