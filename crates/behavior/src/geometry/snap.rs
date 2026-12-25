//! [`SnapTargets`]: snapping (View › Snap / Snap To) and smart-guide geometry.
//!
//! The app builds a target set once per gesture from its document (guides, grid, document bounds
//! and centre, layer edges and centres, selection edges); every pointer move asks it to snap a
//! point (marquee corners, crop handles, guide positions, pen anchors, transform handles) or a
//! moving rectangle (the Move tool, Free Transform drags). Distances are document units; the
//! caller converts [`SNAP_PX`] screen points with the zoom. Results carry [`SnapLine`]s the
//! caller draws.
//!
//! Snapping is on when View › Snap is; holding the suspend key ([`SnapSuspend`], Ctrl by default)
//! while dragging turns it off, except when that key is the tool's own modifier (the caller reads
//! the keys). Smart guides follow View › Show ›
//! Smart Guides and also snap the Move tool to other layers' edges and centres.

use crate::flow::Axis;
use craft_keymap::{Mods, Platform};
use kurbo::{Point, Rect, Vec2};

/// Screen points within which a position snaps (Photoshop): 7 still snaps, 8 does not, at any zoom.
pub const SNAP_PX: f64 = 7.0;

/// Screen points within which a moved box snaps to equal spacing ([`SnapTargets::pull_to_equal_gaps`]): 8 still snaps,
/// 9 does not (the reference application, at 100 %), one more than an edge's [`SNAP_PX`].
pub const EQUAL_GAP_PX: f64 = 8.0;

/// What a target is, so an app can filter (Snap To › Guides only) and the lines can be drawn in
/// the smart-guide colour or the plain one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SnapKind {
    /// Guides.
    Guide,
    /// The grid.
    Grid,
    /// The document's edges.
    Bounds,
    /// The document's centre lines.
    Center,
    /// Another layer's (or page object's) edge: a smart guide.
    LayerEdge,
    /// Another layer's centre: a smart guide.
    LayerCenter,
    /// The selection's edges.
    Selection,
}

/// A set of [`SnapKind`]s, a bit per kind: the kind filter a gesture passes to its snapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapKinds(u8);

impl SnapKinds {
    /// Every kind.
    pub const ALL: SnapKinds = SnapKinds(0x7f);

    /// The bit of `kind`; [`SnapKinds::ALL`] holds the seven.
    const fn bit(kind: SnapKind) -> u8 {
        1 << match kind {
            SnapKind::Guide => 0,
            SnapKind::Grid => 1,
            SnapKind::Bounds => 2,
            SnapKind::Center => 3,
            SnapKind::LayerEdge => 4,
            SnapKind::LayerCenter => 5,
            SnapKind::Selection => 6,
        }
    }

    /// The set of `kind` alone.
    pub const fn only(kind: SnapKind) -> Self {
        SnapKinds(Self::bit(kind))
    }

    /// This set without `kind`; `const`, so a tool's rules can name their set (`SnapKinds::ALL.without(..)`).
    pub const fn without(self, kind: SnapKind) -> Self {
        SnapKinds(self.0 & !Self::bit(kind))
    }

    /// Whether `kind` is in this set.
    pub fn contains(self, kind: SnapKind) -> bool {
        self.0 & Self::bit(kind) != 0
    }
}

impl Default for SnapKinds {
    /// Every kind ([`SnapKinds::ALL`]).
    fn default() -> Self {
        SnapKinds::ALL
    }
}

impl SnapKind {
    /// Whether the target's lines draw in the smart-guide colour: `LayerEdge`, `LayerCenter` and `Center`.
    pub const fn is_smart(self) -> bool {
        matches!(self, SnapKind::LayerEdge | SnapKind::LayerCenter | SnapKind::Center)
    }
}

impl SnapGesture {
    /// A moving rectangle that was `at_press` when the gesture began.
    pub const fn rect(at_press: Rect) -> Self {
        SnapGesture::Rect { at_press }
    }

    /// Only the coordinate across the lines that run `along` snaps: x for `Axis::Y`.
    pub const fn axis(along: Axis) -> Self {
        SnapGesture::Axis { along }
    }
}

impl SnapTarget {
    /// A full-height line of `kind` running `along` an axis, at `position` across it: a line along `Axis::Y`
    /// snaps x, a line along `Axis::X` snaps y.
    pub const fn new(along: Axis, position: f64, kind: SnapKind) -> Self {
        SnapTarget { along, position, kind, span: None, except: None, pull_extent: None }
    }

    /// This target pulling only what lies at least partly within `extent` along its line, or touches its end: a guide
    /// drawn across one page or board only. Unlike [`span`](Self::span) it also holds with
    /// [`SnapTargets::reach_past_spans`] and shapes no smart guide. A query that gives no extent (a dragged guide) is
    /// not limited. The ends of `extent` may be given in either order.
    #[must_use]
    pub const fn pulls_within(mut self, extent: (f64, f64)) -> Self {
        self.pull_extent = Some((extent.0.min(extent.1), extent.0.max(extent.1)));
        self
    }

    /// This target without `anchor` of a moved box: that part neither snaps to it nor draws its line. A box dragged
    /// from where it started lines its top up with the start's top, but its bottom does not meet that top.
    #[must_use]
    pub const fn except(mut self, anchor: SnapAnchor) -> Self {
        self.except = Some(anchor);
        self
    }

    /// Whether `anchor` of a moved box may meet this target.
    fn takes(&self, anchor: SnapAnchor) -> bool {
        self.except != Some(anchor)
    }
}

