//! Neural local speaker diarization using SpeechBrain ECAPA-TDNN (`ecapa-tdnn-voxceleb`,
//! Apache-2.0) on pure-safe `candle`, producing 192-dimensional L2-normalized speaker embeddings
//! clustered with UPGMA cosine-distance clustering.
//!
//! When the optional `ecapa-tdnn-voxceleb` model is not installed, callers fall back cleanly to
//! the classical MFCC diarizer in [`super::diarize`].

use crate::transcribe::SpeechError;
use crate::transcribe::diarize;
#[cfg(feature = "candle")]
use crate::transcribe::diarize::{Labelling, Params};
#[cfg(feature = "candle")]
use crate::transcribe::{ProgressFn, SAMPLE_RATE, Speaker, TICKS_PER_SAMPLE, Transcript};

/// Embedding dimensionality produced by `ecapa-tdnn-voxceleb`.
pub const EMBEDDING_DIM: usize = 192;

/// Default cosine-distance merge threshold for UPGMA clustering over L2-normalized speaker
/// embeddings (`distance = 1.0 - cosine_similarity`; `0.32` corresponds to `cos >= 0.68`).
pub const DEFAULT_COSINE_DISTANCE_THRESHOLD: f32 = 0.32;

/// Cosine similarity in `-1.0..=1.0` between two equal-length finite vectors (0.0 on empty,
/// zero-norm, mismatched-length, or non-finite input).
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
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

/// Cosine distance `1.0 - cosine_similarity` in `0.0..=2.0`.
pub fn cosine_distance(a: &[f32], b: &[f32]) -> f32 {
    (1.0 - cosine_similarity(a, b)).clamp(0.0, 2.0)
}

/// L2-normalize `v` in place (returns `false` if zero-norm or non-finite).
pub fn l2_normalize(v: &mut [f32]) -> bool {
    let mut sq = 0.0f64;
    for &x in v.iter() {
        if !x.is_finite() {
            return false;
        }
        sq += f64::from(x) * f64::from(x);
    }
    let norm = sq.sqrt();
    if norm <= 1e-12 {
        return false;
    }
    for x in v.iter_mut() {
        *x = (f64::from(*x) / norm) as f32;
    }
    true
}

/// Weighted L2-normalized centroid of `members`' embeddings.
pub fn centroid(embeddings: &[Vec<f32>], members: &[usize], weights: &[f32]) -> Option<Vec<f32>> {
    let dim = members.iter().filter_map(|&i| embeddings.get(i)).find(|v| !v.is_empty())?.len();
    let mut acc = vec![0.0f64; dim];
    let mut any = false;
    for &i in members {
        let Some(v) = embeddings.get(i).filter(|v| v.len() == dim) else { continue };
        let w = f64::from(weights.get(i).copied().unwrap_or(1.0).max(0.01));
        if v.iter().all(|x| x.is_finite()) {
            for (d, &x) in acc.iter_mut().zip(v.iter()) {
                *d += f64::from(x) * w;
            }
            any = true;
        }
    }
    if !any {
        return None;
    }
    let mut out: Vec<f32> = acc.into_iter().map(|x| x as f32).collect();
    l2_normalize(&mut out).then_some(out)
}

