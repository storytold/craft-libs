//! [`PerspectiveCropQuad`]: the Perspective Crop tool's quad, a canvas control. Its corners and its inside are parts in
//! the canvas's arena; the perspective grid shows while the quad can be committed.

use craft_behavior::geometry::{Homography, SnapSuspend, screen_step};
use craft_behavior::kurbo::{Point, Rect as DocRect, Size, Vec2 as DocVec};
use craft_behavior::{
    CanvasView, CursorIcon, CursorPriority, GesturePhase, HitLevel, HitPriority, HitShape, Intent, Metrics, NavShape, PaintedCursor, PartKey,
    PartRef, PointerButton, PressPhase, Roving, Sense,
};
use craft_keymap::Mods;
use craft_theme::variant::Tone;
use craft_ui::canvas::{CanvasSpace, CanvasStyle, CropShield, NUDGE, NUDGE_FAR, Snap, canvas_snap, canvas_space, paint_outside};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{HandleShape, PaintShape, StrokeWidth};
use craft_ui::runtime::env::{EnvView, Label};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, DataColor, HandleLook, StyleColor, StyleCx};
use egui::{Pos2, Rect, Response, Vec2};

use super::words::CropWords;

/// The quad of a perspective crop in document units, its corners in the order of the crop's top left, top right,
/// bottom right, bottom left; `None` before one is drawn.
pub type PerspectiveQuad = Option<[Point; 4]>;

/// Fewest and most grid steps along a side.
const GRID_STEPS: (usize, usize) = (2, 12);
/// The grid's target cell side, in handle sides.
const GRID_CELL: f32 = 4.0;
/// How far the grid lines fade towards the canvas colour.
const GRID_FADE: f32 = 0.6;

/// The whole quad as a part: a press inside moves it.
const INSIDE: PartKey = PartKey::new("quad");
/// A corner of the quad: `CORNER.at(i)` with `i` counted clockwise from the top left.
const CORNER: PartKey = PartKey::new("corner");
/// The midpoint handle of an edge: `EDGE.at(i)` for the edge from corner `i` to the next.
const EDGE: PartKey = PartKey::new("edge");
/// Everything outside the quad: a drag there turns it. `OUTSIDE.at(i)` takes the primary presses with the modifiers
/// `outside_mods(i)`, so a press of another button passes to the canvas below.
const OUTSIDE: PartKey = PartKey::new("outside");

const CORNERS: u64 = 4;
/// The outside parts: one for each set of the four modifiers.
const OUTSIDE_PARTS: u64 = 16;

/// The modifiers the outside part `at` takes a primary press with: each bit of `at` is one modifier.
fn outside_mods(at: u64) -> Mods {
    Mods { cmd: at & 1 != 0, ctrl: at & 2 != 0, alt: at & 4 != 0, shift: at & 8 != 0 }
}

/// The style of the perspective crop quad.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PerspectiveCropStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The squares at the corners and at the middles of the edges.
    pub handle: HandleLook,
    /// The outline of a quad that can be committed.
    pub line: StyleColor,
    /// Under the outline.
    pub halo: StyleColor,
    /// The outline of a quad that cannot be committed.
    pub invalid: StyleColor,
    /// A perspective grid line: the white of the handles on the document, faded towards the canvas.
    pub grid: StyleColor,
    /// Reach of a corner and of an edge's middle in screen points: change it with `handle`.
    pub reach: f32,
    /// Screen points of the longest side per grid step.
    pub grid_step: f32,
    /// The canvas colour the shield may match.
    #[style(closed = "the shield takes the colour of the canvas under it: change `CanvasStyle::surface` app-wide or in a scope")]
    canvas: StyleColor,
}

impl PerspectiveCropStyle {
    /// The style in the theme of `cx`: the quad's, and the tool's preview of it.
    pub(super) fn of(cx: &StyleCx<'_>) -> Self {
        let tokens = cx.tokens;
        let handle = cx.handle();
        PerspectiveCropStyle {
            metrics: Metrics::new().min_size(Vec2::splat(handle.side)),
            handle,
            line: cx.color(tokens.color.overlay.line),
            halo: cx.color(tokens.color.overlay.halo),
            invalid: cx.tone(Tone::Bad),
            grid: craft_theme::Mix::mix(cx.color(tokens.color.overlay.handle_fill), cx.color(tokens.color.surface.canvas), GRID_FADE),
            reach: tokens.size.hit.target,
            grid_step: tokens.size.handle.md * GRID_CELL,
            canvas: CanvasStyle::ground(cx),
        }
    }
}

/// What a drag does to the quad.
#[derive(Clone, Copy, Debug)]
enum Grab {
    /// Moves corner `index`; `offset` is the press's distance from it.
    Corner { index: usize, offset: DocVec },
    /// Moves edge `index` (from corner `index` to the next) by its midpoint handle.
    Edge { index: usize },
    /// Moves the whole quad.
    Move,
    /// Turns the quad about its centre, from a press outside it.
    Turn,
}

/// The part a press landed on.
#[derive(Clone, Copy, Debug)]
enum Pressed {
    Corner(usize),
    Edge(usize),
    Inside,
    Outside,
}

