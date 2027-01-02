//! `IconicColumn`: a column collapsed to one icon per panel, and the flyouts its icons open.

use super::divider::{self, Divider};
use super::dock_column::{
    BarRecord, CHEVRON, ColumnArrow, ColumnBar, ColumnRowsFn, ColumnStatesFn, HostRows, MenuAsk, bar_band, bar_slots, card_bar_style, card_rect,
    card_style, column_grip, describe_chevron, least_body, paint_card, paint_chevron, register_edges, show_bar,
};
use super::group::GripMarks;
use super::{
    CardInset, ColumnsBeside, DockSizes, DockSpot, DockTargets, DockWords, DragUnit, Flyout, FlyoutHeight, GroupAt, PanelKey, PanelSpec, Splitter,
    start_group_drag, start_icon_drag,
};
use crate::buttons::{ActiveLook, IconButton};
use crate::contract::overlay::{Anchor, PlacementKind, Popup, popup_ended};
use crate::contract::{
    Access, Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, Edit as _, EditResponse, HeaderEdge, HeaderParts, HeaderRegion,
    MeasureCx, Name, Outcome, OverlayUi, Overlays as _, Pad, PaintUi, PartsCx, Pointer as _, Props as _, Role, ShowContainer as _, Sizing, Validity,
    WordSetCx as _,
};
use crate::menu::{GroupItem, Menu, MenuWords, PanelMenu, PanelRow};
use crate::primitives::TextRun;
use crate::runtime::commands::{CommandChain, CommandSet as _, CommandState, Commands as _, take_around};
use crate::runtime::env::{Env, EnvValue, Label, with_env};
use crate::runtime::focus::{self, ActivateKeys, FocusTarget, KeyUse};
use crate::runtime::frame::request_repaint;
use crate::runtime::memory::{global, sub, with_session, with_shown};
use crate::runtime::windows::ResizeEdge;
use crate::style::{ComponentStyle, Corners, FocusLook, GlyphRole, RuleKind, StyleColor, StyleCx, SurfaceKind, SurfaceStyle};
use crate::tabs::PanelTabLook;
use craft_behavior::dock::{Column, DockEdge, Group};
use craft_behavior::overlay::Side;
use craft_behavior::{Axis, CancelReason, CursorIcon, DockSide, GesturePhase, Metrics, PartKey, PressPhase, Sense, Value};
use craft_theme::ControlSize;
use egui::{Id, IdMap, Pos2, Rect, Response, Ui, UiBuilder, Vec2};
use std::cell::Cell;
use std::fmt::Debug;
use std::hash::Hash;

#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "suite")]
pub(crate) mod trials;

const CELL: PartKey = PartKey::new("cell");
const NAME: PartKey = PartKey::new("name");
const GRIP: PartKey = PartKey::new("grip");
const EDGE: PartKey = PartKey::new("edge");

/// The name of the flyouts' popups, one per cell.
const FLYOUT: &str = "flyout";
/// The panel whose icon menu is open and the point the menu hangs from.
const ICON_MENU_AT: &str = "icon_menu_at";
/// The panel and point of a context request on an icon in the last pass, which opens its icon menu.
const ICON_MENU_ASKED: &str = "icon_menu_asked";
/// Whether Show All Menu Items ran in the open icon menu.
const ICON_MENU_SHOW_HIDDEN: &str = "icon_menu_show_hidden";
/// Whether the column has shown since the host closed a flyout of it; gone once the column was hidden for half a second.
const ENDED_SHOWN: &str = "ended_shown";
/// The panel whose icon opened the flyout and took the focus, which the flyout's scope gives back to it.
const OPENED_FROM: &str = "opened_from";

/// The column menu as a right click on a grip opens it, a shown slot of the column.
const BAR_MENU: &str = "bar_menu";

/// The opener of the column menu, from the bar's last run, and the last request on a grip, where the menu hangs then.
#[derive(Clone, Copy, Default)]
struct BarMenu {
    opener: Option<Id>,
    asked: Option<MenuAsk>,
}

#[derive(Clone, Copy, Default)]
struct IconMenuAt(Option<(PanelKey, Pos2)>);

#[derive(Clone, Copy, Default)]
struct IconMenuAsked(Option<(PanelKey, Pos2)>);

#[derive(Clone, Copy, Default)]
struct IconMenuShowHidden(bool);

/// The menu an icon opened last, a shown slot of the column, and the panel its rows were built for: a dock command from
/// those rows reaches the menu a pass after the click, when it has closed.
const ICON_MENU_ROWS: &str = "icon_menu_rows";

#[derive(Clone, Copy, Default)]
struct IconMenuRows(Option<(Id, PanelKey)>);

#[derive(Clone, Copy, Default)]
struct EndedShown(bool);

/// What a column remembers of its flyouts for a host that closes them with `overlay::end_popups`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FlyoutRecord {
    open: Option<OpenFlyout>,
    /// The panel whose flyout the host closed and which the column's value still names.
    ended: Option<PanelKey>,
}

/// The flyout that a column showed last. The cells move up when a panel leaves the column, so the popup alone does not
/// tell whose flyout closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OpenFlyout {
    /// The id the column had, which with the cell names the popup. A `DockArea`'s column takes another id with another
    /// place ([`place_flyouts`]), and a close can still wait at the popup of the one before.
    column: Id,
    cell: usize,
    panel: PanelKey,
}

/// The flyout records of the columns that have one, each with its column's dock, by the column's id. One map for the
/// context, in the session memory, which a copy of the context's memory takes along: a panic in a column's run loses the
/// slots of the column's memory that the run had read, and a column hidden for half a second loses them all. The records
/// of a column that is gone for good go when its host calls [`forget_flyouts`].
#[derive(Clone, Default)]
struct FlyoutRecords(IdMap<(Id, FlyoutRecord)>);

impl FlyoutRecords {
    /// Runs `f` on the context's records.
    fn with<R>(ctx: &egui::Context, f: impl FnOnce(&mut Self) -> R) -> R {
        with_session::<Self, R>(ctx, global("iconic column", "flyout records"), f)
    }

    fn read(ctx: &egui::Context, column: Id) -> FlyoutRecord {
        Self::with(ctx, |records| records.0.get(&column).map(|(_, record)| *record)).unwrap_or_default()
    }

    fn write(ctx: &egui::Context, (dock, column): (Id, Id), record: FlyoutRecord) {
        Self::with(ctx, |records| {
            if record == FlyoutRecord::default() {
                records.0.remove(&column);
            } else {
                records.0.insert(column, (dock, record));
            }
        });
    }

    /// Notes that the column `open.column` of `dock` shows the flyout `open`.
    fn note_open(ctx: &egui::Context, dock: Id, open: OpenFlyout) {
        Self::with(ctx, |records| {
            records.0.retain(|column, (_, record)| {
                if *column != open.column && record.open.is_some_and(|old| old.column == open.column && old.cell == open.cell) {
                    record.open = None;
                    return *record != FlyoutRecord::default();
                }
                true
            });
            let (_, record) = records.0.entry(open.column).or_insert((dock, FlyoutRecord::default()));
            record.open = Some(open);
        });
    }
}

/// Drops what the iconic columns of `dock` keep of their flyouts while they are hidden. A host that shows
/// [`IconicColumn`]s of its own calls it when it removes them all for good; `DockArea` does so for its own columns.
pub fn forget_flyouts(ctx: &egui::Context, dock: Id) {
    FlyoutRecords::with(ctx, |records| records.0.retain(|_, (of, _)| *of != dock));
}

/// Drops what the [`IconicColumn`] with the id `column` keeps of its flyouts while it is hidden. A host that removes one
/// column of a dock for good calls it; [`forget_flyouts`] does it for all of them.
pub fn forget_column_flyouts(ctx: &egui::Context, column: Id) {
    FlyoutRecords::with(ctx, |records| records.0.remove(&column));
}

/// The panel whose icon has its menu open in the [`IconicColumn`] with the id `column`. The menu's rows read that panel,
/// so a memoized view over the column keys on its version too. `None` where no such menu is open.
#[doc(hidden)]
pub fn icon_menu_panel(ctx: &egui::Context, column: Id) -> Option<PanelKey> {
    crate::runtime::memory::with_shown(ctx, column, sub(column, ICON_MENU_AT), |at: &mut IconMenuAt| at.0.map(|(panel, _)| panel))
}

/// Moves flyout records in `docks` to the dock and column returned by `place`, or drops them if it returns `None`.
/// The closed panel takes precedence over the open panel. `bound` is the panel the columns' one value names: no other
/// panel counts as closed. Call before the columns show to capture closes at their former ids.
#[doc(hidden)]
pub fn place_flyouts(ctx: &egui::Context, docks: &[Id], bound: Option<PanelKey>, place: impl Fn((Id, Id), PanelKey) -> Option<(Id, Id)>) {
    let (moved, stayed) = FlyoutRecords::with(ctx, |records| {
        let mut moved = Vec::new();
        let mut stayed = Vec::new();
        records.0.retain(|column, (of, record)| {
            if !docks.contains(of) {
                return true;
            }
            let from = (*of, *column);
            record.ended = record.ended.filter(|panel| bound == Some(*panel));
            let open = record.open.map(|open| open.panel);
            let to = record.ended.into_iter().chain(open).find_map(|panel| place(from, panel));
            if let Some(to) = to.filter(|to| *to != from) {
                moved.push((*column, to, *record));
            } else if to == Some(from)
                && let Some(open) = record.open.filter(|open| open.column != *column)
            {
                stayed.push((from, open, *record));
            }
            to == Some(from)
        });
        (moved, stayed)
    });
    let pending_close = |open: OpenFlyout| popup_ended(ctx, open.column, FLYOUT, open.cell);
    let names = |open: &OpenFlyout| bound == Some(open.panel);
    let ended_record = |open: OpenFlyout, record: FlyoutRecord| {
        let ended = Some(open).filter(names).map(|open| open.panel);
        FlyoutRecord { open: None, ended: ended.or(record.ended) }
    };
    // The marks the columns leave, read before one is written: a column can move to the id another one leaves.
    let mark = |column: Id| sub(column, ENDED_SHOWN);
    let moved: Vec<_> = moved
        .into_iter()
        .map(|(from, to, record)| {
            let shown_since = with_shown::<EndedShown, _>(ctx, from, mark(from), |shown| shown.0);
            match record.open.filter(|open| open.column != to.1 && pending_close(*open)) {
                Some(open) => (to, ended_record(open, record), names(&open) || shown_since),
                None => (to, record, shown_since),
            }
        })
        .collect();
    for ((dock, column), open, record) in stayed {
        if pending_close(open) {
            FlyoutRecords::write(ctx, (dock, column), ended_record(open, record));
            if names(&open) {
                with_shown::<EndedShown, _>(ctx, column, mark(column), |shown| shown.0 = true);
            }
        }
    }
    for ((dock, column), record, shown_since) in moved {
        if record.ended.is_some() {
            with_shown::<EndedShown, _>(ctx, column, mark(column), |shown| shown.0 = shown_since);
        }
        // A record can stay at that id: a hidden panel's, or in a column that takes the panel in, the one of the flyout
        // whose close waits there. The open flyout of the bound panel goes before another one.
        let there = FlyoutRecords::read(ctx, column);
        let open = there.open.filter(names).or(record.open).or(there.open);
        let record = FlyoutRecord { open, ended: record.ended.or(there.ended) };
        FlyoutRecords::write(ctx, (dock, column), record);
    }
}

