use crate::tokenizer::is_cjk_han;

/// Offline embedding model. Implementations must return L2-normalized vectors.
pub trait Embedder: Send + Sync {
    fn model_name(&self) -> &str;
    fn dim(&self) -> usize;
    fn embed(&self, text: &str) -> Vec<f32>;

    /// Embed many texts. The default maps [`Self::embed`] one-by-one; neural
    /// backends override this with a true batched forward pass.
    fn embed_batch(&self, texts: &[&str]) -> Vec<Vec<f32>> {
        texts.iter().map(|text| self.embed(text)).collect()
    }

    /// Neural (ONNX) embedders return `true` so bulk import can defer inference.
    fn is_neural(&self) -> bool {
        false
    }
}

/// Zero-compute placeholder: stores empty pending vectors during neural bulk import.
#[derive(Debug, Clone)]
pub(crate) struct PendingEmbedder {
    pub name: String,
    pub dim: usize,
}

impl Embedder for PendingEmbedder {
    fn model_name(&self) -> &str {
        &self.name
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&self, _text: &str) -> Vec<f32> {
        Vec::new()
    }

    fn embed_batch(&self, texts: &[&str]) -> Vec<Vec<f32>> {
        texts.iter().map(|_| Vec::new()).collect()
    }

    fn is_neural(&self) -> bool {
        true
    }
}

/// Deterministic 384-d signed feature hash for mixed Chinese and English text.
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalBilingualEmbedder;

impl LocalBilingualEmbedder {
    pub const DIM: usize = 384;
    pub const MODEL: &'static str = "local-bilingual-hash-384";
}

impl Embedder for LocalBilingualEmbedder {
    fn model_name(&self) -> &str {
        Self::MODEL
    }

    fn dim(&self) -> usize {
        Self::DIM
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        let mut vector = vec![0.0f32; Self::DIM];
        accumulate_ascii(&mut vector, text);
        accumulate_cjk(&mut vector, text);
        l2_normalize(&mut vector);
        vector
    }
}

/// Cosine similarity. Returns `0` when either vector is empty, mismatched, or zero.
pub fn cosine_similarity(left: &[f32], right: &[f32]) -> f32 {
    if left.is_empty() || left.len() != right.len() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut left_norm = 0.0f32;
    let mut right_norm = 0.0f32;
    for (lhs, rhs) in left.iter().zip(right.iter()) {
        dot += lhs * rhs;
        left_norm += lhs * lhs;
        right_norm += rhs * rhs;
    }
    let denom = left_norm.sqrt() * right_norm.sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        dot / denom
    }
}

/// Little-endian `f32` bytes.
pub fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Decode little-endian `f32` bytes. A trailing partial word is ignored.
pub fn decode_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn accumulate_ascii(vector: &mut [f32], text: &str) {
    let lower = text.to_ascii_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if is_ascii_word_char(chars[index]) {
            let start = index;
            index += 1;
            while index < chars.len() && is_ascii_word_char(chars[index]) {
                index += 1;
            }
            let token: String = chars[start..index].iter().collect();
            add_ascii_token(vector, &token);
        } else {
            index += 1;
        }
    }
}

fn add_ascii_token(vector: &mut [f32], token: &str) {
    if !token.chars().any(|ch| ch.is_ascii_alphanumeric()) {
        return;
    }
    if !is_stopword(token) && token.chars().count() >= 2 {
        add_feature(vector, "w", token, 2.0);
    }
    let mut alnum = String::new();
    let mut parts = Vec::new();
    for part in token.split(['-', '_']) {
        if part.is_empty() {
            continue;
        }
        parts.push(part);
        alnum.push_str(part);
    }
    for part in &parts {
        if *part != token && !is_stopword(part) && part.chars().count() >= 2 {
            add_feature(vector, "w", part, 2.0);
        }
        if !is_stopword(part) {
            add_char_trigrams(vector, part);
        }
    }
    if (token.contains('-') || token.contains('_')) && alnum.chars().count() >= 3 {
        add_char_trigrams(vector, &alnum);
    }
}

fn add_char_trigrams(vector: &mut [f32], word: &str) {
    let chars: Vec<char> = word
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    if chars.len() < 3 {
        return;
    }
    for window in chars.windows(3) {
        let gram: String = window.iter().collect();
        add_feature(vector, "a3", &gram, 0.7);
    }
}

