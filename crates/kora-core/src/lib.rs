//! Kora v2 core: offline vault, hybrid search, evolving memory, and the knowledge graph.
#![forbid(unsafe_code)]

pub mod db;
pub mod dream;
pub mod embedder;
pub mod engine;
pub mod error;
pub mod gate;
pub mod glossary;
pub mod graph;
pub mod ingest;
pub mod memory;
pub mod onnx_embedder;
pub mod paths;
pub mod search;
pub mod tokenizer;
pub mod vault;

pub use db::{configure_connection, init_schema, open_db};
pub use dream::{
    blocked_text_preview, dream_pull, export_whisper_correction_pairs, mark_events_processed,
    relation_label_name, DreamBlockedProposal, DreamCommitInput, DreamCommitReport, DreamEpisode,
    DreamEventItem, DreamProposalInput, DreamPullBatch, DreamPullOptions, WhisperCorrectionPair,
};
pub use embedder::{
    cosine_similarity, decode_f32_le, encode_f32_le, Embedder, LocalBilingualEmbedder,
};
pub use engine::{
    EmbeddingReindexReport, KoraEngine, KoraStatus, MemoryProposalAnalysis, MemoryProposalRelation,
    ReindexProgress,
};
pub use error::{KoraError, KoraResult};
#[cfg(feature = "onnx")]
pub use gate::OnnxKoraGate;
pub use gate::{
    format_gate_prompt, format_relation_prompt, format_safety_prompt, format_score_prompt,
    lazy_auto_gate, GateDecision, GateLabel, GateTemperatures, KoraGate, KoraGateConfig,
    NoopKoraGate, RelationDecision, RelationLabel, SafetyDecision, SafetyLabel, ScoreDecision,
};
pub use glossary::{
    export_domain_glossary, export_domain_glossary_for_context, DomainGlossary, GlossaryEntry,
    DEFAULT_GLOSSARY_TOKENS,
};
pub use graph::{
    extract_entities, get_backlinks, graph_neighbors, graph_snapshot, graph_snapshot_with_options,
    rebuild_graph, strip_non_prose, suggest_wikilinks, BacklinkRef, GraphEdge, GraphNeighborhood,
    GraphNode, GraphRebuildReport, GraphSnapshot, GraphSnapshotOptions, WikilinkSuggestion,
};
pub use ingest::{
    collect_l0_events, commit_raw_events, count_raw_events, ingest_status,
    list_unconsolidated_events, mark_events_consolidated, parse_antigravity_dir, parse_claude_dir,
    parse_codex_dir, parse_cursor_dir, parse_whisperflow_sources, parse_workbuddy_dir,
    redact_secrets, IngestReport, IngestSourceStatus, L0IngestConfig, L0IngestStatus, NewRawEvent,
    RawEvent,
};
pub use memory::{
    add_memory_relation, approve_inbox_item, compile_briefing, create_memory,
    default_conflict_threshold, delete_memory, effective_strength, find_conflict_candidates,
    list_inbox, list_memories, list_memory_relations, propose_memory, recall_memories,
    reject_inbox_item, set_pin, supersede_memory, AgentContext, ConflictCandidate,
    CreateMemoryInput, InboxItem, MemoryBriefing, MemoryHit, MemoryKind, MemoryRecord,
    MemoryRelationEdge, MemoryStatus, MemoryView, ProposeMemoryInput, SourceDocRef,
    UpdateMemoryInput, DEFAULT_BRIEFING_TOKENS, DEFAULT_CONFLICT_THRESHOLD, DEFAULT_CONTEXT_TOKENS,
    HASH_CONFLICT_THRESHOLD, NEURAL_CONFLICT_THRESHOLD,
};
#[cfg(feature = "onnx")]
pub use onnx_embedder::OnnxEmbedder;
pub use onnx_embedder::{
    auto_embedder, lazy_auto_embedder, OnnxModelConfig, WordPieceTokenizer, DEFAULT_ONNX_DIM,
    DEFAULT_ONNX_MAX_SEQ_LEN,
};
pub use paths::KoraPaths;
pub use rusqlite::Connection;
pub use search::{
    hybrid_search, FindScope, SearchHit, SearchMode, SearchQuery, UnifiedFindQuery,
    UnifiedFindResult,
};
pub use tokenizer::{build_fts_query, estimate_tokens, is_cjk_han, tokenize_for_fts};
pub use vault::{
    append_to_note, chunk_markdown, create_note, delete_note, extract_inline_tags,
    extract_wikilinks, find_note_by_title, get_note, get_voice_meta, import_folder, ingest_file,
    list_notes, list_spaces, mark_voice_feedback_sent, parse_note_markdown, reindex_document,
    render_note_markdown, set_voice_meta, update_note, ChunkDraft, FolderImportReport, NoteDetail,
    NoteFrontMatter, NoteInput, NoteRecord, SpaceSummary, VoiceNoteMeta, VoiceNoteMetaInput,
    DEFAULT_CHUNK_CHARS, DEFAULT_IMPORT_MAX_FILES,
};
