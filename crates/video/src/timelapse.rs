//! Timelapse finishing: luma deflicker and motion-tracked auto-reframe.
//!
//! [`Deflicker`] evens out frame-to-frame brightness flicker in a timelapse or sped-up capture:
//! a sliding-window mean of the per-frame luma means gives the *intended* brightness at each
//! frame, and each frame gets the clamped gain that moves it there — clamped so a genuinely
//! bright frame is never crushed and a dark one never blows out.
//!
//! [`AutoReframer`] computes a smoothed crop window for a new target aspect (16:9 → 9:16, 1:1,
//! 4:5, …): the centre of motion between consecutive frames (block-wise SAD centroid) is tracked
//! with an exponential moving average and a deadzone, so the crop follows the action without
//! jittering when it stands still. Output is one [`CropPosition`] per frame; cropping the pixels
//! is left to the caller's pipeline.

use crate::frame::{Plane, Samples, VideoFrame};
use std::fmt;

/// Packed 8-bit luma frame: `data` is `width × height` samples, row-major.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LumaFrame<'a> {
    /// Picture width in pixels.
    pub width: u32,
    /// Picture height in pixels.
    pub height: u32,
    /// Packed luma samples.
    pub data: &'a [u8],
}

/// Timelapse/autoframe errors.
#[derive(Debug)]
pub enum Error {
    /// Frame sizes disagree, a frame is unusable, or a setting is out of range.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(s) => write!(f, "invalid timelapse input: {s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for crate::VideoError {
    fn from(e: Error) -> Self {
        crate::VideoError::Malformed(format!("timelapse: {e}"))
    }
}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

// --------------------------------------------------------------------------- deflicker

/// Luma deflicker settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deflicker {
    /// Sliding-window length in frames over which the intended brightness is averaged.
    pub window_frames: usize,
    /// Largest gain (and reciprocal cut) a single frame may receive.
    pub max_gain: f64,
}

impl Default for Deflicker {
    fn default() -> Self {
        Self { window_frames: 15, max_gain: 2.0 }
    }
}

impl Deflicker {
    /// Per-frame gains from measured mean lumas: `gain[i] = clamp(smoothed[i] / mean[i])`.
    /// A zero mean (black frame) gets unity gain — there is nothing to recover.
    pub fn gains(&self, mean_lumas: &[f64]) -> Vec<f64> {
        let n = mean_lumas.len();
        let half = (self.window_frames.max(1) / 2) as i64;
        let max_gain = if self.max_gain > 1.0 { self.max_gain } else { 1.0 };
        (0..n)
            .map(|i| {
                let lo = (i as i64 - half).max(0) as usize;
                let hi = (i as i64 + half + 1).max(0).min(n as i64) as usize;
                let smoothed: f64 = mean_lumas[lo..hi].iter().sum::<f64>() / (hi - lo).max(1) as f64;
                let mean = mean_lumas[i];
                if mean > 0.0 && smoothed > 0.0 && mean.is_finite() && smoothed.is_finite() {
                    (smoothed / mean).clamp(1.0 / max_gain, max_gain)
                } else {
                    1.0
                }
            })
            .collect()
    }

    /// Deflicker a whole sequence of luma frames in place (gains from their measured means).
    pub fn deflicker_luma(&self, frames: &mut [Vec<u8>]) -> Vec<f64> {
        let means: Vec<f64> = frames.iter().map(|f| mean_of(f)).collect();
        let gains = self.gains(&means);
        for (frame, &gain) in frames.iter_mut().zip(&gains) {
            apply_gain_luma(frame, gain);
        }
        gains
    }