/// Every part a press can land on, with what it is pressed as.
fn grabs() -> impl Iterator<Item = (PartRef, Pressed)> {
    [(PartRef::from(INSIDE), Pressed::Inside)]
        .into_iter()
        .chain((0..OUTSIDE_PARTS).map(|at| (OUTSIDE.at(at), Pressed::Outside)))
        .chain((0..CORNERS).map(|at| (CORNER.at(at), Pressed::Corner(at as usize))))
        .chain((0..CORNERS).map(|at| (EDGE.at(at), Pressed::Edge(at as usize))))
}

/// Where the pointer is on the quad, which is what a drag from there does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PerspectiveCropZone {
    /// Inside the quad: a drag moves it.
    Inside,
    /// On a corner or an edge midpoint: a drag reshapes the quad.
    Handle,
    /// Outside the quad: a drag turns it.
    Outside,
}

impl From<Grab> for PerspectiveCropZone {
    fn from(grab: Grab) -> Self {
        match grab {
            Grab::Corner { .. } | Grab::Edge { .. } => PerspectiveCropZone::Handle,
            Grab::Move => PerspectiveCropZone::Inside,
            Grab::Turn => PerspectiveCropZone::Outside,
        }
    }
}

/// A drag in progress, kept between passes.
#[derive(Clone, Copy, Debug)]
struct Drag {
    grab: Grab,
    /// The quad at the press.
    at_press: [Point; 4],
    /// The press in document space.
    from: Point,
}

/// What a pass leaves for the next.
#[derive(Clone, Default)]
struct Live {
    drag: Option<Drag>,
    /// A press still held is spent: the runtime cancelled the edit under it (an undo or a change of the host's value),
    /// or the host removed the quad, whether or not the press was dragging yet. It drags and commits nothing, its
    /// release included.
    cancelled: bool,
}

/// What the quad reports beyond the edit.
#[derive(Clone, Debug, Default)]
struct Report {
    apply: bool,
    discard: bool,
    /// A corner or the whole quad is being dragged: Auto Adjust Opacity lightens the shield.
    dragging: bool,
    zone: Option<PerspectiveCropZone>,
}

/// The Perspective Crop tool's quad over the host's document, as Photoshop's Perspective Crop: the user marks four
/// corners on a skewed object, and on commit the host maps the quad onto an upright rectangle. The control draws the
/// quad and its perspective grid and takes the gestures on an existing quad; [`PerspectiveCropTool`](super::PerspectiveCropTool)
/// draws a new one. The mapping, the W x H fields and the document step stay in the app.
///
/// - The corner nearest the pointer within its reach moves alone, keeping the press offset; inside moves the quad.
/// - Each edge has a handle at its midpoint, below the corners where both reach. Dragging it moves the edge: its two
///   corners slide along their sides by the same fraction of each side, the one that carries the midpoint with the
///   drag, so each corner stays on the line through its side; sides of no length move the edge straight. Shift scales
///   the whole quad about the opposite edge's centre; Alt moves the opposite edge the other way.
/// - A drag outside the quad turns it about the mean of its corners by the change of the pointer's angle around it.
/// - While the canvas snaps to document bounds, a dragged corner within eight screen points of a document edge on an
///   axis lands on that edge instead of keeping the press offset there; the reach is measured on screen along each
///   axis, so it is the same on a view whose document unit is not square. Ctrl (⌘ on the Mac) held at a step inverts
///   View > Snap for that step; it changes nothing else about the drag. An edge drag snaps its midpoint the same way.
/// - Shift on a corner drag keeps the axis the pointer moved less along; Alt on a corner of an upright quad moves the
///   neighbouring corners too, so it stays a rectangle.
/// - With a `shield` the document outside a valid quad is dimmed, under the grid.
/// - With `bounds` a drag or an arrow key stops each corner it moves at the bounds' edge; a whole-quad move stops when
///   its farthest corner reaches the edge, so the quad keeps its shape. The shield then dims the bounds outside the
///   quad.
/// - The corners stay where the user puts them: a quad wound counter-clockwise (a box flipped on one axis) applies
///   mirrored, a box turned half way round applies upside down.
/// - A quad that is not convex draws in the invalid colour without the grid and cannot be committed.
/// - The quad, its corners and its edges are one Tab stop. Page Down and Page Up pick the whole quad, a corner or an
///   edge; the arrows move the picked corner or edge (1 document unit, Shift 10), or the whole quad when it is picked. Enter applies a valid quad.
///   Esc cancels a drag, else discards.
/// - The quad holds the canvas's session (`KeyUse::session`): with the canvas focused or nothing focused, Enter, Esc
///   and the arrows reach it before the tool, and the arrows move the whole quad.
/// - Nothing mirrors in a right-to-left interface: the quad is the document's.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control)]
pub struct PerspectiveCropQuad<'a> {
    #[common]
    common: Common,
    quad: Bind<'a, PerspectiveQuad>,
    /// Whether a valid quad shows its perspective grid (Show Grid).
    #[prop]
    show_grid: bool,
    /// The shield painted over the document outside a valid quad; `None` paints none.
    #[prop]
    shield: Option<CropShield>,
    /// The rectangle every corner stays inside while dragged or moved by keys, in document units; the shield covers it
    /// outside the quad. `None` leaves the corners unbounded and shields the whole document.
    #[prop]
    bounds: Option<DocRect>,
    report: Report,
}

