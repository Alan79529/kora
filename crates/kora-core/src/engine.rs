//! Process-safe facade over the vault, search, memory, graph, and glossary.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};

use crate::db::with_immediate_tx;
use crate::dream::{
    blocked_text_preview, dream_pull as pull_dream_batch,
    export_whisper_correction_pairs as export_whisper_pairs, mark_events_processed,
    reject_low_quality_proposal, relation_label_name, DreamBlockedProposal, DreamCommitInput,
    DreamCommitReport, DreamPullBatch, DreamPullOptions, WhisperCorrectionPair,
};
use crate::embedder::{encode_f32_le, Embedder, PendingEmbedder};
use crate::gate::{
    lazy_auto_gate, GateDecision, GateLabel, KoraGate, NoopKoraGate, RelationDecision,
    RelationLabel, SafetyDecision, SafetyLabel,
};
use crate::glossary::{export_domain_glossary, export_domain_glossary_for_context, DomainGlossary};
use crate::graph::{
    get_backlinks, graph_neighbors, graph_snapshot_with_options as snapshot_with_options,
    rebuild_graph as rebuild_graph_store, suggest_wikilinks, sync_document_graph,
    sync_memory_graph, unlink_target, BacklinkRef, GraphNeighborhood, GraphNode,
    GraphRebuildReport, GraphSnapshot, GraphSnapshotOptions, WikilinkSuggestion,
};
use crate::ingest::{
    collect_l0_events, commit_raw_events, count_raw_events, ingest_status,
    list_unconsolidated_events, mark_events_consolidated, redact_secrets, IngestReport,
    L0IngestConfig, L0IngestStatus, RawEvent,
};
use crate::memory::{
    add_memory_relation, apply_memory_update, approve_prepared, commit_draft, compile_briefing,
    compile_context_from_vector, delete_memory, find_conflict_candidates_from_vector, list_inbox,
    list_memories, list_memory_relations, prepare_creation, prepare_memory_update,
    prepare_proposal, prepare_revision, recall_memories_from_vector, reject_inbox_item, set_pin,
    supersede_with_draft, AgentContext, ConflictCandidate, CreateMemoryInput, InboxItem,
    MemoryBriefing, MemoryHit, MemoryRecord, MemoryRelationEdge, MemoryView, ProposeMemoryInput,
    UpdateMemoryInput,
};
use crate::onnx_embedder::{auto_embedder, lazy_auto_embedder};
use crate::paths::KoraPaths;
use crate::search::{
    hybrid_search_with_vector, FindScope, SearchHit, SearchMode, SearchQuery, UnifiedFindQuery,
    UnifiedFindResult,
};
use crate::vault::{
    self, extract_inline_tags, extract_wikilinks, list_notes, list_spaces, NoteDetail, NoteInput,
    NoteRecord, SpaceSummary, VoiceNoteMeta, VoiceNoteMetaInput, DEFAULT_IMPORT_MAX_FILES,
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
    /// Present when a local Kora-Gate pack is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_model: Option<String>,
    /// Cheap change token: row counts + `MAX(updated_at)` + `SUM(access_count)`.
    pub state_fingerprint: String,
}

/// One existing memory scored against a proposal by Kora-Gate.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryProposalRelation {
    pub existing_id: String,
    pub existing_text: String,
    pub decision: RelationDecision,
}

