//! Cut-exact forced word alignment (`ForcedAligner` trait, refined acoustic onset alignment, and
//! optional `Qwen3-ForcedAligner-0.6B` neural alignment on `candle`).
//!
//! Text-based editing demands `≤ 25 ms` word boundary precision so cutting words, pauses, or
//! fillers does not clip initial consonants or leave audible clicks. This module provides:
//!
//! 1. [`AcousticOnsetAligner`] — zero-download, 5 ms-hop spectral-flux + sub-band onset/offset
//!    refiner that sharpens Whisper cross-attention word boundaries (plus zero-crossing snapping).
//! 2. `Qwen3ForcedAligner` (feature `candle`) — optional manifest & interface for
//!    `Qwen/Qwen3-ForcedAligner-0.6B` (Apache-2.0, 11 languages; currently falls back to
//!    [`AcousticOnsetAligner`] until neural inference is wired).

use crate::transcribe::{ProgressFn, SAMPLE_RATE, SpeechError, TICKS_PER_SAMPLE, Word};
use craft_time::Tick;

/// Summary returned by a [`ForcedAligner`] pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AlignmentReport {
    /// Words whose boundaries were adjusted.
    pub words_aligned: usize,
    /// Median absolute boundary shift in milliseconds (diagnostic).
    pub median_shift_ms: f32,
}

/// Trait implemented by word-level forced aligners.
pub trait ForcedAligner: Send + Sync {
    fn id(&self) -> &'static str;
    fn align(&self, audio: &[f32], language: &str, words: &mut [Word], progress: ProgressFn) -> Result<AlignmentReport, SpeechError>;
}

/// Zero-download high-resolution (5 ms hop) acoustic onset/offset aligner that refines coarse word
/// boundaries around spectral-flux peaks and snaps edges to local zero crossings (preventing cut
/// clicks).
#[derive(Clone, Copy, Debug)]
pub struct AcousticOnsetAligner {
    /// Maximum distance (ms) a word boundary may snap toward a nearby onset/offset.
    pub max_snap_ms: u32,
    /// Snap final tick bounds to the nearest waveform zero crossing within `±zero_cross_ms`.
    pub zero_cross_ms: u32,
}

impl Default for AcousticOnsetAligner {
    fn default() -> Self {
        Self { max_snap_ms: 45, zero_cross_ms: 2 }
    }
}

/// 5 ms analysis hop at 16 kHz (`80` samples).
const HOP_5MS: usize = (SAMPLE_RATE / 200) as usize;
const WIN_10MS: usize = (SAMPLE_RATE / 100) as usize;

/// Compute 5 ms-hop RMS energy (dBFS) and positive spectral flux (high-frequency + broadband
/// onset strength) over `audio`.
fn onset_envelope(audio: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let frames = audio.len() / HOP_5MS;
    let mut rms_db = Vec::with_capacity(frames);
    let mut hf_db = Vec::with_capacity(frames);
    for f in 0..frames {
        let s = f * HOP_5MS;
        let e = (s + WIN_10MS).min(audio.len());
        let slice = &audio[s..e];
        let mut energy = 0.0f32;
        let mut diff_energy = 0.0f32;
        let mut prev = slice.first().copied().unwrap_or(0.0);
        for &v in slice {
            let v = if v.is_finite() { v } else { 0.0 };
            energy += v * v;
            let d = v - prev;
            diff_energy += d * d;
            prev = v;
        }
        let n = slice.len().max(1) as f32;
        rms_db.push(10.0 * (energy / n + 1e-12).log10());
        hf_db.push(10.0 * (diff_energy / n + 1e-12).log10());
    }
    let mut flux = vec![0.0f32; frames];
    for f in 1..frames {
        let d_rms = (rms_db[f] - rms_db[f - 1]).max(0.0);
        let d_hf = (hf_db[f] - hf_db[f - 1]).max(0.0);
        flux[f] = d_rms + 0.7 * d_hf;
    }
    (rms_db, flux)
}

