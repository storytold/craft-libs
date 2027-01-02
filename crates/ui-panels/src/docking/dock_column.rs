//! `DockColumn`: a column of a side dock with its column bar and stacked groups, and the pure size rules of columns.
//!
//! The column is one container. Its bar is a `TitleRow` (a disclosure that collapses the column to icons and a menu
//! action) over a drag band; the groups below it stack at the heights `group_heights` gives and are shown by the
//! caller's group view. The column registers its edge bands and seams as drop spots of the dock and reports what the
//! user did; the dock decides what a drop changes.

use super::divider::{self, Divider, EdgeReach};
use super::group::strip_surface;
use super::{
    CardInset, ColumnBeside, ColumnsBeside, DividerKind, DockCommands, DockSizes, DockSpot, DockTargets, DockWords, DragUnit, PanelKey, PanelSpec,
    Splitter,
};
use crate::contract::{
    Access, BodyCx, Common, Component, Container, ContainerProps, Cx, NoValue, Outcome, Pad, PaintUi, PartsCx, Pointer as _, Props as _, Role,
    ShowContainer as _, Sizing, WordSetCx as _,
};
use crate::menu::GroupItem;
use crate::runtime::env::{AppValues, Label};
use crate::runtime::focus::KeyUse;
use crate::style::{ComponentStyle, Corners, FocusLook, StyleCx, SurfaceEdge, SurfaceKind, SurfaceStyle, UiTokens};
use crate::tabs::PanelTabLook;
use craft_behavior::divider::{self as push, Segment};
use craft_behavior::dock::{Column, DockEdge, Group};
use craft_behavior::{Axis, CancelReason, DockSide, Flow, Metrics, PartKey, Sense, Value};
use egui::{Context, Id, Pos2, Rect, Response, Ui};
use std::fmt::Debug;
use std::hash::Hash;

#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "suite")]
pub(crate) mod trials;

mod bar;
pub(crate) mod sizing;

use bar::panel_names;

pub(super) use bar::{
    BarRecord, CHEVRON, ColumnGrip, ColumnRowsFn, ColumnStatesFn, HostRows, MenuAsk, bar_band, bar_name, bar_slots, describe_chevron, paint_chevron,
    points_right, show_bar,
};
pub(super) use sizing::least_body;
pub use sizing::{
    GroupSize, column_cells, column_height_limits, column_scrolls, fit_widths, group_heights, scale_widths, stacked, stacked_height,
    stacked_saved_height, width_bounds,
};
use sizing::{ROUNDING, group_sizes, scrolled_heights};

/// The host's script name for a source's access node.
type SourceKeyFn<'a, P> = &'a dyn Fn(&super::sources::SourceKind<P>) -> Option<std::sync::Arc<str>>;

const DIVIDER: PartKey = PartKey::new("divider");
const EDGE: PartKey = PartKey::new("edge");

/// Where a column's bar is. A dock column and a floating window are both one column; the window's title row is the
/// bar of the column it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColumnBar {
    /// The column shows its own bar (the double arrow and the band that moves the column and opens its menu), the
    /// divider of its inner edge, its frame and the drop bands of its two edges: a column of a side dock.
    #[default]
    Own,
    /// The column fills a floating window, whose frame, edges and title row carry what `Own` shows: the column shows
    /// no bar, no edge divider and no frame, and registers no edge bands, since nothing goes beside a floating column.
    Window,
}

impl ColumnBar {
    /// The height of the column's bar: the dock's bar height for `Own`, none for `Window`.
    pub(super) fn height(self, sizes: &DockSizes) -> f32 {
        match self {
            ColumnBar::Own => sizes.bar,
            ColumnBar::Window => 0.0,
        }
    }
}

/// What a column's double arrow does, which names it and sets where it points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ColumnArrow {
    /// Collapses the column to icons, or expands it.
    #[default]
    Collapse,
    /// Switches a stepped column ([`DockSizes::stepped`](super::DockSizes::stepped)) between one and two steps. Holds the steps it shows.
    Steps(u16),
    /// Nothing: the column neither collapses nor has steps. It shows no double arrow, and its menu offers no
    /// collapse.
    Fixed,
}

impl ColumnArrow {
    /// The arrow of `column`: an expanded column whose panels do not collapse (`collapses` false) switches steps
    /// when it is stepped and has none otherwise; any other column collapses or expands.
    pub fn of<P>(column: &Column<P>, sizes: &DockSizes, spec: &dyn Fn(&P) -> PanelSpec, collapses: bool) -> Self {
        if collapses || column.iconic {
            return ColumnArrow::Collapse;
        }
        sizes.stepped(column, spec).map_or(ColumnArrow::Fixed, |(_, steps)| ColumnArrow::Steps(steps))
    }

    /// The steps a click gives a stepped column: two from one, else one. `None` for any other arrow.
    pub fn switched_steps(self) -> Option<u16> {
        match self {
            ColumnArrow::Steps(steps) => Some(if steps == 1 { 2 } else { 1 }),
            ColumnArrow::Collapse | ColumnArrow::Fixed => None,
        }
    }

    /// Whether the column shows a double arrow.
    pub(super) fn shown(self) -> bool {
        self != ColumnArrow::Fixed
    }

    /// Whether a click sends the column towards the edge it keeps to: collapsing the `expanded` column, or narrowing a
    /// stepped one.
    pub(super) fn towards_edge(self, expanded: bool) -> bool {
        match self {
            ColumnArrow::Collapse | ColumnArrow::Fixed => expanded,
            ColumnArrow::Steps(steps) => steps > 1,
        }
    }

    /// The arrow's name: what a click on it does to the `expanded` or collapsed column.
    pub(super) fn name(self, words: &DockWords, expanded: bool) -> Label {
        let word = match self {
            ColumnArrow::Collapse | ColumnArrow::Fixed if expanded => &words.collapse_column,
            ColumnArrow::Collapse | ColumnArrow::Fixed => &words.expand_column,
            ColumnArrow::Steps(1) => &words.two_steps,
            ColumnArrow::Steps(_) => &words.one_step,
        };
        Label::from(word.as_str().to_owned())
    }
}