/// How many iconic columns have a flyout record.
#[cfg(feature = "testing")]
pub(crate) fn flyout_records(ctx: &egui::Context) -> usize {
    FlyoutRecords::with(ctx, |records| records.0.len())
}

#[derive(Clone, Copy, Default)]
struct OpenedFrom(Option<PanelKey>);

/// The rows a host adds to the top of an icon's menu, for the icon's panel.
type IconRowsFn<'a, P> = &'a dyn Fn(&P) -> Vec<PanelRow>;

/// Whether a dock command may run on an icon's panel.
type IconRunsFn<'a, P> = &'a dyn Fn(&P, super::DockCommands) -> bool;

/// The states of the dock commands as they apply to an icon's panel.
type IconStatesFn<'a, P> = &'a dyn Fn(&P) -> Vec<(super::DockCommands, CommandState)>;

/// The sizes of an iconic column on top of the column sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct IconicSizes {
    /// The sizes every column shares.
    pub column: DockSizes,
    /// The height of an icon cell (the rail button).
    pub cell: f32,
    /// The height of the grip strip at the top of each icon group, above its first icon: none with
    /// [`IconGroupSeparator::Rule`].
    pub grip: f32,
    /// How far a group's grip band reaches into its first icon: none with [`IconGroupSeparator::Grip`], whose strip is
    /// the band, `space.gap.inline` with [`IconGroupSeparator::Rule`].
    pub band: f32,
    /// The room between two icon groups: the tight gap, or with [`IconGroupSeparator::Rule`] the stack gap and the
    /// rule.
    pub separator: f32,
    /// The column width from which each cell shows its panel's name beside its icon.
    pub labels: f32,
}

/// The column width, in rail widths, from which the cells show their panels' names: 96 points at the Compact size.
const LABELS_IN_RAIL_WIDTHS: f32 = 2.4;

impl IconicSizes {
    /// The sizes of the style context `cx`.
    pub fn style(cx: &StyleCx<'_>) -> Self {
        let size = &cx.tokens.size;
        let gap = &cx.tokens.space.gap;
        let (grip, band, separator) = match cx.env::<IconGroupSeparator>() {
            IconGroupSeparator::Grip => (super::group::grip_strip(cx), 0.0, gap.tight),
            IconGroupSeparator::Rule => (0.0, gap.inline, gap.stack + cx.rule(RuleKind::Edge).width.points(cx.frame_ctx().pixels_per_point())),
        };
        IconicSizes { column: DockSizes::style(cx), cell: size.rail.button, grip, band, separator, labels: size.rail.width * LABELS_IN_RAIL_WIDTHS }
    }

    /// The sizes in the root scope's style, for code outside a style pass:
    /// `StyleCx::with_root(ctx, IconicSizes::style)`.
    pub fn of(ctx: &egui::Context) -> Self {
        StyleCx::with_root(ctx, IconicSizes::style)
    }

    /// The sizes in the style of the scope `ui` is in: what a collapsed column shown in `ui` sizes with.
    pub fn of_scope(ui: &egui::Ui) -> Self {
        Self::style(&StyleCx::of_env(ui.ctx(), &crate::runtime::env::Env::of(ui)))
    }

    /// The height of the icons of `column` under its bar: a grip strip per group, a cell per panel and the room between
    /// every two groups.
    pub fn icons_height<P>(&self, column: &Column<P>) -> f32 {
        let cells: usize = column.groups.iter().map(|group| group.panels.len()).sum();
        let groups = column.groups.len();
        groups as f32 * self.grip + cells as f32 * self.cell + groups.saturating_sub(1) as f32 * self.separator
    }
}

/// What the icons of an iconic column open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum IconicMode {
    /// A click on an icon opens its panel in a flyout beside the collapsed column.
    #[default]
    Flyouts,
    /// The icons are a rail that stays beside the column when it expands: a click on an icon expands the column with
    /// that panel in front of its group, and a click on the icon of a panel in front of the expanded column collapses
    /// the column again. The column opens no flyouts.
    Rail,
}

/// What marks the icon groups of a collapsed column apart. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum IconGroupSeparator {
    /// Each group has a grip strip above its first icon, which shows the dock's grip marks (in `line.grip`, unless
    /// the app sets [`DockGripMarks::Hidden`](super::DockGripMarks::Hidden)) and drags the group.
    #[default]
    Grip,
    /// No grip strips: a group's first icon stands right under the column's bar, and an edge rule (`line.border`) lies
    /// level in the middle of the `space.gap.stack` between two groups, `space.gap.inline` short of the column's sides.
    /// A bare band drags the group: the first group's top `space.gap.inline` of its first icon, a later group's room
    /// above it and that much of its first icon. The band takes a press there, so a click in it opens no flyout;
    /// below it the icon drags its own panel. VectorCraft's icon groups, as production drew them.
    Rule,
}

/// What an iconic column reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct IconicColumnOutput<P> {
    /// The open flyout's edits: the panel the user opened or switched to (the host makes it its group's active
    /// panel), `None` when it closed. The value is the bound open panel.
    pub edit: EditResponse<Option<P>>,
    /// The rect the column took, for `DockAreaOutput::columns`.
    pub placed: Rect,
    /// The user asked to expand the column (`false`), or in [`IconicMode::Rail`] to collapse the expanded column
    /// (`true`); the host sets `Column::iconic`.
    pub iconic: Option<bool>,
    /// In [`IconicMode::Rail`], the panel whose icon the user chose to bring to the front of its group; the host
    /// makes it its group's active panel.
    pub front: Option<P>,
    /// The dock row the user picked in the column menu, opened from the bar or from a group's grip, from the bar's own
    /// rows.
    pub picked: Option<GroupItem>,
    /// The dock row the user picked in the column menu from the host's rows
    /// ([`column_menu_after`](IconicColumn::column_menu_after)).
    pub after_picked: Option<GroupItem>,
    /// The dock commands the user ran from the host's rows of the column menu; the host runs them on the column's
    /// first panel.
    pub after_commands: Vec<super::DockCommands>,
    /// The row the user picked in an icon's menu, with that icon's panel: one of the host's rows
    /// ([`icon_menu`](IconicColumn::icon_menu)), Expand Panels (Collapse to Icons beside a rail's expanded column) or
    /// Auto-Collapse Iconic Panels.
    pub icon_picked: Option<(P, GroupItem)>,
    /// The dock commands the user ran from the host's rows of an icon's menu
    /// ([`icon_menu_after`](IconicColumn::icon_menu_after)), each with that icon's panel, which the host runs it on.
    pub icon_commands: Vec<(P, super::DockCommands)>,
    /// The width the user gave a docked iconic column on its inner edge this pass. A floating window's sides set the
    /// width of the column it holds (`FloatingGroupOutput::collapsed_width`).
    pub width: Option<f32>,
    /// The size the user gave the open flyout, with the top edge's offset from the icons when it moved.
    pub flyout: Option<FlyoutResize<P>>,
    /// The pointer drags the column's inner edge or an edge of the open flyout, also in a pass without a move; not set
    /// in the pass of the release or for a key's move.
    pub dragging: bool,
    /// The drag of the inner edge or of an edge of the open flyout ended in this pass without a release, by Escape for
    /// one, and why (`Dismissed` for the flyout): the host gives back the size the drag began with. `None` when the host
    /// ended the press on the inner edge, which keeps the width.
    pub canceled: Option<CancelReason>,
}

/// The size the user gave an open flyout.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FlyoutResize<P> {
    /// The panel whose flyout was resized.
    pub panel: P,
    /// The new width, when it differs from the width the column placed the flyout with: a drag of the top or
    /// bottom edge leaves it `None`, so the group's width keeps following the column's expanded width.
    pub width: Option<f32>,
    /// The new height, when it differs from the height the flyout showed at: a drag of the side edge leaves it `None`,
    /// so the height keeps following the body at the new width.
    pub height: Option<f32>,
    /// The top edge's offset from the icons' top, when the top edge moved.
    pub offset: Option<f32>,
}

impl<P: Value + Hash + 'static> Outcome for IconicColumnOutput<P> {
    type Value = Option<P>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The style of an iconic column.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct IconicColumnStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the dock gives it its rect, and its parts are laid out in the whole of it")]
    metrics: Metrics,
    /// The ring around the chevron, the icon cell or the edge divider that has keyboard focus.
    #[style(focus)]
    pub focus: FocusLook,
    /// The sizes of the column bar, the icon cells and the grips, and of the room between two icon groups.
    #[style(closed = "the dock sizes the column and its floating window from the same tokens; a `TokenAdjust` changes both")]
    sizes: IconicSizes,
    /// The ink of a panel's name in a wide column.
    pub name: StyleColor,
    /// The ink of the name of the panel whose flyout is open.
    pub name_open: StyleColor,
    /// The room between an icon and its name.
    pub name_gap: f32,
    /// The marks of a group's grip.
    pub grip: GripMarks,
    /// What marks the icon groups apart.
    #[style(closed = "the groups are spaced by the same value; an app sets `IconGroupSeparator` in the values of a scope")]
    separator: IconGroupSeparator,
    /// How far short of the column's sides a [`IconGroupSeparator::Rule`] stops.
    pub rule_inset: f32,
    /// The card of a column shown as one ([`card`](IconicColumn::card)).
    #[style(closed = "every column of the dock takes the same card, expanded or collapsed to icons; a `TokenAdjust` changes them all")]
    card: SurfaceStyle,
    /// The bar across a card's top beside block tabs.
    #[style(closed = "every column of the dock takes the same card, expanded or collapsed to icons; a `TokenAdjust` changes them all")]
    card_bar: SurfaceStyle,
}