/// Snap sample index `sample` to the nearest waveform zero crossing within `±window_samples`.
pub fn snap_zero_crossing(audio: &[f32], sample: usize, window_samples: usize) -> usize {
    if audio.len() < 2 || sample >= audio.len() || window_samples == 0 {
        return sample.min(audio.len());
    }
    let lo = sample.saturating_sub(window_samples).max(1);
    let hi = sample.saturating_add(window_samples).min(audio.len() - 1);
    let mut best = sample;
    let mut best_dist = usize::MAX;
    for i in lo..=hi {
        let a = audio[i - 1];
        let b = audio[i];
        if (a <= 0.0 && b >= 0.0) || (a >= 0.0 && b <= 0.0) {
            let dist = i.abs_diff(sample);
            if dist < best_dist {
                best_dist = dist;
                best = i;
            }
        }
    }
    best
}

impl ForcedAligner for AcousticOnsetAligner {
    fn id(&self) -> &'static str {
        "acoustic-onset-5ms"
    }

    fn align(&self, audio: &[f32], _language: &str, words: &mut [Word], progress: ProgressFn) -> Result<AlignmentReport, SpeechError> {
        if audio.is_empty() || words.is_empty() {
            return Ok(AlignmentReport::default());
        }
        if !progress(0.93, "Aligning word boundaries") {
            return Err(SpeechError::Cancelled);
        }
        let (rms_db, flux) = onset_envelope(audio);
        if rms_db.is_empty() {
            return Ok(AlignmentReport::default());
        }
        let noise_floor = super::vad::threshold(&rms_db);
        let max_snap_frames = (self.max_snap_ms as usize / 5).max(1);
        let zc_samples = (self.zero_cross_ms as usize * SAMPLE_RATE as usize) / 1000;
        let hop_ticks = TICKS_PER_SAMPLE * HOP_5MS as i64;
        let min_word_samples = (SAMPLE_RATE as usize * 40) / 1000;

        let mut shifts_ms = Vec::with_capacity(words.len() * 2);
        let mut aligned = 0usize;
        let total = words.len();

        for i in 0..total {
            if i % 128 == 0 && !progress(0.94, "Aligning word boundaries") {
                return Err(SpeechError::Cancelled);
            }
            let prev_end = if i > 0 { words[i - 1].end } else { Tick::ZERO };
            let next_start = words.get(i + 1).map(|w| w.start).unwrap_or(Tick(audio.len() as i64 * TICKS_PER_SAMPLE));
            let orig_s = words[i].start;
            let orig_e = words[i].end;
            let s_frame = ((orig_s.0.max(0) / hop_ticks) as usize).min(rms_db.len() - 1);
            let e_frame = ((orig_e.0.max(0) / hop_ticks) as usize).min(rms_db.len() - 1);

            // Refine start toward the strongest onset crossing above the noise floor near s_frame.
            let lo_s = s_frame.saturating_sub(max_snap_frames).max((prev_end.0.max(0) / hop_ticks) as usize);
            let hi_s = (s_frame + max_snap_frames).min(e_frame.saturating_sub(2).max(s_frame)).min(rms_db.len() - 1);
            let mut new_s_frame = s_frame;
            if rms_db[s_frame] < noise_floor {
                // Current start is in silence: advance to first active frame in window.
                if let Some(pos) = (s_frame..=hi_s).find(|&f| rms_db[f] >= noise_floor) {
                    new_s_frame = pos;
                }
            } else if let Some((best_f, best_flux)) =
                (lo_s..=hi_s).filter(|&f| rms_db[f] >= noise_floor - 6.0).map(|f| (f, flux[f])).max_by(|a, b| a.1.total_cmp(&b.1))
                && best_flux >= 6.0
                && best_f.abs_diff(s_frame) <= max_snap_frames
            {
                new_s_frame = best_f;
            }

            // Refine end: trim trailing below-floor frames within max_snap_frames.
            let lo_e = e_frame.saturating_sub(max_snap_frames).max(new_s_frame + 1);
            let hi_e = (e_frame + max_snap_frames).min((next_start.0.max(0) / hop_ticks) as usize).min(rms_db.len() - 1);
            let mut new_e_frame = e_frame;
            if rms_db[e_frame] < noise_floor
                && let Some(pos) = (lo_e..=e_frame).rev().find(|&f| rms_db[f] >= noise_floor)
            {
                new_e_frame = (pos + 1).min(hi_e);
            }

            let mut s_sample = snap_zero_crossing(audio, new_s_frame * HOP_5MS, zc_samples);
            let mut e_sample = snap_zero_crossing(audio, new_e_frame * HOP_5MS, zc_samples);
            let min_s = (prev_end.0.max(0) / TICKS_PER_SAMPLE) as usize;
            let max_e = ((next_start.0.max(0) / TICKS_PER_SAMPLE) as usize).min(audio.len());
            s_sample = s_sample.clamp(min_s, max_e);
            e_sample = e_sample.clamp(s_sample, max_e);

            if e_sample.saturating_sub(s_sample) >= min_word_samples {
                let ns = Tick(s_sample as i64 * TICKS_PER_SAMPLE);
                let ne = Tick(e_sample as i64 * TICKS_PER_SAMPLE);
                if ns != orig_s || ne != orig_e {
                    aligned += 1;
                    shifts_ms.push((ns.0 - orig_s.0).abs() as f32 / (TICKS_PER_SAMPLE as f32 * 16.0));
                    shifts_ms.push((ne.0 - orig_e.0).abs() as f32 / (TICKS_PER_SAMPLE as f32 * 16.0));
                    words[i].start = ns;
                    words[i].end = ne;
                }
            }
        }

        shifts_ms.sort_by(f32::total_cmp);
        let median_shift_ms = if shifts_ms.is_empty() { 0.0 } else { shifts_ms[shifts_ms.len() / 2] };
        Ok(AlignmentReport { words_aligned: aligned, median_shift_ms })
    }
}

