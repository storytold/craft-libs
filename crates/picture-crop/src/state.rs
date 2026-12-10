//! Picture crop state conversions: source rect, Aspect Ratio, Fill, Fit, and Reset.

use crate::geom::{MAX_SIDE, MIN_CROP, MIN_FRAME_SIZE, MIN_VISIBLE, Rect2, sanitize_crop, screen_crop};

/// Complete crop geometry of a picture in its unrotated frame space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PictureCropState {
    /// Visible frame (display box) in local coordinates.
    pub frame: Rect2,
    /// Source-space crop fractions `[left, top, right, bottom]`.
    pub crop: [f64; 4],
    pub flip_h: bool,
    pub flip_v: bool,
}

impl PictureCropState {
    /// Creates a new crop state, sanitizing `crop` to valid bounds.
    pub fn new(frame: Rect2, crop: [f64; 4], flip_h: bool, flip_v: bool) -> Self {
        Self { frame, crop: sanitize_crop(crop), flip_h, flip_v }
    }

    /// Crop fractions ordered on screen (`[left, top, right, bottom]`).
    pub fn screen_crop(&self) -> [f64; 4] {
        screen_crop(self.crop, self.flip_h, self.flip_v)
    }

    /// Full uncropped source image rectangle in the same coordinate space as `frame`.
    pub fn source_rect(&self) -> Rect2 {
        let [sl, st, sr, sb] = self.screen_crop();
        let vis_w = (1.0 - sl - sr).max(MIN_VISIBLE);
        let vis_h = (1.0 - st - sb).max(MIN_VISIBLE);
        let full_w = self.frame.w / vis_w;
        let full_h = self.frame.h / vis_h;
        Rect2::new(self.frame.x - sl * full_w, self.frame.y - st * full_h, full_w, full_h)
    }

    /// Derives a [`PictureCropState`] from an explicit `(frame, source)` rectangle pair.
    pub fn from_frame_and_source(frame: Rect2, source: Rect2, flip_h: bool, flip_v: bool) -> Option<Self> {
        if !frame.is_finite_positive() || !source.is_finite_positive() {
            return None;
        }
        let sl = (frame.min_x() - source.min_x()) / source.w;
        let st = (frame.min_y() - source.min_y()) / source.h;
        let sr = (source.max_x() - frame.max_x()) / source.w;
        let sb = (source.max_y() - frame.max_y()) / source.h;
        if ![sl, st, sr, sb].iter().all(|v| v.is_finite()) {
            return None;
        }
        let raw = screen_crop([sl, st, sr, sb], flip_h, flip_v);
        Some(Self::new(frame, raw, flip_h, flip_v))
    }

    /// Crops the visible frame to the largest centered sub-rectangle with `width / height == ratio`
    /// (never enlarging `frame`), keeping the source photo stationary underneath.
    ///
    /// Returns `None` if `ratio` is invalid, `frame` is degenerate, the existing crop window is
    /// empty (`l + r >= 1.0` or `t + b >= 1.0`), or the resulting crop would distort the photo
    /// because an edge hits [`MAX_SIDE`] while opposite padding prevents centering.
    pub fn cropped_to_aspect_ratio(&self, ratio: f64) -> Option<Self> {
        if !ratio.is_finite() || ratio <= 0.0 || !self.frame.is_finite_positive() {
            return None;
        }
        let sc = self.screen_crop();
        if sc[0] + sc[2] >= 1.0 - 1e-6 || sc[1] + sc[3] >= 1.0 - 1e-6 {
            return None;
        }
        let source = self.source_rect();
        if !source.is_finite_positive() {
            return None;
        }
        let shown_ratio = self.frame.w / self.frame.h;
        let (nw, nh) = if shown_ratio > ratio { (self.frame.h * ratio, self.frame.h) } else { (self.frame.w, self.frame.w / ratio) };
        if nw < MIN_FRAME_SIZE || nh < MIN_FRAME_SIZE {
            return None;
        }

        // Check whether centering inside `frame` keeps every crop side within [MIN_CROP, MAX_SIDE]
        // and leaves a non-empty visible window without distorting the photo.
        let center = self.frame.center();
        let candidate = Rect2::from_center_size(center, nw, nh);
        let sl = (candidate.min_x() - source.min_x()) / source.w;
        let sr = (source.max_x() - candidate.max_x()) / source.w;
        let st = (candidate.min_y() - source.min_y()) / source.h;
        let sb = (source.max_y() - candidate.max_y()) / source.h;
        if [sl, st, sr, sb].iter().any(|v| !v.is_finite() || *v < MIN_CROP || *v > MAX_SIDE)
            || sl + sr > 1.0 - MIN_VISIBLE
            || st + sb > 1.0 - MIN_VISIBLE
        {
            return None;
        }
        Self::from_frame_and_source(candidate, source, self.flip_h, self.flip_v)
    }

    /// Fills `frame` completely with the source image at `natural_aspect` (width / height),
    /// cropping any overflow symmetrically and leaving zero padding.
    pub fn fill(&self, natural_aspect: f64) -> Option<Self> {
        if !natural_aspect.is_finite() || natural_aspect <= 0.0 || !self.frame.is_finite_positive() {
            return None;
        }
        let frame_aspect = self.frame.w / self.frame.h;
        let (sw, sh) = if natural_aspect >= frame_aspect {
            (self.frame.h * natural_aspect, self.frame.h)
        } else {
            (self.frame.w, self.frame.w / natural_aspect)
        };
        let source = Rect2::from_center_size(self.frame.center(), sw, sh);
        Self::from_frame_and_source(self.frame, source, self.flip_h, self.flip_v)
    }

    /// Fits the entire source image inside `frame` at `natural_aspect` (width / height),
    /// adding symmetric transparent negative-crop padding on the shorter axis.
    pub fn fit(&self, natural_aspect: f64) -> Option<Self> {
        if !natural_aspect.is_finite() || natural_aspect <= 0.0 || !self.frame.is_finite_positive() {
            return None;
        }
        let frame_aspect = self.frame.w / self.frame.h;
        let (sw, sh) = if natural_aspect >= frame_aspect {
            (self.frame.w, self.frame.w / natural_aspect)
        } else {
            (self.frame.h * natural_aspect, self.frame.h)
        };
        let source = Rect2::from_center_size(self.frame.center(), sw, sh);
        Self::from_frame_and_source(self.frame, source, self.flip_h, self.flip_v)
    }

    /// Resets all crop fractions to zero while preserving `frame` and flip flags.
    pub fn reset_crop(&self) -> Self {
        Self { frame: self.frame, crop: [0.0; 4], flip_h: self.flip_h, flip_v: self.flip_v }
    }
}
