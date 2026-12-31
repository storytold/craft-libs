//! Drop resolution for a dock: what a dragged panel or group becomes when released on the spot under the pointer.
//!
//! A dock registers `DockSpot`s with `DockTargets`; [`resolve_drop`] reads the spot under the pointer and maps it to
//! the dock model's [`Action`], naming groups by an anchor panel. [`DockDropTarget`] runs the same resolution inside
//! `DropTarget::accept`, refuses what the model would refuse, so the drag session arbitrates between docks and
//! windows, and returns the mark the ghost paints. Every drag of a group, a window or a column starts through
//! [`start_group_drag`], or [`start_icon_drag`] out of a collapsed column.

use super::frame::{maximize, split_below};
use super::placed::{Laid, split_keeping_row_below};
use super::targets::Landing;
use super::{DockSpot, DockTargets, FloatSpace, GroupDrag, PanelDrag, PanelKey, Placing, WindowColumn, placed_rect};
use crate::contract::{Component, Cx, DropMark, DropOperation, DropTarget, DropZones, NameBeside, Pointer as _};
use crate::primitives::IconSpec;
use crate::runtime::drag::{self, DragPreview};
use crate::runtime::env::{AppValues, EnvValue, EnvView, Label};
use craft_behavior::dock::{
    Action, Column, DockEdge, DockPlacement, Floating, Group, Layout, Node, PanelPlace, Permissions, Target, node_at, tree_panels,
};
use craft_behavior::{Axis, CancelReason, DockSide};
use egui::{Context, Id, Pos2, Rect, Vec2};
use std::any::Any;
use std::hash::Hash;
use std::sync::Arc;

/// What a dock drag moves: one panel, or the whole group, floating window or column of a panel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DragUnit<P> {
    /// The panel alone.
    Panel(P),
    /// The group that holds the panel, named by it.
    Group(P),
    /// The floating window that holds the panel: every group in it moves, and the window moves itself while the
    /// drag runs.
    Window(P),
    /// The dock column that holds the panel.
    Column(P),
}

impl<P> DragUnit<P> {
    /// The panel that names the unit.
    pub fn lead(&self) -> &P {
        match self {
            DragUnit::Panel(panel) | DragUnit::Group(panel) | DragUnit::Window(panel) | DragUnit::Column(panel) => panel,
        }
    }
}

/// A drag payload a dock resolves drops for.
pub trait DockDrag<P> {
    /// What the drag moves in `layout`; `None` when the dragged panel is not in it.
    fn unit(&self, layout: &Layout<P>) -> Option<DragUnit<P>>;
    /// The size of what the drag left where it started, which a float takes; `None` floats it at its own or the
    /// default size.
    fn source(&self) -> Option<Vec2> {
        None
    }
    /// The size under its chrome of the window a float of a toolbar opens ([`FloatSpace::fitted`]); `None` for any other
    /// unit.
    fn fitted(&self) -> Option<Vec2> {
        None
    }
    /// The size of the icons of a collapsed column the drag started on, whose float lands collapsed with its strip
    /// under the pointer; `None` for any other drag.
    fn strip(&self) -> Option<Vec2> {
        None
    }
    /// Where the press that started the drag was, when a drop that moves a floating window keeps the grabbed point
    /// under the pointer; `None` puts the window's title row under it.
    fn press(&self) -> Option<Pos2> {
        None
    }
    /// The drag is a floating window's move by its title row ([`GroupDrag::title_row`]).
    fn title_row(&self) -> bool {
        false
    }
    /// The panel the drag shows, whose icon stands before its name over a column of icons; `None` shows the name alone.
    fn shown(&self) -> Option<PanelKey> {
        None
    }
}

impl<P: Clone + Eq + Hash> DockDrag<P> for PanelDrag {
    fn unit(&self, layout: &Layout<P>) -> Option<DragUnit<P>> {
        layout.panels().into_iter().find(|panel| PanelKey::of(*panel) == self.panel).cloned().map(DragUnit::Panel)
    }

    fn source(&self) -> Option<Vec2> {
        self.source
    }

    fn fitted(&self) -> Option<Vec2> {
        self.fitted
    }

    fn shown(&self) -> Option<PanelKey> {
        Some(self.panel)
    }
}

impl<P: Clone> DockDrag<P> for GroupDrag<P> {
    fn unit(&self, _layout: &Layout<P>) -> Option<DragUnit<P>> {
        Some(self.unit.clone())
    }

    fn source(&self) -> Option<Vec2> {
        self.source
    }

    fn fitted(&self) -> Option<Vec2> {
        self.fitted
    }

    fn strip(&self) -> Option<Vec2> {
        self.strip
    }

    fn press(&self) -> Option<Pos2> {
        self.press
    }

    fn title_row(&self) -> bool {
        self.title_row
    }

    fn shown(&self) -> Option<PanelKey> {
        Some(self.active)
    }
}

/// What a drop does and what the ghost paints for it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DockDropped<P> {
    /// The change the drop makes to the layout. A toolbar that left a frame has no column steps after it: `DockArea`
    /// adds them ([`DockSizes::missing_steps`](super::DockSizes::missing_steps)), and a host with a [`DockDropTarget`]
    /// of its own applies that action after this one. A mark laid out with [`DockDropTarget::placing`] has the steps.
    pub action: Action<P>,
    /// Where the dragged unit would land.
    pub mark: DropMark,
    /// Where the unit's name shows when that is not inside the mark: beside the column of icons under the pointer
    /// ([`DockTargets::register_icons`]), or beside the strip a unit that floats collapsed lands as.
    pub beside: Option<NameBeside>,
    /// The actions to apply in order if the model accepts `action`, to keep the flyout's shown panel open in the
    /// floating window.
    pub then: Vec<Action<P>>,
    /// The place of the spot the unit lands on, which the drag keeps until the pointer is clear of it
    /// ([`DockTargets::landing`]); `None` for a float.
    place: Option<Id>,
}

/// Why a dock refuses a drop: the unit stays where it is.
struct Stays;

/// Dry-runs a float and returns the actions that keep the flyout's shown panel open. Returns an empty list when
/// the panel starts outside a collapsed column, the model refuses the float, or the window already shows the panel.
#[doc(hidden)]
pub fn float_follow_ups<P: Clone + Eq + Hash>(
    layout: &Layout<P>,
    action: &Action<P>,
    panel: &P,
    permissions: &dyn Fn(&P) -> Permissions,
) -> Vec<Action<P>> {
    if !layout.opens_in_flyout(panel) {
        return Vec::new();
    }
    let mut after = layout.clone();
    if after.apply_with_permissions(action.clone(), permissions).is_err() {
        return Vec::new();
    }
    keep_open_after_float(layout, &after, panel)
}