/// A column collapsed to icons: the column bar over icon groups, one cell per panel. A panel without an icon shows the
/// first letter of its name in a box. A column widened past `IconicSizes::labels` shows each panel's name beside its
/// icon, cut with an ellipsis to the cell; a click or drag on the name acts as one on the icon. A click or Enter on an icon
/// opens the flyout of its panel beside the column, switches it to that panel or closes it; one flyout is open at a
/// time. A drag of an icon starts a move of its panel, a drag of the grip on top of a group a move of the group, a
/// drag of the bar beside its button a move of the column; each starts through the drag session. Escape closes the
/// flyout; with `auto_collapse` a press outside it and the focus leaving it do too, and a primary press that closes it
/// reaches nothing below it.
///
/// A right click on an icon or its name, or the Menu key or Shift+F10 on a focused icon, opens that icon's menu under
/// it: the host's rows for the icon's panel ([`icon_menu`](IconicColumn::icon_menu)), then Expand Panels (Collapse to
/// Icons beside a rail's expanded column) and Auto-Collapse Iconic Panels, and the host's rows after them
/// ([`icon_menu_after`](IconicColumn::icon_menu_after)). The picked row comes back with the panel in
/// [`IconicColumnOutput::icon_picked`]. A right click on the grip of a group opens the menu of the column's bar under
/// the grip; in a floating window, where the column has no bar of its own, it opens nothing.
///
/// The open flyout is the bound `Option<P>` of [`new`](IconicColumn::new), owned by the host like the layout: a click
/// on an icon, Escape and auto-collapse write it, and the host opens a panel (the Window menu) by writing it. The
/// column registers its drop spots with the dock `dock` as an expanded column does: its edges, the seams between its
/// icon groups, the top and bottom of the stack and each icon group's cells, which join its tabs. The flyout shows
/// its group through the `view` of [`show_flyouts`](IconicColumn::show_flyouts), with the opened panel active, as tall as the view measures the
/// group within the room and at least the height of its panels' default heights, which a panel whose
/// [`FlyoutHeight`] is `Content` leaves to its group docked in a column; a group the user sized keeps that size, up to
/// the shown panel's [`PanelSpec::flyout_growth`] over its measure. The flyout's top is level with its group's icons,
/// shifted by the group's `flyout_offset`, inside `within`; a flyout taller than the room below that top moves up by
/// what it overflows and no further.
/// The user resizes it by its top and bottom edges and the edge away from the column; each step comes back in
/// [`IconicColumnOutput::flyout`], which the host keeps in the group (`flyout_width`, `flyout_height`, `flyout_offset`).
///
/// In a floating window ([`ColumnBar::Window`]) the window's title row is the column's bar and the window's sides set
/// its width: the column shows its icons under it, with no divider on its inner edge, and registers no edge bands.
///
/// In [`IconicMode::Rail`] the icons open no flyouts and the bound open panel is not used: the column is a rail the
/// host also shows beside the expanded column. While `Column::iconic` is off the panels in front of their groups show
/// selected and the bar's chevron collapses the column; a click on an icon reports
/// [`IconicColumnOutput::front`] and [`IconicColumnOutput::iconic`].
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, overlay, probe(IconicColumn<'static, u8>))]
pub struct IconicColumn<'a, P: Value + Hash + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    dock: Id,
    column: &'a Column<P>,
    spec: &'a dyn Fn(&P) -> PanelSpec,
    /// The edge the column keeps to: a dock's window edge, or the edge of the float area a floating window keeps to.
    /// The bar's double arrow sits at that end and the inner edge, which sets the column's width, faces away from it.
    #[prop]
    edge: DockEdge,
    /// The side of the column, in reading order, its flyouts open on (`Side::Start` or `Side::End`): away from a
    /// dock's window edge, towards the room of the float area for a floating column.
    #[prop]
    opens: Side,
    /// Where the column's bar is: its own (a dock column) or its floating window's title row.
    #[prop]
    bar: ColumnBar,
    /// Whether Auto-Collapse Iconic Panels is on.
    #[prop]
    auto_collapse: bool,
    /// What the icons open: flyouts, or the column itself as a rail.
    #[prop]
    mode: IconicMode,
    /// The rect the dock may grow within, which bounds how wide its inner edge can make the column, and the rect its
    /// flyouts open in. Unset, the flyouts take the room layers opened there have (`overlay::layer_room`): around a
    /// palette window, the work area.
    #[prop]
    within: Rect,
    /// Which inset the outer side of the docked column's card takes, when it shows as one
    /// ([`DockConfig::column_cards`](super::DockConfig::column_cards), [`DockSizes::card_place`]): its bar and icons
    /// sit inside the card, inset by that on its outer side and by [`DockSizes::card`] on its top and bottom.
    #[prop]
    card: Option<CardInset>,
    /// The docked columns beside this one: a band of a shared edge reaches as far into each as that column's own.
    #[prop]
    beside: ColumnsBeside,
    /// The look of the dock's panel tabs ([`DockConfig::tab_look`](super::DockConfig::tab_look)): the column's bar
    /// lies on the surface the groups' tab strips do.
    #[prop]
    tab_look: PanelTabLook,
    /// How the open panel's icon shows ([`DockConfig::rail_active_look`](super::DockConfig::rail_active_look)); `None`
    /// keeps the look the tab look gives it.
    #[prop(into)]
    active_look: Option<ActiveLook>,
    /// The docked column shows the `line.border` frame an expanded docked column shows, and its flyouts stand as docked
    /// columns do ([`Flyout::docked`], [`DockConfig::flush_docks`](super::DockConfig::flush_docks)).
    #[prop]
    framed: bool,
    /// Whether a pointer that opens a flyout leaves the key focus where it was, on the icon, instead of moving it to the
    /// flyout's first control ([`Flyout::pointer_keeps_focus`]). Off by default.
    #[prop(must_use)]
    pointer_keeps_focus: bool,
    /// Whether the column's inner edge and its flyouts' edges hold the sizes, as a locked layout asks
    /// ([`DockConfig::lock_holds_sizes`](super::DockConfig::lock_holds_sizes)). Off by default.
    #[prop]
    hold_sizes: bool,
    open: Bind<'a, Option<P>>,
    view: Option<FlyoutView<'a, P>>,
    /// The bar's rect this pass.
    bar_rect: Rect,
    record: BarRecord,
    shown: Option<usize>,
    width: Option<f32>,
    /// The plan `parts` laid out this pass, which update and access read.
    laid: Option<Plan>,
    /// The bar's chevron was clicked this pass: the column expands.
    expand: bool,
    /// The size the user gave the open flyout this pass.
    flyout: Option<FlyoutResize<P>>,
    /// What [`IconicColumnOutput::dragging`] reports.
    dragging: bool,
    /// What [`IconicColumnOutput::canceled`] reports.
    canceled: Option<CancelReason>,
    /// In rail mode, what a click on an icon asked for this pass: the column collapsed (`true`) or expanded.
    rail_iconic: Option<bool>,
    /// In rail mode, the panel a click on its icon brought to the front this pass.
    front: Option<P>,
    /// The rows the host puts at the top of an icon's menu for the icon's panel, above the column's own rows; a row
    /// picked there comes back in [`IconicColumnOutput::icon_picked`]. The rows are built only while the menu is open.
    #[prop]
    icon_menu: Option<IconRowsFn<'a, P>>,
    /// The rows the host puts at the bottom of an icon's menu for the icon's panel, below the column's own rows
    /// (Expand Panels and Auto-Collapse Iconic Panels). A dock command ([`DockCommands`](super::DockCommands)) comes back
    /// in [`IconicColumnOutput::icon_commands`] with the icon's panel; other command rows run by themselves. The rows are
    /// built only while the menu is open.
    #[prop]
    icon_menu_after: Option<IconRowsFn<'a, P>>,
    /// The states of the dock commands among the [`icon_menu_after`](IconicColumn::icon_menu_after) rows, as they apply to
    /// the icon's panel ([`dock_states`](super::dock_states)): they enable, check and title those rows. A command with no
    /// state shows enabled. Read only while the menu is open.
    #[prop]
    icon_menu_command_states: Option<IconStatesFn<'a, P>>,
    /// The rows the host puts at the end of the menu of the column's own bar, whose first row then has the name it has
    /// in the tab menu (Collapse to Icons, Expand Panels). A dock row comes back in
    /// [`IconicColumnOutput::after_picked`] and a dock command ([`DockCommands`](super::DockCommands)) in
    /// [`IconicColumnOutput::after_commands`], both for the column's first panel; other command rows run by themselves.
    /// The rows are built only while the menu is open.
    #[prop]
    column_menu_after: Option<ColumnRowsFn<'a>>,
    /// The states of the dock commands among the [`column_menu_after`](IconicColumn::column_menu_after) rows, as they
    /// apply to the column's first panel ([`dock_states`](super::dock_states)): they enable, check and title those
    /// rows. A command with no state shows enabled. Read only while the menu is open.
    #[prop]
    column_menu_command_states: Option<ColumnStatesFn<'a>>,
    /// Whether the host lets a dock command run on the icon's panel: `false` greys the column's own row for it in the
    /// icon's menu (`CollapseToIcons`, `AutoCollapse`). Every command runs without one.
    #[prop]
    icon_command_enabled: Option<IconRunsFn<'a, P>>,
    /// Set by the view in the pass the double arrow of the open flyout's group was pressed
    /// ([`DockGroupOutput::collapse`](super::DockGroupOutput::collapse)): the flyout's close then leaves the focus on the
    /// icon of the panel it showed.
    #[prop]
    collapse_pressed: Option<&'a Cell<bool>>,
    /// The row picked in an icon's menu this pass, with the icon's panel.
    icon_picked: Option<(P, GroupItem)>,
    /// The dock commands run from an icon's menu this pass, each with the icon's panel.
    icon_commands: Vec<(P, super::DockCommands)>,
    /// Where a right click on a grip opened the column menu last.
    menu_asked: Option<MenuAsk>,
}

