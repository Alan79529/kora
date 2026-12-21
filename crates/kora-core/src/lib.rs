//! Kora v2 core: offline vault, hybrid search, evolving memory, and the knowledge graph.
#![forbid(unsafe_code)]

pub mod db;
pub mod embedder;
pub mod engine;
pub mod error;
pub mod glossary;
pub mod graph;
pub mod memory;
pub mod onnx_embedder;
pub mod paths;
pub mod search;
pub mod tokenizer;
pub mod vault;

pub use db::{configure_connection, init_schema, open_db};
pub use embedder::{
    cosine_similarity, decode_f32_le, encode_f32_le, Embedder, LocalBilingualEmbedder,
};
pub use engine::{EmbeddingReindexReport, KoraEngine, KoraStatus, ReindexProgress};
pub use error::{KoraError, KoraResult};
pub use glossary::{
    export_domain_glossary, DomainGlossary, GlossaryEntry, DEFAULT_GLOSSARY_TOKENS,
};
pub use graph::{
    extract_entities, graph_neighbors, graph_snapshot, graph_snapshot_with_options, rebuild_graph,
    strip_non_prose, GraphEdge, GraphNeighborhood, GraphNode, GraphRebuildReport, GraphSnapshot,
    GraphSnapshotOptions,
};
pub use memory::{
    approve_inbox_item, compile_briefing, create_memory, default_conflict_threshold, delete_memory,
    effective_strength, find_conflict_candidates, list_inbox, list_memories, propose_memory,
    recall_memories, reject_inbox_item, set_pin, supersede_memory, ConflictCandidate,
    CreateMemoryInput, InboxItem, MemoryBriefing, MemoryHit, MemoryKind, MemoryRecord,
    MemoryStatus, ProposeMemoryInput, DEFAULT_BRIEFING_TOKENS, DEFAULT_CONFLICT_THRESHOLD,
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
pub use search::{hybrid_search, SearchHit, SearchMode, SearchQuery};
pub use tokenizer::{build_fts_query, estimate_tokens, is_cjk_han, tokenize_for_fts};
pub use vault::{
    chunk_markdown, create_note, delete_note, extract_inline_tags, extract_wikilinks, get_note,
    import_folder, ingest_file, list_notes, list_spaces, parse_note_markdown, reindex_document,
    render_note_markdown, update_note, ChunkDraft, FolderImportReport, NoteDetail, NoteFrontMatter,
    NoteInput, NoteRecord, SpaceSummary, DEFAULT_CHUNK_CHARS, DEFAULT_IMPORT_MAX_FILES,
};