/// The part of a moved box that meets a target on one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SnapAnchor {
    /// The edge at the smaller coordinate: left or top.
    LowEdge,
    /// The edge at the larger coordinate: right or bottom.
    HighEdge,
    /// The centre.
    Center,
}

/// One snap position on one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SnapTarget {
    /// The axis the line runs along: `Axis::Y` for a vertical line (snaps x), `Axis::X` for a horizontal one
    /// (snaps y).
    pub along: Axis,
    /// The position along the snapped axis, document units.
    pub position: f64,
    /// What the target is.
    pub kind: SnapKind,
    /// The extent of the target along its line, for drawing a smart guide between the two
    /// objects; `None` for a full-height line (guides, grid).
    pub span: Option<(f64, f64)>,
    /// The part of a moved box this target leaves alone ([`except`](Self::except)); `None` takes every part.
    pub except: Option<SnapAnchor>,
    /// The extent along its line this target pulls in ([`pulls_within`](Self::pulls_within)); `None` pulls anywhere
    /// [`span`](Self::span) lets it.
    pub pull_extent: Option<(f64, f64)>,
}

/// The line the UI draws for a snap that happened.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SnapLine {
    /// The axis the line runs along: `Axis::Y` for a vertical line (snaps x), `Axis::X` for a horizontal one
    /// (snaps y).
    pub along: Axis,
    /// The position along the snapped axis, in document units.
    pub position: f64,
    /// What the target was.
    pub kind: SnapKind,
    /// From the snapped object to the target, along the line.
    pub span: Option<(f64, f64)>,
}

/// View › Snap To and View › Show › Smart Guides, as the app stores them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct SnapOptions {
    /// View › Snap (the master switch).
    pub on: bool,
    /// Snap To › Guides.
    pub guides: bool,
    /// Snap To › Grid.
    pub grid: bool,
    /// Snap To › Layers.
    pub layers: bool,
    /// Snap To › Document Bounds.
    pub document_bounds: bool,
    /// Snap To › Selection.
    pub selection: bool,
    /// View › Show › Smart Guides.
    pub smart_guides: bool,
    /// The key that suspends snapping.
    pub suspend: SnapSuspend,
}

impl Default for SnapOptions {
    /// Photoshop's defaults: everything on.
    fn default() -> Self {
        Self {
            on: true,
            guides: true,
            grid: true,
            layers: true,
            document_bounds: true,
            selection: true,
            smart_guides: true,
            suspend: SnapSuspend::default(),
        }
    }
}

/// The key that suspends snapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SnapSuspend {
    /// The Control key.
    #[default]
    Control,
    /// The Alt key.
    Alt,
}

impl SnapSuspend {
    /// Whether this key is held in `mods` on `os`: Control is the Control key without ⌘ on macOS and Ctrl
    /// elsewhere (where it is `Mods::cmd`); Alt is Alt (⌥).
    pub fn is_held(self, mods: Mods, os: Platform) -> bool {
        match self {
            SnapSuspend::Control => {
                if os.is_mac() {
                    mods.ctrl && !mods.cmd
                } else {
                    mods.cmd
                }
            }
            SnapSuspend::Alt => mods.alt,
        }
    }
}

/// How the host snaps a tool's pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum SnapGesture {
    /// The pointer itself snaps (marquee corner, pen anchor, crop handle).
    Point,
    /// A rectangle moves with the pointer and its edges and centre snap: `at_press` is the
    /// rectangle when the gesture began; the host snaps `at_press + (pointer - press)`.
    #[non_exhaustive]
    Rect {
        /// The rectangle when the gesture began.
        at_press: Rect,
    },
    /// Only one axis snaps (a guide being dragged).
    #[non_exhaustive]
    Axis {
        /// The axis the dragged guide runs along; the coordinate across it snaps.
        along: Axis,
    },
}

/// The snap targets of one gesture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapTargets {
    targets: Vec<SnapTarget>,
    /// The objects added with [`SnapKind::LayerEdge`] edges, whole: the neighbours [`equal_gaps`](Self::equal_gaps)
    /// measures.
    objects: Vec<Rect>,
    /// Whether a target with a span catches a point or box anywhere along its line, the span only shaping the drawn
    /// smart guide ([`reach_past_spans`](Self::reach_past_spans)).
    past_spans: bool,
    /// Whether a moved box also snaps to where it makes equal gaps with its neighbours
    /// ([`pull_to_equal_gaps`](Self::pull_to_equal_gaps)).
    equal_gap_pull: bool,
}

/// Distances closer than this are equal.
const TIE: f64 = 1e-9;

/// Gaps closer than this are equal: objects sit on whole pixels, so two gaps are equal to the pixel or a pixel apart.
const EQUAL_GAP: f64 = 0.5;

/// A gap between two neighbouring objects that equals the next gap of a run of three or more, the object being moved one
/// of them: Smart Guides' equal spacing ([`SnapTargets::equal_gaps`]). The app draws a line across the gap with its
/// length beside it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct EqualGap {
    /// The axis the gap runs along: `Axis::X` for a gap between objects in a row (a horizontal line).
    pub along: Axis,
    /// The gap along that axis: the first object's far edge to the next object's near edge.
    pub span: (f64, f64),
    /// The coordinate across `along` the line through the gap is placed at: the mean of the two objects' centres,
    /// whatever their sizes.
    pub position: f64,
}

impl EqualGap {
    /// The gap's length in document units.
    pub fn len(&self) -> f64 {
        self.span.1 - self.span.0
    }