/// Cluster chunk `embeddings` with UPGMA cosine-distance clustering, returning
/// `(per_chunk_speaker_index, speaker_centroids)` ordered by first appearance.
pub fn cluster_embeddings(
    embeddings: &[Vec<f32>],
    weights: &[f32],
    max_speakers: usize,
    distance_threshold: f32,
    progress: &mut dyn FnMut() -> bool,
) -> Result<(Vec<usize>, Vec<Vec<f32>>), SpeechError> {
    let n = embeddings.len();
    if n == 0 {
        return Ok((Vec::new(), Vec::new()));
    }
    if n == 1 {
        let c = centroid(embeddings, &[0], weights).unwrap_or_default();
        return Ok((vec![0], vec![c]));
    }
    // Bound quadratic distance matrix using golden-ratio stratified sampling (same non-periodic
    // strategy as classical `diarize::sample_chunks`) so alternating voices are never aliased out.
    let positive_weights: Vec<f32> = (0..n).map(|i| weights.get(i).copied().unwrap_or(1.0).max(0.01)).collect();
    let sample = diarize::sample_chunks(n, &positive_weights);
    let m = sample.len();
    let mut dist = vec![0.0f32; m * m];
    for i in 0..m {
        for j in i + 1..m {
            let d = cosine_distance(&embeddings[sample[i]], &embeddings[sample[j]]);
            dist[i * m + j] = d;
            dist[j * m + i] = d;
        }
    }
    let clusters = diarize::cluster_upgma(&mut dist, m, distance_threshold, max_speakers.max(1), progress).map_err(|_| SpeechError::Cancelled)?;

    let mut label = vec![usize::MAX; n];
    for (ci, c) in clusters.iter().enumerate() {
        for &s in c {
            if let Some(slot) = sample.get(s).and_then(|&idx| label.get_mut(idx)) {
                *slot = ci;
            }
        }
    }
    // Assign any unsampled chunks to the closest cluster centroid.
    let raw_centroids: Vec<Vec<f32>> = clusters
        .iter()
        .map(|c| {
            let idxs: Vec<usize> = c.iter().filter_map(|&s| sample.get(s).copied()).collect();
            centroid(embeddings, &idxs, weights).unwrap_or_default()
        })
        .collect();
    for (i, slot) in label.iter_mut().enumerate() {
        if *slot == usize::MAX {
            *slot = raw_centroids
                .iter()
                .enumerate()
                .map(|(ci, c)| (cosine_distance(&embeddings[i], c), ci))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map_or(0, |(_, ci)| ci);
        }
    }

    // Order speakers by first appearance and compute final speaker centroids.
    let mut order: Vec<usize> = Vec::new();
    for &l in &label {
        if !order.contains(&l) {
            order.push(l);
        }
    }
    let mut remapped = vec![0usize; n];
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); order.len()];
    for (i, &l) in label.iter().enumerate() {
        let sp = order.iter().position(|&o| o == l).unwrap_or(0);
        remapped[i] = sp;
        members[sp].push(i);
    }
    let centroids: Vec<Vec<f32>> = members.iter().map(|m| centroid(embeddings, m, weights).unwrap_or_default()).collect();
    Ok((remapped, centroids))
}

#[cfg(feature = "candle")]
mod ecapa_net {
    use candle_core::{DType, Device, Module, Tensor};
    use candle_nn::{Conv1d, Conv1dConfig, VarBuilder};

    use crate::transcribe::SpeechError;

    fn err(e: candle_core::Error) -> SpeechError {
        SpeechError::Model(format!("ecapa-tdnn: {e}"))
    }

    struct BatchNorm1d {
        scale: Tensor,
        shift: Tensor,
    }

    impl BatchNorm1d {
        fn load(dim: usize, vb: VarBuilder<'_>) -> Result<Self, SpeechError> {
            let weight = vb.get(dim, "weight").map_err(err)?;
            let bias = vb.get(dim, "bias").map_err(err)?;
            let mean = vb.get(dim, "running_mean").map_err(err)?;
            let var = vb.get(dim, "running_var").map_err(err)?;
            let inv_std = (var + 1e-5f64).map_err(err)?.sqrt().map_err(err)?.recip().map_err(err)?;
            let scale = weight.mul(&inv_std).map_err(err)?.reshape((1, dim, 1)).map_err(err)?;
            let shift = (bias - mean.mul(&weight).map_err(err)?.mul(&inv_std).map_err(err)?).map_err(err)?.reshape((1, dim, 1)).map_err(err)?;
            Ok(Self { scale, shift })
        }

        fn forward(&self, x: &Tensor) -> Result<Tensor, SpeechError> {
            x.broadcast_mul(&self.scale).map_err(err)?.broadcast_add(&self.shift).map_err(err)
        }
    }

    struct TdnnBlock {
        conv: Conv1d,
        norm: BatchNorm1d,
    }

    impl TdnnBlock {
        fn load(in_c: usize, out_c: usize, k: usize, dilation: usize, vb: VarBuilder<'_>) -> Result<Self, SpeechError> {
            let pad = (k - 1) * dilation / 2;
            let cfg = Conv1dConfig { padding: pad, dilation, ..Default::default() };
            let conv = candle_nn::conv1d(in_c, out_c, k, cfg, vb.pp("conv.conv")).map_err(err)?;
            let norm = BatchNorm1d::load(out_c, vb.pp("norm.norm"))?;
            Ok(Self { conv, norm })
        }

