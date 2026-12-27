use std::time::Duration;

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::error::sqlite_is_busy;
use crate::{KoraError, KoraPaths, KoraResult};

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS documents (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    space TEXT NOT NULL DEFAULT 'general',
    kind TEXT NOT NULL DEFAULT 'note',
    rel_path TEXT NOT NULL UNIQUE,
    content_hash TEXT NOT NULL,
    tags_json TEXT NOT NULL DEFAULT '[]',
    source TEXT NOT NULL DEFAULT 'human',
    char_count INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS chunks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    doc_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    chunk_index INTEGER NOT NULL,
    heading TEXT NOT NULL DEFAULT '',
    text TEXT NOT NULL,
    search_tokens TEXT NOT NULL,
    start_byte INTEGER NOT NULL,
    end_byte INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
    chunk_id UNINDEXED,
    doc_id UNINDEXED,
    space UNINDEXED,
    title_tokens,
    body_tokens,
    tokenize = 'unicode61 remove_diacritics 0'
);

CREATE TABLE IF NOT EXISTS chunk_vectors (
    chunk_id INTEGER PRIMARY KEY REFERENCES chunks(id) ON DELETE CASCADE,
    dim INTEGER NOT NULL,
    model TEXT NOT NULL,
    vector BLOB NOT NULL
);

CREATE TABLE IF NOT EXISTS memories (
    id TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'conclusion',
    space TEXT NOT NULL DEFAULT 'general',
    status TEXT NOT NULL DEFAULT 'active',
    pinned INTEGER NOT NULL DEFAULT 0,
    importance REAL NOT NULL DEFAULT 0.7,
    decay_half_life_days REAL NOT NULL DEFAULT 90.0,
    access_count INTEGER NOT NULL DEFAULT 0,
    last_accessed_at TEXT NOT NULL,
    source_agent TEXT NOT NULL DEFAULT 'human',
    source_doc_ids_json TEXT NOT NULL DEFAULT '[]',
    superseded_by TEXT REFERENCES memories(id),
    search_tokens TEXT NOT NULL DEFAULT '',
    vector BLOB,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    trust_tier TEXT NOT NULL DEFAULT 'human'
);