/// Where the flyout of one cell shows: the group with the cell's panel active, its top left, its size, whether the
/// height is the group's own (the body's measure sets only its limit), the limit over the body's measure that the shown
/// panel asks for ([`PanelSpec::flyout_growth`]) and the top of the group's icons.
struct FlyoutPlan<P> {
    group: Group<P>,
    top_left: Pos2,
    size: Vec2,
    least: Vec2,
    fixed: bool,
    growth: Option<f32>,
    icons_top: f32,
}

/// Whether a resize of `kind` moves an edge across the width, and one down the height.
fn moves(kind: PlacementKind) -> (bool, bool) {
    match kind {
        PlacementKind::Size(ResizeEdge::Left | ResizeEdge::Right) => (true, false),
        PlacementKind::Size(ResizeEdge::Top | ResizeEdge::Bottom) => (false, true),
        _ => (true, true),
    }
}

/// Whether a resize of `kind` moves the top edge and leaves the bottom one.
fn holds_bottom(kind: PlacementKind) -> bool {
    matches!(kind, PlacementKind::Size(ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight))
}

/// Where the parts of an iconic column sit.
struct Plan {
    bar: Rect,
    /// `(group, panel, rect)` of each icon cell, top to bottom: the whole row, or in a wide column the icon's square at
    /// the reading start.
    cells: Vec<(usize, usize, Rect)>,
    /// The rest of each row in a wide column, where the panel's name shows; empty in a narrow column.
    names: Vec<Rect>,
    /// `(group, rect)` of each group's grip: its strip above its first icon, or its band (`IconicSizes::band`).
    grips: Vec<(usize, Rect)>,
    /// `(group, rect)` of the whole of each group: its grip strip and its cells.
    groups: Vec<(usize, Rect)>,
    body: Rect,
}

