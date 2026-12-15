//! Picking the best frame for a cover thumbnail, and planning a short teaser clip.
//!
//! [`ThumbnailSelector`] scores luma frames by sharpness (Tenengard: mean squared Sobel gradient,
//! with the Laplacian variance reported alongside) and rejects unusable frames — near-black,
//! blown-out, or flat (no contrast) — then returns the sharpest usable frame, either over a whole
//! sequence or in a window around a marker. A blurred frame loses to a sharp one by orders of
//! magnitude on these measures, which is exactly the motion-blur/black-frame rejection a cover
//! picker needs.
//!
//! [`teaser_indices`] plans a short animated teaser (for example 3 s at 12 fps for a GIF/WebP):
//! it subsamples the source range to even steps, so the caller only has to encode the chosen
//! frames. Encoding itself stays with the caller's codec/container.

use crate::frame::{Samples, VideoFrame};

/// One packed 8-bit luma frame: `data` is `width × height` samples, row-major.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LumaFrame<'a> {
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
    /// Packed luma samples.
    pub data: &'a [u8],
}

/// How one frame scored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameScore {
    /// Mean luma (`0..=255`).
    pub mean: f64,
    /// Luma standard deviation (contrast).
    pub stddev: f64,
    /// Tenengard sharpness: mean squared Sobel gradient magnitude. Higher is sharper.
    pub tenengard: f64,
    /// Variance of the Laplacian response; a second sharpness view (higher is sharper).
    pub laplacian_variance: f64,
    /// Fraction of pixels clipped at black (0) or white (255).
    pub clipped_fraction: f64,
    /// Whether the frame passes the selector's usability gates.
    pub usable: bool,
}

/// The chosen thumbnail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbnailChoice {
    /// Index into the input frame slice.
    pub index: usize,
    /// Its score.
    pub score: FrameScore,
}

/// Selector settings (the usability gates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbnailSelector {
    /// Reject frames whose mean luma is at or below this (near-black).
    pub min_mean: f64,
    /// Reject frames whose mean luma is at or above this (blown out).
    pub max_mean: f64,
    /// Reject frames with contrast (stddev) below this (flat/blurred-to-uniform).
    pub min_stddev: f64,
    /// Reject frames with more than this fraction of pixels clipped at 0/255.
    pub max_clipped_fraction: f64,
}

impl Default for ThumbnailSelector {
    fn default() -> Self {
        Self { min_mean: 8.0, max_mean: 247.0, min_stddev: 1.0, max_clipped_fraction: 0.5 }
    }
}

impl ThumbnailSelector {
    /// Score one frame against the usability gates.
    pub fn score(&self, frame: &LumaFrame<'_>) -> FrameScore {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let expected = w.saturating_mul(h);
        let data = &frame.data[..expected.min(frame.data.len())];
        if data.is_empty() || w < 3 || h < 3 {
            return FrameScore { mean: 0.0, stddev: 0.0, tenengard: 0.0, laplacian_variance: 0.0, clipped_fraction: 1.0, usable: false };
        }
        let n = data.len() as f64;
        let mean = data.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
        let variance = data.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / n;
        let clipped = data.iter().filter(|&&v| v == 0 || v == 255).count() as f64 / n;
        let (tenengard, lap_var) = sharpness(data, w, h);
        let stddev = variance.sqrt();
        let usable = mean > self.min_mean && mean < self.max_mean && stddev >= self.min_stddev && clipped <= self.max_clipped_fraction;
        FrameScore { mean, stddev, tenengard, laplacian_variance: lap_var, clipped_fraction: clipped, usable }
    }

