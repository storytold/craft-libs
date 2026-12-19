//! Scene-cut detection on luma: a hard cut is a frame whose picture changes much more than its
//! neighbours changed. [`SceneCutDetector`] scores each frame against its predecessor with two
//! cheap measures — a 32-bin luma histogram distance and a mean absolute difference (MAD) — and
//! reports the frames that start a new scene. With `adaptive` on, the threshold rises above the
//! recent score mean plus three standard deviations, so a noisy-but-continuous shot does not
//! false-trigger while a real cut (several times the local change) still does.
//!
//! A slow fade scores low at every step and is correctly *not* a cut. The detector works on
//! packed 8-bit luma slices ([`LumaFrame`]) and adapts whole [`VideoFrame`]s.

use crate::frame::{ColorFamily, Samples, VideoFrame};
use std::fmt;

/// Detector errors.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// Frames disagree in size, or a frame has no usable luma plane.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(s) => write!(f, "invalid scene detection input: {s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for crate::VideoError {
    fn from(e: Error) -> Self {
        crate::VideoError::Malformed(format!("scene detection: {e}"))
    }
}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

/// One packed 8-bit luma frame: `data` is `width × height` samples, row-major, no padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LumaFrame<'a> {
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
    /// Packed luma samples.
    pub data: &'a [u8],
}

/// Scene-cut settings. `#[non_exhaustive]`: start from `SceneCutDetector::default()` and
/// assign the public fields to change settings.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneCutDetector {
    /// Base cut threshold on the combined score (`0..=1`): frames scoring above it (or above
    /// the adaptive threshold) start a scene.
    pub threshold: f64,
    /// Raise the threshold adaptively from recent scores (see the module docs).
    pub adaptive: bool,
    /// Fewest frames between two reported cuts; suppresses double-triggers on one transition.
    pub min_distance_frames: usize,
}

impl Default for SceneCutDetector {
    fn default() -> Self {
        Self { threshold: 0.35, adaptive: true, min_distance_frames: 2 }
    }
}