/// The caller's view of one group: the group, the rect it takes and the body step's context. The dock passes the
/// group to `DockPanels::group_view` or shows a `DockGroup` in it.
pub type GroupView<'a, P> = Box<dyn FnMut(&Group<P>, Rect, &mut Ui, &mut BodyCx<'_>) + 'a>;

/// What a dock column reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct DockColumnOutput<P> {
    /// The column's response.
    pub response: Response,
    /// The rect the column took, for `DockAreaOutput::columns`.
    pub placed: Rect,
    /// The user asked to collapse the column to icons (`true`); the host sets `Column::iconic`.
    pub iconic: Option<bool>,
    /// The dock row the user picked in the column menu from the bar's own rows.
    pub picked: Option<GroupItem>,
    /// The dock row the user picked in the column menu from the host's rows ([`DockColumn::column_menu_after`]).
    pub after_picked: Option<GroupItem>,
    /// The dock commands the user ran from the host's rows of the column menu; the host runs them on the column's
    /// first panel.
    pub after_commands: Vec<DockCommands>,
    /// The groups whose height the user changed this pass, each named by its first panel, with the new height. Where the
    /// column scrolls ([`DockColumn::saved_height_floors`]) the last open group is not named: it fills the column.
    pub resized: Vec<(P, f32)>,
    /// The width the user gave the column on its inner edge this pass.
    pub width: Option<f32>,
    /// The dividers drawn this pass: between each two open groups and on the inner edge, each with the rect of its
    /// handle and the id of the handle's accessibility node.
    pub dividers: Vec<(DividerKind<P>, Rect, Id)>,
    /// The divider the pointer drags, also in a pass without a move; `None` in the pass of its release and for a key's
    /// move.
    pub dragged: Option<DividerKind<P>>,
    /// The drag of one of the dividers ended in this pass without a release, by Escape for one, and why: the host gives
    /// the column back the sizes the drag began with. `None` when the host ended the press, which keeps the sizes.
    pub canceled: Option<CancelReason>,
    /// Set while the pointer drags the divider between two of the column's groups, and in the pass a key moves it: the
    /// shown height of each open group but the last that was never resized, is taller than the height saved for it, or is
    /// shorter than that height within its most height, named by the group's first panel. A host that scrolls the column
    /// makes it no shorter until the drag ends, so the scroll does not move the divider away from the pointer. When the
    /// groups fit without a scroll after the drag or the key, the host saves the heights that would change, so neither the
    /// end of the scroll nor a new share of the room moves the divider, and the height of a shorter group whose saved
    /// height would make the column scroll. To tell whether they fit, a group that shows shorter than its saved height
    /// counts at the height it shows. The host saves nothing after a canceled drag ([`canceled`](Self::canceled)), or
    /// after a drag that moved nothing in a column with room for its groups.
    pub dividing: Option<Vec<(P, f32)>>,
}

impl<P> Outcome for DockColumnOutput<P> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of a dock column: the sizes its bar, groups and drop bands take.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DockColumnStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the dock gives it its rect, and its parts are laid out in the whole of it")]
    metrics: Metrics,
    /// The ring around the chevron or the divider that has keyboard focus.
    #[style(focus)]
    pub focus: FocusLook,
    /// The docking sizes: the column bar, the group headers, the dividers and the drop bands.
    #[style(closed = "the dock lays its columns and windows out from the same tokens; a `TokenAdjust` changes both")]
    sizes: DockSizes,
    /// The padding at the end edge of a tool rail docked at the start: its resize divider reaches into at most half of
    /// it (`space.pad.control`).
    #[style(closed = "the rail in the column pads its buttons by the same token; a `TokenAdjust` changes both")]
    rail_end_pad: f32,
    /// The card of a column shown as one ([`card`](DockColumn::card)).
    #[style(
        closed = "every column of the dock takes the same card, and the groups paint their own surfaces over it; a `TokenAdjust` changes them all"
    )]
    card: SurfaceStyle,
    /// The bar across a card's top beside block tabs ([`card_bar_style`]).
    #[style(
        closed = "every column of the dock takes the same card, and the groups paint their own surfaces over it; a `TokenAdjust` changes them all"
    )]
    card_bar: SurfaceStyle,
}