    /// A copy of `frame` with its luma plane scaled by `gain` (saturating, bit-depth aware).
    /// Chroma/alpha planes and all frame metadata are carried over unchanged.
    pub fn scaled_frame(&self, frame: &VideoFrame, gain: f64) -> Result<VideoFrame> {
        let plane = frame.plane(0).ok_or_else(|| Error::Invalid("frame has no luma plane".into()))?;
        let depth = u32::from(plane.bit_depth());
        let max_val: u32 = if depth >= 32 { u32::MAX } else { (1u32 << depth) - 1 };
        let scale =
            |v: u32| -> u32 { if gain.is_finite() && gain > 0.0 { ((v as f64 * gain).round() as u64).min(u64::from(max_val)) as u32 } else { v } };
        let mut scaled: Vec<u32> = Vec::with_capacity((plane.width() * plane.height()) as usize);
        for y in 0..plane.height() {
            match plane.samples() {
                Samples::U8(_) => {
                    scaled.extend(plane.row_u8(y).ok_or_else(|| Error::Invalid("luma row out of range".into()))?.iter().map(|&s| scale(u32::from(s))))
                }
                Samples::U16(_) => scaled
                    .extend(plane.row_u16(y).ok_or_else(|| Error::Invalid("luma row out of range".into()))?.iter().map(|&s| scale(u32::from(s)))),
            }
        }
        let samples = match plane.samples() {
            Samples::U8(_) => Samples::U8(scaled.iter().map(|&v| (v.min(255)) as u8).collect()),
            Samples::U16(_) => Samples::U16(scaled.iter().map(|&v| v.min(65535) as u16).collect()),
        };
        let new_plane = Plane::new(plane.width(), plane.height(), plane.width() as usize, plane.bit_depth(), samples)
            .map_err(|e| Error::Invalid(format!("scaled luma plane: {e}")))?;
        let mut planes = frame.planes().to_vec();
        if let Some(first) = planes.first_mut() {
            *first = new_plane;
        }
        let mut out = VideoFrame::new(frame.width(), frame.height(), frame.family(), frame.subsampling(), planes, frame.alpha().cloned())
            .map_err(|e| Error::Invalid(format!("scaled frame: {e}")))?;
        out.color = frame.color;
        out.pts = frame.pts;
        out.sar = frame.sar;
        out.field_order = frame.field_order;
        out.draft = frame.draft;
        Ok(out)
    }
}

fn mean_of(data: &[u8]) -> f64 {
    if data.is_empty() { 0.0 } else { data.iter().map(|&v| f64::from(v)).sum::<f64>() / data.len() as f64 }
}

fn apply_gain_luma(data: &mut [u8], gain: f64) {
    if !gain.is_finite() || gain <= 0.0 {
        return;
    }
    for v in data.iter_mut() {
        *v = (f64::from(*v) * gain).round().min(255.0) as u8;
    }
}

// --------------------------------------------------------------------------- auto-reframe

/// One frame's crop window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropPosition {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Crop width in pixels.
    pub width: u32,
    /// Crop height in pixels.
    pub height: u32,
}

/// Auto-reframe settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoReframer {
    /// Target aspect ratio as `(width, height)` parts, e.g. `(9, 16)`.
    pub target_ratio: (u32, u32),
    /// EMA weight for new motion centres (`0..=1`); smaller is smoother/slower.
    pub smoothing: f64,
    /// Deadzone in pixels: the tracked centre does not move for offsets below this.
    pub deadzone_px: f64,
    /// Motion-grid columns for the block-SAD centroid.
    pub block_cols: u32,
    /// Motion-grid rows for the block-SAD centroid.
    pub block_rows: u32,
}

impl Default for AutoReframer {
    fn default() -> Self {
        Self { target_ratio: (9, 16), smoothing: 0.25, deadzone_px: 2.0, block_cols: 8, block_rows: 8 }
    }
}

impl AutoReframer {
    /// Crop window size fitting `target_ratio` inside a `width × height` frame (largest fit).
    pub fn crop_size(&self, width: u32, height: u32) -> Result<(u32, u32)> {
        let (rw, rh) = (self.target_ratio.0.max(1), self.target_ratio.1.max(1));
        if width == 0 || height == 0 {
            return invalid("frame has no pixels".to_string());
        }
        // Compare width/rw vs height/rh in integers to pick the limiting dimension.
        let by_width_h = (u64::from(width) * u64::from(rh) / u64::from(rw)).max(1);
        if by_width_h <= u64::from(height) {
            Ok((width, by_width_h.min(u64::from(height)) as u32))
        } else {
            let w = (u64::from(height) * u64::from(rw) / u64::from(rh)).max(1);
            Ok((w.min(u64::from(width)) as u32, height))
        }
    }