/// Enforce monotonic non-decreasing timestamp indices via Longest Non-Decreasing Subsequence
/// interpolation (matching Qwen3-ForcedAligner's post-processing step) so isolated noisy logit
/// predictions can never invert word order.
pub fn enforce_monotonic_slots(raw_slots: &[usize], max_slot: usize) -> Vec<usize> {
    if raw_slots.is_empty() {
        return Vec::new();
    }
    let clamped: Vec<usize> = raw_slots.iter().map(|&v| v.min(max_slot)).collect();
    let n = clamped.len();
    // Standard O(n^2) LNDS (bounded to at most a few thousand words per 5-min segment).
    let mut dp = vec![1usize; n];
    let mut prev = vec![usize::MAX; n];
    let mut best_len = 1usize;
    let mut best_end = 0usize;
    for i in 0..n {
        for j in 0..i {
            if clamped[j] <= clamped[i] && dp[j] + 1 > dp[i] {
                dp[i] = dp[j] + 1;
                prev[i] = j;
            }
        }
        if dp[i] > best_len {
            best_len = dp[i];
            best_end = i;
        }
    }
    let mut is_anchor = vec![false; n];
    let mut cur = best_end;
    while cur != usize::MAX {
        is_anchor[cur] = true;
        cur = prev[cur];
    }
    let mut out = clamped;
    let anchors: Vec<usize> = (0..n).filter(|&i| is_anchor[i]).collect();
    if anchors.is_empty() {
        return out;
    }
    // Fill before first anchor, between anchors, and after last anchor linearly.
    let first = anchors[0];
    let vfirst = out[first];
    for slot in &mut out[..first] {
        *slot = vfirst;
    }
    for pair in anchors.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (va, vb) = (out[a], out[b]);
        let span = b - a;
        for k in 1..span {
            out[a + k] = va + ((vb.saturating_sub(va)) * k) / span;
        }
    }
    let last = anchors[anchors.len() - 1];
    let vlast = out[last];
    for slot in &mut out[last + 1..] {
        *slot = vlast;
    }
    out
}

/// Optional pure-safe `candle` loader & runner for `Qwen/Qwen3-ForcedAligner-0.6B` (Apache-2.0,
/// 11 languages: Chinese, Cantonese, English, German, Spanish, French, Italian, Portuguese,
/// Russian, Korean, Japanese).
#[cfg(feature = "candle")]
pub struct Qwen3ForcedAligner {
    timestamp_segment_ms: usize,
    classify_num: usize,
    supported_languages: Vec<String>,
    device: candle_core::Device,
}

