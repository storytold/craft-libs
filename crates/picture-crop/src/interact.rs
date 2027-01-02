//! Dual-handle crop layout, hit testing, and drag gestures:
//! - Black frame handles trim/pad the visible crop frame while keeping the source photo fixed.
//! - White image handles resize the source photo behind a fixed crop frame (corner handles lock
//!   the photo's aspect ratio by default; Shift unlocks free scaling; Alt scales from center).
//! - Interior pan drags slide the source photo underneath the fixed crop frame/shape.

use crate::geom::{MAX_FRAME_SIZE, MAX_SIDE, MIN_CROP, MIN_FRAME_SIZE, MIN_VISIBLE, Pt2, Rect2, screen_crop};
use crate::state::PictureCropState;

/// The 8 handle positions around a rectangle (corners + edge midpoints).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HandlePos {
    NW,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
}

impl HandlePos {
    /// All 8 handles in clockwise order starting from top-left.
    pub const ALL: [Self; 8] = [Self::NW, Self::N, Self::NE, Self::E, Self::SE, Self::S, Self::SW, Self::W];

    /// Horizontal sign: `-1` left, `0` center, `+1` right.
    pub const fn hx(self) -> i8 {
        match self {
            Self::NW | Self::W | Self::SW => -1,
            Self::N | Self::S => 0,
            Self::NE | Self::E | Self::SE => 1,
        }
    }

    /// Vertical sign: `-1` top, `0` center, `+1` bottom.
    pub const fn hy(self) -> i8 {
        match self {
            Self::NW | Self::N | Self::NE => -1,
            Self::W | Self::E => 0,
            Self::SW | Self::S | Self::SE => 1,
        }
    }

    /// True for the 4 corner handles.
    pub const fn is_corner(self) -> bool {
        self.hx() != 0 && self.hy() != 0
    }

    /// Point of this handle on `rect`.
    pub fn point_on(self, rect: Rect2) -> Pt2 {
        let x = match self.hx() {
            -1 => rect.min_x(),
            0 => rect.center().x,
            _ => rect.max_x(),
        };
        let y = match self.hy() {
            -1 => rect.min_y(),
            0 => rect.center().y,
            _ => rect.max_y(),
        };
        Pt2::new(x, y)
    }

    /// Normalized outward direction for offsetting coincident image handles away from frame handles.
    pub fn outward_normal(self) -> Pt2 {
        let x = f64::from(self.hx());
        let y = f64::from(self.hy());
        let len = x.hypot(y).max(1.0);
        Pt2::new(x / len, y / len)
    }
}

/// Which control a pointer gesture targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropTarget {
    /// Black crop handle on the mask/frame boundary.
    FrameHandle(HandlePos),
    /// White resize handle on the source photo boundary.
    ImageHandle(HandlePos),
    /// Drag inside the crop frame to pan the source photo underneath.
    PanImage,
}

/// Keyboard modifier flags during a drag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragMods {
    pub shift: bool,
    pub alt: bool,
}

/// Positions of both handle sets in document/slide space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HandleLayout {
    pub frame: [(HandlePos, Pt2); 8],
    pub image: [(HandlePos, Pt2); 8],
}

impl HandleLayout {
    /// Places frame handles directly on `state.frame` and image handles on `state.source_rect()`.
    /// Any image handle within `coincident_threshold` of any frame handle is nudged outward along
    /// its outward normal by `image_offset` so both remain independently grabbable.
    pub fn compute(state: &PictureCropState, coincident_threshold: f64, image_offset: f64) -> Self {
        let thresh = if coincident_threshold.is_finite() && coincident_threshold >= 0.0 { coincident_threshold } else { 0.0 };
        let offset = if image_offset.is_finite() && image_offset > 0.0 { image_offset } else { 0.0 };
        let source = state.source_rect();
        let frame = HandlePos::ALL.map(|h| (h, h.point_on(state.frame)));
        let image = HandlePos::ALL.map(|h| {
            let mut pt = h.point_on(source);
            let near_frame = frame.iter().any(|(_, fp)| fp.dist(pt) <= thresh);
            if near_frame && offset > 0.0 {
                let n = h.outward_normal();
                pt = Pt2::new(pt.x + n.x * offset, pt.y + n.y * offset);
            }
            (h, pt)
        });
        Self { frame, image }
    }
}