impl<'a, P: Value + Hash + Debug + 'static> IconicColumn<'a, P> {
    /// A column named `label` of the dock `dock`, over `column`, whose open flyout is the panel in `open`; `spec`
    /// reads each panel's label, icon and limits.
    pub fn new(label: impl Into<Label>, dock: Id, column: &'a Column<P>, open: Bind<'a, Option<P>>, spec: &'a dyn Fn(&P) -> PanelSpec) -> Self {
        let props = ContainerProps::new().sizing(Sizing::Fill).pad(Pad::None).header(HeaderRegion::new());
        IconicColumn {
            common: Common::new(),
            props,
            dock,
            column,
            spec,
            edge: DockEdge::Start,
            opens: Side::End,
            bar: ColumnBar::Own,
            auto_collapse: false,
            mode: IconicMode::Flyouts,
            within: Rect::NOTHING,
            card: None,
            beside: ColumnsBeside::default(),
            tab_look: PanelTabLook::Plain,
            active_look: None,
            framed: false,
            pointer_keeps_focus: false,
            hold_sizes: false,
            open,
            view: None,
            bar_rect: Rect::NOTHING,
            record: BarRecord::default(),
            shown: None,
            width: None,
            laid: None,
            expand: false,
            flyout: None,
            dragging: false,
            canceled: None,
            rail_iconic: None,
            front: None,
            icon_menu: None,
            icon_menu_after: None,
            icon_menu_command_states: None,
            column_menu_after: None,
            column_menu_command_states: None,
            icon_command_enabled: None,
            collapse_pressed: None,
            icon_picked: None,
            icon_commands: Vec::new(),
            menu_asked: None,
        }
        .label(label)
    }

    /// The rows of the menu of `panel`'s icon: the host's rows, then Expand Panels (Collapse to Icons beside a rail's
    /// expanded column) and Auto-Collapse Iconic Panels, then the host's rows after them
    /// ([`icon_menu_after`](IconicColumn::icon_menu_after)).
    fn icon_menu_rows(&self, panel: &P, words: &MenuWords) -> Vec<PanelRow> {
        let mut rows = self.icon_menu.map_or_else(Vec::new, |rows| rows(panel));
        if !rows.is_empty() {
            rows.push(PanelRow::Separator);
        }
        let toggle = if self.expanded() { &words.panel_collapse_to_icons } else { &words.panel_expand_panels };
        let auto = Label::from(words.panel_auto_collapse.as_str().to_owned());
        let toggle = Label::from(toggle.as_str().to_owned());
        let runs = |command| self.icon_command_enabled.is_none_or(|runs| runs(panel, command));
        let toggle = crate::contract::Entry::new(GroupItem::CollapseToIcons, toggle);
        rows.push(PanelRow::Item(toggle.enabled(runs(super::DockCommands::CollapseToIcons))));
        let auto = crate::contract::Entry::new(GroupItem::AutoCollapse, auto).checked(self.auto_collapse);
        rows.push(PanelRow::Item(auto.enabled(runs(super::DockCommands::AutoCollapse))));
        if let Some(after) = self.icon_menu_after {
            rows.extend(after(panel));
        }
        rows
    }

    /// Shows the column; `view` measures the group of an open flyout at the width it gets and returns its height
    /// (`None` takes the flyout's least height), then shows it in the rect it gets.
    pub fn show_flyouts(
        self,
        ui: &mut Ui,
        view: impl FnMut(&Group<P>, GroupAt, &mut Ui, &mut BodyCx<'_>) -> Option<f32> + 'a,
    ) -> IconicColumnOutput<P> {
        self.in_look(ui, view, |column, ui| column.show(ui, |_, _| ()).output)
    }

    /// Shows the column at `rect` with no allocation, so its paint is clipped by the dock and not by a region of its
    /// own: the accent line of its edge reaches into the gutter beside it.
    #[doc(hidden)]
    pub fn show_flyouts_at(
        self,
        ui: &mut Ui,
        rect: Rect,
        view: impl FnMut(&Group<P>, GroupAt, &mut Ui, &mut BodyCx<'_>) -> Option<f32> + 'a,
    ) -> IconicColumnOutput<P> {
        self.in_look(ui, view, |column, ui| column.show_at(ui, rect, |_, _| ()).output)
    }

    /// Shows the column through `show` with its flyouts' `view`. The open panel's icon shows in the column's own active
    /// look where one is set ([`DockConfig::rail_active_look`](super::DockConfig::rail_active_look)), else beside
    /// [`PanelTabLook::Block`] tabs on `surface.control`, as the shown tab does ([`ActiveLook::Control`]); the flyouts'
    /// groups keep the active look around the column.
    fn in_look(
        mut self,
        ui: &mut Ui,
        mut view: impl FnMut(&Group<P>, GroupAt, &mut Ui, &mut BodyCx<'_>) -> Option<f32> + 'a,
        show: impl FnOnce(Self, &mut Ui) -> IconicColumnOutput<P>,
    ) -> IconicColumnOutput<P> {
        self = self.with_changes(ui);
        let column_look = self.active_look.or((self.tab_look == PanelTabLook::Block).then_some(ActiveLook::Control));
        let Some(column_look) = column_look else {
            self.view = Some(Box::new(view));
            return show(self, ui);
        };
        let outer = Env::of(ui).get::<ActiveLook>();
        self.view = Some(Box::new(move |group, at, ui, body| {
            // The flyout places its group itself, so the scope takes no room in the flyout's flow: the gap after it
            // would make the flyout taller than its group, and each resize would save the height with it.
            let mut place = ui.new_child(UiBuilder::new());
            with_env(
                &mut place,
                |overrides| {
                    overrides.values.set(outer);
                },
                |ui| view(group, at, ui, body),
            )
        }));
        with_env(
            ui,
            |overrides| {
                overrides.values.set(column_look);
            },
            |ui| show(self, ui),
        )
    }

    /// Whether the column is a rail beside its expanded column: its chevron collapses the column.
    fn expanded(&self) -> bool {
        self.mode == IconicMode::Rail && !self.column.iconic
    }

    /// Whether the cell `at`, of the panel `(group, panel)`, shows selected: the open flyout's, or in rail mode a
    /// panel in front of the expanded column.
    fn shows_selected(&self, at: usize, (group, panel): (usize, usize)) -> bool {
        match self.mode {
            IconicMode::Flyouts => self.shown == Some(at),
            IconicMode::Rail => self.expanded() && self.column.groups.get(group).is_some_and(|group| group.active == panel),
        }
    }

    /// In rail mode, what a click on the cell `at` asks for: on a panel in front of the expanded column, the column
    /// collapses; on any other, the column expands with that panel in front.
    fn rail_click(&mut self, at: usize) {
        let Some((group, panel)) = self.flat().get(at).copied() else { return };
        if self.shows_selected(at, (group, panel)) {
            self.rail_iconic = Some(true);
            return;
        }
        if self.column.iconic {
            self.rail_iconic = Some(false);
        }
        if self.column.groups.get(group).is_some_and(|shown| shown.active != panel) {
            self.front = self.panel(group, panel).cloned();
        }
    }

    /// The divider on the column's inner edge: the width runs from the rail to the width the column expands to, and
    /// a card's inset on top.
    fn edge_divider(&self, rect: Rect, sizes: &DockSizes) -> Divider {
        let (least, most) = sizes.iconic_bounds(self.column, self.spec);
        let inset = self.card.map_or(0.0, |place| sizes.inset(place));
        let (least, most) = (least + inset, most + inset);
        let most = most.min((self.within.width() - sizes.least_pane).max(rect.width()));
        Divider::column_edge(rect, self.edge, (least, most), sizes.reach).held(self.hold_sizes)
    }

    /// Takes the width the coordinate `coord` of the inner edge asks for, kept within the divider's travel.
    fn move_edge(&mut self, rect: Rect, divider: &Divider, coord: f32) {
        let width = Divider::column_width(rect, self.edge, coord.clamp(divider.lo, divider.hi));
        if (width - rect.width()).abs() > f32::EPSILON {
            self.width = Some(width);
        }
    }

    fn flat(&self) -> Vec<(usize, usize)> {
        self.column.groups.iter().enumerate().flat_map(|(group, g)| (0..g.panels.len()).map(move |panel| (group, panel))).collect()
    }

    /// The cell of the panel that the value `open` names.
    fn cell_of(&self, open: &Option<P>) -> Option<usize> {
        let open = open.as_ref()?;
        self.column.panels().position(|panel| panel == open)
    }

    /// The value the binding's check leaves when `proposed` replaces `bound`.
    fn taken(&mut self, bound: Option<P>, proposed: Option<P>) -> Option<P> {
        if proposed == bound {
            return bound;
        }
        match self.open.reborrow().validity(&proposed) {
            Validity::Refuse(_) => bound,
            Validity::Fix(fixed) => fixed,
            _ => proposed,
        }
    }

    fn panel(&self, group: usize, panel: usize) -> Option<&P> {
        self.column.groups.get(group).and_then(|group| group.panels.get(panel))
    }

    /// Where the parts sit in the column's `rect`: inside its card, if it shows as one.
    fn plan(&self, rect: Rect, sizes: &IconicSizes, rtl: bool) -> Plan {
        let rect = card_rect(rect, self.card, &sizes.column, self.edge, rtl);
        let bar = Rect::from_min_max(rect.min, Pos2::new(rect.right(), (rect.top() + self.bar.height(&sizes.column)).min(rect.bottom())));
        let body = Rect::from_min_max(Pos2::new(rect.left(), bar.bottom()), rect.max);
        let wide = body.width() >= sizes.labels;
        let (mut y, mut cells, mut names, mut grips, mut groups) = (body.top(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (at, group) in self.column.groups.iter().enumerate() {
            let above = y;
            if at > 0 {
                y += sizes.separator;
            }
            let top = y;
            y = top + sizes.grip;
            // The grip strip, or a band that reaches into the first icon and covers the room above the group.
            let band = if sizes.band > 0.0 { above..=y + sizes.band } else { top..=y };
            for panel in 0..group.panels.len() {
                let row = Rect::from_min_size(Pos2::new(body.left(), y), Vec2::new(body.width(), sizes.cell));
                if wide {
                    let (icon, name) = split_row(row, sizes.cell, rtl);
                    cells.push((at, panel, icon));
                    names.push(name);
                } else {
                    cells.push((at, panel, row));
                }
                y += sizes.cell;
            }
            grips.push((at, Rect::from_x_y_ranges(body.x_range(), *band.start()..=band.end().min(y))));
            groups.push((at, Rect::from_min_max(Pos2::new(body.left(), top), Pos2::new(body.right(), y))));
        }
        Plan { bar, cells, names, grips, groups, body }
    }

    /// The height the flyout of `group` asks for: the group's own height, else the tallest docked default height of its
    /// panels whose flyout takes them ([`FlyoutHeight::Docked`]), else none.
    fn flyout_height(&self, group: &Group<P>, sizes: &DockSizes) -> f32 {
        let content = group
            .panels
            .iter()
            .map(|panel| (self.spec)(panel))
            .filter(|spec| spec.flyout_height == FlyoutHeight::Docked)
            .filter_map(|spec| spec.heights.filter(|heights| heights.valid()))
            .map(|heights| heights.default + sizes.open_strip())
            .fold(0.0, f32::max);
        group.flyout_height.filter(|height| height.is_finite() && *height >= 0.0).unwrap_or(content)
    }

    /// The flyout of the cell `at`: the group with that cell's panel active.
    fn flyout_group(&self, at: usize) -> Option<Group<P>> {
        let (group, panel) = *self.flat().get(at)?;
        let mut shown = self.column.groups.get(group)?.clone();
        shown.active = panel;
        Some(shown)
    }

    /// The flyout of the cell `at` beside `column`, inside `bounds`, on the screen side `right` of the column: its top
    /// is the top of its group's icons shifted by the group's saved offset and kept inside the bounds, its width the
    /// group's flyout width else `expanded` or the shown panel's wider [`asked_width`], its height the group's own
    /// else what its panels ask for. The flyout is no narrower than the dock's least width, nor than the least width of
    /// a shown panel that asks for a flyout width. Where the bounds have room, the flyout is at least as tall as the
    /// strip plus the dock's least group height. An open body counts at least the shown panel's minimum height.
    fn flyout_plan(&self, at: usize, column: Rect, bounds: Rect, right: bool, expanded: f32, sizes: &DockSizes) -> Option<FlyoutPlan<P>> {
        let (group_at, _) = *self.flat().get(at)?;
        let icons = self.laid.as_ref()?.cells.iter().find(|(group, _, _)| *group == group_at)?.2.top();
        let group = self.flyout_group(at)?;
        let shown = group.active_panel().map(|panel| (self.spec)(panel));
        // A panel that asks for a width keeps its own least width in its flyout too.
        let own = shown.as_ref().filter(|spec| asked_width(spec).is_some()).map_or(0.0, |spec| spec.limits.min.x);
        let body = if group.minimized { sizes.least } else { least_body(shown.as_ref(), sizes) };
        let least = Vec2::new(sizes.least_pane.max(own), sizes.open_strip() + body).min(bounds.size());
        let opening = shown.as_ref().and_then(asked_width).map_or(expanded, |width| width.max(expanded));
        let width = group.flyout_width.filter(|width| width.is_finite() && *width > 0.0).unwrap_or(opening).max(least.x).min(bounds.width());
        let fixed = group.flyout_height.is_some_and(|height| height.is_finite() && height >= 0.0);
        let height = self.flyout_height(&group, sizes).max(least.y).min(bounds.height());
        let offset = group.flyout_offset.filter(|offset| offset.is_finite()).unwrap_or(0.0);
        let growth = shown.and_then(|spec| spec.flyout_growth);
        // A limited flyout may show shorter than the height saved, so its top gives way only for the least height; the
        // layer keeps the height it takes inside the bounds.
        let room = if growth.is_some() { least.y } else { height };
        let top = (icons + offset).min(bounds.bottom() - room).max(bounds.top());
        let left = if right { column.right() } else { column.left() - width };
        Some(FlyoutPlan { group, top_left: Pos2::new(left, top), size: Vec2::new(width, height), least, fixed, growth, icons_top: icons })
    }
}

/// What measures and shows the group of an open flyout.
type FlyoutView<'a, P> = Box<dyn FnMut(&Group<P>, GroupAt, &mut Ui, &mut BodyCx<'_>) -> Option<f32> + 'a>;

impl<P: Value + Hash + Debug + 'static> Component for IconicColumn<'_, P> {
    const ROLE: Role = Role::GROUP;
    /// The edge's arrows, and Enter and Space for an icon, which toggles its flyout, and the chevron: a part stop takes
    /// its component's keys.
    const KEYS: KeyUse = KeyUse::SPLITTER.with_activate(ActivateKeys::Both);
    type Style = IconicColumnStyle;
    type Output = IconicColumnOutput<P>;

    /// The column's edge line lies centred on the edge, so half of it is outside the column.
    fn paint_outset(tokens: &crate::style::UiTokens) -> f32 {
        tokens.stroke.thick / 2.0
    }

    fn style(cx: &StyleCx<'_>, _: IconicColumnStyleKey<P>) -> IconicColumnStyle {
        let colors = &cx.tokens.color;
        IconicColumnStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            sizes: IconicSizes::style(cx),
            name: cx.color(colors.text.normal),
            name_open: cx.color(colors.accent.text),
            name_gap: cx.tokens.space.gap.item,
            // The references' grip: a row of upright ticks, in the theme's grip ink.
            grip: GripMarks::style(cx),
            separator: cx.env::<IconGroupSeparator>(),
            rule_inset: cx.tokens.space.gap.inline,
            card: card_style(cx),
            card_bar: card_bar_style(cx),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn bind(&mut self) -> Option<BindMut<'_, Option<P>>> {
        Some(self.open.reborrow())
    }

    /// The icon cells, each toggling the flyout of its panel, and the grip strip of every group, which takes exactly its
    /// rect so that it never reaches into the group's first icon.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let sizes = cx.style.sizes;
        let plan = self.plan(rect, &sizes, cx.flow.is_rtl());
        self.bar_rect = plan.bar;
        if self.bar == ColumnBar::Own {
            let (chevron, _) = bar_slots(plan.bar, self.edge, cx.flow.is_rtl());
            let name = ColumnArrow::Collapse.name(&cx.words::<DockWords>(), self.expanded());
            let _ = cx.header_part(chevron_edge(self.edge), CHEVRON, chevron).sense(Sense::CLICK | Sense::FOCUS).focusable().tooltip(name);
        }
        for (at, (_, _, cell)) in plan.cells.iter().enumerate() {
            let Some(panel) = self.flat().get(at).and_then(|(group, panel)| self.panel(*group, *panel)) else { continue };
            let label = (self.spec)(panel).label;
            // A rail's icons expand and collapse the column, which `update` reads from their activation.
            let rail = self.mode == IconicMode::Rail;
            // A right click on an icon or its name opens the icon's menu, which `finish` reads from the request.
            let part = cx
                .part(CELL.at(at as u64), *cell)
                .sense(Sense::CLICK | Sense::DRAG | Sense::TAKE_FOCUS | Sense::CONTEXT_CLICK)
                .focusable()
                .tooltip(label);
            if !rail {
                part.toggles_at(FLYOUT, at).on_click();
            }
            if let Some(name) = plan.names.get(at) {
                let part = cx.part(NAME.at(at as u64), *name).sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK).keyboard_via(CELL);
                if !rail {
                    part.toggles_at(FLYOUT, at).on_click();
                }
            }
        }
        for (group, grip) in &plan.grips {
            // A right click on a grip opens the menu of the column's bar, which a floating window's column has none of,
            // nor has a column whose bar's band has no room.
            let sense = if self.shows_bar(plan.bar, cx.flow.is_rtl()) { Sense::DRAG | Sense::CONTEXT_CLICK } else { Sense::DRAG };
            cx.part(GRIP.at(*group as u64), *grip)
                .sense(sense)
                .exact_hit()
                // A band over the first icon's top takes the press there, as production's, drawn after the icons, did.
                .stacking(u32::from(sizes.band > 0.0))
                .cursor(CursorIcon::Grab)
                .drag_cursor(CursorIcon::Grabbing)
                .pointer_only("Move Panel To in the panel menu moves the group's panels; the Menu key on the column's bar opens the grip's menu");
        }
        if self.bar == ColumnBar::Own {
            divider::declare(cx, rect, EDGE, 0, &self.edge_divider(rect, &sizes.column));
        }
        self.laid = Some(plan);
    }

    /// The arrow expands the column, and a rail's icon shows and hides its panel.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_some_and(|part| part.key == CHEVRON || (self.mode == IconicMode::Rail && matches!(part.key, CELL | NAME)))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let sizes = cx.style.sizes;
        let (rect, rtl, ctx) = (cx.rect, cx.flow.is_rtl(), cx.core.ctx.clone());
        self.expand = self.bar == ColumnBar::Own && cx.part_activated(CHEVRON).is_some();
        let Some(plan) = self.laid.take() else { return };
        let flat = self.flat();
        let popup = cx.popup(FLYOUT);
        // A context request on an icon in the last pass opens its menu at the request's point.
        let asked = std::mem::take(&mut cx.core.memory.shown::<IconMenuAsked>(sub(cx.core.id, ICON_MENU_ASKED)).0);
        self.menu_asked = cx.core.memory.shown::<BarMenu>(sub(cx.core.id, BAR_MENU)).asked;
        let icon_menu = cx.popup("icon_menu");
        if let Some(asked) = asked {
            cx.core.memory.shown::<IconMenuAt>(sub(cx.core.id, ICON_MENU_AT)).0 = Some(asked);
            // A new request starts with the hidden rows left out, also over a menu still open.
            cx.core.memory.shown::<IconMenuShowHidden>(sub(cx.core.id, ICON_MENU_SHOW_HIDDEN)).0 = false;
            icon_menu.open(cx);
        }
        let dragging =
            |phase: PressPhase| matches!(phase, PressPhase::DragStart { start, .. } if start.button == craft_behavior::PointerButton::Primary);
        let mut began = false;
        // All of the column floats collapsed with its strip under the pointer; part of it floats expanded, as the
        // layout makes it.
        let panels = self.column.panels().count();
        for (group, extent) in &plan.groups {
            if dragging(cx.part(GRIP.at(*group as u64)).press.phase)
                && let Some(lead) = self.column.groups.get(*group)
                && let Some(anchor) = lead.panels.first()
            {
                let shown = lead.active_panel().unwrap_or(anchor);
                let label = Label::from((self.spec)(shown).label.as_str().to_owned());
                let unit = DragUnit::Group(anchor.clone());
                if lead.panels.len() == panels {
                    start_icon_drag(cx, unit, PanelKey::of(shown), extent.size(), label);
                } else {
                    start_group_drag(cx, unit, PanelKey::of(shown), None, Some(label));
                }
                began = true;
            }
        }
        for (at, (group, panel, _)) in plan.cells.iter().enumerate() {
            let named = cx.part_if_declared(NAME.at(at as u64)).is_some_and(|name| dragging(name.press.phase));
            if (dragging(cx.part(CELL.at(at as u64)).press.phase) || named)
                && let Some(panel) = self.panel(*group, *panel)
            {
                let label = Label::from((self.spec)(panel).label.as_str().to_owned());
                // The whole strip floats, its grip and its name with the icon.
                let strip = plan.groups.iter().find(|(at, _)| at == group).filter(|_| panels == 1);
                if let Some((_, strip)) = strip {
                    start_icon_drag(cx, DragUnit::Panel(panel.clone()), PanelKey::of(panel), strip.size(), label);
                } else {
                    start_group_drag(cx, DragUnit::Panel(panel.clone()), PanelKey::of(panel), None, Some(label));
                }
                began = true;
            }
        }
        if self.bar == ColumnBar::Own {
            let edge = self.edge_divider(rect, &sizes.column);
            self.dragging = divider::dragged(cx, EDGE, 0);
            self.canceled = divider::canceled(cx, EDGE, 0);
            if let Some(coord) = divider::pointer_coord(cx, EDGE, 0, &edge) {
                self.move_edge(rect, &edge, coord);
            }
            if let Some((_, coord)) = divider::keys(cx, EDGE, &[(0, edge)], sizes.column.step, sizes.column.jump) {
                self.move_edge(rect, &edge, coord);
            }
        }
        if self.mode == IconicMode::Rail {
            for at in 0..flat.len() {
                if !began && (cx.part_activated(CELL.at(at as u64)).is_some() || cx.part_activated(NAME.at(at as u64)).is_some()) {
                    self.rail_click(at);
                }
            }
            // The rail opens no flyout, but it reads the value: one that names another panel or none ends the record.
            let named = cx.value().and_then(Option::as_ref).map(PanelKey::of);
            let kept = FlyoutRecords::read(&ctx, cx.core.id);
            FlyoutRecords::write(&ctx, (self.dock, cx.core.id), FlyoutRecord { ended: kept.ended.filter(|panel| named == Some(*panel)), ..kept });
            self.register(&ctx, rect, rtl, &plan, &sizes);
            self.laid = Some(plan);
            return;
        }
        // The binding's check takes no empty value, or puts a panel in its place.
        let keeps_open = matches!(self.open.reborrow().validity(&None), Validity::Refuse(_) | Validity::Fix(Some(_)));
        let handles: Vec<_> = (0..flat.len()).map(|at| popup.at(at)).collect();
        // A toggle of an icon (click, Enter, Alt+Down) changed a popup this pass: the user chose. Otherwise the
        // bound value is the truth and the popups follow it.
        let toggled = handles.iter().filter(|handle| handle.changed(cx)).count() > 0;
        // A flyout that `overlay::end_popups` closed counts as closed, unless the user toggled it in this pass; the bound
        // value that still names its panel is cleared instead of opening it again. The panel is the one the popup
        // showed: another one may stand at its cell now.
        let ended: Vec<bool> = handles.iter().map(|handle| handle.ended(cx) && !handle.changed(cx)).collect();
        let mut opens: Vec<bool> = handles.iter().zip(&ended).map(|(handle, ended)| !ended && handle.is_open(cx)).collect();
        let bound = cx.value().cloned().flatten();
        let bound_at = self.cell_of(&bound);
        let bound_key = bound.as_ref().map(PanelKey::of);
        let kept = FlyoutRecords::read(&ctx, cx.core.id);
        let closing = kept.open.filter(|open| open.column == cx.core.id).filter(|open| {
            let shown = popup.at(open.cell);
            shown.ended(cx) && !shown.changed(cx)
        });
        // A read-only or disabled column refuses the clear, as the binding's check may, so its value names the ended panel
        // in later passes too: the panel counts as ended until the column takes the clear, the value names another panel
        // or none, or the user toggles its icon.
        let refuses = cx.resolved.read_only || !cx.resolved.enabled || keeps_open;
        // The value may have named the panel anew while the column was hidden: a column that takes edits then opens the
        // flyout, and can clear the value if the host closes it again. The mark is stored as it is set and only read
        // after that, so a panic later in the column's run does not lose it.
        let mark = sub(cx.core.id, ENDED_SHOWN);
        let shown_since = cx.core.memory.recall::<EndedShown>(mark).0;
        let held = kept.ended.filter(|_| refuses || shown_since);
        let clicked = bound_at.is_some_and(|at| handles[at].changed(cx));
        let names_ended = bound_key.is_some_and(|key| held == Some(key) || closing.is_some_and(|open| open.panel == key));
        let bound_ended = names_ended && !clicked;
        let chosen = if began {
            Some(None)
        } else if toggled {
            Some(opens.iter().position(|open| *open).and_then(|at| flat.get(at)).and_then(|(group, panel)| self.panel(*group, *panel)).cloned())
        } else if bound_ended && bound_at.is_some() {
            // A panel that left this column may show its flyout from another one: the value stays.
            Some(None)
        } else {
            None
        };
        if toggled {
            // A click on a wide column's name leaves the focus where it was, so there is no icon to give it back to.
            let opened = chosen.as_ref().and_then(Option::as_ref).filter(|_| {
                let at = opens.iter().position(|open| *open);
                at.is_some_and(|at| cx.part_activated(CELL.at(at as u64)).is_some())
            });
            let opened = opened.map(PanelKey::of);
            cx.core.memory.shown::<OpenedFrom>(sub(cx.core.id, OPENED_FROM)).0 = opened;
        }
        if let Some(chosen) = chosen
            && cx.value() != Some(&chosen)
        {
            cx.set(chosen);
        }
        // The binding's check judges the change only after this step: the popups follow the value it will leave, so the
        // content of a panel that it refuses or replaces never runs.
        let taken = self.taken(bound, cx.value().cloned().flatten());
        let at = self.cell_of(&taken).filter(|at| !(bound_ended && bound_at == Some(*at)));
        if at.is_none() {
            cx.core.memory.shown::<OpenedFrom>(sub(cx.core.id, OPENED_FROM)).0 = None;
        }
        for (index, handle) in handles.iter().enumerate() {
            let want = at == Some(index);
            if opens[index] != want {
                if want {
                    handle.open(cx);
                } else {
                    handle.close(cx);
                }
                opens[index] = want;
            }
        }
        // The popup of an ended flyout takes its close in this pass, so it opens for the panel now at its cell in the next.
        if at.is_some_and(|at| ended[at]) {
            request_repaint(&ctx);
        }
        // The record names a panel only once its popup shows it (`overlay`): a run that a panic ends before that leaves the
        // panel the popup showed last. A cell whose close still waits keeps the panel the host closed, as the next run
        // takes the close then.
        let open = if at.is_some_and(|at| !ended[at]) { kept.open } else { closing };
        // The panel counts as ended until a later pass finds the value changed: a panic later in this run loses the clear.
        let ended = bound_key.filter(|_| bound_ended);
        if ended.is_some() && !shown_since {
            with_shown::<EndedShown, _>(&ctx, cx.core.id, mark, |shown| shown.0 = true);
        }
        FlyoutRecords::write(&ctx, (self.dock, cx.core.id), FlyoutRecord { open, ended });
        self.shown = at;
        self.register(&ctx, rect, rtl, &plan, &sizes);
        self.laid = Some(plan);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // Painted here, not as the container's surface, which lies over what `paint` draws.
        let card = card_rect(cx.rect, self.card, &cx.style.sizes.column, self.edge, cx.flow.is_rtl());
        let bar = (self.bar == ColumnBar::Own).then_some(self.bar_rect);
        paint_card(ui, cx.rect, card, &cx.style.card, &cx.style.card_bar, bar, self.tab_look);
        if self.bar == ColumnBar::Own {
            paint_chevron(ui, self.edge, ColumnArrow::Collapse, self.expanded(), cx.flow.is_rtl(), &cx.words::<DockWords>());
        }
        let flat = self.flat();
        for (at, &cell) in flat.iter().enumerate() {
            let Some(panel) = self.panel(cell.0, cell.1) else { continue };
            let spec = (self.spec)(panel);
            let icon = spec.column_icon();
            let selected = self.shows_selected(at, cell);
            if let Some(name) = self.laid.as_ref().and_then(|plan| plan.names.get(at)) {
                let style = &cx.style;
                let room = if cx.flow.is_rtl() { name.with_max_x(name.max.x - style.name_gap) } else { name.with_min_x(name.min.x + style.name_gap) };
                let ink = if selected { style.name_open } else { style.name };
                let _ = ui.draw().text(room, &TextRun::new(spec.label.as_str().to_owned()).color(ink).elide());
            }
            // A cell bound to the panel's toggle command shows that command's marker and hint; the column's `CELL`
            // part keeps the press, as the face only resolves the command.
            let face = match spec.command {
                Some(command) => IconButton::command(icon, command),
                None => IconButton::new(icon),
            };
            // A cell is a rail button: the tool rail's size and glyphs, so a collapsed column's icons match the tools'.
            let cell = face.label(spec.label).selected(selected).size(ControlSize::Md).glyphs(GlyphRole::ToolRail);
            ui.face(CELL.at(at as u64), cell);
        }
        let style = &cx.style;
        if let Some(plan) = self.laid.as_ref() {
            match style.separator {
                IconGroupSeparator::Grip => plan.grips.iter().for_each(|(_, strip)| style.grip.paint_in(ui, *strip, false)),
                IconGroupSeparator::Rule => {
                    let xs = plan.body.x_range().shrink(style.rule_inset);
                    // In the middle of the room from a group's last icon to the next group's first.
                    for pair in plan.groups.windows(2) {
                        let y = (pair[0].1.bottom() + pair[1].1.top()) / 2.0;
                        ui.draw().rule(RuleKind::Edge, Pos2::new(xs.min, y), Pos2::new(xs.max, y));
                    }
                }
            }
        }
        if self.framed {
            ui.draw().surface(cx.rect, SurfaceKind::Frame, Corners::None);
        }
        // The edge's line lies on the column's inner edge; its handle stays inside the column. A floating window's
        // edges are the window's.
        if self.bar == ColumnBar::Own {
            let (rect, edge) = (cx.rect, self.edge_divider(cx.rect, &cx.style.sizes.column));
            let x = if cx.flow.is_rtl() { rect.right() - (edge.at - rect.left()) } else { edge.at };
            ui.face(EDGE.at(0), Splitter::new(Axis::X).boundary(x));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<DockWords>();
        let sizes = cx.style.sizes;
        let Some(plan) = self.laid.as_ref() else { return };
        for (at, (group, panel)) in self.flat().iter().enumerate() {
            let Some(panel) = self.panel(*group, *panel) else { continue };
            access.node(CELL.at(at as u64), Role::BUTTON).name = Name::Text((self.spec)(panel).label.as_str().to_owned());
        }
        for (group, _) in &plan.grips {
            let Some(shown) = self.column.groups.get(*group).and_then(|group| group.active_panel()) else { continue };
            let name = words.move_group.fill(&[("name", (self.spec)(shown).label.as_str())]);
            access.node(GRIP.at(*group as u64), Role::BUTTON).name = Name::Text(name);
        }
        if self.bar == ColumnBar::Own {
            divider::describe(access, EDGE, 0, &self.edge_divider(cx.rect, &sizes.column), words.resize.as_str(), sizes.column.step);
            describe_chevron(access, &ColumnArrow::Collapse.name(&words, self.expanded()));
        }
    }

    /// The flyout of every cell whose popup is open, beside the column on the side it opens on. A resize the user makes
    /// comes back as the open group's new size and, when its top moved, its top's offset from the group's icons.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        self.show_icon_menu(ui, cx);
        if self.mode == IconicMode::Rail {
            return;
        }
        let popup = cx.popup(FLYOUT);
        let sizes = cx.style.sizes.column;
        let (opens, auto_collapse, column) = (self.opens, self.auto_collapse, cx.rect);
        // The screen side the flyouts open on, mirrored in a right-to-left layout.
        let right = (opens == Side::End) != cx.flow.is_rtl();
        let within = if self.within.is_positive() { self.within } else { crate::contract::overlay::layer_room(&cx.core.ctx) };
        // The column side of the bounds stops at the column, so a saved width wider than the room keeps that side.
        let bounds = if right { within.with_min_x(within.min.x.max(column.right())) } else { within.with_max_x(within.max.x.min(column.left())) };
        if !bounds.is_positive() {
            return;
        }
        // A panel that asks for its flyout's width does not widen the flyouts of the column's other panels: its own
        // least width holds in its own flyout (`flyout_plan`). Its most width still caps the column's.
        let others = |panel: &P| {
            let mut spec = (self.spec)(panel);
            if asked_width(&spec).is_some() {
                spec.limits.min.x = 0.0;
            }
            spec
        };
        let expanded = sizes.expanded_width(self.column, &others);
        let plans: Vec<Option<FlyoutPlan<P>>> =
            (0..self.flat().len()).map(|at| self.flyout_plan(at, column, bounds, right, expanded, &sizes)).collect();
        let (dock, id, open_cell) = (self.dock, cx.core.id, self.shown);
        let Some(view) = self.view.as_mut() else { return };
        let mut dismissed = false;
        let mut resized = None;
        let mut dragging = false;
        let mut canceled = false;
        for (at, plan) in plans.into_iter().enumerate() {
            let Some(FlyoutPlan { group, top_left, size, least, fixed, growth, icons_top }) = plan else { continue };
            let flyout = Flyout::new(opens, size, auto_collapse)
                .within(bounds)
                .least(least)
                .docked(self.framed)
                .sized(fixed)
                .pointer_keeps_focus(self.pointer_keeps_focus)
                .hold_size(self.hold_sizes);
            let flyout = match growth {
                Some(growth) => flyout.growth(growth),
                None => flyout,
            };
            // The flyout of another cell only fades out.
            let open = group.active_panel().filter(|_| open_cell == Some(at));
            let open = open.map(|panel| OpenFlyout { column: id, cell: at, panel: PanelKey::of(panel) });
            let shown = flyout.show_popup(ui, popup.at(at), Anchor::Point(top_left), |ui, body, place| {
                // Before the content, which may panic.
                if let Some(open) = open {
                    FlyoutRecords::note_open(ui.ctx(), dock, open);
                }
                view(&group, place, ui, body)
            });
            let Some(shown) = shown else { continue };
            dismissed |= shown.dismissed;
            // The flyout's scope gives the focus back to the icon that opened it, as after Escape. The column gives it to
            // the shown panel's icon where that is another one: the user picked another tab, or no icon opened it.
            let opened = cx.core.memory.shown::<OpenedFrom>(sub(cx.core.id, OPENED_FROM)).0;
            let collapsed = shown.dismissed && self.collapse_pressed.is_some_and(Cell::take);
            if collapsed && opened != group.active_panel().map(PanelKey::of) {
                focus::request(&cx.core.ctx, FocusTarget::Part(cx.core.id, CELL.at(at as u64)));
            }
            if let Some(change) = shown.placed
                && let Some(panel) = group.panels.first()
            {
                // The keyboard's Size mode has no pointer: each of its steps is a whole resize.
                dragging |= change.pointer.is_some() && matches!(change.phase, GesturePhase::Begin | GesturePhase::Update);
                // A canceled drag reports the rect it began with, which is no size the user gave. The Size mode reports it
                // too, and its steps have to go back.
                if change.phase == GesturePhase::Cancel && change.kind != PlacementKind::Keyboard {
                    canceled = true;
                    continue;
                }
                // Only the dimensions the dragged edge moves are reported, and only when they differ from what the column
                // placed: the body may take another height at a new width, which is not a height the user gave.
                let (across, down) = moves(change.kind);
                let changed = |now: f32, placed: f32| ((now - placed).abs() > 0.5).then_some(now);
                let tall = shown.most.map_or(change.rect.height(), |most| change.rect.height().min(most));
                // A top edge dragged past the most height stops where the flyout is that tall, its bottom in place.
                let top = if holds_bottom(change.kind) { change.rect.bottom() - tall } else { change.rect.top() };
                let offset = (down && top != top_left.y).then_some(top - icons_top);
                let width = changed(change.rect.width(), size.x).filter(|_| across);
                let height = changed(tall, shown.rect.height()).filter(|_| down);
                resized = Some(FlyoutResize { panel: panel.clone(), width, height, offset });
            }
        }
        if dismissed {
            cx.set(None);
        }
        self.flyout = resized;
        self.dragging |= dragging;
        // The layer that runs the resize does not say why it was canceled.
        self.canceled = self.canceled.or(canceled.then_some(CancelReason::Dismissed));
    }

    /// A context request on an icon or its name is kept for the next pass's `update` to open the icon's menu under it:
    /// the request is recorded after `update`. One on a grip opens the menu of the column's bar.
    fn finish(self, mut cx: Cx<'_, Self>) -> IconicColumnOutput<P> {
        // The value took the clear and the run came to its end: a value that names the panel from now on is a new one. A
        // clear that the binding's check refused left the value naming the panel, so the record stays.
        let named = cx.value().and_then(Option::as_ref).map(PanelKey::of);
        let kept = FlyoutRecords::read(&cx.core.ctx, cx.core.id);
        if kept.ended.is_some() && kept.ended != named {
            FlyoutRecords::write(&cx.core.ctx, (self.dock, cx.core.id), FlyoutRecord { ended: None, ..kept });
        }
        // The chevron expands a collapsed column, and collapses the expanded one a rail stands beside.
        let iconic = self.record.iconic.or(self.expand.then_some(self.expanded())).or(self.rail_iconic);
        let bar_id = sub(cx.core.id, BAR_MENU);
        // The bar's view replays at rest and reports its menu's opener only where it ran.
        // A column shows no bar, and so has no menu, in a window or where the bar's band has no room (`show_bar`).
        let bar_shown = self.shows_bar(self.bar_rect, cx.flow.is_rtl());
        if self.record.menu.is_some() {
            cx.core.memory.shown::<BarMenu>(bar_id).opener = self.record.menu;
        } else if !bar_shown {
            *cx.core.memory.shown::<BarMenu>(bar_id) = BarMenu::default();
        }
        match self.menu_request(&cx) {
            Some((Some(icon), at)) => cx.core.memory.shown::<IconMenuAsked>(sub(cx.core.id, ICON_MENU_ASKED)).0 = Some((icon, at)),
            // A grip's: the bar's own menu opens, hanging from the grip, where the column shows its bar.
            Some((None, at)) if bar_shown => {
                let frame = cx.core.ctx.cumulative_frame_nr();
                let menu = cx.core.memory.shown::<BarMenu>(bar_id);
                menu.asked = Some((at, frame));
                if let Some(opener) = menu.opener {
                    Popup::open(opener, &mut cx);
                }
            }
            Some((None, _)) => {}
            None => {}
        }
        IconicColumnOutput {
            edit: cx.edit_response(),
            placed: cx.rect,
            iconic,
            front: self.front,
            picked: self.record.picked,
            after_picked: self.record.after_picked,
            after_commands: self.record.after_commands,
            icon_picked: self.icon_picked,
            icon_commands: self.icon_commands,
            width: self.width,
            flyout: self.flyout,
            dragging: self.dragging,
            canceled: self.canceled,
        }
    }
}