/// One column of a side dock: the column bar over the stacked groups of `column`. Show it with
/// [`show_groups`](DockColumn::show_groups); the closure shows one group in the rect it is given, through
/// `DockPanels::group_view` or a `DockGroup`. A double click on the bar collapses the column to icons; the bar's
/// drag starts the move of the column through the drag session; Enter on the bar's menu button, the Menu key and a right
/// click open the column menu, whose own dock rows come back in `picked` (a host's rows,
/// [`column_menu_after`](DockColumn::column_menu_after), in `after_picked` and `after_commands`). A divider between two
/// open groups resizes them by pointer or with the arrow keys.
///
/// The column registers the drop bands of its two edges (`DockSpot::column`) and of the seams between its groups
/// (`DockSpot::seam`), its bar (a group above the first) and the empty room under its last group (a group below it) with
/// the dock `dock` every pass.
///
/// In a floating window ([`ColumnBar::Window`]) the window's title row is the column's bar and the window's edges
/// size it: the column shows its groups and their dividers only, and registers its seams and its empty room.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, probe(DockColumn<'static, u8>))]
pub struct DockColumn<'a, P: Value + Hash + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    dock: Id,
    column: &'a Column<P>,
    spec: &'a dyn Fn(&P) -> PanelSpec,
    /// Whether Auto-Collapse Iconic Panels is on, which the column menu shows as checked.
    #[prop]
    auto_collapse: bool,
    /// The rows the host puts at the end of the menu of the column's own bar, whose first row then has the name it has
    /// in the tab menu (Collapse to Icons, Expand Panels). A column that does not collapse shows none. A dock row comes
    /// back in [`DockColumnOutput::after_picked`] and a dock command ([`DockCommands`]) in
    /// [`DockColumnOutput::after_commands`], both for the column's first panel; other command rows run by themselves.
    /// The rows are built only while the menu is open.
    #[prop]
    column_menu_after: Option<ColumnRowsFn<'a>>,
    /// The states of the dock commands among the [`column_menu_after`](DockColumn::column_menu_after) rows, as they
    /// apply to the column's first panel ([`dock_states`](super::dock_states)): they enable, check and title those
    /// rows. A command with no state shows enabled. Read only while the menu is open.
    #[prop]
    column_menu_command_states: Option<ColumnStatesFn<'a>>,
    /// The window edge the column's dock sits on; the column's inner edge faces away from it.
    #[prop]
    edge: DockEdge,
    /// Where the column's bar is: its own (a dock column) or its floating window's title row.
    #[prop]
    bar: ColumnBar,
    /// What the double arrow of the column's own bar does ([`ColumnArrow::of`]).
    #[prop]
    arrow: ColumnArrow,
    /// The rect the dock may grow within, which bounds how wide its inner edge can make the column.
    #[prop]
    within: Rect,
    /// Which inset the outer side of the column's card takes, when it shows as one
    /// ([`DockConfig::column_cards`](super::DockConfig::column_cards), [`DockSizes::card_place`]): its bar and groups
    /// sit inside the card, inset by that on its outer side and by [`DockSizes::card`] on its top and bottom.
    #[prop]
    card: Option<CardInset>,
    /// What stands beside this column, whose icons the bands of the shared edges keep clear of.
    #[prop]
    beside: ColumnsBeside,
    /// The column's body scrolls: each open group keeps its minimum or its finite saved height, whichever is taller, but
    /// no more than its most height, and the last one fills the body, no shorter than its minimum. The divider above the
    /// last one may move down past that minimum and make the groups longer than the body.
    #[prop]
    saved_height_floors: bool,
    /// The height of the view a column with [`saved_height_floors`](DockColumn::saved_height_floors) scrolls in. During a
    /// drag the last group then grows past its most height by no more than the column is longer than the view, which is
    /// the height the release can take back. Without it, or with one that is negative or not finite, the last group takes
    /// any height during a drag.
    #[prop(quantity = "points, the view's height")]
    view_height: Option<f32>,
    /// The script name the host gives each source's access node; none from the host, no key.
    #[prop]
    source_key: Option<SourceKeyFn<'a, P>>,
    /// The hint the host gives each divider ([`DockPanels::source_hint`](super::DockPanels::source_hint)); none from
    /// the host, no hint.
    #[prop]
    source_hint: Option<super::SourceHintFn<'a, P>>,
    /// The look of the dock's panel tabs ([`DockConfig::tab_look`](super::DockConfig::tab_look)): the column's bar
    /// lies on the surface the groups' tab strips do.
    #[prop]
    tab_look: PanelTabLook,
    /// Whether the column's dividers, its inner edge among them, hold the sizes ([`Divider::held`]), as a locked layout
    /// asks ([`DockConfig::lock_holds_sizes`](super::DockConfig::lock_holds_sizes)). Off by default.
    #[prop]
    hold_sizes: bool,
    /// The plan `parts` laid out this pass, which update, paint and access read.
    laid: Option<Plan>,
    resized: Vec<(P, f32)>,
    width: Option<f32>,
    /// The bar's chevron was clicked this pass: the column collapses to icons.
    collapse: bool,
    /// What [`DockColumnOutput::dragged`] reports.
    dragged: Option<DividerKind<P>>,
    /// What [`DockColumnOutput::canceled`] reports.
    canceled: Option<CancelReason>,
    /// What [`DockColumnOutput::dividing`] reports.
    dividing: Option<Vec<(P, f32)>>,
}