/// Hit-tests black frame handles, white image handles, and the interior pan zone (in that priority).
pub fn hit_test(state: &PictureCropState, cursor: Pt2, handle_radius: f64, coincident_threshold: f64, image_offset: f64) -> Option<CropTarget> {
    if !cursor.x.is_finite() || !cursor.y.is_finite() || !handle_radius.is_finite() || handle_radius < 0.0 {
        return None;
    }
    let layout = HandleLayout::compute(state, coincident_threshold, image_offset);
    if let Some((h, _)) = nearest(&layout.frame, cursor, handle_radius) {
        return Some(CropTarget::FrameHandle(h));
    }
    if let Some((h, _)) = nearest(&layout.image, cursor, handle_radius) {
        return Some(CropTarget::ImageHandle(h));
    }
    if state.frame.contains(cursor) {
        return Some(CropTarget::PanImage);
    }
    None
}

fn nearest(handles: &[(HandlePos, Pt2); 8], cursor: Pt2, radius: f64) -> Option<(HandlePos, f64)> {
    let mut best: Option<(HandlePos, f64)> = None;
    for &(h, pt) in handles {
        let d = pt.dist(cursor);
        if d <= radius && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((h, d));
        }
    }
    best
}

/// Stateful drag session computing live [`PictureCropState`] from the initial snapshot and total
/// cursor delta (never accumulating floating-point drift across frames).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropDragSession {
    pub initial: PictureCropState,
    pub initial_source: Rect2,
    pub target: CropTarget,
    pub anchor: Pt2,
}

impl CropDragSession {
    /// Starts a drag from `initial` at `anchor`.
    pub fn begin(initial: PictureCropState, target: CropTarget, anchor: Pt2) -> Self {
        let initial_source = initial.source_rect();
        Self { initial, initial_source, target, anchor }
    }

    /// True when the drag alters the visible crop frame (`FrameHandle`); false when only the
    /// underlying source photo moves or scales (`ImageHandle` / `PanImage`).
    pub const fn frame_changed(&self) -> bool {
        matches!(self.target, CropTarget::FrameHandle(_))
    }

    /// Computes the live crop state for `cursor` and modifier keys.
    pub fn update(&self, cursor: Pt2, mods: DragMods) -> PictureCropState {
        if !cursor.x.is_finite() || !cursor.y.is_finite() {
            return self.initial;
        }
        let dx = cursor.x - self.anchor.x;
        let dy = cursor.y - self.anchor.y;
        match self.target {
            CropTarget::FrameHandle(h) => self.drag_frame(h, dx, dy, mods),
            CropTarget::ImageHandle(h) => self.drag_image(h, dx, dy, mods),
            CropTarget::PanImage => self.pan_image(dx, dy),
        }
    }

    fn drag_frame(&self, h: HandlePos, dx: f64, dy: f64, mods: DragMods) -> PictureCropState {
        let f0 = self.initial.frame;
        let s0 = self.initial_source;
        if !f0.is_finite_positive() || !s0.is_finite_positive() {
            return self.initial;
        }
        let (mut l, mut t, mut r, mut b) = (f0.min_x(), f0.min_y(), f0.max_x(), f0.max_y());
        let (hx, hy) = (h.hx(), h.hy());

        // Apply delta along dragged edges (or symmetrically when Alt is held).
        let (mut dx, mut dy) = (if hx != 0 { dx } else { 0.0 }, if hy != 0 { dy } else { 0.0 });
        if h.is_corner() && mods.shift && f0.w > 0.0 && f0.h > 0.0 {
            let ratio = f0.w / f0.h;
            let raw_w = f0.w + f64::from(hx) * dx * if mods.alt { 2.0 } else { 1.0 };
            let raw_h = f0.h + f64::from(hy) * dy * if mods.alt { 2.0 } else { 1.0 };
            let (nw, nh) = if (raw_w / f0.w).abs() >= (raw_h / f0.h).abs() { (raw_w, raw_w / ratio) } else { (raw_h * ratio, raw_h) };
            let scale = if mods.alt { 0.5 } else { 1.0 };
            dx = f64::from(hx) * (nw - f0.w) * scale;
            dy = f64::from(hy) * (nh - f0.h) * scale;
        }

        if mods.alt {
            if hx != 0 {
                let d = f64::from(hx) * dx;
                l -= d;
                r += d;
            }
            if hy != 0 {
                let d = f64::from(hy) * dy;
                t -= d;
                b += d;
            }
        } else {
            match hx {
                -1 => l += dx,
                1 => r += dx,
                _ => {}
            }
            match hy {
                -1 => t += dy,
                1 => b += dy,
                _ => {}
            }
        }

        // Clamp each frame axis against source padding/max-trim and frame display size bounds.
        let (l, r) = clamp_frame_axis((l, r), (f0.min_x(), f0.max_x()), (s0.min_x(), s0.w), (hx, mods.alt));
        let (t, b) = clamp_frame_axis((t, b), (f0.min_y(), f0.max_y()), (s0.min_y(), s0.h), (hy, mods.alt));
        let next_frame = Rect2::from_min_max(l, t, r, b);
        PictureCropState::from_frame_and_source(next_frame, s0, self.initial.flip_h, self.initial.flip_v).unwrap_or(self.initial)
    }

