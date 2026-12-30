use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection, OptionalExtension};

use crate::db::with_immediate_tx;
use crate::embedder::encode_f32_le;
use crate::KoraResult;

use super::KoraEngine;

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

impl KoraEngine {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedder::Embedder;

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
}