CREATE TABLE IF NOT EXISTS entities (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    norm_name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    space TEXT NOT NULL DEFAULT 'general',
    mention_count INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS edges (
    src_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    dst_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    relation TEXT NOT NULL DEFAULT 'co_occurs',
    weight REAL NOT NULL DEFAULT 1.0,
    doc_id TEXT,
    PRIMARY KEY (src_id, dst_id, relation)
);

CREATE TABLE IF NOT EXISTS entity_mentions (
    entity_id TEXT NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    PRIMARY KEY (entity_id, target_kind, target_id)
);

CREATE INDEX IF NOT EXISTS idx_documents_space ON documents(space);
CREATE INDEX IF NOT EXISTS idx_documents_content_hash ON documents(content_hash);
CREATE INDEX IF NOT EXISTS idx_chunks_doc_id ON chunks(doc_id);
CREATE INDEX IF NOT EXISTS idx_memories_status_space_pinned ON memories(status, space, pinned);
CREATE INDEX IF NOT EXISTS idx_entity_mentions_target ON entity_mentions(target_kind, target_id);
CREATE INDEX IF NOT EXISTS idx_edges_doc_id ON edges(doc_id);
CREATE INDEX IF NOT EXISTS idx_edges_dst_id ON edges(dst_id, src_id);
CREATE INDEX IF NOT EXISTS idx_entities_mention_count ON entities(mention_count DESC, name ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_entities_kind ON entities(kind, mention_count DESC);

CREATE TABLE IF NOT EXISTS note_voice_meta (
    doc_id TEXT PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    asr_raw TEXT NOT NULL,
    asr_model TEXT NOT NULL DEFAULT '',
    speaker_profile TEXT NOT NULL DEFAULT '',
    prompt_used TEXT NOT NULL DEFAULT '',
    feedback_sent INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS raw_events (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    session_id TEXT NOT NULL,
    seq INTEGER NOT NULL DEFAULT 0,
    role TEXT NOT NULL,
    space TEXT NOT NULL DEFAULT 'general',
    content TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    event_time TEXT NOT NULL,
    ingested_at TEXT NOT NULL,
    consolidated INTEGER NOT NULL DEFAULT 0
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_raw_events_dedup
    ON raw_events(source, session_id, seq, content_hash);
CREATE INDEX IF NOT EXISTS idx_raw_events_unconsolidated
    ON raw_events(consolidated, event_time DESC);

CREATE TABLE IF NOT EXISTS ingest_cursors (
    source_key TEXT PRIMARY KEY,
    cursor_value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS memory_relations (
    src_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    dst_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    view TEXT NOT NULL,
    relation TEXT NOT NULL,
    confidence REAL NOT NULL DEFAULT 1.0,
    created_at TEXT NOT NULL,
    PRIMARY KEY (src_id, dst_id, view, relation)
);

CREATE INDEX IF NOT EXISTS idx_memory_relations_dst
    ON memory_relations(dst_id, view);

INSERT INTO schema_meta (key, value) VALUES ('schema_version', '4')
ON CONFLICT(key) DO UPDATE SET value = excluded.value;
"#;

/// Apply the WAL concurrency pragmas required for every Kora connection.
pub fn configure_connection(conn: &Connection) -> KoraResult<()> {
    let _mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    conn.execute_batch(
        "PRAGMA synchronous=NORMAL;
         PRAGMA busy_timeout=5000;
         PRAGMA foreign_keys=ON;
         PRAGMA cache_size=-32000;
         PRAGMA temp_store=MEMORY;",
    )?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    Ok(())
}

/// Create the v4 schema. Safe to call on every open, including existing v3 vaults.
pub fn init_schema(conn: &Connection) -> KoraResult<()> {
    retry_busy(|| {
        conn.execute_batch(SCHEMA)?;
        migrate_v4(conn)?;
        Ok(())
    })
}

fn migrate_v4(conn: &Connection) -> KoraResult<()> {
    if !memories_has_column(conn, "trust_tier")? {
        conn.execute(
            "ALTER TABLE memories ADD COLUMN trust_tier TEXT NOT NULL DEFAULT 'human'",
            [],
        )?;
    }
    conn.execute(
        "INSERT INTO schema_meta (key, value) VALUES ('schema_version', '4')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )?;
    Ok(())
}

fn memories_has_column(conn: &Connection, column: &str) -> KoraResult<bool> {
    let mut stmt = conn.prepare("PRAGMA table_info(memories)")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Open `index/kora.sqlite`, enable WAL, and initialize the schema.
pub fn open_db(paths: &KoraPaths) -> KoraResult<Connection> {
    paths.ensure_dirs()?;
    let conn = retry_busy(|| {
        let conn = Connection::open(&paths.db_path)?;
        configure_connection(&conn)?;
        Ok(conn)
    })?;
    init_schema(&conn)?;
    Ok(conn)
}

pub(crate) fn with_immediate_tx<T>(
    conn: &Connection,
    mut op: impl FnMut(&Connection) -> KoraResult<T>,
) -> KoraResult<T> {
    let mut delay_ms = 20u64;
    let mut last_busy = None;
    for _ in 0..8 {
        let tx = match Transaction::new_unchecked(conn, TransactionBehavior::Immediate) {
            Ok(tx) => tx,
            Err(err) if sqlite_is_busy(&err) => {
                last_busy = Some(KoraError::from(err));
                std::thread::sleep(Duration::from_millis(delay_ms));
                delay_ms = (delay_ms * 2).min(400);
                continue;
            }
            Err(err) => return Err(err.into()),
        };
        match op(&tx) {
            Ok(value) => match tx.commit() {
                Ok(()) => return Ok(value),
                Err(err) if sqlite_is_busy(&err) => {
                    last_busy = Some(KoraError::from(err));
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    delay_ms = (delay_ms * 2).min(400);
                }
                Err(err) => return Err(err.into()),
            },
            Err(err) if err.is_busy() => {
                drop(tx);
                last_busy = Some(err);
                std::thread::sleep(Duration::from_millis(delay_ms));
                delay_ms = (delay_ms * 2).min(400);
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_busy.unwrap_or_else(|| KoraError::invalid("sqlite remained busy")))
}

fn retry_busy<T>(mut op: impl FnMut() -> KoraResult<T>) -> KoraResult<T> {
    let mut delay_ms = 20u64;
    let mut last_busy = None;
    for _ in 0..8 {
        match op() {
            Ok(value) => return Ok(value),
            Err(err) if err.is_busy() => {
                last_busy = Some(err);
                std::thread::sleep(Duration::from_millis(delay_ms));
                delay_ms = (delay_ms * 2).min(400);
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_busy.unwrap_or_else(|| KoraError::invalid("sqlite remained busy")))
}
