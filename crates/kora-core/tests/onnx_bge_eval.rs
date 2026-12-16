//! Real BGE-small-zh ONNX eval plus embedding reindex dimension upgrades.

use kora_core::{
    open_db, CreateMemoryInput, Embedder, KoraEngine, KoraPaths, LocalBilingualEmbedder, NoteInput,
};
use tempfile::TempDir;

#[cfg(feature = "onnx")]
use kora_core::{cosine_similarity, OnnxEmbedder, OnnxModelConfig, SearchMode, SearchQuery};
#[cfg(feature = "onnx")]
use std::path::PathBuf;
#[cfg(feature = "onnx")]
use std::time::Instant;

#[cfg(feature = "onnx")]
const BGE_DIR: &str = r"D:\kora_data\models\embedder";
#[cfg(feature = "onnx")]
const QUERY: &str = "无人机能耗优化与轨迹规划";
#[cfg(feature = "onnx")]
const RELATED: &str =
    "UAV trajectory optimization and energy minimization in mobile edge computing";
#[cfg(feature = "onnx")]
const UNRELATED: &str = "今天晚上吃红烧肉配米饭和番茄炒蛋";
#[cfg(feature = "onnx")]
const CHUNK_UNIT: &str =
    "无人机能耗优化与轨迹规划 MAPPO offloading in multi-UAV MEC 场景。The controller minimizes energy while tracking the planned 3D trajectory. ";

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
            vector[1] = (weight * 0.37).sin();
        }
        let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
        if norm > 1e-12 {
            for value in &mut vector {
                *value /= norm;
            }
        }
        vector
    }
}

#[cfg(feature = "onnx")]
fn bge_config() -> Option<OnnxModelConfig> {
    OnnxModelConfig::from_dir(&PathBuf::from(BGE_DIR))
}

#[cfg(feature = "onnx")]
fn long_chunk(repeats: usize) -> String {
    CHUNK_UNIT.repeat(repeats)
}

fn seed_384_vault(root: &std::path::Path) {
    let engine = KoraEngine::open(Some(root), Box::new(LocalBilingualEmbedder)).expect("open 384");
    engine
        .create_note(&NoteInput {
            title: "UAV notes".to_string(),
            body: "无人机能耗优化与轨迹规划".to_string(),
            space: "uav-mec-rl".to_string(),
            tags: vec!["uav".to_string()],
            source: "human".to_string(),
        })
        .expect("note");
    engine
        .create_memory(&CreateMemoryInput {
            text: "Keep energy-aware UAV trajectories.".to_string(),
            kind: Some("conclusion".to_string()),
            space: Some("uav-mec-rl".to_string()),
            importance: None,
            source_agent: None,
            source_doc_ids: vec![],
            supersedes_hint: None,
            pinned: false,
        })
        .expect("memory");
}