    /// The two ends of the line across the gap.
    pub fn ends(&self) -> (Point, Point) {
        let (a, b) = self.span;
        match self.along {
            Axis::X => (Point::new(a, self.position), Point::new(b, self.position)),
            Axis::Y => (Point::new(self.position, a), Point::new(self.position, b)),
        }
    }
}

/// `r` along `along` and across it, each as `(lo, hi)`.
fn extents(r: &Rect, along: Axis) -> ((f64, f64), (f64, f64)) {
    match along {
        Axis::X => ((r.x0, r.x1), (r.y0, r.y1)),
        Axis::Y => ((r.y0, r.y1), (r.x0, r.x1)),
    }
}

/// Whether `target` reaches a point or box spanning `across` on the other axis: a target with a span (a layer's
/// edge on its page) only where the two overlap, unless `past_spans`; a target without a span, or a query without an
/// extent, always. The target's own [`pull_extent`](SnapTarget::pull_extent) limits it also with `past_spans`.
fn reaches(target: &SnapTarget, across: Option<(f64, f64)>, past_spans: bool) -> bool {
    let Some((lo, hi)) = across else { return true };
    let overlaps = |extent: Option<(f64, f64)>| extent.is_none_or(|(a, b)| lo <= b && a <= hi);
    pulls_at(target, (lo, hi)) && (past_spans || overlaps(target.span))
}

/// Whether `target` pulls a point or box spanning `across` on the other axis, by its
/// [`pull_extent`](SnapTarget::pull_extent) alone. One moved by a snap to exactly the extent's end still touches it.
fn pulls_at(target: &SnapTarget, (lo, hi): (f64, f64)) -> bool {
    target.pull_extent.is_none_or(|(a, b)| lo <= b + TIE && a <= hi + TIE)
}

/// A point at `raw_y` snapped on both axes, where `x_at` gives the x it snaps to for a y, `y_at` the y for an x, and
/// `x_holds` whether the target that gave `x_at(raw_y)` also pulls at a y (true where none did). x snaps from
/// `raw_y`, then y from the snapped x, so a point near where two limited targets cross lands on the crossing.
///
/// Both hold where the point lands: where the x target does not pull at the snapped y
/// ([`pull_extent`](SnapTarget::pull_extent)), x is looked up again at that y. The two hold there where y is still the
/// same from that x; else only x snaps, at `raw_y`, and y stays raw. [`SnapTargets::snap_point_of`] settles points by
/// this same rule.
///
/// Public: craft-ui-canvas's `Snap::apply_point` and craft-draw's slice and artboard drags settle through it.
pub fn snap_both(raw_y: f64, x_at: impl Fn(f64) -> f64, y_at: impl Fn(f64) -> f64, x_holds: impl Fn(f64) -> bool) -> Point {
    let x = x_at(raw_y);
    let y = y_at(x);
    if x_holds(y) {
        return Point::new(x, y);
    }
    let settled = x_at(y);
    if y_at(settled) == y { Point::new(settled, y) } else { Point::new(x, raw_y) }
}

/// The line through `target` reaching the snapped object at `a..b` along the line; a target
/// without a span stays full height.
fn line(target: &SnapTarget, a: f64, b: f64) -> SnapLine {
    let span = target.span.map(|(lo, hi)| (lo.min(a).min(b), hi.max(a).max(b)));
    SnapLine { along: target.along, position: target.position, kind: target.kind, span }
}

/// The line a moved box's centre at `a..b` along the line draws to `target`: from the centre of another layer
/// ([`SnapKind::LayerCenter`]) to the box's centre, not across both, when the two lie apart along the line
/// (Photoshop). `None` for any other target or one the box overlaps, which keeps [`line`].
fn centre_line(target: &SnapTarget, a: f64, b: f64) -> Option<SnapLine> {
    let (lo, hi) = target.span.filter(|&(lo, hi)| target.kind == SnapKind::LayerCenter && (b <= lo || hi <= a))?;
    let (from, to) = ((lo + hi) / 2.0, (a + b) / 2.0);
    Some(SnapLine { along: target.along, position: target.position, kind: target.kind, span: Some((from.min(to), from.max(to))) })
}

impl SnapTargets {
    /// No targets.
    pub fn new() -> Self {
        Self::default()
    }

    /// These targets with every span reaching past its extent: a target catches a point or box anywhere along its
    /// line, and its span only shapes the drawn smart guide between the two objects. Photoshop snaps a moved layer's
    /// edge to another layer's edge on the same line even when the two do not overlap across it (boxes side by side
    /// align their tops); without this, a spanned target catches only what overlaps its span (a layer's edge on its
    /// page).
    #[must_use]
    pub fn reach_past_spans(mut self) -> Self {
        self.past_spans = true;
        self
    }

    /// These targets also pulling a moved box ([`snap_rect_of`](Self::snap_rect_of),
    /// [`snap_rect_edges_of`](Self::snap_rect_edges_of)) to where it makes two equal gaps with the objects beside it, as
    /// [`equal_gaps`](Self::equal_gaps) marks them: after two objects, between two or before two in a row or a column.
    /// The pull reaches [`EQUAL_GAP_PX`] for every [`SNAP_PX`] of the tolerance, and an edge or centre target at the
    /// same distance or nearer wins. The reference application pulls a layer the Move tool drags with Smart Guides on;
    /// the app turns it on for that drag alone.
    #[must_use]
    pub fn pull_to_equal_gaps(mut self) -> Self {
        self.equal_gap_pull = true;
        self
    }

