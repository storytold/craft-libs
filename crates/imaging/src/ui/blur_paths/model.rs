//! The Blur Gallery's blur paths as typed data.

use serde::{Deserialize, Serialize};

use craft_behavior::kurbo::Point;

/// The most paths: more than anyone draws by hand, and it bounds the parameters and the filter's loop over the paths
/// for every pixel.
pub const MAX_PATHS: usize = 16;

/// The most points of one path.
pub const MAX_POINTS: usize = 32;

/// The largest speed: 500 px of blur, as the filter command bounds it.
pub const MAX_SPEED: f64 = 500.0;

/// The largest taper, in percent.
pub const MAX_TAPER: f64 = 100.0;

/// A new path's speed when nothing is remembered: 50 px.
pub const DEFAULT_SPEED: f64 = 50.0;

/// The straight path a Path Blur starts with, as fractions of the bounds.
const START: [[f64; 2]; 2] = [[0.2, 0.5], [0.8, 0.5]];

/// One blur path: its points as fractions of the bounds, joined in order, the blur's length along it in pixels and how
/// much the blur fades toward its ends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BlurPath {
    /// The points, each `[x, y]` as fractions of the bounds' width and height, from the path's start to its end.
    pub points: Vec<[f64; 2]>,
    /// The length of the blur along the path in pixels, 0..=[`MAX_SPEED`].
    #[serde(default = "default_speed")]
    pub speed: f64,
    /// How much the blur fades toward its ends, 0..=[`MAX_TAPER`] percent.
    #[serde(default)]
    pub taper: f64,
}

fn default_speed() -> f64 {
    DEFAULT_SPEED
}

impl BlurPath {
    /// A path through `points` (fractions of the bounds) with `speed` and `taper`, as they are, before
    /// [`cleaned`](Self::cleaned).
    pub fn new(points: Vec<[f64; 2]>, speed: f64, taper: f64) -> BlurPath {
        BlurPath { points, speed, taper }
    }

    /// The straight path a Path Blur starts with: from (0.2, 0.5) to (0.8, 0.5), [`DEFAULT_SPEED`], no taper.
    pub fn straight() -> BlurPath {
        BlurPath { points: START.to_vec(), speed: DEFAULT_SPEED, taper: 0.0 }
    }

    /// The path with every value finite and in range: points that are not finite are left out, the others are held to
    /// the bounds, and at most [`MAX_POINTS`] stay; a speed or taper that is not finite takes its default. `None` for a
    /// path that keeps fewer than two points: there is nothing to blur along.
    pub fn cleaned(mut self) -> Option<BlurPath> {
        self.points.retain(|point| point[0].is_finite() && point[1].is_finite());
        self.points.truncate(MAX_POINTS);
        if self.points.len() < 2 {
            return None;
        }
        for point in &mut self.points {
            *point = [point[0].clamp(0.0, 1.0), point[1].clamp(0.0, 1.0)];
        }
        self.speed = if self.speed.is_finite() { self.speed } else { DEFAULT_SPEED }.clamp(0.0, MAX_SPEED);
        self.taper = if self.taper.is_finite() { self.taper } else { 0.0 }.clamp(0.0, MAX_TAPER);
        Some(self)
    }
}

/// The paths of one Path Blur: the filter's bounds (the selection's, else the canvas's) in document pixels
/// `[x0, y0, x1, y1]`, the paths, and the selected path and point. The app maps `BlurPaths` to the filter's `paths`
/// parameter.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BlurPaths {
    /// The filter's bounds in document pixels, `[x0, y0, x1, y1]`.
    pub bounds: [f64; 4],
    /// The paths, in creation order.
    pub paths: Vec<BlurPath>,
    /// Index of the selected path in `paths`, if any.
    pub selected: Option<usize>,
    /// Index of the selected point in the selected path's points, if any.
    pub point: Option<usize>,
    /// The speed a new path takes while no path is selected.
    pub speed: f64,
    /// The taper a new path takes while no path is selected.
    pub taper: f64,
}

impl BlurPaths {
    /// One path, `start`, over `bounds`, selected: what the filter opens with. A `start` with fewer than two usable
    /// points gives [`BlurPath::straight`] with its speed and taper.
    pub fn new(bounds: [f64; 4], start: BlurPath) -> BlurPaths {
        let (speed, taper) = (start.speed, start.taper);
        let path = start.cleaned().or_else(|| BlurPath { speed, taper, ..BlurPath::straight() }.cleaned()).unwrap_or_else(BlurPath::straight);
        BlurPaths { bounds, speed: path.speed, taper: path.taper, paths: vec![path], selected: Some(0), point: None }
    }

    /// No path over `bounds`: the filter blurs nothing until one is drawn.
    pub fn empty(bounds: [f64; 4]) -> BlurPaths {
        BlurPaths { bounds, paths: Vec::new(), selected: None, point: None, speed: DEFAULT_SPEED, taper: 0.0 }
    }

    /// Whether the bounds have a positive width and height.
    pub fn usable(&self) -> bool {
        let b = self.bounds;
        b[2] > b[0] && b[3] > b[1]
    }

