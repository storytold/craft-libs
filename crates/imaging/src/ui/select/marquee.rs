//! [`MarqueeTool`]: the Rectangular, Elliptical, Single Row and Single Column Marquees on the tool host.

use craft_behavior::geometry::{
    ConstrainStyle, Constraint, MarqueeGesture, MarqueeRect, SelectionOperation, SnapKind, SnapKinds, fixed_size_pixels, marquee_pixels,
    square_pixels,
};
use craft_behavior::{CancelReason, Cursor, CursorBadge, CursorIcon, EditEvent, PaintedCursor};
use craft_keymap::{Key, Mods};
use craft_ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolContext, ToolPath, ToolPointer};
use craft_ui::primitives::Draw;
use egui::Pos2;
use kurbo::{Point, Rect, Vec2};

use super::drag::{InsideDrag, PressRule, SelectSnap, cmd_move_cursor, cursor_over, drag_kind, moved_selection_snap};
use super::{DragKind, Place, Report, SelectEvent, SelectPhase, SelectToolPass, SelectWords, SelectionProbe, SelectionShape};

/// The points that approximate an ellipse's ants.
const ELLIPSE_SEGMENTS: usize = 96;

/// Which marquee.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MarqueeKind {
    /// A rectangle on whole pixels.
    #[default]
    Rectangle,
    /// The ellipse inscribed in a rectangle on whole pixels.
    Ellipse,
    /// The one-pixel row under the pointer, across the whole document.
    SingleRow,
    /// The one-pixel column under the pointer, down the whole document.
    SingleColumn,
}

impl MarqueeKind {
    /// Whether the marquee is a line across the document.
    pub(super) fn is_line(self) -> bool {
        matches!(self, MarqueeKind::SingleRow | MarqueeKind::SingleColumn)
    }
}

/// The press of a Single Row or Single Column selection drag: a release that did not move selects the line under
/// it, as a press outside the selection does.
#[derive(Clone, Copy, Debug)]
struct LinePress {
    /// The press's document point.
    at: Point,
    /// The operation the press resolved.
    operation: SelectionOperation,
    /// The document's size at the press.
    size: [u32; 2],
}

/// The press of a marquee drag, kept until the release.
#[derive(Clone, Copy, Debug)]
struct MarqueePress {
    /// The marquee rules: the fresh Shift and Alt, Space moving the marquee.
    gesture: MarqueeGesture,
    /// The operation the press latched.
    operation: SelectionOperation,
    /// The document's size at the press, for the Single Row and Single Column Marquees.
    size: [u32; 2],
    /// The pointer's document point as last followed.
    last: Point,
    /// The corners the gesture last gave, once it has begun.
    corners: Option<MarqueeRect>,
    /// Whether a box with no room inside the document selects nothing: the same drag, not held inside the document,
    /// has area, or its press is outside the document. A Fixed Ratio box with none by its ratio (a drag along one axis)
    /// from a press inside the document still selects the pixel under the press, as before.
    open: bool,
}