    fn drag_image(&self, h: HandlePos, dx: f64, dy: f64, mods: DragMods) -> PictureCropState {
        let f0 = self.initial.frame;
        let s0 = self.initial_source;
        if !f0.is_finite_positive() || !s0.is_finite_positive() {
            return self.initial;
        }
        let (hx, hy) = (h.hx(), h.hy());
        let (mut l, mut t, mut r, mut b) = (s0.min_x(), s0.min_y(), s0.max_x(), s0.max_y());

        // Corner handles keep the source photo's aspect ratio by default; Shift unlocks free scaling.
        let lock_aspect = h.is_corner() && !mods.shift;
        if lock_aspect {
            let ratio = s0.w / s0.h;
            let mult = if mods.alt { 2.0 } else { 1.0 };
            let raw_w = (s0.w + f64::from(hx) * dx * mult).max(MIN_FRAME_SIZE);
            let raw_h = (s0.h + f64::from(hy) * dy * mult).max(MIN_FRAME_SIZE);
            let (nw, nh) = if (raw_w - s0.w).abs() / s0.w >= (raw_h - s0.h).abs() / s0.h { (raw_w, raw_w / ratio) } else { (raw_h * ratio, raw_h) };
            if mods.alt {
                let c = s0.center();
                l = c.x - nw * 0.5;
                r = c.x + nw * 0.5;
                t = c.y - nh * 0.5;
                b = c.y + nh * 0.5;
            } else {
                if hx < 0 {
                    l = r - nw;
                } else {
                    r = l + nw;
                }
                if hy < 0 {
                    t = b - nh;
                } else {
                    b = t + nh;
                }
            }
        } else if mods.alt {
            if hx != 0 {
                let d = f64::from(hx) * dx;
                l = (l - d).min(s0.center().x - MIN_FRAME_SIZE * 0.5);
                r = (r + d).max(s0.center().x + MIN_FRAME_SIZE * 0.5);
            }
            if hy != 0 {
                let d = f64::from(hy) * dy;
                t = (t - d).min(s0.center().y - MIN_FRAME_SIZE * 0.5);
                b = (b + d).max(s0.center().y + MIN_FRAME_SIZE * 0.5);
            }
        } else {
            match hx {
                -1 => l += dx,
                1 => r += dx,
                _ => {}
            }
            match hy {
                -1 => t += dy,
                1 => b += dy,
                _ => {}
            }
        }

        if r - l < MIN_FRAME_SIZE || b - t < MIN_FRAME_SIZE {
            return self.initial;
        }
        let next_source = Rect2::from_min_max(l, t, r, b);
        let Some(candidate) = PictureCropState::from_frame_and_source(f0, next_source, self.initial.flip_h, self.initial.flip_v) else {
            return self.initial;
        };
        // Reject drags that would push any raw crop past MAX_SIDE or MIN_CROP (so the visible
        // photo stays non-empty and undistorted inside the fixed frame).
        let sl = (f0.min_x() - next_source.min_x()) / next_source.w;
        let sr = (next_source.max_x() - f0.max_x()) / next_source.w;
        let st = (f0.min_y() - next_source.min_y()) / next_source.h;
        let sb = (next_source.max_y() - f0.max_y()) / next_source.h;
        if [sl, st, sr, sb].iter().any(|v| *v > MAX_SIDE || *v < MIN_CROP) || sl + sr > 1.0 - MIN_VISIBLE || st + sb > 1.0 - MIN_VISIBLE {
            return self.initial;
        }
        candidate
    }