impl<'a> PerspectiveCropQuad<'a> {
    /// A quad named `label` over `quad`, in document units.
    pub fn new(label: impl Into<Label>, quad: Bind<'a, PerspectiveQuad>) -> Self {
        PerspectiveCropQuad { common: Common::new(), quad, show_grid: true, shield: None, bounds: None, report: Report::default() }.label(label)
    }
}

/// What the quad reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PerspectiveCropOutput {
    /// A drag (`Begin` on the first move, `Commit` on release; Esc cancels it) or an arrow key's `Set`.
    pub edit: EditResponse<PerspectiveQuad>,
    /// Enter while the quad is convex ([`is_valid`]).
    pub apply: bool,
    /// Esc with no drag.
    pub discard: bool,
    /// The corner the keys act on, picked by the pointer or the Page keys; `None` for the whole quad.
    pub picked: Option<usize>,
    /// A corner, an edge or the whole quad is being dragged or turned.
    pub dragging: bool,
    /// What the running drag does, or, with none, what one from the pointer's place would do; `None` with no quad
    /// shown, and with no drag while the pointer is not over the canvas.
    pub zone: Option<PerspectiveCropZone>,
}

impl Outcome for PerspectiveCropOutput {
    type Value = PerspectiveQuad;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// How the quad maps the document: the canvas's space, or, in a canvas with no view, the shown rect at one to one from
/// its top left.
fn space_of(env: &EnvView<'_>, rect: Rect) -> CanvasSpace {
    canvas_space(env).unwrap_or_else(|| {
        let center = Point::new(f64::from(rect.width()) / 2.0, f64::from(rect.height()) / 2.0);
        CanvasSpace::new(CanvasView::new(rect, center, 1.0), 1.0)
    })
}

/// The quad to show: the value, or none while it is mixed or not finite.
fn shown(value: Option<&PerspectiveQuad>) -> Option<[Point; 4]> {
    value.copied().flatten().filter(finite)
}

/// Whether `q` is an upright rectangle in quad order: top left, top right, bottom right, bottom left.
fn upright(q: &[Point; 4]) -> bool {
    let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
    same(q[0].y, q[1].y) && same(q[1].x, q[2].x) && same(q[2].y, q[3].y) && same(q[3].x, q[0].x)
}

/// Snaps the dragged corner of a Perspective Crop to the nearest document edge on each axis.
/// The handle and box end reach eight screen points on each axis, at that axis's zoom, so a view whose document unit
/// is not square reaches as far on screen along x as along y; new-box presses keep the canvas's usual reach.
pub(super) fn snap_dragged_corner(point: Point, document: Option<Size>, view: &CanvasView) -> Point {
    document.map_or(point, |size| BoundSnap { size, view }.point(point))
}

/// The document bounds a handle drag snaps to: the document's size, and the view that sets the reach.
#[derive(Clone, Copy)]
struct BoundSnap<'v> {
    size: Size,
    view: &'v CanvasView,
}

impl BoundSnap<'_> {
    /// The reach along x and y in document units: eight screen points at each axis's zoom.
    fn reach(&self) -> DocVec {
        DocVec::new(8.0 / self.view.zoom_x(), self.view.doc_len(8.0))
    }

    /// The document edge each axis of `point` is within reach of, on that axis; `None` where it is not.
    fn edges(&self, point: Point) -> [Option<f64>; 2] {
        let reach = self.reach();
        let axis = |position: f64, length: f64, reach: f64| {
            if !length.is_finite() || length <= 0.0 {
                return None;
            }
            let edge = if position <= length / 2.0 { 0.0 } else { length };
            ((position - edge).abs() <= reach).then_some(edge)
        };
        [axis(point.x, self.size.width, reach.x), axis(point.y, self.size.height, reach.y)]
    }

    /// `point` on the edges it reaches.
    fn point(&self, point: Point) -> Point {
        let [x, y] = self.edges(point);
        Point::new(x.unwrap_or(point.x), y.unwrap_or(point.y))
    }

    /// Whether `to` is within reach of `from` on both axes.
    fn within(&self, from: Point, to: Point) -> bool {
        let reach = self.reach();
        (to.x - from.x).abs() <= reach.x && (to.y - from.y).abs() <= reach.y
    }
}

/// Whether a handle drag with `mods` held at this step snaps to the document bounds, which needs View > Snap To >
/// Document Bounds on. With the Control suspend key (the default), Ctrl (⌘ on the Mac, `Mods::cmd`) inverts View >
/// Snap for the step: Snap on with it held does not snap, Snap off with it held does. Any other suspend key only
/// suspends snapping, as on other drags.
fn handle_snaps(snap: &Snap, mods: Mods) -> bool {
    let options = snap.options();
    if !options.document_bounds {
        return false;
    }
    match options.suspend {
        SnapSuspend::Control => options.on != mods.cmd,
        _ => snap.reach(mods, false).is_some(),
    }
}

