//! The divider that `SplitArea`, `DockColumn` and `SplitViews` share: its hit part, its pointer drag, its keys and
//! its accessibility node. A container describes each divider as a [`Divider`] in reading order and applies the
//! coordinate the drag or the keys ask for; this module owns everything that is the same for all of them, including
//! the mirroring for right-to-left. A component that draws its own dividers (a column bar, a margin handle) calls
//! [`declare_focusing`] in its parts, `pointer` and [`keys`] in its update, and [`describe`] in its access, and declares `KeyUse::SPLITTER` for the arrow keys.

use crate::contract::{Access, Component, Cx, Focus as _, MemoProps, Name, Numeric, PartBuilder, PartsCx, Pointer as _, Role};
use crate::runtime::access::SubNode;
use crate::runtime::env::EnvValue;
use craft_behavior::dock::DockEdge;
use craft_behavior::nav::{StepResult, ValueAxes, ValueSteps, step_value};
use craft_behavior::{
    Axis, CancelReason, CursorIcon, Flow, HitLevel, HitPriority, HitShape, NavMove, PartKey, PointerButton, PressPhase, PressState, Sense,
};
use egui::{Pos2, Rect};

/// The distance a rail's scroll bar clears the divider at its end edge, in points.
/// This distance is zero where the divider is at the rail's start edge or the rail is outside a dock column.
#[derive(Clone, Copy, Debug, Default, PartialEq, EnvValue, MemoProps)]
pub(crate) struct EdgeReach(pub(crate) f32);

/// A divider as its container lays it out, in reading order.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Divider {
    /// The axis the panes it separates follow: `X` for panes side by side, so the divider is vertical.
    pub axis: Axis,
    /// The strip across the boundary that takes the pointer.
    pub bar: Rect,
    /// The boundary's coordinate along `axis`.
    pub at: f32,
    /// The least and most coordinate the boundary can take.
    pub lo: f32,
    /// See `lo`.
    pub hi: f32,
    /// The divider stays where it is ([`held`](Self::held)).
    held: bool,
}

impl Divider {
    /// A divider at `at` along `axis` across `span`, with a bar `reach` thick, that moves between `lo` and `hi`.
    pub fn new(axis: Axis, at: f32, span: Rect, (lo, hi): (f32, f32), reach: f32) -> Self {
        let half = reach / 2.0;
        let bar = match axis {
            Axis::X => Rect::from_min_max(Pos2::new(at - half, span.top()), Pos2::new(at + half, span.bottom())),
            _ => Rect::from_min_max(Pos2::new(span.left(), at - half), Pos2::new(span.right(), at + half)),
        };
        Divider { axis, bar, at, lo, hi, held: false }
    }

    /// The divider held where it is, for a locked layout: it keeps its line, and its accessibility node is disabled. It
    /// takes no press, shows no resize pointer and is no Tab stop, so neither the pointer nor the keys nor an
    /// accessibility action moves it, and a press on it reaches the pane under it.
    #[must_use]
    pub fn held(mut self, held: bool) -> Self {
        self.held = held;
        self
    }

    /// The divider on the inner edge of the column in `rect` on the dock edge `edge`, in reading order: the edge that
    /// faces away from the window edge, which moves between the coordinates of the column's `least` and `most` widths.
    /// Its bar stays inside `rect`.
    pub(crate) fn column_edge(rect: Rect, edge: DockEdge, (least, most): (f32, f32), reach: f32) -> Self {
        let (at, lo, hi) = match edge {
            DockEdge::End => (rect.left(), rect.right() - most, rect.right() - least),
            _ => (rect.right(), rect.left() + least, rect.left() + most),
        };
        let mut divider = Divider::new(Axis::X, at, rect, (lo, hi), reach);
        divider.bar = divider.bar.intersect(rect);
        divider
    }

    /// The width of the column in `rect` on `edge` when its inner edge is at `coord`.
    pub(crate) fn column_width(rect: Rect, edge: DockEdge, coord: f32) -> f32 {
        match edge {
            DockEdge::End => rect.right() - coord,
            _ => coord - rect.left(),
        }
    }

    /// A pointer coordinate along this divider's axis in reading order.
    pub(super) fn along(&self, rect: Rect, rtl: bool, pos: Pos2) -> f32 {
        if self.axis == Axis::X { logical_x(rect, rtl, pos.x) } else { pos.y }
    }

    /// Whether the keys can move the divider: it is not held, and its range is in order.
    fn moves(&self) -> bool {
        !self.held && self.lo <= self.hi
    }

    fn cursor(&self) -> CursorIcon {
        if self.axis == Axis::X { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical }
    }
}

/// What the pointer did to a divider this pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// The drag started: the press moved past slop, and the pointer is at this coordinate along the divider's axis,
    /// in reading order. The container begins its gesture and moves the divider to the coordinate in the same pass,
    /// as it does for [`To`](Self::To), so the move that starts the drag shows in the pass it happens.
    Start(f32),
    /// The pointer is at this coordinate along the divider's axis, in reading order.
    To(f32),
    /// The pointer was released. The drag's last move can come in this pass too: [`pointer_coord`] then has the
    /// coordinate to move the divider to before the container commits its gesture.
    Release,
}

