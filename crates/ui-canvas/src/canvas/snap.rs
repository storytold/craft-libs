//! `Snap`: a canvas's snapping of a coordinate the pointer sets.

use crate::runtime::env::{AppValues, EnvValue, EnvView};
use craft_behavior::geometry::{SNAP_PX, SnapLine, SnapOptions, SnapSuspend, SnapTargets, across_axis, coordinate_across};
use craft_behavior::kurbo::{Point, Vec2};
use craft_behavior::{Axis, CanvasView};
use craft_keymap::{Mods, Platform};
use std::sync::Arc;

/// How far apart two coordinates may be and still line up: boards and layers sit on whole pixels.
const ALIGNED: f64 = 1e-6;

/// A canvas's snapping of a coordinate the pointer sets (View > Snap To), as data over the document's [`SnapTargets`]:
/// the axis a guide at the coordinate would run along (an x coordinate is across `Axis::Y`), the document coordinate
/// under the pointer and the modifiers held, to the coordinate to use. The app gives it to the canvas once
/// ([`Canvas::snap`](super::Canvas::snap)); the canvas publishes it to its body, where the rulers snap the zero point
/// and the guides snap a guide ([`canvas_snap`]), and hands it to the tool host through
/// [`CanvasOutput`](super::CanvasOutput), which gives it to the tool ([`ToolContext::snap`](super::ToolContext::snap)).
/// Two snaps are equal when they share their targets and have equal options, tolerance and OS.
#[derive(Clone)]
pub struct Snap {
    targets: Arc<SnapTargets>,
    options: SnapOptions,
    tolerance: Option<f64>,
    os: Platform,
    whole_pixels: bool,
}

/// The gesture's snap options in one argument: whether the gesture reads the suspend key itself, and a kind filter.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct GestureSnap {
    /// Whether the gesture reads the suspend key itself, so that key does not suspend snapping.
    pub reads_suspend_key: bool,
    /// The kinds of target the gesture snaps to (an explicit Distort snaps its corners to guides only).
    pub kinds: craft_behavior::geometry::SnapKinds,
}

impl GestureSnap {
    /// These options with the gesture reading the suspend key itself when `reads_suspend_key`.
    pub fn reads_suspend_key(mut self, reads_suspend_key: bool) -> Self {
        self.reads_suspend_key = reads_suspend_key;
        self
    }

    /// These options snapping to `kinds`.
    pub fn kinds(mut self, kinds: craft_behavior::geometry::SnapKinds) -> Self {
        self.kinds = kinds;
        self
    }
}

impl Snap {
    /// The snapping over `targets` with `options`; the tolerance is set by the canvas each pass.
    pub fn new(targets: Arc<SnapTargets>, options: SnapOptions) -> Self {
        Snap { targets, options, tolerance: None, os: Platform::current(), whole_pixels: false }
    }

    /// This snap rounding every point it gives to whole document units when `on`: the pixel grid for drawn points and
    /// transform boxes (Preferences > Tools > Snap Vector Tools and Transforms to Pixel Grid, as the app decides it
    /// applies). The rounding follows the target snap and holds with snapping off or suspended by its key.
    #[must_use]
    pub fn whole_pixels(mut self, on: bool) -> Self {
        self.whole_pixels = on;
        self
    }

    /// Whether this snap rounds its points to whole document units.
    pub fn rounds_to_pixels(&self) -> bool {
        self.whole_pixels
    }

    fn rounded(&self, position: f64) -> f64 {
        if self.whole_pixels { position.round() } else { position }
    }

    /// `position` across a guide running `along`, snapped.
    pub fn apply(&self, along: Axis, position: f64, mods: Mods) -> f64 {
        self.apply_of(along, position, mods, craft_behavior::geometry::SnapKinds::ALL)
    }

    /// [`apply`](Self::apply) to the targets of a kind in `kinds` only. As in `apply`, a target's span does not limit
    /// it.
    pub fn apply_of(&self, along: Axis, position: f64, mods: Mods, kinds: craft_behavior::geometry::SnapKinds) -> f64 {
        let snapped = match self.reach(mods, false) {
            Some(tolerance) => self.targets.nearest_of(along, position, tolerance, kinds).map_or(position, |target| target.position),
            None => position,
        };
        self.rounded(snapped)
    }