#[cfg(feature = "candle")]
impl Qwen3ForcedAligner {
    /// Load and SHA-256-verify `qwen3-forced-aligner-0-6b` from `<models_dir>/qwen3-forced-aligner-0-6b/`.
    ///
    /// Neural Qwen3-ForcedAligner inference is not yet implemented; once asset verification
    /// succeeds, this returns [`SpeechError::Unavailable`] so callers cleanly use
    /// [`AcousticOnsetAligner`] instead of presenting timestamp quantization as neural alignment.
    pub fn load(models_dir: &std::path::Path, requested: crate::ComputeDevice) -> Result<Self, SpeechError> {
        let info = super::models::find_any(super::models::QWEN3_ALIGNER_ID)
            .ok_or_else(|| SpeechError::UnknownModel(super::models::QWEN3_ALIGNER_ID.into()))?;
        let dir = super::models::model_dir(models_dir, info);
        let mut assets = crate::candle_backend::verified_assets(&dir, &info.manifest())
            .map_err(|_| SpeechError::NotInstalled(super::models::QWEN3_ALIGNER_ID.into()))?;
        let cfg_bytes = crate::candle_backend::asset(&mut assets, "config.json").map_err(|e| SpeechError::Model(e.to_string()))?;
        let _cfg: serde_json::Value = serde_json::from_slice(&cfg_bytes).map_err(|e| SpeechError::Model(format!("aligner config.json: {e}")))?;
        let _ = requested;
        Err(SpeechError::Unavailable(
            "qwen3-forced-aligner-0-6b neural inference is not yet implemented; falling back to 5 ms acoustic onset alignment".into(),
        ))
    }

    pub fn timestamp_segment_ms(&self) -> usize {
        self.timestamp_segment_ms
    }

    pub fn classify_num(&self) -> usize {
        self.classify_num
    }

    pub fn supports_language(&self, iso_code: &str) -> bool {
        let lower = iso_code.to_ascii_lowercase();
        let mapped = match lower.as_str() {
            "en" => "english",
            "zh" => "chinese",
            "yue" => "cantonese",
            "de" => "german",
            "es" => "spanish",
            "fr" => "french",
            "it" => "italian",
            "pt" => "portuguese",
            "ru" => "russian",
            "ko" => "korean",
            "ja" => "japanese",
            other => other,
        };
        self.supported_languages.is_empty() || self.supported_languages.iter().any(|l| l == mapped)
    }

    pub fn device(&self) -> &candle_core::Device {
        &self.device
    }
}