impl SceneCutDetector {
    /// Score of frame `i` against `i - 1` for every `i >= 1`, in order. Exposed so a caller can
    /// preview the scores and tune `threshold` before detecting.
    pub fn scores(&self, frames: &[LumaFrame<'_>]) -> Result<Vec<f64>> {
        let mut out = Vec::with_capacity(frames.len().saturating_sub(1));
        for w in frames.windows(2) {
            out.push(score_pair(&w[0], &w[1])?);
        }
        Ok(out)
    }

    /// Indices (into `frames`) where a new scene starts. Frame 0 is never reported.
    pub fn detect(&self, frames: &[LumaFrame<'_>]) -> Result<Vec<usize>> {
        let scores = self.scores(frames)?;
        Ok(self.cuts_from_scores(&scores))
    }

    /// Detect over decoded frames, adapting each one's luma plane to 8-bit packed form.
    /// Frames are packed and scored one at a time against their predecessor, so only the
    /// previous and current packed images are ever held, not copies of the whole sequence.
    pub fn detect_video_frames(&self, frames: &[VideoFrame]) -> Result<Vec<usize>> {
        let no_luma = || Error::Invalid("a frame has no usable luma plane".into());
        let mut scores = Vec::with_capacity(frames.len().saturating_sub(1));
        let mut prev: Option<(u32, u32, Vec<u8>)> = None;
        for frame in frames {
            let packed = luma_u8(frame).ok_or_else(no_luma)?;
            let current = LumaFrame { width: frame.width(), height: frame.height(), data: &packed };
            if let Some((width, height, data)) = &prev {
                let previous = LumaFrame { width: *width, height: *height, data };
                scores.push(score_pair(&previous, &current)?);
            }
            prev = Some((frame.width(), frame.height(), packed));
        }
        Ok(self.cuts_from_scores(&scores))
    }

    fn cuts_from_scores(&self, scores: &[f64]) -> Vec<usize> {
        let mut cuts = Vec::new();
        let mut recent: Vec<f64> = Vec::new();
        for (i, &score) in scores.iter().enumerate() {
            let frame = i + 1;
            let threshold = self.effective_threshold(&recent);
            let far_enough = cuts.last().is_none_or(|&last: &usize| frame - last >= self.min_distance_frames.max(1));
            if score > threshold && far_enough {
                cuts.push(frame);
                recent.clear();
            } else {
                recent.push(score);
                if recent.len() > 16 {
                    recent.remove(0);
                }
            }
        }
        cuts
    }

    fn effective_threshold(&self, recent: &[f64]) -> f64 {
        if !self.adaptive || recent.len() < 4 {
            return self.threshold;
        }
        let n = recent.len() as f64;
        let mean = recent.iter().sum::<f64>() / n;
        let variance = recent.iter().map(|s| (s - mean) * (s - mean)).sum::<f64>() / n;
        self.threshold.max(mean + 3.0 * variance.sqrt())
    }
}

fn score_pair(a: &LumaFrame<'_>, b: &LumaFrame<'_>) -> Result<f64> {
    if a.width == 0 || a.height == 0 {
        return invalid("frame has no pixels".to_string());
    }
    if (a.width, a.height) != (b.width, b.height) {
        return invalid(format!("frame sizes differ: {}x{} vs {}x{}", a.width, a.height, b.width, b.height));
    }
    let expected = (a.width as usize).checked_mul(a.height as usize).ok_or_else(|| Error::Invalid("frame size overflows".into()))?;
    if a.data.len() < expected || b.data.len() < expected {
        return invalid("luma buffer is shorter than the frame".to_string());
    }
    let (ha, hb) = (histogram(&a.data[..expected]), histogram(&b.data[..expected]));
    let total = expected as f64;
    // Cumulative (earth-mover) distance, not a bin-wise L1: a solid frame shifting one bin is a
    // small change, not a total histogram mismatch. The maximum possible value (all mass moving
    // from the first bin to the last) is 31 bin-steps.
    let (mut ca, mut cb, mut acc) = (0u32, 0u32, 0.0f64);
    for k in 0..31 {
        ca += ha[k];
        cb += hb[k];
        acc += (f64::from(ca) - f64::from(cb)).abs();
    }
    let hist_dist = acc / (total * 31.0);
    let mad: u64 = a.data[..expected].iter().zip(&b.data[..expected]).map(|(x, y)| u64::from(x.abs_diff(*y))).sum();
    let mad_norm = mad as f64 / (total * 255.0);
    Ok(0.6 * hist_dist + 0.4 * mad_norm)
}

fn histogram(data: &[u8]) -> [u32; 32] {
    let mut h = [0u32; 32];
    for &v in data {
        h[usize::from(v >> 3)] += 1;
    }
    h
}

/// Packed 8-bit luma of a decoded frame: plane 0 rescaled from its bit depth for YCbCr and
/// gray frames, and luma calculated from the three planes for RGB frames (whose plane 0 is
/// red, so using it alone would miss changes confined to green or blue). `None` when a
/// needed plane/stride cannot be walked.
fn luma_u8(frame: &VideoFrame) -> Option<Vec<u8>> {
    if frame.family() == ColorFamily::Rgb {
        return rgb_luma_u8(frame);
    }
    let plane = frame.plane(0)?;
    let mut out = Vec::with_capacity((plane.width() as usize).checked_mul(plane.height() as usize)?);
    for y in 0..plane.height() {
        out.extend(scaled_row(plane, y)?);
    }
    Some(out)
}

/// [`luma_u8`] for an RGB frame: BT.709 luma (`0.2126 R + 0.7152 G + 0.0722 B`, the same
/// coefficients the VP9 encoder's RGB conversion uses) of the planes rescaled to 8 bit.
fn rgb_luma_u8(frame: &VideoFrame) -> Option<Vec<u8>> {
    let (red, green, blue) = (frame.plane(0)?, frame.plane(1)?, frame.plane(2)?);
    let mut out = Vec::with_capacity((frame.width() as usize).checked_mul(frame.height() as usize)?);
    for y in 0..frame.height() {
        let (r, g, b) = (scaled_row(red, y)?, scaled_row(green, y)?, scaled_row(blue, y)?);
        if g.len() != r.len() || b.len() != r.len() {
            return None;
        }
        out.extend(
            r.iter()
                .zip(&g)
                .zip(&b)
                .map(|((&r, &g), &b)| ((2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b) + 5000) / 10000).min(255) as u8),
        );
    }
    Some(out)
}

/// Row `y` of a plane rescaled to 8 bit; `None` when the row cannot be walked.
fn scaled_row(plane: &crate::frame::Plane, y: u32) -> Option<Vec<u8>> {
    let depth = u32::from(plane.bit_depth());
    match plane.samples() {
        Samples::U8(_) => plane.row_u8(y).map(|row| row.iter().map(|&s| scale_sample(u32::from(s), depth)).collect()),
        Samples::U16(_) => plane.row_u16(y).map(|row| row.iter().map(|&s| scale_sample(u32::from(s), depth)).collect()),
    }
}

fn scale_sample(value: u32, bit_depth: u32) -> u8 {
    let scaled = match bit_depth {
        0..=8 => value << (8 - bit_depth),
        9..=16 => value >> (bit_depth - 8),
        _ => value,
    };
    scaled.min(255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{ColorFamily, Plane, Samples, Subsampling};

    fn solid(width: u32, height: u32, value: u8) -> Vec<u8> {
        vec![value; (width * height) as usize]
    }

    fn frames(values: &[u8]) -> Vec<Vec<u8>> {
        values.iter().map(|&v| solid(16, 16, v)).collect()
    }

    fn views<'a>(data: &'a [Vec<u8>]) -> Vec<LumaFrame<'a>> {
        data.iter().map(|d| LumaFrame { width: 16, height: 16, data: d }).collect()
    }