#[test]
fn reindex_embeddings_upgrades_384_to_new_dimension() {
    let dir = TempDir::new().expect("tempdir");
    seed_384_vault(dir.path());
    let engine = KoraEngine::open_with_embedder(
        Some(dir.path()),
        Box::new(FixedDimEmbedder {
            dim: 16,
            name: "fixed-dim-16",
        }),
    )
    .expect("open 16");
    assert!(
        engine.needs_embedding_reindex().expect("needs"),
        "open must stay instant and report a pending embedding upgrade"
    );
    assert!(!engine.reindex_progress().active);
    let conn = open_db(&KoraPaths::from_root(dir.path())).expect("db");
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
    let report = engine.reindex_embeddings_batched(8).expect("reindex");
    assert_eq!(report.dim, 16);
    assert_eq!(report.embedder_model, "fixed-dim-16");
    assert!(report.chunks_reindexed >= 1);
    assert!(report.memories_reindexed >= 1);
    assert!(!engine.needs_embedding_reindex().expect("after"));
    assert!(!engine.reindex_progress().active);
    let chunk_len: i64 = conn
        .query_row(
            "SELECT length(vector) FROM chunk_vectors LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("chunk bytes after");
    assert_eq!(chunk_len, 64);
    let memory_len: i64 = conn
        .query_row(
            "SELECT length(vector) FROM memories WHERE vector IS NOT NULL LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("memory bytes");
    assert_eq!(memory_len, 64);
}

#[cfg(feature = "onnx")]
#[test]
fn real_bge_onnx_ranks_related_doc_and_reindexes() {
    let Some(config) = bge_config() else {
        eprintln!("skipping real BGE eval; {BGE_DIR}\\model.onnx not found");
        return;
    };
    config.validate().expect("validate BGE files");
    let embedder = OnnxEmbedder::load(&config).expect("load BGE onnx");
    assert_eq!(embedder.dim(), 512);
    assert!(embedder.is_neural());

    let chunk_text = long_chunk(24);
    let started = Instant::now();
    let query = embedder.embed(QUERY);
    let query_ms = started.elapsed().as_secs_f64() * 1000.0;
    let chunk_started = Instant::now();
    let chunk = embedder.embed(&chunk_text);
    let chunk_ms = chunk_started.elapsed().as_secs_f64() * 1000.0;
    let related = embedder.embed(RELATED);
    let unrelated = embedder.embed(UNRELATED);
    let batch_texts: Vec<String> = (0..16).map(|i| format!("{chunk_text} batch-{i}")).collect();
    let batch_refs: Vec<&str> = batch_texts.iter().map(String::as_str).collect();
    let batch_started = Instant::now();
    let batch = embedder.embed_batch(&batch_refs);
    let batch_ms = batch_started.elapsed().as_secs_f64() * 1000.0;
    let batch_per_chunk = batch_ms / 16.0;

    assert_eq!(query.len(), 512);
    assert_eq!(chunk.len(), 512);
    assert_eq!(related.len(), 512);
    assert_eq!(unrelated.len(), 512);
    assert_eq!(batch.len(), 16);
    assert!(batch.iter().all(|vector| vector.len() == 512));
    let sim_related = cosine_similarity(&query, &related);
    let sim_unrelated = cosine_similarity(&query, &unrelated);
    println!(
        "onnx bge-small-zh latency_ms query16={query_ms:.2} chunk256={chunk_ms:.2} batch16x256={batch_ms:.2} ({batch_per_chunk:.2} ms/chunk) cosine_related={sim_related:.4} cosine_unrelated={sim_unrelated:.4}"
    );
    assert!(
        sim_related > sim_unrelated + 0.15,
        "related={sim_related} unrelated={sim_unrelated}"
    );
    if !cfg!(debug_assertions) {
        assert!(
            query_ms < 100.0,
            "release 16-token query exceeded 100ms: {query_ms:.2}"
        );
        assert!(
            chunk_ms < 250.0,
            "release 256-token chunk exceeded 250ms: {chunk_ms:.2}"
        );
        assert!(
            batch_ms < 2000.0,
            "release batch 16x256 exceeded 2000ms: {batch_ms:.2}"
        );
    }

    let dir = TempDir::new().expect("tempdir");
    seed_384_vault(dir.path());
    let engine = KoraEngine::open_with_embedder(Some(dir.path()), Box::new(embedder))
        .expect("open with BGE");
    assert!(engine.needs_embedding_reindex().expect("needs bge reindex"));
    let conn = open_db(&KoraPaths::from_root(dir.path())).expect("db");
    let dim: i64 = conn
        .query_row("SELECT dim FROM chunk_vectors LIMIT 1", [], |row| {
            row.get(0)
        })
        .expect("dim");
    assert_eq!(dim, 384, "open must not reindex synchronously");
    let report = engine.reindex_embeddings().expect("reindex bge");
    assert_eq!(report.dim, 512);
    assert!(report.chunks_reindexed >= 1);
    assert!(report.memories_reindexed >= 1);
    assert!(!engine.needs_embedding_reindex().expect("after bge"));
    assert!(!engine.reindex_progress().active);
}

#[cfg(feature = "onnx")]
#[test]
fn deferred_folder_import_indexes_fts_before_neural_vectors() {
    let Some(config) = bge_config() else {
        eprintln!("skipping deferred import eval; {BGE_DIR}\\model.onnx not found");
        return;
    };
    let embedder = OnnxEmbedder::load(&config).expect("load BGE onnx");
    let home = TempDir::new().expect("home");
    let vault = TempDir::new().expect("vault");
    std::fs::write(
        vault.path().join("alpha.md"),
        "DEFERREDTOKENALPHA 无人机能耗优化与轨迹规划\n",
    )
    .expect("alpha");
    std::fs::write(
        vault.path().join("beta.md"),
        "DEFERREDTOKENBETA MAPPO offloading in multi-UAV MEC\n",
    )
    .expect("beta");

    let engine =
        KoraEngine::open_with_embedder(Some(home.path()), Box::new(embedder)).expect("open neural");
    let started = Instant::now();
    let report = engine
        .import_folder(vault.path(), Some("uav-mec-rl"), 0)
        .expect("import");
    let import_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "deferred import_folder latency_ms={import_ms:.2} imported={}",
        report.imported
    );
    assert_eq!(report.failed, 0, "{:?}", report.errors);
    assert_eq!(report.imported, 2);
    assert!(
        import_ms < 1500.0,
        "neural import_folder must stay under 1.5s, got {import_ms:.2}ms"
    );

    let conn = open_db(&KoraPaths::from_root(home.path())).expect("db");
    let pending: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunk_vectors WHERE length(vector) = 0",
            [],
            |row| row.get(0),
        )
        .expect("pending");
    assert!(pending >= 2, "pending vectors={pending}");
    assert!(engine.needs_embedding_reindex().expect("needs pending"));

    let mut query = SearchQuery::new("DEFERREDTOKENALPHA");
    query.mode = SearchMode::Bm25;
    query.limit = 10;
    let hits = engine.search(&query).expect("fts");
    assert!(
        hits.iter()
            .any(|hit| hit.snippet.contains("DEFERREDTOKENALPHA")
                || hit.title.to_lowercase().contains("alpha")),
        "FTS5 must match pending notes immediately: {hits:?}"
    );

    let report = engine
        .reindex_embeddings_batched(16)
        .expect("batched reindex");
    assert_eq!(report.dim, 512);
    assert!(report.chunks_reindexed >= 2);
    assert!(!engine.needs_embedding_reindex().expect("after batched"));
    let pending: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunk_vectors WHERE length(vector) = 0",
            [],
            |row| row.get(0),
        )
        .expect("pending after");
    assert_eq!(pending, 0);
    let width: i64 = conn
        .query_row(
            "SELECT length(vector) FROM chunk_vectors LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("width");
    assert_eq!(width, 512 * 4);
}
