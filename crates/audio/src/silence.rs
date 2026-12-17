//! Silence detection: find the pauses in a buffer so they can be cut, ducked, or skipped.
//!
//! [`SilenceDetector`](crate::silence::SilenceDetector) measures each analysis window's RMS level across all channels (with a
//! peak-level gate as a second condition), marks windows at or below the threshold as silent,
//! and merges a run of silent windows into an interval once it lasts at least
//! `min_silence_secs`. Reported intervals are shrunk by `padding_secs` on each side, so a cut
//! keeps a breath of room tone around the speech instead of clipping its edges.
//!
//! This is a measurement utility, not a cutter: it returns intervals and leaves the editing to
//! the caller.

use crate::AudioBuffer;

/// One detected silent interval. Built by [`SilenceDetector::detect`]; fields may be
/// added later, so it is `#[non_exhaustive]` and cannot be constructed by callers.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SilenceInterval {
    /// First silent frame (after padding shrink).
    pub start_frame: u64,
    /// First frame after the interval (after padding shrink).
    pub end_frame: u64,
    /// Start in seconds (`start_frame / sample_rate`).
    pub start_secs: f64,
    /// End in seconds.
    pub end_secs: f64,
}

impl SilenceInterval {
    /// Duration in seconds.
    pub fn duration_secs(&self) -> f64 {
        (self.end_secs - self.start_secs).max(0.0)
    }
}

/// Detector settings. `#[non_exhaustive]`: start from `SilenceDetector::default()` and
/// assign the public fields to change settings.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SilenceDetector {
    /// A window counts as silent when its RMS level is at or below this, in dBFS.
    pub threshold_dbfs: f64,
    /// …and its peak level is at or below this, in dBFS. Set above `threshold_dbfs` to ignore
    /// isolated clicks/spikes in an otherwise quiet window (they then do not break the silence).
    pub peak_threshold_dbfs: f64,
    /// Window length in seconds (hop = window; windows never overlap).
    pub window_secs: f64,
    /// Shortest silent run worth reporting, in seconds (measured before padding shrink).
    pub min_silence_secs: f64,
    /// Seconds shaved off each side of every reported interval.
    pub padding_secs: f64,
}

impl Default for SilenceDetector {
    fn default() -> Self {
        Self { threshold_dbfs: -45.0, peak_threshold_dbfs: -40.0, window_secs: 0.05, min_silence_secs: 0.3, padding_secs: 0.05 }
    }
}

impl SilenceDetector {
    /// Detect silent intervals in `buffer`. An empty or silent-rate buffer yields none.
    pub fn detect(&self, buffer: &AudioBuffer) -> Vec<SilenceInterval> {
        let rate = buffer.sample_rate;
        let frames = buffer.frames();
        if rate == 0 || frames == 0 {
            return Vec::new();
        }
        let window = ((self.window_secs.max(0.001)) * f64::from(rate)).round() as usize;
        let window = window.max(1);
        // Compared in seconds, not as a pre-multiplied frame count: multiplying the
        // seconds by the rate and rounding up can land just above the true frame
        // boundary (0.0010625 s * 48000 = 51.000000000000007), rejecting an exact-length
        // run. The comparison is inclusive, so a run of exactly min_silence_secs counts.
        let min_secs = self.min_silence_secs.max(0.0);
        let pad = (self.padding_secs.max(0.0) * f64::from(rate)).round() as u64;

        let mut intervals = Vec::new();
        let mut run_start: Option<usize> = None;
        let mut start = 0usize;
        while start < frames {
            let end = start.saturating_add(window).min(frames);
            if self.window_is_silent(buffer, start, end) {
                if run_start.is_none() {
                    run_start = Some(start);
                }
            } else if let Some(s) = run_start.take() {
                push_interval(&mut intervals, s, start, rate, min_secs, pad);
            }
            start = end;
        }
        if let Some(s) = run_start {
            push_interval(&mut intervals, s, frames, rate, min_secs, pad);
        }
        intervals
    }

