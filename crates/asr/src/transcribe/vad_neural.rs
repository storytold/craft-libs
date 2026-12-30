//! Neural voice activity detection (Silero VAD v5 on `candle`) and speech-region segmentation.
//!
//! Running VAD ahead of Whisper avoids encoding long stretches of silence or background music
//! (eliminating hallucinations and speeding up long clips) and produces clean pause boundaries.
//! When the optional `silero-vad-v5` model is not installed, callers fall back seamlessly to
//! classical energy/pitch tightening in [`super::vad`].

#[cfg(feature = "candle")]
use crate::transcribe::SpeechError;
use crate::transcribe::{SAMPLE_RATE, TICKS_PER_SAMPLE, Word};
use craft_time::Tick;

/// Audio samples per Silero VAD v5 analysis chunk at 16 kHz (32 ms).
pub const CHUNK_SAMPLES: usize = 512;
/// Left-context samples prepended to every 512-sample chunk by Silero VAD v5.
#[cfg(feature = "candle")]
const CONTEXT_SAMPLES: usize = 64;

/// A contiguous speech region in 16 kHz sample indices `[start, end)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechSegment {
    pub start: usize,
    pub end: usize,
}

impl SpeechSegment {
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }
}

/// Hysteresis segmentation parameters over per-chunk speech probabilities.
#[derive(Clone, Debug, PartialEq)]
pub struct VadParams {
    /// Probability above which speech starts.
    pub speech_threshold: f32,
    /// Probability below which speech ends (hysteresis prevents chatter).
    pub silence_threshold: f32,
    /// Minimum speech segment duration in milliseconds.
    pub min_speech_ms: u32,
    /// Minimum silence duration required to split two speech segments (milliseconds).
    pub min_silence_ms: u32,
    /// Margin padded onto both sides of each speech segment (milliseconds).
    pub speech_pad_ms: u32,
    /// Maximum segment length in milliseconds (kept under Whisper's 30 s window).
    pub max_segment_ms: u32,
}

impl Default for VadParams {
    fn default() -> Self {
        Self { speech_threshold: 0.50, silence_threshold: 0.35, min_speech_ms: 250, min_silence_ms: 300, speech_pad_ms: 80, max_segment_ms: 29_000 }
    }
}

/// Convert per-chunk speech probabilities (`0.0..=1.0`, `chunk_samples` apart) into clean,
/// non-overlapping [`SpeechSegment`]s bounded to `total_samples` and `params.max_segment_ms`.
pub fn collect_speech_segments(probs: &[f32], total_samples: usize, chunk_samples: usize, params: &VadParams) -> Vec<SpeechSegment> {
    if probs.is_empty() || total_samples == 0 || chunk_samples == 0 {
        return Vec::new();
    }
    let ms_to_samples = |ms: u32| -> usize { (u64::from(ms) * u64::from(SAMPLE_RATE) / 1000) as usize };
    let min_speech = ms_to_samples(params.min_speech_ms);
    let min_silence = ms_to_samples(params.min_silence_ms);
    let pad = ms_to_samples(params.speech_pad_ms);
    let max_seg = ms_to_samples(params.max_segment_ms).max(chunk_samples);

    let mut raw: Vec<SpeechSegment> = Vec::new();
    let mut triggered = false;
    let mut speech_start = 0usize;
    let mut silence_start: Option<usize> = None;

    for (i, &p) in probs.iter().enumerate() {
        let p = if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 };
        let sample = i.saturating_mul(chunk_samples).min(total_samples);
        if p >= params.speech_threshold {
            silence_start = None;
            if !triggered {
                triggered = true;
                speech_start = sample;
            }
        } else if triggered && p < params.silence_threshold {
            let sil_start = *silence_start.get_or_insert(sample);
            if sample.saturating_sub(sil_start) >= min_silence {
                if sil_start.saturating_sub(speech_start) >= min_speech {
                    raw.push(SpeechSegment { start: speech_start, end: sil_start });
                }
                triggered = false;
                silence_start = None;
            }
        }
    }
    if triggered {
        let end = silence_start.unwrap_or(total_samples).min(total_samples);
        if end.saturating_sub(speech_start) >= min_speech {
            raw.push(SpeechSegment { start: speech_start, end });
        }
    }

    // Pad segments and merge overlaps.
    let mut merged: Vec<SpeechSegment> = Vec::new();
    for seg in raw {
        let s = seg.start.saturating_sub(pad);
        let e = seg.end.saturating_add(pad).min(total_samples);
        if let Some(last) = merged.last_mut()
            && s <= last.end
        {
            last.end = last.end.max(e);
        } else if e > s {
            merged.push(SpeechSegment { start: s, end: e });
        }
    }

    // Split any segment longer than `max_seg` at the lowest-probability valley in its tail half.
    let mut out: Vec<SpeechSegment> = Vec::new();
    for seg in merged {
        let mut cur = seg.start;
        while seg.end.saturating_sub(cur) > max_seg {
            let target_end = cur.saturating_add(max_seg).min(seg.end);
            let search_lo = cur.saturating_add(max_seg / 2) / chunk_samples;
            let search_hi = (target_end / chunk_samples).min(probs.len());
            let split_chunk = (search_lo..search_hi)
                .min_by(|&a, &b| probs.get(a).copied().unwrap_or(1.0).total_cmp(&probs.get(b).copied().unwrap_or(1.0)))
                .unwrap_or(search_hi.saturating_sub(1));
            let split_at = split_chunk.saturating_mul(chunk_samples).clamp(cur.saturating_add(chunk_samples), target_end);
            out.push(SpeechSegment { start: cur, end: split_at });
            cur = split_at;
        }
        if seg.end > cur {
            out.push(SpeechSegment { start: cur, end: seg.end });
        }
    }
    out
}