/// The marquee selection tools (the M group). The app owns one value per canvas, sets the options bar's operation and
/// style each pass, and wraps it in a [`SelectToolPass`] for `ToolHost::run`.
///
/// Pointer, in document units:
/// - A drag sizes the marquee from the press: [`Constraint`] (Normal, Fixed Ratio, Fixed Size) from
///   [`constraint`](Self::constraint), Shift square (circle), Alt from the centre. With a selection, Shift and Alt
///   held at the press are the operation and count only when pressed again after the press; with nothing selected
///   they square and centre from the first move. The corner snaps to View > Snap To targets ([`snapping`](Self::snapping) picks the kinds). Space held moves the
///   whole marquee, whose box snaps. The rectangle is on whole pixels, exactly as the release commits it; the readout
///   beside the pointer shows W and H.
/// - A Fixed Ratio rectangle stays inside the document at its ratio, also when the press is outside it; an ellipse
///   may run past the edge.
/// - A release without a drag, or with no area, is a click: [`SelectEvent::Deselect`]. With Fixed Size a click
///   places the box there. A Fixed Ratio rectangle that the document's edge leaves with no area (a drag beside the
///   document) with Add or Subtract reports nothing, so the selection stays; a drag inside the document that its
///   ratio leaves with no area (along one axis) still selects the pixel under the press.
/// - [`MarqueeKind::SingleRow`] and [`MarqueeKind::SingleColumn`] select the pixel row (column) under the pointer
///   across the whole document, following the pointer until the release; a click selects too.
/// - A press inside the selection drags it ([`SelectEvent::DragSelection`], module docs), its bounds snapping; a Cmd
///   press outside it is `ToolAction::Ignored`. For the Single Row and Single Column Marquees a press inside that is
///   released without moving a whole pixel selects the line under the press instead: the drag's `Cancel`, then the
///   `Commit`.
/// - Escape cancels the drag (the host calls `cancel`): no event.
///
/// The operation is latched at the press and the cursor shows its badge before the press, following the live
/// modifiers. The ants of the drag are built in document space and mapped point by point through the view, so a
/// rotated view draws them where the release selects.
#[derive(Clone, Debug, Default)]
pub struct MarqueeTool {
    kind: MarqueeKind,
    bar: SelectionOperation,
    constraint: Constraint,
    press: Option<MarqueePress>,
    inside: Option<InsideDrag>,
    /// With `inside`, for the Single Row and Single Column Marquees.
    line: Option<LinePress>,
    report: Report,
    /// What the marquee's corners and a dragged selection snap to.
    snap: SelectSnap,
}

impl MarqueeTool {
    /// A `kind` marquee with the operation New and the Normal style.
    pub fn new(kind: MarqueeKind) -> Self {
        Self { kind, ..Self::default() }
    }

    /// Which marquee is set.
    pub fn marquee_kind(&self) -> MarqueeKind {
        self.kind
    }

    /// Switch marquee (the tool flyout); a drag in progress is dropped without an event.
    pub fn kind(&mut self, kind: MarqueeKind) -> &mut Self {
        if kind != self.kind {
            self.reset();
        }
        self.kind = kind;
        self
    }

    /// The options bar's operation (New, Add, Subtract, Intersect) for presses from now on.
    pub fn operation(&mut self, bar: SelectionOperation) -> &mut Self {
        self.bar = bar;
        self
    }

    /// The options bar's Style for drags from now on.
    pub fn constraint(&mut self, constraint: Constraint) -> &mut Self {
        self.constraint = constraint;
        self
    }

    /// The targets the marquee's corners ([`SelectSnap::draw`]) and a dragged selection ([`SelectSnap::moved`]) snap
    /// to; every kind by default, [`SelectSnap::PHOTOSHOP`] for Photoshop's. A marquee moved with Space held and the
    /// Single Row and Single Column Marquees snap to every kind as before.
    pub fn snapping(&mut self, snap: SelectSnap) -> &mut Self {
        self.snap = snap;
        self
    }

    /// The tool as the `CanvasTool` for one pass, asking `probe` about the document.
    pub fn pass<'a>(&'a mut self, probe: &'a dyn SelectionProbe) -> SelectToolPass<'a, Self> {
        SelectToolPass::new(self, probe)
    }

    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<SelectEvent> {
        self.report.take()
    }

    /// Drop a drag in progress without an event (a document or tool switch the host did not see).
    pub fn reset(&mut self) {
        self.press = None;
        self.inside = None;
        self.line = None;
    }

    /// What the tool is doing: the marquee's pixel rectangle, or a selection drag.
    pub fn phase(&self) -> SelectPhase {
        if let Some(inside) = &self.inside {
            return SelectPhase::Dragging(inside.selection_drag());
        }
        match &self.press {
            Some(press) => SelectPhase::Marquee { rect: self.pixels(press) },
            None => SelectPhase::Idle,
        }
    }