    /// Add one target.
    pub fn add(&mut self, target: SnapTarget) {
        self.targets.push(target);
    }

    /// Add an object [`equal_gaps`](Self::equal_gaps) measures, without snap lines of its own: for a layer whose edges
    /// the app adds itself as other lines than [`add_rect`](Self::add_rect)'s (point type: glyph edges and baseline).
    pub fn add_object(&mut self, rect: Rect) {
        self.objects.push(rect.abs());
    }

    /// Add a rectangle's four edges as `edge` targets and its two centre lines as `center`
    /// targets, each spanning the rectangle: how the app adds each layer (`LayerEdge`, `LayerCenter`) and the
    /// selection (`Selection` for both) to the targets [`with_document`](Self::with_document) built.
    ///
    /// A rectangle with `LayerEdge` edges is also an object [`equal_gaps`](Self::equal_gaps) measures.
    pub fn add_rect(&mut self, rect: Rect, edge: SnapKind, center: SnapKind) {
        let r = rect.abs();
        if edge == SnapKind::LayerEdge {
            self.objects.push(r);
        }
        let (xs, ys) = ((r.y0, r.y1), (r.x0, r.x1));
        for (along, position, kind, span) in [
            (Axis::Y, r.x0, edge, xs),
            (Axis::Y, r.x1, edge, xs),
            (Axis::Y, (r.x0 + r.x1) / 2.0, center, xs),
            (Axis::X, r.y0, edge, ys),
            (Axis::X, r.y1, edge, ys),
            (Axis::X, (r.y0 + r.y1) / 2.0, center, ys),
        ] {
            self.add(SnapTarget { along, position, kind, span: Some(span), except: None, pull_extent: None });
        }
    }

    /// Guides as full-height targets, grid lines of `spacing` from `origin` over `bounds`, the
    /// document bounds and centre: what every app has. Layers and the selection are added by
    /// the app with [`add_rect`](Self::add_rect).
    pub fn with_document(
        self,
        options: &SnapOptions,
        bounds: Rect,
        guides: impl IntoIterator<Item = (Axis, f64)>,
        grid: Option<(Point, Vec2)>,
    ) -> Self {
        if !options.on {
            return self;
        }
        let mut this = self;
        if options.guides {
            for (along, position) in guides {
                this.add(SnapTarget::new(along, position, SnapKind::Guide));
            }
        }
        if options.grid
            && let Some((origin, step)) = grid
        {
            let lines = |origin: f64, step: f64, lo: f64, hi: f64| {
                let first = ((lo - origin) / step).ceil() as i64;
                let last = ((hi - origin) / step).floor() as i64;
                (first..=last).map(move |k| origin + k as f64 * step)
            };
            let r = bounds.abs();
            if step.x.is_finite() && step.x > 0.0 {
                for position in lines(origin.x, step.x, r.x0, r.x1) {
                    this.add(SnapTarget::new(Axis::Y, position, SnapKind::Grid));
                }
            }
            if step.y.is_finite() && step.y > 0.0 {
                for position in lines(origin.y, step.y, r.y0, r.y1) {
                    this.add(SnapTarget::new(Axis::X, position, SnapKind::Grid));
                }
            }
        }
        if options.document_bounds {
            this.add_rect(bounds, SnapKind::Bounds, SnapKind::Center);
        }
        this
    }

    /// Only the targets `keep` accepts (Snap To with one kind off).
    pub fn filtered(&self, keep: impl Fn(SnapKind) -> bool) -> SnapTargets {
        let objects = if keep(SnapKind::LayerEdge) { self.objects.clone() } else { Vec::new() };
        SnapTargets {
            targets: self.targets.iter().copied().filter(|t| keep(t.kind)).collect(),
            objects,
            past_spans: self.past_spans,
            equal_gap_pull: self.equal_gap_pull,
        }
    }

    /// Whether there is no target.
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    /// The equal gaps `moved` makes with the objects ([`add_rect`](Self::add_rect) with `LayerEdge` edges and
    /// [`add_object`](Self::add_object)), as Smart Guides mark them: in a row (along `Axis::X`) and in a column (along
    /// `Axis::Y`), three or more objects where each neighbouring pair overlaps across the run and the gaps between them
    /// are equal to the pixel, `moved` first, last or in between. Object sizes do not matter. Every gap of each such run,
    /// which ends at the first gap that differs or touches. The two sides of `moved` count on their own: a run on one
    /// side is marked also where the gap on the other side differs. Where the gaps beside `moved` are equal, both sides
    /// are one run, and every gap of it equals the mean of those two.
    pub fn equal_gaps(&self, moved: Rect) -> Vec<EqualGap> {
        let mut out = self.equal_gaps_along(moved, Axis::X, usize::MAX);
        out.extend(self.equal_gaps_along(moved, Axis::Y, usize::MAX));
        out
    }

    /// Whether [`equal_gaps`](Self::equal_gaps) marks a run along `along`: two gaps on each side tell, so a long run is
    /// not walked to its end.
    fn makes_equal_gaps(&self, moved: Rect, along: Axis) -> bool {
        !self.equal_gaps_along(moved, along, 2).is_empty()
    }

