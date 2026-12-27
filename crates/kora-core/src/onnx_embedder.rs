//! Optional offline ONNX embedder auto-detect, plus a pure-Rust WordPiece tokenizer.
//!
//! Default builds never download models or native runtimes. When
//! `$KORA_HOME/models/embedder/model.onnx` and a vocab are absent, or the
//! `onnx` Cargo feature is off, [`auto_embedder`] returns [`LocalBilingualEmbedder`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(feature = "onnx")]
use std::sync::OnceLock;

use crate::embedder::{Embedder, LocalBilingualEmbedder};
use crate::paths::KoraPaths;
use crate::tokenizer::is_cjk_han;
use crate::{KoraError, KoraResult};

/// Default dense width used when `config.json` does not set `dim`.
pub const DEFAULT_ONNX_DIM: usize = 384;
/// Default WordPiece sequence cap used when `config.json` omits `max_seq_len`.
pub const DEFAULT_ONNX_MAX_SEQ_LEN: usize = 256;

/// Filesystem + hyperparameter description of a local ONNX embedder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnnxModelConfig {
    pub model_path: PathBuf,
    pub vocab_path: PathBuf,
    pub dim: usize,
    pub max_seq_len: usize,
    pub model_name: String,
}

impl OnnxModelConfig {
    /// Look for `models/embedder/model.onnx` plus `vocab.txt` or `tokenizer.json`.
    #[must_use]
    pub fn detect(paths: &KoraPaths) -> Option<Self> {
        Self::from_dir(&paths.embedder_dir())
    }

    /// Parse an embedder directory. Returns `None` when the ONNX file or vocab is missing.
    #[must_use]
    pub fn from_dir(dir: &Path) -> Option<Self> {
        let model_path = dir.join("model.onnx");
        if !model_path.is_file() {
            return None;
        }
        let vocab_txt = dir.join("vocab.txt");
        let tokenizer_json = dir.join("tokenizer.json");
        let vocab_path = if tokenizer_json.is_file() {
            tokenizer_json
        } else if vocab_txt.is_file() {
            vocab_txt
        } else {
            return None;
        };
        let mut dim = DEFAULT_ONNX_DIM;
        let mut max_seq_len = DEFAULT_ONNX_MAX_SEQ_LEN;
        let mut model_name = "local-onnx-embedder".to_string();
        let config_path = dir.join("config.json");
        if config_path.is_file() {
            if let Ok(text) = std::fs::read_to_string(&config_path) {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(parsed) =
                        json_usize(&value, &["dim", "hidden_size", "embedding_size"])
                    {
                        dim = parsed;
                    }
                    if let Some(parsed) =
                        json_usize(&value, &["max_seq_len", "max_position_embeddings"])
                    {
                        max_seq_len = parsed;
                    }
                    if let Some(name) = json_string(&value, &["model_name", "name"]) {
                        if !name.is_empty() {
                            model_name = name;
                        }
                    }
                }
            }
        }
        Some(Self {
            model_path,
            vocab_path,
            dim,
            max_seq_len,
            model_name,
        })
    }

    /// Confirm the ONNX blob, vocab, and dimensions are usable.
    pub fn validate(&self) -> KoraResult<()> {
        if !self.model_path.is_file() {
            return Err(KoraError::invalid(format!(
                "onnx model missing: {}",
                self.model_path.display()
            )));
        }
        let meta = std::fs::metadata(&self.model_path)
            .map_err(|source| KoraError::io(&self.model_path, source))?;
        if meta.len() == 0 {
            return Err(KoraError::invalid("onnx model file is empty"));
        }
        if !(8..=4096).contains(&self.dim) {
            return Err(KoraError::invalid(format!(
                "onnx embedder dim {} is outside 8..=4096",
                self.dim
            )));
        }
        if !(8..=8192).contains(&self.max_seq_len) {
            return Err(KoraError::invalid(format!(
                "onnx max_seq_len {} is outside 8..=8192",
                self.max_seq_len
            )));
        }
        if !self.vocab_path.is_file() {
            return Err(KoraError::invalid(format!(
                "onnx vocab missing: {}",
                self.vocab_path.display()
            )));
        }
        let vocab_meta = std::fs::metadata(&self.vocab_path)
            .map_err(|source| KoraError::io(&self.vocab_path, source))?;
        if vocab_meta.len() == 0 {
            return Err(KoraError::invalid("onnx vocab is empty"));
        }
        Ok(())
    }
}

/// Pure-Rust WordPiece tokenizer compatible with `vocab.txt` and Hugging Face `tokenizer.json`.
#[derive(Debug, Clone)]
pub struct WordPieceTokenizer {
    vocab: HashMap<String, i32>,
    unk_token: String,
    max_input_chars: usize,
    /// True when every ASCII-alphabetic vocab piece is lowercase (BERT / BGE uncased).
    uncased: bool,
}