    /// The sharpest usable frame, or `None` when every frame is rejected (all black/flat).
    pub fn select_best(&self, frames: &[LumaFrame<'_>]) -> Option<ThumbnailChoice> {
        self.best_in(frames, 0, frames.len())
    }

    /// The sharpest usable frame within `window` frames either side of `center` (clamped to the
    /// slice). `None` when that window holds no usable frame.
    pub fn select_near(&self, frames: &[LumaFrame<'_>], center: usize, window: usize) -> Option<ThumbnailChoice> {
        if frames.is_empty() {
            return None;
        }
        let center = center.min(frames.len() - 1);
        let lo = center.saturating_sub(window);
        let hi = center.saturating_add(window).saturating_add(1).min(frames.len());
        self.best_in(frames, lo, hi)
    }

    /// [`select_best`](Self::select_best) over decoded frames.
    pub fn select_best_video_frames(&self, frames: &[VideoFrame]) -> Option<ThumbnailChoice> {
        let packed: Vec<Vec<u8>> = frames.iter().map(luma_u8).collect::<Option<Vec<_>>>()?;
        let views: Vec<LumaFrame<'_>> =
            frames.iter().zip(&packed).map(|(f, d)| LumaFrame { width: f.width(), height: f.height(), data: d }).collect();
        self.select_best(&views)
    }

    fn best_in(&self, frames: &[LumaFrame<'_>], lo: usize, hi: usize) -> Option<ThumbnailChoice> {
        let mut best: Option<ThumbnailChoice> = None;
        for (offset, frame) in frames.get(lo..hi)?.iter().enumerate() {
            let score = self.score(frame);
            if !score.usable {
                continue;
            }
            let better = best.is_none_or(|b: ThumbnailChoice| score.tenengard > b.score.tenengard);
            if better {
                best = Some(ThumbnailChoice { index: lo + offset, score });
            }
        }
        best
    }
}

fn sharpness(data: &[u8], w: usize, h: usize) -> (f64, f64) {
    // Sobel gradient energy (Tenengard) and Laplacian variance over the interior.
    let at = |x: usize, y: usize| -> f64 { f64::from(data[y * w + x]) };
    let (mut grad_sum, mut grad_count) = (0.0f64, 0u64);
    let mut lap: Vec<f64> = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let gx = -at(x - 1, y - 1) - 2.0 * at(x - 1, y) - at(x - 1, y + 1) + at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1);
            let gy = -at(x - 1, y - 1) - 2.0 * at(x, y - 1) - at(x + 1, y - 1) + at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1);
            grad_sum += gx * gx + gy * gy;
            grad_count += 1;
            lap.push(at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4.0 * at(x, y));
        }
    }
    let tenengard = if grad_count > 0 { grad_sum / grad_count as f64 } else { 0.0 };
    let lap_var = if lap.is_empty() {
        0.0
    } else {
        let m = lap.iter().sum::<f64>() / lap.len() as f64;
        lap.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / lap.len() as f64
    };
    (tenengard, lap_var)
}

/// Frame indices for a teaser clip: frames from `[start, end)` subsampled to about `target_fps`
/// for `duration_secs` seconds of output. The first frame of the range is always included; a
/// zero/negative rate or duration yields an empty plan.
pub fn teaser_indices(start: usize, end: usize, source_fps: f64, duration_secs: f64, target_fps: f64) -> Vec<usize> {
    let positive = |v: f64| v.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater);
    if end <= start || !positive(source_fps) || !positive(target_fps) || !positive(duration_secs) {
        return Vec::new();
    }
    let step = (source_fps / target_fps).max(1.0);
    let count = (duration_secs * target_fps).ceil() as u64;
    let mut out = Vec::new();
    let mut k = 0u64;
    while k < count {
        let frame = start + (k as f64 * step).floor() as usize;
        if frame >= end {
            break;
        }
        if out.last() != Some(&frame) {
            out.push(frame);
        }
        k += 1;
    }
    out
}

