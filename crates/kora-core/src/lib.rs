//! Kora v2 core: offline SQLite vault, Markdown notes, and CJK+English hybrid search.
#![forbid(unsafe_code)]

pub mod db;
pub mod embedder;
pub mod error;
pub mod paths;
pub mod search;
pub mod tokenizer;
pub mod vault;

pub use db::{configure_connection, init_schema, open_db};
pub use embedder::{
    cosine_similarity, decode_f32_le, encode_f32_le, Embedder, LocalBilingualEmbedder,
};
pub use error::{KoraError, KoraResult};
pub use paths::KoraPaths;
pub use rusqlite::Connection;
pub use search::{hybrid_search, SearchHit, SearchMode, SearchQuery};
pub use tokenizer::{build_fts_query, estimate_tokens, is_cjk_han, tokenize_for_fts};
pub use vault::{
    chunk_markdown, create_note, delete_note, extract_inline_tags, extract_wikilinks, get_note,
    ingest_file, list_notes, list_spaces, parse_note_markdown, reindex_document,
    render_note_markdown, update_note, ChunkDraft, NoteDetail, NoteFrontMatter, NoteInput,
    NoteRecord, SpaceSummary, DEFAULT_CHUNK_CHARS,
};