impl<'a, P: Value + Hash + Debug + 'static> DockColumn<'a, P> {
    /// A column named `label` of the dock `dock`, over `column`; `spec` reads each panel's limits and heights.
    pub fn new(label: impl Into<Label>, dock: Id, column: &'a Column<P>, spec: &'a dyn Fn(&P) -> PanelSpec) -> Self {
        let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::None);
        DockColumn {
            common: Common::new(),
            props,
            dock,
            column,
            spec,
            auto_collapse: false,
            column_menu_after: None,
            column_menu_command_states: None,
            edge: DockEdge::Start,
            bar: ColumnBar::Own,
            arrow: ColumnArrow::Collapse,
            within: Rect::NOTHING,
            card: None,
            beside: ColumnsBeside::default(),
            saved_height_floors: false,
            view_height: None,
            source_key: None,
            source_hint: None,
            tab_look: PanelTabLook::Plain,
            hold_sizes: false,
            laid: None,
            resized: Vec::new(),
            width: None,
            collapse: false,
            dragged: None,
            canceled: None,
            dividing: None,
        }
        .label(label)
    }

    /// Shows the column; `view` shows one group in the rect it gets.
    pub fn show_groups(self, ui: &mut Ui, view: impl FnMut(&Group<P>, Rect, &mut Ui, &mut BodyCx<'_>) + 'a) -> DockColumnOutput<P> {
        self.show_groups_in(ui, None, view)
    }

    fn shown_arrow(&self) -> ColumnArrow {
        match self.arrow {
            ColumnArrow::Steps(_) if self.hold_sizes => ColumnArrow::Fixed,
            arrow => arrow,
        }
    }

    /// Shows the column at `rect` with no allocation, so its paint is clipped by the dock and not by a region of its
    /// own: the accent line of its edge reaches into the gutter beside it.
    #[doc(hidden)]
    pub fn show_groups_at(self, ui: &mut Ui, rect: Rect, view: impl FnMut(&Group<P>, Rect, &mut Ui, &mut BodyCx<'_>) + 'a) -> DockColumnOutput<P> {
        self.show_groups_in(ui, Some(rect), view)
    }

    fn show_groups_in(
        mut self,
        ui: &mut Ui,
        at: Option<Rect>,
        mut view: impl FnMut(&Group<P>, Rect, &mut Ui, &mut BodyCx<'_>) + 'a,
    ) -> DockColumnOutput<P> {
        self = self.with_changes(ui);
        let (column, spec, auto_collapse, edge, own, arrow, card) =
            (self.column, self.spec, self.auto_collapse, self.edge, self.bar, self.shown_arrow(), self.card);
        let (scroll, states, hold_sizes) = ((self.saved_height_floors, self.view_height), self.column_menu_command_states, self.hold_sizes);
        let after = self.column_menu_after.map(|rows| HostRows { rows, states });
        let mut bar = BarRecord::default();
        let shown = &mut bar;
        let body = move |ui: &mut Ui, body: &mut BodyCx<'_>| {
            let Some(style) = body.style::<DockColumn<'_, P>>() else { return };
            let sizes = style.sizes;
            let inner = card_rect(body.rect, card, &sizes, edge, body.env.direction().is_rtl());
            if inner != body.rect {
                // The groups' own surfaces keep to the card's rounded corners.
                crate::primitives::frame_surfaces(ui, inner, style.card.radius);
            }
            // The bar and the groups at the heights this pass's drag leaves them, in the measuring run and the real
            // run alike: the same plan `parts` lays out, so the dividers sit at the seams.
            let drags =
                |key: u64, divider: &Divider| divider::drag_coord(body.part_press(DIVIDER.at(key)), body.rect, false, &divider.held(hold_sizes));
            let plan = column_plan(column, spec, inner, own, &sizes, scrolled_past(scroll, body.rect), drags);
            if own == ColumnBar::Own {
                let band = bar_band(ui, plan.bar, edge);
                *shown = show_bar(ui, band, true, auto_collapse, arrow, false, after, None, column_grip(column, spec, body));
            }
            for (group, rect) in column.groups.iter().zip(&plan.groups) {
                view(group, *rect, ui, body);
            }
        };
        let mut output = match at {
            Some(rect) => self.show_at(ui, rect, body),
            None => self.show(ui, body),
        }
        .output;
        output.iconic = bar.iconic.or(output.iconic);
        output.picked = bar.picked;
        output.after_picked = bar.after_picked;
        output.after_commands = bar.after_commands;
        output
    }

    /// The divider on the column's inner edge, which moves between the width bounds of its panels, or of its steps
    /// for a stepped column ([`stepped`](super::stepped)), whose host takes the width as whole steps; a card's inset
    /// on top.
    fn edge_divider(&self, rect: Rect, sizes: &DockSizes) -> Divider {
        let (least, most) = sizes.shown_bounds(self.column, self.spec);
        let inset = self.card.map_or(0.0, |place| sizes.inset(place));
        let (least, most) = (least + inset, most + inset);
        Divider::column_edge(rect, self.edge, (least, most.min((self.within.width() - sizes.least_pane).max(rect.width()))), sizes.reach)
            .held(self.hold_sizes)
    }

    /// The dividers between the open groups of `plan` in the column's `rect` ([`Plan::dividers`]).
    fn group_dividers(&self, plan: &Plan, rect: Rect, rtl: bool, sizes: &DockSizes) -> Vec<(u64, usize, Divider)> {
        let dividers = plan.dividers(plan.divider_room(rect, rtl), sizes.reach).into_iter();
        dividers.map(|(key, index, divider)| (key, index, divider.held(self.hold_sizes))).collect()
    }

    /// Returns the divider's reach into the end padding of a start-docked rail, limited to half that padding.
    fn edge_reach(&self, style: &DockColumnStyle) -> Option<f32> {
        let sizes = &style.sizes;
        (self.bar == ColumnBar::Own && self.edge == DockEdge::Start && sizes.stepped(self.column, self.spec).is_some())
            .then_some(sizes.reach.min(style.rail_end_pad) / 2.0)
    }

    /// Takes the width the coordinate `coord` of the inner edge asks for, kept within the divider's travel.
    fn move_edge(&mut self, rect: Rect, divider: &Divider, coord: f32) {
        let width = Divider::column_width(rect, self.edge, coord.clamp(divider.lo, divider.hi));
        if (width - rect.width()).abs() > f32::EPSILON {
            self.width = Some(width);
        }
    }

    /// Where the column's bar and groups sit in `rect`: inside its card, if it shows as one.
    fn inner(&self, rect: Rect, rtl: bool, sizes: &DockSizes) -> Rect {
        card_rect(rect, self.card, sizes, self.edge, rtl)
    }

    fn anchor(&self, group: usize) -> Option<&P> {
        self.column.groups.get(group).and_then(|group| group.panels.first())
    }
}

/// The card of a docked column in `rect`, the column's rect in a dock on the window edge `edge`: `rect` inset by
/// the card's outer inset at `card` ([`DockSizes::inset`]) on its outer side, the one towards `edge`, and by
/// [`DockSizes::card`] on its top and bottom; `rect` for a column that is no card.
pub(crate) fn card_rect(rect: Rect, card: Option<CardInset>, sizes: &DockSizes, edge: DockEdge, rtl: bool) -> Rect {
    let Some(outer) = card.map(|place| sizes.inset(place)) else { return rect };
    let inner = rect.shrink2(egui::vec2(0.0, sizes.card));
    if (edge == DockEdge::Start) != rtl { inner.with_min_x(inner.left() + outer) } else { inner.with_max_x(inner.right() - outer) }
}

/// The look of a docked column's card ([`DockConfig::column_cards`](super::DockConfig::column_cards)): `surface.panel`
/// with `shape.radius.surface` corners and no edge.
pub(crate) fn card_style(cx: &StyleCx<'_>) -> SurfaceStyle {
    SurfaceStyle { radius: UiTokens::corner(cx.tokens.shape.radius.surface), edge: SurfaceEdge::None, shadow: None, ..cx.surface(SurfaceKind::Panel) }
}

/// The look of a card's bar beside block tabs ([`PanelTabLook::Block`]): the strips' surface with the card's top
/// corners ([`card_style`]) and square lower corners.
pub(crate) fn card_bar_style(cx: &StyleCx<'_>) -> SurfaceStyle {
    let card = UiTokens::corner(cx.tokens.shape.radius.surface);
    SurfaceStyle { radius: egui::CornerRadius { sw: 0, se: 0, ..card }, ..cx.surface(strip_surface(PanelTabLook::Block)) }
}

/// Paints a column in `rect` whose content sits in `card`, with its own `bar` if it has one, beside tabs in `look`: the
/// card over the dock's background where the column is one, else the column's panel surface; the bar on the surface
/// of the dock's strips. A card's bar is part of the card, unless the strips have a surface of their own
/// ([`PanelTabLook::Block`]): then the bar is painted in `bar_style` across the card's top, with the card's top
/// corners, and the card's foot below it takes the card's lower corners.
pub(crate) fn paint_card(
    ui: &mut PaintUi<'_>,
    rect: Rect,
    card: Rect,
    style: &SurfaceStyle,
    bar_style: &SurfaceStyle,
    bar: Option<Rect>,
    look: PanelTabLook,
) {
    let strip = strip_surface(look);
    if card == rect {
        ui.draw().surface(rect, SurfaceKind::Panel, Corners::All);
        if let Some(bar) = bar {
            ui.draw().surface(bar, strip, Corners::None);
        }
        return;
    }
    ui.draw().surface(rect, SurfaceKind::Background, Corners::None);
    match bar.filter(|bar| look == PanelTabLook::Block && bar.height() > 0.0) {
        Some(bar) => {
            // The foot starts at the bar's lower edge.
            if bar.bottom() < card.bottom() {
                let mut foot = *style;
                (foot.radius.nw, foot.radius.ne) = (0, 0);
                ui.draw().surface_styled(card.with_min_y(bar.bottom()), &foot);
            }
            ui.draw().surface_styled(bar, bar_style);
        }
        None => ui.draw().surface_styled(card, style),
    }
}

/// Where the groups of `column` sit in `rect`, the column's rect with its bar `bar`, as the column lays them out while
/// no divider between them is dragged.
pub fn group_rects<P>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec, rect: Rect, bar: ColumnBar, sizes: &DockSizes) -> Vec<Rect> {
    column_plan(column, spec, rect, bar, sizes, None, |_, _| None).groups
}