    /// The complement: non-silent (speech) spans between the silent intervals. Useful as the
    /// keep-list for a silence-removal pass.
    pub fn speech_intervals(&self, buffer: &AudioBuffer) -> Vec<(f64, f64)> {
        let total = buffer.duration_secs();
        let mut out = Vec::new();
        let mut cursor = 0.0f64;
        for iv in self.detect(buffer) {
            if iv.start_secs > cursor {
                out.push((cursor, iv.start_secs));
            }
            cursor = cursor.max(iv.end_secs);
        }
        if cursor < total {
            out.push((cursor, total));
        }
        out
    }

    fn window_is_silent(&self, buffer: &AudioBuffer, start: usize, end: usize) -> bool {
        let mut sum_sq = 0.0f64;
        let mut peak = 0.0f32;
        let mut count = 0u64;
        for ch in &buffer.channels {
            for &s in ch.iter().skip(start).take(end - start) {
                if s.is_finite() {
                    sum_sq += f64::from(s) * f64::from(s);
                    peak = peak.max(s.abs());
                    count += 1;
                }
            }
        }
        if count == 0 {
            return true;
        }
        let rms_db = 10.0 * (sum_sq / count as f64).log10();
        let peak_db = if peak > 0.0 { 20.0 * f64::from(peak).log10() } else { f64::NEG_INFINITY };
        rms_db <= self.threshold_dbfs && peak_db <= self.peak_threshold_dbfs
    }
}

