//! Plane primitives, crop sanitization, padded window projection, and rotation helpers.

/// Most negative padding fraction per side (`-1000%`, matching DrawingML `a:srcRect` bounds).
pub const MIN_CROP: f64 = -10.0;
/// Most positive trim fraction from a single side (`95%`).
pub const MAX_SIDE: f64 = 0.95;
/// Minimum visible fraction across opposite sides (`1 - lo - hi >= 0.05`).
pub const MIN_VISIBLE: f64 = 0.05;
/// Minimum display frame size in points.
pub const MIN_FRAME_SIZE: f64 = 1.0;
/// Maximum display frame size in points.
pub const MAX_FRAME_SIZE: f64 = 4000.0;

/// 2D point in document or slide points (y-down).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt2 {
    pub x: f64,
    pub y: f64,
}

impl Pt2 {
    /// Creates a point at `(x, y)`.
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Euclidean distance to `other`.
    pub fn dist(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// Axis-aligned rectangle `(x, y, w, h)` in document or slide points (y-down).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect2 {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect2 {
    /// Creates a rectangle from origin `(x, y)` and size `(w, h)`.
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Creates a normalized rectangle from two opposite corners.
    pub fn from_min_max(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Self {
        let (x0, x1) = if min_x <= max_x { (min_x, max_x) } else { (max_x, min_x) };
        let (y0, y1) = if min_y <= max_y { (min_y, max_y) } else { (max_y, min_y) };
        Self { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }

    /// Creates a rectangle centered at `c` with size `(w, h)`.
    pub fn from_center_size(c: Pt2, w: f64, h: f64) -> Self {
        Self { x: c.x - w * 0.5, y: c.y - h * 0.5, w, h }
    }

    pub fn min_x(self) -> f64 {
        self.x
    }

    pub fn max_x(self) -> f64 {
        self.x + self.w
    }

    pub fn min_y(self) -> f64 {
        self.y
    }

    pub fn max_y(self) -> f64 {
        self.y + self.h
    }

    /// Center point of the rectangle.
    pub fn center(self) -> Pt2 {
        Pt2::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    /// Whether `p` lies inside or on the boundary of the rectangle.
    pub fn contains(self, p: Pt2) -> bool {
        p.x >= self.min_x() && p.x <= self.max_x() && p.y >= self.min_y() && p.y <= self.max_y()
    }

    /// Intersection of two rectangles, or `None` when empty or non-finite.
    pub fn intersect(self, other: Self) -> Option<Self> {
        let x0 = self.min_x().max(other.min_x());
        let y0 = self.min_y().max(other.min_y());
        let x1 = self.max_x().min(other.max_x());
        let y1 = self.max_y().min(other.max_y());
        (x1 > x0 && y1 > y0 && [x0, y0, x1, y1].iter().all(|v| v.is_finite())).then_some(Self::from_min_max(x0, y0, x1, y1))
    }

    /// True when all coordinates are finite and width/height are strictly positive.
    pub fn is_finite_positive(self) -> bool {
        [self.x, self.y, self.w, self.h].iter().all(|v| v.is_finite()) && self.w > 0.0 && self.h > 0.0
    }
}

/// Converts between source-space `[left, top, right, bottom]` and screen-space crops.
///
/// This is an involution: calling it twice with the same flip flags returns the original array.
pub fn screen_crop(crop: [f64; 4], flip_h: bool, flip_v: bool) -> [f64; 4] {
    let [l, t, r, b] = crop;
    let (l, r) = if flip_h { (r, l) } else { (l, r) };
    let (t, b) = if flip_v { (b, t) } else { (t, b) };
    [l, t, r, b]
}

/// Sanitizes `[left, top, right, bottom]` crop fractions into `[MIN_CROP, MAX_SIDE]`, ensuring
/// opposite sides keep at least [`MIN_VISIBLE`] between them.
pub fn sanitize_crop(crop: [f64; 4]) -> [f64; 4] {
    let mut c = crop.map(|v| if v.is_finite() { v.clamp(MIN_CROP, MAX_SIDE) } else { 0.0 });
    c[2] = c[2].min((1.0 - MIN_VISIBLE) - c[0]);
    c[3] = c[3].min((1.0 - MIN_VISIBLE) - c[1]);
    c
}

/// Computes `[left, top, vis_w, vis_h]` for rendering, preserving negative `left`/`top` padding so
/// renderers can place the uncropped source rect accurately and leave padding transparent.
pub fn crop_window_padded(crop: [f64; 4]) -> [f64; 4] {
    let fin = |v: f64| if v.is_finite() { v.clamp(MIN_CROP, 0.999) } else { 0.0 };
    let [l, t, r, b] = crop.map(fin);
    let vis_w = (1.0 - l - r).max(1e-4);
    let vis_h = (1.0 - t - b).max(1e-4);
    [l, t, vis_w, vis_h]
}

/// Maps a page/slide point `p` into the local coordinate space rotated by `rot_deg` around `center`.
pub fn to_local(p: Pt2, center: Pt2, rot_deg: f64) -> Pt2 {
    if !rot_deg.is_finite() || rot_deg == 0.0 {
        return p;
    }
    let rad = rot_deg.to_radians();
    let (s, c) = rad.sin_cos();
    let dx = p.x - center.x;
    let dy = p.y - center.y;
    Pt2::new(center.x + dx * c + dy * s, center.y - dx * s + dy * c)
}

/// Maps a local point `p` back to page/slide coordinates from a frame rotated by `rot_deg` around `center`.
pub fn from_local(p: Pt2, center: Pt2, rot_deg: f64) -> Pt2 {
    if !rot_deg.is_finite() || rot_deg == 0.0 {
        return p;
    }
    let rad = rot_deg.to_radians();
    let (s, c) = rad.sin_cos();
    let dx = p.x - center.x;
    let dy = p.y - center.y;
    Pt2::new(center.x + dx * c - dy * s, center.y + dx * s + dy * c)
}
