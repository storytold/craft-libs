//! Feeding measured audio into export pre-flight: sample peak and RMS of an [`AudioBuffer`]
//! become the peak/loudness fields of a [`craft_media::preflight::PreflightInput`].
//!
//! The peak reported here is the *sample* peak (the largest absolute sample, in dBFS), not an
//! oversampled true peak: inter-sample peaks can exceed it. Callers with a true-peak meter
//! should overwrite [`PreflightInput::peak_true_peak_dbtp`](craft_media::preflight::PreflightInput::peak_true_peak_dbtp)
//! with their measurement — the field name says what the check expects. Loudness is left for the
//! caller to measure with a gated meter and fill in; this module does not fake a LUFS reading
//! from RMS.

use crate::AudioBuffer;
use craft_media::preflight::PreflightInput;

/// Peak level of `buffer` in dBFS (`20·log10` of the largest absolute sample), or `-∞` for
/// silence/empty input. Only the first [`AudioBuffer::frames`] samples of each channel count —
/// the frames an export encodes — matching [`rms_dbfs`]. NaN samples are ignored.
pub fn sample_peak_dbfs(buffer: &AudioBuffer) -> f64 {
    let frames = buffer.frames();
    let peak =
        buffer.channels.iter().flat_map(|ch| ch.iter().take(frames)).fold(0.0f32, |acc, &s| if s.is_finite() { acc.max(s.abs()) } else { acc });
    if peak > 0.0 { 20.0 * f64::from(peak).log10() } else { f64::NEG_INFINITY }
}

/// RMS level of `buffer` in dBFS over all channels and frames, or `-∞` for silence/empty input.
pub fn rms_dbfs(buffer: &AudioBuffer) -> f64 {
    let frames = buffer.frames();
    if frames == 0 || buffer.channels.is_empty() {
        return f64::NEG_INFINITY;
    }
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for ch in &buffer.channels {
        for &s in ch.iter().take(frames) {
            if s.is_finite() {
                sum += f64::from(s) * f64::from(s);
                count += 1;
            }
        }
    }
    if count == 0 || sum <= 0.0 {
        return f64::NEG_INFINITY;
    }
    10.0 * (sum / count as f64).log10()
}

/// A [`PreflightInput`] for an export whose audio is `buffer`: the measured sample peak goes in
/// as the peak field (see the module docs for the sample-peak caveat), the duration comes from
/// the buffer, and the size/disk/colour fields are left for the caller to fill in.
pub fn preflight_input_for(buffer: &AudioBuffer) -> PreflightInput {
    let peak = sample_peak_dbfs(buffer);
    PreflightInput { peak_true_peak_dbtp: peak.is_finite().then_some(peak), duration_secs: buffer.duration_secs(), ..PreflightInput::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amp: f32, frames: usize) -> AudioBuffer {
        // One full period of a sine at the peak amplitude, tiled: peak is the amplitude, RMS
        // sits 3 dB below it.
        let period: Vec<f32> = (0..64).map(|i| amp * ((i as f64 / 64.0) * std::f64::consts::TAU).sin() as f32).collect();
        let left: Vec<f32> = (0..frames).map(|i| period[i % 64]).collect();
        AudioBuffer { sample_rate: 48_000, channels: vec![left.clone(), left] }
    }

    #[test]
    fn sample_peak_matches_the_amplitude_in_dbfs() {
        let b = sine(0.5, 48_000);
        let peak = sample_peak_dbfs(&b);
        assert!((peak - (-6.02)).abs() < 0.1, "peak {peak}");
        let rms = rms_dbfs(&b);
        assert!((rms - (peak - 3.01)).abs() < 0.2, "rms {rms} vs peak {peak}");
    }

    #[test]
    fn silence_and_empty_buffers_are_minus_infinity_not_zero() {
        let silent = AudioBuffer::new(48_000, 2, 100);
        assert_eq!(sample_peak_dbfs(&silent), f64::NEG_INFINITY);
        assert_eq!(rms_dbfs(&silent), f64::NEG_INFINITY);
        let empty = AudioBuffer::default();
        assert_eq!(sample_peak_dbfs(&empty), f64::NEG_INFINITY);
        assert_eq!(rms_dbfs(&empty), f64::NEG_INFINITY);
    }

    #[test]
    fn peak_ignores_samples_past_the_exported_frames() {
        // Frames are the shortest channel (1): the trailing 2.0 is never encoded, so the
        // exported audio is silent even though the raw buffers contain a hot sample.
        let b = AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0, 2.0], vec![0.0]] };
        assert_eq!(sample_peak_dbfs(&b), f64::NEG_INFINITY);
        // A hot sample inside the common frames still reports.
        let b = AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0, 2.0], vec![0.25]] };
        assert!(sample_peak_dbfs(&b) > f64::NEG_INFINITY);
    }

    #[test]
    fn over_full_scale_peaks_read_above_zero_dbfs() {
        let b = sine(2.0, 480);
        assert!(sample_peak_dbfs(&b) > 5.0, "{}", sample_peak_dbfs(&b));
    }

    #[test]
    fn preflight_input_carries_the_peak_and_duration() {
        let b = sine(0.25, 96_000);
        let input = preflight_input_for(&b);
        assert_eq!(input.duration_secs, 2.0);
        let peak = input.peak_true_peak_dbtp.unwrap();
        assert!((peak - (-12.04)).abs() < 0.1, "{peak}");
        // And it drives the shared check: a hot buffer reports clipping, a quiet one does not.
        let mut hot = input;
        hot.estimated_output_bytes = 1_000_000;
        hot.free_disk_bytes = Some(10_000_000);
        hot.peak_true_peak_dbtp = Some(0.5);
        let report = craft_media::preflight::run_preflight(&hot);
        assert!(report.has_errors());
        hot.peak_true_peak_dbtp = Some(-9.0);
        assert!(!craft_media::preflight::run_preflight(&hot).has_errors());
    }
}