/// The quad a drag gives with the pointer at document point `to` and `mods` held at this step; it reads only the
/// step's own modifiers, so a released key puts the quad back as the press had it.
///
/// - Shift keeps the press position's coordinate of the corner on the axis the drag moved less along.
/// - Alt on a corner of an upright quad moves the two neighbouring corners one coordinate each, so it stays a
///   rectangle. The corners stay as they lie when the corner passes the opposite one, so the box flips. A skewed
///   quad's corner moves alone.
fn dragged(drag: &Drag, to: Point, mods: Mods, snap: Option<BoundSnap<'_>>) -> [Point; 4] {
    match drag.grab {
        Grab::Corner { index, offset } => {
            let from = drag.at_press[index];
            let raw = to - offset;
            let mut target = snap.map_or(raw, |snap| snap.point(raw));
            if mods.shift {
                if (raw.x - from.x).abs() >= (raw.y - from.y).abs() {
                    target.y = from.y;
                } else {
                    target.x = from.x;
                }
            }
            let mut quad = drag.at_press;
            quad[index] = target;
            if mods.alt && upright(&drag.at_press) {
                let (next, prev) = ((index + 1) % 4, (index + 3) % 4);
                // The corner shares its row with one neighbour and its column with the other.
                let (in_row, in_column) = if index % 2 == 0 { (next, prev) } else { (prev, next) };
                quad[in_row].y = target.y;
                quad[in_column].x = target.x;
            }
            quad
        }
        Grab::Edge { index } => {
            let quad = drag.at_press;
            let mid = edge_mid(&quad, index);
            let raw = mid + (to - drag.from);
            let path = if mods.shift { scale_path(&quad, index) } else { edge_path(&quad, index) };
            let by = edge_by(mid, raw, path, snap);
            // Shift scales, Alt is symmetric; with both, Shift (not measured).
            if mods.shift {
                scale_from_edge(quad, index, by)
            } else if mods.alt {
                let mut moved = edge_moved(quad, index, by);
                let opposite = edge_moved(quad, (index + 2) % 4, -by);
                for k in [(index + 2) % 4, (index + 3) % 4] {
                    moved[k] = opposite[k];
                }
                moved
            } else {
                edge_moved(quad, index, by)
            }
        }
        Grab::Move => {
            let by = to - drag.from;
            drag.at_press.map(|p| p + by)
        }
        Grab::Turn => turned(drag.at_press, drag.from, to),
    }
}

/// The midpoint of edge `index` of `q` (from corner `index` to the next).
fn edge_mid(q: &[Point; 4], index: usize) -> Point {
    q[index % 4].midpoint(q[(index + 1) % 4])
}

/// The mean of the corners of `q`.
fn centre(q: &[Point; 4]) -> Point {
    Point::new(q.iter().map(|p| p.x).sum::<f64>() / 4.0, q.iter().map(|p| p.y).sum::<f64>() / 4.0)
}

/// `q` with edge `index` dragged by `by`: its two corners slide along their sides, towards the opposite edge's corners,
/// by the same fraction of each side, the fraction that carries the edge's midpoint with the drag (the drag projected
/// on the midpoint's own path). Each corner stays on the line through its side, so on a quad whose sides differ the
/// two corners move by different amounts. A side of no length, or sides that cancel out, move the edge straight.
fn edge_moved(q: [Point; 4], index: usize, by: DocVec) -> [Point; 4] {
    let (a, b) = (index % 4, (index + 1) % 4);
    let (side_a, side_b) = (q[(a + 3) % 4] - q[a], q[(b + 1) % 4] - q[b]);
    let mut out = q;
    if let Some(path) = edge_path(&q, index) {
        let t = by.dot(path) / path.hypot2();
        out[a] = q[a] + side_a * t;
        out[b] = q[b] + side_b * t;
    } else {
        out[a] = q[a] + by;
        out[b] = q[b] + by;
    }
    out
}

/// The path the midpoint of edge `index` of `q` moves along per unit of slide, the mean of its two sides; `None` when
/// a side has no length or the sides cancel out, so the edge moves straight.
fn edge_path(q: &[Point; 4], index: usize) -> Option<DocVec> {
    let (a, b) = (index % 4, (index + 1) % 4);
    let (side_a, side_b) = (q[(a + 3) % 4] - q[a], q[(b + 1) % 4] - q[b]);
    let path = (side_a + side_b) / 2.0;
    let length2 = path.hypot2();
    (length2.is_finite() && length2 > 1e-9 && side_a.hypot2() > 1e-9 && side_b.hypot2() > 1e-9).then_some(path)
}

/// The path the midpoint of edge `index` of `q` moves along per unit of Shift's scale: from the opposite edge's centre
/// to the midpoint; `None` when they meet.
fn scale_path(q: &[Point; 4], index: usize) -> Option<DocVec> {
    let reach = edge_mid(q, index) - edge_mid(q, index + 2);
    let length2 = reach.hypot2();
    (length2.is_finite() && length2 > 1e-9).then_some(reach)
}