    /// The pixel rectangle the release would select now, `None` while the drag is a click (not for Fixed Size) or has
    /// no area. A one-pixel row or column is a selection. Square is the gesture's Shift, or a Fixed Ratio of 1 : 1.
    fn pixels(&self, press: &MarqueePress) -> Option<Rect> {
        if self.kind.is_line() {
            return single_line(self.kind, press.size, press.last);
        }
        let corners = press.corners.filter(|_| press.gesture.has_begun())?;
        let (a, b) = (corners.a, corners.b);
        // A drag the document's edge left with no room has no area, which rounding out would make a pixel.
        if self.stays_inside() && press.open && (a.x == b.x || a.y == b.y) {
            return None;
        }
        let mut rect = match self.constraint {
            Constraint::Size(w, h) => fixed_size_pixels(a, b, (w, h)),
            _ => marquee_pixels(a, b),
        };
        let square = match self.constraint {
            Constraint::Size(..) => false,
            Constraint::Ratio(w, h) if w > 0.0 && h > 0.0 => w == h,
            _ => press.gesture.square_and_centre().0,
        };
        if square {
            // The corners run from the press point towards the pointer, whichever way Alt centres them.
            rect = square_pixels(rect, a, b);
            if self.stays_inside() {
                rect = square_inside(rect, press.size);
            }
        }
        (rect.width() > 0.0 && rect.height() > 0.0).then_some(rect)
    }

    /// Whether the marquee stays inside the document at its ratio: a Fixed Ratio rectangle, as in the reference; its
    /// ellipse runs past the edge (photocraft#27082).
    fn stays_inside(&self) -> bool {
        self.kind == MarqueeKind::Rectangle && matches!(self.constraint, Constraint::Ratio(w, h) if w > 0.0 && h > 0.0)
    }

    /// Follows the pointer to document point `raw` (unsnapped): the gesture records the keys, and once begun sizes the
    /// marquee to the snapped pointer, or with Space held moves the whole box by the pointer's step and then onto
    /// what the box snaps to.
    fn follow(&mut self, pointer: &ToolPointer, raw: Point, cx: &mut ToolContext<'_>) {
        let (constraint, kind, stays_inside) = (self.constraint, self.kind, self.stays_inside());
        let space = cx.held(Key::Space) && !kind.is_line();
        let at = if space { raw } else { cx.snap_to(raw, self.snap.corners(kind)) };
        let Some(press) = self.press.as_mut() else { return };
        press.gesture.follow(Some(pointer.pos), pointer.mods);
        press.last = at;
        if press.gesture.has_begun() && !kind.is_line() {
            let canvas = Rect::new(0.0, 0.0, f64::from(press.size[0]), f64::from(press.size[1]));
            let size_to = |gesture: &mut MarqueeGesture, at: Point| match stays_inside {
                true => gesture.size_to_inside(at, space, constraint, canvas),
                false => gesture.size_to(at, space, constraint),
            };
            let mut corners = size_to(&mut press.gesture, at);
            let mut end = at;
            if space {
                let by = cx.snap_rect(corners.rect());
                if by != Vec2::ZERO {
                    // A second Space step by the snap offset moves both corners by it.
                    let shown = MarqueeRect::new(corners.a + by, corners.b + by);
                    end = at + by;
                    corners = size_to(&mut press.gesture, end);
                    // A box held at the document's edge moves onto the target at its size; fitting it again would
                    // resize it off the target.
                    if stays_inside && canvas.union(shown.rect()) == canvas {
                        corners = shown;
                    }
                }
            }
            press.corners = Some(corners);
            if stays_inside {
                // The gesture is at `end` already: following it again without Space only reads the box back.
                let free = press.gesture.size_to(end, false, constraint).rect();
                // A drag along one axis collapses to its press point, which is the pixel under it only inside the
                // document; from outside, holding it inside would put a pixel at the edge that the press is not on.
                press.open = (free.width() > 0.0 && free.height() > 0.0) || !canvas.contains(free.origin());
            }
        }
    }