impl<P: Value + Debug + Hash + 'static> IconicColumn<'_, P> {
    /// Whether the column shows its bar, and so its menu, in `bar`: not a floating window's column, and not where the
    /// bar's band has no room (`show_bar`).
    fn shows_bar(&self, bar: Rect, rtl: bool) -> bool {
        self.bar == ColumnBar::Own && bar_slots(bar, self.edge, rtl).1.is_positive()
    }

    /// What this pass's context request was made at, the panel of an icon (on the icon or its name) or `None` for a
    /// grip, and the point its menu hangs from: the bottom of the request's rect at the reading start.
    fn menu_request(&self, cx: &Cx<'_, Self>) -> Option<(Option<PanelKey>, Pos2)> {
        let part = cx.context_part().filter(|part| part.key == CELL || part.key == NAME || part.key == GRIP)?;
        let icon = if part.key == GRIP {
            None
        } else {
            let (group, panel) = *self.flat().get(usize::try_from(part.index?).ok()?)?;
            Some(PanelKey::of(self.panel(group, panel)?))
        };
        let (_, rect) = cx.context_requests().into_iter().find(|(id, _)| *id == cx.core.id)?;
        let at = if cx.flow.is_rtl() { rect.right_bottom() } else { rect.left_bottom() };
        Some((icon, at))
    }