/// How much taller the column in `rect` is than the view it scrolls in, from whether it scrolls
/// ([`DockColumn::saved_height_floors`]) and the height of the view ([`DockColumn::view_height`]): `None` for a column
/// that does not scroll, `f32::INFINITY` where the height of the view is not known. A negative height and one that is not
/// finite count as not known.
fn scrolled_past((scrolls, view): (bool, Option<f32>), rect: Rect) -> Option<f32> {
    let view = view.filter(|view| view.is_finite() && *view >= 0.0);
    scrolls.then(|| view.map_or(f32::INFINITY, |view| (rect.height() - view).max(0.0)))
}

/// The bar and body of the column in `rect`, and the groups stacked in the body, with the drags `drags` makes of
/// the dividers between open groups (the divider's part index and the divider as laid out before the drag). A
/// column in a floating window has an empty bar on top. `scroll` is how much taller a scrolling column is than its view
/// ([`scrolled_past`]).
fn column_plan<P>(
    column: &Column<P>,
    spec: &dyn Fn(&P) -> PanelSpec,
    rect: Rect,
    own: ColumnBar,
    sizes: &DockSizes,
    scroll: Option<f32>,
    drags: impl Fn(u64, &Divider) -> Option<f32>,
) -> Plan {
    let bar = Rect::from_min_max(rect.min, Pos2::new(rect.right(), (rect.top() + own.height(sizes)).min(rect.bottom())));
    let body = Rect::from_min_max(Pos2::new(rect.left(), bar.bottom()), rect.max);
    body_plan(column, spec, bar, body, sizes, scroll, drags)
}

/// [`column_plan`] for a column whose `bar` and `body` rects are known.
fn body_plan<P>(
    column: &Column<P>,
    spec: &dyn Fn(&P) -> PanelSpec,
    bar: Rect,
    body: Rect,
    sizes: &DockSizes,
    scroll: Option<f32>,
    drags: impl Fn(u64, &Divider) -> Option<f32>,
) -> Plan {
    let group_sizes = group_sizes(column, spec, sizes);
    // Saved heights constrain automatic layout; a deliberate divider move may still shrink to the panel minimum.
    let mins = group_sizes.iter().map(|size| size.min).collect();
    let mosts = group_sizes.iter().map(|size| size.highest()).collect();
    let (heights, growth) = if scroll.is_some() {
        (scrolled_heights(&group_sizes, sizes.strip, body.height()), sizes.jump)
    } else {
        (group_heights(&group_sizes, sizes.strip, body.height()), 0.0)
    };
    let groups = stacked(body, &heights);
    let open = (0..group_sizes.len()).filter(|at| !group_sizes[*at].minimized).collect();
    let mut plan = Plan { bar, body, groups, heights, mins, mosts, open, growth, past: scroll.unwrap_or(0.0) };
    for (key, index, divider) in plan.dividers(body, sizes.reach) {
        if let Some(coord) = drags(key, &divider) {
            plan.move_divider(index, coord - divider.at);
        }
    }
    plan
}

/// Where the parts of a column sit.
struct Plan {
    bar: Rect,
    body: Rect,
    groups: Vec<Rect>,
    heights: Vec<f32>,
    mins: Vec<f32>,
    /// The most height of each group; infinite for a group that has none.
    mosts: Vec<f32>,
    open: Vec<usize>,
    /// How much longer than the body one key press on the last divider lets the groups get: 0 where the groups fit the
    /// body, one jump where it scrolls.
    growth: f32,
    /// How much taller the column is than the view it scrolls in ([`scrolled_past`]): 0 where it does not scroll.
    past: f32,
}

impl Plan {
    /// Moves the divider after the `index`-th open group by `delta` points; the groups are stacked at their new heights.
    /// Where the body scrolls, the last divider moves down past the minimum of the last group and makes the groups
    /// longer than the body, and the host's next pass gives the body their height. The other dividers keep the total, so
    /// a drag down and back leaves the heights as they were.
    fn move_divider(&mut self, index: usize, delta: f32) {
        let growth = if self.growth_at(index) > 0.0 { delta.max(0.0).min(self.body.height()) } else { 0.0 };
        let row = self.row(growth);
        let at: f32 = row.iter().take(index + 1).map(|segment| segment.extent).sum();
        let mut sizes = push::resize(&row, index, at + delta, push::Give::Neighbours);
        if let (Some(size), Some(last)) = (sizes.last_mut(), row.last()) {
            *size = (*size - growth).max(last.min);
        }
        for (group, next) in self.open.clone().into_iter().zip(sizes) {
            self.heights[group] = next;
        }
        self.groups = stacked(self.body, &self.heights);
    }