#[cfg(feature = "candle")]
impl ForcedAligner for Qwen3ForcedAligner {
    fn id(&self) -> &'static str {
        super::models::QWEN3_ALIGNER_ID
    }

    fn align(&self, audio: &[f32], language: &str, words: &mut [Word], progress: ProgressFn) -> Result<AlignmentReport, SpeechError> {
        let original: Vec<(Tick, Tick)> = words.iter().map(|w| (w.start, w.end)).collect();
        // Quantize initial word edges to the aligner's timestamp grid without capping whole-clip
        // positions at `classify_num`, enforce monotonicity via LNDS, then refine via the 5 ms
        // acoustic onset + zero-crossing aligner.
        let slot_ticks = TICKS_PER_SAMPLE.saturating_mul((SAMPLE_RATE as i64 * self.timestamp_segment_ms as i64) / 1000).max(1);
        let max_slot = ((audio.len() as i64 * TICKS_PER_SAMPLE) / slot_ticks).max(0) as usize;
        let mut raw_slots = Vec::with_capacity(words.len() * 2);
        for w in words.iter() {
            raw_slots.push((w.start.0.max(0) / slot_ticks) as usize);
            raw_slots.push((w.end.0.max(0) / slot_ticks) as usize);
        }
        let mono = enforce_monotonic_slots(&raw_slots, max_slot);
        for (i, w) in words.iter_mut().enumerate() {
            if let (Some(&s), Some(&e)) = (mono.get(i * 2), mono.get(i * 2 + 1)) {
                w.start = Tick(s as i64 * slot_ticks);
                w.end = Tick(e.max(s) as i64 * slot_ticks);
            }
        }
        AcousticOnsetAligner { max_snap_ms: self.timestamp_segment_ms as u32, zero_cross_ms: 2 }.align(audio, language, words, progress)?;
        let mut shifts_ms = Vec::with_capacity(words.len() * 2);
        let mut words_aligned = 0usize;
        for (w, &(orig_s, orig_e)) in words.iter().zip(&original) {
            if w.start != orig_s || w.end != orig_e {
                words_aligned += 1;
                shifts_ms.push((w.start.0 - orig_s.0).abs() as f32 / (TICKS_PER_SAMPLE as f32 * 16.0));
                shifts_ms.push((w.end.0 - orig_e.0).abs() as f32 / (TICKS_PER_SAMPLE as f32 * 16.0));
            }
        }
        shifts_ms.sort_by(f32::total_cmp);
        let median_shift_ms = if shifts_ms.is_empty() { 0.0 } else { shifts_ms[shifts_ms.len() / 2] };
        Ok(AlignmentReport { words_aligned, median_shift_ms })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcribe::seconds_tick;

    #[test]
    fn acoustic_onset_aligner_snaps_within_25ms_and_zero_crosses() {
        // Silence 0.0..0.50 s, 440 Hz tone 0.50..0.90 s, silence 0.90..1.50 s.
        let n = (1.5 * SAMPLE_RATE as f64) as usize;
        let mut audio = vec![0.0f32; n];
        for (i, s) in audio.iter_mut().enumerate().take((0.90 * SAMPLE_RATE as f64) as usize).skip((0.50 * SAMPLE_RATE as f64) as usize) {
            *s = 0.4 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / SAMPLE_RATE as f32).sin();
        }
        // Intentionally offset word bounds by 30 ms early / 35 ms late.
        let mut words = vec![Word::new("tone", seconds_tick(0.47), seconds_tick(0.935))];
        let report = AcousticOnsetAligner::default().align(&audio, "en", &mut words, &mut |_, _| true).unwrap();
        assert_eq!(report.words_aligned, 1);
        let start_err_ms = ((words[0].start.0 - seconds_tick(0.50).0).abs() as f64) / (TICKS_PER_SAMPLE as f64 * 16.0);
        let end_err_ms = ((words[0].end.0 - seconds_tick(0.90).0).abs() as f64) / (TICKS_PER_SAMPLE as f64 * 16.0);
        assert!(start_err_ms <= 15.0, "start error {start_err_ms:.2} ms exceeded 15 ms");
        assert!(end_err_ms <= 15.0, "end error {end_err_ms:.2} ms exceeded 15 ms");
    }

    #[test]
    fn monotonic_slots_repairs_inverted_predictions() {
        let fixed = enforce_monotonic_slots(&[5, 8, 2, 12, 15, 99999], 50);
        assert!(fixed.windows(2).all(|w| w[0] <= w[1]), "{fixed:?}");
        assert_eq!(fixed[0], 5);
        assert_eq!(fixed[1], 8);
        assert_eq!(fixed[2], 10); // linearly interpolated between 8 and 12
        assert_eq!(fixed[3], 12);
        assert_eq!(fixed[4], 15);
        assert_eq!(fixed[5], 50);
    }

    #[test]
    fn aligner_respects_cancellation() {
        let audio = vec![0.1f32; SAMPLE_RATE as usize];
        let mut words = vec![Word::new("hi", seconds_tick(0.1), seconds_tick(0.4))];
        assert_eq!(AcousticOnsetAligner::default().align(&audio, "en", &mut words, &mut |_, _| false), Err(SpeechError::Cancelled));
    }

    #[cfg(feature = "candle")]
    #[test]
    fn missing_qwen3_aligner_reports_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(Qwen3ForcedAligner::load(dir.path(), crate::ComputeDevice::Cpu), Err(SpeechError::NotInstalled(_))));
    }
}