fn push_interval(out: &mut Vec<SilenceInterval>, start: usize, end: usize, rate: u32, min_secs: f64, pad: u64) {
    let raw_len = (end - start) as u64;
    if (raw_len as f64) / f64::from(rate) < min_secs {
        return;
    }
    let s = (start as u64).saturating_add(pad);
    let e = (end as u64).saturating_sub(pad);
    if e <= s {
        return;
    }
    let rate = f64::from(rate);
    out.push(SilenceInterval { start_frame: s, end_frame: e, start_secs: s as f64 / rate, end_secs: e as f64 / rate });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer_with(pattern: &[(bool, f64)], rate: u32) -> AudioBuffer {
        // `pattern`: (loud, seconds) blocks. Loud = 0.25-amp sine; quiet = exactly 0.
        let mut left = Vec::new();
        let mut phase = 0.0f64;
        for &(loud, secs) in pattern {
            let n = (secs * f64::from(rate)) as usize;
            for _ in 0..n {
                phase += std::f64::consts::TAU * 440.0 / f64::from(rate);
                left.push(if loud { (0.25 * phase.sin()) as f32 } else { 0.0 });
            }
        }
        AudioBuffer { sample_rate: rate, channels: vec![left.clone(), left] }
    }

    #[test]
    fn finds_silence_between_loud_passages() {
        let b = buffer_with(&[(true, 1.0), (false, 1.0), (true, 1.0)], 48_000);
        let iv = SilenceDetector::default().detect(&b);
        assert_eq!(iv.len(), 1, "{iv:?}");
        // 1.0s of silence, shrunk by 0.05s padding on each side.
        assert!((iv[0].start_secs - 1.05).abs() < 0.06, "{}", iv[0].start_secs);
        assert!((iv[0].end_secs - 1.95).abs() < 0.06, "{}", iv[0].end_secs);
        assert!(iv[0].duration_secs() > 0.8);
    }

    #[test]
    fn short_gaps_below_the_minimum_are_ignored() {
        let b = buffer_with(&[(true, 1.0), (false, 0.1), (true, 1.0)], 48_000);
        assert!(SilenceDetector::default().detect(&b).is_empty());
        let eager = SilenceDetector { min_silence_secs: 0.05, padding_secs: 0.0, ..SilenceDetector::default() };
        assert_eq!(eager.detect(&b).len(), 1);
    }

    #[test]
    fn a_run_shorter_than_the_minimum_by_a_fraction_of_a_frame_is_not_reported() {
        // 2400 silent frames at 8000 Hz is exactly 0.3 s. A minimum of 0.30006 s is a
        // fraction of a frame longer, so the run is rejected; the exact 0.3 s minimum
        // accepts it.
        let b = AudioBuffer { sample_rate: 8_000, channels: vec![vec![0.0; 2_400]] };
        let just_over = SilenceDetector { min_silence_secs: 0.30006, padding_secs: 0.0, ..SilenceDetector::default() };
        assert!(just_over.detect(&b).is_empty(), "2400 frames is shorter than 0.30006 s");
        let exact = SilenceDetector { min_silence_secs: 0.3, padding_secs: 0.0, ..SilenceDetector::default() };
        assert_eq!(exact.detect(&b).len(), 1, "2400 frames meets a 0.3 s minimum");
    }

    #[test]
    fn min_silence_boundary_is_inclusive_at_whole_frames() {
        // 0.3 s at 48 kHz is exactly 14 400 frames: the exact length meets the minimum,
        // one frame less does not, one frame more does.
        let detector = |min_silence_secs| SilenceDetector { min_silence_secs, padding_secs: 0.0, ..SilenceDetector::default() };
        let silent = |frames: usize| AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0; frames]] };
        assert_eq!(detector(0.3).detect(&silent(14_400)).len(), 1, "exactly 0.3 s is accepted");
        assert!(detector(0.3).detect(&silent(14_399)).is_empty(), "0.3 s minus one frame is rejected");
        assert_eq!(detector(0.3).detect(&silent(14_401)).len(), 1, "0.3 s plus one frame is accepted");
    }

    #[test]
    fn min_silence_is_compared_in_seconds_not_pre_multiplied_frames() {
        // 51 frames at 48 kHz is exactly 0.0010625 s, but 0.0010625 * 48000 rounds to
        // 51.000000000000007: rounding that up demanded 52 frames and rejected the
        // exact-length run. Comparing the measured duration against the minimum keeps it.
        let b = AudioBuffer { sample_rate: 48_000, channels: vec![vec![0.0; 51]] };
        let d = SilenceDetector { min_silence_secs: 0.0010625, padding_secs: 0.0, ..SilenceDetector::default() };
        assert_eq!(d.detect(&b).len(), 1);
    }

    #[test]
    fn leading_and_trailing_silence_are_reported() {
        let b = buffer_with(&[(false, 0.5), (true, 1.0), (false, 0.5)], 48_000);
        let iv = SilenceDetector::default().detect(&b);
        assert_eq!(iv.len(), 2, "{iv:?}");
        assert!(iv[0].start_secs < 0.1);
        assert!(iv[1].end_secs > 1.9);
    }

    #[test]
    fn fully_loud_and_fully_silent_buffers() {
        let loud = buffer_with(&[(true, 2.0)], 48_000);
        assert!(SilenceDetector::default().detect(&loud).is_empty());
        assert_eq!(SilenceDetector::default().speech_intervals(&loud), vec![(0.0, 2.0)]);
        let silent = buffer_with(&[(false, 2.0)], 48_000);
        let iv = SilenceDetector::default().detect(&silent);
        assert_eq!(iv.len(), 1);
        // The complement is just the padding edges the detector deliberately keeps.
        let speech = SilenceDetector::default().speech_intervals(&silent);
        let speech_total: f64 = speech.iter().map(|(s, e)| e - s).sum();
        assert!(speech_total < 0.2, "{speech:?}");
    }

    #[test]
    fn quiet_but_audible_signal_is_not_silence_at_a_strict_threshold() {
        // -50 dBFS sine: silent at the default -45 threshold, not at -60. The detector does not
        // need it to be digital zero.
        let rate = 48_000;
        let left: Vec<f32> = (0..rate).map(|i| (0.00316 * (i as f64 * 0.05).sin()) as f32).collect();
        let b = AudioBuffer { sample_rate: rate, channels: vec![left] };
        assert_eq!(SilenceDetector::default().detect(&b).len(), 1);
        let strict = SilenceDetector { threshold_dbfs: -60.0, peak_threshold_dbfs: -55.0, ..SilenceDetector::default() };
        assert!(strict.detect(&b).is_empty());
    }

    #[test]
    fn padding_can_shrink_a_short_interval_away() {
        let b = buffer_with(&[(true, 1.0), (false, 0.35), (true, 1.0)], 48_000);
        let padded = SilenceDetector { padding_secs: 1.0, ..SilenceDetector::default() };
        assert!(padded.detect(&b).is_empty(), "over-shrunk intervals are dropped, not negative");
    }

    #[test]
    fn empty_and_rateless_buffers_yield_nothing() {
        assert!(SilenceDetector::default().detect(&AudioBuffer::default()).is_empty());
        let mut b = buffer_with(&[(false, 1.0)], 48_000);
        b.sample_rate = 0;
        assert!(SilenceDetector::default().detect(&b).is_empty());
    }
}