    /// The menu of the icon a context request opened, hanging from the request's point. Its rows are built only while it
    /// is open; it closes when its panel has left the column.
    fn show_icon_menu(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("icon_menu");
        let at_id = sub(cx.core.id, ICON_MENU_AT);
        let hidden_id = sub(cx.core.id, ICON_MENU_SHOW_HIDDEN);
        self.take_icon_commands(cx);
        if !popup.is_open(cx) {
            cx.core.memory.shown::<IconMenuAt>(at_id).0 = None;
            cx.core.memory.shown::<IconMenuShowHidden>(hidden_id).0 = false;
            return;
        }
        let shown = cx.core.memory.shown::<IconMenuAt>(at_id).0;
        let found = shown.and_then(|(key, at)| Some((self.column.panels().find(|panel| PanelKey::of(*panel) == key)?.clone(), at)));
        let Some((panel, at)) = found else {
            popup.close(cx);
            return;
        };
        let rows = self.icon_menu_rows(&panel, &cx.words::<MenuWords>());
        let name = (self.spec)(&panel).label;
        let layer = crate::menu::layer(false).anchor(Anchor::Point(at));
        let show_hidden = cx.core.memory.shown::<IconMenuShowHidden>(hidden_id).0;
        let states = self.icon_menu_command_states.filter(|_| self.icon_menu_after.is_some()).map_or_else(Vec::new, |states| states(&panel));
        let mut menu_id = None;
        let shown = ui.show(popup, layer, |ui, _| {
            let mut menu = Menu::inline(name.clone());
            // A dock command of the host's resolves in the menu, not in the group that has the focus.
            if self.icon_menu_after.is_some() {
                menu = menu.command_scope(super::DockCommands::SCOPE);
            }
            let menu = menu.show(ui, |ui, cx| {
                // The states come before the rows that read them.
                for (command, state) in &states {
                    cx.publish(*command, state.clone());
                }
                PanelMenu::new(Vec::new(), rows.clone()).show_hidden(show_hidden).show(ui)
            });
            menu_id = Some(menu.output.response.id);
            menu.inner
        });
        if let Some(menu) = menu_id.filter(|_| self.icon_menu_after.is_some()) {
            cx.core.memory.shown::<IconMenuRows>(sub(cx.core.id, ICON_MENU_ROWS)).0 = Some((menu, PanelKey::of(&panel)));
        }
        if let Some(Some(shown)) = shown {
            if let Some(item) = shown.picked {
                self.icon_picked = Some((panel, item));
            }
            if shown.show_all {
                // The menu stays open and shows every row from the next pass, without Show All Menu Items.
                cx.core.memory.shown::<IconMenuShowHidden>(hidden_id).0 = true;
                cx.core.ctx.request_repaint();
            }
        }
    }