    /// [`Plan::growth`] for the divider after the `index`-th open group: 0 for every divider but the last.
    fn growth_at(&self, index: usize) -> f32 {
        if index + 2 == self.open.len() { self.growth } else { 0.0 }
    }

    /// The open groups as a row of segments, for the push rule of the dividers between them. A group grows to its most
    /// height, and one that is already taller, as the last group of a column with room to spare, grows no further. The
    /// last one also holds `growth`, the height the groups may grow by. Where the body scrolls, the last one holds the
    /// room a drag frees until the release, so it grows past its most height by what the column is taller than its view:
    /// at the release that part is gone.
    fn row(&self, growth: f32) -> Vec<Segment> {
        let last = self.open.last();
        let segment = |at: &usize| {
            let (extent, min, most) = (*self.heights.get(*at)?, *self.mins.get(*at)?, *self.mosts.get(*at)?);
            let (past, growth) = if Some(at) == last { (self.past, growth) } else { (0.0, 0.0) };
            Some(Segment::new(extent + growth, min, (most + past).max(extent) + growth))
        };
        self.open.iter().filter_map(segment).collect()
    }

    /// The room the dividers between the groups take in the column's `rect`: the body, inside the column's card if it
    /// shows as one, in the frame of `rect` mirrored for right-to-left that dividers are declared in.
    fn divider_room(&self, rect: Rect, rtl: bool) -> Rect {
        Flow::new(rect, rtl).to_physical(self.body)
    }

    /// The divider after each open group but the last: its part index (the group above it), its position among the open
    /// groups and the divider.
    fn dividers(&self, rect: Rect, reach: f32) -> Vec<(u64, usize, Divider)> {
        self.open
            .windows(2)
            .enumerate()
            .filter_map(|(index, pair)| {
                let at = self.groups.get(pair[0])?.bottom();
                let (lo, hi) = push::travel(&self.row(self.growth_at(index)), index, push::Give::Neighbours);
                Some((pair[0] as u64, index, Divider::new(Axis::Y, at, rect, (at + lo, at + hi), reach)))
            })
            .collect()
    }
}