    /// [`equal_gaps`](Self::equal_gaps) along one axis, at most `most` gaps on each side of `moved`.
    fn equal_gaps_along(&self, moved: Rect, along: Axis, most: usize) -> Vec<EqualGap> {
        let moved = moved.abs();
        let gap = |a: &Rect, b: &Rect| {
            let ((_, a_end), a_across) = extents(a, along);
            let ((b_start, _), b_across) = extents(b, along);
            let centre = |(lo, hi): (f64, f64)| (lo + hi) / 2.0;
            EqualGap { along, span: (a_end, b_start), position: (centre(a_across) + centre(b_across)) / 2.0 }
        };
        let equal = |a: &EqualGap, b: &EqualGap| (a.len() - b.len()).abs() < EQUAL_GAP;
        // The gaps outwards from `moved` on one side, nearest first, while they equal the nearest one.
        let run = |after: bool| {
            let mut gaps: Vec<EqualGap> = Vec::new();
            let mut from = moved;
            while gaps.len() < most
                && let Some(next) = self.neighbour(&from, along, after)
            {
                let g = if after { gap(&from, &next) } else { gap(&next, &from) };
                // A gap longer than nothing also moves the walk on, so it ends.
                if g.len() <= 0.0 || gaps.first().is_some_and(|nearest| !equal(nearest, &g)) {
                    break;
                }
                gaps.push(g);
                from = next;
            }
            gaps
        };
        let (mut before, mut after) = (run(false), run(true));
        // Equal gaps on both sides of `moved` make one run, measured against one length, their mean: each side against
        // its own nearest gap alone would let the run's ends differ by more.
        let shared = before.first().zip(after.first()).filter(|(b, a)| equal(b, a)).map(|(b, a)| b.len().midpoint(a.len()));
        if let Some(length) = shared {
            for side in [&mut before, &mut after] {
                let kept = side.iter().take_while(|g| (g.len() - length).abs() < EQUAL_GAP).count();
                side.truncate(kept);
            }
        }
        // One gap alone on a side counts only where it equals the gap on the other side of `moved`.
        let between = shared.is_some();
        let mut out = Vec::new();
        if between || before.len() > 1 {
            out.extend(before.into_iter().rev());
        }
        if between || after.len() > 1 {
            out.extend(after);
        }
        out
    }

    /// The offsets along `along` that move `rect` to where it makes two equal gaps with its neighbours: after the object
    /// before it and that one's own neighbour, centred between the objects on each side, or before the object after it
    /// and that one's own neighbour. Only offsets where [`equal_gaps`](Self::equal_gaps) marks a run along `along`.
    fn equal_gap_offsets(&self, rect: &Rect, along: Axis) -> Vec<f64> {
        let span = |r: &Rect| extents(r, along).0;
        let (lo, hi) = span(rect);
        let mut out = Vec::new();
        let before = self.neighbour(rect, along, false);
        let after = self.neighbour(rect, along, true);
        if let Some(p) = before {
            let (p_lo, p_hi) = span(&p);
            if let Some(q) = self.neighbour(&p, along, false) {
                out.push(p_hi + (p_lo - span(&q).1) - lo);
            }
            if let Some(n) = after {
                out.push((p_hi + span(&n).0 - (hi - lo)) / 2.0 - lo);
            }
        }
        if let Some(n) = after
            && let Some(m) = self.neighbour(&n, along, true)
        {
            let (n_lo, n_hi) = span(&n);
            out.push(n_lo - (span(&m).0 - n_hi) - hi);
        }
        out.retain(|&d| {
            let offset = match along {
                Axis::X => Vec2::new(d, 0.0),
                Axis::Y => Vec2::new(0.0, d),
            };
            self.makes_equal_gaps(*rect + offset, along)
        });
        out
    }