/// Tighten word boundaries against per-chunk neural speech probabilities: trims leading/trailing
/// chunks whose speech probability is below `silence_threshold`, keeping at least 60 ms per word.
pub fn tighten_words_with_probs(probs: &[f32], chunk_samples: usize, silence_threshold: f32, words: &mut [Word]) {
    if probs.is_empty() || chunk_samples == 0 {
        return;
    }
    let chunk_ticks = TICKS_PER_SAMPLE.saturating_mul(chunk_samples as i64);
    let min_word_ticks = TICKS_PER_SAMPLE.saturating_mul((SAMPLE_RATE as i64 * 60) / 1000);
    for w in words {
        if w.end.0.saturating_sub(w.start.0) <= min_word_ticks {
            continue;
        }
        let a = (w.start.0.max(0) / chunk_ticks) as usize;
        let b = ((w.end.0.max(0).saturating_add(chunk_ticks - 1)) / chunk_ticks) as usize;
        let a = a.min(probs.len());
        let b = b.min(probs.len());
        if b <= a {
            continue;
        }
        let Some(rel_first) = probs[a..b].iter().position(|&p| p >= silence_threshold) else { continue };
        let Some(rel_last) = probs[a..b].iter().rposition(|&p| p >= silence_threshold) else { continue };
        let new_start = Tick(((a + rel_first) as i64).saturating_mul(chunk_ticks)).max(w.start);
        let new_end = Tick(((a + rel_last + 1) as i64).saturating_mul(chunk_ticks)).min(w.end);
        if new_end.0.saturating_sub(new_start.0) >= min_word_ticks {
            w.start = new_start;
            w.end = new_end;
        }
    }
}

/// Pure-safe `candle` implementation of Silero VAD v5 (`idle-intelligence/silero-vad-v5-safetensors`).
#[cfg(feature = "candle")]
pub struct SileroVad {
    stft_weight: candle_core::Tensor,
    enc: [candle_nn::Conv1d; 4],
    lstm_w_ih: candle_core::Tensor,
    lstm_w_hh: candle_core::Tensor,
    lstm_b: candle_core::Tensor,
    out_conv: candle_nn::Conv1d,
    device: candle_core::Device,
}

#[cfg(feature = "candle")]
impl SileroVad {
    /// Load and SHA-256-verify `silero-vad-v5` from `<models_dir>/silero-vad-v5/`.
    ///
    /// Runs on CPU regardless of `requested`: Silero VAD v5 is a tiny (0.6 M-parameter) stateful
    /// 128-unit LSTM evaluated sequentially over 32 ms chunks (~5,600 steps per 3 minutes), which
    /// is ~10x faster on CPU (>400x realtime) than sync-bound single-chunk GPU kernel launches and
    /// preserves VRAM for Whisper and ECAPA-TDNN.
    pub fn load(models_dir: &std::path::Path, _requested: crate::ComputeDevice) -> Result<Self, SpeechError> {
        let info = super::models::find_any(super::models::SILERO_VAD_ID)
            .ok_or_else(|| SpeechError::UnknownModel(super::models::SILERO_VAD_ID.into()))?;
        let dir = super::models::model_dir(models_dir, info);
        let mut assets = crate::candle_backend::verified_assets(&dir, &info.manifest())
            .map_err(|_| SpeechError::NotInstalled(super::models::SILERO_VAD_ID.into()))?;
        let weights = crate::candle_backend::asset(&mut assets, "silero-vad-v5.safetensors").map_err(|e| SpeechError::Model(e.to_string()))?;
        Self::from_safetensors(weights, candle_core::Device::Cpu)
    }