fn accumulate_cjk(vector: &mut [f32], text: &str) {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if is_cjk_han(chars[index]) {
            let start = index;
            index += 1;
            while index < chars.len() && is_cjk_han(chars[index]) {
                index += 1;
            }
            let run = &chars[start..index];
            for ch in run {
                add_feature(vector, "c1", &ch.to_string(), 0.8);
            }
            if run.len() >= 2 {
                for window in run.windows(2) {
                    let gram: String = window.iter().collect();
                    add_feature(vector, "c2", &gram, 2.0);
                }
            }
            if run.len() >= 3 {
                for window in run.windows(3) {
                    let gram: String = window.iter().collect();
                    add_feature(vector, "c3", &gram, 1.5);
                }
            }
        } else {
            index += 1;
        }
    }
}

fn add_feature(vector: &mut [f32], namespace: &str, feature: &str, weight: f32) {
    if vector.is_empty() || weight == 0.0 {
        return;
    }
    let mut key = String::with_capacity(namespace.len() + feature.len() + 1);
    key.push_str(namespace);
    key.push('\u{1f}');
    key.push_str(feature);
    let hash = fnv1a64(key.as_bytes());
    let index = (hash as usize) % vector.len();
    let sign = if splitmix64(hash) & 1 == 0 { 1.0 } else { -1.0 };
    vector[index] += sign * weight;
}

pub(crate) fn l2_normalize(vector: &mut [f32]) {
    let mut sum = 0.0f64;
    for value in vector.iter() {
        sum += f64::from(*value) * f64::from(*value);
    }
    let norm = sum.sqrt();
    if norm <= 1e-12 {
        return;
    }
    for value in vector.iter_mut() {
        *value = (*value as f64 / norm) as f32;
    }
}

fn fnv1a64(data: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;
    let mut hash = OFFSET;
    for byte in data {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E3779B97F4A7C15);
    let mut mixed = value;
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D049BB133111EB);
    mixed ^ (mixed >> 31)
}

fn is_ascii_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
}

fn is_stopword(word: &str) -> bool {
    matches!(
        word,
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "of"
            | "for"
            | "to"
            | "in"
            | "on"
            | "with"
            | "is"
            | "are"
            | "was"
            | "be"
            | "by"
            | "at"
            | "from"
            | "as"
            | "that"
            | "this"
            | "it"
            | "its"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_are_deterministic_unit_length() {
        let embedder = LocalBilingualEmbedder;
        let vector = embedder.embed("MAPPO 无人机轨迹");
        assert_eq!(vector.len(), 384);
        assert_eq!(embedder.model_name(), "local-bilingual-hash-384");
        let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4, "norm={norm}");
        assert!((cosine_similarity(&vector, &vector) - 1.0).abs() < 1e-4);
        assert_eq!(vector, embedder.embed("MAPPO 无人机轨迹"));
        let empty = embedder.embed("");
        assert!(empty.iter().all(|value| *value == 0.0));
        assert_eq!(cosine_similarity(&empty, &vector), 0.0);
        assert_eq!(decode_f32_le(&encode_f32_le(&vector)), vector);
    }

    #[test]
    fn morphology_and_cjk_overlap_beat_unrelated_text() {
        let embedder = LocalBilingualEmbedder;
        let offload = embedder.embed("task offload");
        let offloading = embedder.embed("offloading trajectory");
        let cooking = embedder.embed("banana bread recipe");
        let off_sim = cosine_similarity(&offload, &offloading);
        let cook_sim = cosine_similarity(&cooking, &offloading);
        assert!(
            off_sim > cook_sim + 0.05,
            "offload={off_sim} cooking={cook_sim}"
        );

        let track = embedder.embed("三维轨迹规划");
        let partial = embedder.embed("轨迹");
        let track_sim = cosine_similarity(&track, &partial);
        let track_cook = cosine_similarity(&track, &cooking);
        assert!(
            track_sim > track_cook,
            "track={track_sim} cooking={track_cook}"
        );

        let compound = embedder.embed("multi-uav control");
        let short = embedder.embed("uav");
        assert!(cosine_similarity(&compound, &short) > cosine_similarity(&compound, &cooking));
    }
}