    /// The object nearest `r` along `along` that lies wholly before it (`after` false) or after it, overlapping it
    /// across the run.
    fn neighbour(&self, r: &Rect, along: Axis, after: bool) -> Option<Rect> {
        let ((lo, hi), (across_lo, across_hi)) = extents(r, along);
        let mut best: Option<(f64, Rect)> = None;
        for o in &self.objects {
            let ((o_lo, o_hi), (o_across_lo, o_across_hi)) = extents(o, along);
            if o_across_lo.max(across_lo) >= o_across_hi.min(across_hi) {
                continue;
            }
            let distance = if after { o_lo - hi } else { lo - o_hi };
            if distance < 0.0 {
                continue;
            }
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, *o));
            }
        }
        best.map(|(_, o)| o)
    }

    /// The nearest target of a kind in `kinds` among the lines that run `along` an axis, within `tolerance` of
    /// `value` across them; [`SnapTargets::nearest`] is this with [`SnapKinds::ALL`].
    pub fn nearest_of(&self, along: Axis, value: f64, tolerance: f64, kinds: SnapKinds) -> Option<SnapTarget> {
        self.nearest_within(along, value, None, tolerance, kinds)
    }

    /// [`nearest_of`](Self::nearest_of) that also takes the query's extent `across` the other axis: a target with a
    /// span catches only a point or box overlapping that span there, and a target with a
    /// [`pull_extent`](SnapTarget::pull_extent) only one inside that extent (with or without a span); without
    /// `across`, or for a target with neither, it is `nearest_of`.
    pub fn nearest_within(&self, along: Axis, value: f64, across: Option<(f64, f64)>, tolerance: f64, kinds: SnapKinds) -> Option<SnapTarget> {
        self.nearest_where(along, value, tolerance, kinds, |t| reaches(t, across, self.past_spans))
    }

    /// [`nearest_of`](Self::nearest_of) for a point or box at `across` on the other axis: a target's span does not limit
    /// it, as in `nearest_of`, but its [`pull_extent`](SnapTarget::pull_extent) does.
    pub fn nearest_at(&self, along: Axis, value: f64, across: (f64, f64), tolerance: f64, kinds: SnapKinds) -> Option<SnapTarget> {
        self.nearest_where(along, value, tolerance, kinds, |t| reaches(t, Some(across), true))
    }

    /// The nearest target [`nearest_of`](Self::nearest_of) finds among those `catches` accepts.
    fn nearest_where(&self, along: Axis, value: f64, tolerance: f64, kinds: SnapKinds, catches: impl Fn(&SnapTarget) -> bool) -> Option<SnapTarget> {
        let mut best: Option<(f64, SnapTarget)> = None;
        let caught = |t: &&SnapTarget| t.along == along && kinds.contains(t.kind) && catches(t);
        for target in self.targets.iter().filter(caught) {
            let distance = (target.position - value).abs();
            if distance > tolerance {
                continue;
            }
            // A guide wins a tie, as in Photoshop.
            let better = best.is_none_or(|(d, t)| {
                distance < d - TIE || ((distance - d).abs() <= TIE && target.kind == SnapKind::Guide && t.kind != SnapKind::Guide)
            });
            if better {
                best = Some((distance, *target));
            }
        }
        best.map(|(_, target)| target)
    }

    /// The nearest target among the lines that run `along` an axis, within `tolerance` of `value` across them.
    pub fn nearest(&self, along: Axis, value: f64, tolerance: f64) -> Option<SnapTarget> {
        self.nearest_of(along, value, tolerance, SnapKinds::ALL)
    }

    /// `point` snapped on each axis independently, with the lines to draw.
    pub fn snap_point(&self, point: Point, tolerance: f64) -> (Point, Vec<SnapLine>) {
        self.snap_point_of(point, tolerance, SnapKinds::ALL)
    }

    /// [`snap_point`](Self::snap_point) to the targets of a kind in `kinds` only (a Distort corner snaps to guides
    /// only); a target with a [`pull_extent`](SnapTarget::pull_extent) holds only where the point lands within it.
    /// A point settles on both axes by the rule of [`snap_both`]: x from the raw y, then y from that x; if the x target
    /// does not pull at the snapped y, x is looked up again at that y, and both hold there where y is still the same,
    /// else only x snaps and y stays raw.
    ///
    /// Public: craft-ui-canvas's `Snap::point` filters through it.
    pub fn snap_point_of(&self, point: Point, tolerance: f64, kinds: SnapKinds) -> (Point, Vec<SnapLine>) {
        let x_at = |y: f64| self.nearest_within(Axis::Y, point.x, Some((y, y)), tolerance, kinds);
        let y_at = |x: f64| self.nearest_within(Axis::X, point.y, Some((x, x)), tolerance, kinds);
        let x0 = x_at(point.y);
        let x = x0.map_or(point.x, |t| t.position);
        let y0 = y_at(x);
        let y = y0.map_or(point.y, |t| t.position);
        let x_holds = x0.is_none_or(|t| self.nearest_at(Axis::Y, t.position, (y, y), 0.0, kinds).is_some());
        let (x, y) = if x_holds {
            (x0, y0)
        } else {
            let next_x = x_at(y);
            let settled = next_x.map_or(point.x, |t| t.position);
            let next_y = y_at(settled);
            if next_y.map_or(point.y, |t| t.position) == y { (next_x, next_y) } else { (x0, None) }
        };
        let out = Point::new(x.map_or(point.x, |t| t.position), y.map_or(point.y, |t| t.position));
        let mut lines = Vec::new();
        lines.extend(x.map(|t| line(&t, out.y, out.y)));
        lines.extend(y.map(|t| line(&t, out.x, out.x)));
        (out, lines)
    }

    /// Every line of a kind in `kinds` within `tolerance` of `point`, guides first, for a point that can only move along
    /// a path of its own and so may miss the nearest line's extent. The spans are looked up at `point` itself, on both
    /// axes, and each line keeps its target's own span: [`line_to`](Self::line_to) draws it to where the point lands.
    ///
    /// Public: craft-ui-canvas's `Snap::lines_in_reach` filters through it.
    pub fn lines_near(&self, point: Point, tolerance: f64, kinds: SnapKinds) -> Vec<SnapLine> {
        let near = |t: &SnapTarget| {
            let (value, along) = if t.along == Axis::Y { (point.x, point.y) } else { (point.y, point.x) };
            let caught = kinds.contains(t.kind) && (t.position - value).abs() <= tolerance && reaches(t, Some((along, along)), self.past_spans);
            caught.then_some(SnapLine { along: t.along, position: t.position, kind: t.kind, span: t.span })
        };
        let mut lines: Vec<SnapLine> = self.targets.iter().filter_map(near).collect();
        lines.sort_by_key(|line| line.kind != SnapKind::Guide);
        lines
    }

    /// `line` (of [`lines_near`](Self::lines_near)) drawn to a point on it, or `None` where the point lies beside the
    /// span and the targets do not [reach past theirs](Self::reach_past_spans).
    pub fn line_to(&self, line: &SnapLine, point: Point) -> Option<SnapLine> {
        let at = if line.along == Axis::Y { point.y } else { point.x };
        match line.span {
            Some((lo, hi)) if !self.past_spans && (at < lo - TIE || hi + TIE < at) => None,
            span => Some(SnapLine { span: span.map(|(lo, hi)| (lo.min(at), hi.max(at))), ..*line }),
        }
    }

    /// The offset that moves `rect` so its nearest edge or centre meets a target on each axis,
    /// with the lines to draw. Edges win over centres at equal distance.
    pub fn snap_rect(&self, rect: Rect, tolerance: f64) -> (Vec2, Vec<SnapLine>) {
        self.snap_rect_of(rect, tolerance, SnapKinds::ALL)
    }

    /// [`snap_rect`](Self::snap_rect) to the targets of a kind in `kinds` only (moving a selection skips the selection's
    /// own edges); a target with a [`pull_extent`](SnapTarget::pull_extent) holds only where the rect lands on it: one
    /// that the other axis's snap moves the rect off is dropped, and the other axis keeps its snap.
    ///
    /// Public: craft-ui-canvas's `Snap::rect` filters through it.
    pub fn snap_rect_of(&self, rect: Rect, tolerance: f64, kinds: SnapKinds) -> (Vec2, Vec<SnapLine>) {
        self.snap_rect_anchors(rect, tolerance, kinds, true, &[Axis::Y, Axis::X])
    }

    /// [`snap_rect_of`](Self::snap_rect_of) by the rect's edges only, never its centre, and only to the lines that run
    /// along an axis in `along` (`Axis::Y` lines move it across x): an object whose centre is no alignment (a frame
    /// moved onto other layers' edges), or one held to a single direction of motion (moved with Shift).
    pub fn snap_rect_edges_of(&self, rect: Rect, tolerance: f64, kinds: SnapKinds, along: &[Axis]) -> (Vec2, Vec<SnapLine>) {
        self.snap_rect_anchors(rect, tolerance, kinds, false, along)
    }

    fn snap_rect_anchors(&self, rect: Rect, tolerance: f64, kinds: SnapKinds, centres: bool, alongs: &[Axis]) -> (Vec2, Vec<SnapLine>) {
        let rect = rect.abs();
        let across = |along: Axis| match along {
            Axis::Y => (rect.x0, rect.x1, (rect.y0, rect.y1)),
            Axis::X => (rect.y0, rect.y1, (rect.x0, rect.x1)),
        };
        let anchors_of = |along: Axis| {
            let (lo, hi, _) = across(along);
            // Edges before the centre, so an edge wins a tie.
            let all = [(SnapAnchor::LowEdge, lo), (SnapAnchor::HighEdge, hi), (SnapAnchor::Center, (lo + hi) / 2.0)];
            if centres { all.to_vec() } else { all[..2].to_vec() }
        };
        // Per axis: every edge or centre target in reach, nearest first, and the one picked.
        #[derive(Clone)]
        struct Pick {
            along: Axis,
            candidates: Vec<f64>,
            choice: Option<usize>,
            gap: Option<f64>,
        }
        impl Pick {
            fn offset(&self) -> Option<f64> {
                self.gap.or_else(|| self.choice.map(|i| self.candidates[i]))
            }
        }
        let mut picks: Vec<Pick> = Vec::new();
        for &along in alongs {
            let (_, _, other) = across(along);
            let mut found: Vec<(f64, usize, bool, usize)> = Vec::new();
            for (anchor_index, &(anchor, at)) in anchors_of(along).iter().enumerate() {
                for (target_index, t) in self.targets.iter().enumerate() {
                    if t.along != along || !kinds.contains(t.kind) || !t.takes(anchor) || !reaches(t, Some(other), self.past_spans) {
                        continue;
                    }
                    let d = t.position - at;
                    if d.abs() > tolerance {
                        continue;
                    }
                    found.push((d, anchor_index, t.kind != SnapKind::Guide, target_index));
                }
            }
            found.sort_by(|a, b| a.0.abs().total_cmp(&b.0.abs()).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)).then_with(|| a.3.cmp(&b.3)));
            found.dedup_by(|a, b| (a.0 - b.0).abs() <= TIE);
            let candidates: Vec<f64> = found.into_iter().map(|(d, ..)| d).collect();
            let choice = (!candidates.is_empty()).then_some(0);
            picks.push(Pick { along, candidates, choice, gap: None });
        }
        // Then an equal-gap offset where that pulls nearer: equal spacing pulls a little further than an edge, and an
        // edge or centre as near or nearer wins. Its neighbours are looked up where the box is and where the other
        // axis's snap moves it, which can bring the box level with a run.
        if self.equal_gap_pull && kinds.contains(SnapKind::LayerEdge) {
            let reach = tolerance * EQUAL_GAP_PX / SNAP_PX;
            let plain: Vec<(Axis, Option<f64>)> = picks.iter().map(|pick| (pick.along, pick.offset())).collect();
            for pick in &mut picks {
                let gap_axis = across_axis(pick.along);
                let mut shift = Vec2::ZERO;
                for &(along, best) in &plain {
                    if along != pick.along
                        && let Some(d) = best
                    {
                        match along {
                            Axis::Y => shift.x = d,
                            Axis::X => shift.y = d,
                        }
                    }
                }
                let mut gap: Option<f64> = None;
                let mut offsets = self.equal_gap_offsets(&rect, gap_axis);
                if shift != Vec2::ZERO {
                    offsets.extend(self.equal_gap_offsets(&(rect + shift), gap_axis));
                }
                let best = pick.offset();
                for d in offsets {
                    if d.abs() <= reach && gap.or(best).is_none_or(|b| d.abs() < b.abs() - TIE) {
                        gap = Some(d);
                    }
                }
                pick.gap = gap;
            }
        }
        let delta_of = |picks: &[Pick]| {
            let mut delta = Vec2::ZERO;
            for pick in picks {
                let Some(d) = pick.offset() else { continue };
                match pick.along {
                    Axis::Y => delta.x = d,
                    Axis::X => delta.y = d,
                }
            }
            delta
        };
        // Whether `t` meets `anchor` of the box, now at `at`, with the box landing at `landed`.
        let meets = |t: &SnapTarget, along: Axis, anchor: SnapAnchor, at: f64, landed: Rect| {
            t.along == along
                && kinds.contains(t.kind)
                && t.takes(anchor)
                && (t.position - at).abs() < 1e-6
                && reaches(t, Some(across(along).2), self.past_spans)
                && pulls_at(t, extents(&landed, along).0)
        };
        // Whether a target still meets the box snapped by `d` across the lines that run `along`, landing at `landed`.
        let holds = |along: Axis, d: f64, landed: Rect| {
            let anchors = anchors_of(along);
            self.targets.iter().any(|t| anchors.iter().any(|&(anchor, at)| meets(t, along, anchor, at + d, landed)))
        };
        // A snap counts only where the box lands with both axes snapped: the other axis's snap can move it off an equal
        // gap's run or past the extent a target pulls in. A gap that no longer holds falls back to the edge or centre
        // snap, and those dropped so far are judged again without it. Of edge and centre snaps that no longer hold, the
        // farther goes first, as its going can bring the other back; the axis then tries its next target in reach, and
        // only if none holds is it left unsnapped. Every pass but the last advances a snap or drops a gap, so this ends.
        let first = picks.clone();
        loop {
            let landed = rect + delta_of(&picks);
            let mut changed = false;
            for pick in &mut picks {
                if pick.gap.is_some() && !self.makes_equal_gaps(landed, across_axis(pick.along)) {
                    pick.gap = None;
                    changed = true;
                }
            }
            if changed {
                for (pick, was) in picks.iter_mut().zip(&first) {
                    pick.choice = was.choice;
                }
            } else {
                let lost = picks
                    .iter()
                    .enumerate()
                    .filter(|(_, pick)| pick.gap.is_none() && pick.choice.is_some_and(|i| !holds(pick.along, pick.candidates[i], landed)))
                    .max_by(|(_, a), (_, b)| {
                        let abs = |pick: &Pick| pick.choice.map_or(0.0, |i| pick.candidates[i].abs());
                        abs(a).total_cmp(&abs(b))
                    })
                    .map(|(index, _)| index);
                match lost {
                    Some(index) => {
                        let pick = &mut picks[index];
                        let next = pick.choice.unwrap() + 1;
                        pick.choice = (next < pick.candidates.len()).then_some(next);
                    }
                    None => break,
                }
            }
        }
        // The other way round: a gap that the other axis's snap moved the box off comes back where that snap was then
        // dropped, if everything holds with it.
        if picks.iter().zip(&first).any(|(pick, was)| pick.choice.is_none() && was.choice.is_some()) {
            for (i, was) in first.iter().enumerate() {
                let mut again = picks.clone();
                let Some(pick) = again.get_mut(i).filter(|pick| pick.gap.is_none() && was.gap.is_some()) else { continue };
                pick.gap = was.gap;
                let landed = rect + delta_of(&again);
                let stands = again.iter().all(|pick| match pick.gap {
                    Some(_) => self.makes_equal_gaps(landed, across_axis(pick.along)),
                    None => pick.offset().is_none_or(|d| holds(pick.along, d, landed)),
                });
                if stands {
                    picks = again;
                }
            }
        }
        let delta = delta_of(&picks);
        let landed = rect + delta;
        let mut lines = Vec::new();
        // The centre guides, drawn once both axes have snapped: their end is the box's centre where it lands.
        let mut centre_hits = Vec::new();
        for pick in &picks {
            let Some(d) = pick.offset() else { continue };
            let along = pick.along;
            let (_, _, other) = across(along);
            for (anchor, at) in anchors_of(along) {
                let moved = at + d;
                let hit = self.targets.iter().filter(|t| meets(t, along, anchor, moved, landed)).min_by_key(|t| u8::from(t.kind != SnapKind::Guide));
                if let Some(t) = hit {
                    if anchor == SnapAnchor::Center {
                        centre_hits.push((lines.len(), *t));
                    }
                    lines.push(line(t, other.0, other.1));
                }
            }
        }
        for (at, t) in centre_hits {
            let (a, b) = match t.along {
                Axis::Y => (landed.y0, landed.y1),
                Axis::X => (landed.x0, landed.x1),
            };
            if let (Some(centre), Some(slot)) = (centre_line(&t, a, b), lines.get_mut(at)) {
                *slot = centre;
            }
        }
        (delta, lines)
    }
}

/// The axis across `along`: a line running along `Axis::Y` (vertical) is placed on `Axis::X`.
pub const fn across_axis(along: Axis) -> Axis {
    match along {
        Axis::X => Axis::Y,
        Axis::Y => Axis::X,
    }
}

/// The document direction a line running `along` an axis moves in: x for a line along `Axis::Y`. A screen caller
/// maps it through `CanvasView::map_vec`; `resize_cursor` takes it as is.
pub fn motion_across(along: Axis) -> Vec2 {
    let x = match along {
        Axis::X => 0.0,
        Axis::Y => 1.0,
    };
    Vec2::new(x, 1.0 - x)
}

/// The coordinate of `p` a line running `along` an axis is placed by: x for a line along `Axis::Y`.
pub const fn coordinate_across(along: Axis, p: Point) -> f64 {
    match along {
        Axis::X => p.y,
        Axis::Y => p.x,
    }
}

/// The bounding rectangle of `rects`, or `None` for none.
// pc: crates/engine/src/snap.rs:278 `union`.
pub fn union(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|a, b| a.union(b))
}