/// The actions that expand the column of `panel` and select its tab where the float left them otherwise.
fn keep_open_after_float<P: Clone + Eq + Hash>(before: &Layout<P>, after: &Layout<P>, panel: &P) -> Vec<Action<P>> {
    if !before.opens_in_flyout(panel) {
        return Vec::new();
    }
    let Some(place) = after.place(panel) else { return Vec::new() };
    let mut then = Vec::new();
    if after.column(&place).is_some_and(|column| column.iconic) {
        then.push(Action::set_iconic(panel.clone(), false));
    }
    if after.group(&place).is_some_and(|group| group.active_panel() != Some(panel)) {
        then.push(Action::activate(panel.clone()));
    }
    then
}

/// The panels of the group, tab node or window frame that holds `anchor`.
pub(crate) fn members<P: Clone + Eq + Hash>(layout: &Layout<P>, anchor: &P) -> Vec<P> {
    let Some(place) = layout.place(anchor) else { return vec![anchor.clone()] };
    if let Some(group) = layout.group(&place) {
        return group.panels.clone();
    }
    match layout.node_of(&place) {
        Some(Node::Tabs { panels, .. }) => panels.clone(),
        _ => vec![anchor.clone()],
    }
}

/// The panels the unit moves.
pub(crate) fn moving_panels<P: Clone + Eq + Hash>(layout: &Layout<P>, unit: &DragUnit<P>) -> Vec<P> {
    match unit {
        DragUnit::Panel(panel) => vec![panel.clone()],
        DragUnit::Group(anchor) => members(layout, anchor),
        DragUnit::Window(anchor) => match layout.floating.iter().find(|window| window.contains(anchor)) {
            Some(window) => window.panels().cloned().collect(),
            None => members(layout, anchor),
        },
        DragUnit::Column(anchor) => match layout.place(anchor).and_then(|place| layout.column(&place)) {
            Some(column) => column.groups.iter().flat_map(|group| group.panels.iter().cloned()).collect(),
            None => members(layout, anchor),
        },
    }
}

/// A panel of the group of `named` that is not moving, so a drop on the unit's own group names a destination the
/// move does not take away.
fn outside<P: Clone + Eq + Hash>(layout: &Layout<P>, named: &P, moved: &[P]) -> Option<P> {
    if !moved.contains(named) {
        return Some(named.clone());
    }
    members(layout, named).into_iter().find(|panel| !moved.contains(panel))
}

pub(crate) fn beside<P: Clone>(unit: &DragUnit<P>, anchor: P, placement: DockPlacement<P>) -> Action<P> {
    match unit {
        DragUnit::Panel(panel) => Action::move_beside(panel.clone(), anchor, placement),
        DragUnit::Group(lead) => Action::move_group(lead.clone(), Target::at(anchor, placement)),
        DragUnit::Window(lead) => Action::move_window(lead.clone(), Target::at(anchor, placement)),
        DragUnit::Column(lead) => Action::move_column(lead.clone(), Target::at(anchor, placement)),
    }
}

pub(crate) fn to_target<P: Clone>(unit: &DragUnit<P>, target: Target<P>) -> Action<P> {
    match unit {
        DragUnit::Panel(panel) => Action::move_panel(panel.clone(), target),
        DragUnit::Group(lead) => Action::move_group(lead.clone(), target),
        DragUnit::Window(lead) => Action::move_window(lead.clone(), target),
        DragUnit::Column(lead) => Action::move_column(lead.clone(), target),
    }
}

/// The layout after `action`, when the model takes it and it changes the arrangement: a dry run on a copy, so no mark
/// shows for a drop that `Layout::apply_with_permissions` would refuse or that moves nothing.
pub(crate) fn applied<P: Clone + Eq + Hash>(layout: &Layout<P>, action: &Action<P>, permissions: &dyn Fn(&P) -> Permissions) -> Option<Layout<P>> {
    let mut copy = layout.clone();
    (copy.apply_with_permissions(action.clone(), permissions).is_ok() && !copy.same_arrangement(layout)).then_some(copy)
}

/// Whether the model takes `action` and changes the arrangement by it ([`applied`]).
pub(crate) fn takes<P: Clone + Eq + Hash>(layout: &Layout<P>, action: &Action<P>, permissions: &dyn Fn(&P) -> Permissions) -> bool {
    applied(layout, action, permissions).is_some()
}

/// The action a drop of `unit` on `spot` makes and the layout after it, or `None` when the unit cannot move there: the
/// permissions refuse, the destination is the unit itself, the spot has no placement, or the model refuses the action.
fn action_for<P: Clone + Eq + Hash>(
    layout: &Layout<P>,
    spot: &DockSpot<P>,
    unit: &DragUnit<P>,
    permissions: &dyn Fn(&P) -> Permissions,
    laid: Option<Laid<'_, P>>,
) -> Option<(Action<P>, Layout<P>)> {
    let action = spot_action(layout, spot, unit, permissions, laid)?;
    let after = applied(layout, &action, permissions)?;
    // A row that only changes places with hidden ones would move without a sign of it.
    if let (DockSpot::Row { .. }, Some(Laid { placing, .. })) = (spot, laid) {
        let shown = |layout| maximize(layout, placing.maximized, placing.hide, placing.protected).layout;
        if shown(layout).same_arrangement(&shown(&after)) {
            return None;
        }
    }
    Some((action, after))
}

/// The size of the split a new row under the canvas makes: the row takes the share an outer edge drop does.
const NEW_ROW: craft_behavior::dock::SplitSize = craft_behavior::dock::SplitSize::Ratio(0.75);

/// The panel a new row on the boundary the dock shows under `canvas` goes in below: `canvas`, or a panel of the lowest
/// hidden row between it and the row the dock shows under it. A hidden row that also runs under a frame shown beside the
/// canvas does not count: below it the new row would be wider than the canvas. `rest` is the layout without the panels
/// the drop moves; `None` when the dock then shows no row under the canvas, so the boundary is gone.
fn over_shown_boundary<P: Clone + Eq + Hash>(rest: &Layout<P>, canvas: &P, laid: Option<Laid<'_, P>>) -> Option<P> {
    let Some(Laid { placing, .. }) = laid else { return Some(canvas.clone()) };
    let view = maximize(rest, placing.maximized, placing.hide, placing.protected);
    let shown = split_below(&view.layout, canvas)?.path;
    let boundary = view.paths.as_ref().map_or(Some(&shown), |paths| paths.get(&shown))?;
    let root = rest.root.as_ref()?;
    let PanelPlace::Node(frame) = rest.place(canvas)? else { return None };
    let mut above = canvas;
    // From the canvas's frame up to the boundary's split, every row under the canvas is hidden.
    for depth in (boundary.len() + 1..frame.len()).rev() {
        let (path, in_second) = (frame.get(..depth)?, *frame.get(depth)?);
        let Node::Split { axis, first, second, .. } = node_at(root, path)? else { return None };
        let beside = if in_second { first } else { second };
        match axis {
            Axis::Y if !in_second => above = lowest(beside)?,
            Axis::X if tree_panels(beside).into_iter().any(|panel| view.layout.place(panel).is_some()) => break,
            _ => {}
        }
    }
    Some(above.clone())
}

