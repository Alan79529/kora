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
        let vocab_path = if vocab_txt.is_file() {
            vocab_txt
        } else if tokenizer_json.is_file() {
            tokenizer_json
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
        for line in lines {
            let token = line.as_ref().trim();
            if token.is_empty() {
                continue;
            }
            let id = i32::try_from(vocab.len())
                .map_err(|_| KoraError::invalid("wordpiece vocab exceeds i32"))?;
            vocab.entry(token.to_string()).or_insert(id);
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

/// Pick a local ONNX embedder when model files exist and the `onnx` feature is on.
///
/// Default builds always return [`LocalBilingualEmbedder`] so they stay
/// zero-download. The `onnx` feature is reserved for a pure-Rust runtime
/// (`tract-onnx`); without that runtime the factory still falls back cleanly.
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
fn load_onnx_embedder(_config: OnnxModelConfig) -> Option<Box<dyn Embedder>> {
    // Feature-gated hook for a future tract-onnx session. Until a runtime is
    // wired, keep the fast hash embedder so default and `onnx` builds stay safe.
    None
}

#[cfg(not(feature = "onnx"))]
fn load_onnx_embedder(_config: OnnxModelConfig) -> Option<Box<dyn Embedder>> {
    None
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
            current.push(ch.to_ascii_lowercase());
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
    fn detects_and_validates_model_config_then_falls_back_without_onnx_runtime() {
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
        let embedder = auto_embedder(&paths);
        assert_eq!(
            embedder.model_name(),
            LocalBilingualEmbedder::MODEL,
            "missing ONNX runtime must not change the default embedder"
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