impl WordPieceTokenizer {
    /// Load `vocab.txt` (one token per line) or Hugging Face `tokenizer.json`.
    pub fn load(path: &Path) -> KoraResult<Self> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if name.eq_ignore_ascii_case("tokenizer.json") {
            Self::from_tokenizer_json(path)
        } else {
            Self::from_vocab_file(path)
        }
    }

    /// Load a BERT-style `vocab.txt`.
    pub fn from_vocab_file(path: &Path) -> KoraResult<Self> {
        let text = std::fs::read_to_string(path).map_err(|source| KoraError::io(path, source))?;
        Self::from_vocab_lines(text.lines())
    }

    /// Build a tokenizer from vocab lines in id order.
    pub fn from_vocab_lines<I, S>(lines: I) -> KoraResult<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut vocab = HashMap::new();
        let mut next_id = 0i32;
        for line in lines {
            let token = line.as_ref().trim_end_matches(['\n', '\r']).to_string();
            vocab.entry(token).or_insert(next_id);
            next_id = next_id
                .checked_add(1)
                .ok_or_else(|| KoraError::invalid("wordpiece vocab exceeds i32"))?;
        }
        Self::from_vocab_map(vocab)
    }

    /// Load Hugging Face `tokenizer.json` (`model.vocab` object or array).
    pub fn from_tokenizer_json(path: &Path) -> KoraResult<Self> {
        let text = std::fs::read_to_string(path).map_err(|source| KoraError::io(path, source))?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|err| KoraError::invalid(format!("invalid tokenizer.json: {err}")))?;
        let vocab_value = value
            .pointer("/model/vocab")
            .or_else(|| value.get("vocab"))
            .ok_or_else(|| KoraError::invalid("tokenizer.json missing model.vocab"))?;
        let mut vocab = HashMap::new();
        match vocab_value {
            serde_json::Value::Object(map) => {
                for (token, id) in map {
                    let id = id.as_i64().unwrap_or(vocab.len() as i64) as i32;
                    vocab.entry(token.clone()).or_insert(id);
                }
            }
            serde_json::Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    let token = if let Some(token) = item.as_str() {
                        token.to_string()
                    } else if let Some(pair) = item.as_array() {
                        pair.first()
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    } else {
                        String::new()
                    };
                    if token.is_empty() {
                        continue;
                    }
                    let id = i32::try_from(index)
                        .map_err(|_| KoraError::invalid("wordpiece vocab exceeds i32"))?;
                    vocab.entry(token).or_insert(id);
                }
            }
            _ => {
                return Err(KoraError::invalid(
                    "tokenizer.json vocab must be an object or array",
                ));
            }
        }
        Self::from_vocab_map(vocab)
    }

    fn from_vocab_map(mut vocab: HashMap<String, i32>) -> KoraResult<Self> {
        if vocab.is_empty() {
            return Err(KoraError::invalid("wordpiece vocab is empty"));
        }
        if !vocab.contains_key("[UNK]") {
            let id = i32::try_from(vocab.len())
                .map_err(|_| KoraError::invalid("wordpiece vocab exceeds i32"))?;
            vocab.insert("[UNK]".to_string(), id);
        }
        let uncased = vocab_is_uncased(&vocab);
        Ok(Self {
            vocab,
            unk_token: "[UNK]".to_string(),
            max_input_chars: 200,
            uncased,
        })
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.vocab.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vocab.is_empty()
    }

    #[must_use]
    pub fn unk_id(&self) -> i32 {
        self.id(&self.unk_token)
    }

    #[must_use]
    pub fn id(&self, token: &str) -> i32 {
        self.vocab
            .get(token)
            .copied()
            .unwrap_or_else(|| self.vocab.get(&self.unk_token).copied().unwrap_or(0))
    }

    #[must_use]
    pub fn is_uncased(&self) -> bool {
        self.uncased
    }

    /// WordPiece tokens for `text` (no special `[CLS]` / `[SEP]` wrappers).
    #[must_use]
    pub fn encode(&self, text: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        for piece in basic_tokens(text, self.uncased) {
            tokens.extend(self.wordpiece(&piece));
        }
        tokens
    }

    /// Vocab ids for [`Self::encode`].
    #[must_use]
    pub fn encode_ids(&self, text: &str) -> Vec<i32> {
        self.encode(text)
            .iter()
            .map(|token| self.id(token))
            .collect()
    }

    /// BERT-style `[CLS] tokens [SEP]` ids, truncated to `max_seq_len.min(256)`.
    #[must_use]
    pub fn encode_with_specials(&self, text: &str, max_seq_len: usize) -> Vec<i64> {
        let max_seq_len = max_seq_len.clamp(2, 256);
        let mut pieces = self.encode_ids(text);
        let budget = max_seq_len.saturating_sub(2);
        if pieces.len() > budget {
            pieces.truncate(budget);
        }
        let mut ids = Vec::with_capacity(pieces.len() + 2);
        ids.push(i64::from(self.id("[CLS]")));
        ids.extend(pieces.into_iter().map(i64::from));
        ids.push(i64::from(self.id("[SEP]")));
        ids
    }

    fn wordpiece(&self, word: &str) -> Vec<String> {
        if word.chars().count() > self.max_input_chars {
            return vec![self.unk_token.clone()];
        }
        if is_special_wordpiece_token(word) {
            return if self.vocab.contains_key(word) {
                vec![word.to_string()]
            } else {
                vec![self.unk_token.clone()]
            };
        }
        if self.vocab.contains_key(word) {
            return vec![word.to_string()];
        }
        let lowered = ascii_lower_preserve(word);
        if lowered != word {
            let pieces = self.wordpiece_greedy(&lowered);
            if !pieces.is_empty() && pieces.iter().all(|token| token != &self.unk_token) {
                return pieces;
            }
            if self.vocab.contains_key(&lowered) {
                return vec![lowered];
            }
        }
        self.wordpiece_greedy(word)
    }

    fn wordpiece_greedy(&self, word: &str) -> Vec<String> {
        if self.vocab.contains_key(word) {
            return vec![word.to_string()];
        }
        let chars: Vec<char> = word.chars().collect();
        if chars.is_empty() {
            return Vec::new();
        }
        let mut tokens = Vec::new();
        let mut start = 0usize;
        while start < chars.len() {
            let mut end = chars.len();
            let mut cur: Option<String> = None;
            while start < end {
                let mut substr: String = chars[start..end].iter().collect();
                if start > 0 {
                    substr = format!("##{substr}");
                }
                if self.vocab_has(&substr) {
                    cur = Some(self.canonicalize_piece(substr));
                    break;
                }
                end -= 1;
            }
            match cur {
                Some(token) => {
                    tokens.push(token);
                    start = end;
                }
                None => return vec![self.unk_token.clone()],
            }
        }
        tokens
    }

    fn vocab_has(&self, token: &str) -> bool {
        if self.vocab.contains_key(token) {
            return true;
        }
        if is_special_wordpiece_token(token) {
            return false;
        }
        let lowered = ascii_lower_preserve(token);
        lowered != token && self.vocab.contains_key(&lowered)
    }

    fn canonicalize_piece(&self, token: String) -> String {
        if self.vocab.contains_key(&token) {
            return token;
        }
        let lowered = ascii_lower_preserve(&token);
        if self.vocab.contains_key(&lowered) {
            lowered
        } else {
            token
        }
    }
}