    /// The W and H readout beside the pointer.
    fn show_readout(&self, cx: &mut ToolContext<'_>) {
        let Some(rect) = self.press.as_ref().and_then(|press| self.pixels(press)) else { return };
        let (words, units) = (cx.words::<SelectWords>(), cx.units());
        cx.readout(vec![(words.width.clone(), units.pixels(rect.width())), (words.height.clone(), units.pixels(rect.height()))]);
    }
}

/// The whole-pixel square `rect` inside a document of `size`: evening out the sides of a square pressed between pixels
/// can put it a pixel past the edge that its corners stop at, so it is moved back by that pixel.
fn square_inside(rect: Rect, size: [u32; 2]) -> Rect {
    let [w, h] = size.map(f64::from);
    let side = rect.width().min(w).min(h);
    let (x, y) = (rect.x0.min(w - side).max(0.0), rect.y0.min(h - side).max(0.0));
    Rect::new(x, y, x + side, y + side)
}

/// The one-pixel row (column) under `at`, kept on the canvas, across the whole `size`.
fn single_line(kind: MarqueeKind, size: [u32; 2], at: Point) -> Option<Rect> {
    let [w, h] = size.map(f64::from);
    if w < 1.0 || h < 1.0 || !at.x.is_finite() || !at.y.is_finite() {
        return None;
    }
    match kind {
        MarqueeKind::SingleRow => {
            let y = at.y.floor().clamp(0.0, h - 1.0);
            Some(Rect::new(0.0, y, w, y + 1.0))
        }
        MarqueeKind::SingleColumn => {
            let x = at.x.floor().clamp(0.0, w - 1.0);
            Some(Rect::new(x, 0.0, x + 1.0, h))
        }
        MarqueeKind::Rectangle | MarqueeKind::Ellipse => None,
    }
}

/// The outline of `rect` as document points: its corners, or the ellipse inscribed in it.
fn outline(rect: Rect, ellipse: bool) -> Vec<Point> {
    if !ellipse {
        return vec![Point::new(rect.x0, rect.y0), Point::new(rect.x1, rect.y0), Point::new(rect.x1, rect.y1), Point::new(rect.x0, rect.y1)];
    }
    let (centre, radius) = (rect.center(), (rect.width() / 2.0, rect.height() / 2.0));
    (0..ELLIPSE_SEGMENTS)
        .map(|step| {
            let angle = std::f64::consts::TAU * step as f64 / ELLIPSE_SEGMENTS as f64;
            Point::new(centre.x + radius.0 * angle.cos(), centre.y + radius.1 * angle.sin())
        })
        .collect()
}