/// A panel of the lowest frame of `node`, the first of those side by side.
fn lowest<P>(mut node: &Node<P>) -> Option<&P> {
    while let Node::Split { axis, first, second, .. } = node {
        node = if *axis == Axis::Y { second } else { first };
    }
    tree_panels(node).into_iter().next()
}

fn spot_action<P: Clone + Eq + Hash>(
    layout: &Layout<P>,
    spot: &DockSpot<P>,
    unit: &DragUnit<P>,
    permissions: &dyn Fn(&P) -> Permissions,
    laid: Option<Laid<'_, P>>,
) -> Option<Action<P>> {
    if !permissions(unit.lead()).movable {
        return None;
    }
    let moved = moving_panels(layout, unit);
    let place = |anchor: P, placement: DockPlacement<P>| placement.allowed_by(permissions(&anchor)).then(|| beside(unit, anchor, placement));
    match spot {
        DockSpot::Tab { anchor, index } => {
            let destination = outside(layout, anchor, &moved)?;
            let before = members(layout, anchor).into_iter().skip(*index).find(|panel| !moved.contains(panel));
            place(destination, DockPlacement::tab(before))
        }
        DockSpot::Group { anchor, side } => {
            if *side == DockSide::Center && members(layout, anchor).iter().any(|panel| moved.contains(panel)) {
                return None;
            }
            let destination = outside(layout, anchor, &moved)?;
            let placement = DockPlacement::for_zone(layout, &destination, *side).ok()?;
            place(destination, placement)
        }
        DockSpot::Edge(side) => {
            if *side == DockSide::Center {
                return None;
            }
            let protected = |panel: &P| permissions(panel).is_protected();
            let skip = |panel: &P| moved.contains(panel);
            let anchor = layout.edge_anchor(layout.edge_narrows(*side, &protected), &protected, &skip)?;
            Some(beside(unit, anchor, DockPlacement::Edge(*side)))
        }
        DockSpot::NewDock(side) => {
            let edge = match side {
                DockSide::Start => DockEdge::Start,
                DockSide::End => DockEdge::End,
                _ => return None,
            };
            Some(to_target(unit, Target::new_dock(edge)))
        }
        DockSpot::Seam { before, after } => match outside(layout, before, &moved) {
            Some(anchor) => place(anchor, DockPlacement::group(true, None)),
            None => place(outside(layout, after, &moved)?, DockPlacement::group(false, None)),
        },
        DockSpot::Row { canvas, .. } => {
            // The band is of the previous pass, and the row can go in beside a hidden panel instead.
            if !permissions(canvas).accepts_splits {
                return None;
            }
            // The new row takes its room from the canvas, and the row below keeps its height.
            let mut rest = layout.clone();
            for panel in &moved {
                rest.apply(Action::close(panel.clone())).ok()?;
            }
            // A hidden row that takes no frames beside it does not hold up a drop the canvas takes.
            let above =
                over_shown_boundary(&rest, canvas, laid).map(|above| if permissions(&above).accepts_splits { above } else { canvas.clone() })?;
            let outer = split_keeping_row_below(layout, &rest, &above, laid)?;
            place(above, DockPlacement::split_sized(DockSide::Bottom, NEW_ROW, outer))
        }
        DockSpot::Column { anchor, side } => {
            let destination = outside(layout, anchor, &moved)?;
            let placement =
                DockPlacement::for_zone(layout, &destination, *side).ok().filter(|placement| matches!(placement, DockPlacement::Column { .. }))?;
            place(destination, placement)
        }
        DockSpot::Blocked => None,
    }
}

/// The action that floats `unit` in a window under `at`, inside the area of `space`, at [`FloatSpace::size_of`] with
/// `source` the size the unit had where the drag started, and the outline the ghost paints for it. The pointer sits in
/// the middle of the window's title row.
///
/// A unit dragged out of a collapsed column (`strip`, the size of the icons the drag started on) floats collapsed:
/// its strip, under the title row, lands with the pointer in the middle of the title row above it, the window keeps
/// to the edge of the area nearer the strip, and its rect shows the strip there ([`WindowColumn::around_strip`]);
/// the outline is the strip's. `rtl` is the layout direction.
pub fn float_drop<P: Clone + PartialEq>(
    unit: &DragUnit<P>,
    space: &FloatSpace<P>,
    at: Pos2,
    source: Option<Vec2>,
    strip: Option<Vec2>,
    rtl: bool,
) -> DockDropped<P> {
    let size = space.size_of(unit, source).min(space.area.size());
    let (rect, edge, mark) = match strip.filter(|_| !matches!(unit, DragUnit::Window(_))) {
        Some(strip) => {
            let (rect, edge, shown) = strip_under_pointer(space, at, strip, size, rtl);
            (rect, Some(edge), shown)
        }
        None => {
            let rect = under_pointer(space, at, size);
            (rect, None, rect)
        }
    };
    let action = match unit {
        DragUnit::Panel(panel) if edge.is_none() => Action::float(panel.clone(), rect),
        _ => to_target(unit, Target::float_with_edge(rect, edge)),
    };
    DockDropped { action, mark: DropMark::region(mark), beside: edge.map(|_| NameBeside::new(mark)), then: Vec::new(), place: None }
}

/// A floating window of `size` under the pointer at `at`: its title row's middle at the pointer, inside the float area.
fn under_pointer<P>(space: &FloatSpace<P>, at: Pos2, size: Vec2) -> Rect {
    let min = (at - Vec2::new(size.x * 0.5, space.chrome * 0.5)).min(space.area.max - size).max(space.area.min);
    Rect::from_min_size(min, size)
}

/// A collapsed window of `size` whose `strip` of icons, under its title row, lands under the pointer at `at`: its rect,
/// the edge it keeps to and the rect its title row and strip show at. The float area limits its position, not its size.
fn strip_under_pointer<P>(space: &FloatSpace<P>, at: Pos2, strip: Vec2, size: Vec2, rtl: bool) -> (Rect, DockEdge, Rect) {
    let shown_size = strip + Vec2::new(0.0, space.chrome);
    let shown = under_pointer(space, at, shown_size);
    let (rect, edge) = WindowColumn::around_strip(shown, size, space.area, rtl);
    let left = if (edge == DockEdge::Start) != rtl { rect.left() } else { rect.right() - strip.x };
    let shown = Rect::from_min_size(Pos2::new(left, rect.top()), shown_size);
    (rect, edge, shown)
}

