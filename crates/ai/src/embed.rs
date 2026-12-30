//! Local text embeddings for semantic transcript search.
//!
//! Provides a clean [`Embedder`] trait with:
//! - [`HashingEmbedder`]: zero-download, deterministic lexical + character-trigram random
//!   projection embedder (always available offline as an instant fallback and for offline tests).
//! - `LocalBertEmbedder` (feature `local`): pure-safe `candle` BERT encoder running curated
//!   permissive models such as `BAAI/bge-small-en-v1.5` (MIT, 384-d) verified via SHA-256.

use crate::error::AiError;

/// Maximum number of texts accepted in one `embed` batch (hostile-input bound).
pub const MAX_EMBED_BATCH: usize = 2_048;
/// Maximum UTF-8 bytes per input text (longer inputs are truncated cleanly on a char boundary).
pub const MAX_TEXT_BYTES: usize = 8_192;

/// A local text embedding backend producing L2-normalized dense vectors.
pub trait Embedder: Send {
    fn id(&self) -> &str;
    fn dim(&self) -> usize;
    fn embed(&mut self, texts: &[&str]) -> Result<Vec<Vec<f32>>, AiError>;
}

/// L2-normalize `v` in place.
pub fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>().sqrt();
    if norm > 1e-12 {
        for x in v.iter_mut() {
            *x = (f64::from(*x) / norm) as f32;
        }
    }
}

/// Cosine similarity between two equal-length finite vectors (`0.0` on mismatch/empty/NaN).
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
    for (&x, &y) in a.iter().zip(b.iter()) {
        if !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        let (x, y) = (f64::from(x), f64::from(y));
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = (na * nb).sqrt();
    if denom <= 1e-12 { 0.0 } else { (dot / denom).clamp(-1.0, 1.0) as f32 }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // SplitMix64 avalanche so high bit (sign) and low bits (bucket) are independent.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// Deterministic zero-download embedder combining Unicode-lowercased words, word bigrams, and
/// Unicode character trigrams via signed feature hashing into a configurable unit sphere (512-d
/// by default).
pub struct HashingEmbedder {
    dim: usize,
    id: String,
}

impl Default for HashingEmbedder {
    fn default() -> Self {
        Self::new(512)
    }
}

impl HashingEmbedder {
    pub fn new(dim: usize) -> Self {
        let dim = dim.clamp(32, 1024);
        Self { dim, id: format!("hashing-ngram-{dim}") }
    }

    fn embed_one(&self, text: &str) -> Vec<f32> {
        let mut vec = vec![0.0f32; self.dim];
        let clean = truncate_utf8(text, MAX_TEXT_BYTES);
        let words: Vec<String> = clean.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase).filter(|w| w.chars().count() >= 2).collect();
        let add_feat = |v: &mut [f32], feat: &[u8], weight: f32| {
            let h = fnv1a_hash(feat);
            let idx = (h as usize) % v.len();
            let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
            v[idx] += sign * weight;
        };
        let mut tri_buf = String::with_capacity(12);
        for w in &words {
            add_feat(&mut vec, w.as_bytes(), 2.0);
            // Unicode character 3-grams give morphological/prefix similarity ("launching" ~ "launch").
            let chars: Vec<char> = w.chars().collect();
            if chars.len() >= 3 {
                for tri in chars.windows(3) {
                    tri_buf.clear();
                    for &c in tri {
                        tri_buf.push(c);
                    }
                    add_feat(&mut vec, tri_buf.as_bytes(), 0.7);
                }
            }
        }
        for pair in words.windows(2) {
            let bigram = format!("{}_{}", pair[0], pair[1]);
            add_feat(&mut vec, bigram.as_bytes(), 1.2);
        }
        l2_normalize(&mut vec);
        vec
    }
}

impl Embedder for HashingEmbedder {
    fn id(&self) -> &str {
        &self.id
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&mut self, texts: &[&str]) -> Result<Vec<Vec<f32>>, AiError> {
        if texts.len() > MAX_EMBED_BATCH {
            return Err(AiError::Inference(format!("embed batch exceeds limit of {MAX_EMBED_BATCH}")));
        }
        Ok(texts.iter().map(|t| self.embed_one(t)).collect())
    }
}

/// Pure-safe `candle` BERT sentence embedder (e.g. `BAAI/bge-small-en-v1.5`, MIT).
#[cfg(all(not(target_arch = "wasm32"), feature = "local"))]
pub struct LocalBertEmbedder {
    model: candle_transformers::models::bert::BertModel,
    tokenizer: tokenizers::Tokenizer,
    device: candle_core::Device,
    id: &'static str,
    dim: usize,
}

