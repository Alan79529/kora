//! Process-safe facade over the vault, search, memory, graph, and glossary.

mod dream;
mod memory;
mod notes;
mod reindex;
mod search;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::Connection;

use crate::embedder::Embedder;
use crate::gate::{lazy_auto_gate, KoraGate, NoopKoraGate};
use crate::glossary::{export_domain_glossary, export_domain_glossary_for_context, DomainGlossary};
use crate::graph::{
    graph_neighbors, graph_snapshot_with_options as snapshot_with_options,
    rebuild_graph as rebuild_graph_store, GraphNeighborhood, GraphRebuildReport, GraphSnapshot,
    GraphSnapshotOptions,
};
use crate::onnx_embedder::{auto_embedder, lazy_auto_embedder};
use crate::paths::KoraPaths;
use crate::vault::{list_spaces, SpaceSummary};
use crate::{open_db, KoraError, KoraResult};

pub use crate::vault::FolderImportReport;
pub use memory::{MemoryProposalAnalysis, MemoryProposalRelation};
#[allow(unused_imports)]
pub(crate) use reindex::{
    reindex_backoff_ms, REINDEX_BACKOFF_INITIAL_MS, REINDEX_BACKOFF_MAX_MS, REINDEX_CIRCUIT_AFTER,
};
pub use reindex::{EmbeddingReindexReport, ReindexProgress};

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
    /// Present when a local Kora-Gate pack is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_model: Option<String>,
    /// Cheap change token: row counts + `MAX(updated_at)` + `SUM(access_count)`.
    pub state_fingerprint: String,
}

/// Shared engine for the desktop app and `kora-mcp`.
///
/// The SQLite connection sits behind a mutex, opened with WAL and a 5s busy
/// timeout, so two processes can share one `$KORA_HOME`.
pub struct KoraEngine {
    paths: KoraPaths,
    embedder: Box<dyn Embedder>,
    gate: Box<dyn KoraGate>,
    conn: Mutex<Connection>,
    reindex_progress: Arc<Mutex<ReindexProgress>>,
    reindex_running: Arc<AtomicBool>,
    rescan_requested: Arc<AtomicBool>,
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
            gate: Box::new(NoopKoraGate),
            conn: Mutex::new(conn),
            reindex_progress: Arc::new(Mutex::new(ReindexProgress {
                active: false,
                completed: 0,
                total: 0,
                embedder_model,
            })),
            reindex_running: Arc::new(AtomicBool::new(false)),
            rescan_requested: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Replace the System-1 gate. Used by tests and by [`Self::open_auto`] /
    /// [`Self::open_auto_lazy`].
    #[must_use]
    pub fn with_gate(mut self, gate: Box<dyn KoraGate>) -> Self {
        self.gate = gate;
        self
    }

    /// Open the vault and auto-select a local ONNX embedder when model files exist.
    ///
    /// Falls back to [`crate::LocalBilingualEmbedder`] when
    /// `$KORA_HOME/models/embedder/` is empty or the model fails to load.
    pub fn open_auto(home: Option<&Path>) -> KoraResult<Self> {
        let paths = KoraPaths::resolve(home)?;
        let embedder = auto_embedder(&paths);
        let gate = lazy_auto_gate(&paths);
        Ok(Self::open_with_embedder(Some(paths.root.as_path()), embedder)?.with_gate(gate))
    }

    /// Open the vault without loading ONNX until the first embed call.
    pub fn open_auto_lazy(home: Option<&Path>) -> KoraResult<Self> {
        let paths = KoraPaths::resolve(home)?;
        let embedder = lazy_auto_embedder(&paths);
        let gate = lazy_auto_gate(&paths);
        Ok(Self::open_with_embedder(Some(paths.root.as_path()), embedder)?.with_gate(gate))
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
            gate_model: self
                .gate
                .is_active()
                .then(|| self.gate.model_name().to_string()),
            state_fingerprint: state_fingerprint(&conn)?,
        })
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

    pub fn export_glossary_for_context(
        &self,
        space: Option<&str>,
        active_doc_id: Option<&str>,
        extra_hotwords: &[String],
        budget_tokens: usize,
    ) -> KoraResult<DomainGlossary> {
        let conn = self.lock()?;
        export_domain_glossary_for_context(
            &conn,
            space,
            active_doc_id,
            extra_hotwords,
            budget_tokens,
        )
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

/// Cheap vault signature so Desktop / MCP clients can detect any write,
/// including `access_count` recall reinforcement that does not bump `updated_at`.
fn state_fingerprint(conn: &Connection) -> KoraResult<String> {
    conn.query_row(
        "SELECT
            (SELECT COUNT(*) FROM documents),
            (SELECT COUNT(*) FROM memories),
            (SELECT COUNT(*) FROM memories WHERE status = 'inbox'),
            (SELECT COUNT(*) FROM memories WHERE status = 'active'),
            (SELECT COALESCE(MAX(updated_at), '') FROM documents),
            (SELECT COALESCE(MAX(updated_at), '') FROM memories),
            (SELECT CAST(COALESCE(SUM(access_count), 0) AS INTEGER) FROM memories)",
        [],
        |row| {
            let documents: i64 = row.get(0)?;
            let memories: i64 = row.get(1)?;
            let inbox: i64 = row.get(2)?;
            let active: i64 = row.get(3)?;
            let documents_updated: String = row.get(4)?;
            let memories_updated: String = row.get(5)?;
            let access_sum: i64 = row.get(6)?;
            Ok(format!(
                "d{documents}:m{memories}:i{inbox}:a{active}:du{documents_updated}:mu{memories_updated}:ac{access_sum}"
            ))
        },
    )
    .map_err(KoraError::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::ProposeMemoryInput;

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

    #[test]
    fn state_fingerprint_changes_on_propose_approve_and_recall() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let engine = KoraEngine::open(Some(dir.path()), Box::new(crate::LocalBilingualEmbedder))
            .expect("open");
        let empty = engine.status().expect("empty status").state_fingerprint;

        let proposed = engine
            .propose_memory(&ProposeMemoryInput {
                text: "I prefer MAPPO for UAV trajectory planning.".to_string(),
                kind: Some("preference".to_string()),
                space: Some("general".to_string()),
                ..ProposeMemoryInput::default()
            })
            .expect("propose");
        let after_propose = engine.status().expect("proposed status").state_fingerprint;
        assert_ne!(
            empty, after_propose,
            "proposing an inbox memory must change the fingerprint"
        );

        engine
            .approve_inbox_item(&proposed.id, None, None, None, None, None)
            .expect("approve");
        let after_approve = engine.status().expect("approved status").state_fingerprint;
        assert_ne!(
            after_propose, after_approve,
            "approving an inbox memory must change the fingerprint"
        );

        let hits = engine
            .recall_memories("MAPPO UAV trajectory", None, false, 5)
            .expect("recall");
        assert!(!hits.is_empty(), "recall should hit the approved memory");
        let after_recall = engine.status().expect("recalled status").state_fingerprint;
        assert_ne!(
            after_approve, after_recall,
            "recall reinforcement (access_count) must change the fingerprint"
        );
    }
}