    /// One smoothed crop position per frame, tracking the motion centroid.
    pub fn track(&self, frames: &[LumaFrame<'_>]) -> Result<Vec<CropPosition>> {
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        let (w, h) = (frames[0].width, frames[0].height);
        for f in frames {
            if (f.width, f.height) != (w, h) {
                return invalid(format!("frame sizes differ: {}x{} vs {w}x{h}", f.width, f.height));
            }
            if f.data.len() < (w * h) as usize {
                return invalid("luma buffer is shorter than the frame".to_string());
            }
        }
        let (crop_w, crop_h) = self.crop_size(w, h)?;
        let alpha = self.smoothing.clamp(0.0, 1.0);
        let mut center = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let mut out = Vec::with_capacity(frames.len());
        for i in 0..frames.len() {
            if i > 0
                && let Some((mx, my)) = motion_centroid(&frames[i - 1], &frames[i], self.block_cols.max(1), self.block_rows.max(1))
            {
                center = step_center(center, (mx, my), alpha, self.deadzone_px.max(0.0));
            }
            out.push(clamp_crop(center, w, h, crop_w, crop_h));
        }
        Ok(out)
    }

    /// [`track`](Self::track) over decoded frames.
    pub fn track_video_frames(&self, frames: &[VideoFrame]) -> Result<Vec<CropPosition>> {
        let packed: Vec<Vec<u8>> =
            frames.iter().map(packed_luma_u8).collect::<Option<Vec<_>>>().ok_or_else(|| Error::Invalid("a frame has no usable luma plane".into()))?;
        let views: Vec<LumaFrame<'_>> =
            frames.iter().zip(&packed).map(|(f, d)| LumaFrame { width: f.width(), height: f.height(), data: d }).collect();
        self.track(&views)
    }
}

fn step_center(center: (f64, f64), target: (f64, f64), alpha: f64, deadzone: f64) -> (f64, f64) {
    let step = |cur: f64, dst: f64| {
        if (dst - cur).abs() < deadzone { cur } else { cur + alpha * (dst - cur) }
    };
    (step(center.0, target.0), step(center.1, target.1))
}

fn clamp_crop(center: (f64, f64), w: u32, h: u32, crop_w: u32, crop_h: u32) -> CropPosition {
    let max_x = w.saturating_sub(crop_w) as f64;
    let max_y = h.saturating_sub(crop_h) as f64;
    let x = (center.0 - f64::from(crop_w) / 2.0).clamp(0.0, max_x.max(0.0)).round() as u32;
    let y = (center.1 - f64::from(crop_h) / 2.0).clamp(0.0, max_y.max(0.0)).round() as u32;
    CropPosition { x, y, width: crop_w, height: crop_h }
}

/// Weighted centroid of per-block absolute differences between two frames; `None` when nothing
/// moved (total weight zero), so the tracker holds position.
fn motion_centroid(a: &LumaFrame<'_>, b: &LumaFrame<'_>, cols: u32, rows: u32) -> Option<(f64, f64)> {
    let (w, h) = (a.width.max(1), a.height.max(1));
    let (mut sx, mut sy, mut total) = (0.0f64, 0.0f64, 0.0f64);
    for by in 0..rows {
        for bx in 0..cols {
            let x0 = (u64::from(bx) * u64::from(w) / u64::from(cols)) as u32;
            let x1 = ((u64::from(bx + 1) * u64::from(w) / u64::from(cols)) as u32).max(x0 + 1).min(w);
            let y0 = (u64::from(by) * u64::from(h) / u64::from(rows)) as u32;
            let y1 = ((u64::from(by + 1) * u64::from(h) / u64::from(rows)) as u32).max(y0 + 1).min(h);
            let mut sum = 0u64;
            let mut count = 0u64;
            for y in y0..y1 {
                let row = y as usize * w as usize;
                for x in x0..x1 {
                    let i = row + x as usize;
                    sum += u64::from(a.data[i].abs_diff(b.data[i]));
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            let weight = sum as f64 / count as f64;
            if weight <= 0.0 {
                continue;
            }
            sx += weight * (f64::from(x0 + x1) / 2.0);
            sy += weight * (f64::from(y0 + y1) / 2.0);
            total += weight;
        }
    }
    if total <= 0.0 { None } else { Some((sx / total, sy / total)) }
}

fn packed_luma_u8(frame: &VideoFrame) -> Option<Vec<u8>> {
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
    use crate::frame::{ColorFamily, Subsampling};

    #[test]
    fn deflicker_gains_cancel_alternating_flicker() {
        // Intended brightness 110, frames flickering ±10 around it.
        let means: Vec<f64> = (0..30).map(|i| if i % 2 == 0 { 100.0 } else { 120.0 }).collect();
        let gains = Deflicker::default().gains(&means);
        let corrected: Vec<f64> = means.iter().zip(&gains).map(|(m, g)| m * g).collect();
        let spread = |v: &[f64]| v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min);
        assert!(spread(&corrected) < spread(&means) * 0.3, "{corrected:?}");
        assert!(corrected.iter().all(|&v| (v - 110.0).abs() < 3.0), "{corrected:?}");
    }

    #[test]
    fn deflicker_gain_is_clamped_and_black_stays_black() {
        let d = Deflicker { window_frames: 5, max_gain: 2.0 };
        // A flash frame at 250 among 100s: gain cut clamped to 1/2.
        let means = vec![100.0, 100.0, 250.0, 100.0, 100.0];
        let gains = d.gains(&means);
        assert!(gains[2] >= 0.5, "{}", gains[2]);
        assert!(gains.iter().all(|&g| (0.5..=2.0).contains(&g)), "{gains:?}");
        assert_eq!(d.gains(&[0.0, 100.0])[0], 1.0);
        assert!(d.gains(&[]).is_empty());
    }

    #[test]
    fn deflicker_luma_round_trip_evens_out() {
        let mut frames: Vec<Vec<u8>> = (0..20).map(|i| vec![if i % 2 == 0 { 100 } else { 120 }; 64]).collect();
        let gains = Deflicker::default().deflicker_luma(&mut frames);
        assert_eq!(gains.len(), 20);
        // After: every frame sits within a couple of counts of the middle value (edges excepted
        // only by the window asymmetry, still close).
        assert!(frames.iter().all(|f| (108..=112).contains(&f[0])), "{:?}", frames.iter().map(|f| f[0]).collect::<Vec<_>>());
    }

    #[test]
    fn scaled_frame_saturates_instead_of_wrapping() {
        let plane = Plane::packed(4, 1, 8, Samples::U8(vec![200, 100, 10, 0])).unwrap();
        let frame = VideoFrame::new(4, 1, ColorFamily::Gray, Subsampling::S444, vec![plane], None).unwrap();
        let out = Deflicker::default().scaled_frame(&frame, 2.0).unwrap();
        assert_eq!(out.plane(0).unwrap().row_u8(0).unwrap(), &[255, 200, 20, 0]);
        let identity = Deflicker::default().scaled_frame(&frame, 1.0).unwrap();
        assert_eq!(identity.plane(0).unwrap().row_u8(0).unwrap(), &[200, 100, 10, 0]);
    }

    fn moving_block_frames() -> Vec<Vec<u8>> {
        // 64x64 black frames, an 8x8 white block travelling left→right over 12 frames.
        (0..12u32)
            .map(|i| {
                let mut f = vec![0u8; 64 * 64];
                let x = 4 + i * 5;
                for y in 28..36u32 {
                    for xx in x..x + 8 {
                        f[(y * 64 + xx) as usize] = 255;
                    }
                }
                f
            })
            .collect()
    }

    #[test]
    fn reframer_follows_a_left_to_right_subject() {
        let data = moving_block_frames();
        let frames: Vec<LumaFrame<'_>> = data.iter().map(|d| LumaFrame { width: 64, height: 64, data: d }).collect();
        let crops = AutoReframer::default().track(&frames).unwrap();
        assert_eq!(crops.len(), 12);
        assert!(crops.iter().all(|c| c.width == 36 && c.height == 64 && c.x + c.width <= 64), "{crops:?}");
        assert!(crops.last().unwrap().x > crops[0].x + 8, "crop follows right: {} -> {}", crops[0].x, crops.last().unwrap().x);
        // The subject starts left of centre, so the crop first settles onto it; once tracking,
        // it never jumps backwards.
        assert!(crops[5..].windows(2).all(|w| w[1].x >= w[0].x), "settled tracking is monotonic: {crops:?}");
        assert!(crops.last().unwrap().x >= 20, "ends tracking the right side: {crops:?}");
    }

    #[test]
    fn reframer_holds_still_on_a_static_scene() {
        let data = moving_block_frames();
        let frame = &data[0];
        let frames: Vec<LumaFrame<'_>> = (0..5).map(|_| LumaFrame { width: 64, height: 64, data: frame }).collect();
        let crops = AutoReframer::default().track(&frames).unwrap();
        assert!(crops.windows(2).all(|w| w[0] == w[1]), "{crops:?}");
    }

    #[test]
    fn crop_sizes_fit_each_target_ratio() {
        let r = AutoReframer::default();
        assert_eq!(r.crop_size(1920, 1080).unwrap(), (607, 1080), "16:9 -> 9:16 keeps height");
        assert_eq!(r.crop_size(1080, 1920).unwrap(), (1080, 1920), "already 9:16 keeps everything");
        let square = AutoReframer { target_ratio: (1, 1), ..AutoReframer::default() };
        assert_eq!(square.crop_size(1920, 1080).unwrap(), (1080, 1080));
        let four_five = AutoReframer { target_ratio: (4, 5), ..AutoReframer::default() };
        assert_eq!(four_five.crop_size(1920, 1080).unwrap(), (864, 1080));
        assert!(r.crop_size(0, 100).is_err());
    }

    #[test]
    fn reframer_rejects_mismatched_frames() {
        let a = vec![0u8; 64 * 64];
        let b = vec![0u8; 32 * 32];
        let frames = vec![LumaFrame { width: 64, height: 64, data: &a }, LumaFrame { width: 32, height: 32, data: &b }];
        assert!(AutoReframer::default().track(&frames).is_err());
        assert!(AutoReframer::default().track(&[]).unwrap().is_empty());
    }
}