    /// Build a [`SileroVad`] instance directly from verified safetensors bytes (also used by
    /// deterministic offline unit tests).
    pub fn from_safetensors(weights: Vec<u8>, device: candle_core::Device) -> Result<Self, SpeechError> {
        use candle_core::DType;
        use candle_nn::{Conv1dConfig, VarBuilder};
        let err = |e: candle_core::Error| SpeechError::Model(format!("silero-vad: {e}"));
        let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &device).map_err(err)?;
        let stft_weight = vb.get((258, 1, 256), "stft.conv.weight").map_err(err)?;
        let c1 = Conv1dConfig { padding: 1, stride: 1, ..Default::default() };
        let c2 = Conv1dConfig { padding: 1, stride: 2, ..Default::default() };
        let enc = [
            candle_nn::conv1d(129, 128, 3, c1, vb.pp("encoder.0.conv")).map_err(err)?,
            candle_nn::conv1d(128, 64, 3, c2, vb.pp("encoder.1.conv")).map_err(err)?,
            candle_nn::conv1d(64, 64, 3, c2, vb.pp("encoder.2.conv")).map_err(err)?,
            candle_nn::conv1d(64, 128, 3, c1, vb.pp("encoder.3.conv")).map_err(err)?,
        ];
        let lstm_w_ih = vb.get((512, 128), "decoder.lstm.weight_ih_l0").map_err(err)?.t().map_err(err)?.contiguous().map_err(err)?;
        let lstm_w_hh = vb.get((512, 128), "decoder.lstm.weight_hh_l0").map_err(err)?.t().map_err(err)?.contiguous().map_err(err)?;
        let b_ih = vb.get(512, "decoder.lstm.bias_ih_l0").map_err(err)?;
        let b_hh = vb.get(512, "decoder.lstm.bias_hh_l0").map_err(err)?;
        let lstm_b = (b_ih + b_hh).map_err(err)?;
        let out_conv = candle_nn::conv1d(128, 1, 1, Conv1dConfig::default(), vb.pp("decoder.output")).map_err(err)?;
        Ok(Self { stft_weight, enc, lstm_w_ih, lstm_w_hh, lstm_b, out_conv, device })
    }

    /// Score every 32 ms (`512`-sample) chunk of 16 kHz mono `audio`, returning speech
    /// probabilities in `0.0..=1.0`. Polls `progress` so cancellation stops promptly.
    pub fn probabilities(&self, audio: &[f32], progress: crate::transcribe::ProgressFn) -> Result<Vec<f32>, SpeechError> {
        use candle_core::{DType, Module, Tensor};
        let err = |e: candle_core::Error| SpeechError::Model(format!("silero-vad: {e}"));
        let n_chunks = audio.len().div_ceil(CHUNK_SAMPLES);
        let mut probs = Vec::with_capacity(n_chunks);
        let mut h = Tensor::zeros((1, 128), DType::F32, &self.device).map_err(err)?;
        let mut c = Tensor::zeros((1, 128), DType::F32, &self.device).map_err(err)?;
        let mut context = [0.0f32; CONTEXT_SAMPLES];
        let mut frame = vec![0.0f32; CONTEXT_SAMPLES + CHUNK_SAMPLES + 64];

        for chunk_idx in 0..n_chunks {
            if chunk_idx % 64 == 0 && !progress(0.0, "Detecting speech (neural VAD)") {
                return Err(SpeechError::Cancelled);
            }
            let start = chunk_idx * CHUNK_SAMPLES;
            let end = (start + CHUNK_SAMPLES).min(audio.len());
            frame.fill(0.0);
            frame[..CONTEXT_SAMPLES].copy_from_slice(&context);
            for (dst, &s) in frame[CONTEXT_SAMPLES..CONTEXT_SAMPLES + (end - start)].iter_mut().zip(&audio[start..end]) {
                *dst = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
            }
            // Right reflect padding of 64 samples matches Silero VAD v5 STFT framing.
            let body_end = CONTEXT_SAMPLES + CHUNK_SAMPLES;
            for k in 0..64 {
                frame[body_end + k] = frame[body_end - 2 - k];
            }
            context.copy_from_slice(&frame[body_end - CONTEXT_SAMPLES..body_end]);

            let x = Tensor::from_slice(&frame, (1, 1, frame.len()), &self.device).map_err(err)?;
            // STFT via stride-128 Conv1d: [1, 258, 4] -> magnitude [1, 129, 4].
            let stft = x.conv1d(&self.stft_weight, 0, 128, 1, 1).map_err(err)?;
            let re = stft.narrow(1, 0, 129).map_err(err)?;
            let im = stft.narrow(1, 129, 129).map_err(err)?;
            let mut z = (re.sqr().map_err(err)? + im.sqr().map_err(err)?).map_err(err)?.sqrt().map_err(err)?;
            for layer in &self.enc {
                z = layer.forward(&z).map_err(err)?.relu().map_err(err)?;
            }
            // z is [1, 128, 1] -> [1, 128]
            let z_vec = z.squeeze(2).map_err(err)?;
            let gates = (z_vec.matmul(&self.lstm_w_ih).map_err(err)? + h.matmul(&self.lstm_w_hh).map_err(err)?)
                .map_err(err)?
                .broadcast_add(&self.lstm_b)
                .map_err(err)?;
            let i_g = candle_nn::ops::sigmoid(&gates.narrow(1, 0, 128).map_err(err)?).map_err(err)?;
            let f_g = candle_nn::ops::sigmoid(&gates.narrow(1, 128, 128).map_err(err)?).map_err(err)?;
            let g_g = gates.narrow(1, 256, 128).map_err(err)?.tanh().map_err(err)?;
            let o_g = candle_nn::ops::sigmoid(&gates.narrow(1, 384, 128).map_err(err)?).map_err(err)?;
            c = (f_g.mul(&c).map_err(err)? + i_g.mul(&g_g).map_err(err)?).map_err(err)?;
            h = o_g.mul(&c.tanh().map_err(err)?).map_err(err)?;

            let out = self.out_conv.forward(&h.relu().map_err(err)?.unsqueeze(2).map_err(err)?).map_err(err)?;
            let prob = candle_nn::ops::sigmoid(&out).map_err(err)?.flatten_all().map_err(err)?.to_vec1::<f32>().map_err(err)?;
            probs.push(prob.first().copied().unwrap_or(0.0).clamp(0.0, 1.0));
        }
        Ok(probs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcribe::seconds_tick;

    #[test]
    fn hysteresis_merges_short_dips_and_splits_long_speech() {
        // 100 chunks = 3.2 s: speech at chunks 10..40, 2-chunk dip (64 ms < 300 ms), speech 42..70.
        let mut probs = vec![0.05f32; 100];
        for p in &mut probs[10..40] {
            *p = 0.9;
        }
        for p in &mut probs[42..70] {
            *p = 0.85;
        }
        let segs = collect_speech_segments(&probs, 100 * CHUNK_SAMPLES, CHUNK_SAMPLES, &VadParams::default());
        assert_eq!(segs.len(), 1, "short dip inside speech stays one segment: {segs:?}");
        assert!(segs[0].start <= 10 * CHUNK_SAMPLES);
        assert!(segs[0].end >= 70 * CHUNK_SAMPLES);

        // Long continuous speech (40 s) splits cleanly under max_segment_ms (29 s) at the valley.
        let mut long_probs = vec![0.9f32; 1_250]; // 40 s
        long_probs[600] = 0.1; // valley at 19.2 s
        let split = collect_speech_segments(&long_probs, 1_250 * CHUNK_SAMPLES, CHUNK_SAMPLES, &VadParams::default());
        assert_eq!(split.len(), 2, "40 s continuous speech splits into two <=29 s segments: {split:?}");
        assert_eq!(split[0].end, 600 * CHUNK_SAMPLES);
        assert_eq!(split[1].start, 600 * CHUNK_SAMPLES);
    }

    #[test]
    fn hostile_nan_and_empty_inputs_never_panic() {
        let probs = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0];
        let segs = collect_speech_segments(&probs, 4 * CHUNK_SAMPLES, CHUNK_SAMPLES, &VadParams::default());
        assert!(segs.is_empty());
        assert!(collect_speech_segments(&[], 0, CHUNK_SAMPLES, &VadParams::default()).is_empty());
    }

    #[test]
    fn tighten_words_with_probs_trims_silent_edges() {
        let mut probs = vec![0.05f32; 40];
        for p in &mut probs[10..20] {
            *p = 0.9;
        }
        let mut words = vec![Word::new("hello", seconds_tick(0.0), seconds_tick(1.0))];
        tighten_words_with_probs(&probs, CHUNK_SAMPLES, 0.35, &mut words);
        assert_eq!(words[0].start, Tick(10 * CHUNK_SAMPLES as i64 * TICKS_PER_SAMPLE));
        assert_eq!(words[0].end, Tick(20 * CHUNK_SAMPLES as i64 * TICKS_PER_SAMPLE));
    }

    #[cfg(feature = "candle")]
    #[test]
    fn missing_silero_model_reports_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(SileroVad::load(dir.path(), crate::ComputeDevice::Cpu), Err(SpeechError::NotInstalled(_))));
    }
}