/// Packed 8-bit luma of a decoded frame (plane 0, rescaled from its bit depth).
fn luma_u8(frame: &VideoFrame) -> Option<Vec<u8>> {
    let plane = frame.plane(0)?;
    let depth = u32::from(plane.bit_depth());
    let mut out = Vec::with_capacity((plane.width() as usize).checked_mul(plane.height() as usize)?);
    for y in 0..plane.height() {
        match plane.samples() {
            Samples::U8(_) => out.extend(plane.row_u8(y)?.iter().map(|&s| scale_sample(u32::from(s), depth))),
            Samples::U16(_) => out.extend(plane.row_u16(y)?.iter().map(|&s| scale_sample(u32::from(s), depth))),
        }
    }
    Some(out)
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

    const W: u32 = 32;
    const H: u32 = 32;

    fn checker(cell: u32, blurred: bool) -> Vec<u8> {
        let sharp: Vec<u8> = (0..W * H)
            .map(|i| {
                let (x, y) = (i % W, i / W);
                if (x / cell + y / cell).is_multiple_of(2) { 40 } else { 200 }
            })
            .collect();
        if !blurred {
            return sharp;
        }
        // 2x2 box blur, repeated: edges melt, mean/contrast stay similar.
        let mut cur = sharp;
        for _ in 0..10 {
            let mut next = cur.clone();
            for y in 1..H - 1 {
                for x in 1..W - 1 {
                    let i = (y * W + x) as usize;
                    next[i] = ((cur[i - 1] as u16 + cur[i + 1] as u16 + cur[i - W as usize] as u16 + cur[i + W as usize] as u16 + cur[i] as u16 * 2)
                        / 6) as u8;
                }
            }
            cur = next;
        }
        cur
    }

    fn view(data: &[u8]) -> LumaFrame<'_> {
        LumaFrame { width: W, height: H, data }
    }

    fn video_frame(data: Vec<u8>) -> VideoFrame {
        VideoFrame::new(W, H, ColorFamily::Gray, Subsampling::S444, vec![Plane::packed(W, H, 8, Samples::U8(data)).unwrap()], None).unwrap()
    }

    #[test]
    fn sharp_beats_blurred_at_similar_brightness() {
        let sharp = checker(4, false);
        let blurred = checker(4, true);
        let sel = ThumbnailSelector::default();
        let (ss, bs) = (sel.score(&view(&sharp)), sel.score(&view(&blurred)));
        assert!(ss.usable && bs.usable, "{ss:?} {bs:?}");
        assert!(ss.tenengard > bs.tenengard * 4.0, "sharp {} blurred {}", ss.tenengard, bs.tenengard);
        let frames = [view(&blurred), view(&sharp)];
        assert_eq!(sel.select_best(&frames).unwrap().index, 1);
    }

    #[test]
    fn black_and_blown_frames_are_rejected() {
        let sel = ThumbnailSelector::default();
        let black = vec![0u8; (W * H) as usize];
        let white = vec![255u8; (W * H) as usize];
        let flat = vec![128u8; (W * H) as usize];
        assert!(!sel.score(&view(&black)).usable);
        assert!(!sel.score(&view(&white)).usable);
        assert!(!sel.score(&view(&flat)).usable, "flat mid-gray has no detail to pick");
        let good = checker(4, false);
        let frames = [view(&black), view(&white), view(&good)];
        assert_eq!(sel.select_best(&frames).unwrap().index, 2);
        let frames = [view(&black), view(&white)];
        assert!(sel.select_best(&frames).is_none());
        assert!(sel.select_best(&[]).is_none());
    }

    #[test]
    fn window_around_a_marker_limits_the_search() {
        let sharp = checker(4, false);
        let blurred = checker(4, true);
        let data = [blurred.clone(), blurred.clone(), sharp.clone(), blurred.clone(), blurred];
        let frames: Vec<LumaFrame<'_>> = data.iter().map(|d| view(d)).collect();
        let sel = ThumbnailSelector::default();
        assert_eq!(sel.select_best(&frames).unwrap().index, 2);
        // A window that excludes index 2 still returns the (blurred but usable) frames inside it.
        let near = sel.select_near(&frames, 0, 1).unwrap();
        assert!(near.index <= 1, "{near:?}");
        // A window clamped at the edges does not panic or wrap.
        assert!(sel.select_near(&frames, 99, 3).is_some());
        assert!(sel.select_near(&[], 0, 5).is_none());
    }

    #[test]
    fn teaser_subsamples_to_the_target_rate() {
        // 50 fps source, 3 s teaser at 10 fps -> 30 frames, every 5th source frame.
        let idx = teaser_indices(100, 10_000, 50.0, 3.0, 10.0);
        assert_eq!(idx.len(), 30);
        assert_eq!(idx[0], 100);
        assert_eq!(idx[1], 105);
        assert_eq!(*idx.last().unwrap(), 100 + 29 * 5);
        // NTSC-ish 29.97 -> 12 fps over 3 s: 36 frames, steps of 2 or 3.
        let idx = teaser_indices(0, 100_000, 29.97, 3.0, 12.0);
        assert_eq!(idx.len(), 36);
        assert!(idx.windows(2).all(|w| w[1] - w[0] == 2 || w[1] - w[0] == 3), "{idx:?}");
        // A range shorter than the teaser just ends.
        let idx = teaser_indices(7, 20, 25.0, 3.0, 12.0);
        assert!(idx.iter().all(|&i| (7..20).contains(&i)));
        // Degenerate inputs plan nothing.
        assert!(teaser_indices(0, 100, 0.0, 3.0, 12.0).is_empty());
        assert!(teaser_indices(0, 100, 25.0, 0.0, 12.0).is_empty());
        assert!(teaser_indices(50, 50, 25.0, 3.0, 12.0).is_empty());
    }

    #[test]
    fn video_frame_adapter_picks_the_sharp_frame() {
        let frames = vec![video_frame(checker(4, true)), video_frame(checker(4, false))];
        assert_eq!(ThumbnailSelector::default().select_best_video_frames(&frames).unwrap().index, 1);
    }
}