/// The action a release of `drag` at `at` makes in the dock `dock`, by the spots of the previous pass; `None` where
/// no spot takes the drag. Call it from the dock's `DropTarget::accept` only (see `DockTargets::resolve`). It does not
/// know how the dock lays out its panels, so on a [`DockSpot::Row`] the split over the row below keeps its stored size,
/// and that row's height can change when the drag closes a frame. [`DockDropTarget`] with its `placing` keeps the height.
pub fn resolve_drop<P, D>(
    ctx: &Context,
    dock: Id,
    layout: &Layout<P>,
    at: Pos2,
    drag: &D,
    permissions: &dyn Fn(&P) -> Permissions,
) -> Option<Action<P>>
where
    P: Clone + Eq + Hash + Send + 'static,
    D: DockDrag<P>,
{
    let unit = drag.unit(layout)?;
    let (spot, _) = DockTargets::<P>::resolve(ctx, dock, at)?;
    action_for(layout, &spot, &unit, permissions, None).map(|(action, _)| action)
}

/// The drop target of one dock over one layout, for a tab drag ([`PanelDrag`]) and a group drag ([`GroupDrag`]).
///
/// It accepts a move only. A release over a spot docks the unit there. With `placing`, the mark over a spot is the
/// region the unit takes once dropped, laid out in the room the dock registered ([`placed_rect`]), or for a drop between
/// two things, such as two groups of a column, the line it goes in at; a tab insertion marks the group it joins as shown
/// now, with its tab line; a reorder inside the unit's own group, and a drop whose panels get no rect of their own, mark
/// the spot ([`DockSpot::mark`]). [`marks`](Self::marks) picks lines for every drop. Where every panel is a frame
/// ([`frames`](Self::frames)) the mark is the group's zones over a group, and the region elsewhere.
///
/// Ctrl or Cmd held at the release floats it instead (Photoshop: the key prevents docking), and with `float_on_empty` a
/// release that no spot takes floats it over open ground and outside the dock's room; both float it into `space` under
/// the pointer. Over panels and the boundaries between them
/// ([`DockTargets::register_ground`]) a release that no spot takes leaves the unit where it is: the target refuses it
/// and keeps it from the window-wide targets (`DropTarget::refusal`), such as the tab strip that would tear the tab
/// off. The spot under the pointer stays the target until the pointer is clear of its border. A floating window
/// dragged by its title bar moves itself and never floats into another window. Fields are assigned by the dock after
/// [`Self::new`].
#[non_exhaustive]
pub struct DockDropTarget<'a, P> {
    ctx: &'a Context,
    /// The dock whose spots resolve the pointer.
    pub dock: Id,
    layout: &'a Layout<P>,
    permissions: &'a dyn Fn(&P) -> Permissions,
    /// The layout direction, which mirrors side marks.
    pub rtl: bool,
    /// Where a floating drop lands. Without it the target only docks.
    pub space: Option<&'a FloatSpace<P>>,
    /// Maps a point of the target's own window into `space`, for a target in a floating panel's OS window
    /// (`native::to_main`), given the window the drop moves, if it moves a whole one: a floating drop lands at the place
    /// the pointer has there. With the point, how many points there one of the window's own is. Without it the points are
    /// the same.
    pub in_space: Option<InSpace<'a, P>>,
    /// Whether a floating window of these panels shows in an OS window of its own (`native::allowed`). Without it a float
    /// stays in the app window.
    pub shows_natively: Option<OfPanels<'a, P>>,
    /// A release that no spot takes floats the unit over open ground and outside the dock's room
    /// (`DockConfig::float_on_empty_drop`).
    pub float_on_empty: bool,
    /// A floating window dragged by its title bar docks on a spot (`DockConfig::title_bar_docks`). Off: it only moves.
    pub title_bar_docks: bool,
    /// How the dock lays out its panels, for the region a drop gives them. Without it every mark is the spot's.
    pub placing: Option<Placing<'a, P>>,
    /// How the target marks where the unit lands (`DockConfig::drop_marks`).
    pub marks: super::DropMarks,
    /// Every panel is a frame (`DockConfig::side_edge_zones`), so a drop beside one splits it: with
    /// [`DropMarks::Regions`](super::DropMarks::Regions) the mark shows the zones of the group under the pointer.
    pub frames: bool,
}

/// See [`DockDropTarget::in_space`].
type InSpace<'a, P> = &'a dyn Fn(Pos2, Option<&Floating<P>>) -> (Pos2, f32);

/// See [`DockDropTarget::shows_natively`].
type OfPanels<'a, P> = &'a dyn Fn(&[P]) -> bool;

impl<'a, P> DockDropTarget<'a, P> {
    /// The target of `dock` over `layout`: it docks on spots and floats nothing until `space` is set.
    pub fn new(ctx: &'a Context, dock: Id, layout: &'a Layout<P>, permissions: &'a dyn Fn(&P) -> Permissions) -> Self {
        DockDropTarget {
            ctx,
            dock,
            layout,
            permissions,
            rtl: false,
            space: None,
            in_space: None,
            shows_natively: None,
            float_on_empty: false,
            title_bar_docks: true,
            placing: None,
            marks: super::DropMarks::Regions,
            frames: false,
        }
    }
}

impl<P: Clone + Eq + Hash + Send + 'static> DockDropTarget<'_, P> {
    /// What a drop of `drag` at `at` does, with the place of the drag's name.
    fn take<D: DockDrag<P>>(&self, drag: &D, at: Pos2, op: DropOperation) -> Option<DockDropped<P>> {
        let mut dropped = self.resolve(drag, at, op)?;
        // A strip floated over the column under the pointer keeps the name off both.
        let lands = dropped.beside.take().map(|beside| beside.clear);
        let icons = DockTargets::<P>::icons_at(self.ctx, self.dock, at);
        let clear = lands.into_iter().chain(icons).reduce(Rect::union);
        dropped.beside = clear.map(|clear| NameBeside::new(clear).icon(self.icon_of(drag)));
        Some(dropped)
    }