/// Locate Microsoft C++ `onnxruntime.dll` for dynamic loading.
///
/// Search order: `ORT_DYLIB_PATH`, `model_dir`, next to the current executable
/// (and `resources/`), then the desktop Tauri resources path for cargo tests.
#[must_use]
pub fn find_onnxruntime_dll(model_dir: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("ORT_DYLIB_PATH") {
        candidates.push(PathBuf::from(path));
    }
    candidates.push(model_dir.join("onnxruntime.dll"));
    candidates.push(
        model_dir
            .join("..")
            .join("embedder")
            .join("onnxruntime.dll"),
    );
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        candidates.push(exe_dir.join("onnxruntime.dll"));
        candidates.push(exe_dir.join("resources").join("onnxruntime.dll"));
        candidates.push(exe_dir.join("..").join("resources").join("onnxruntime.dll"));
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/kora-desktop/src-tauri/resources/onnxruntime.dll"),
    );
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(feature = "onnx")]
pub(crate) fn ensure_ort_loaded(dll_path: &Path) -> Result<(), String> {
    static ORT_INIT: OnceLock<Result<(), String>> = OnceLock::new();
    let result = ORT_INIT.get_or_init(|| {
        ort::init_from(dll_path.to_string_lossy().as_ref())
            .commit()
            .map(|_| ())
            .map_err(|err| err.to_string())
    });
    match result {
        Ok(()) => Ok(()),
        Err(err) => Err(err.clone()),
    }
}

#[cfg(feature = "onnx")]
pub(crate) fn ort_err(err: impl std::fmt::Display) -> crate::KoraError {
    crate::KoraError::invalid(format!("onnx: {err}"))
}