        fn forward(&self, x: &Tensor) -> Result<Tensor, SpeechError> {
            let y = self.conv.forward(x).map_err(err)?.relu().map_err(err)?;
            self.norm.forward(&y)
        }
    }

    struct SeRes2NetBlock {
        tdnn1: TdnnBlock,
        res2net: Vec<TdnnBlock>,
        tdnn2: TdnnBlock,
        se1: Conv1d,
        se2: Conv1d,
    }

    impl SeRes2NetBlock {
        fn load(channels: usize, dilation: usize, vb: VarBuilder<'_>) -> Result<Self, SpeechError> {
            let scale = 8usize;
            let sub = channels / scale;
            let tdnn1 = TdnnBlock::load(channels, channels, 1, 1, vb.pp("tdnn1"))?;
            let mut res2net = Vec::with_capacity(scale - 1);
            for i in 0..(scale - 1) {
                res2net.push(TdnnBlock::load(sub, sub, 3, dilation, vb.pp(format!("res2net_block.blocks.{i}")))?);
            }
            let tdnn2 = TdnnBlock::load(channels, channels, 1, 1, vb.pp("tdnn2"))?;
            let se1 = candle_nn::conv1d(channels, 128, 1, Conv1dConfig::default(), vb.pp("se_block.conv1.conv")).map_err(err)?;
            let se2 = candle_nn::conv1d(128, channels, 1, Conv1dConfig::default(), vb.pp("se_block.conv2.conv")).map_err(err)?;
            Ok(Self { tdnn1, res2net, tdnn2, se1, se2 })
        }

        fn forward(&self, x: &Tensor) -> Result<Tensor, SpeechError> {
            let y = self.tdnn1.forward(x)?;
            let sub = 128usize;
            let mut parts: Vec<Tensor> = Vec::with_capacity(8);
            parts.push(y.narrow(1, 0, sub).map_err(err)?);
            let mut prev: Option<Tensor> = None;
            for (i, block) in self.res2net.iter().enumerate() {
                let xi = y.narrow(1, (i + 1) * sub, sub).map_err(err)?;
                let inp = match &prev {
                    Some(p) => xi.add(p).map_err(err)?,
                    None => xi,
                };
                let yi = block.forward(&inp)?;
                prev = Some(yi.clone());
                parts.push(yi);
            }
            let cat = Tensor::cat(&parts, 1).map_err(err)?;
            let y = self.tdnn2.forward(&cat)?;
            // Squeeze-and-Excitation: temporal average pooling -> conv1 -> ReLU -> conv2 -> Sigmoid.
            let s = y.mean_keepdim(2).map_err(err)?;
            let s = self.se1.forward(&s).map_err(err)?.relu().map_err(err)?;
            let s = candle_nn::ops::sigmoid(&self.se2.forward(&s).map_err(err)?).map_err(err)?;
            let scaled = y.broadcast_mul(&s).map_err(err)?;
            scaled.add(x).map_err(err)
        }
    }

    pub struct EcapaModel {
        block0: TdnnBlock,
        blocks: [SeRes2NetBlock; 3],
        mfa: TdnnBlock,
        asp_tdnn: TdnnBlock,
        asp_conv: Conv1d,
        asp_bn: BatchNorm1d,
        fc: Conv1d,
        device: Device,
    }

    impl EcapaModel {
        pub fn from_safetensors(weights: Vec<u8>, device: Device) -> Result<Self, SpeechError> {
            let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &device).map_err(err)?;
            let block0 = TdnnBlock::load(80, 1024, 5, 1, vb.pp("blocks.0"))?;
            let blocks = [
                SeRes2NetBlock::load(1024, 2, vb.pp("blocks.1"))?,
                SeRes2NetBlock::load(1024, 3, vb.pp("blocks.2"))?,
                SeRes2NetBlock::load(1024, 4, vb.pp("blocks.3"))?,
            ];
            let mfa = TdnnBlock::load(3072, 3072, 1, 1, vb.pp("mfa"))?;
            let asp_tdnn = TdnnBlock::load(9216, 128, 1, 1, vb.pp("asp.tdnn"))?;
            let asp_conv = candle_nn::conv1d(128, 3072, 1, Conv1dConfig::default(), vb.pp("asp.conv.conv")).map_err(err)?;
            let asp_bn = BatchNorm1d::load(6144, vb.pp("asp_bn.norm"))?;
            let fc = candle_nn::conv1d(6144, super::EMBEDDING_DIM, 1, Conv1dConfig::default(), vb.pp("fc.conv")).map_err(err)?;
            Ok(Self { block0, blocks, mfa, asp_tdnn, asp_conv, asp_bn, fc, device })
        }