    /// The icon of the panel `drag` shows, as a collapsed column shows it. `None` without `placing`, whose specs name it.
    fn icon_of<D: DockDrag<P>>(&self, drag: &D) -> Option<IconSpec<'static>> {
        let (placing, shown) = (self.placing.as_ref()?, drag.shown()?);
        let panel = self.layout.panels().into_iter().find(|panel| PanelKey::of(*panel) == shown)?;
        Some((placing.spec)(panel).column_icon())
    }

    fn resolve<D: DockDrag<P>>(&self, drag: &D, at: Pos2, op: DropOperation) -> Option<DockDropped<P>> {
        if !matches!(op, DropOperation::Move) {
            return None;
        }
        let unit = drag.unit(self.layout)?;
        let window = matches!(unit, DragUnit::Window(_));
        if drag::drop_modifiers(self.ctx).cmd {
            return if window { None } else { self.float_marked(&unit, at, drag) };
        }
        if window && drag.title_row() && !self.title_bar_docks {
            return None;
        }
        if let Some(landing) = self.landing(at) {
            let (spot, applies) = (&landing.spot, landing.applies);
            let room = DockTargets::<P>::room(self.ctx, self.dock);
            let laid = room.zip(self.placing.as_ref()).map(|(room, placing)| Laid { room, placing, rtl: self.rtl });
            if let Some((action, after)) = action_for(self.layout, spot, &unit, self.permissions, laid) {
                let mark = self.mark_of(&landing, &unit, &after, laid)?;
                // The column's edge band reaches past its icons, so keep the name off them and the pointer there too.
                let beside = if matches!(spot, DockSpot::Column { .. }) && DockTargets::<P>::icons_at(self.ctx, self.dock, at).is_none() {
                    [applies.left(), applies.right()]
                        .into_iter()
                        .find_map(|x| DockTargets::<P>::icons_at(self.ctx, self.dock, Pos2::new(x, at.y)))
                        .map(|icons| NameBeside::new(icons.union(Rect::from_min_max(at, at))))
                } else {
                    None
                };
                return Some(DockDropped { action, mark, beside, then: Vec::new(), place: Some(landing.place) });
            }
        }
        if window || !self.float_on_empty || self.stays(&unit, at) {
            return None;
        }
        self.float_marked(&unit, at, drag)
    }

    /// The mark of a drop of `unit` on `landing`, which leaves the layout `after` ([`DockDropTarget`] tells which it is);
    /// `None` for a spot that takes no drop.
    fn mark_of(&self, landing: &Landing<P>, unit: &DragUnit<P>, after: &Layout<P>, laid: Option<Laid<'_, P>>) -> Option<DropMark> {
        let (spot, region) = (&landing.spot, self.region(&landing.spot, unit, after));
        let lines = self.marks == super::DropMarks::Lines;
        let between = !self.frames && self.between(spot, unit, after);
        if (lines || between)
            && let Some(mark) = self.line_mark(landing, unit, region, between)
        {
            return Some(mark);
        }
        let line = self.tab_line(spot, landing.applies);
        if self.frames
            && !lines
            && let Some(zones) = self.zones(landing, unit, laid)
        {
            return Some(DropMark::zones(zones, region, line));
        }
        match (region, line) {
            (Some(area), Some([from, to])) => Some(DropMark::region_at(area, from, to)),
            (Some(area), None) => Some(DropMark::region(area)),
            (None, Some([from, to])) => Some(DropMark::line(from, to)),
            (None, None) => spot.mark(landing.applies, self.rtl),
        }
    }

    /// The zones of the group under the pointer that take `unit`, for a drop on one of them or on the group's tabs, which
    /// take what the middle does. `None` for another drop and for a group without zones.
    fn zones(&self, landing: &Landing<P>, unit: &DragUnit<P>, laid: Option<Laid<'_, P>>) -> Option<DropZones> {
        let (anchor, hit) = match &landing.spot {
            DockSpot::Group { anchor, side } if landing.in_zones => (anchor, *side),
            DockSpot::Tab { anchor, .. } => (anchor, DockSide::Center),
            _ => return None,
        };
        let group = members(self.layout, anchor);
        let in_group = |panel: &P| group.contains(panel);
        let (zones, view) = DockTargets::<P>::zones_of(self.ctx, self.dock, in_group)?;
        let takes = |side| action_for(self.layout, &DockSpot::group(anchor.clone(), side), unit, self.permissions, laid).is_some();
        let strip = DockTargets::<P>::strip_rect(self.ctx, self.dock, in_group);
        Some(DropZones::new(zones, hit, takes).strip(strip).view(view))
    }

    /// Whether a drop on `spot`, which leaves the layout `after`, puts `unit` between two things the dock shows: groups of a
    /// column, columns, a dock and the canvas, or the canvas and the row under it. First or last in a column and at the edge
    /// of the window there is one thing beside it. A tab join is no such drop, and neither is one beside a frame, which
    /// takes a part of that frame.
    fn between(&self, spot: &DockSpot<P>, unit: &DragUnit<P>, after: &Layout<P>) -> bool {
        match spot {
            DockSpot::Tab { .. } | DockSpot::Group { side: DockSide::Center, .. } | DockSpot::Blocked => return false,
            DockSpot::Row { .. } => return true,
            _ => {}
        }
        let view = self.placing.as_ref().map(|placing| maximize(after, placing.maximized, placing.hide, placing.protected));
        let shown: &Layout<P> = view.as_ref().map_or(after, |view| &view.layout);
        let moved = moving_panels(self.layout, unit);
        let moves = |group: &Group<P>| group.panels.iter().any(|panel| moved.contains(panel));
        // A unit of several groups keeps them together, so the first and the last group tell what lies around it.
        let inside =
            |column: &Column<P>| [column.groups.first(), column.groups.last()].into_iter().all(|group| group.is_some_and(|group| !moves(group)));
        match moved.iter().find_map(|panel| shown.place(panel)) {
            Some(PanelPlace::Dock { path, column, .. }) => {
                let Some(Node::Dock { columns, .. }) = shown.root.as_ref().and_then(|root| node_at(root, &path)) else { return false };
                let Some(own) = columns.get(column) else { return false };
                // The columns of a dock are listed from the window edge inwards, and past the last one lies what the dock
                // stands beside.
                let new_column = own.groups.iter().all(moves);
                if new_column { column > 0 && (column + 1 < columns.len() || !path.is_empty()) } else { inside(own) }
            }
            Some(PanelPlace::Floating { window, .. }) => shown.floating.get(window).is_some_and(|window| inside(&window.column)),
            _ => false,
        }
    }

    /// What a drop at `at` lands on, the place the drag keeps first.
    fn landing(&self, at: Pos2) -> Option<Landing<P>> {
        DockTargets::<P>::landing(self.ctx, self.dock, at, drag::held_place(self.ctx))
    }

    /// Whether a drop of `unit` at `at` that no spot takes leaves the unit where it is: in a floating window, over the dock's
    /// panels and the boundaries between them, and on the place the unit has already.
    fn stays(&self, unit: &DragUnit<P>, at: Pos2) -> bool {
        let own = |landing: Landing<P>| on_unit(self.layout, &landing.spot, unit) || in_place(self.layout, &landing.spot, unit, self.permissions);
        self.placing.as_ref().is_some_and(|placing| placing.window.is_some())
            || DockTargets::<P>::over_panels(self.ctx, self.dock, at)
            || self.landing(at).is_some_and(own)
    }

    /// The refusal of a drop of `drag` at `at` that [`Self::take`] takes nowhere. `None` lets a window-wide target take it: a
    /// drop that floats the unit anywhere (Ctrl or Cmd), and one where the unit would not stay. A floating window moves with
    /// the pointer, whatever lies under it, and a tab alone in its window moves the window also from over it.
    fn refuse<D: DockDrag<P>>(&self, drag: &D, at: Pos2) -> Option<Arc<dyn Any + Send + Sync>> {
        let unit = drag.unit(self.layout).filter(|unit| !matches!(unit, DragUnit::Window(_)))?;
        let here = self.placing.as_ref().and_then(|placing| placing.window);
        let moves_here = here.is_some() && self.whole_window(&unit).map(|window| window.id) == here;
        (!drag::drop_modifiers(self.ctx).cmd && !moves_here && self.stays(&unit, at)).then(|| Arc::new(Stays) as Arc<dyn Any + Send + Sync>)
    }

    /// [`Self::float`] for the pointer at `at` in the target's own window: the action's rect is in `space`, and the marks
    /// are where the target's window shows that place. A float that shows in an OS window lands on the desktop, so it is
    /// under the pointer also where it reaches out of the float area; the area still tells which edge a strip keeps to.
    /// Such a window keeps its size in points on a monitor of another scale, so its mark has that size in the target's
    /// points. One in the app window stays inside the area, and its mark covers the pixels it takes there.
    fn float_under(&self, unit: &DragUnit<P>, at: Pos2, drag: &impl DockDrag<P>) -> Option<DockDropped<P>> {
        let space = self.space?;
        let Some(in_space) = self.in_space else { return self.float(space, unit, at, drag) };
        let native = self.shows_natively.is_some_and(|shows| shows(&moving_panels(self.layout, unit)));
        let (to, ratio) = in_space(at, self.whole_window(unit).filter(|_| native));
        let mut space = space.clone();
        if native {
            // Around the point that lies from `to` as the area's own centre, which splits the two edges, lies from the
            // pointer in the main window: a moved window keeps its rect in points of its own scale.
            let centre = to + (space.area.center() - in_space(at, None).0);
            space.area = Rect::from_center_size(centre, ((to - centre).abs() + space.area.size() * 2.0) * 2.0);
        }
        let mut dropped = self.float(&space, unit, to, drag)?;
        let back = |rect: Rect| {
            let shift = |corner: Pos2| (at - to) + (corner - to) * (1.0 / ratio - 1.0);
            Rect::from_min_max(rect.min + shift(rect.min), rect.max + shift(if native { rect.min } else { rect.max }))
        };
        if let DropMark::Region { area, .. } = dropped.mark {
            dropped.mark = DropMark::region(back(area));
        }
        if let Some(beside) = dropped.beside.as_mut() {
            beside.clear = back(beside.clear);
        }
        Some(dropped)
    }

    /// The floating window `unit` is the whole of.
    fn whole_window(&self, unit: &DragUnit<P>) -> Option<&Floating<P>> {
        let window = self.layout.floating.iter().find(|window| window.contains(unit.lead()))?;
        let moving = moving_panels(self.layout, unit);
        window.panels().all(|panel| moving.contains(panel)).then_some(window)
    }

    /// The unit floated under `at` ([`Self::float_under`]). With [`super::DropMarks::Lines`] nothing marks the area it takes.
    fn float_marked(&self, unit: &DragUnit<P>, at: Pos2, drag: &impl DockDrag<P>) -> Option<DockDropped<P>> {
        let mut dropped = self.float_under(unit, at, drag)?;
        if let (super::DropMarks::Lines, DropMark::Region { area, .. }) = (self.marks, dropped.mark) {
            dropped.mark = DropMark::slot(area, None);
        }
        Some(dropped)
    }

    /// The line of a tab insertion at `spot`, which applies to `applies`: the boundary beside a tab, or for a drop on the
    /// strip's free room, which adds the tab last, the end of the last tab shown. `None` for another spot.
    fn tab_line(&self, spot: &DockSpot<P>, applies: Rect) -> Option<[Pos2; 2]> {
        let line = spot.tab_line(applies, self.rtl)?;
        let DockSpot::Tab { anchor, .. } = spot else { return None };
        let end = DockTargets::<P>::tabs_end(self.ctx, self.dock, applies, self.rtl, |panel| panel == anchor);
        Some(end.map_or(line, |x| line.map(|at| Pos2::new(x, at.y))))
    }

    /// The mark of a drop of `unit` on a spot as a line, where the unit takes `area`: the line of the spot, as long as `area`
    /// along it, or for a tab join the group's frame and tab strip. A unit without an `area` of its own, such as a tool
    /// rail, has the whole line of the band it lands on. The unit's name shows in `area`, and at the line for a drop
    /// `between` two things, which make room for it on both sides of the line. `None` where the mark is no line: a reorder
    /// inside the unit's own group, a join of a group without a tab strip, and a unit without an `area` beside a group.
    fn line_mark(&self, landing: &Landing<P>, unit: &DragUnit<P>, area: Option<Rect>, between: bool) -> Option<DropMark> {
        let Landing { spot, applies, line: band, .. } = landing;
        let (applies, band) = (*applies, *band);
        if let DockSpot::Tab { anchor, .. } | DockSpot::Group { anchor, side: DockSide::Center } = spot {
            if on_unit(self.layout, spot, unit) {
                return None;
            }
            let group = members(self.layout, anchor);
            let in_group = |panel: &P| group.contains(panel);
            let strip = DockTargets::<P>::strip_rect(self.ctx, self.dock, in_group)?;
            // A minimized group shows its strip alone.
            let shown = DockTargets::<P>::group_rect(self.ctx, self.dock, in_group).unwrap_or(strip);
            return Some(DropMark::tabs(shown, strip, self.tab_line(spot, applies)));
        }
        let Some(area) = area else { return band.map(|line| DropMark::slot(applies, Some([line.min, line.max]))) };
        let (from, to) = match band.or_else(|| self.column_line(spot)) {
            Some(line) => (line.min, line.max),
            None => match spot.mark(applies, self.rtl)? {
                DropMark::Line { from, to, .. } => (from, to),
                _ => return None,
            },
        };
        // The line, and how far the area lies from starting at it.
        let (line, off) = if (to.x - from.x).abs() >= (to.y - from.y).abs() {
            ([Pos2::new(area.left(), from.y), Pos2::new(area.right(), from.y)], Vec2::new(0.0, from.y - area.top()))
        } else {
            let start = if self.rtl { area.right() } else { area.left() };
            ([Pos2::new(from.x, area.top()), Pos2::new(from.x, area.bottom())], Vec2::new(from.x - start, 0.0))
        };
        Some(DropMark::slot(if between { area.translate(off) } else { area }, Some(line)))
    }

    /// The line of the new column a drop on `spot`, a side of a group in a docked column, makes: the drop line of the
    /// column's edge there. Beside a rail that is the rail's outer edge, not the group's.
    fn column_line(&self, spot: &DockSpot<P>) -> Option<Rect> {
        let DockSpot::Group { anchor, side: side @ (DockSide::Start | DockSide::End) } = spot else { return None };
        let PanelPlace::Dock { path, column, .. } = self.layout.place(anchor)? else { return None };
        let Node::Dock { columns, .. } = node_at(self.layout.root.as_ref()?, &path)? else { return None };
        let own = columns.get(column)?;
        let in_column = |panel: &P| own.groups.iter().any(|group| group.panels.contains(panel));
        DockTargets::<P>::column_line(self.ctx, self.dock, *side, in_column)
    }

    /// The region a drop of `unit` on `spot` marks: for a tab join, the group it joins as shown now (production's
    /// mark: the group under the pointer, not the size it grows to); else the rect the panels of `unit` take in
    /// `after`, the layout once dropped. `None` without `placing` or a registered room, for a reorder inside the
    /// unit's own group, which marks only its tab line, and where the panels get no rect of their own.
    fn region(&self, spot: &DockSpot<P>, unit: &DragUnit<P>, after: &Layout<P>) -> Option<Rect> {
        let placing = self.placing.as_ref()?;
        if let DockSpot::Tab { anchor, .. } = spot {
            if on_unit(self.layout, spot, unit) {
                return None;
            }
            let group = members(self.layout, anchor);
            if let Some(rect) = DockTargets::<P>::group_rect(self.ctx, self.dock, |panel| group.contains(panel)) {
                return Some(rect);
            }
        }
        let room = DockTargets::<P>::room(self.ctx, self.dock)?;
        // The dock gives a toolbar's new column its steps with the move, so the mark is of the layout with them.
        let mut stepped = after.clone();
        let shown = |panel: &P| !placing.hide.hides(panel, placing.protected);
        if let Some(steps) = placing.sizes.missing_steps(self.layout, after, unit.lead(), placing.spec, &shown) {
            stepped.apply_with_permissions(steps, self.permissions).ok()?;
        }
        placed_rect(&stepped, &moving_panels(self.layout, unit), room, placing, self.rtl)
    }

    /// The unit floated in `space` under `at`, when it may float and the model takes it; `drag` holds its size where the
    /// drag started and the size of the icons it started on ([`float_drop`]).
    ///
    /// A unit that is the whole of a floating window already (a floating tool rail dragged by its grip,
    /// photocraft#16426) moves that window under `at`: it is floating, so floating it again would be refused. A collapsed
    /// window dragged by its icons keeps its size, and its strip lands under the pointer. A unit dragged out of a
    /// collapsed column's open flyout keeps its shown panel open with the actions in [`DockDropped::then`].
    fn float(&self, space: &FloatSpace<P>, unit: &DragUnit<P>, at: Pos2, drag: &impl DockDrag<P>) -> Option<DockDropped<P>> {
        // The window's own chrome: its title row lands under the pointer, and the outline is as tall as the window.
        // A panel the area hides does not show in the window, so it decides nothing.
        let mut held = moving_panels(self.layout, unit);
        if let Some(placing) = &self.placing {
            held.retain(|panel| !placing.hide.hides(panel, placing.protected));
        }
        let space = &space.clone().for_window_of(&held);
        let (source, strip, press) = (drag.source(), drag.strip(), drag.press());
        let follow = |after: &Layout<P>| {
            if strip.is_some() {
                return Vec::new();
            }
            let lead = unit.lead();
            let shown = match (unit, drag.shown()) {
                (DragUnit::Group(_), Some(key)) => self
                    .layout
                    .place(lead)
                    .and_then(|place| self.layout.group(&place))
                    .and_then(|group| group.panels.iter().find(|panel| PanelKey::of(*panel) == key))
                    .unwrap_or(lead),
                _ => lead,
            };
            keep_open_after_float(self.layout, after, shown)
        };
        if let Some(window) = self.whole_window(unit) {
            // The point grabbed stays under the pointer, inside the float area; without the press, the title row.
            let (rect, edge, mark) = match (press, strip.filter(|_| window.column.iconic)) {
                (Some(press), _) => {
                    let moved = window.rect.translate(at - press);
                    let rect = Rect::from_min_size(moved.min.min(space.area.max - moved.size()).max(space.area.min), moved.size());
                    (rect, None, rect)
                }
                (None, Some(strip)) => {
                    let (rect, edge, shown) = strip_under_pointer(space, at, strip, window.rect.size(), self.rtl);
                    (rect, Some(edge), shown)
                }
                (None, None) => {
                    let rect = under_pointer(space, at, space.size_of(unit, source).min(space.area.size()));
                    (rect, None, rect)
                }
            };
            let moved = Action::move_floating_with_edge(unit.lead().clone(), rect, edge);
            // A move keeps the arrangement (`takes` asks for a change of it): the model need only take the action.
            let mut after = self.layout.clone();
            let taken = after.apply_with_permissions(moved.clone(), self.permissions).is_ok();
            return ((self.permissions)(unit.lead()).movable && taken).then(|| DockDropped {
                then: follow(&after),
                action: moved,
                mark: DropMark::region(mark),
                beside: edge.map(|_| NameBeside::new(mark)),
                place: None,
            });
        }
        if !(self.permissions)(unit.lead()).floatable {
            return None;
        }
        let floated = float_drop(unit, &space.clone().fitted(drag.fitted()), at, source, strip, self.rtl);
        let after = applied(self.layout, &floated.action, self.permissions)?;
        Some(DockDropped { then: follow(&after), ..floated })
    }
}