/// Pick a local ONNX embedder when model files exist and load successfully.
///
/// Missing or invalid `$KORA_HOME/models/embedder/model.onnx` falls back to
/// [`LocalBilingualEmbedder`] with zero network downloads.
#[must_use]
pub fn auto_embedder(paths: &KoraPaths) -> Box<dyn Embedder> {
    match try_onnx_embedder(paths) {
        Some(embedder) => embedder,
        None => Box::new(LocalBilingualEmbedder),
    }
}

/// Detect a local ONNX embedder without loading `onnxruntime` or the session.
///
/// [`Embedder::embed`] / [`Embedder::embed_batch`] load the runtime on first use
/// so MCP tools such as `kora_context` stay cheap. Missing or invalid model
/// files still fall back to [`LocalBilingualEmbedder`] immediately.
#[must_use]
pub fn lazy_auto_embedder(paths: &KoraPaths) -> Box<dyn Embedder> {
    match OnnxModelConfig::detect(paths) {
        Some(config) if config.validate().is_ok() => Box::new(LazyOnnxEmbedder::pending(config)),
        _ => Box::new(LocalBilingualEmbedder),
    }
}

/// Defers `onnxruntime` session load until the first neural embed call.
struct LazyOnnxEmbedder {
    pending_name: String,
    pending_dim: usize,
    pending_neural: bool,
    config: OnnxModelConfig,
    inner: std::sync::OnceLock<Box<dyn Embedder>>,
}

impl LazyOnnxEmbedder {
    fn pending(config: OnnxModelConfig) -> Self {
        Self {
            pending_name: config.model_name.clone(),
            pending_dim: config.dim,
            pending_neural: true,
            config,
            inner: std::sync::OnceLock::new(),
        }
    }

    fn resolve(&self) -> &dyn Embedder {
        self.inner
            .get_or_init(|| match load_onnx_embedder(self.config.clone()) {
                Some(embedder) => embedder,
                None => Box::new(LocalBilingualEmbedder),
            })
            .as_ref()
    }
}

impl Embedder for LazyOnnxEmbedder {
    fn model_name(&self) -> &str {
        self.inner
            .get()
            .map(|embedder| embedder.model_name())
            .unwrap_or(&self.pending_name)
    }

    fn dim(&self) -> usize {
        self.inner
            .get()
            .map(|embedder| embedder.dim())
            .unwrap_or(self.pending_dim)
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        self.resolve().embed(text)
    }

    fn embed_batch(&self, texts: &[&str]) -> Vec<Vec<f32>> {
        self.resolve().embed_batch(texts)
    }

    fn is_neural(&self) -> bool {
        self.inner
            .get()
            .map(|embedder| embedder.is_neural())
            .unwrap_or(self.pending_neural)
    }
}

fn try_onnx_embedder(paths: &KoraPaths) -> Option<Box<dyn Embedder>> {
    let config = OnnxModelConfig::detect(paths)?;
    config.validate().ok()?;
    load_onnx_embedder(config)
}

#[cfg(feature = "onnx")]
fn load_onnx_embedder(config: OnnxModelConfig) -> Option<Box<dyn Embedder>> {
    match OnnxEmbedder::load(&config) {
        Ok(embedder) => Some(Box::new(embedder)),
        Err(err) => {
            eprintln!(
                "kora-core: onnx embedder load failed ({err}); falling back to {}",
                LocalBilingualEmbedder::MODEL
            );
            None
        }
    }
}

#[cfg(not(feature = "onnx"))]
fn load_onnx_embedder(_config: OnnxModelConfig) -> Option<Box<dyn Embedder>> {
    None
}

/// Microsoft C++ ONNX Runtime BERT / BGE embedder. Requires the `onnx` Cargo feature.
#[cfg(feature = "onnx")]
pub struct OnnxEmbedder {
    name: String,
    dim: usize,
    max_seq_len: usize,
    tokenizer: WordPieceTokenizer,
    pad_id: i64,
    ids_name: String,
    mask_name: String,
    types_name: Option<String>,
    session: std::sync::Mutex<ort::session::Session>,
}

