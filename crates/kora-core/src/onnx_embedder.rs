//! Optional offline ONNX embedder auto-detect, plus a pure-Rust WordPiece tokenizer.
//!
//! Default builds never download models or native runtimes. When
//! `$KORA_HOME/models/embedder/model.onnx` and a vocab are absent, or the
//! `onnx` Cargo feature is off, [`auto_embedder`] returns [`LocalBilingualEmbedder`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};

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
        let tokenizer = WordPieceTokenizer::load(&self.vocab_path)?;
        if tokenizer.is_empty() {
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
        Ok(Self {
            vocab,
            unk_token: "[UNK]".to_string(),
            max_input_chars: 200,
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

    /// WordPiece tokens for `text` (no special `[CLS]` / `[SEP]` wrappers).
    #[must_use]
    pub fn encode(&self, text: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        for piece in basic_tokens(text) {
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
                if self.vocab.contains_key(&substr) {
                    cur = Some(substr);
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

/// Pure-Rust tract-onnx BERT / BGE embedder. Requires the `onnx` Cargo feature.
#[cfg(feature = "onnx")]
pub struct OnnxEmbedder {
    name: String,
    dim: usize,
    max_seq_len: usize,
    tokenizer: WordPieceTokenizer,
    sessions: std::sync::Mutex<CompiledSessions>,
}

#[cfg(feature = "onnx")]
enum CompiledSessions {
    Dynamic(Box<OnnxSession>),
    Fixed(Vec<(usize, OnnxSession)>),
}

#[cfg(feature = "onnx")]
struct OnnxSession {
    model: tract_onnx::prelude::TypedRunnableModel<tract_onnx::prelude::TypedModel>,
    n_inputs: usize,
    ids_ix: usize,
    mask_ix: usize,
    types_ix: Option<usize>,
}

#[cfg(feature = "onnx")]
impl OnnxEmbedder {
    /// Load `config.model_path` with tract-onnx and the paired WordPiece vocab.
    pub fn load(config: &OnnxModelConfig) -> crate::KoraResult<Self> {
        config.validate()?;
        let tokenizer = WordPieceTokenizer::load(&config.vocab_path)?;
        let max_seq_len = config.max_seq_len.clamp(2, 256);
        let sessions = compile_onnx_sessions(&config.model_path, max_seq_len)?;
        Ok(Self {
            name: config.model_name.clone(),
            dim: config.dim,
            max_seq_len,
            tokenizer,
            sessions: std::sync::Mutex::new(sessions),
        })
    }

    fn embed_neural(&self, text: &str) -> crate::KoraResult<Vec<f32>> {
        let mut ids = self.tokenizer.encode_with_specials(text, self.max_seq_len);
        if ids.is_empty() {
            ids = self.tokenizer.encode_with_specials("", self.max_seq_len);
        }
        let real_len = ids.len();
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &mut *sessions {
            CompiledSessions::Dynamic(session) => {
                let mask = vec![1i64; real_len];
                let types = vec![0i64; real_len];
                run_onnx_session(session, &ids, &mask, &types, real_len, self.dim)
            }
            CompiledSessions::Fixed(buckets) => {
                let idx = buckets
                    .iter()
                    .position(|(len, _)| *len >= real_len)
                    .unwrap_or_else(|| buckets.len().saturating_sub(1));
                let (pad, session) = buckets.get_mut(idx).ok_or_else(|| {
                    crate::KoraError::invalid("onnx embedder has no compiled sequence buckets")
                })?;
                let pad = *pad;
                let mut padded_ids = vec![0i64; pad];
                let mut padded_mask = vec![0i64; pad];
                let n = real_len.min(pad);
                padded_ids[..n].copy_from_slice(&ids[..n]);
                padded_mask[..n].fill(1);
                let types = vec![0i64; pad];
                run_onnx_session(session, &padded_ids, &padded_mask, &types, pad, self.dim)
            }
        }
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
        match self.embed_neural(text) {
            Ok(vector) => vector,
            Err(err) => {
                eprintln!("kora-core: onnx embedder inference failed: {err}");
                vec![0.0; self.dim]
            }
        }
    }
}

#[cfg(feature = "onnx")]
fn compile_onnx_sessions(
    model_path: &Path,
    max_seq_len: usize,
) -> crate::KoraResult<CompiledSessions> {
    match try_compile_session(model_path, None, true) {
        Ok(session) => {
            eprintln!("kora-core: onnx into_optimized() succeeded (dynamic S)");
            return Ok(CompiledSessions::Dynamic(Box::new(session)));
        }
        Err(err) => {
            eprintln!(
                "kora-core: onnx dynamic into_optimized() failed ({err}); trying optimized fixed buckets"
            );
        }
    }

    let buckets = embedding_sequence_buckets(max_seq_len);
    let mut compiled = Vec::new();
    let mut errors = Vec::new();
    for bucket in &buckets {
        match try_compile_session(model_path, Some(*bucket), true) {
            Ok(session) => compiled.push((*bucket, session)),
            Err(err) => errors.push(format!("optimized[{bucket}]: {err}")),
        }
    }
    if !compiled.is_empty() {
        let lens: Vec<usize> = compiled.iter().map(|(len, _)| *len).collect();
        eprintln!("kora-core: onnx into_optimized() succeeded (fixed buckets {lens:?})");
        return Ok(CompiledSessions::Fixed(compiled));
    }

    eprintln!(
        "kora-core: onnx into_optimized() failed for dynamic S and buckets {buckets:?}; falling back to unoptimized into_typed()"
    );

    match try_compile_session(model_path, None, false) {
        Ok(session) => {
            eprintln!("kora-core: onnx into_typed() fallback succeeded (dynamic S)");
            return Ok(CompiledSessions::Dynamic(Box::new(session)));
        }
        Err(err) => errors.push(format!("typed-dynamic: {err}")),
    }
    let mut typed_buckets = Vec::new();
    for bucket in &buckets {
        match try_compile_session(model_path, Some(*bucket), false) {
            Ok(session) => typed_buckets.push((*bucket, session)),
            Err(err) => errors.push(format!("typed[{bucket}]: {err}")),
        }
    }
    if !typed_buckets.is_empty() {
        let lens: Vec<usize> = typed_buckets.iter().map(|(len, _)| *len).collect();
        eprintln!("kora-core: onnx into_typed() fallback succeeded (fixed buckets {lens:?})");
        return Ok(CompiledSessions::Fixed(typed_buckets));
    }

    Err(crate::KoraError::invalid(format!(
        "failed to compile onnx embedder: {}",
        errors.join(" | ")
    )))
}

#[cfg(feature = "onnx")]
fn try_compile_session(
    model_path: &Path,
    padded_len: Option<usize>,
    optimize: bool,
) -> crate::KoraResult<OnnxSession> {
    use tract_onnx::prelude::*;

    let mut framework = tract_onnx::onnx();
    framework.use_output_shapes = false;
    framework.ignore_output_types = true;
    let mut model = framework
        .model_for_path(model_path)
        .map_err(|err| crate::KoraError::invalid(format!("onnx model_for_path: {err}")))?;
    let slots = inspect_input_slots(&model)?;
    let n_inputs = model
        .input_outlets()
        .map_err(|err| crate::KoraError::invalid(format!("onnx inputs: {err}")))?
        .len();
    if let Some(seq) = padded_len {
        for index in 0..n_inputs {
            model = model
                .with_input_fact(
                    index,
                    InferenceFact::dt_shape(i64::datum_type(), tvec![1, seq]),
                )
                .map_err(|err| {
                    crate::KoraError::invalid(format!("onnx input fact {index}: {err}"))
                })?;
        }
    } else {
        let symbol = model.sym("S");
        for index in 0..n_inputs {
            model = model
                .with_input_fact(
                    index,
                    InferenceFact::dt_shape(i64::datum_type(), tvec![1.to_dim(), symbol.to_dim()]),
                )
                .map_err(|err| {
                    crate::KoraError::invalid(format!("onnx symbolic input fact {index}: {err}"))
                })?;
        }
    }
    let typed = if optimize {
        model
            .into_optimized()
            .map_err(|err| crate::KoraError::invalid(format!("onnx into_optimized: {err}")))?
    } else {
        model
            .into_typed()
            .map_err(|err| crate::KoraError::invalid(format!("onnx into_typed: {err}")))?
    };
    let runnable = typed
        .into_runnable()
        .map_err(|err| crate::KoraError::invalid(format!("onnx into_runnable: {err}")))?;
    Ok(OnnxSession {
        model: runnable,
        n_inputs,
        ids_ix: slots.ids_ix,
        mask_ix: slots.mask_ix,
        types_ix: slots.types_ix,
    })
}

#[cfg(feature = "onnx")]
fn run_onnx_session(
    session: &OnnxSession,
    ids: &[i64],
    mask: &[i64],
    types: &[i64],
    seq_len: usize,
    dim: usize,
) -> crate::KoraResult<Vec<f32>> {
    let inputs = pack_session_inputs(session, ids, mask, types, seq_len)?;
    let outputs = session
        .model
        .run(inputs)
        .map_err(|err| crate::KoraError::invalid(format!("onnx inference: {err}")))?;
    let Some(first) = outputs.into_iter().next() else {
        return Err(crate::KoraError::invalid("onnx model produced no outputs"));
    };
    let mut vector = pool_cls_vector(&first, dim)?;
    if vector.len() != dim {
        return Err(crate::KoraError::invalid(format!(
            "onnx output dim {} != {dim}",
            vector.len()
        )));
    }
    crate::embedder::l2_normalize(&mut vector);
    Ok(vector)
}

#[cfg(feature = "onnx")]
struct InputSlots {
    ids_ix: usize,
    mask_ix: usize,
    types_ix: Option<usize>,
}

#[cfg(feature = "onnx")]
fn inspect_input_slots(
    model: &tract_onnx::prelude::InferenceModel,
) -> crate::KoraResult<InputSlots> {
    let outlets = model
        .input_outlets()
        .map_err(|err| crate::KoraError::invalid(format!("onnx input_outlets: {err}")))?;
    let names: Vec<String> = outlets
        .iter()
        .map(|outlet| model.node(outlet.node).name.to_ascii_lowercase())
        .collect();
    let find = |needle: &str| names.iter().position(|name| name.contains(needle));
    let ids_ix = find("input_ids").or_else(|| find("input.1")).unwrap_or(0);
    let mask_ix = find("attention_mask")
        .or_else(|| find("input.2"))
        .unwrap_or(if names.len() > 1 { 1 } else { 0 });
    let types_ix = find("token_type").or_else(|| {
        if names.len() >= 3 {
            Some(names.len() - 1)
        } else {
            None
        }
    });
    if names.len() >= 3 && types_ix == Some(ids_ix) {
        return Ok(InputSlots {
            ids_ix: 0,
            mask_ix: 1.min(names.len().saturating_sub(1)),
            types_ix: Some(2.min(names.len().saturating_sub(1))),
        });
    }
    Ok(InputSlots {
        ids_ix,
        mask_ix,
        types_ix,
    })
}

#[cfg(feature = "onnx")]
fn pack_session_inputs(
    session: &OnnxSession,
    ids: &[i64],
    mask: &[i64],
    types: &[i64],
    seq_len: usize,
) -> crate::KoraResult<tract_onnx::prelude::TVec<tract_onnx::prelude::TValue>> {
    use tract_onnx::prelude::*;

    let id_tensor = i64_row_tensor(ids, seq_len)?;
    let mask_tensor = i64_row_tensor(mask, seq_len)?;
    let type_tensor = i64_row_tensor(types, seq_len)?;
    let mut slots: Vec<Option<TValue>> = (0..session.n_inputs).map(|_| None).collect();
    if session.ids_ix >= session.n_inputs
        || session.mask_ix >= session.n_inputs
        || session.types_ix.is_some_and(|ix| ix >= session.n_inputs)
    {
        return Err(crate::KoraError::invalid("onnx input index out of range"));
    }
    slots[session.ids_ix] = Some(id_tensor.into_tvalue());
    slots[session.mask_ix] = Some(mask_tensor.into_tvalue());
    if let Some(ix) = session.types_ix {
        slots[ix] = Some(type_tensor.into_tvalue());
    }
    let packed: TVec<TValue> = slots.into_iter().flatten().collect();
    if packed.len() != session.n_inputs {
        return Err(crate::KoraError::invalid(format!(
            "onnx expected {} inputs, packed {}",
            session.n_inputs,
            packed.len()
        )));
    }
    Ok(packed)
}

#[cfg(feature = "onnx")]
fn i64_row_tensor(
    values: &[i64],
    seq_len: usize,
) -> crate::KoraResult<tract_onnx::prelude::Tensor> {
    use tract_onnx::prelude::*;

    if values.len() != seq_len {
        return Err(crate::KoraError::invalid("onnx tensor length mismatch"));
    }
    Tensor::from_shape(&[1, seq_len], values)
        .map_err(|err| crate::KoraError::invalid(format!("onnx tensor: {err}")))
}

#[cfg(feature = "onnx")]
fn pool_cls_vector(
    output: &tract_onnx::prelude::TValue,
    dim: usize,
) -> crate::KoraResult<Vec<f32>> {
    let view = output
        .to_array_view::<f32>()
        .map_err(|err| crate::KoraError::invalid(format!("onnx output view: {err}")))?;
    let shape = view.shape();
    let vector = match *shape {
        [1, 1, hidden] | [1, hidden] => view.iter().copied().take(hidden).collect(),
        [1, _seq, hidden] => (0..hidden).map(|index| view[[0, 0, index]]).collect(),
        [_seq, hidden] => (0..hidden).map(|index| view[[0, index]]).collect(),
        [hidden] => view.iter().copied().take(hidden).collect(),
        _ if shape.last() == Some(&dim) && shape.len() == 3 => {
            (0..dim).map(|index| view[[0, 0, index]]).collect()
        }
        _ => {
            return Err(crate::KoraError::invalid(format!(
                "unexpected onnx output shape {shape:?}"
            )));
        }
    };
    Ok(vector)
}

/// Sequence-length buckets for optimized fixed ONNX sessions.
///
/// Kora chunks are ~100–200 WordPiece tokens, so attention is capped at 256.
fn embedding_sequence_buckets(max_seq_len: usize) -> Vec<usize> {
    let cap = max_seq_len.clamp(2, 256);
    let mut buckets: Vec<usize> = [64usize, 128, 256]
        .into_iter()
        .filter(|&bucket| bucket < cap)
        .collect();
    buckets.push(cap);
    buckets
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

fn basic_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            flush_basic(&mut current, &mut tokens);
        } else if is_cjk_han(ch) || is_wordpiece_punct(ch) {
            flush_basic(&mut current, &mut tokens);
            tokens.push(ch.to_string());
        } else {
            current.push(ch);
        }
    }
    flush_basic(&mut current, &mut tokens);
    tokens
}

fn flush_basic(current: &mut String, tokens: &mut Vec<String>) {
    if !current.is_empty() {
        tokens.push(std::mem::take(current));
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
    fn sequence_buckets_prefer_short_attention_windows() {
        assert_eq!(embedding_sequence_buckets(512), vec![64, 128, 256]);
        assert_eq!(embedding_sequence_buckets(256), vec![64, 128, 256]);
        assert_eq!(embedding_sequence_buckets(128), vec![64, 128]);
        assert_eq!(embedding_sequence_buckets(64), vec![64]);
        assert_eq!(embedding_sequence_buckets(200), vec![64, 128, 200]);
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
}