impl Drag {
    /// The coordinate the divider is dragged to this pass: the start's and each later move's; `None` for a release.
    /// [`drag_coord`] also has the last move that comes in the pass of the release.
    pub fn coord(self) -> Option<f32> {
        match self {
            Drag::Start(coord) | Drag::To(coord) => Some(coord),
            Drag::Release => None,
        }
    }
}

/// `x` as a coordinate from the start edge of `rect`: unchanged for left-to-right, mirrored for right-to-left.
fn logical_x(rect: Rect, rtl: bool, x: f32) -> f32 {
    if rtl { rect.right() - (x - rect.left()) } else { x }
}

/// A vertical move read as the move of a value that grows downwards.
fn along_y(mv: NavMove) -> NavMove {
    match mv {
        NavMove::Up => NavMove::Down,
        NavMove::Down => NavMove::Up,
        NavMove::PageUp => NavMove::PageDown,
        NavMove::PageDown => NavMove::PageUp,
        NavMove::Forward => NavMove::Up,
        NavMove::Back => NavMove::Down,
        other => other,
    }
}

/// Declares the part `key.at(index)` for `divider`: an edge part above the panes that takes drags and is its own Tab
/// stop. A press on it leaves key focus where it is (`Sense::KEEP_FOCUS`), so a pointer drag does not make the divider
/// the key target: the arrow keys after it still reach whatever held them, and only a divider reached by Tab takes
/// them to resize. `rect` is the container's rect, which the bar is mirrored across for right-to-left. The part is
/// returned for what a caller adds (a tooltip that names the edge).
pub fn declare<'a, C: Component>(cx: &'a mut PartsCx<'_, C>, rect: Rect, key: PartKey, index: u64, divider: &Divider) -> PartBuilder<'a> {
    declare_excluding(cx, rect, key, index, divider, Vec::new())
}

/// [`declare`] with the discs `holes` (a centre and a radius each, on screen) cut out of the bar.
fn declare_excluding<'a, C: Component>(
    cx: &'a mut PartsCx<'_, C>,
    rect: Rect,
    key: PartKey,
    index: u64,
    divider: &Divider,
    holes: Vec<(Pos2, f32)>,
) -> PartBuilder<'a> {
    let bar = Flow::new(rect, cx.flow.is_rtl()).to_physical(divider.bar);
    let shape = if holes.is_empty() { HitShape::Rect(bar) } else { HitShape::excluding(HitShape::Rect(bar), holes) };
    if divider.held {
        return cx.part(key.at(index), shape).sense(Sense::empty()).over();
    }
    cx.part(key.at(index), shape)
        .sense(Sense::DRAG | Sense::KEEP_FOCUS)
        .priority(HitPriority::new(HitLevel::Edge, 0))
        .cursor(divider.cursor())
        .focusable()
        .over()
}

/// [`declare`] for a value control drawn with dividers (a column bar, a margin handle) rather than a splitter between
/// panes: a press on the divider takes key focus, so the arrow keys after a click step it.
pub fn declare_focusing<'a, C: Component>(cx: &'a mut PartsCx<'_, C>, rect: Rect, key: PartKey, index: u64, divider: &Divider) -> PartBuilder<'a> {
    declare_focusing_excluding(cx, rect, key, index, divider, Vec::new())
}

/// [`declare_focusing`] with the discs `holes` (a centre and a radius each, on screen) cut out of the bar: a divider
/// drawn over another control's handles (a margin edge over the ruler's indent markers) leaves them to that control.
pub fn declare_focusing_excluding<'a, C: Component>(
    cx: &'a mut PartsCx<'_, C>,
    rect: Rect,
    key: PartKey,
    index: u64,
    divider: &Divider,
    holes: Vec<(Pos2, f32)>,
) -> PartBuilder<'a> {
    let part = declare_excluding(cx, rect, key, index, divider, holes);
    if divider.held { part } else { part.sense(Sense::DRAG | Sense::TAKE_FOCUS) }
}

/// What the pointer did to the divider `key.at(index)` this pass.
pub fn pointer<C: Component>(cx: &Cx<'_, C>, key: PartKey, index: u64, divider: &Divider) -> Option<Drag> {
    drag(cx.part(key.at(index)).press.phase, cx.rect, cx.flow.is_rtl(), divider)
}

/// The coordinate the pointer drags the divider `key.at(index)` to this pass ([`drag_coord`]).
pub fn pointer_coord<C: Component>(cx: &Cx<'_, C>, key: PartKey, index: u64, divider: &Divider) -> Option<f32> {
    drag_coord(cx.part(key.at(index)).press, cx.rect, cx.flow.is_rtl(), divider)
}

/// Whether the divider `key.at(index)` is under a drag at the end of this pass: from the pass the drag starts, also in
/// passes without a move, to the one before its own release or cancel. A key's move of the divider is no drag.
pub(super) fn dragged<C: Component>(cx: &Cx<'_, C>, key: PartKey, index: u64) -> bool {
    let phase = cx.part(key.at(index)).press.phase;
    phase.is_drag() && phase.start().is_some_and(|start| start.button != PointerButton::Secondary)
}