impl CanvasTool for SelectToolPass<'_, MarqueeTool> {
    /// The crosshair with the operation's badge (live modifiers, or the latched one during the drag); over the
    /// selection the cursors of [`cursor_over`], except the plain arrow for the whole outline drag, whatever keys
    /// change during it. Elsewhere, between drags, Cmd shows the Move tool's cursor (`cmd_move_cursor`).
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        let (tool, probe) = (&*self.tool, self.probe);
        let dragging = tool.inside.as_ref().map(InsideDrag::kind);
        if dragging == Some(DragKind::Outline) {
            return CursorIcon::Default.into();
        }
        let (Some(pointer), Some(place)) = (cx.pointer, Place::of(cx)) else { return CursorIcon::Crosshair.into() };
        if tool.press.is_none()
            && let Some(cursor) = cursor_over(probe, place.doc(pointer.pos), cx.mods, tool.bar, PressRule::Drags, dragging)
        {
            return cursor;
        }
        // Elsewhere a Cmd press goes to the Move tool, so its cursor shows; the precise cursor keeps its crosshair.
        if tool.press.is_none()
            && !cx.precise()
            && let Some(cursor) = cmd_move_cursor(probe, place.doc(pointer.pos), cx.mods)
        {
            return cursor;
        }
        let badge = match &tool.press {
            Some(press) => press.operation.badge(),
            None if cx.mods.cmd => None,
            None => SelectionOperation::hover_badge(tool.bar, cx.mods, probe.has_selection()),
        };
        let badge = match badge {
            Some(CursorBadge::Intersect) if tool.kind == MarqueeKind::Rectangle && cx.precise() => Some(CursorBadge::IntersectStar),
            other => other,
        };
        badge.map_or(CursorIcon::Crosshair.into(), |badge| PaintedCursor::badged(CursorIcon::Crosshair, badge).into())
    }

    /// A press inside the selection begins a selection drag from the unsnapped press point; a Cmd press outside is
    /// `Ignored`; otherwise the marquee begins at the pointer's snapped document point with the operation latched.
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let (tool, probe) = (&mut *self.tool, self.probe);
        let Some(place) = Place::of(cx) else { return ToolAction::Ignored };
        tool.reset();
        let raw = place.doc(pointer.pos);
        let size = probe.size();
        let operation = SelectionOperation::resolve(tool.bar, pointer.mods, probe.has_selection());
        if let Some(kind) = drag_kind(probe, raw, pointer.mods, tool.bar, PressRule::Drags) {
            let id = tool.report.gesture();
            let label = cx.words::<SelectWords>().move_selection.as_str().into();
            let style = ConstrainStyle::new(f64::from(cx.slop), f64::from(cx.slop));
            let (drag, event) = InsideDrag::begin(&style, kind, raw, pointer.mods, id, label, probe.bounds());
            tool.inside = Some(drag);
            tool.line = tool.kind.is_line().then_some(LinePress { at: raw, operation, size: [size.width, size.height] });
            tool.report.push(event);
            return ToolAction::Claimed;
        }
        if pointer.mods.cmd {
            return ToolAction::Ignored;
        }
        let at = cx.snap_to(raw, tool.snap.corners(tool.kind));
        // With a selection the press modifiers pick the operation and must be pressed again to square or centre;
        // with nothing selected they square and centre from the first move.
        let held = if probe.has_selection() { pointer.mods } else { Mods::NONE };
        tool.press = Some(MarqueePress {
            gesture: MarqueeGesture::press(pointer.pos, at, held),
            operation,
            size: [size.width, size.height],
            last: at,
            corners: None,
            open: false,
        });
        // A Fixed Size box shows at the press, so a click places it.
        if matches!(tool.constraint, Constraint::Size(..)) && !tool.kind.is_line() {
            if let Some(press) = tool.press.as_mut() {
                press.gesture.begin();
            }
            tool.follow(pointer, raw, cx);
        }
        tool.show_readout(cx);
        ToolAction::Claimed
    }

    /// Sizes (or with Space moves) the marquee, or moves the selection drag by its snapped bounds; sets the W and H
    /// readout.
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let tool = &mut *self.tool;
        let Some(place) = Place::of(cx) else { return };
        let raw = place.doc(pointer.pos);
        let moved = tool.snap.moved;
        if let Some(inside) = tool.inside.as_mut() {
            if let Some(event) = inside.drag(raw, pointer.mods, place.zoom(), &mut |rect| moved_selection_snap(cx, rect, moved)) {
                tool.report.push(event);
            }
            return;
        }
        if let Some(press) = tool.press.as_mut() {
            press.gesture.begin();
        }
        tool.follow(pointer, raw, cx);
        tool.show_readout(cx);
    }

    /// Commits: `Commit { shape, operation }` for a rectangle or ellipse with area, `Deselect` for a click or a drag
    /// with no area (nothing for a Fixed Ratio rectangle's drag that the document's edge leaves with none, with Add or
    /// Subtract), the drag's `Commit` for a selection drag (a line marquee's drag that did not move selects its line
    /// instead).
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let tool = &mut *self.tool;
        let Some(place) = Place::of(cx) else { return };
        let raw = place.doc(pointer.pos);
        let moved = tool.snap.moved;
        if let Some(inside) = tool.inside.take() {
            let line = tool.line.take();
            let unmoved = inside.clone();
            let event = inside.end(raw, pointer.mods, place.zoom(), &mut |rect| moved_selection_snap(cx, rect, moved));
            let still = matches!(&event, SelectEvent::DragSelection(EditEvent::Commit { after, .. }) if after.delta == [0, 0]);
            // The click selects the line at the press snapped as a point, not to the selection it replaces (on a
            // one-pixel line its edges would pick the line beside it).
            let not_selection = SnapKinds::ALL.without(SnapKind::Selection);
            let picked = line
                .filter(|_| still)
                .and_then(|line| Some((single_line(tool.kind, line.size, cx.snap_of(line.at, not_selection))?, line.operation)));
            match picked {
                Some((rect, operation)) => {
                    // The press was a click: the drag ends with no change, and the click selects the line.
                    tool.report.push(unmoved.cancel(CancelReason::Dismissed));
                    tool.report.push(SelectEvent::Commit { shape: SelectionShape::Rectangle(rect), operation });
                }
                None => tool.report.push(event),
            }
            return;
        }
        tool.follow(pointer, raw, cx);
        let Some(press) = tool.press.take() else { return };
        let event = match tool.pixels(&press) {
            Some(rect) if tool.kind == MarqueeKind::Ellipse => {
                SelectEvent::Commit { shape: SelectionShape::Ellipse(rect), operation: press.operation }
            }
            Some(rect) => SelectEvent::Commit { shape: SelectionShape::Rectangle(rect), operation: press.operation },
            // A box with no room inside the document adds and takes away nothing: the selection stays.
            None if press.gesture.has_begun()
                && tool.stays_inside()
                && matches!(press.operation, SelectionOperation::Add | SelectionOperation::Subtract) =>
            {
                return;
            }
            None => SelectEvent::Deselect,
        };
        tool.report.push(event);
    }

    /// Escape, a lost pointer or a tool switch: the marquee is dropped silently; a selection drag reports its
    /// `Cancel`.
    fn cancel(&mut self, reason: CancelReason, _cx: &mut ToolContext<'_>) {
        let tool = &mut *self.tool;
        if let Some(inside) = tool.inside.take() {
            tool.report.push(inside.cancel(reason));
        }
        tool.press = None;
        tool.line = None;
    }

    /// The ants of the marquee being dragged.
    fn paint(&self, _draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(place), Some(rect)) = (Place::of(cx), self.tool.press.as_ref().and_then(|press| self.tool.pixels(press))) else { return };
        let points: Vec<Pos2> = outline(rect, self.tool.kind == MarqueeKind::Ellipse).into_iter().map(|at| place.screen(at)).collect();
        cx.marching_ants(&points, true);
    }

    /// The marquee being dragged as one object: named `SelectWords::outline`, valued with its pixel size, over the
    /// pixel rectangle; `None` with no marquee.
    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        let rect = self.tool.press.as_ref().and_then(|press| self.tool.pixels(press))?;
        let (words, units) = (cx.words::<SelectWords>(), cx.units());
        let value = words.size.fill(&[("w", &units.pixels(rect.width())), ("h", &units.pixels(rect.height()))]);
        Some(ToolAccess::new(words.outline.as_str()).value(value).bounds(rect))
    }

    /// A selection drag takes every move from the press, so a drag of a pixel or two moves the selection;
    /// [`MoveGesture::left_press`](craft_behavior::geometry::MoveGesture::left_press) alone decides its click.
    fn takes_every_move(&self) -> bool {
        self.tool.inside.is_some()
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Select Area... command")
    }
}