/// The drag of an edge whose midpoint at `mid` is dragged to `raw` and can only move along `path`.
///
/// - With no snap the drag is `raw - mid`, which the edge rules project on the path.
/// - With no path (the edge moves straight) the midpoint snaps as a corner does.
/// - Otherwise, on each axis where `raw` reaches a document edge, the candidate is the step along the path that puts
///   the midpoint on that edge: a projection of the snapped point would lose part of the snap. A candidate farther
///   than the snap reach from where the drag puts the midpoint unsnapped is dropped, so a path almost along the edge
///   does not throw the edge far; of the rest the nearest wins, and with none the drag is not snapped.
fn edge_by(mid: Point, raw: Point, path: Option<DocVec>, snap: Option<BoundSnap<'_>>) -> DocVec {
    let Some(snap) = snap else { return raw - mid };
    let Some(path) = path else { return snap.point(raw) - mid };
    let free = mid + path * ((raw - mid).dot(path) / path.hypot2());
    let [x, y] = snap.edges(raw);
    let along = |edge: Option<f64>, from: f64, step: f64| edge.filter(|_| step.abs() > 1e-9).map(|edge| path * ((edge - from) / step));
    [along(x, mid.x, path.x), along(y, mid.y, path.y)]
        .into_iter()
        .flatten()
        .filter(|by| by.x.is_finite() && by.y.is_finite() && snap.within(free, mid + *by))
        .min_by(|a, b| (mid + *a).distance(free).total_cmp(&(mid + *b).distance(free)))
        .unwrap_or(raw - mid)
}

/// Shift on an edge drag: the whole quad scales by one factor about the centre of the opposite edge, the factor that
/// carries the dragged edge's midpoint with the drag (the drag projected on the line from that centre). A quad whose
/// edges meet in the middle stays as it was.
fn scale_from_edge(q: [Point; 4], index: usize, by: DocVec) -> [Point; 4] {
    let (mid, anchor) = (edge_mid(&q, index), edge_mid(&q, index + 2));
    let reach = mid - anchor;
    let length2 = reach.hypot2();
    if !length2.is_finite() || length2 <= 1e-9 {
        return q;
    }
    let factor = 1.0 + by.dot(reach) / length2;
    q.map(|p| anchor + (p - anchor) * factor)
}

/// A drag outside the quad: all four corners turn about the quad's centre by the change of the pointer's angle around
/// it from `from` to `to`.
fn turned(q: [Point; 4], from: Point, to: Point) -> [Point; 4] {
    let c = centre(&q);
    let angle = (to - c).atan2() - (from - c).atan2();
    let (sin, cos) = angle.sin_cos();
    q.map(|p| {
        let v = p - c;
        c + DocVec::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
    })
}

/// The quad `after` that `grab` made of `before`, kept inside `bounds`.
///
/// - A corner, edge or turn grab clamps each coordinate it moved. A coordinate nothing moved stays as it lies, even outside the
///   bounds: that corner is the caller's. So a click with no drag changes nothing, and Alt's neighbours, clamped from
///   the same coordinate as the corner, keep the rectangle.
/// - A move shifts the whole quad back by the overshoot of its farthest corner on each axis, so it keeps its shape.
/// - Nothing is pushed further out than `before` lay: the allowed range on each axis takes in what `before` covered.
fn clamped(before: &[Point; 4], after: [Point; 4], grab: Grab, bounds: Option<DocRect>) -> [Point; 4] {
    let Some(b) = bounds.map(|b| b.abs()) else { return after };
    match grab {
        Grab::Corner { .. } | Grab::Edge { .. } | Grab::Turn => {
            // `max` then `min` rather than `f64::clamp`, which panics on reversed or NaN limits.
            let keep = |was: f64, to: f64, lo: f64, hi: f64| to.max(lo.min(was)).min(hi.max(was));
            std::array::from_fn(|i| Point::new(keep(before[i].x, after[i].x, b.x0, b.x1), keep(before[i].y, after[i].y, b.y0, b.y1)))
        }
        Grab::Move => {
            let span = |q: &[Point; 4], axis: fn(&Point) -> f64| {
                q.iter().map(axis).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)))
            };
            let x = kept_in(span(before, |p| p.x), span(&after, |p| p.x), b.x0, b.x1);
            let y = kept_in(span(before, |p| p.y), span(&after, |p| p.y), b.y0, b.y1);
            after.map(|p| p + DocVec::new(x, y))
        }
    }
}

/// The shift along one axis that brings the span `after` (min, max) inside `lo..hi`, widened to the span `before`
/// covered: the max side is pulled back first, then the min side while the span fits.
fn kept_in(before: (f64, f64), after: (f64, f64), lo: f64, hi: f64) -> f64 {
    let (lo, hi) = (lo.min(before.0), hi.max(before.1));
    let mut shift = (hi - after.1).min(0.0);
    if after.1 - after.0 <= hi - lo {
        shift += (lo - (after.0 + shift)).max(0.0);
    }
    shift
}