/// Safety + relation analysis for an inbox proposal when Kora-Gate is active.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryProposalAnalysis {
    pub safety: SafetyDecision,
    pub relations: Vec<MemoryProposalRelation>,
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

    /// Recursively import Markdown / text / PDF files from an Obsidian vault or folder.
    ///
    /// Filesystem work and (when neural) embedding are done outside the SQLite
    /// mutex. Each file is committed in its own short transaction so `/health`
    /// and search stay responsive during bulk import.
    pub fn import_folder(
        &self,
        dir: &Path,
        space: Option<&str>,
        max_files: usize,
    ) -> KoraResult<FolderImportReport> {
        if !dir.is_dir() {
            return Err(KoraError::invalid(format!(
                "import path is missing or not a directory: {}",
                dir.display()
            )));
        }
        let max_files = if max_files == 0 {
            DEFAULT_IMPORT_MAX_FILES
        } else {
            max_files
        };
        let (files, walk_errors) = vault::collect_import_files(dir, max_files);
        let explicit = space.map(str::trim).filter(|value| !value.is_empty());
        let mut report = FolderImportReport {
            failed: walk_errors.len(),
            errors: walk_errors,
            ..FolderImportReport::default()
        };

        let mut hashed = Vec::new();
        for path in files {
            let file_space = vault::space_for_import(dir, &path, explicit);
            match vault::hash_import_file(&path, file_space) {
                Ok(item) => hashed.push(item),
                Err(err) => {
                    report.failed += 1;
                    report.errors.push(format!("{}: {err}", path.display()));
                }
            }
        }

        let existing = {
            let conn = self.lock()?;
            let mut found = HashSet::new();
            for item in &hashed {
                if vault::hash_exists_in_space(&conn, &item.hash, &item.space)? {
                    found.insert(import_key(&item.hash, &item.space));
                }
            }
            found
        };

        let pending = PendingEmbedder {
            name: self.embedder.model_name().to_string(),
            dim: self.embedder.dim(),
        };
        let neural = self.embedder.is_neural();

        for item in hashed {
            if existing.contains(&import_key(&item.hash, &item.space)) {
                report.skipped_unchanged += 1;
                continue;
            }
            let embedder: &dyn Embedder = if neural {
                &pending
            } else {
                self.embedder.as_ref()
            };
            let prepared = match vault::prepare_import_offline(&self.paths, embedder, &item) {
                Ok(prepared) => prepared,
                Err(err) => {
                    report.failed += 1;
                    report
                        .errors
                        .push(format!("{}: {err}", item.path.display()));
                    continue;
                }
            };
            let mut tags = prepared.record.tags.clone();
            for tag in extract_inline_tags(&prepared.body) {
                if !tags.iter().any(|existing| existing == &tag) {
                    tags.push(tag);
                }
            }
            let wikilinks = extract_wikilinks(&prepared.body);
            let outcome: KoraResult<Option<String>> = (|| {
                let conn = self.lock()?;
                if vault::hash_exists_in_space(&conn, &item.hash, &item.space)? {
                    return Ok(None);
                }
                vault::commit_prepared_import(&conn, &prepared)?;
                if let Err(err) = sync_document_graph(
                    &conn,
                    &prepared.record.id,
                    &prepared.record.space,
                    &prepared.record.title,
                    &prepared.body,
                    &tags,
                    &wikilinks,
                ) {
                    eprintln!(
                        "kora-core: graph sync after import of {} failed: {err}",
                        prepared.record.id
                    );
                }
                Ok(Some(prepared.record.id.clone()))
            })();
            match outcome {
                Ok(None) => {
                    report.skipped_unchanged += 1;
                    let _ = std::fs::remove_file(&prepared.note_path);
                }
                Ok(Some(id)) => {
                    report.imported += 1;
                    report.doc_ids.push(id);
                }
                Err(err) => {
                    report.failed += 1;
                    report
                        .errors
                        .push(format!("{}: {err}", item.path.display()));
                    let _ = std::fs::remove_file(&prepared.note_path);
                }
            }
        }
        Ok(report)
    }

    /// Parse configured L0 sources outside the SQLite mutex, then commit in one short lock.
    pub fn ingest_l0(&self, config: &L0IngestConfig) -> KoraResult<IngestReport> {
        let events = collect_l0_events(config)?;
        let conn = self.lock()?;
        commit_raw_events(&conn, &events)
    }

    /// Discover default L0 sources, then read aggregate ingest counters.
    pub fn l0_ingest_status(&self) -> KoraResult<L0IngestStatus> {
        let discovered = L0IngestConfig::discover_default();
        let conn = self.lock()?;
        ingest_status(&conn, &discovered)
    }

    /// Ingest the default on-disk L0 sources discovered on this machine.
    pub fn sync_local_l0(&self) -> KoraResult<IngestReport> {
        self.ingest_l0(&L0IngestConfig::discover_default())
    }

    pub fn list_unconsolidated_events(&self, limit: usize) -> KoraResult<Vec<RawEvent>> {
        let conn = self.lock()?;
        list_unconsolidated_events(&conn, limit)
    }

    pub fn mark_events_consolidated(&self, ids: &[String]) -> KoraResult<usize> {
        let conn = self.lock()?;
        mark_events_consolidated(&conn, ids)
    }

    pub fn count_raw_events(&self) -> KoraResult<(usize, usize)> {
        let conn = self.lock()?;
        count_raw_events(&conn)
    }

    /// Pull unconsolidated L0 events for a System-2 dreaming pass.
    pub fn dream_pull(&self, opts: &DreamPullOptions) -> KoraResult<DreamPullBatch> {
        let conn = self.lock()?;
        pull_dream_batch(&conn, opts)
    }

    /// Commit dreaming proposals into the Inbox and mark pulled events processed.
    ///
    /// Safety and relation inference run outside the SQLite mutex. Proposals
    /// always land as `inbox` and never become `active` here.
    pub fn dream_commit(&self, input: &DreamCommitInput) -> KoraResult<DreamCommitReport> {
        let agent = {
            let trimmed = input.agent.trim();
            if trimmed.is_empty() {
                "kora-dream"
            } else {
                trimmed
            }
        };
        let mut blocked_unsafe = Vec::new();
        let mut rejected_low_quality = Vec::new();
        let mut proposals_created = Vec::new();
        let mut relations_recorded = 0usize;

        for proposal in &input.proposals {
            let (clean_text, _) = redact_secrets(&proposal.text);
            let clean_text = clean_text.trim().to_string();
            if clean_text.is_empty() {
                continue;
            }
            if let Some(reason) = reject_low_quality_proposal(&clean_text) {
                rejected_low_quality.push(DreamBlockedProposal {
                    text_preview: blocked_text_preview(&clean_text),
                    reason: reason.to_string(),
                    p_unsafe: 0.0,
                });
                continue;
            }

            let mut gated_relations = Vec::new();
            if self.gate.is_active() {
                let safety = self.gate.check_safety(&clean_text, "verified_transcript")?;
                if safety.label == SafetyLabel::Unsafe && safety.p_unsafe >= 0.75 {
                    blocked_unsafe.push(DreamBlockedProposal {
                        text_preview: blocked_text_preview(&clean_text),
                        reason: "unsafe".to_string(),
                        p_unsafe: safety.p_unsafe,
                    });
                    continue;
                }
                if let Some(analysis) = self.analyze_memory_proposal(
                    &clean_text,
                    Some(proposal.space.as_str()).filter(|value| !value.trim().is_empty()),
                    "verified_transcript",
                )? {
                    gated_relations = analysis.relations;
                }
            }

            let kind = proposal.kind.trim();
            let space = proposal.space.trim();
            let draft_input = ProposeMemoryInput {
                text: clean_text,
                kind: (!kind.is_empty()).then(|| kind.to_string()),
                space: (!space.is_empty()).then(|| space.to_string()),
                importance: None,
                source_agent: Some(agent.to_string()),
                source_doc_ids: Vec::new(),
                supersedes_hint: proposal
                    .replaces_hint
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string),
            };
            let draft = prepare_proposal(self.embedder.as_ref(), &draft_input)?;
            let record = {
                let conn = self.lock()?;
                commit_draft(&conn, &draft)?
            };
            proposals_created.push(record.id.clone());

            for relation in gated_relations {
                if relation.decision.label == RelationLabel::Unrelated {
                    continue;
                }
                if relation.decision.confidence < 0.65 {
                    continue;
                }
                let conn = self.lock()?;
                add_memory_relation(
                    &conn,
                    &record.id,
                    &relation.existing_id,
                    MemoryView::Semantic,
                    relation_label_name(relation.decision.label),
                    f64::from(relation.decision.confidence),
                )?;
                relations_recorded += 1;
            }
        }

        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let events_marked_processed = {
            let conn = self.lock()?;
            mark_events_processed(&conn, &input.event_ids, &now)?
        };

        Ok(DreamCommitReport {
            events_marked_processed,
            proposals_created,
            relations_recorded,
            blocked_unsafe,
            rejected_low_quality,
        })
    }

    /// Export WhisperFlow human-correction pairs for the ASR flywheel.
    pub fn export_whisper_correction_pairs(
        &self,
        limit: usize,
    ) -> KoraResult<Vec<WhisperCorrectionPair>> {
        let conn = self.lock()?;
        export_whisper_pairs(&conn, limit)
    }

    pub fn add_memory_relation(
        &self,
        src_id: &str,
        dst_id: &str,
        view: MemoryView,
        relation: &str,
        confidence: f64,
    ) -> KoraResult<MemoryRelationEdge> {
        let conn = self.lock()?;
        add_memory_relation(&conn, src_id, dst_id, view, relation, confidence)
    }

    pub fn list_memory_relations(
        &self,
        memory_id: &str,
        view_filter: Option<MemoryView>,
    ) -> KoraResult<Vec<MemoryRelationEdge>> {
        let conn = self.lock()?;
        list_memory_relations(&conn, memory_id, view_filter)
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

    pub fn create_note(&self, input: &NoteInput) -> KoraResult<NoteRecord> {
        for _ in 0..4 {
            let prepared = vault::prepare_create_note(&self.paths, self.embedder.as_ref(), input)?;
            let outcome = {
                let conn = self.lock()?;
                match vault::commit_prepared_insert(&conn, &prepared) {
                    Ok(()) => {
                        self.attach_prepared(&conn, &prepared.record, &prepared.body)?;
                        Ok(Some(prepared.record.clone()))
                    }
                    Err(err) if err.is_constraint() => Ok(None),
                    Err(err) => Err(err),
                }
            };
            match outcome {
                Ok(Some(record)) => return Ok(record),
                Ok(None) => vault::restore_prepared_file(&prepared),
                Err(err) => {
                    vault::restore_prepared_file(&prepared);
                    return Err(err);
                }
            }
        }
        Err(KoraError::invalid("could not allocate a note id"))
    }

    pub fn update_note(&self, id: &str, input: &NoteInput) -> KoraResult<NoteRecord> {
        let existing = {
            let conn = self.lock()?;
            vault::fetch_record(&conn, id)?
                .ok_or_else(|| KoraError::NotFound { id: id.to_string() })?
        };
        let prepared =
            vault::prepare_update_note(&self.paths, self.embedder.as_ref(), &existing, input)?;
        let result = {
            let conn = self.lock()?;
            match vault::commit_prepared_update(&conn, &prepared) {
                Ok(()) => {
                    self.attach_prepared(&conn, &prepared.record, &prepared.body)?;
                    Ok(prepared.record.clone())
                }
                Err(err) => Err(err),
            }
        };
        if result.is_err() {
            vault::restore_prepared_file(&prepared);
        }
        result
    }

    pub fn get_note(&self, id: &str) -> KoraResult<NoteDetail> {
        let meta = {
            let conn = self.lock()?;
            vault::fetch_record(&conn, id)?
                .ok_or_else(|| KoraError::NotFound { id: id.to_string() })?
        };
        let mut detail = vault::load_note_detail(&self.paths, meta)?;
        let conn = self.lock()?;
        vault::enrich_note_detail(&conn, &mut detail)?;
        Ok(detail)
    }

    pub fn find_note_by_title(&self, title: &str) -> KoraResult<Option<NoteRecord>> {
        let conn = self.lock()?;
        vault::find_note_by_title(&conn, title)
    }

    pub fn append_to_note(&self, doc_id: &str, addition: &str) -> KoraResult<NoteDetail> {
        let existing = self.get_note(doc_id)?;
        let addition = addition.trim();
        if addition.is_empty() {
            return Err(KoraError::invalid("append text is empty"));
        }
        let body = if existing.body.trim().is_empty() {
            addition.to_string()
        } else {
            format!("{}\n\n{addition}", existing.body.trim_end())
        };
        self.update_note(
            doc_id,
            &NoteInput {
                title: existing.meta.title,
                body,
                space: existing.meta.space,
                tags: existing.meta.tags,
                source: existing.meta.source,
            },
        )?;
        self.get_note(doc_id)
    }

    pub fn set_voice_meta(
        &self,
        doc_id: &str,
        input: &VoiceNoteMetaInput,
    ) -> KoraResult<VoiceNoteMeta> {
        let conn = self.lock()?;
        vault::set_voice_meta(&conn, doc_id, input)
    }

    pub fn get_voice_meta(&self, doc_id: &str) -> KoraResult<Option<VoiceNoteMeta>> {
        let conn = self.lock()?;
        vault::get_voice_meta(&conn, doc_id)
    }

    pub fn mark_voice_feedback_sent(&self, doc_id: &str) -> KoraResult<()> {
        let conn = self.lock()?;
        vault::mark_voice_feedback_sent(&conn, doc_id)
    }

    pub fn get_backlinks(&self, doc_id: &str) -> KoraResult<Vec<BacklinkRef>> {
        let conn = self.lock()?;
        get_backlinks(&conn, doc_id)
    }

    pub fn suggest_wikilinks(
        &self,
        doc_id: Option<&str>,
        body: &str,
        limit: usize,
    ) -> KoraResult<Vec<WikilinkSuggestion>> {
        let conn = self.lock()?;
        suggest_wikilinks(&conn, doc_id, body, limit)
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
        let hashed = vault::hash_ingest_file(src_path, space, title_override)?;
        {
            let conn = self.lock()?;
            if let Some(existing) = vault::find_file_by_hash(&conn, &hashed.hash)? {
                return Ok(existing);
            }
        }
        let prepared = vault::prepare_ingest_file(&self.paths, self.embedder.as_ref(), &hashed)?;
        let result = {
            let conn = self.lock()?;
            if let Some(existing) = vault::find_file_by_hash(&conn, &hashed.hash)? {
                Ok(existing)
            } else {
                vault::commit_prepared_insert(&conn, &prepared)?;
                self.attach_prepared(&conn, &prepared.record, &prepared.body)?;
                Ok(prepared.record.clone())
            }
        };
        match &result {
            Ok(record) if record.id == prepared.record.id => {}
            _ => vault::restore_prepared_file(&prepared),
        }
        result
    }

    pub fn reindex_document(&self, doc_id: &str) -> KoraResult<()> {
        let record = {
            let conn = self.lock()?;
            vault::fetch_record(&conn, doc_id)?.ok_or_else(|| KoraError::NotFound {
                id: doc_id.to_string(),
            })?
        };
        let (body, plan) =
            vault::plan_document_reindex(&self.paths, self.embedder.as_ref(), &record)?;
        let conn = self.lock()?;
        vault::commit_chunk_plan(&conn, &record, &plan)?;
        self.attach_prepared(&conn, &record, &body)?;
        Ok(())
    }

    pub fn search(&self, query: &SearchQuery) -> KoraResult<Vec<SearchHit>> {
        let query_vector = if query.limit == 0
            || query.query.trim().is_empty()
            || matches!(query.mode, SearchMode::Bm25)
        {
            Vec::new()
        } else {
            self.embedder.embed(&query.query)
        };
        let model = self.embedder.model_name().to_string();
        let conn = self.lock()?;
        hybrid_search_with_vector(&conn, query, &query_vector, &model)
    }

    pub fn propose_memory(&self, input: &ProposeMemoryInput) -> KoraResult<MemoryRecord> {
        let draft = prepare_proposal(self.embedder.as_ref(), input)?;
        let conn = self.lock()?;
        commit_draft(&conn, &draft)
    }

    pub fn create_memory(&self, input: &CreateMemoryInput) -> KoraResult<MemoryRecord> {
        let draft = prepare_creation(self.embedder.as_ref(), input)?;
        let conn = self.lock()?;
        let record = commit_draft(&conn, &draft)?;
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
        list_inbox(&conn, self.embedder.as_ref(), space_filter)
    }

    pub fn find_conflict_candidates(
        &self,
        text: &str,
        space: Option<&str>,
        threshold: f32,
        limit: usize,
    ) -> KoraResult<Vec<ConflictCandidate>> {
        if limit == 0 || text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let vector = self.embedder.embed(text);
        let conn = self.lock()?;
        find_conflict_candidates_from_vector(&conn, &vector, space, threshold, limit)
    }

    /// Run Kora-Gate safety + relation analysis for a proposed memory.
    ///
    /// Returns `Ok(None)` when the gate is inactive so v3 inbox behavior stays
    /// unchanged. Safety, candidate lookup, and relation classification never
    /// hold the SQLite mutex across ONNX inference.
    pub fn analyze_memory_proposal(
        &self,
        text: &str,
        space: Option<&str>,
        provenance: &str,
    ) -> KoraResult<Option<MemoryProposalAnalysis>> {
        if !self.gate.is_active() {
            return Ok(None);
        }
        let safety = self.gate.check_safety(text, provenance)?;
        let threshold = if self.embedder.is_neural() {
            0.25
        } else {
            0.05
        };
        let candidates = self.find_conflict_candidates(text, space, threshold, 3)?;
        let mut relations = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            let decision = self.gate.classify_relation(
                &candidate.memory.text,
                text,
                &candidate.memory.created_at,
                "",
            )?;
            relations.push(MemoryProposalRelation {
                existing_id: candidate.memory.id,
                existing_text: candidate.memory.text,
                decision,
            });
        }
        Ok(Some(MemoryProposalAnalysis { safety, relations }))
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
        let revision = prepare_revision(self.embedder.as_ref(), edited_text, space, kind)?;
        let conn = self.lock()?;
        let record = approve_prepared(&conn, id, pinned, supersedes_id, &revision)?;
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
        let draft = prepare_creation(self.embedder.as_ref(), new_input)?;
        let conn = self.lock()?;
        let record = supersede_with_draft(&conn, old_id, &draft)?;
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

    pub fn update_memory(&self, id: &str, input: &UpdateMemoryInput) -> KoraResult<MemoryRecord> {
        let prepared = prepare_memory_update(self.embedder.as_ref(), input)?;
        let conn = self.lock()?;
        let record = apply_memory_update(&conn, id, &prepared)?;
        sync_memory_graph(&conn, &record.id, &record.space, &record.text)?;
        Ok(record)
    }

    pub fn recall_memories(
        &self,
        query: &str,
        space: Option<&str>,
        include_superseded: bool,
        limit: usize,
    ) -> KoraResult<Vec<MemoryHit>> {
        if limit == 0 || query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let query_vector = self.embedder.embed(query);
        let conn = self.lock()?;
        recall_memories_from_vector(
            &conn,
            query,
            &query_vector,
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

    pub fn compile_context(
        &self,
        space: Option<&str>,
        topic: Option<&str>,
        budget_tokens: usize,
    ) -> KoraResult<AgentContext> {
        let topic = topic.map(str::trim).filter(|value| !value.is_empty());
        let topic_vector = match topic {
            Some(value) => self.embedder.embed(value),
            None => Vec::new(),
        };
        let conn = self.lock()?;
        compile_context_from_vector(&conn, space, topic, &topic_vector, budget_tokens)
    }

    pub fn unified_find(&self, query: &UnifiedFindQuery) -> KoraResult<UnifiedFindResult> {
        let limit = if query.limit == 0 { 8 } else { query.limit };
        let raw_query = query
            .query
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let related_to = query
            .related_to
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let mut gate_decision: Option<GateDecision> = None;
        if self.gate.is_active() && raw_query.is_some() && related_to.is_none() {
            let text = raw_query.unwrap_or("");
            let space_str = query.space.as_deref().unwrap_or("general");
            let decision = self.gate.decide_gate(text, space_str, "")?;
            if is_conversational_query(text)
                && decision.label == GateLabel::Abstain
                && decision.p_abstain >= 0.70
            {
                return Ok(UnifiedFindResult {
                    notes: Vec::new(),
                    recent_notes: Vec::new(),
                    memories: Vec::new(),
                    related_entities: Vec::new(),
                    gate_decision: Some(decision),
                    gate_abstained: true,
                });
            }
            gate_decision = Some(decision);
        }
        let query_vector = match raw_query {
            Some(value) => self.embedder.embed(value),
            None => Vec::new(),
        };
        let model = self.embedder.model_name().to_string();
        let mut result = {
            let conn = self.lock()?;
            let mut result = UnifiedFindResult {
                notes: Vec::new(),
                recent_notes: Vec::new(),
                memories: Vec::new(),
                related_entities: Vec::new(),
                gate_decision: None,
                gate_abstained: false,
            };
            match raw_query {
                None => {
                    if matches!(query.scope, FindScope::All | FindScope::Notes) {
                        result.recent_notes = list_notes(
                            &conn,
                            query.space.as_deref(),
                            i64::try_from(limit).unwrap_or(i64::MAX),
                            0,
                        )?;
                    }
                    if matches!(query.scope, FindScope::All | FindScope::Memories) {
                        result.memories = list_memories(
                            &conn,
                            Some("active"),
                            query.space.as_deref(),
                            false,
                            limit,
                        )?
                        .into_iter()
                        .map(|memory| MemoryHit {
                            score: memory.effective_strength,
                            memory,
                        })
                        .collect();
                    }
                }
                Some(text) => {
                    if matches!(query.scope, FindScope::All | FindScope::Notes) {
                        let mut search = SearchQuery::new(text);
                        search.space = query.space.clone();
                        search.limit = limit;
                        search.dedup_by_doc = true;
                        result.notes =
                            hybrid_search_with_vector(&conn, &search, &query_vector, &model)?;
                    }
                    if matches!(query.scope, FindScope::All | FindScope::Memories) {
                        result.memories = recall_memories_from_vector(
                            &conn,
                            text,
                            &query_vector,
                            query.space.as_deref(),
                            false,
                            limit,
                        )?;
                    }
                }
            }
            if let Some(related) = related_to {
                match graph_neighbors(&conn, related, 1, limit) {
                    Ok(neighborhood) => {
                        result.related_entities = neighborhood_nodes(neighborhood);
                    }
                    Err(KoraError::NotFound { .. } | KoraError::Invalid { .. }) => {}
                    Err(err) => return Err(err),
                }
            }
            result
        };
        if let (Some(decision), Some(text)) = (gate_decision, raw_query) {
            self.rerank_unified_find_with_gate(&mut result, text)?;
            result.gate_decision = Some(decision);
        }
        Ok(result)
    }

    fn rerank_unified_find_with_gate(
        &self,
        result: &mut UnifiedFindResult,
        query: &str,
    ) -> KoraResult<()> {
        let note_n = result.notes.len().min(6);
        for hit in result.notes.iter_mut().take(note_n) {
            let candidate = if hit.snippet.trim().is_empty() {
                hit.title.as_str()
            } else {
                hit.snippet.as_str()
            };
            let scored = self
                .gate
                .score_candidate(query, candidate, "", "", "note")?;
            hit.score = f64::from(scored.p_relevant);
        }
        result.notes[..note_n].sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let memory_n = result.memories.len().min(6);
        for hit in result.memories.iter_mut().take(memory_n) {
            let scored = self.gate.score_candidate(
                query,
                &hit.memory.text,
                "",
                &hit.memory.updated_at,
                "memory",
            )?;
            hit.score = f64::from(scored.p_relevant);
        }
        result.memories[..memory_n].sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(())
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

    /// Re-embed every live chunk and memory with the active embedder.
    pub fn reindex_embeddings(&self) -> KoraResult<EmbeddingReindexReport> {
        self.reindex_embeddings_batched(16)
    }

    /// True when stored chunk/memory vectors do not match the active embedder width.
    ///
    /// Pending (`length == 0`) vectors always need a reindex. Hash fallback never
    /// reports a need to shrink a wider neural index.
    pub fn needs_embedding_reindex(&self) -> KoraResult<bool> {
        let expected = self.embedder.dim().saturating_mul(4);
        let conn = self.lock()?;
        if has_empty_embedding_blob(&conn)? {
            return Ok(true);
        }
        let Some(stored) = mismatched_embedding_byte_len(&conn, expected)? else {
            return Ok(false);
        };
        if !self.embedder.is_neural()
            && self.embedder.model_name() == crate::LocalBilingualEmbedder::MODEL
            && stored > expected
        {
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

        let expected_bytes = self.embedder.dim().saturating_mul(4);
        let skip_wider = self.skip_wider_neural_index();
        let (chunks, memories) = {
            let conn = self.lock()?;
            (
                load_chunk_reindex_rows(&conn, expected_bytes, skip_wider)?,
                load_memory_reindex_rows(&conn, expected_bytes, skip_wider)?,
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
            let texts: Vec<String> = batch
                .iter()
                .map(|row| chunk_embed_text(&row.title, &row.heading, &row.text))
                .collect();
            let text_refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            let vectors = self.embedder.embed_batch(&text_refs);
            let updates: Vec<(i64, Vec<u8>)> = batch
                .iter()
                .zip(vectors)
                .filter_map(|(row, vector)| {
                    if vector.len() == dim {
                        Some((row.id, encode_f32_le(&vector)))
                    } else {
                        None
                    }
                })
                .collect();
            if updates.is_empty() {
                continue;
            }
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
            let texts: Vec<String> = batch.iter().map(|row| row.text.clone()).collect();
            let text_refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            let vectors = self.embedder.embed_batch(&text_refs);
            let updates: Vec<(String, Vec<u8>)> = batch
                .iter()
                .zip(vectors)
                .filter_map(|(row, vector)| {
                    if vector.len() == dim {
                        Some((row.id.clone(), encode_f32_le(&vector)))
                    } else {
                        None
                    }
                })
                .collect();
            if updates.is_empty() {
                continue;
            }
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
    ///
    /// A second call while the worker is running sets `rescan_requested` so
    /// newly imported pending vectors are never skipped.
    pub fn spawn_background_reindex(self: &Arc<Self>) {
        if !self.needs_embedding_reindex().unwrap_or(false) {
            return;
        }
        if self
            .reindex_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            self.rescan_requested.store(true, Ordering::SeqCst);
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
            let mut consecutive_failures = 0u32;
            loop {
                engine.rescan_requested.store(false, Ordering::SeqCst);
                if engine.needs_embedding_reindex().unwrap_or(false) {
                    match engine.reindex_embeddings_batched(16) {
                        Ok(report) => {
                            let still_needed = engine.needs_embedding_reindex().unwrap_or(false);
                            let progressed =
                                report.chunks_reindexed > 0 || report.memories_reindexed > 0;
                            if still_needed {
                                if progressed {
                                    consecutive_failures = 0;
                                } else {
                                    consecutive_failures = consecutive_failures.saturating_add(1);
                                    let delay = reindex_backoff_ms(consecutive_failures);
                                    eprintln!(
                                        "kora-core: background embedding reindex made no progress; backing off {delay}ms"
                                    );
                                    std::thread::sleep(std::time::Duration::from_millis(delay));
                                }
                                engine.rescan_requested.store(true, Ordering::SeqCst);
                            } else {
                                consecutive_failures = 0;
                            }
                        }
                        Err(err) => {
                            consecutive_failures = consecutive_failures.saturating_add(1);
                            let delay = reindex_backoff_ms(consecutive_failures);
                            eprintln!(
                                "kora-core: background embedding reindex failed: {err}; backing off {delay}ms"
                            );
                            std::thread::sleep(std::time::Duration::from_millis(delay));
                            engine.rescan_requested.store(true, Ordering::SeqCst);
                        }
                    }
                }
                if !engine.rescan_requested.swap(false, Ordering::SeqCst) {
                    engine.reindex_running.store(false, Ordering::SeqCst);
                    if engine.rescan_requested.load(Ordering::SeqCst)
                        && engine
                            .reindex_running
                            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                            .is_ok()
                    {
                        continue;
                    }
                    break;
                }
            }
            })
        {
            self.reindex_running.store(false, Ordering::SeqCst);
            eprintln!("kora-core: failed to spawn background reindex: {err}");
        }
    }

    fn skip_wider_neural_index(&self) -> bool {
        !self.embedder.is_neural()
            && self.embedder.model_name() == crate::LocalBilingualEmbedder::MODEL
    }

    fn empty_reindex_report(&self) -> EmbeddingReindexReport {
        EmbeddingReindexReport {
            chunks_reindexed: 0,
            memories_reindexed: 0,
            embedder_model: self.embedder.model_name().to_string(),
            dim: self.embedder.dim(),
        }
    }

    fn attach_prepared(
        &self,
        conn: &Connection,
        record: &NoteRecord,
        body: &str,
    ) -> KoraResult<()> {
        let mut tags = record.tags.clone();
        for tag in extract_inline_tags(body) {
            if !tags.iter().any(|existing| existing == &tag) {
                tags.push(tag);
            }
        }
        sync_document_graph(
            conn,
            &record.id,
            &record.space,
            &record.title,
            body,
            &tags,
            &extract_wikilinks(body),
        )?;
        Ok(())
    }

    fn lock(&self) -> KoraResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| KoraError::invalid("kora database lock poisoned"))
    }
}

pub(crate) const REINDEX_BACKOFF_INITIAL_MS: u64 = 50;
pub(crate) const REINDEX_BACKOFF_MAX_MS: u64 = 30_000;
pub(crate) const REINDEX_CIRCUIT_AFTER: u32 = 5;

pub(crate) fn reindex_backoff_ms(consecutive_failures: u32) -> u64 {
    if consecutive_failures >= REINDEX_CIRCUIT_AFTER {
        return REINDEX_BACKOFF_MAX_MS;
    }
    let exp = consecutive_failures.saturating_sub(1).min(16);
    REINDEX_BACKOFF_INITIAL_MS
        .saturating_mul(1u64 << exp)
        .min(REINDEX_BACKOFF_MAX_MS)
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

fn import_key(hash: &str, space: &str) -> String {
    format!("{hash}\u{1f}{space}")
}

fn has_empty_embedding_blob(conn: &Connection) -> KoraResult<bool> {
    let chunk: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM chunk_vectors WHERE length(vector) = 0 LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if chunk.is_some() {
        return Ok(true);
    }
    let memory: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM memories WHERE vector IS NOT NULL AND length(vector) = 0 LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(memory.is_some())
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

fn load_chunk_reindex_rows(
    conn: &Connection,
    expected_bytes: usize,
    skip_wider: bool,
) -> KoraResult<Vec<ChunkReindexRow>> {
    let expected = i64::try_from(expected_bytes).unwrap_or(i64::MAX);
    let skip_wider = i64::from(skip_wider);
    let mut stmt = conn.prepare(
        "SELECT c.id, d.title, c.heading, c.text
         FROM chunks c
         JOIN documents d ON d.id = c.doc_id
         LEFT JOIN chunk_vectors v ON v.chunk_id = c.id
         WHERE v.chunk_id IS NULL
            OR (
                length(v.vector) != ?1
                AND NOT (?2 AND length(v.vector) > ?1)
            )
         ORDER BY c.id ASC",
    )?;
    let rows = stmt.query_map(params![expected, skip_wider], |row| {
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

fn load_memory_reindex_rows(
    conn: &Connection,
    expected_bytes: usize,
    skip_wider: bool,
) -> KoraResult<Vec<MemoryReindexRow>> {
    let expected = i64::try_from(expected_bytes).unwrap_or(i64::MAX);
    let skip_wider = i64::from(skip_wider);
    let mut stmt = conn.prepare(
        "SELECT id, text FROM memories
         WHERE vector IS NULL
            OR (
                length(vector) != ?1
                AND NOT (?2 AND length(vector) > ?1)
            )
         ORDER BY id ASC",
    )?;
    let rows = stmt.query_map(params![expected, skip_wider], |row| {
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

fn is_conversational_query(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.contains('?') || trimmed.contains('？') {
        return true;
    }
    if trimmed.split_whitespace().count() >= 5 {
        return true;
    }
    trimmed
        .chars()
        .filter(|ch| crate::tokenizer::is_cjk_han(*ch))
        .count()
        >= 12
}

fn neighborhood_nodes(neighborhood: GraphNeighborhood) -> Vec<GraphNode> {
    let mut nodes = Vec::with_capacity(neighborhood.nodes.len() + 1);
    nodes.push(neighborhood.matched);
    nodes.extend(neighborhood.nodes);
    nodes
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

    #[test]
    fn hash_fallback_fills_pending_without_shrinking_sibling_neural_vectors() {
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
                    title: "Wide one".to_string(),
                    body: "MAPPO 无人机".to_string(),
                    space: "general".to_string(),
                    tags: vec![],
                    source: "human".to_string(),
                })
                .expect("note a");
            engine
                .create_note(&crate::NoteInput {
                    title: "Wide two".to_string(),
                    body: "轨迹规划".to_string(),
                    space: "general".to_string(),
                    tags: vec![],
                    source: "human".to_string(),
                })
                .expect("note b");
        }
        let conn = crate::open_db(&crate::KoraPaths::from_root(dir.path())).expect("db");
        conn.execute(
            "UPDATE chunk_vectors SET vector = X'' WHERE chunk_id = (SELECT MIN(chunk_id) FROM chunk_vectors)",
            [],
        )
        .expect("pending");
        let engine = KoraEngine::open(Some(dir.path()), Box::new(crate::LocalBilingualEmbedder))
            .expect("open hash");
        assert!(engine
            .needs_embedding_reindex()
            .expect("pending needs fill"));
        let report = engine.reindex_embeddings_batched(16).expect("reindex");
        assert!(report.chunks_reindexed >= 1);
        let mut lengths = conn
            .prepare("SELECT length(vector) FROM chunk_vectors ORDER BY chunk_id")
            .expect("stmt")
            .query_map([], |row| row.get::<_, i64>(0))
            .expect("rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect");
        lengths.sort_unstable();
        assert!(
            lengths.contains(&(384 * 4)) && lengths.contains(&(512 * 4)),
            "pending filled to hash 384-d without shrinking 512-d siblings: {lengths:?}"
        );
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

    #[test]
    fn reindex_backoff_grows_then_opens_circuit() {
        assert_eq!(reindex_backoff_ms(1), 50);
        assert_eq!(reindex_backoff_ms(2), 100);
        assert_eq!(reindex_backoff_ms(3), 200);
        assert_eq!(reindex_backoff_ms(4), 400);
        assert_eq!(reindex_backoff_ms(5), REINDEX_BACKOFF_MAX_MS);
        assert_eq!(reindex_backoff_ms(9), REINDEX_BACKOFF_MAX_MS);
    }

    #[test]
    fn reindex_backoff_does_not_spin_on_persistent_embed_failure() {
        use std::sync::atomic::AtomicU32;
        use std::time::{Duration, Instant};

        struct FailEmb {
            calls: Arc<AtomicU32>,
        }
        impl Embedder for FailEmb {
            fn model_name(&self) -> &str {
                "fail-onnx"
            }
            fn dim(&self) -> usize {
                16
            }
            fn embed(&self, _text: &str) -> Vec<f32> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Vec::new()
            }
            fn embed_batch(&self, texts: &[&str]) -> Vec<Vec<f32>> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                texts.iter().map(|_| Vec::new()).collect()
            }
            fn is_neural(&self) -> bool {
                true
            }
        }

        let dir = tempfile::TempDir::new().expect("tempdir");
        let calls = Arc::new(AtomicU32::new(0));
        let engine = Arc::new(
            KoraEngine::open(
                Some(dir.path()),
                Box::new(FailEmb {
                    calls: Arc::clone(&calls),
                }),
            )
            .expect("open"),
        );
        engine
            .create_note(&crate::NoteInput {
                title: "Pending".to_string(),
                body: "MAPPO 无人机".to_string(),
                space: "general".to_string(),
                tags: vec![],
                source: "human".to_string(),
            })
            .expect("note");
        assert!(engine.needs_embedding_reindex().expect("needs"));
        let started = Instant::now();
        engine.spawn_background_reindex();
        std::thread::sleep(Duration::from_millis(400));
        let n = calls.load(Ordering::SeqCst);
        assert!(n >= 1, "reindex should attempt at least once");
        assert!(
            n < 12,
            "reindex spun {n} embed batches in {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn status_stays_responsive_while_ingest_embeds() {
        use std::sync::Barrier;
        use std::time::{Duration, Instant};

        struct SlowEmb {
            started: Arc<Barrier>,
            dim: usize,
        }
        impl Embedder for SlowEmb {
            fn model_name(&self) -> &str {
                "slow-onnx"
            }
            fn dim(&self) -> usize {
                self.dim
            }
            fn embed(&self, text: &str) -> Vec<f32> {
                self.embed_batch(&[text]).into_iter().next().unwrap()
            }
            fn embed_batch(&self, texts: &[&str]) -> Vec<Vec<f32>> {
                self.started.wait();
                std::thread::sleep(Duration::from_millis(250));
                texts
                    .iter()
                    .map(|text| {
                        let mut vector = vec![0.0f32; self.dim];
                        if self.dim > 0 {
                            vector[0] = (text.len() as f32) + 1.0;
                            crate::embedder::l2_normalize(&mut vector);
                        }
                        vector
                    })
                    .collect()
            }
            fn is_neural(&self) -> bool {
                true
            }
        }

        let dir = tempfile::TempDir::new().expect("tempdir");
        let started = Arc::new(Barrier::new(2));
        let engine = Arc::new(
            KoraEngine::open(
                Some(dir.path()),
                Box::new(SlowEmb {
                    started: Arc::clone(&started),
                    dim: 16,
                }),
            )
            .expect("open"),
        );
        let src = dir.path().join("ingest.txt");
        std::fs::write(&src, "MAPPO UAV trajectory planning notes").expect("src");
        let worker = Arc::clone(&engine);
        let handle = std::thread::spawn(move || worker.ingest_file(&src, "general", None));
        started.wait();
        let t0 = Instant::now();
        engine.status().expect("status");
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(120),
            "status blocked for {elapsed:?} during ingest embed"
        );
        handle.join().expect("join").expect("ingest");
    }
}