    /// [`apply_of`](Self::apply_of) for a coordinate whose extent on the other axis is known, `across`: a target's span
    /// does not limit it either, but the extent a target pulls in does ([`SnapTarget::pulls_within`]).
    ///
    /// [`SnapTarget::pulls_within`]: craft_behavior::geometry::SnapTarget::pulls_within
    pub fn apply_at(&self, along: Axis, position: f64, across: (f64, f64), mods: Mods, kinds: craft_behavior::geometry::SnapKinds) -> f64 {
        let snapped = match self.reach(mods, false) {
            Some(tolerance) => self.targets.nearest_at(along, position, across, tolerance, kinds).map_or(position, |target| target.position),
            None => position,
        };
        self.rounded(snapped)
    }

    /// Whether the target [`apply_at`](Self::apply_at) snaps `position` to over `across` also pulls over `moved`, where a
    /// snap on the other axis takes what moves; true where it snaps to none.
    pub fn holds_over(
        &self,
        along: Axis,
        position: f64,
        across: (f64, f64),
        moved: (f64, f64),
        mods: Mods,
        kinds: craft_behavior::geometry::SnapKinds,
    ) -> bool {
        let Some(tolerance) = self.reach(mods, false) else { return true };
        let target = self.targets.nearest_at(along, position, across, tolerance, kinds);
        target.is_none_or(|target| self.targets.nearest_at(along, target.position, moved, 0.0, kinds).is_some())
    }

    /// `point` with each coordinate snapped as [`apply_at`](Self::apply_at) does: x from where y was, then y from where
    /// the snapped x is, as [`point`](Self::point) does, so a point near the corner where two limited guides cross lands
    /// on it. A guide the point would land beside does not pull ([`snap_both`]), and a crossing found from `point`
    /// itself holds where both guides reach the point it rounds to.
    ///
    /// [`snap_both`]: craft_behavior::geometry::snap_both
    pub fn apply_point(&self, point: Point, mods: Mods, kinds: craft_behavior::geometry::SnapKinds) -> Point {
        if let Some(crossing) = self.crossing(point, mods, kinds) {
            return crossing;
        }
        // Guides' extents are judged where the point lands, so at whole pixels when it rounds to them.
        let y = self.rounded(point.y);
        craft_behavior::geometry::snap_both(
            y,
            |y| self.apply_at(Axis::Y, point.x, (y, y), mods, kinds),
            |x| self.apply_at(Axis::X, point.y, (x, x), mods, kinds),
            |moved| self.holds_over(Axis::Y, point.x, (y, y), (moved, moved), mods, kinds),
        )
    }

    /// The crossing of the two targets `point` itself finds, x then y from it, where both pull at the point it rounds
    /// to: looked up from the rounded y, an x target whose extent ends a fraction of a pixel short of it is missed.
    fn crossing(&self, point: Point, mods: Mods, kinds: craft_behavior::geometry::SnapKinds) -> Option<Point> {
        let tolerance = self.reach(mods, false)?;
        let x = self.targets.nearest_at(Axis::Y, point.x, (point.y, point.y), tolerance, kinds)?;
        let at_x = self.rounded(x.position);
        let y = self.targets.nearest_at(Axis::X, point.y, (at_x, at_x), tolerance, kinds)?;
        let at_y = self.rounded(y.position);
        self.targets.nearest_at(Axis::Y, x.position, (at_y, at_y), 0.0, kinds).map(|_| Point::new(at_x, at_y))
    }

    /// `point` snapped on both axes to the targets of `gesture.kinds`, with the lines to draw; the input and no lines
    /// when snapping is off. Where rounding to whole pixels would take the point past the end of a guide that holds it,
    /// the point snaps from its rounded position instead, and a guide that still does not reach where it lands lets go.
    pub fn point(&self, point: Point, mods: Mods, gesture: GestureSnap) -> (Point, Vec<SnapLine>) {
        let (at, lines) = match self.reach(mods, gesture.reads_suspend_key) {
            Some(tolerance) => self.point_where_it_lands(point, tolerance, gesture.kinds),
            None => (point, Vec::new()),
        };
        (Point::new(self.rounded(at.x), self.rounded(at.y)), lines)
    }