#[cfg(feature = "onnx")]
impl OnnxEmbedder {
    /// Load `config.model_path` with dynamically loaded `onnxruntime.dll`.
    pub fn load(config: &OnnxModelConfig) -> crate::KoraResult<Self> {
        config.validate()?;
        let model_dir = config.model_path.parent().unwrap_or_else(|| Path::new("."));
        let dll_path = find_onnxruntime_dll(model_dir).ok_or_else(|| {
            crate::KoraError::invalid(
                "onnxruntime.dll not found (set ORT_DYLIB_PATH or place it next to the model)",
            )
        })?;
        ensure_ort_loaded(&dll_path).map_err(crate::KoraError::invalid)?;
        let tokenizer = WordPieceTokenizer::load(&config.vocab_path)?;
        let max_seq_len = config.max_seq_len.clamp(2, 256);
        let session = ort::session::Session::builder()
            .map_err(ort_err)?
            .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
            .map_err(ort_err)?
            .with_intra_threads(4)
            .map_err(ort_err)?
            .with_memory_pattern(false)
            .map_err(ort_err)?
            .commit_from_file(&config.model_path)
            .map_err(ort_err)?;
        let (ids_name, mask_name, types_name) = resolve_input_names(&session);
        Ok(Self {
            name: config.model_name.clone(),
            dim: config.dim,
            max_seq_len,
            pad_id: i64::from(tokenizer.id("[PAD]")),
            tokenizer,
            ids_name,
            mask_name,
            types_name,
            session: std::sync::Mutex::new(session),
        })
    }

    fn embed_batch_neural(&self, texts: &[&str]) -> crate::KoraResult<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let encoded: Vec<Vec<i64>> = texts
            .iter()
            .map(|text| {
                let mut ids = self.tokenizer.encode_with_specials(text, self.max_seq_len);
                if ids.is_empty() {
                    ids = self.tokenizer.encode_with_specials("", self.max_seq_len);
                }
                ids
            })
            .collect();
        let batch = encoded.len();
        let batch_max_len = encoded.iter().map(Vec::len).max().unwrap_or(2).max(2);
        let mut ids = ndarray::Array2::<i64>::from_elem((batch, batch_max_len), self.pad_id);
        let mut mask = ndarray::Array2::<i64>::zeros((batch, batch_max_len));
        let types = ndarray::Array2::<i64>::zeros((batch, batch_max_len));
        for (row, tokens) in encoded.iter().enumerate() {
            for (col, token) in tokens.iter().enumerate() {
                ids[[row, col]] = *token;
                mask[[row, col]] = 1;
            }
        }
        let mut session = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        run_and_extract_cls(
            &mut session,
            &self.ids_name,
            &self.mask_name,
            self.types_name.as_deref(),
            ids,
            mask,
            types,
            batch,
            self.dim,
        )
    }
}

#[cfg(feature = "onnx")]
impl Embedder for OnnxEmbedder {
    fn model_name(&self) -> &str {
        &self.name
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        self.embed_batch(&[text])
            .into_iter()
            .next()
            .unwrap_or_else(|| vec![0.0; self.dim])
    }

    fn embed_batch(&self, texts: &[&str]) -> Vec<Vec<f32>> {
        match self.embed_batch_neural(texts) {
            Ok(vectors) => vectors,
            Err(err) => {
                eprintln!("kora-core: onnx embedder inference failed: {err}");
                texts.iter().map(|_| Vec::new()).collect()
            }
        }
    }

    fn is_neural(&self) -> bool {
        true
    }
}

#[cfg(feature = "onnx")]
fn resolve_input_names(session: &ort::session::Session) -> (String, String, Option<String>) {
    let names: Vec<String> = session
        .inputs
        .iter()
        .map(|input| input.name.clone())
        .collect();
    let find = |needles: &[&str]| {
        names
            .iter()
            .find(|name| {
                let lower = name.to_ascii_lowercase();
                needles.iter().any(|needle| lower.contains(needle))
            })
            .cloned()
    };
    let ids_name = find(&["input_ids", "input.1"])
        .or_else(|| names.first().cloned())
        .unwrap_or_else(|| "input_ids".to_string());
    let mask_name = find(&["attention_mask", "input.2"]).unwrap_or_else(|| {
        names
            .get(1)
            .cloned()
            .unwrap_or_else(|| "attention_mask".to_string())
    });
    let types_name = find(&["token_type"]).or_else(|| {
        if names.len() >= 3 {
            names.get(2).cloned()
        } else {
            None
        }
    });
    (ids_name, mask_name, types_name)
}

#[cfg(feature = "onnx")]
#[allow(clippy::too_many_arguments)]
fn run_and_extract_cls(
    session: &mut ort::session::Session,
    ids_name: &str,
    mask_name: &str,
    types_name: Option<&str>,
    ids: ndarray::Array2<i64>,
    mask: ndarray::Array2<i64>,
    types: ndarray::Array2<i64>,
    batch: usize,
    dim: usize,
) -> crate::KoraResult<Vec<Vec<f32>>> {
    use ort::value::Tensor;

    let outputs = if let Some(types_name) = types_name {
        session
            .run(ort::inputs![
                ids_name => Tensor::from_array(ids).map_err(ort_err)?,
                mask_name => Tensor::from_array(mask).map_err(ort_err)?,
                types_name => Tensor::from_array(types).map_err(ort_err)?,
            ])
            .map_err(ort_err)?
    } else {
        session
            .run(ort::inputs![
                ids_name => Tensor::from_array(ids).map_err(ort_err)?,
                mask_name => Tensor::from_array(mask).map_err(ort_err)?,
            ])
            .map_err(ort_err)?
    };
    if outputs.len() == 0 {
        return Err(crate::KoraError::invalid("onnx model produced no outputs"));
    }
    let view = outputs[0].try_extract_array::<f32>().map_err(ort_err)?;
    extract_cls_from_view(&view, batch, dim)
}