        /// Forward an 80-mel log-filterbank spectrogram `[1, 80, T]` to a 192-d L2-normalized vector.
        pub fn forward_mel(&self, mel: &[f32], frames: usize) -> Result<Vec<f32>, SpeechError> {
            if frames == 0 {
                return Err(SpeechError::Model("ecapa-tdnn: empty audio chunk".into()));
            }
            let x = Tensor::from_slice(mel, (1, 80, frames), &self.device).map_err(err)?;
            // Per-utterance mean normalization (matches SpeechBrain InputNormalization).
            let mean = x.mean_keepdim(2).map_err(err)?;
            let x = x.broadcast_sub(&mean).map_err(err)?;

            let x0 = self.block0.forward(&x)?;
            let x1 = self.blocks[0].forward(&x0)?;
            let x2 = self.blocks[1].forward(&x1)?;
            let x3 = self.blocks[2].forward(&x2)?;
            let cat = Tensor::cat(&[&x1, &x2, &x3], 1).map_err(err)?;
            let mfa = self.mfa.forward(&cat)?;

            // Attentive Statistics Pooling with global context [mfa, mean, std].
            let g_mean = mfa.mean_keepdim(2).map_err(err)?;
            let diff = mfa.broadcast_sub(&g_mean).map_err(err)?;
            let g_std = (diff.sqr().map_err(err)?.mean_keepdim(2).map_err(err)? + 1e-12f64).map_err(err)?.sqrt().map_err(err)?;
            let g_mean_b = g_mean.broadcast_as(mfa.shape()).map_err(err)?;
            let g_std_b = g_std.broadcast_as(mfa.shape()).map_err(err)?;
            let asp_in = Tensor::cat(&[&mfa, &g_mean_b, &g_std_b], 1).map_err(err)?;
            let attn = self.asp_tdnn.forward(&asp_in)?.tanh().map_err(err)?;
            let attn = self.asp_conv.forward(&attn).map_err(err)?;
            let w = candle_nn::ops::softmax(&attn, 2).map_err(err)?;
            let w_mean = w.mul(&mfa).map_err(err)?.sum_keepdim(2).map_err(err)?;
            let w_diff = mfa.broadcast_sub(&w_mean).map_err(err)?;
            let w_var = w.mul(&w_diff.sqr().map_err(err)?).map_err(err)?.sum_keepdim(2).map_err(err)?;
            let w_std = (w_var.clamp(1e-12f32, f32::MAX).map_err(err)?).sqrt().map_err(err)?;
            let pooled = Tensor::cat(&[&w_mean, &w_std], 1).map_err(err)?;
            let norm = self.asp_bn.forward(&pooled)?;
            let emb = self.fc.forward(&norm).map_err(err)?.flatten_all().map_err(err)?.to_vec1::<f32>().map_err(err)?;
            let mut out = emb;
            let _ = super::l2_normalize(&mut out);
            Ok(out)
        }
    }
}

/// Pure-safe `candle` neural speaker diarizer backed by `ecapa-tdnn-voxceleb`.
#[cfg(feature = "candle")]
pub struct EcapaDiarizer {
    model: ecapa_net::EcapaModel,
}