    /// The selected path.
    pub fn selected_path(&self) -> Option<&BlurPath> {
        self.selected.and_then(|index| self.paths.get(index))
    }

    /// A point of a path (fractions of the bounds) in document pixels.
    pub fn to_document(&self, point: [f64; 2]) -> Point {
        let b = self.bounds;
        Point::new(b[0] + point[0] * (b[2] - b[0]), b[1] + point[1] * (b[3] - b[1]))
    }

    /// A document point as fractions of the bounds, held to 0..=1 (points stay inside).
    pub fn from_document(&self, at: Point) -> [f64; 2] {
        let b = self.bounds;
        let fraction = |value: f64, low: f64, high: f64| {
            let f = (value - low) / (high - low).max(f64::EPSILON);
            if f.is_finite() { f.clamp(0.0, 1.0) } else { 0.5 }
        };
        [fraction(at.x, b[0], b[2]), fraction(at.y, b[1], b[3])]
    }

    /// The speed and taper a new path takes: the selected path's, else the remembered ones.
    fn fresh(&self) -> (f64, f64) {
        self.selected_path().map_or((self.speed, self.taper), |path| (path.speed, path.taper))
    }

    /// Whether a path starting at the document point `from` can be added: inside the bounds and not past
    /// [`MAX_PATHS`].
    pub fn can_add(&self, from: Point) -> bool {
        let b = self.bounds;
        self.usable() && self.paths.len() < MAX_PATHS && (b[0]..=b[2]).contains(&from.x) && (b[1]..=b[3]).contains(&from.y)
    }

    /// Adds a straight path from `from` to `to` (document pixels; `to` is held to the bounds) with the selected path's
    /// speed and taper, and selects it and its end point. Returns whether it was added ([`can_add`](Self::can_add)).
    pub fn add(&mut self, from: Point, to: Point) -> bool {
        if !self.can_add(from) {
            return false;
        }
        let (speed, taper) = self.fresh();
        let Some(path) = BlurPath::new(vec![self.from_document(from), self.from_document(to)], speed, taper).cleaned() else { return false };
        self.paths.push(path);
        self.selected = Some(self.paths.len() - 1);
        self.point = Some(1);
        true
    }

    /// Adds a point at the document point `at` to path `path`, after its point `after`, and selects the path and the
    /// new point. Returns the new point's index; `None` when the path or the point does not exist or the path has
    /// [`MAX_POINTS`].
    pub fn insert_point(&mut self, path: usize, after: usize, at: Point) -> Option<usize> {
        let point = self.from_document(at);
        let held = self.paths.get_mut(path)?;
        if after >= held.points.len() || held.points.len() >= MAX_POINTS {
            return None;
        }
        held.points.insert(after + 1, point);
        self.selected = Some(path);
        self.point = Some(after + 1);
        Some(after + 1)
    }

    /// Removes point `point` of path `path` and selects the path; a path keeps two points. Returns whether it was
    /// removed.
    pub fn remove_point(&mut self, path: usize, point: usize) -> bool {
        let Some(held) = self.paths.get_mut(path) else { return false };
        if held.points.len() <= 2 || point >= held.points.len() {
            return false;
        }
        held.points.remove(point);
        self.selected = Some(path);
        self.point = None;
        true
    }

    /// Removes the selected path; the one before it (or the new first) is selected, and none when it was the last.
    /// The removed path's speed and taper are what the next path takes while none is selected.
    pub fn remove_selected(&mut self) -> bool {
        let Some(index) = self.selected.filter(|index| *index < self.paths.len()) else { return false };
        let removed = self.paths.remove(index);
        (self.speed, self.taper) = (removed.speed, removed.taper);
        self.selected = (!self.paths.is_empty()).then(|| index.saturating_sub(1));
        self.point = None;
        true
    }

    /// The paths cleaned ([`BlurPath::cleaned`]; a path with fewer than two usable points is dropped), at most
    /// [`MAX_PATHS`], the selection in range and the remembered speed and taper finite and in range. The selected path
    /// stays selected when paths before it are dropped.
    pub fn clean(&mut self) {
        let mut selected = None;
        let mut kept = Vec::with_capacity(self.paths.len().min(MAX_PATHS));
        for (index, path) in std::mem::take(&mut self.paths).into_iter().enumerate() {
            if kept.len() >= MAX_PATHS {
                break;
            }
            if let Some(path) = path.cleaned() {
                if self.selected == Some(index) {
                    selected = Some(kept.len());
                }
                kept.push(path);
            }
        }
        self.paths = kept;
        self.selected = selected;
        let points = self.selected_path().map_or(0, |path| path.points.len());
        self.point = self.point.filter(|point| *point < points);
        self.speed = if self.speed.is_finite() { self.speed } else { DEFAULT_SPEED }.clamp(0.0, MAX_SPEED);
        self.taper = if self.taper.is_finite() { self.taper } else { 0.0 }.clamp(0.0, MAX_TAPER);
    }
}