#[cfg(feature = "onnx")]
fn extract_cls_from_view(
    view: &ndarray::ArrayViewD<'_, f32>,
    batch: usize,
    dim: usize,
) -> crate::KoraResult<Vec<Vec<f32>>> {
    let mut vectors = Vec::with_capacity(batch);
    match view.ndim() {
        3 => {
            let shaped = view
                .clone()
                .into_dimensionality::<ndarray::Ix3>()
                .map_err(|err| crate::KoraError::invalid(format!("onnx output ndim: {err}")))?;
            if shaped.shape()[0] != batch {
                return Err(crate::KoraError::invalid(format!(
                    "onnx batch {} != {batch}",
                    shaped.shape()[0]
                )));
            }
            let hidden = shaped.shape()[2].min(dim);
            for i in 0..batch {
                let mut vector = vec![0.0f32; dim];
                for d in 0..hidden {
                    vector[d] = shaped[[i, 0, d]];
                }
                crate::embedder::l2_normalize(&mut vector);
                vectors.push(vector);
            }
        }
        2 => {
            let shaped = view
                .clone()
                .into_dimensionality::<ndarray::Ix2>()
                .map_err(|err| crate::KoraError::invalid(format!("onnx output ndim: {err}")))?;
            if shaped.shape()[0] != batch {
                return Err(crate::KoraError::invalid(format!(
                    "onnx batch {} != {batch}",
                    shaped.shape()[0]
                )));
            }
            let hidden = shaped.shape()[1].min(dim);
            for i in 0..batch {
                let mut vector = vec![0.0f32; dim];
                for d in 0..hidden {
                    vector[d] = shaped[[i, d]];
                }
                crate::embedder::l2_normalize(&mut vector);
                vectors.push(vector);
            }
        }
        _ => {
            return Err(crate::KoraError::invalid(format!(
                "unexpected onnx output shape {:?}",
                view.shape()
            )));
        }
    }
    Ok(vectors)
}

fn json_usize(value: &serde_json::Value, keys: &[&str]) -> Option<usize> {
    for key in keys {
        if let Some(number) = value.get(*key).and_then(serde_json::Value::as_u64) {
            return usize::try_from(number).ok();
        }
    }
    None
}

fn json_string(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(text) = value
            .get(*key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            return Some(text.to_string());
        }
    }
    None
}

fn vocab_is_uncased(vocab: &HashMap<String, i32>) -> bool {
    let mut saw_ascii = false;
    for token in vocab.keys() {
        if is_special_wordpiece_token(token) {
            continue;
        }
        let core = token.strip_prefix("##").unwrap_or(token);
        if !core.chars().any(|ch| ch.is_ascii_alphabetic()) {
            continue;
        }
        saw_ascii = true;
        if core.chars().any(|ch| ch.is_ascii_uppercase()) {
            return false;
        }
    }
    saw_ascii
}

fn is_special_wordpiece_token(token: &str) -> bool {
    token.starts_with('[') && token.ends_with(']') && token.len() >= 3
}

fn ascii_lower_preserve(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii_uppercase() {
                ch.to_ascii_lowercase()
            } else {
                ch
            }
        })
        .collect()
}

fn basic_tokens(text: &str, uncased: bool) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            flush_basic(&mut current, &mut tokens, uncased);
        } else if is_cjk_han(ch) || is_wordpiece_punct(ch) {
            flush_basic(&mut current, &mut tokens, uncased);
            tokens.push(ch.to_string());
        } else {
            current.push(ch);
        }
    }
    flush_basic(&mut current, &mut tokens, uncased);
    tokens
}

fn flush_basic(current: &mut String, tokens: &mut Vec<String>, uncased: bool) {
    if current.is_empty() {
        return;
    }
    let token = std::mem::take(current);
    if uncased && !is_special_wordpiece_token(&token) {
        tokens.push(ascii_lower_preserve(&token));
    } else {
        tokens.push(token);
    }
}

