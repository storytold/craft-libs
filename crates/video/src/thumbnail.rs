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

use crate::frame::{ColorFamily, Plane, Samples, VideoFrame};

/// One packed 8-bit luma frame: `data` is `width × height` samples, row-major.
///
/// `#[non_exhaustive]`: build it with [`LumaFrame::new`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LumaFrame<'a> {
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
    /// Packed luma samples.
    pub data: &'a [u8],
}

impl<'a> LumaFrame<'a> {
    /// A luma view of `width × height` row-major samples in `data`.
    pub fn new(width: u32, height: u32, data: &'a [u8]) -> Self {
        Self { width, height, data }
    }
}

/// How one frame scored.
#[non_exhaustive]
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
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbnailChoice {
    /// Index into the input frame slice.
    pub index: usize,
    /// Its score.
    pub score: FrameScore,
}

/// Selector settings (the usability gates).
///
/// `#[non_exhaustive]`: start from `ThumbnailSelector::default()` and assign fields.
#[non_exhaustive]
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
        // Reject incomplete buffers: scoring indexes the whole claimed frame, so a short
        // buffer is unusable rather than a partial frame (trailing samples are ignored).
        let Some(expected) = w.checked_mul(h) else {
            return FrameScore { mean: 0.0, stddev: 0.0, tenengard: 0.0, laplacian_variance: 0.0, clipped_fraction: 1.0, usable: false };
        };
        if w < 3 || h < 3 || frame.data.len() < expected {
            return FrameScore { mean: 0.0, stddev: 0.0, tenengard: 0.0, laplacian_variance: 0.0, clipped_fraction: 1.0, usable: false };
        }
        let data = &frame.data[..expected];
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
    ///
    /// Converts and scores one frame at a time, retaining only the best score, so peak extra
    /// memory is one frame's luma rather than every frame's. A frame that cannot be converted
    /// fails the whole selection (`None`), as before.
    pub fn select_best_video_frames(&self, frames: &[VideoFrame]) -> Option<ThumbnailChoice> {
        let mut best: Option<ThumbnailChoice> = None;
        for (index, frame) in frames.iter().enumerate() {
            let packed = luma_u8(frame)?;
            let score = self.score(&LumaFrame { width: frame.width(), height: frame.height(), data: &packed });
            if !score.usable {
                continue;
            }
            let better = best.is_none_or(|b: ThumbnailChoice| score.tenengard > b.score.tenengard);
            if better {
                best = Some(ThumbnailChoice { index, score });
            }
        }
        best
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
    // Laplacian population variance accumulated online (Welford), no per-pixel storage.
    let (mut lap_count, mut lap_mean, mut lap_m2) = (0u64, 0.0f64, 0.0f64);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let gx = -at(x - 1, y - 1) - 2.0 * at(x - 1, y) - at(x - 1, y + 1) + at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1);
            let gy = -at(x - 1, y - 1) - 2.0 * at(x, y - 1) - at(x + 1, y - 1) + at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1);
            grad_sum += gx * gx + gy * gy;
            grad_count += 1;
            let lap_resp = at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4.0 * at(x, y);
            lap_count += 1;
            let delta = lap_resp - lap_mean;
            lap_mean += delta / lap_count as f64;
            lap_m2 += delta * (lap_resp - lap_mean);
        }
    }
    let tenengard = if grad_count > 0 { grad_sum / grad_count as f64 } else { 0.0 };
    let lap_var = if lap_count > 0 { lap_m2 / lap_count as f64 } else { 0.0 };
    (tenengard, lap_var)
}