impl<P: Value + Debug + Hash + 'static> Component for DockColumn<'_, P> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::SPLITTER;
    type Style = DockColumnStyle;
    type Output = DockColumnOutput<P>;

    /// The column's edge line lies centred on the edge, so half of it is outside the column.
    fn paint_outset(tokens: &crate::style::UiTokens) -> f32 {
        tokens.stroke.thick / 2.0
    }

    fn style(cx: &StyleCx<'_>, _: DockColumnStyleKey<P>) -> DockColumnStyle {
        DockColumnStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            sizes: DockSizes::style(cx),
            rail_end_pad: cx.tokens.space.pad.control,
            card: card_style(cx),
            card_bar: card_bar_style(cx),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// The chevron at the bar's outer end, a divider between every two open groups and the inner edge's divider; a
    /// column in a floating window has the group dividers only.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let sizes = cx.style.sizes;
        let scroll = scrolled_past((self.saved_height_floors, self.view_height), rect);
        let plan = column_plan(self.column, self.spec, self.inner(rect, cx.flow.is_rtl(), &sizes), self.bar, &sizes, scroll, |_, _| None);
        if self.bar == ColumnBar::Own && self.shown_arrow().shown() {
            let (chevron, _) = bar_slots(plan.bar, self.edge, cx.flow.is_rtl());
            let name = self.shown_arrow().name(&cx.words::<DockWords>(), true);
            let _ = cx.part(CHEVRON, chevron).sense(Sense::CLICK | Sense::FOCUS).focusable().tooltip(name);
        }
        let dividers = self.group_dividers(&plan, rect, cx.flow.is_rtl(), &sizes);
        let hint_of = |kind: DividerKind<P>| self.source_hint.and_then(|source_hint| source_hint(&super::sources::SourceKind::Divider(kind)));
        for (key, _, divider) in dividers {
            let hint = usize::try_from(key).ok().and_then(|index| self.anchor(index)).and_then(|anchor| hint_of(DividerKind::Groups(anchor.clone())));
            let part = divider::declare(cx, rect, DIVIDER, key, &divider);
            if let Some(hint) = hint {
                let _ = part.tooltip(hint);
            }
        }
        if self.bar == ColumnBar::Own {
            let mut edge = self.edge_divider(rect, &sizes);
            let hint = self.anchor(0).and_then(|first| hint_of(DividerKind::ColumnEdge(first.clone())));
            let reach = self.edge_reach(cx.style);
            if let Some(reach) = reach {
                // The rail's bar takes the pointer up to the divider, so the divider's hit area grows to the target size
                // on the far side of the edge only.
                edge.bar.max.x += (sizes.reach - edge.bar.width()).max(0.0) / 2.0;
                edge.bar.min.x = edge.bar.min.x.max(edge.at - reach);
            }
            let part = divider::declare(cx, rect, EDGE, 0, &edge);
            let part = if reach.is_some() { part.exact_hit() } else { part };
            if let Some(hint) = hint {
                let _ = part.tooltip(hint);
            }
        }
        self.laid = Some(plan);
    }

    fn content_env(&self, cx: &Cx<'_, Self>, values: &mut AppValues) {
        values.set(EdgeReach(self.edge_reach(cx.style).unwrap_or(0.0)));
    }

    /// The arrow collapses the column, and the collapsed column's arrow in its place expands it.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_some_and(|part| part.key == CHEVRON)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let sizes = cx.style.sizes;
        let (rect, rtl, ctx) = (cx.rect, cx.flow.is_rtl(), cx.core.ctx.clone());
        let own = self.bar == ColumnBar::Own;
        self.collapse = own && self.shown_arrow().shown() && cx.part_activated(CHEVRON).is_some();
        let Some(base) = self.laid.take() else { return };
        let inner = self.inner(rect, rtl, &sizes);
        let dividing = std::cell::Cell::new(false);
        let scroll = scrolled_past((self.saved_height_floors, self.view_height), rect);
        let mut plan = column_plan(self.column, self.spec, inner, self.bar, &sizes, scroll, |key, divider| {
            let coord = divider::pointer_coord(cx, DIVIDER, key, &divider.held(self.hold_sizes));
            dividing.set(dividing.get() || coord.is_some());
            coord
        });
        let dividers = self.group_dividers(&base, rect, rtl, &sizes);
        let keyed: Vec<(u64, Divider)> = dividers.iter().map(|(key, _, divider)| (*key, *divider)).collect();
        let under_drag = keyed.iter().find(|(key, _)| divider::dragged(cx, DIVIDER, *key));
        self.dragged = under_drag.and_then(|(key, _)| self.anchor(usize::try_from(*key).ok()?).cloned()).map(DividerKind::Groups);
        self.canceled = keyed.iter().find_map(|(key, _)| divider::canceled(cx, DIVIDER, *key));
        if let Some((key, coord)) = divider::keys(cx, DIVIDER, &keyed, sizes.step, sizes.jump)
            && let Some((_, index, divider)) = dividers.iter().find(|(at, ..)| *at == key)
        {
            plan.move_divider(*index, coord - divider.at);
            dividing.set(true);
        }
        self.dividing = dividing.get().then(|| {
            let above_last = plan.open.split_last().map_or(&[][..], |(_, above)| above);
            let shown = above_last.iter().filter_map(|at| {
                let (group, height, most) = (self.column.groups.get(*at)?, *plan.heights.get(*at)?, *plan.mosts.get(*at)?);
                let unsaved = group.height.is_none_or(|saved| saved < height || saved.min(most) > height + ROUNDING);
                unsaved.then(|| Some((self.anchor(*at)?.clone(), height))).flatten()
            });
            shown.collect()
        });
        // The groups whose height the drag or the keys changed, each named by its first panel. In a scrolling column the
        // last open group takes the room a drag frees until the release, which is no height the user gave it.
        let filling = plan.open.last().copied().filter(|_| self.saved_height_floors);
        for group in 0..plan.heights.len() {
            if plan.heights[group] != base.heights[group]
                && Some(group) != filling
                && let Some(anchor) = self.anchor(group)
            {
                self.resized.push((anchor.clone(), plan.heights[group]));
            }
        }
        if own {
            let edge = self.edge_divider(rect, &sizes);
            if divider::dragged(cx, EDGE, 0) {
                self.dragged = self.anchor(0).cloned().map(DividerKind::ColumnEdge);
            }
            self.canceled = self.canceled.or_else(|| divider::canceled(cx, EDGE, 0));
            if let Some(coord) = divider::pointer_coord(cx, EDGE, 0, &edge) {
                self.move_edge(rect, &edge, coord);
            }
            if let Some((_, coord)) = divider::keys(cx, EDGE, &[(0, edge)], sizes.step, sizes.jump) {
                self.move_edge(rect, &edge, coord);
            }
        }
        self.register(&ctx, rect, rtl, &plan, &sizes);
        self.laid = Some(plan);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(plan) = self.laid.as_ref() else { return };
        // Painted here, not as the container's surface, which lies over what `paint` draws.
        let card = self.inner(cx.rect, cx.flow.is_rtl(), &cx.style.sizes);
        let bar = (self.bar == ColumnBar::Own).then_some(plan.bar);
        paint_card(ui, cx.rect, card, &cx.style.card, &cx.style.card_bar, bar, self.tab_look);
        if self.bar == ColumnBar::Own && self.shown_arrow().shown() {
            paint_chevron(ui, self.edge, self.shown_arrow(), true, cx.flow.is_rtl(), &cx.words::<DockWords>());
        }
    }

    /// The column's frame, then the dividers over it. The frame of a column in a floating window is the window's.
    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(plan) = self.laid.as_ref() else { return };
        if self.bar == ColumnBar::Window {
            for pair in plan.open.windows(2) {
                ui.face(DIVIDER.at(pair[0] as u64), Splitter::new(Axis::Y));
            }
            return;
        }
        // A card has no frame.
        if self.card.is_none() {
            ui.draw().surface(cx.rect, SurfaceKind::Frame, Corners::None);
        }
        for pair in plan.open.windows(2) {
            ui.face(DIVIDER.at(pair[0] as u64), Splitter::new(Axis::Y));
        }
        // The edge's line lies on the column's inner edge, over the frame; its handle stays inside the column.
        let (rect, edge) = (cx.rect, self.edge_divider(cx.rect, &cx.style.sizes));
        let x = if cx.flow.is_rtl() { rect.right() - (edge.at - rect.left()) } else { edge.at };
        ui.face(EDGE.at(0), Splitter::new(Axis::X).boundary(x));
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<DockWords>();
        let sizes = cx.style.sizes;
        let Some(plan) = self.laid.as_ref() else { return };
        // The nodes the column's divider sources name (`DockColumnOutput::dividers`) carry the host's whole keys.
        let host_key = |kind: DividerKind<P>| self.source_key.and_then(|source_key| source_key(&super::sources::SourceKind::Divider(kind)));
        for (key, _, divider) in self.group_dividers(plan, cx.rect, cx.flow.is_rtl(), &sizes) {
            let node = divider::describe(access, DIVIDER, key, &divider, words.resize.as_str(), sizes.step);
            let index = usize::try_from(key).unwrap_or(usize::MAX);
            if let Some(name) = self.anchor(index).and_then(|anchor| host_key(DividerKind::Groups(anchor.clone()))) {
                node.full_key(name);
            }
        }
        if self.bar == ColumnBar::Own {
            let edge = self.edge_divider(cx.rect, &sizes);
            let node = divider::describe(access, EDGE, 0, &edge, words.resize.as_str(), sizes.step);
            if let Some(name) = self.anchor(0).and_then(|first| host_key(DividerKind::ColumnEdge(first.clone()))) {
                node.full_key(name);
            }
            if self.shown_arrow().shown() {
                describe_chevron(access, &self.shown_arrow().name(&words, true));
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> DockColumnOutput<P> {
        let node = |part| crate::runtime::access::sub_node_id(cx.core.id, part);
        let mut dividers = Vec::new();
        for pair in self.laid.as_ref().map_or(&[][..], |plan| &plan.open[..]).windows(2) {
            let part = DIVIDER.at(pair[0] as u64);
            if let (Some(shown), Some(anchor)) = (cx.part_if_declared(part), self.anchor(pair[0])) {
                dividers.push((DividerKind::Groups(anchor.clone()), shown.rect, node(part)));
            }
        }
        let edge = EDGE.at(0);
        if let (Some(shown), Some(first)) = (cx.part_if_declared(edge), self.anchor(0)) {
            dividers.push((DividerKind::ColumnEdge(first.clone()), shown.rect, node(edge)));
        }
        DockColumnOutput {
            dividers,
            response: cx.response.clone(),
            placed: cx.rect,
            iconic: self.collapse.then_some(true),
            picked: None,
            after_picked: None,
            after_commands: Vec::new(),
            resized: self.resized,
            width: self.width,
            dragged: self.dragged,
            canceled: self.canceled,
            dividing: self.dividing,
        }
    }
}

/// The grip of the column bar: a drag moves the whole column, its ghost the column's size and its panels' names.
pub(super) fn column_grip<P: Value + Hash>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec, body: &BodyCx<'_>) -> Option<ColumnGrip<P>> {
    let first = column.groups.first()?;
    let anchor = first.panels.first()?;
    let active = PanelKey::of(first.active_panel().unwrap_or(anchor));
    let name = Label::from(bar_name(column, spec, &body.words::<DockWords>().move_column));
    let ghost = (body.rect.size(), Label::from(panel_names(column, spec)));
    Some(ColumnGrip { unit: DragUnit::Column(anchor.clone()), active, ghost, name })
}