impl PerspectiveCropQuad<'_> {
    /// Starts the drag of the part pressed at screen point `origin`.
    fn begin(cx: &mut Cx<'_, Self>, view: &CanvasView, quad: [Point; 4], pressed: Pressed, origin: Pos2) -> Drag {
        let from = view.to_doc(origin);
        let grab = match pressed {
            Pressed::Corner(index) => Grab::Corner { index, offset: from - quad[index] },
            Pressed::Edge(index) => Grab::Edge { index },
            Pressed::Inside => Grab::Move,
            Pressed::Outside => Grab::Turn,
        };
        cx.begin();
        Drag { grab, at_press: quad, from }
    }

    /// Follows the pointer at screen point `pos`, inside `bounds`.
    fn step(cx: &mut Cx<'_, Self>, space: &CanvasSpace, drag: &Drag, pos: Pos2, mods: Mods, bounds: Option<DocRect>) {
        let snaps = canvas_snap(&cx.env).is_some_and(|snap| handle_snaps(&snap, mods));
        let snap = space.document().filter(|_| snaps).map(|size| BoundSnap { size, view: &space.view });
        let next = clamped(&drag.at_press, dragged(drag, space.view.to_doc(pos), mods, snap), drag.grab, bounds);
        if finite(&next) {
            cx.propose(Some(next));
        }
    }

    /// The keys: Enter, Escape and the arrows, on the focused part or, with no part focused, the whole quad.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, view: &CanvasView, quad: [Point; 4]) {
        let picked = cx.active_part().and_then(|part| Some((part.key, part.index? as usize)));
        if cx.intents().take(Intent::Submit) {
            self.report.apply = is_valid(&quad);
        }
        if cx.intents().take(Intent::Cancel) {
            self.report.discard = true;
        }
        let mut now = quad;
        while let Some((direction, mods)) = cx.intents().take_nudge() {
            let distance = if mods.shift { NUDGE_FAR } else { NUDGE };
            let by = screen_step(view, DocVec::new(f64::from(direction.x), f64::from(direction.y)) * distance);
            let (next, grab) = match picked {
                Some((key, index)) if key == CORNER => {
                    let mut moved = now;
                    moved[index] += by;
                    (moved, Grab::Corner { index, offset: DocVec::ZERO })
                }
                // The keys move a picked edge's two corners straight.
                Some((key, index)) if key == EDGE => {
                    let mut moved = now;
                    moved[index] += by;
                    moved[(index + 1) % 4] += by;
                    (moved, Grab::Edge { index })
                }
                _ => (now.map(|p| p + by), Grab::Move),
            };
            let next = clamped(&now, next, grab, self.bounds);
            if finite(&next) {
                now = next;
            }
        }
        // A nudge into the bounds' edge leaves the quad as it is and sets nothing.
        if now != quad {
            cx.set(Some(now));
        }
    }
}