/// Frame indices for a teaser clip: frames from `[start, end)` subsampled to about `target_fps`
/// for `duration_secs` seconds of output. The frame count is rounded up and is never zero for a
/// positive duration, so the first frame of the range is always included even when the duration
/// is shorter than one output frame; a zero/negative/non-finite rate or duration yields an empty
/// plan, and planning stops rather than overflowing when the range runs to the top of the index
/// space.
pub fn teaser_indices(start: usize, end: usize, source_fps: f64, duration_secs: f64, target_fps: f64) -> Vec<usize> {
    // Non-finite rates/durations cannot form a plan: an infinite step would saturate the
    // offset to `usize::MAX` and overflow the range guard below.
    let positive_finite = |v: f64| v.is_finite() && v > 0.0;
    if end <= start || !positive_finite(source_fps) || !positive_finite(target_fps) || !positive_finite(duration_secs) {
        return Vec::new();
    }
    let step = (source_fps / target_fps).max(1.0);
    // At least one frame: the product can round to zero when both factors are tiny, and the
    // duration is already known to be positive, so the documented first frame must survive.
    let count = ((duration_secs * target_fps).ceil() as u64).max(1);
    let mut out = Vec::new();
    let mut k = 0u64;
    while k < count {
        let offset = (k as f64 * step).floor() as usize;
        let Some(frame) = start.checked_add(offset) else { break };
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

/// Packed 8-bit luma of a decoded frame, rescaled from its bit depth. For RGB frames
/// plane 0 is red, not luma, so luma is computed from all three planes (Rec.709 integer
/// coefficients, full range); for Gray and YCbCr frames plane 0 already is luma.
fn luma_u8(frame: &VideoFrame) -> Option<Vec<u8>> {
    if frame.family() == ColorFamily::Rgb {
        let r = plane_u8(frame.plane(0)?)?;
        let g = plane_u8(frame.plane(1)?)?;
        let b = plane_u8(frame.plane(2)?)?;
        if g.len() != r.len() || b.len() != r.len() {
            return None;
        }
        return Some(
            r.iter()
                .zip(&g)
                .zip(&b)
                .map(|((&r, &g), &b)| ((2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b) + 5000) / 10000) as u8)
                .collect(),
        );
    }
    plane_u8(frame.plane(0)?)
}

fn plane_u8(plane: &Plane) -> Option<Vec<u8>> {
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
    // Sub-8-bit depths normalize against their own maximum so white maps to 255 (a plain
    // left shift would map depth-1 white to 128 and skew the clipped-pixel gate).
    let scaled = match bit_depth {
        1..=7 => {
            let max = (1u32 << bit_depth) - 1;
            (value.min(max) * 255 + max / 2) / max
        }
        8 => value.min(255),
        9..=16 => value >> (bit_depth - 8),
        _ => value.min(255),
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

    #[test]
    fn incomplete_luma_buffers_are_unusable_not_a_panic() {
        let sel = ThumbnailSelector::default();
        let short = LumaFrame { width: 3, height: 3, data: &[128] };
        assert!(!sel.score(&short).usable);
        let huge = LumaFrame { width: u32::MAX, height: u32::MAX, data: &[128; 9] };
        assert!(!sel.score(&huge).usable, "unrepresentable area is rejected, not wrapped");
        // Trailing samples beyond width*height are still ignored.
        let mut padded = checker(4, false);
        padded.extend([0u8; 8]);
        assert!(sel.score(&view(&padded)).usable);
    }

    #[test]
    fn rgb_frames_score_on_computed_luma_not_the_red_plane() {
        // Detail lives only in green: plane 0 (red) is flat zero.
        let green: Vec<u8> = (0..W * H)
            .map(|i| {
                let (x, y) = (i % W, i / W);
                if (x / 4 + y / 4).is_multiple_of(2) { 40 } else { 200 }
            })
            .collect();
        let zeros = vec![0u8; (W * H) as usize];
        let mk = |data: Vec<u8>| Plane::packed(W, H, 8, Samples::U8(data)).unwrap();
        let frame = VideoFrame::new(W, H, ColorFamily::Rgb, Subsampling::S444, vec![mk(zeros.clone()), mk(green), mk(zeros)], None).unwrap();
        let choice = ThumbnailSelector::default().select_best_video_frames(std::slice::from_ref(&frame));
        assert!(choice.is_some_and(|c| c.index == 0 && c.score.usable), "green detail is usable luma");
    }

    #[test]
    fn sub_8bit_white_maps_to_255_for_the_clipping_gate() {
        // Depth-1 checkerboard of 0/1: normalized white is clipped, so every pixel is
        // clipped and the frame is rejected like its depth-8 0/255 equivalent.
        let data: Vec<u8> = (0..W * H)
            .map(|i| {
                let (x, y) = (i % W, i / W);
                if (x / 4 + y / 4).is_multiple_of(2) { 0 } else { 1 }
            })
            .collect();
        let frame =
            VideoFrame::new(W, H, ColorFamily::Gray, Subsampling::S444, vec![Plane::packed(W, H, 1, Samples::U8(data)).unwrap()], None).unwrap();
        assert!(ThumbnailSelector::default().select_best_video_frames(std::slice::from_ref(&frame)).is_none());
    }

    #[test]
    fn teaser_stops_instead_of_overflowing_at_the_top_of_the_range() {
        let idx = teaser_indices(usize::MAX - 1, usize::MAX, 50.0, 3.0, 10.0);
        assert_eq!(idx, vec![usize::MAX - 1]);
        assert!(teaser_indices(0, 100, f64::INFINITY, 3.0, 12.0).is_empty());
        assert!(teaser_indices(0, 100, 25.0, f64::INFINITY, 12.0).is_empty());
        assert!(teaser_indices(0, 100, 25.0, 3.0, f64::NAN).is_empty());
    }

    #[test]
    fn teaser_keeps_the_first_frame_when_the_duration_is_under_one_frame() {
        // 0.01 s at 12 fps is 0.12 frames: a count truncated from the product would plan
        // nothing, but the documented guarantee is that the first frame is always included.
        assert_eq!(teaser_indices(5, 100, 25.0, 0.01, 12.0), vec![5]);
        // Even a product that underflows to zero still plans the first frame.
        assert_eq!(teaser_indices(5, 100, 25.0, f64::MIN_POSITIVE, f64::MIN_POSITIVE), vec![5]);
    }
}