    /// Takes the dock commands run from the host's rows of the icon menu shown last, for the panel its rows were built for.
    /// They are dropped when that panel has left the column.
    fn take_icon_commands(&mut self, cx: &mut Cx<'_, Self>) {
        let Some((menu, key)) = cx.core.memory.shown::<IconMenuRows>(sub(cx.core.id, ICON_MENU_ROWS)).0 else { return };
        let panel = self.column.panels().find(|panel| PanelKey::of(*panel) == key);
        while let Some((command, _)) = take_around::<super::DockCommands>(&cx.core.ctx, menu, &CommandChain::default()) {
            self.icon_commands.extend(panel.map(|panel| (panel.clone(), command)));
        }
    }

    /// Registers the drop spots of the column the way an expanded column registers them: the bands of a dock
    /// column's two edges (a new column beside it), the seam on the separator between two icon groups (a new group
    /// between them), the top of the first group with the bar over it and the bottom of the last down to the column's foot
    /// (a new group above or below), and the cells of each icon group (join its tabs). A floating column registers no edge
    /// bands: nothing goes beside it. The column's rect keeps a drag's name off the icons.
    fn register(&self, ctx: &egui::Context, rect: Rect, rtl: bool, plan: &Plan, sizes: &IconicSizes) {
        let anchor = |group: usize| self.column.groups.get(group).and_then(|group| group.panels.first());
        let Some(first) = anchor(0) else { return };
        DockTargets::<P>::register_icons(ctx, self.dock, rect);
        if self.bar == ColumnBar::Own {
            register_edges(ctx, self.dock, first, (rect, sizes.column.edge_reach(true, rect.width())), self.beside, rtl, &sizes.column);
        }
        let half = sizes.column.seam_band * 0.5;
        // How far a band reaches into a group's cells: a quarter of a short group leaves its middle to the join.
        let reach = |group: &Rect| half.min(group.height() * 0.25);
        let mut above: Option<(&P, Rect)> = None;
        for (at, group) in &plan.groups {
            let Some(panel) = anchor(*at) else { continue };
            DockTargets::register(ctx, self.dock, DockSpot::group(panel.clone(), DockSide::Center), *group);
            if let Some((before, over)) = above {
                let seam = Rect::from_x_y_ranges(group.x_range(), (over.bottom() - reach(&over))..=(group.top() + reach(group)));
                // The mark's line lies in the middle of the separator.
                let separator = Rect::from_x_y_ranges(group.x_range(), over.bottom()..=group.top());
                DockTargets::register_in(ctx, self.dock, DockSpot::seam(before.clone(), panel.clone()), seam, separator);
            }
            above = Some((panel, *group));
        }
        if let Some((_, top)) = plan.groups.first() {
            let band = Rect::from_x_y_ranges(top.x_range(), rect.top()..=(top.top() + reach(top)));
            DockTargets::register_in(ctx, self.dock, DockSpot::group(first.clone(), DockSide::Top), band, *top);
        }
        if let Some((at, bottom)) = plan.groups.last()
            && let Some(last) = anchor(*at)
        {
            let band = Rect::from_x_y_ranges(bottom.x_range(), (bottom.bottom() - reach(bottom))..=rect.bottom().max(bottom.bottom()));
            DockTargets::register_in(ctx, self.dock, DockSpot::group(last.clone(), DockSide::Bottom), band, *bottom);
        }
    }
}

/// The width the panel of `spec` asks its flyout to open with: its [`PanelSpec::flyout_width`], held to the most
/// width of its limits. The field is public, so a value that is not a positive finite number can be in it, and asks
/// for none.
fn asked_width(spec: &PanelSpec) -> Option<f32> {
    let most = spec.limits.max.map_or(f32::INFINITY, |max| max.x);
    spec.flyout_width.filter(|width| width.is_finite() && *width > 0.0).map(|width| width.min(most))
}

/// A row of a wide column split into the icon's square at the reading start, `side` wide, and the room for the name.
fn split_row(row: Rect, side: f32, rtl: bool) -> (Rect, Rect) {
    let side = side.min(row.width());
    if rtl {
        let icon = Rect::from_min_max(Pos2::new(row.right() - side, row.top()), row.max);
        (icon, Rect::from_min_max(row.min, Pos2::new(icon.left(), row.bottom())))
    } else {
        let icon = Rect::from_min_max(row.min, Pos2::new(row.left() + side, row.bottom()));
        (icon, Rect::from_min_max(Pos2::new(icon.right(), row.top()), row.max))
    }
}

/// The edge of the header line the chevron sits at: the bar's outer end, the window edge the dock is on.
fn chevron_edge(edge: DockEdge) -> HeaderEdge {
    if edge == DockEdge::End { HeaderEdge::End } else { HeaderEdge::Start }
}

impl<P: Value + Hash + Debug + 'static> Container for IconicColumn<'_, P> {
    /// The chevron's square at the bar's outer end; nothing in a floating window, whose title row is the bar.
    fn header_parts(&self, cx: &MeasureCx<'_, Self>) -> HeaderParts {
        if self.bar == ColumnBar::Window {
            return HeaderParts::NONE;
        }
        let side = cx.style.sizes.column.bar;
        if chevron_edge(self.edge) == HeaderEdge::End { HeaderParts::NONE.end(side) } else { HeaderParts::NONE.start(side) }
    }

    /// The column bar, over the icons. What the user did on it is read in `finish`.
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if self.bar == ColumnBar::Window {
            return;
        }
        let (column, spec, auto_collapse) = (self.column, self.spec, self.auto_collapse);
        let band = bar_band(ui, self.bar_rect, self.edge);
        let states = self.column_menu_command_states;
        let after = self.column_menu_after.map(|rows| HostRows { rows, states });
        let grip = column_grip(column, spec, cx);
        self.record = show_bar(ui, band, self.expanded(), auto_collapse, ColumnArrow::Collapse, true, after, self.menu_asked, grip);
    }
}