fn is_wordpiece_punct(ch: char) -> bool {
    ch.is_ascii_punctuation() || matches!(ch, '。' | '，' | '、' | '；' | '：' | '！' | '？')
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_embedder_files(dir: &Path, dim: usize, vocab: &str) {
        let embedder = dir.join("models").join("embedder");
        std::fs::create_dir_all(&embedder).unwrap();
        std::fs::write(embedder.join("model.onnx"), b"onnx-placeholder").unwrap();
        std::fs::write(embedder.join("vocab.txt"), vocab).unwrap();
        std::fs::write(
            embedder.join("config.json"),
            format!(r#"{{"dim":{dim},"max_seq_len":128,"model_name":"unit-onnx"}}"#),
        )
        .unwrap();
    }

    fn sample_vocab() -> &'static str {
        "[PAD]\n[UNK]\n[CLS]\n[SEP]\nhello\nworld\nun\n##aff\n##able\n你\n好\n"
    }

    #[test]
    fn auto_embedder_falls_back_when_model_files_are_absent() {
        let dir = TempDir::new().unwrap();
        let paths = KoraPaths::from_root(dir.path());
        assert!(OnnxModelConfig::detect(&paths).is_none());
        let embedder = auto_embedder(&paths);
        assert_eq!(embedder.model_name(), LocalBilingualEmbedder::MODEL);
        assert_eq!(embedder.dim(), LocalBilingualEmbedder::DIM);
        let vector = embedder.embed("MAPPO 无人机");
        assert_eq!(vector.len(), LocalBilingualEmbedder::DIM);
    }

    #[test]
    fn detects_and_validates_model_config_then_falls_back_on_invalid_onnx() {
        let dir = TempDir::new().unwrap();
        write_embedder_files(dir.path(), 384, sample_vocab());
        let paths = KoraPaths::from_root(dir.path());
        let config = OnnxModelConfig::detect(&paths).expect("config");
        assert_eq!(config.dim, 384);
        assert_eq!(config.max_seq_len, 128);
        assert_eq!(config.model_name, "unit-onnx");
        config.validate().expect("valid onnx hook files");
        let tokenizer = WordPieceTokenizer::load(&config.vocab_path).unwrap();
        assert!(tokenizer.len() >= 8);
        assert_eq!(tokenizer.encode("hello world"), vec!["hello", "world"]);
        let specials = tokenizer.encode_with_specials("hello", 8);
        assert_eq!(
            specials.first().copied(),
            Some(i64::from(tokenizer.id("[CLS]")))
        );
        assert_eq!(
            specials.last().copied(),
            Some(i64::from(tokenizer.id("[SEP]")))
        );
        let embedder = auto_embedder(&paths);
        assert_eq!(
            embedder.model_name(),
            LocalBilingualEmbedder::MODEL,
            "invalid ONNX weights must fall back to the hash embedder"
        );
    }

    #[test]
    fn invalid_dim_fails_validation_and_auto_embedder_falls_back() {
        let dir = TempDir::new().unwrap();
        write_embedder_files(dir.path(), 0, sample_vocab());
        let paths = KoraPaths::from_root(dir.path());
        let config = OnnxModelConfig::detect(&paths).expect("config");
        assert!(config.validate().is_err());
        assert_eq!(
            auto_embedder(&paths).model_name(),
            LocalBilingualEmbedder::MODEL
        );
    }

    #[test]
    fn wordpiece_splits_unknown_words_and_cjk_chars() {
        let tokenizer = WordPieceTokenizer::from_vocab_lines(sample_vocab().lines()).unwrap();
        assert_eq!(tokenizer.encode("unaffable"), vec!["un", "##aff", "##able"]);
        assert_eq!(tokenizer.encode("zzz"), vec!["[UNK]"]);
        assert_eq!(tokenizer.encode("你好"), vec!["你", "好"]);
        assert_eq!(tokenizer.encode_ids("hello")[0], tokenizer.id("hello"));
    }

    #[test]
    fn finds_onnxruntime_dll_next_to_the_model() {
        let dir = TempDir::new().unwrap();
        let dll = dir.path().join("onnxruntime.dll");
        std::fs::write(&dll, b"fake-dll").unwrap();
        let env_override = std::env::var_os("ORT_DYLIB_PATH")
            .map(PathBuf::from)
            .filter(|path| path.is_file());
        if env_override.is_none() {
            assert_eq!(
                find_onnxruntime_dll(dir.path()).as_deref(),
                Some(dll.as_path())
            );
        } else {
            assert!(find_onnxruntime_dll(dir.path()).is_some());
        }
    }

    #[test]
    fn encode_with_specials_caps_at_256() {
        let tokenizer = WordPieceTokenizer::from_vocab_lines(sample_vocab().lines()).unwrap();
        let long = "hello world ".repeat(400);
        let ids = tokenizer.encode_with_specials(&long, 512);
        assert!(ids.len() <= 256, "len={}", ids.len());
        assert_eq!(ids.first().copied(), Some(i64::from(tokenizer.id("[CLS]"))));
        assert_eq!(ids.last().copied(), Some(i64::from(tokenizer.id("[SEP]"))));
    }

    #[test]
    fn tokenizer_json_vocab_object_loads() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("tokenizer.json");
        std::fs::write(
            &path,
            r#"{"model":{"vocab":{"[UNK]":0,"hello":1,"world":2}}}"#,
        )
        .unwrap();
        let tokenizer = WordPieceTokenizer::from_tokenizer_json(&path).unwrap();
        assert_eq!(tokenizer.encode("hello world"), vec!["hello", "world"]);
        assert_eq!(tokenizer.id("hello"), 1);
    }

    fn uncased_bge_vocab() -> &'static str {
        "[PAD]\n[UNK]\n[CLS]\n[SEP]\n[MASK]\nmappo\nsqlite\nuav\ncursor\nrust\nhello\nworld\nun\n##aff\n##able\n无\n人\n机\n"
    }

    #[test]
    fn uncased_wordpiece_keeps_acronyms_and_mixed_cjk_out_of_unk() {
        let tokenizer = WordPieceTokenizer::from_vocab_lines(uncased_bge_vocab().lines()).unwrap();
        assert!(
            tokenizer.is_uncased(),
            "lowercase ASCII vocab must be detected as uncased"
        );
        for term in ["MAPPO", "SQLite", "UAV", "Cursor", "Rust"] {
            let tokens = tokenizer.encode(term);
            assert!(
                !tokens.iter().any(|token| token == "[UNK]"),
                "{term} tokenized to {tokens:?}"
            );
            assert!(!tokens.is_empty(), "{term} produced no tokens");
        }
        let mixed = tokenizer.encode("MAPPO 无人机 SQLite UAV Cursor Rust");
        assert!(
            !mixed.iter().any(|token| token == "[UNK]"),
            "mixed CJK+English tokenized to {mixed:?}"
        );
        assert!(mixed.contains(&"mappo".to_string()), "{mixed:?}");
        assert!(mixed.contains(&"sqlite".to_string()), "{mixed:?}");
        assert!(mixed.contains(&"uav".to_string()), "{mixed:?}");
        assert!(mixed.contains(&"cursor".to_string()), "{mixed:?}");
        assert!(mixed.contains(&"rust".to_string()), "{mixed:?}");
        assert_eq!(
            mixed
                .iter()
                .filter(|token| *token == "无" || *token == "人" || *token == "机")
                .count(),
            3,
            "{mixed:?}"
        );
        let specials = tokenizer.encode_with_specials("MAPPO", 8);
        assert_eq!(
            specials.first().copied(),
            Some(i64::from(tokenizer.id("[CLS]")))
        );
        assert_eq!(
            specials.last().copied(),
            Some(i64::from(tokenizer.id("[SEP]")))
        );
        assert_ne!(tokenizer.id("[CLS]"), tokenizer.unk_id());
        assert_ne!(tokenizer.id("[SEP]"), tokenizer.unk_id());
        assert_ne!(tokenizer.id("[PAD]"), tokenizer.unk_id());
        assert_ne!(tokenizer.id("[MASK]"), tokenizer.unk_id());
    }

    #[test]
    fn cased_vocab_keeps_exact_case_hits() {
        let tokenizer =
            WordPieceTokenizer::from_vocab_lines(["[UNK]", "[CLS]", "[SEP]", "Hello", "World"])
                .unwrap();
        assert!(!tokenizer.is_uncased());
        assert_eq!(tokenizer.encode("Hello World"), vec!["Hello", "World"]);
    }

    #[test]
    fn lazy_auto_embedder_skips_runtime_until_embed() {
        let dir = TempDir::new().unwrap();
        write_embedder_files(dir.path(), 384, sample_vocab());
        let paths = KoraPaths::from_root(dir.path());
        let embedder = lazy_auto_embedder(&paths);
        assert_eq!(embedder.model_name(), "unit-onnx");
        assert_eq!(embedder.dim(), 384);
        assert!(
            embedder.is_neural(),
            "detected ONNX files must advertise neural before the session loads"
        );
        let vector = embedder.embed("hello");
        assert_eq!(vector.len(), LocalBilingualEmbedder::DIM);
        assert_eq!(
            embedder.model_name(),
            LocalBilingualEmbedder::MODEL,
            "invalid ONNX weights must fall back on first embed"
        );
        assert!(!embedder.is_neural());
    }
}