/// Whether `spot` is a side edge the dock column of `unit` stands at already: the model takes the drop and it changes
/// nothing, so a release there leaves the unit where it is.
fn in_place<P: Clone + Eq + Hash>(layout: &Layout<P>, spot: &DockSpot<P>, unit: &DragUnit<P>, permissions: &dyn Fn(&P) -> Permissions) -> bool {
    let DockSpot::Edge(side @ (DockSide::Start | DockSide::End)) = spot else {
        return false;
    };
    if !matches!(layout.place(unit.lead()), Some(PanelPlace::Dock { .. })) || !permissions(unit.lead()).movable {
        return false;
    }
    // The action an edge drop makes, as `spot_action` makes it for [`DockSpot::Edge`].
    let moved = moving_panels(layout, unit);
    let protected = |panel: &P| permissions(panel).is_protected();
    let skip = |panel: &P| moved.contains(panel);
    layout.edge_anchor(layout.edge_narrows(*side, &protected), &protected, &skip).is_some_and(|anchor| {
        let action = beside(unit, anchor, DockPlacement::Edge(*side));
        let mut after = layout.clone();
        after.apply_with_permissions(action, permissions).is_ok() && after.same_arrangement(layout)
    })
}

/// Whether `spot` lies on a group that `unit` moves panels out of: a release there that docks nowhere leaves the unit
/// where it is.
fn on_unit<P: Clone + Eq + Hash>(layout: &Layout<P>, spot: &DockSpot<P>, unit: &DragUnit<P>) -> bool {
    let moved = moving_panels(layout, unit);
    let touches = |anchor: &P| members(layout, anchor).iter().any(|panel| moved.contains(panel));
    match spot {
        DockSpot::Tab { anchor, .. } | DockSpot::Group { anchor, .. } | DockSpot::Column { anchor, .. } => touches(anchor),
        DockSpot::Seam { before, after } => touches(before) || touches(after),
        DockSpot::Row { below, .. } => touches(below),
        _ => false,
    }
}