#[cfg(feature = "candle")]
impl EcapaDiarizer {
    /// Load and SHA-256-verify `ecapa-tdnn-voxceleb` from `<models_dir>/ecapa-tdnn-voxceleb/`.
    pub fn load(models_dir: &std::path::Path, requested: crate::ComputeDevice) -> Result<Self, SpeechError> {
        let info = super::models::find_any(super::models::ECAPA_DIARIZER_ID)
            .ok_or_else(|| SpeechError::UnknownModel(super::models::ECAPA_DIARIZER_ID.into()))?;
        let dir = super::models::model_dir(models_dir, info);
        let mut assets = crate::candle_backend::verified_assets(&dir, &info.manifest())
            .map_err(|_| SpeechError::NotInstalled(super::models::ECAPA_DIARIZER_ID.into()))?;
        let weights = crate::candle_backend::asset(&mut assets, "embedding_model.safetensors").map_err(|e| SpeechError::Model(e.to_string()))?;
        let (device, _) = crate::compute::resolve_device(requested);
        let model = ecapa_net::EcapaModel::from_safetensors(weights, device)?;
        Ok(Self { model })
    }

    /// Compute a 192-d L2-normalized speaker embedding for a 16 kHz mono audio chunk using
    /// SpeechBrain's 80-mel `10 * log10` (`top_db = 80`) Fbank front end.
    pub fn embed_chunk(&self, audio: &[f32]) -> Result<Vec<f32>, SpeechError> {
        // Bound chunk duration to 20 s per forward pass to keep memory predictable.
        let max_samples = (SAMPLE_RATE as usize) * 20;
        let slice = &audio[..audio.len().min(max_samples)];
        let (frames, mel) = super::mel::fbank_db(slice, 80).map_err(SpeechError::Model)?;
        self.model.forward_mel(&mel, frames)
    }

    /// Label speakers of `t` using neural ECAPA-TDNN embeddings and persist each speaker's
    /// L2-normalized centroid on [`Speaker::embedding`] for cross-clip matching.
    pub fn diarize(&self, audio: &[f32], t: &mut Transcript, p: &Params, progress: ProgressFn) -> Result<Labelling, SpeechError> {
        if t.words.is_empty() {
            t.speakers.clear();
            return Ok(Labelling { speakers: 0, degraded: None });
        }
        let ch = diarize::chunks(t, p);
        let chunk_slice = |c: &std::ops::Range<usize>| -> &[f32] {
            let a = ((t.words[c.start].start.0.max(0) / TICKS_PER_SAMPLE) as usize).min(audio.len());
            let b = ((t.words[c.end - 1].end.0.max(0) / TICKS_PER_SAMPLE) as usize).min(audio.len()).max(a);
            &audio[a..b]
        };
        if ch.len() < 2 {
            let emb = ch.first().map(chunk_slice).filter(|s| s.len() >= 1600).and_then(|s| self.embed_chunk(s).ok());
            t.speakers = vec![Speaker { name: "Speaker 1".into(), embedding: emb }];
            for w in &mut t.words {
                w.speaker = Some(0);
            }
            return Ok(Labelling { speakers: 1, degraded: None });
        }
        let mut valid_indices: Vec<usize> = Vec::with_capacity(ch.len());
        let mut embeddings: Vec<Vec<f32>> = Vec::with_capacity(ch.len());
        let mut weights: Vec<f32> = Vec::with_capacity(ch.len());
        for (idx, c) in ch.iter().enumerate() {
            if idx % 8 == 0 && !progress(0.96, "Labelling speakers (neural)") {
                return Err(SpeechError::Cancelled);
            }
            let slice = chunk_slice(c);
            if slice.len() < 1600 {
                continue;
            }
            let emb = self.embed_chunk(slice)?;
            if emb.iter().any(|x| !x.is_finite()) || emb.iter().all(|&x| x == 0.0) {
                continue;
            }
            valid_indices.push(idx);
            embeddings.push(emb);
            weights.push(slice.len().max(1) as f32);
        }
        if valid_indices.is_empty() {
            t.speakers = vec![Speaker { name: "Speaker 1".into(), embedding: None }];
            for w in &mut t.words {
                w.speaker = Some(0);
            }
            return Ok(Labelling { speakers: 1, degraded: None });
        }
        let (valid_labels, centroids) = cluster_embeddings(&embeddings, &weights, p.max_speakers, DEFAULT_COSINE_DISTANCE_THRESHOLD, &mut || {
            progress(0.98, "Clustering speakers")
        })?;
        let labels = propagate_unlabelled_chunks(ch.len(), &valid_indices, &valid_labels);
        for (k, c) in ch.iter().enumerate() {
            let sp = labels.get(k).copied().unwrap_or(0) as u32;
            for w in &mut t.words[c.clone()] {
                w.speaker = Some(sp);
            }
        }
        t.speakers = centroids
            .into_iter()
            .enumerate()
            .map(|(i, c)| Speaker { name: format!("Speaker {}", i + 1), embedding: (!c.is_empty()).then_some(c) })
            .collect();
        Ok(Labelling { speakers: t.speakers.len(), degraded: None })
    }
}