    /// [`SnapTargets::snap_point_of`], each line's guide reaching the point once it is rounded.
    fn point_where_it_lands(&self, point: Point, tolerance: f64, kinds: craft_behavior::geometry::SnapKinds) -> (Point, Vec<SnapLine>) {
        let reaches = |lines: &[SnapLine], at: Point| {
            let landed = Point::new(self.rounded(at.x), self.rounded(at.y));
            lines.iter().all(|line| {
                let across = coordinate_across(across_axis(line.along), landed);
                let kind = craft_behavior::geometry::SnapKinds::only(line.kind);
                self.targets.nearest_at(line.along, line.position, (across, across), 0.0, kind).is_some()
            })
        };
        let (at, lines) = self.targets.snap_point_of(point, tolerance, kinds);
        if reaches(&lines, at) {
            return (at, lines);
        }
        // Guides found in reach of the original point stay candidates when rounding takes the point out of their
        // tolerance; a guide that no longer reaches where the point lands lets go, unless the rounded point finds a
        // crossing that both guides hold.
        let rounded_lookup = || {
            let start = Point::new(self.rounded(point.x), self.rounded(point.y));
            let (at, lines) = self.targets.snap_point_of(start, tolerance, kinds);
            // A snapped coordinate can itself round off the other guide's extent: both hold where they can, else y alone
            // (the vertical line goes), else x alone.
            for dropped in [None, Some(Axis::Y), Some(Axis::X)] {
                let kept: Vec<SnapLine> = lines.iter().filter(|line| Some(line.along) != dropped).copied().collect();
                let x = if dropped == Some(Axis::Y) { start.x } else { at.x };
                let y = if dropped == Some(Axis::X) { start.y } else { at.y };
                if reaches(&kept, Point::new(x, y)) {
                    return (Point::new(x, y), kept);
                }
            }
            (start, Vec::new())
        };
        for dropped in [Some(Axis::Y), Some(Axis::X)] {
            let kept: Vec<SnapLine> = lines.iter().filter(|line| Some(line.along) != dropped).copied().collect();
            if kept.is_empty() {
                continue;
            }
            let x = if dropped == Some(Axis::Y) { point.x } else { at.x };
            let y = if dropped == Some(Axis::X) { point.y } else { at.y };
            let candidate = Point::new(x, y);
            if reaches(&kept, candidate) {
                if kept.len() == 1 {
                    let (rounded, rounded_lines) = rounded_lookup();
                    if rounded_lines.len() == 2 {
                        return (rounded, rounded_lines);
                    }
                }
                return (candidate, kept);
            }
        }
        rounded_lookup()
    }

    /// Every line `point` could snap to, not only the nearest on each axis: for a tool that moves the point along a path
    /// of its own. None when snapping is off.
    pub fn lines_in_reach(&self, point: Point, mods: Mods, gesture: GestureSnap) -> Vec<SnapLine> {
        match self.reach(mods, gesture.reads_suspend_key) {
            Some(tolerance) => self.targets.lines_near(point, tolerance, gesture.kinds),
            None => Vec::new(),
        }
    }

    /// `line` (of [`lines_in_reach`](Self::lines_in_reach)) drawn to `point` on it, or `None` where the point lies beside
    /// the line's extent.
    pub fn line_to(&self, line: &SnapLine, point: Point) -> Option<SnapLine> {
        self.targets.line_to(line, point)
    }

    /// The offset that moves `rect` onto a snap target, with the lines to draw; zero when snapping is off.
    pub fn rect(&self, rect: craft_behavior::kurbo::Rect, mods: Mods) -> (Vec2, Vec<SnapLine>) {
        self.rect_of(rect, mods, craft_behavior::geometry::SnapKinds::ALL)
    }

    /// [`rect`](Self::rect) to the targets of a kind in `kinds` only.
    pub fn rect_of(&self, rect: craft_behavior::kurbo::Rect, mods: Mods, kinds: craft_behavior::geometry::SnapKinds) -> (Vec2, Vec<SnapLine>) {
        match self.reach(mods, false) {
            Some(tolerance) => self.targets.snap_rect_of(rect, tolerance, kinds),
            None => (Vec2::ZERO, Vec::new()),
        }
    }