impl<P: Clone + Eq + Hash + Send + 'static> DropTarget<PanelDrag> for DockDropTarget<'_, P> {
    type Drop = DockDropped<P>;

    fn accept(&self, payload: &PanelDrag, at: Pos2, op: DropOperation) -> Option<DockDropped<P>> {
        self.take(payload, at, op)
    }

    fn mark(&self, drop: &DockDropped<P>) -> DropMark {
        drop.mark
    }

    fn name_beside(&self, drop: &DockDropped<P>) -> Option<NameBeside> {
        drop.beside.clone()
    }

    fn place(&self, drop: &DockDropped<P>) -> Option<Id> {
        drop.place
    }

    fn refusal(&self, payload: &PanelDrag, at: Pos2) -> Option<Arc<dyn Any + Send + Sync>> {
        self.refuse(payload, at)
    }
}

impl<P: Clone + Eq + Hash + Send + 'static> DropTarget<GroupDrag<P>> for DockDropTarget<'_, P> {
    type Drop = DockDropped<P>;

    fn accept(&self, payload: &GroupDrag<P>, at: Pos2, op: DropOperation) -> Option<DockDropped<P>> {
        self.take(payload, at, op)
    }

    fn mark(&self, drop: &DockDropped<P>) -> DropMark {
        drop.mark
    }