/// Map labels computed over `valid_indices` back onto all `total_chunks`, filling chunks without
/// usable voice embeddings from their nearest labelled neighbour (preferring the preceding one).
#[cfg(feature = "candle")]
fn propagate_unlabelled_chunks(total_chunks: usize, valid_indices: &[usize], valid_labels: &[usize]) -> Vec<usize> {
    let mut assigned = vec![None; total_chunks];
    for (&chunk_idx, &label) in valid_indices.iter().zip(valid_labels.iter()) {
        if let Some(slot) = assigned.get_mut(chunk_idx) {
            *slot = Some(label);
        }
    }
    let mut last_seen: Option<usize> = None;
    for slot in &mut assigned {
        if slot.is_some() {
            last_seen = *slot;
        } else {
            *slot = last_seen;
        }
    }
    let mut next_seen: Option<usize> = None;
    for slot in assigned.iter_mut().rev() {
        if slot.is_some() {
            next_seen = *slot;
        } else {
            *slot = next_seen;
        }
    }
    assigned.into_iter().map(|v| v.unwrap_or(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_clustering_separates_two_voices_and_computes_centroids() {
        let mut a1 = vec![0.0f32; 8];
        a1[0] = 1.0;
        let mut a2 = vec![0.0f32; 8];
        a2[0] = 0.98;
        a2[1] = 0.19;
        l2_normalize(&mut a2);

        let mut b1 = vec![0.0f32; 8];
        b1[4] = 1.0;
        let mut b2 = vec![0.0f32; 8];
        b2[4] = 0.97;
        b2[5] = 0.24;
        l2_normalize(&mut b2);

        let embs = vec![a1, b1, a2, b2];
        let weights = vec![1.0; 4];
        let (labels, centroids) = cluster_embeddings(&embs, &weights, 4, DEFAULT_COSINE_DISTANCE_THRESHOLD, &mut || true).unwrap();
        assert_eq!(labels, vec![0, 1, 0, 1]);
        assert_eq!(centroids.len(), 2);
        assert!(cosine_similarity(&centroids[0], &centroids[1]) < 0.2);
    }

    #[test]
    fn hostile_nan_and_mismatched_embeddings_stay_safe() {
        assert_eq!(cosine_similarity(&[f32::NAN, 1.0], &[1.0, 0.0]), 0.0);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 0.0]), 0.0);
        assert_eq!(cosine_similarity(&[], &[]), 0.0);
        let mut bad = vec![0.0f32; 4];
        assert!(!l2_normalize(&mut bad));
    }

    #[test]
    fn alternating_512_chunks_keep_both_speakers() {
        let embs: Vec<Vec<f32>> = (0..512).map(|i| if i % 2 == 0 { vec![1.0, 0.0] } else { vec![0.0, 1.0] }).collect();
        let weights = vec![1.0; 512];
        let (labels, centroids) = cluster_embeddings(&embs, &weights, 4, DEFAULT_COSINE_DISTANCE_THRESHOLD, &mut || true).unwrap();
        assert_eq!(centroids.len(), 2, "stratified sampling must represent both alternating voices");
        assert!(labels.iter().enumerate().all(|(i, &l)| l == i % 2));
    }

    #[cfg(feature = "candle")]
    #[test]
    fn propagate_unlabelled_chunks_inherits_from_neighbours() {
        assert_eq!(propagate_unlabelled_chunks(5, &[1, 3], &[0, 1]), vec![0, 0, 0, 1, 1]);
        assert_eq!(propagate_unlabelled_chunks(3, &[], &[]), vec![0, 0, 0]);
    }

    #[cfg(feature = "candle")]
    #[test]
    fn missing_ecapa_model_reports_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(EcapaDiarizer::load(dir.path(), crate::ComputeDevice::Cpu), Err(SpeechError::NotInstalled(_))));
    }
}