    fn pan_image(&self, dx: f64, dy: f64) -> PictureCropState {
        let f0 = self.initial.frame;
        let s0 = self.initial_source;
        if !f0.is_finite_positive() || !s0.is_finite_positive() {
            return self.initial;
        }
        let sc0 = self.initial.screen_crop();
        let sc = [pan_axis(sc0[0], sc0[2], -dx / s0.w), pan_axis(sc0[1], sc0[3], -dy / s0.h)];
        let raw = screen_crop([sc[0].0, sc[1].0, sc[0].1, sc[1].1], self.initial.flip_h, self.initial.flip_v);
        PictureCropState::new(f0, raw, self.initial.flip_h, self.initial.flip_v)
    }
}

fn pan_axis(lo0: f64, hi0: f64, shift: f64) -> (f64, f64) {
    let sum = lo0 + hi0;
    let min_lo = lo0.min(0.0);
    let max_lo = (sum - hi0.min(0.0)).min(MAX_SIDE);
    let lo = (lo0 + shift).clamp(min_lo, max_lo);
    let hi = (sum - lo).clamp(hi0.min(0.0), MAX_SIDE);
    let lo = (sum - hi).clamp(min_lo, max_lo);
    (lo, hi)
}

fn clamp_frame_axis(edge: (f64, f64), old_edge: (f64, f64), src: (f64, f64), mode: (i8, bool)) -> (f64, f64) {
    let (s_min, s_len) = src;
    let s_max = s_min + s_len;
    let (mut lo, mut hi) = edge;
    let (old_lo, old_hi) = old_edge;
    let (grab, alt) = mode;

    // Limits on lo/hi from crop bounds (MIN_CROP..=MAX_SIDE) and frame size bounds (MIN_FRAME_SIZE..=MAX_FRAME_SIZE).
    let min_pad_lo = s_min + MIN_CROP * s_len;
    let max_trim_lo = s_min + MAX_SIDE * s_len;
    let max_pad_hi = s_max - MIN_CROP * s_len;
    let min_trim_hi = s_max - MAX_SIDE * s_len;

    if alt {
        let mid = (old_lo + old_hi) * 0.5;
        let half = ((hi - lo) * 0.5).clamp(MIN_FRAME_SIZE * 0.5, MAX_FRAME_SIZE * 0.5).max(s_len * MIN_VISIBLE * 0.5);
        lo = (mid - half).clamp(min_pad_lo, max_trim_lo);
        hi = (mid + half).clamp(min_trim_hi, max_pad_hi);
        let half_ok = ((mid - lo).min(hi - mid)).max(MIN_FRAME_SIZE * 0.5);
        return (mid - half_ok, mid + half_ok);
    }

    let min_vis_len = (s_len * MIN_VISIBLE).max(MIN_FRAME_SIZE);
    if grab < 0 {
        hi = old_hi;
        let lo_min = min_pad_lo.max(hi - MAX_FRAME_SIZE);
        let lo_max = max_trim_lo.min(hi - min_vis_len).min(s_min + (1.0 - MIN_VISIBLE - (s_max - hi) / s_len) * s_len);
        lo = if lo_min <= lo_max { lo.clamp(lo_min, lo_max) } else { old_lo };
    } else if grab > 0 {
        lo = old_lo;
        let hi_min = min_trim_hi.max(lo + min_vis_len).max(s_max - (1.0 - MIN_VISIBLE - (lo - s_min) / s_len) * s_len);
        let hi_max = max_pad_hi.min(lo + MAX_FRAME_SIZE);
        hi = if hi_min <= hi_max { hi.clamp(hi_min, hi_max) } else { old_hi };
    } else {
        return (old_lo, old_hi);
    }
    (lo, hi)
}