/// Registers the drop bands of the two edges of a docked column with the dock `dock`: a drop there makes a new column
/// beside the one that holds `anchor`. `reach` is how far a band reaches into the column ([`DockSizes::edge_reach`]);
/// over a column beside it a band reaches as far as that column's own, and elsewhere it takes the rest of its width. The
/// edge between a rail and the rest of its column has no band.
pub(super) fn register_edges<P: Clone + Send + Sync + PartialEq + Debug + 'static>(
    ctx: &Context,
    dock: Id,
    anchor: &P,
    (rect, reach): (Rect, f32),
    beside: ColumnsBeside,
    rtl: bool,
    sizes: &DockSizes,
) {
    let flow = Flow::new(rect, rtl);
    let past = |beside: ColumnBeside| match beside {
        ColumnBeside::Nothing => Some(sizes.column_edge_band - reach),
        ColumnBeside::Column(reach) => Some(reach),
        ColumnBeside::OwnPart => None,
    };
    let start = past(beside.start).map(|past| (DockSide::Start, rect.left(), (past, reach)));
    let end = past(beside.end).map(|past| (DockSide::End, rect.right(), (reach, past)));
    for (side, x, (before, after)) in start.into_iter().chain(end) {
        let edge = Rect::from_x_y_ranges((x - before)..=(x + after), rect.y_range());
        let line = Rect::from_x_y_ranges(x..=x, rect.y_range());
        DockTargets::register_band(
            ctx,
            dock,
            DockSpot::column(anchor.clone(), side),
            flow.to_physical(edge),
            flow.to_physical(line),
            sizes.strip_reach,
        );
    }
}

impl<P: Value + Debug + Hash + 'static> DockColumn<'_, P> {
    /// Registers the drop spots of the column's own parts: the bands of its two edges and its bar, for a dock column, the
    /// seams between its groups and the empty room under the last one. A stepped column with an active tool-rail panel
    /// grid valid after resolution in a group that is not minimized keeps a drag's name off its icons.
    fn register(&self, ctx: &Context, rect: Rect, rtl: bool, plan: &Plan, sizes: &DockSizes) {
        let Some(first) = self.anchor(0) else { return };
        let rail = |panel: &P| (self.spec)(panel).grid.is_some_and(|grid| grid.is_rail() && grid.resolved(sizes).valid());
        let mut shown = self.column.groups.iter().filter(|group| !group.minimized).filter_map(Group::active_panel);
        if self.column.steps.is_some() && shown.any(rail) {
            DockTargets::<P>::register_icons(ctx, self.dock, rect);
        }
        if self.bar == ColumnBar::Own {
            register_edges(ctx, self.dock, first, (rect, sizes.edge_reach(false, rect.width())), self.beside, rtl, sizes);
        }
        // What lies over the first group and under the last, up to the column's own edges past its card's.
        if let Some(top) = plan.groups.first() {
            let bar = Rect::from_x_y_ranges(plan.bar.x_range(), rect.top()..=plan.bar.bottom());
            DockTargets::register_in(ctx, self.dock, DockSpot::group(first.clone(), DockSide::Top), bar, *top);
        }
        if let (Some(bottom), Some(last)) = (plan.groups.last(), self.anchor(plan.groups.len().saturating_sub(1))) {
            let room = Rect::from_x_y_ranges(plan.body.x_range(), bottom.bottom()..=rect.bottom());
            DockTargets::register_in(ctx, self.dock, DockSpot::group(last.clone(), DockSide::Bottom), room, *bottom);
        }
        for (at, pair) in plan.groups.windows(2).enumerate() {
            let (Some(before), Some(after)) = (self.anchor(at), self.anchor(at + 1)) else { continue };
            let (over, y) = (pair[0], pair[1].top());
            let closed = self.column.groups.get(at).is_some_and(|group| group.minimized);
            let seam = if closed {
                // The group above shows only its tab row, so the band takes a little of both rows.
                (y - sizes.strip_reach * 0.5)..=(y + sizes.strip_reach * 0.5)
            } else {
                // A rect contains its bottom line, so the band stops short of the line the tab row below starts on.
                (y - (sizes.seam_band * 0.5).min((over.height() - sizes.strip).max(0.0) / 3.0))..=y.next_down()
            };
            let seam = Rect::from_x_y_ranges(rect.x_range(), seam);
            let line = Rect::from_x_y_ranges(rect.x_range(), y..=y);
            DockTargets::register_band(ctx, self.dock, DockSpot::seam(before.clone(), after.clone()), seam, line, sizes.strip_reach);
        }
    }
}

impl<P: Value + Hash + Debug + 'static> Container for DockColumn<'_, P> {}