    fn video_frame(value: u8) -> VideoFrame {
        let plane = Plane::packed(16, 16, 8, Samples::U8(solid(16, 16, value))).unwrap();
        VideoFrame::new(16, 16, ColorFamily::Gray, Subsampling::S444, vec![plane], None).unwrap()
    }

    #[test]
    fn hard_cuts_are_found_and_static_frames_are_not() {
        let data = frames(&[40, 40, 40, 200, 200, 200, 90, 90]);
        let cuts = SceneCutDetector::default().detect(&views(&data)).unwrap();
        assert_eq!(cuts, vec![3, 6]);
        let scores = SceneCutDetector::default().scores(&views(&data)).unwrap();
        assert!(scores[2] > 0.5 && scores[0] < 0.05, "{scores:?}");
    }

    #[test]
    fn a_slow_fade_is_not_a_cut() {
        // 20 steps from black to white: each step moves only 5% of the range.
        let data: Vec<Vec<u8>> = (0..21u8).map(|i| solid(16, 16, i * 12)).collect();
        let cuts = SceneCutDetector::default().detect(&views(&data)).unwrap();
        assert!(cuts.is_empty(), "fade reported as cuts: {cuts:?}");
        // At the very same total change, one hard jump IS a cut.
        let hard = frames(&[0, 240]);
        assert_eq!(SceneCutDetector::default().detect(&views(&hard)).unwrap(), vec![1]);
    }

    #[test]
    fn min_distance_suppresses_double_triggers() {
        let data = frames(&[0, 255, 0, 255, 255]);
        let eager = SceneCutDetector { threshold: 0.3, adaptive: false, min_distance_frames: 1 };
        assert_eq!(eager.detect(&views(&data)).unwrap(), vec![1, 2, 3]);
        let calm = SceneCutDetector { min_distance_frames: 3, ..eager };
        assert_eq!(calm.detect(&views(&data)).unwrap(), vec![1]);
    }

    #[test]
    fn adaptive_threshold_tolerates_noisy_continuity() {
        // Alternating ±8 luma noise (score ~0.03-0.06) then a real cut to a new scene.
        let mut seq: Vec<u8> = (0..12).map(|i| if i % 2 == 0 { 100 } else { 116 }).collect();
        seq.extend([220, 220, 220]);
        let data = frames(&seq);
        let cuts = SceneCutDetector::default().detect(&views(&data)).unwrap();
        assert_eq!(cuts, vec![12], "{cuts:?}");
    }

    #[test]
    fn mismatched_and_short_frames_are_errors() {
        let a = solid(16, 16, 10);
        let b = solid(8, 8, 200);
        let views = vec![LumaFrame { width: 16, height: 16, data: &a }, LumaFrame { width: 8, height: 8, data: &b }];
        assert!(SceneCutDetector::default().detect(&views).is_err());
        let short = vec![1u8; 10];
        let views = vec![LumaFrame { width: 16, height: 16, data: &a }, LumaFrame { width: 16, height: 16, data: &short }];
        assert!(SceneCutDetector::default().detect(&views).is_err());
        assert!(SceneCutDetector::default().detect(&[]).unwrap().is_empty());
        assert!(SceneCutDetector::default().detect(&views[..1]).unwrap().is_empty());
    }

    #[test]
    fn video_frame_adapter_detects_the_same_cuts() {
        let frames: Vec<VideoFrame> = [60u8, 60, 190, 190].iter().map(|&v| video_frame(v)).collect();
        assert_eq!(SceneCutDetector::default().detect_video_frames(&frames).unwrap(), vec![2]);
    }

    fn rgb_frame(r: u8, g: u8, b: u8) -> VideoFrame {
        let planes = [r, g, b].iter().map(|&v| Plane::packed(16, 16, 8, Samples::U8(solid(16, 16, v))).unwrap()).collect();
        VideoFrame::new(16, 16, ColorFamily::Rgb, Subsampling::S444, planes, None).unwrap()
    }

    #[test]
    fn rgb_frames_are_scored_on_calculated_luma_not_the_red_plane() {
        // Black to bright green: the red plane is 0 in both frames, so scoring plane 0
        // would report no change at all; the green carries the cut.
        let frames = vec![rgb_frame(0, 0, 0), rgb_frame(0, 255, 0), rgb_frame(0, 255, 0)];
        assert_eq!(SceneCutDetector::default().detect_video_frames(&frames).unwrap(), vec![1]);
        // A change confined to blue (small luma weight) is still a change, not a cut.
        let frames = vec![rgb_frame(0, 0, 0), rgb_frame(0, 0, 255)];
        assert!(SceneCutDetector::default().detect_video_frames(&frames).unwrap().is_empty());
    }
}
