//! Real BGE-small-zh ONNX eval plus embedding reindex dimension upgrades.

use kora_core::{
    open_db, CreateMemoryInput, Embedder, KoraEngine, KoraPaths, LocalBilingualEmbedder, NoteInput,
};
use tempfile::TempDir;

#[cfg(feature = "onnx")]
use kora_core::{cosine_similarity, OnnxEmbedder, OnnxModelConfig};
#[cfg(feature = "onnx")]
use std::path::PathBuf;
#[cfg(feature = "onnx")]
use std::time::Instant;

#[cfg(feature = "onnx")]
const BGE_DIR: &str = r"D:\kora_data\models\embedder";
#[cfg(feature = "onnx")]
const EAGER_ONNX: &str = r"C:\Users\LEE\.gemini\antigravity\brain\635f2a1b-255e-4427-aad6-fdb0b7f4f072\scratch\bge_eager.onnx";
#[cfg(feature = "onnx")]
const QUERY: &str = "无人机能耗优化与轨迹规划";
#[cfg(feature = "onnx")]
const RELATED: &str =
    "UAV trajectory optimization and energy minimization in mobile edge computing";
#[cfg(feature = "onnx")]
const UNRELATED: &str = "今天晚上吃红烧肉配米饭和番茄炒蛋";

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
    let dir = PathBuf::from(BGE_DIR);
    let mut config = OnnxModelConfig::from_dir(&dir)?;
    let eager = PathBuf::from(EAGER_ONNX);
    if eager.is_file() {
        eprintln!("onnx eval using eager export {}", eager.display());
        config.model_path = eager;
    }
    Some(config)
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

    let started = Instant::now();
    let query = embedder.embed(QUERY);
    let query_ms = started.elapsed().as_millis();
    let related_started = Instant::now();
    let related = embedder.embed(RELATED);
    let related_ms = related_started.elapsed().as_millis();
    let unrelated_started = Instant::now();
    let unrelated = embedder.embed(UNRELATED);
    let unrelated_ms = unrelated_started.elapsed().as_millis();

    assert_eq!(query.len(), 512);
    assert_eq!(related.len(), 512);
    assert_eq!(unrelated.len(), 512);
    let sim_related = cosine_similarity(&query, &related);
    let sim_unrelated = cosine_similarity(&query, &unrelated);
    println!(
        "onnx bge-small-zh latency_ms query={query_ms} related={related_ms} unrelated={unrelated_ms} cosine_related={sim_related:.4} cosine_unrelated={sim_unrelated:.4}"
    );
    assert!(
        sim_related > sim_unrelated + 0.15,
        "related={sim_related} unrelated={sim_unrelated}"
    );
    if !cfg!(debug_assertions) {
        assert!(
            query_ms < 250 && related_ms < 250 && unrelated_ms < 250,
            "release ONNX embed exceeded 250ms: query={query_ms} related={related_ms} unrelated={unrelated_ms}"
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