/// Why the drag of the divider `key.at(index)` ended in this pass without a release, so its sizes go back: Escape, the
/// window losing the focus and the like. `None` for a press the host ended, as a native dialog does when it opens: that
/// drag keeps the sizes it reached ([`CancelReason::document_moved`]).
pub(super) fn canceled<C: Component>(cx: &Cx<'_, C>, key: PartKey, index: u64) -> Option<CancelReason> {
    let press = cx.part(key.at(index)).press;
    let PressPhase::Cancel { start, reason, .. } = press.phase else { return None };
    let reason = CancelReason::from(reason);
    (press.passed_slop() && start.button != PointerButton::Secondary && !reason.document_moved()).then_some(reason)
}

/// The coordinate along `divider`'s axis that the press of its part drags it to this pass, for a container `rect` that
/// is mirrored for right-to-left: where the drag starts, each later move, and in the pass of the release where the
/// button went up, when the drag's last move came in that pass too. `None` for any other release and for a press that
/// never moved past slop. A held divider has none. A body reads the press from `BodyCx::part_press`.
pub fn drag_coord(press: PressState, rect: Rect, rtl: bool, divider: &Divider) -> Option<f32> {
    if divider.held {
        return None;
    }
    match (drag(press.phase, rect, rtl, divider)?, press.phase) {
        (Drag::Release, PressPhase::Release { pos, .. }) => press.final_move().then(|| divider.along(rect, rtl, pos)),
        (moved, _) => moved.coord(),
    }
}

/// What the press phase of a divider's part says the pointer did to `divider`, for a container `rect` that is
/// mirrored for right-to-left. A body reads the phase from `BodyCx::part_press`. A secondary press moves nothing: a
/// divider that senses `Sense::CONTEXT_CLICK` takes it only so it does not reach the pane under it. A drag that runs
/// while the divider becomes [`held`](Divider::held) moves nothing more, and its release still comes back.
pub fn drag(phase: PressPhase, rect: Rect, rtl: bool, divider: &Divider) -> Option<Drag> {
    match phase {
        PressPhase::DragStart { .. } | PressPhase::Drag { .. } if divider.held => None,
        PressPhase::DragStart { start, .. } | PressPhase::Drag { start, .. } | PressPhase::Release { start, .. }
            if start.button == PointerButton::Secondary =>
        {
            None
        }
        PressPhase::DragStart { pos, .. } => Some(Drag::Start(divider.along(rect, rtl, pos))),
        PressPhase::Drag { pos, .. } => Some(Drag::To(divider.along(rect, rtl, pos))),
        PressPhase::Release { .. } => Some(Drag::Release),
        _ => None,
    }
}

/// Returns the divider's index and requested coordinate within its range. SetValue targets a divider by its part,
/// regardless of focus. It is consumed without moving a divider where `Cx::take_part_value` drops it: the component is
/// disabled or read-only, or any of its dividers is pressed or let go in this pass. Arrows move the focused divider by
/// `step`, or by `jump` with Shift or Page keys. A held divider and one whose `lo` is past its `hi` do not move.
pub fn keys<C: Component>(cx: &mut Cx<'_, C>, key: PartKey, dividers: &[(u64, Divider)], step: f32, jump: f32) -> Option<(u64, f32)> {
    for (index, divider) in dividers {
        if let Some(value) = cx.take_part_value(key.at(*index)).filter(|_| divider.moves()) {
            return Some((*index, value.clamp(f64::from(divider.lo), f64::from(divider.hi)) as f32));
        }
    }
    let focused = cx.active_part().filter(|part| part.key == key).and_then(|part| part.index)?;
    let (_, divider) = dividers.iter().find(|(index, divider)| *index == focused && divider.moves())?;
    let (mv, mods) = cx.intents().take_move()?;
    let (axes, mv) = match divider.axis {
        Axis::X => (ValueAxes::Horizontal, mv),
        _ => (ValueAxes::Vertical, along_y(mv)),
    };
    let steps = ValueSteps::new(f64::from(divider.at), f64::from(divider.lo), f64::from(divider.hi), f64::from(step), f64::from(jump));
    match step_value(&steps, axes, mv, mods) {
        StepResult::Set(value) => Some((focused, value as f32)),
        _ => None,
    }
}

/// The accessibility node of the divider `key.at(index)`: a splitter named `name` whose value is its coordinate. It
/// returns the node, for a container that keys it with its host's name.
pub fn describe<'n>(access: &'n mut Access, key: PartKey, index: u64, divider: &Divider, name: &str, step: f32) -> &'n mut SubNode {
    let node = access.node(key.at(index), Role::SPLITTER);
    node.name = Name::Text(name.to_owned());
    node.enabled &= !divider.held;
    node.numeric = Some(Numeric::new(f64::from(divider.at), f64::from(divider.lo)..=f64::from(divider.hi)).step(f64::from(step)));
    node
}