    fn name_beside(&self, drop: &DockDropped<P>) -> Option<NameBeside> {
        drop.beside.clone()
    }

    fn place(&self, drop: &DockDropped<P>) -> Option<Id> {
        drop.place
    }

    fn refusal(&self, payload: &GroupDrag<P>, at: Pos2) -> Option<Arc<dyn Any + Send + Sync>> {
        self.refuse(payload, at)
    }
}

/// The arrangement a dock drag started on: the dock area and the generation of the workspace it showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, crate::contract::MemoProps)]
#[doc(hidden)]
pub struct Arrangement {
    pub dock: Id,
    pub generation: u64,
}

/// The env value a dock area puts into its body: the arrangement it shows. `None` outside a dock area.
#[derive(Clone, Copy, PartialEq, crate::contract::MemoProps)]
struct InDock(Option<Arrangement>);

impl EnvValue for InDock {
    fn root() -> Self {
        InDock(None)
    }
}

/// Publishes the arrangement a dock area shows to its body, where every tab and group drag records it.
pub(crate) fn publish(values: &mut AppValues, shown: Option<Arrangement>) {
    values.set(InDock(shown));
}

/// The arrangement of the dock area around the component that reads `env`, which a tab or group drag started there
/// records.
pub(crate) fn started(env: &EnvView<'_>) -> Option<Arrangement> {
    env.get::<InDock>().0
}

/// Starts the drag of `unit`, whose shown panel is `active` and whose size where it starts is `source`. A group or a
/// column shows `name` inside the region its drop would take ([`DragPreview::Named`]). A window moves itself, so its
/// drag shows nothing and `name` is `None`.
pub fn start_group_drag<P, C>(cx: &mut Cx<'_, C>, unit: DragUnit<P>, active: PanelKey, source: Option<Vec2>, name: Option<Label>)
where
    P: Clone + Send + Sync + 'static,
    C: Component,
{
    let preview = name.map_or(DragPreview::None, DragPreview::Named);
    let started = started(&cx.env);
    cx.start_drag(GroupDrag { unit, active, source, fitted: None, strip: None, press: None, started, title_row: false }, preview);
}

/// Starts the drag of the floating window that holds `anchor`, whose shown panel is `active`, at its `size`: a move by
/// its title row when `title_row`, else a panel drag the window took over ([`GroupDrag::title_row`]).
pub(crate) fn start_window_drag<P, C>(cx: &mut Cx<'_, C>, anchor: P, active: PanelKey, size: Vec2, title_row: bool)
where
    P: Clone + Send + Sync + 'static,
    C: Component,
{
    let started = started(&cx.env);
    let drag = GroupDrag { unit: DragUnit::Window(anchor), active, source: Some(size), fitted: None, strip: None, press: None, started, title_row };
    cx.start_drag(drag, DragPreview::None);
}

/// Starts the drag of `unit` out of a collapsed column, from its icons of size `strip`, whose shown panel is
/// `active`: the region its drop would take shows `label`, and a float of the unit lands collapsed with its strip under
/// the pointer ([`float_drop`]), its icon and `label` beside it.
pub fn start_icon_drag<P, C>(cx: &mut Cx<'_, C>, unit: DragUnit<P>, active: PanelKey, strip: Vec2, label: Label)
where
    P: Clone + Send + Sync + 'static,
    C: Component,
{
    let started = started(&cx.env);
    cx.start_drag(
        GroupDrag { unit, active, source: None, fitted: None, strip: Some(strip), press: None, started, title_row: false },
        DragPreview::Named(label),
    );
}

/// Ends a running tab or group drag that started on `shown`'s dock under another generation: another arrangement
/// replaced the workspace, and the panel or group the drag names may be gone or elsewhere. The dock's own edits keep
/// the generation, and so the drag.
#[doc(hidden)]
pub fn end_replaced_drags<P: Send + Sync + 'static>(ctx: &Context, shown: Arrangement) {
    let replaced = |started: Option<Arrangement>| started.is_some_and(|started| started.dock == shown.dock && started != shown);
    if drag::active::<PanelDrag>(ctx).is_some_and(|drag| replaced(drag.started))
        || drag::active::<GroupDrag<P>>(ctx).is_some_and(|drag| replaced(drag.started))
    {
        drag::cancel(ctx, CancelReason::HostChanged);
    }
}