    /// [`rect_of`](Self::rect_of) by the rect's edges only, to the lines that run along an axis in `along`
    /// ([`SnapTargets::snap_rect_edges_of`]).
    pub fn rect_edges_of(
        &self,
        rect: craft_behavior::kurbo::Rect,
        mods: Mods,
        kinds: craft_behavior::geometry::SnapKinds,
        along: &[Axis],
    ) -> (Vec2, Vec<SnapLine>) {
        match self.reach(mods, false) {
            Some(tolerance) => self.targets.snap_rect_edges_of(rect, tolerance, kinds, along),
            None => (Vec2::ZERO, Vec::new()),
        }
    }

    /// The lines of the edges and centre of `rect` that already sit on a target, `rect` itself staying put: what a box
    /// placed by its own snapping (a drawn board's snapped corners, a board moved by its snapped edges) lines up with.
    /// None for an edge near a target but not on it, and none when snapping is off or suspended.
    pub fn aligned(&self, rect: craft_behavior::kurbo::Rect, mods: Mods) -> Vec<SnapLine> {
        if self.reach(mods, false).is_none() {
            return Vec::new();
        }
        // A reach of next to nothing: only what sits on a target counts, and the lines' spans run to `rect` itself,
        // never to a box moved on another axis.
        self.targets.snap_rect_of(rect, ALIGNED, craft_behavior::geometry::SnapKinds::ALL).1
    }

    /// The snapping distance in document units for this pass, or `None` when snapping is off, the canvas has not given
    /// this snap its pass (`at`) or the suspend key suspends it (unless `reads_key`): the one gate of
    /// `apply`, `point` and `rect`, and the reach a gesture's snapped lines were found with.
    pub fn reach(&self, mods: Mods, reads_key: bool) -> Option<f64> {
        self.tolerance.filter(|_| self.options.on && !snap_suspended(mods, self.os, self.options.suspend, reads_key))
    }

    /// The View > Snap To options this snap was built with.
    pub fn options(&self) -> SnapOptions {
        self.options
    }

    /// This snap with its tolerance for `view` and the OS set.
    pub(super) fn at(mut self, view: &CanvasView, os: Platform) -> Self {
        self.tolerance = Some(view.doc_len(SNAP_PX as f32));
        self.os = os;
        self
    }
}

impl PartialEq for Snap {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.targets, &other.targets)
            && self.options == other.options
            && self.tolerance == other.tolerance
            && self.os == other.os
            && self.whole_pixels == other.whole_pixels
    }
}

impl std::fmt::Debug for Snap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The targets can number thousands of grid lines, so they are left out.
        f.debug_struct("Snap")
            .field("options", &self.options)
            .field("tolerance", &self.tolerance)
            .field("os", &self.os)
            .field("whole_pixels", &self.whole_pixels)
            .finish_non_exhaustive()
    }
}

/// Whether the modifiers held now turn snapping off: the `suspend` key ([`SnapSuspend::is_held`]; Control by default,
/// Photoshop's rule) suspends it while held, unless the gesture reads that key itself (`gesture_reads_key`: off macOS
/// Ctrl on a transform box corner distorts). Every snapped drag applies it, whatever its targets are.
pub fn snap_suspended(mods: Mods, os: Platform, suspend: SnapSuspend, gesture_reads_key: bool) -> bool {
    suspend.is_held(mods, os) && !gesture_reads_key
}

/// How far, in document units under `view`, a dragged point still snaps to a target: [`SNAP_PX`] screen points, or
/// `None` while [`snap_suspended`] holds.
pub fn snap_tolerance(view: &CanvasView, mods: Mods, os: Platform, suspend: SnapSuspend, gesture_reads_key: bool) -> Option<f64> {
    (!snap_suspended(mods, os, suspend, gesture_reads_key)).then(|| view.doc_len(SNAP_PX as f32))
}

#[derive(Clone, PartialEq, crate::contract::MemoProps)]
#[memo_props(every_pass = "a context the canvas rebuilds each pass")]
struct InCanvasSnap(Option<Snap>);

impl EnvValue for InCanvasSnap {
    const KEYED_WHEN_READ: bool = true;

    fn root() -> Self {
        InCanvasSnap(None)
    }
}

/// Publishes `snap` (or none) to a canvas's body.
pub(super) fn publish(values: &mut AppValues, snap: Option<Snap>) {
    values.set(InCanvasSnap(snap));
}

/// The snapping of the innermost `Canvas` around the component, or `None` outside one or when the canvas has none.
pub fn canvas_snap(env: &EnvView<'_>) -> Option<Snap> {
    env.get::<InCanvasSnap>().0
}