impl Component for PerspectiveCropQuad<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::CANVAS.with_session();
    type Style = PerspectiveCropStyle;
    type Output = PerspectiveCropOutput;

    fn style(cx: &StyleCx<'_>, _: PerspectiveCropQuadStyleKey) -> PerspectiveCropStyle {
        PerspectiveCropStyle::of(cx)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.reach)
    }

    fn bind(&mut self) -> Option<BindMut<'_, PerspectiveQuad>> {
        Some(self.quad.reborrow())
    }

    /// The quad, its four corners and its four edge midpoints as one roving group, the whole quad first; outside it a
    /// part that turns it.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let space = space_of(&cx.env, rect);
        let Some(quad) = shown(cx.value()) else { return };
        let reach = cx.style.reach;
        let screen = quad.map(|p| space.view.to_screen(p));
        cx.part(INSIDE, HitShape::Polygon(screen.to_vec()))
            .sense(Sense::DRAG | Sense::CLICK | Sense::HOLD_DRAGS | Sense::TAKE_FOCUS)
            .priority(HitPriority::BODY)
            .cursor(CursorIcon::Move)
            .focusable()
            .selected();
        for (at, corner) in screen.into_iter().enumerate() {
            cx.part(CORNER.at(at as u64), HitShape::circle(corner, reach))
                .sense(Sense::DRAG | Sense::TAKE_FOCUS)
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .cursor(PaintedCursor::arrow(false))
                .focusable();
        }
        // Below the corners, so a corner wins where both reach.
        for at in 0..CORNERS {
            let mid = space.view.to_screen(edge_mid(&quad, at as usize));
            cx.part(EDGE.at(at), HitShape::circle(mid, reach))
                .sense(Sense::DRAG | Sense::TAKE_FOCUS)
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .cursor(PaintedCursor::arrow(false))
                .focusable();
        }
        // One part per modifier set, each taking only primary presses with those modifiers: a middle press (the
        // canvas's pan) reaches the background below, and a turn starts with any modifiers held.
        for at in 0..OUTSIDE_PARTS {
            cx.part(OUTSIDE.at(at), HitShape::Rect(rect))
                .sense(Sense::DRAG)
                .priority(HitPriority::new(HitLevel::Background, u8::MAX))
                .primary_modifiers(outside_mods(at))
                .pointer_only("the corners' arrow keys reshape the quad; the app's command sets its corners");
        }
        cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let space = space_of(&cx.env, cx.rect);
        let mut live = cx.memory::<Live>().clone();
        let Some(quad) = shown(cx.value()) else {
            // A press does not outlast its quad: one still held, dragging or not yet past slop, is cancelled, so a quad
            // shown again under it does not move.
            live.cancelled = grabs().any(|(part, _)| cx.part_if_declared(part).is_some_and(|result| result.press.phase.button_down()));
            live.drag = None;
            *cx.memory::<Live>() = live;
            return;
        };
        let view = space.view;
        let bounds = self.bounds;
        // The drag ends with its cancelled edit, and its press changes nothing until it is released.
        if matches!(cx.gesture(), Some(GesturePhase::Cancel)) {
            live.drag = None;
            live.cancelled = true;
        }
        let mut held = false;
        let mut turn_at = None;
        for (part, pressed) in grabs() {
            let Some(result) = cx.part_if_declared(part) else { continue };
            let press = result.press;
            held |= press.phase.button_down();
            if live.cancelled {
                continue;
            }
            // Only this pass's own modifiers apply: a second pass of the frame reads the same press state.
            let mods = press.mods;
            match press.phase {
                PressPhase::DragStart { start, pos, .. } if start.button == PointerButton::Primary => {
                    let drag = Self::begin(cx, &view, quad, pressed, start.origin);
                    Self::step(cx, &space, &drag, pos, mods, bounds);
                    live.drag = Some(drag);
                    turn_at = turn_at.or(matches!(pressed, Pressed::Outside).then_some(pos));
                }
                PressPhase::Drag { pos, .. } => {
                    if let Some(drag) = live.drag {
                        Self::step(cx, &space, &drag, pos, mods, bounds);
                        turn_at = turn_at.or(matches!(drag.grab, Grab::Turn).then_some(pos));
                    }
                }
                PressPhase::Release { start, pos, click: false, .. } => {
                    // A press that moved and ended before a pass saw it start still drags from where it was pressed.
                    let drag = match live.drag.take() {
                        Some(drag) => Some(drag),
                        None if start.button == PointerButton::Primary => Some(Self::begin(cx, &view, quad, pressed, start.origin)),
                        None => None,
                    };
                    if let Some(drag) = drag {
                        Self::step(cx, &space, &drag, pos, mods, bounds);
                        cx.commit();
                    }
                }
                PressPhase::Cancel { .. } => live.drag = None,
                _ => {}
            }
        }
        // The cancelled press ends with its release (or its own cancel), which the loop above has now passed.
        live.cancelled &= held;
        // The turn pointer bends round the corner nearest the pointer outside the quad, and stays during a turn.
        let hovered = (0..OUTSIDE_PARTS).find_map(|at| cx.hover_pos(OUTSIDE.at(at)));
        if let Some(at) = hovered.or(turn_at) {
            let screen = quad.map(|p| view.to_screen(p));
            let nearest = screen.into_iter().min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
            if let Some(corner) = nearest {
                cx.cursor(PaintedCursor::turn(corner - at), CursorPriority::Part);
            }
        }
        self.report.dragging = live.drag.is_some();
        // Only whether a part is hovered: `hover_pos` would run a pass on every move over it.
        let over = |part: PartRef| cx.part_if_declared(part).is_some_and(|result| result.hovered);
        let on_handle = || (0..CORNERS).any(|at| over(CORNER.at(at)) || over(EDGE.at(at)));
        self.report.zone = if let Some(drag) = &live.drag {
            Some(drag.grab.into())
        } else if on_handle() {
            Some(PerspectiveCropZone::Handle)
        } else if over(INSIDE.into()) {
            Some(PerspectiveCropZone::Inside)
        } else {
            hovered.map(|_| PerspectiveCropZone::Outside)
        };
        self.run_keys(cx, &view, quad);
        *cx.memory::<Live>() = live;
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(quad) = shown(cx.value()) else { return };
        let space = space_of(&cx.env, cx.rect);
        let view = space.view;
        let valid = is_valid(&quad);
        let style = &cx.style;
        let draw = ui.draw();
        let screen: Vec<Pos2> = quad.iter().map(|p| view.to_screen(*p)).collect();
        // The shield dims the bounds, or the whole document, outside a quad that can be committed, before the grid.
        if valid && let (Some(shield), Some(document)) = (&self.shield, space.document_bounds()) {
            let area = self.bounds.unwrap_or(document);
            let canvas = [Point::new(area.x0, area.y0), Point::new(area.x1, area.y0), Point::new(area.x1, area.y1), Point::new(area.x0, area.y1)]
                .map(|p| view.to_screen(p));
            if let Some(fill) = shield.fill_on(&space, style.canvas.egui(), self.report.dragging) {
                paint_outside(&draw, canvas, &screen, DataColor::new(fill));
            }
        }
        if valid && self.show_grid {
            for [a, b] in grid_lines(&view, &quad, style.grid_step) {
                draw.stroke(&PaintShape::Path(vec![a, b]), StrokeWidth::Thin, style.grid);
            }
        }
        let outline = PaintShape::Polygon(screen.clone());
        draw.stroke(&outline, StrokeWidth::Thick, style.halo);
        draw.stroke(&outline, StrokeWidth::Medium, if valid { style.line } else { style.invalid });
        let look = &style.handle;
        for (at, corner) in screen.into_iter().enumerate() {
            let square = look.outline(HandleShape::Square, corner, look.side);
            draw.fill(&square, cx.resolve_part(CORNER.at(at as u64), &look.fill));
            draw.stroke(&square, look.rim(), look.stroke);
        }
        for at in 0..CORNERS {
            let mid = view.to_screen(edge_mid(&quad, at as usize));
            let square = look.outline(HandleShape::Square, mid, look.side);
            draw.fill(&square, cx.resolve_part(EDGE.at(at), &look.fill));
            draw.stroke(&square, look.rim(), look.stroke);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<CropWords>();
        access.node(INSIDE, Role::BUTTON).name = Name::Text(words.perspective_whole.as_str().to_owned());
        let corners = [&words.perspective_top_left, &words.perspective_top_right, &words.perspective_bottom_right, &words.perspective_bottom_left];
        for (at, name) in corners.into_iter().enumerate() {
            access.node(CORNER.at(at as u64), Role::BUTTON).name = Name::Text(name.as_str().to_owned());
        }
        let edges = [&words.perspective_top_edge, &words.perspective_right_edge, &words.perspective_bottom_edge, &words.perspective_left_edge];
        for (at, name) in edges.into_iter().enumerate() {
            access.node(EDGE.at(at as u64), Role::BUTTON).name = Name::Text(name.as_str().to_owned());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PerspectiveCropOutput {
        let picked = cx.active_part().filter(|part| part.key == CORNER).and_then(|part| part.index).map(|index| index as usize);
        let Report { apply, discard, dragging, zone } = self.report;
        PerspectiveCropOutput { edit: cx.edit_response(), apply, discard, picked, dragging, zone }
    }
}

/// Four points in quad order: clockwise on screen about their centre, starting at the smallest x + y (the top left of
/// an upright box).
pub fn ordered(points: [Point; 4]) -> [Point; 4] {
    let c = Point::new(points.iter().map(|p| p.x).sum::<f64>() / 4.0, points.iter().map(|p| p.y).sum::<f64>() / 4.0);
    let mut v = points;
    // y grows downwards, so an increasing angle runs clockwise on screen.
    v.sort_by(|a, b| (a.y - c.y).atan2(a.x - c.x).total_cmp(&(b.y - c.y).atan2(b.x - c.x)));
    let first = (0..4).min_by(|&i, &j| (v[i].x + v[i].y).total_cmp(&(v[j].x + v[j].y))).unwrap_or(0);
    v.rotate_left(first);
    v
}

/// Whether `q` (top left, top right, bottom right, bottom left of the crop it maps onto) is a usable perspective crop
/// quad: finite, strictly convex in either winding, every corner angle above about 0.06 degrees and at least one
/// unit^2 in area. A quad wound counter-clockwise on screen (a box flipped on one axis) applies mirrored.
pub fn is_valid(q: &[Point; 4]) -> bool {
    wound_clockwise(q) || wound_clockwise(&[q[0], q[3], q[2], q[1]])
}

/// [`is_valid`] for a quad wound clockwise on screen (y down).
fn wound_clockwise(q: &[Point; 4]) -> bool {
    if !finite(q) {
        return false;
    }
    for i in 0..4 {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        let (e1, e2) = (b - a, c - b);
        // sin(turn) = cross / (|e1| |e2|): positive (clockwise on screen) and not a straight angle.
        let cross = e1.cross(e2);
        if cross.is_nan() || cross <= 1e-3 * e1.hypot() * e2.hypot() {
            return false;
        }
    }
    // The cross product of the diagonals gives twice the signed area.
    let area2 = (q[2] - q[0]).cross(q[3] - q[1]);
    area2.is_finite() && area2 >= 2.0
}

fn finite(q: &[Point; 4]) -> bool {
    q.iter().all(|p| p.x.is_finite() && p.y.is_finite())
}

/// Grid steps along a side that is about `side` screen points: one per `step`, from 2 to 12.
pub fn grid_steps(side: f32, step: f32) -> usize {
    ((side / step).round() as usize).clamp(GRID_STEPS.0, GRID_STEPS.1)
}

/// The grid of the valid quad `q` on screen: its inner lines at equal steps of the unit square mapped through the
/// quad's homography, so they converge like the object's own lines. The step count follows the longest of the first
/// three sides.
pub fn grid_lines(view: &CanvasView, q: &[Point; 4], step: f32) -> Vec<[Pos2; 2]> {
    let Some(h) = Homography::unit_to_quad(*q) else { return Vec::new() };
    let pts = q.map(|c| view.to_screen(c));
    let side = pts.iter().zip(pts.iter().skip(1)).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
    let n = grid_steps(side, step);
    let at = |u: f64, v: f64| view.to_screen(h.apply(Point::new(u, v)));
    let mut out = Vec::with_capacity(2 * (n - 1));
    for k in 1..n {
        let t = k as f64 / n as f64;
        out.push([at(t, 0.0), at(t, 1.0)]);
        out.push([at(0.0, t), at(1.0, t)]);
    }
    out
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