#[cfg(all(not(target_arch = "wasm32"), feature = "local"))]
impl LocalBertEmbedder {
    /// Load a SHA-256-verified embedding model directory containing `config.json`,
    /// `tokenizer.json`, and `model.safetensors`.
    pub fn load(entry: &'static crate::registry::EmbeddingModelEntry, dir: &std::path::Path) -> Result<Self, AiError> {
        use candle_core::DType;
        use candle_nn::VarBuilder;
        use candle_transformers::models::bert::{BertModel, Config};
        use sha2::Digest;

        let verify_read = |name: &str, expected_sha: &str, expected_size: u64| -> Result<Vec<u8>, AiError> {
            let path = dir.join(name);
            let bytes = std::fs::read(&path).map_err(AiError::Io)?;
            if bytes.len() as u64 != expected_size {
                return Err(AiError::Inference(format!("{name}: unexpected byte size")));
            }
            let digest = sha2::Sha256::digest(&bytes);
            let mut got = String::with_capacity(64);
            for b in digest {
                let _ = std::fmt::Write::write_fmt(&mut got, format_args!("{b:02x}"));
            }
            if !got.eq_ignore_ascii_case(expected_sha) {
                return Err(AiError::Checksum { expected: expected_sha.to_string(), got });
            }
            Ok(bytes)
        };

        let find_file =
            |name: &str| entry.files.iter().find(|f| f.name == name).ok_or_else(|| AiError::Inference(format!("registry entry missing {name}")));
        let f_cfg = find_file("config.json")?;
        let f_tok = find_file("tokenizer.json")?;
        let f_wt = find_file("model.safetensors")?;

        let cfg_bytes = verify_read(f_cfg.name, f_cfg.sha256, f_cfg.size_bytes)?;
        let tok_bytes = verify_read(f_tok.name, f_tok.sha256, f_tok.size_bytes)?;
        let wt_bytes = verify_read(f_wt.name, f_wt.sha256, f_wt.size_bytes)?;

        let cfg: Config = serde_json::from_slice(&cfg_bytes).map_err(|e| AiError::Inference(format!("bert config: {e}")))?;
        let tokenizer = tokenizers::Tokenizer::from_bytes(&tok_bytes).map_err(|e| AiError::Inference(format!("tokenizer: {e}")))?;
        let device = crate::local::select_device();
        let vb = VarBuilder::from_buffered_safetensors(wt_bytes, DType::F32, &device).map_err(|e| AiError::Inference(format!("safetensors: {e}")))?;
        let model = BertModel::load(vb, &cfg).map_err(|e| AiError::Inference(format!("bert load: {e}")))?;
        Ok(Self { model, tokenizer, device, id: entry.id, dim: entry.dim })
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "local"))]
impl Embedder for LocalBertEmbedder {
    fn id(&self) -> &str {
        self.id
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&mut self, texts: &[&str]) -> Result<Vec<Vec<f32>>, AiError> {
        use candle_core::{IndexOp, Tensor};
        if texts.len() > MAX_EMBED_BATCH {
            return Err(AiError::Inference(format!("embed batch exceeds limit of {MAX_EMBED_BATCH}")));
        }
        let mut out = Vec::with_capacity(texts.len());
        for &raw in texts {
            let clean = truncate_utf8(raw, MAX_TEXT_BYTES);
            let enc = self.tokenizer.encode(clean, true).map_err(|e| AiError::Inference(format!("encode: {e}")))?;
            let ids: Vec<u32> = enc.get_ids().iter().copied().take(512).collect();
            if ids.is_empty() {
                out.push(vec![0.0; self.dim]);
                continue;
            }
            let seq_len = ids.len();
            let input_ids =
                Tensor::new(ids.as_slice(), &self.device).and_then(|t| t.reshape((1, seq_len))).map_err(|e| AiError::Inference(e.to_string()))?;
            let token_types = input_ids.zeros_like().map_err(|e| AiError::Inference(e.to_string()))?;
            let hidden = self.model.forward(&input_ids, &token_types, None).map_err(|e| AiError::Inference(e.to_string()))?;
            // CLS pooling (standard for BGE / Arctic Embed) + L2 normalization.
            let mut v = hidden.i((0, 0)).and_then(|t| t.to_vec1::<f32>()).map_err(|e| AiError::Inference(e.to_string()))?;
            l2_normalize(&mut v);
            out.push(v);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashing_embedder_ranks_related_text_higher_than_unrelated() {
        let mut emb = HashingEmbedder::default();
        let vecs = emb
            .embed(&[
                "product launch roadmap and pricing announcement",
                "launching our new product with pricing details",
                "sourdough bread recipe with flour and yeast",
            ])
            .unwrap();
        let sim_related = cosine_similarity(&vecs[0], &vecs[1]);
        let sim_unrelated = cosine_similarity(&vecs[0], &vecs[2]);
        assert!(sim_related > 0.20 && sim_related > sim_unrelated + 0.10, "related={sim_related} unrelated={sim_unrelated}");
    }

    #[test]
    fn hashing_embedder_distinguishes_dimensions_and_handles_unicode() {
        let d512 = HashingEmbedder::default();
        let d256 = HashingEmbedder::new(256);
        assert_eq!(d512.id(), "hashing-ngram-512");
        assert_eq!(d256.id(), "hashing-ngram-256");
        assert_ne!(d512.id(), d256.id());

        let mut emb = HashingEmbedder::default();
        let vecs = emb.embed(&["Café Résumé Über", "café résumés über", "quantum physics"]).unwrap();
        let sim_unicode = cosine_similarity(&vecs[0], &vecs[1]);
        let sim_unrelated = cosine_similarity(&vecs[0], &vecs[2]);
        assert!(sim_unicode > sim_unrelated + 0.30, "unicode={sim_unicode} unrelated={sim_unrelated}");
    }

    #[test]
    fn hostile_batch_and_nan_vectors_stay_safe() {
        assert_eq!(cosine_similarity(&[f32::NAN, 1.0], &[1.0, 0.0]), 0.0);
        let mut emb = HashingEmbedder::default();
        let huge = vec!["a"; MAX_EMBED_BATCH + 1];
        assert!(emb.embed(&huge).is_err());
    }
}
