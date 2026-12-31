//! The drop-spot registry of a dock and the payload of a whole-group drag.
//!
//! Group and column rendering write `DockSpot`s with their hit rects while a pass runs; drop resolution reads the
//! previous pass's registry, because a drop is decided against what was on screen when the pointer moved. Every
//! zone is a rect. A spot names a group by an anchor panel, as the dock model does.

use super::{DragUnit, PanelKey, PanelSpec, scale_widths, width_bounds};
use crate::contract::DropMark;
use crate::rails::RailDensity;
use crate::runtime::frame::{self, PassStep, PerViewport, Stamped, Stored};
use crate::style::{RuleKind, RuleWidth, StyleCx};
use craft_behavior::DockSide;
use craft_behavior::dock::{Action, Column, DockEdge, Layout, Node, ZoneSize, Zones, node_at, zones};
use craft_theme::ControlSize;
use egui::{Context, Id, Pos2, Rect, Vec2};
use std::fmt::Debug;
use std::hash::Hash;

pub use craft_behavior::dock::SIDE_ZONE_DEPTH_SHARE;

/// The sizes of a dock's drop bands and zones and of the windows it floats, resolved from the theme's tokens.
/// A dock's component style calls [`Self::style`] from `Component::style`, so the sizes are cached with it.
/// They follow the tokens: an `Adjust` of a tab or a button leaves the dock's headers and rail columns as they are, and a
/// `TokenAdjust` changes the dock and what it holds. Two styles count beside the tokens, because the dock sizes its
/// windows and groups before it shows them: [`title_row`](Self::title_row) and
/// [`titled_row`](Self::titled_row) follow an `Adjust` of [`TitleRowStyle`](crate::sections::TitleRowStyle), and [`strip_gap`](Self::strip_gap) and the rule and room under a
/// window's title row follow one of [`ContainerStyle`](crate::contract::ContainerStyle).
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct DockSizes {
    /// The least depth of a frame's side zones with `DockConfig::side_edge_zones` ([`ZoneRule::Frame`], the rail width).
    pub zone_depth: f32,
    /// Width of the band along the layout's outer edge that splits at the root (the standard control height).
    pub edge_band: f32,
    /// Width of the outer edge band with `DockConfig::side_edge_zones` (the least hit size).
    pub side_edge_band: f32,
    /// Depth of the side zones of a group in a column or beside a canvas ([`ZoneRule`]), and twice the height of the band
    /// over the seam between two stacked groups in a column (the standard control height).
    pub seam_band: f32,
    /// Width of the band along each edge of a dock column, where a drop makes a new column (the standard control
    /// height). It lies half on each side of an expanded column's edge, and reaches [`reach`](Self::reach) over the icons
    /// of a collapsed one.
    pub column_edge_band: f32,
    /// Width of the band along the docked area's start and end edges, and inside an empty dock, that makes a new
    /// dock (the standard control height).
    pub new_dock_band: f32,
    /// Offset of a floated unit from the area's top-left corner, and of each further one from the last (the float
    /// cascade size).
    pub cascade_inset: f32,
    /// The size a command floats a panel at when the panel gives none (the float window size).
    pub float_size: Vec2,
    /// The divider between two docked groups or between a dock and its neighbour (`size.pane.gap`, which follows the
    /// tight gap unless the app sets its own).
    pub gap: f32,
    /// The room between a dock and the node beside it: [`gap`](Self::gap), or none in a flush dock
    /// ([`DockConfig::flush_docks`](super::DockConfig::flush_docks)).
    pub dock_gap: f32,
    /// How far a band (edge, seam, column edge, new dock) reaches into a tab strip from its drop line (the least hit
    /// size): the rest of the strip joins the group.
    pub strip_reach: f32,
    /// The least extent of a pane along a split, and of a dock (the pane's least size).
    pub least_pane: f32,
    /// The height of a group's tab strip or section title row (the panel header height), which every group height includes.
    pub strip: f32,
    /// The room between that strip and the body of an open group (`ContainerStyle::header_gap` of a dock group), which
    /// the height of every open group includes ([`open_strip`](Self::open_strip)).
    pub strip_gap: f32,
    /// The height of a column bar (`size.bar.column`).
    pub bar: f32,
    /// The height of a floating window's title row, which is the bar of the column the window holds.
    pub title_row: f32,
    /// [`title_row`](Self::title_row) of a window that names itself ([`FloatingGroup::titled`](super::FloatingGroup::titled)).
    pub titled_row: f32,
    /// The divider rule a floating window draws under its title row, which the container lays out in a band of its
    /// own: the rule's width in whole physical pixels on the window's display ([`Self::pixels_per_point`]).
    pub title_rule: RuleWidth,
    /// Whether that rule is drawn (`ContainerStyle::header_rule` of a floating window).
    pub title_ruled: bool,
    /// The room between the title row and its rule (`ContainerStyle::header_lead` of a floating window).
    pub title_lead: f32,
    /// The room between the title row, or its rule, and the body (`ContainerStyle::header_gap` of a floating window).
    pub title_gap: f32,
    /// The display scale the sizes that depend on it are for: the running window's, or with [`Self::at_scale`] an OS
    /// window's own.
    pub pixels_per_point: f32,
    /// The band a floating window in the app window keeps clear over its title row for its top grip
    /// (`contract::grip_band`); an OS window keeps none. Every height of a window's body or content is the window's
    /// height less its chrome ([`Self::window_chrome`]).
    pub top_band: f32,
    /// The least body size of a column's group and the least width of an expanded column (the panel header height).
    pub least: f32,
    /// How thick a divider is across its boundary (the least hit size).
    pub reach: f32,
    /// One arrow press on a divider (the control gap).
    pub step: f32,
    /// One Shift-arrow or Page press on a divider (the standard control height).
    pub jump: f32,
    /// The least width of an iconic column (the rail width).
    pub iconic_least: f32,
    /// The width of an expanded column the user has not resized (the dock column width).
    pub column: f32,
    /// A tool rail's width at one column: a rail button and the control padding on both sides
    /// ([`DockGrid::rail`](super::DockGrid::rail)).
    pub rail_first: f32,
    /// The width each further column of a tool rail adds: a rail button and the tight gap before it.
    pub rail_step: f32,
    /// [`rail_first`](Self::rail_first) with the buttons of a dense rail ([`RailDensity::Dense`]).
    pub dense_rail_first: f32,
    /// [`rail_step`](Self::rail_step) with the buttons of a dense rail ([`RailDensity::Dense`]).
    pub dense_rail_step: f32,
    /// The side a regular rail's button has from the size tokens, which a scaled rail ([`RailDensity::scaled`])
    /// enlarges. The button is drawn no smaller than [`rail_button_least`](Self::rail_button_least).
    pub rail_button: f32,
    /// [`rail_button`](Self::rail_button) of a dense rail ([`RailDensity::Dense`]).
    pub dense_rail_button: f32,
    /// The least side a rail button is drawn at, at every density: the height of a medium control, which grows with
    /// the line height of the interface font. The widths of the rail's columns hold a button of at least this side.
    pub rail_button_least: f32,
    /// The inset of a docked column shown as a card ([`column_cards`](Self::column_cards)) on its top and bottom, and
    /// on its outer side at the dock's window edge: `space.gap.stack`.
    pub card: f32,
    /// The gutter between two neighbouring cards of a dock, on the outer side of each card past the window edge's:
    /// `space.gap.tight`.
    pub card_gutter: f32,
    /// Which docked columns the dock shows as cards
    /// ([`DockConfig::column_cards`](super::DockConfig::column_cards)): none in the style, set by the dock that shows
    /// them.
    pub column_cards: ColumnCards,
    /// The height of a grip strip, the band with the dock's grip marks: above each icon group of a collapsed column,
    /// and under the column bar of a tool rail (a group whose panel has a [`DockGrid`](super::DockGrid)) that the host
    /// shows itself: the least hit size, or the theme's grip marks with `space.gap.tight` above and below them.
    pub grip: f32,
}

/// Which docked columns a dock shows as cards ([`DockConfig::column_cards`](super::DockConfig::column_cards)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ColumnCards {
    /// None: every column fills its cell.
    #[default]
    None,
    /// Every docked column, expanded or collapsed to icons.
    All,
    /// Only the stepped columns, such as a docked tool rail ([`DockSizes::stepped`]); the panel columns stand flush:
    /// VectorCraft 0.24's dock.
    Stepped,
}

/// Which inset a docked column's card takes on its outer side ([`DockSizes::card_place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CardInset {
    /// The first column, at the dock's window edge: [`DockSizes::card`].
    Edge,
    /// A column past its outer neighbour's card: [`DockSizes::card_gutter`].
    Gutter,
}

/// What stands beside a docked column on one side.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ColumnBeside {
    /// No column: the window's edge, or what the dock stands beside.
    #[default]
    Nothing,
    /// Another column, with how far the band along the shared edge reaches into it ([`DockSizes::edge_reach`]).
    Column(f32),
    /// The other part of the same column, its rail or what stands beside the rail: no new column goes between the two, so
    /// the edge takes no drop.
    OwnPart,
}

/// What stands beside a docked column on its two sides.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct ColumnsBeside {
    /// Before the column in reading order.
    pub start: ColumnBeside,
    /// After it.
    pub end: ColumnBeside,
}

impl ColumnsBeside {
    /// What stands before and after a column in reading order.
    pub fn new(start: ColumnBeside, end: ColumnBeside) -> Self {
        ColumnsBeside { start, end }
    }
}

/// The room a container's look gives: none where it is unset, negative or not finite, as the container lays it out.
fn room_of(value: Option<f32>) -> f32 {
    value.filter(|room| room.is_finite()).unwrap_or(0.0).max(0.0)
}

impl DockSizes {
    /// The sizes in the root scope's style, for code outside a style pass:
    /// `StyleCx::with_root(ctx, DockSizes::style)`.
    pub fn of(ctx: &Context) -> Self {
        StyleCx::with_root(ctx, DockSizes::style)
    }

    /// The sizes in the style of the scope `ui` is in: what a dock shown in `ui` sizes with.
    pub fn of_scope(ui: &egui::Ui) -> Self {
        let env = crate::runtime::env::Env::of(ui);
        Self::style(&StyleCx::of_env(ui.ctx(), &env))
    }

    /// The sizes of the style context `cx`.
    pub fn style(cx: &StyleCx<'_>) -> Self {
        let size = &cx.tokens.size;
        let rail_button_least = cx.control_of(ControlSize::Md).height;
        let rail = |density: RailDensity| {
            let button = density.button(cx.tokens);
            let drawn = button.max(rail_button_least);
            (button, drawn + 2.0 * cx.tokens.space.pad.control, drawn + cx.tokens.space.gap.tight)
        };
        let (rail_button, rail_first, rail_step) = rail(RailDensity::Regular);
        let (dense_rail_button, dense_rail_first, dense_rail_step) = rail(RailDensity::Dense);
        // The window lays its title row out as a container does, so its chrome counts what that style sets.
        let window = cx.container_style::<super::FloatingGroupStyle>();
        let group = cx.container_style::<super::DockGroupStyle>();
        DockSizes {
            zone_depth: size.rail.width,
            edge_band: size.control.md,
            side_edge_band: size.hit.target,
            seam_band: size.control.md,
            column_edge_band: size.control.md,
            new_dock_band: size.control.md,
            cascade_inset: size.window.cascade,
            float_size: Vec2::new(size.float.width, size.float.height),
            gap: size.pane.gap,
            dock_gap: size.pane.gap,
            strip_reach: size.hit.target,
            least_pane: size.pane.least,
            strip: size.panel_header,
            strip_gap: room_of(group.header_gap),
            bar: size.bar.column,
            title_row: super::floating::title_row(cx, false),
            titled_row: super::floating::title_row(cx, true),
            title_rule: window.rule.map_or_else(|| cx.rule(RuleKind::Divider).width, |rule| rule.width),
            title_ruled: window.header_rule,
            title_lead: room_of(window.header_lead),
            title_gap: room_of(window.header_gap),
            pixels_per_point: cx.frame_ctx().pixels_per_point(),
            top_band: crate::contract::grip_band(cx.tokens),
            least: size.panel_header,
            reach: size.hit.target,
            step: cx.control().gap,
            jump: cx.control().height,
            iconic_least: size.rail.width,
            column: size.dock.column,
            rail_first,
            rail_step,
            dense_rail_first,
            dense_rail_step,
            rail_button,
            dense_rail_button,
            rail_button_least,
            card: cx.tokens.space.gap.stack,
            card_gutter: cx.tokens.space.gap.tight,
            column_cards: ColumnCards::None,
            grip: super::group::grip_strip(cx),
        }
    }

    /// The height above the body of an open group: its tab strip and the room under it. A minimized group is as high as
    /// its [`strip`](Self::strip).
    pub fn open_strip(&self) -> f32 {
        self.strip + self.strip_gap
    }

    /// The height above a floating window's body: its title row, the rule under it and, for a window in the app
    /// window (`in_app`), the band over it.
    pub fn window_chrome(&self, in_app: bool) -> f32 {
        self.window_chrome_ruled(in_app, true)
    }

    /// The height above a floating window's body with or without the rule under its title row: a grip title row
    /// (`FloatingGroup::grip`) and a compact one (`FloatingGroup::compact`) draw no rule and keep no band for one.
    pub fn window_chrome_ruled(&self, in_app: bool, ruled: bool) -> f32 {
        let width = if ruled && self.title_ruled { room_of(Some(self.title_rule.points(self.pixels_per_point))) } else { 0.0 };
        // As in the container, a rule without a width has no room before it either.
        let rule = if width > 0.0 { self.title_lead + width } else { 0.0 };
        self.title_row + rule + self.title_gap + if in_app { self.top_band } else { 0.0 }
    }

    /// The sizes for a window on a display of `pixels_per_point`: an OS window lays out at its own monitor's scale.
    #[must_use]
    pub fn at_scale(mut self, pixels_per_point: f32) -> Self {
        self.pixels_per_point = pixels_per_point;
        self
    }

    /// The sizes for a window that names itself (`on`), whose title row is [`titled_row`](Self::titled_row) high.
    #[must_use]
    pub fn titled(mut self, on: bool) -> Self {
        if on {
            self.title_row = self.titled_row;
        }
        self
    }

    /// The height of a column whose every group is minimized: their tab strips, as the column stacks them. `None`
    /// while a group is open.
    pub fn minimized_height<P>(&self, column: &Column<P>) -> Option<f32> {
        column.groups.iter().all(|group| group.minimized).then_some(self.strip * column.groups.len() as f32)
    }

    /// The width bounds of an expanded column from the limits of its panels.
    pub fn width_bounds<P>(&self, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> (f32, f32) {
        let limits = column.groups.iter().flat_map(|group| group.panels.iter()).map(|panel| spec(panel).limits);
        width_bounds(self.least, limits)
    }

    /// The width an expanded column's panels draw at, whether the column is expanded or iconic (its flyout and a
    /// floated iconic column use it): the stored width kept within the panels' limits, or a stepped column's width
    /// at its steps ([`DockSizes::stepped`](super::DockSizes::stepped)).
    pub fn expanded_width<P>(&self, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> f32 {
        if let Some((grid, steps)) = self.stepped(column, spec) {
            return grid.width(steps);
        }
        let (lo, hi) = self.width_bounds(column, spec);
        column.width.unwrap_or(self.column).clamp(lo, hi)
    }

    /// How far the band along an edge of a dock column `width` wide reaches into the column: half the band over an
    /// expanded column, [`reach`](Self::reach) over the icons of a collapsed one, and at most a quarter of either.
    pub fn edge_reach(&self, iconic: bool, width: f32) -> f32 {
        let reach = if iconic { self.reach } else { self.column_edge_band * 0.5 };
        reach.min(width * SIDE_ZONE_DEPTH_SHARE)
    }

    /// The inset on the outer side of the card of `column`, a dock's docked column `at` from the window edge inwards:
    /// none for a column [`column_cards`](Self::column_cards) shows as no card; [`card`](Self::card) for the first
    /// column, at the window edge; [`card_gutter`](Self::card_gutter) for the others, which stand that far from their
    /// outer neighbour. A docked column is that much wider than its content.
    pub fn card_inset<P>(&self, at: usize, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> f32 {
        self.card_place(at, column, spec).map_or(0.0, |place| self.inset(place))
    }

    /// Which inset the card of `column`, a dock's docked column `at` from the window edge inwards, takes on its outer
    /// side: none for a column [`column_cards`](Self::column_cards) shows as no card; [`CardInset::Edge`] for the
    /// first column, [`CardInset::Gutter`] for the others.
    pub fn card_place<P>(&self, at: usize, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> Option<CardInset> {
        let card = match self.column_cards {
            ColumnCards::None => false,
            ColumnCards::All => true,
            ColumnCards::Stepped => !column.iconic && self.stepped(column, spec).is_some(),
        };
        card.then_some(if at == 0 { CardInset::Edge } else { CardInset::Gutter })
    }

    /// The inset on the outer side of a card at `place`: [`card`](Self::card) or [`card_gutter`](Self::card_gutter).
    pub fn inset(&self, place: CardInset) -> f32 {
        match place {
            CardInset::Edge => self.card,
            CardInset::Gutter => self.card_gutter,
        }
    }

    /// The width bounds of a column collapsed to icons, docked or floating: the rail width up to the width it expands
    /// to. A docked column's inner edge and a floating window's sides resize it within them.
    pub fn iconic_bounds<P>(&self, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> (f32, f32) {
        (self.iconic_least, self.expanded_width(column, spec).max(self.iconic_least))
    }

    /// The bounds [`width`](Self::width) keeps a column in: an expanded column's [`width_bounds`](Self::width_bounds);
    /// a stepped one's width at one step up to its width at all its grid's columns; an iconic column's
    /// [`iconic_bounds`](Self::iconic_bounds).
    pub fn shown_bounds<P>(&self, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> (f32, f32) {
        if column.iconic {
            self.iconic_bounds(column, spec)
        } else if let Some((grid, _)) = self.stepped(column, spec) {
            (grid.width(1), grid.width(grid.most))
        } else {
            self.width_bounds(column, spec)
        }
    }

    /// The width of a column before the dock's room shrinks it.
    pub fn width<P>(&self, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> f32 {
        if column.iconic { self.iconic_width(column, spec) } else { self.expanded_width(column, spec) }
    }

    /// The width of the icons of `column`, whether it is iconic or expanded beside a rail of its icons
    /// ([`IconicMode::Rail`](super::IconicMode::Rail)): its iconic width from the rail width up to the width it
    /// expands to.
    pub fn iconic_width<P>(&self, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> f32 {
        let (lo, hi) = (self.iconic_least, self.expanded_width(column, spec).max(self.iconic_least));
        column.iconic_width.unwrap_or(lo).clamp(lo, hi)
    }

    /// The actions that give the dock on `side` of `layout` the total width `total`, its columns scaled within
    /// their [`shown_bounds`](Self::shown_bounds) ([`scale_widths`]): [`Action::ResizeColumn`] for an expanded column,
    /// [`Action::ResizeIconic`] for an iconic one, which keeps its expanded width. A stepped column keeps its width,
    /// which only its steps set. Apply them together
    /// ([`Workspace::apply_all`](craft_behavior::dock::Workspace::apply_all)). Empty when the side has no dock or the
    /// columns already add up to the width; a column without panels keeps its width.
    pub fn resize_side<P: Clone + Eq + std::hash::Hash>(
        &self,
        layout: &Layout<P>,
        side: DockEdge,
        spec: &dyn Fn(&P) -> PanelSpec,
        total: f32,
    ) -> Vec<Action<P>> {
        let columns = match layout.dock_path(side).and_then(|path| node_at(layout.root.as_ref()?, &path)) {
            Some(Node::Dock { columns, .. }) => columns,
            _ => return Vec::new(),
        };
        let fixed = |column: &Column<P>| !column.iconic && self.stepped(column, spec).is_some();
        // Each column with its card's inset, which the scaling leaves as it is.
        let current: Vec<(f32, (f32, f32))> = columns
            .iter()
            .enumerate()
            .map(|(at, column)| {
                let (width, inset) = (self.width(column, spec), self.card_inset(at, column, spec));
                let (lo, hi) = if fixed(column) { (width, width) } else { self.shown_bounds(column, spec) };
                (width + inset, (lo + inset, hi + inset))
            })
            .collect();
        let widths = scale_widths(&current, total);
        columns
            .iter()
            .enumerate()
            .zip(current.iter().zip(widths))
            .filter(|((_, column), ((width, _), scaled))| !fixed(column) && (scaled - width).abs() >= 0.01)
            .filter_map(|((at, column), (_, width))| {
                let width = width - self.card_inset(at, column, spec);
                let panel = column.groups.iter().find_map(|group| group.panels.first())?.clone();
                Some(if column.iconic { Action::resize_iconic(panel, Some(width)) } else { Action::resize_column(panel, width) })
            })
            .collect()
    }

    /// The `(width, floor)` of every column of a dock, from its window edge inwards, for
    /// [`fit_widths`](super::fit_widths), each with its card's inset ([`card_inset`](Self::card_inset)): an expanded
    /// column shrinks down to its least width, an iconic or stepped one keeps its width.
    pub fn natural<P>(&self, columns: &[Column<P>], spec: &dyn Fn(&P) -> PanelSpec) -> Vec<(f32, Option<f32>)> {
        columns
            .iter()
            .enumerate()
            .map(|(at, column)| {
                let keeps = column.iconic || self.stepped(column, spec).is_some();
                let inset = self.card_inset(at, column, spec);
                (self.width(column, spec) + inset, (!keeps).then(|| self.width_bounds(column, spec).0.max(1.0) + inset))
            })
            .collect()
    }
}

/// A spot names panels and sides: it has no place, so a replay at another place keeps it.
impl<P: Clone> crate::runtime::Shift for DockSpot<P> {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

/// Where a drop would land. A group is named by an anchor: any panel in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DockSpot<P> {
    /// A tab insertion in the group of `anchor`, before the tab at `index` (the tab count for the end). The hit
    /// rect starts where the new tab would.
    #[non_exhaustive]
    Tab {
        /// A panel of the group whose strip takes the tab.
        anchor: P,
        /// The position the tab takes among the group's tabs.
        index: usize,
    },
    /// A side of the group of `anchor`: beside it, or into its tabs for `DockSide::Center`.
    #[non_exhaustive]
    Group {
        /// A panel of the group.
        anchor: P,
        /// The side.
        side: DockSide,
    },
    /// The layout's outer edge on `side`: a new root split.
    Edge(DockSide),
    /// The seam between two stacked groups of a dock column: a new group between them.
    #[non_exhaustive]
    Seam {
        /// A panel of the group above the seam.
        before: P,
        /// A panel of the group below it.
        after: P,
    },
    /// An edge of the dock column that holds the group of `anchor`: a new column beside it.
    #[non_exhaustive]
    Column {
        /// A panel of a group of the column.
        anchor: P,
        /// The column's side.
        side: DockSide,
    },
    /// The boundary between the canvas and the row of panels under it: a new row between them, as wide as the canvas.
    #[non_exhaustive]
    Row {
        /// The canvas panel above the boundary.
        canvas: P,
        /// A panel of the row below it.
        below: P,
    },
    /// A new dock along the docked area's start or end edge.
    NewDock(DockSide),
    /// A rect that takes no drop and hides the spots registered before it, such as a canvas that takes none.
    Blocked,
}

impl<P> DockSpot<P> {
    /// A tab insertion in the group of `anchor` before the tab at `index`.
    pub const fn tab(anchor: P, index: usize) -> Self {
        DockSpot::Tab { anchor, index }
    }

    /// The `side` of the group of `anchor`.
    pub const fn group(anchor: P, side: DockSide) -> Self {
        DockSpot::Group { anchor, side }
    }

    /// The seam between the stacked groups of `before` and `after`.
    pub const fn seam(before: P, after: P) -> Self {
        DockSpot::Seam { before, after }
    }

    /// The `side` edge of the dock column that holds the group of `anchor`.
    pub const fn column(anchor: P, side: DockSide) -> Self {
        DockSpot::Column { anchor, side }
    }

    /// The boundary between `canvas` and the row of `below` under it.
    pub const fn row(canvas: P, below: P) -> Self {
        DockSpot::Row { canvas, below }
    }

    /// Which spot wins where rects overlap: the outer bands, then seams, rows and columns, then a tab strip, then the
    /// sides of a group, then its middle. Over a tab strip a band takes the drop only near its line
    /// ([`DockTargets::register_band`]), so the strip keeps the rest of its height.
    const fn priority(&self) -> u8 {
        match self {
            DockSpot::Blocked => 0,
            DockSpot::Group { side: DockSide::Center, .. } => 1,
            DockSpot::Group { .. } => 2,
            DockSpot::Tab { .. } => 3,
            DockSpot::Seam { .. } | DockSpot::Row { .. } | DockSpot::Column { .. } => 4,
            DockSpot::Edge(_) | DockSpot::NewDock(_) => 5,
        }
    }

    /// What the drag ghost paints for a drop on this spot when the dock cannot say where the moved panels land
    /// (`DockDropTarget::placing`); `None` for [`DockSpot::Blocked`], which takes no drop.
    ///
    /// `rect` is the rect the spot applies to: the group's rect for [`DockSpot::Group`]; the rect it registered with
    /// (`DockTargets::register_in`, else its hit rect) for the others. A group's middle marks the group as the region
    /// the panels join; a side of it marks a line along that edge of the group (mirrored under `rtl`). A tab insertion
    /// marks a line across the hit rect's start edge. A band (edge, seam, row, column, new dock) marks a line along its
    /// middle.
    pub fn mark(&self, rect: Rect, rtl: bool) -> Option<DropMark> {
        let (start, end) = if rtl { (rect.right(), rect.left()) } else { (rect.left(), rect.right()) };
        let across = |x: f32| DropMark::line(Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom()));
        let along = |y: f32| DropMark::line(Pos2::new(rect.left(), y), Pos2::new(rect.right(), y));
        match self {
            DockSpot::Blocked => None,
            DockSpot::Group { side, .. } => Some(match side {
                DockSide::Start => across(start),
                DockSide::End => across(end),
                DockSide::Top => along(rect.top()),
                DockSide::Bottom => along(rect.bottom()),
                _ => DropMark::region(rect),
            }),
            DockSpot::Tab { .. } => self.tab_line(rect, rtl).map(|[from, to]| DropMark::line(from, to)),
            DockSpot::Edge(_) | DockSpot::Seam { .. } | DockSpot::Row { .. } | DockSpot::Column { .. } | DockSpot::NewDock(_) => {
                let centre = rect.center();
                Some(if rect.width() <= rect.height() { across(centre.x) } else { along(centre.y) })
            }
        }
    }

    /// The tab line of a [`DockSpot::Tab`] at `rect`, the rect it registered with: across its start edge.
    pub(crate) fn tab_line(&self, rect: Rect, rtl: bool) -> Option<[Pos2; 2]> {
        let x = if rtl { rect.right() } else { rect.left() };
        matches!(self, DockSpot::Tab { .. }).then(|| [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())])
    }
}

/// How a group's body divides into side zones, by where the group is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ZoneRule {
    /// In a docked column: `DockSizes::seam_band` at the start and end, for a new column, and at the bottom, for a group
    /// below. What lies over the tabs (the group above, the column's bar) takes the drop for a group above.
    Column,
    /// In a floating window, which is one column with nothing beside it: `DockSizes::seam_band` at the bottom.
    Window,
    /// In the docked tree beside a canvas: `DockSizes::seam_band` along all four edges.
    Row,
    /// Where every panel is a frame (`DockConfig::side_edge_zones`): along all four edges, a fifth of the body's smaller
    /// side deep, from `DockSizes::zone_depth` up to twice that.
    Frame,
}

impl ZoneRule {
    /// The zones of `body`, the part of a group below its tab strip, by [`craft_behavior::dock::zones`]: `Start` is
    /// on the right when `rtl`.
    pub fn zones(self, body: Rect, sizes: &DockSizes, rtl: bool) -> Zones {
        let size = match self {
            ZoneRule::Column => ZoneSize::Column(sizes.seam_band),
            ZoneRule::Window => ZoneSize::Foot(sizes.seam_band),
            ZoneRule::Row => ZoneSize::Depth(sizes.seam_band),
            ZoneRule::Frame => ZoneSize::Frame(sizes.zone_depth),
        };
        zones(body, size, rtl)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Target<P> {
    spot: DockSpot<P>,
    /// Where a drop lands on the spot.
    rect: Rect,
    /// The rect the spot's mark applies to (see [`DockSpot::mark`]).
    applies: Rect,
    /// The part of `rect` where the spot takes a drop over a tab strip: all of it, except for a band.
    over_strip: Rect,
    /// The drop line of a band ([`DockTargets::register_band`]), a rect without thickness, within the view it
    /// registered in.
    line: Option<Rect>,
    /// The zones of the group's body, for a side of a group that takes drops in its zone of them
    /// ([`DockTargets::register_zones`]).
    zones: Option<Zones>,
    /// The view the spot registered in ([`DockTargets::register_clip`]).
    view: Option<Rect>,
}

impl<P> Target<P> {
    /// Whether a drop at `at` lands on the spot, whatever lies over it.
    fn holds(&self, at: Pos2) -> bool {
        let in_zone = |zones: &Zones| matches!(&self.spot, DockSpot::Group { side, .. } if zones.side_at(at) == Some(*side));
        self.rect.contains(at) && self.zones.as_ref().is_none_or(in_zone)
    }
}

/// What a drop at a place lands on ([`DockTargets::landing`]).
pub(crate) struct Landing<P> {
    pub(crate) spot: DockSpot<P>,
    /// The rect the spot's mark applies to (see [`DockSpot::mark`]).
    pub(crate) applies: Rect,
    /// The drop line of a band ([`DockTargets::register_band`]).
    pub(crate) line: Option<Rect>,
    /// The spot is a zone of a group's body ([`DockTargets::register_zones`]).
    pub(crate) in_zones: bool,
    /// The place the drag session keeps while the dock would take the drop (`DropTarget::place`).
    pub(crate) place: Id,
}

impl<P: Clone + Hash> Landing<P> {
    fn of(dock: Id, target: &Target<P>) -> Self {
        let place = dock.with(egui::util::hash(&target.spot));
        Landing { spot: target.spot.clone(), applies: target.applies, line: target.line, in_zones: target.zones.is_some(), place }
    }
}

/// How far past the border of the spot under the pointer a drag keeps it, so a hand at rest on the border does not switch
/// between two.
const HOLD: f32 = 4.0;

/// How many places around the pointer tell whether the held spot is within [`HOLD`].
const AROUND: usize = 64;

/// What a dock lays out under its drop spots, as the ground a drop that no spot takes falls on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum Ground {
    /// A canvas, or room that no panel fills: the drop floats there.
    Open,
    /// Panels that lie over a canvas.
    Panels,
}

/// The ground has no place of its own: a replay at another place keeps it.
impl crate::runtime::Shift for Ground {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        *self
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        *self
    }
}

/// The spots of one dock in one pass with their hit rects, and the room the dock laid its panels out in. Spots are
/// added back to front.
#[derive(Clone, Debug, PartialEq)]
pub struct DockTargets<P> {
    targets: Vec<Target<P>>,
    room: Option<Rect>,
    /// The groups shown in the pass, in the order they showed, each with its id, layer, rect, active panel and
    /// members.
    groups: Vec<ShownGroup<P>>,
    /// The view the spots registered now take drops in ([`Self::register_clip`]): a scrolled column's.
    clip: Option<Rect>,
    /// The columns that show icons, which a drag's name stays off ([`Self::register_icons`]).
    icons: Vec<Rect>,
    /// The open ground in the room and the panels over it ([`Self::register_ground`]).
    ground: Vec<(Ground, Rect)>,
}

impl<P> Default for DockTargets<P> {
    fn default() -> Self {
        DockTargets { targets: Vec::new(), room: None, groups: Vec::new(), clip: None, icons: Vec::new(), ground: Vec::new() }
    }
}

/// A group as a pass showed it: its component id, the layer it painted on, its rect, its active panel and its
/// members.
#[derive(Clone, Debug, PartialEq)]
struct ShownGroup<P> {
    group: Id,
    layer: crate::contract::overlay::LayerKey,
    rect: Rect,
    panels: GroupPanels<P>,
}

/// A group's active panel and the keys of its members as a registration's argument: they name panels and have no
/// place, so a replay keeps them.
#[derive(Clone, Debug, PartialEq)]
struct GroupPanels<P> {
    active: P,
    members: Vec<PanelKey>,
}

impl<P: Clone> crate::runtime::Shift for GroupPanels<P> {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

impl<P: Clone> DockTargets<P> {
    fn new() -> Self {
        DockTargets::default()
    }

    /// Adds `target`. One with an empty or non-finite `rect` takes no drops. Inside a view ([`Self::register_clip`]) the
    /// spot takes drops only where the view shows it, and a band's drop line keeps only the part the view shows (none
    /// where none shows).
    fn add(&mut self, target: Target<P>) {
        let Target { rect, over_strip, line, .. } = target;
        let (rect, over_strip, line) = match self.clip {
            Some(clip) => {
                // A line has no thickness, so it is kept while its bounds are not inverted and it keeps some length:
                // `is_positive` needs an area, and drops every line.
                let shown = |line: &Rect| line.is_finite() && line.min.x <= line.max.x && line.min.y <= line.max.y && line.size().max_elem() > 0.0;
                let line = line.map(|line| line.intersect(clip)).filter(shown);
                (rect.intersect(clip), over_strip.intersect(clip), line)
            }
            None => (rect, over_strip, line),
        };
        if rect.is_finite() && rect.is_positive() {
            self.targets.push(Target { rect, over_strip, line, view: self.clip, ..target });
        }
    }

    /// The spot a drop at `at` lands on: among the spots whose rect holds `at`, the highest priority (see
    /// [`DockSpot`]), then the one added last. A [`DockSpot::Blocked`] hides the spots added before it, so a rect
    /// that takes no drop registers after what lies under it, with the rect its mark applies to. Where a tab strip
    /// ([`DockSpot::Tab`]) holds `at`, a band holds it only near its line. `None` where no spot holds `at` and where
    /// the winner is `Blocked`.
    fn at(&self, at: Pos2) -> Option<&Target<P>> {
        let hits: Vec<(usize, &Target<P>)> = self.targets.iter().enumerate().filter(|(_, target)| target.holds(at)).collect();
        let hidden_below = hits.iter().rev().find(|(_, target)| matches!(target.spot, DockSpot::Blocked)).map(|(order, _)| *order);
        let shown: Vec<(usize, &Target<P>)> = hits.into_iter().filter(|(order, _)| hidden_below.is_none_or(|blocked| *order >= blocked)).collect();
        let on_strip = shown.iter().any(|(_, target)| matches!(target.spot, DockSpot::Tab { .. }));
        let winner = shown
            .into_iter()
            .filter(|(_, target)| !on_strip || target.over_strip.contains(at))
            .max_by_key(|(order, target)| (target.spot.priority(), *order))?;
        (!matches!(winner.1.spot, DockSpot::Blocked)).then_some(winner.1)
    }

    /// Whether panels lie under `at`, or a boundary between them: the room, but for its open ground.
    fn panels_at(&self, at: Pos2) -> bool {
        let on = |wanted: Ground| self.ground.iter().any(|(ground, rect)| *ground == wanted && rect.contains(at));
        self.room.is_some_and(|room| room.contains(at)) && (on(Ground::Panels) || !on(Ground::Open))
    }
}

/// The registries of the running pass and of the pass before, one per dock.
struct Pass<P> {
    now: Vec<(Id, DockTargets<P>)>,
    before: Vec<(Id, DockTargets<P>)>,
}

impl<P: Send + 'static> Stored for Pass<P> {}

impl<P> Default for Pass<P> {
    fn default() -> Self {
        Pass { now: Vec::new(), before: Vec::new() }
    }
}

impl<P: Clone + Send + 'static> DockTargets<P> {
    /// Runs `f` on the registries of the running pass; `None` outside a pass.
    fn with_pass<R>(ctx: &Context, f: impl FnOnce(&mut Pass<P>) -> R) -> Option<R> {
        let facts = frame::running(ctx)?;
        Some(PerViewport::<Stamped<Pass<P>>>::with_pass(
            ctx,
            facts.viewport,
            facts.pass_nr,
            |pass, step| {
                pass.before = match step {
                    PassStep::Next => std::mem::take(&mut pass.now),
                    PassStep::Skipped => Vec::new(),
                };
                pass.now.clear();
            },
            f,
        ))
    }

    /// Runs `f` on the registry of `dock` in the running pass, made empty the first time.
    fn with_dock(ctx: &Context, dock: Id, f: impl FnOnce(&mut DockTargets<P>)) {
        Self::with_pass(ctx, |pass| {
            let at = match pass.now.iter().position(|(id, _)| *id == dock) {
                Some(at) => at,
                None => {
                    pass.now.push((dock, DockTargets::new()));
                    pass.now.len() - 1
                }
            };
            f(&mut pass.now[at].1);
        });
    }

    /// The room the dock `dock` laid its panels out in the previous pass ([`Self::register_room`]); `None` outside a
    /// pass and where the dock registered none.
    pub fn room(ctx: &Context, dock: Id) -> Option<Rect> {
        Self::with_pass(ctx, |pass| pass.before.iter().find(|(id, _)| *id == dock).and_then(|(_, targets)| targets.room)).flatten()
    }

    /// The spot a drop at `at` lands on in the dock `dock`, by the spots of the previous pass, with the rect its
    /// mark applies to (`DockSpot::mark` takes it); `None` outside a pass.
    ///
    /// A dock calls it only inside its own `DropTarget::accept`, so the drag session arbitrates between the dock
    /// and an app's own `DropTarget<PanelDrag>` in a panel body, and between docks, by layer order and
    /// registration order.
    pub fn resolve(ctx: &Context, dock: Id, at: Pos2) -> Option<(DockSpot<P>, Rect)> {
        Self::before(ctx, dock, |targets| targets.at(at).map(|target| (target.spot.clone(), target.applies)))
    }

    /// What a drop at `at` lands on in the dock `dock`, by the spots `resolve` reads: the spot whose place
    /// ([`Landing::place`]) is `held` until `at` is more than [`HOLD`] past its border, else the spot at `at`.
    pub(crate) fn landing(ctx: &Context, dock: Id, at: Pos2, held: Option<Id>) -> Option<Landing<P>>
    where
        P: Hash,
    {
        Self::before(ctx, dock, |targets| {
            let landing = |at: Pos2| targets.at(at).map(|target| Landing::of(dock, target));
            let here = landing(at);
            let held = held.filter(|held| here.as_ref().is_none_or(|here| here.place != *held));
            // The held spot is within reach where a place that far from the pointer lands on it. Another spot may lie over part
            // of it, so its rect does not tell. Past a corner, this many places let go of it at most 0.2 early.
            let near = held.and_then(|held| {
                let around = (0..AROUND).map(|step| at + HOLD * Vec2::angled(step as f32 * std::f32::consts::TAU / AROUND as f32));
                around.filter_map(landing).find(|landing| landing.place == held)
            });
            near.or(here)
        })
    }

    /// Whether panels of the dock `dock`, or a boundary between them, lie under `at`, by the room and the ground of the
    /// previous pass ([`Self::register_ground`]). `false` over open ground, outside the room and where no room is
    /// registered.
    pub(crate) fn over_panels(ctx: &Context, dock: Id, at: Pos2) -> bool {
        Self::before(ctx, dock, |targets| targets.panels_at(at).then_some(())).is_some()
    }

    /// The drop line along the `side` of the column whose panels `in_column` names, by the bands of the previous pass
    /// ([`Self::register_band`]).
    pub(crate) fn column_line(ctx: &Context, dock: Id, side: DockSide, in_column: impl Fn(&P) -> bool) -> Option<Rect> {
        let of_side = |spot: &DockSpot<P>| matches!(spot, DockSpot::Column { anchor, side: at } if *at == side && in_column(anchor));
        Self::before(ctx, dock, |targets| targets.targets.iter().find(|target| of_side(&target.spot)).and_then(|target| target.line))
    }

    /// What `f` reads from the registry of the dock `dock` in the previous pass.
    fn before<R>(ctx: &Context, dock: Id, f: impl FnOnce(&DockTargets<P>) -> Option<R>) -> Option<R> {
        Self::with_pass(ctx, |pass| pass.before.iter().find(|(id, _)| *id == dock).and_then(|(_, targets)| f(targets))).flatten()
    }

    /// The union of the column of icons of the dock `dock` that `at` lies on and every adjoining registered column,
    /// transitively, by the previous pass's registrations ([`Self::register_icons`]). A column adjoins when the horizontal
    /// room between it and the union is less than the width of the column under `at` and they share some height;
    /// columns across the canvas or below the union stay separate. Returns `None` outside a pass and off every such column.
    pub fn icons_at(ctx: &Context, dock: Id, at: Pos2) -> Option<Rect> {
        Self::with_pass(ctx, |pass| {
            let (_, targets) = pass.before.iter().find(|(id, _)| *id == dock)?;
            let column = targets.icons.iter().copied().find(|column| column.contains(at))?;
            let (mut clear, width) = (column, column.width());
            loop {
                let before = clear;
                for column in &targets.icons {
                    let room = (column.left() - clear.right()).max(clear.left() - column.right());
                    if room < width && column.top() < clear.bottom() && clear.top() < column.bottom() {
                        clear = clear.union(*column);
                    }
                }
                if clear == before {
                    break Some(clear);
                }
            }
        })
        .flatten()
    }

    /// The active panel of the group registered on the top layer at `at`, from the registry `resolve` reads; layer-aware,
    /// so a floating group wins over a docked one under it.
    ///
    /// The groups are the previous pass's, as for `resolve`. Among the groups whose rect holds `at`, the one on the layer
    /// egui finds on top there wins; where egui finds only the window's base there (no layer, or its background layer,
    /// under which docked groups paint), the last group shown there wins. `None` outside a pass, where no group holds
    /// `at`, and where another layer (a popup, another dock's window) lies over the groups there.
    pub fn panel_at(ctx: &Context, dock: Id, at: Pos2) -> Option<P> {
        let top = crate::contract::overlay::layer_above_background_at(ctx, at);
        Self::with_pass(ctx, |pass| {
            let (_, targets) = pass.before.iter().find(|(id, _)| *id == dock)?;
            let mut under = targets.groups.iter().rev().filter(|group| group.rect.contains(at));
            let found = match top {
                Some(top) => under.find(|group| group.layer == top),
                None => under.next(),
            };
            found.map(|group| group.panels.active.clone())
        })
        .flatten()
    }

    /// The component id of the group that holds the panel keyed `panel`, in any dock: among the groups shown so far in
    /// this pass, else among the previous pass's. `None` outside a pass and where no group shows the panel.
    pub(crate) fn group_holding(ctx: &Context, panel: PanelKey) -> Option<Id> {
        Self::group_among(ctx, panel, |_| true)
    }

    /// The panel behind the shown one whose tab menu is open in the group of the dock `dock` that holds the panel keyed
    /// `panel` ([`DockGroup::behind_menu`](super::DockGroup::behind_menu)). The menu's rows read that panel, so a
    /// memoized view over the group keys on its version too. `None` outside a pass, where no group of `dock` holds
    /// `panel` and where no such menu is open.
    #[doc(hidden)]
    pub fn menu_behind(ctx: &Context, dock: Id, panel: PanelKey) -> Option<PanelKey> {
        super::group::menu_behind(ctx, Self::group_among(ctx, panel, |id| id == dock)?)
    }

    /// [`Self::group_holding`], among the docks `of` accepts.
    fn group_among(ctx: &Context, panel: PanelKey, of: impl Fn(Id) -> bool) -> Option<Id> {
        let holding = |registries: &[(Id, DockTargets<P>)]| {
            registries
                .iter()
                .filter(|(dock, _)| of(*dock))
                .flat_map(|(_, targets)| targets.groups.iter())
                .rev()
                .find(|group| group.panels.members.contains(&panel))
                .map(|group| group.group)
        };
        Self::with_pass(ctx, |pass| holding(pass.now.as_slice()).or_else(|| holding(pass.before.as_slice()))).flatten()
    }

    /// The rect of a group in the dock `dock` as the previous pass showed it, by the side spots it registered (a
    /// group's middle applies to its rect); `in_group` tells the group's panels. `None` outside a pass and for a group
    /// that registered no middle, such as a minimized one.
    pub(crate) fn group_rect(ctx: &Context, dock: Id, in_group: impl Fn(&P) -> bool) -> Option<Rect> {
        Self::with_pass(ctx, |pass| {
            let (_, targets) = pass.before.iter().find(|(id, _)| *id == dock)?;
            targets.targets.iter().find_map(|target| match &target.spot {
                DockSpot::Group { anchor, side: DockSide::Center } if in_group(anchor) => Some(target.applies),
                _ => None,
            })
        })
        .flatten()
    }

    /// The zones of the body of a group in the dock `dock` as the previous pass showed it, with the view they show in when
    /// the group is in one ([`Self::register_clip`]). `None` outside a pass and for a group without zones, such as a
    /// minimized one.
    pub(crate) fn zones_of(ctx: &Context, dock: Id, in_group: impl Fn(&P) -> bool) -> Option<(Zones, Option<Rect>)> {
        Self::before(ctx, dock, |targets| {
            targets.targets.iter().find_map(|target| match &target.spot {
                DockSpot::Group { anchor, .. } if in_group(anchor) => target.zones.map(|zones| (zones, target.view)),
                _ => None,
            })
        })
    }

    /// Where the tabs shown in `strip` end in reading direction, by the insertion spots the group's tabs registered in the
    /// previous pass. `None` for a `strip` that is the boundary beside one tab, and where no tab shows.
    pub(crate) fn tabs_end(ctx: &Context, dock: Id, strip: Rect, rtl: bool, in_group: impl Fn(&P) -> bool) -> Option<f32> {
        if !strip.is_positive() {
            return None;
        }
        Self::with_pass(ctx, |pass| {
            let (_, targets) = pass.before.iter().find(|(id, _)| *id == dock)?;
            let boundaries = targets.targets.iter().filter_map(|target| match &target.spot {
                DockSpot::Tab { anchor, .. } if in_group(anchor) && !target.applies.is_positive() => Some(target.applies.left()),
                _ => None,
            });
            boundaries.filter(|x| strip.x_range().contains(*x)).reduce(if rtl { f32::min } else { f32::max })
        })
        .flatten()
    }

    /// The tab strip of a group in the dock `dock` as the previous pass showed it, by the tab spots it registered: the
    /// widest rect one applies to (the spots at single tabs apply to the boundary beside the tab). `None` outside a
    /// pass and for a group without a strip, such as one in a column of icons.
    pub(crate) fn strip_rect(ctx: &Context, dock: Id, in_group: impl Fn(&P) -> bool) -> Option<Rect> {
        Self::with_pass(ctx, |pass| {
            let (_, targets) = pass.before.iter().find(|(id, _)| *id == dock)?;
            let strips = targets.targets.iter().filter_map(|target| match &target.spot {
                DockSpot::Tab { anchor, .. } if in_group(anchor) => Some(target.applies),
                _ => None,
            });
            strips.filter(|strip| strip.is_positive()).max_by(|a, b| a.width().total_cmp(&b.width()))
        })
        .flatten()
    }
}

/// The registrations of a pass. A settled memoized view's run record keeps each one to make it again and compares it
/// with a real run's, so the panel type is `Sync`, `PartialEq` and `Debug`.
impl<P: Clone + PartialEq + Debug + Send + Sync + 'static> DockTargets<P> {
    /// Registers `spot` over `rect` for the dock `dock` in the running pass of this viewport. Group and column
    /// rendering call it; it does nothing outside a pass. A floating window registers on its own egui layer, and
    /// the drag session orders the layers, so no registry orders them.
    pub fn register(ctx: &Context, dock: Id, spot: DockSpot<P>, rect: Rect) {
        Self::register_in(ctx, dock, spot, rect, rect);
    }

    /// Registers `spot` taking drops over `hit`, with its mark drawn against `applies`: the group's rect for a side
    /// zone of a group, the boundary between two tabs for a tab insertion.
    pub fn register_in(ctx: &Context, dock: Id, spot: DockSpot<P>, hit: Rect, applies: Rect) {
        if !crate::runtime::measure::effect(ctx, "dock::register_target") {
            return;
        }
        Self::journal(
            ctx,
            || (dock, spot.clone(), hit, applies),
            |ctx, (dock, spot, hit, applies)| {
                Self::register_in(ctx, *dock, spot.clone(), *hit, *applies);
            },
        );
        Self::with_dock(ctx, dock, |targets| targets.add(Target { spot, rect: hit, applies, over_strip: hit, line: None, zones: None, view: None }));
    }

    /// Registers the sides and the middle of the group of `anchor` in the zones `zones` of its body, each with its mark
    /// drawn against `applies`, the group's rect.
    pub fn register_zones(ctx: &Context, dock: Id, anchor: P, zones: Zones, applies: Rect) {
        if !crate::runtime::measure::effect(ctx, "dock::register_target") {
            return;
        }
        let middle = DockSpot::group(anchor, DockSide::Center);
        Self::journal(
            ctx,
            || (dock, middle.clone(), zones, applies),
            |ctx, (dock, middle, zones, applies)| {
                if let DockSpot::Group { anchor, .. } = middle {
                    Self::register_zones(ctx, *dock, anchor.clone(), *zones, *applies);
                }
            },
        );
        let DockSpot::Group { anchor, .. } = middle else { return };
        Self::with_dock(ctx, dock, |targets| {
            for side in [DockSide::Start, DockSide::End, DockSide::Top, DockSide::Bottom, DockSide::Center] {
                let rect = zones.rect(side);
                let spot = DockSpot::group(anchor.clone(), side);
                targets.add(Target { spot, rect, applies, over_strip: rect, line: None, zones: Some(zones), view: None });
            }
        });
    }

    /// Registers a band `spot` (an edge, seam, column edge or new dock) over `band`, whose drop line is `line`: over a
    /// tab strip the band takes the drop only within `reach` of the line (`DockSizes::strip_reach`), and the rest of
    /// the strip joins its group.
    pub fn register_band(ctx: &Context, dock: Id, spot: DockSpot<P>, band: Rect, line: Rect, reach: f32) {
        if !crate::runtime::measure::effect(ctx, "dock::register_target") {
            return;
        }
        Self::journal(
            ctx,
            || (dock, spot.clone(), band, line, reach),
            |ctx, (dock, spot, band, line, reach)| {
                Self::register_band(ctx, *dock, spot.clone(), *band, *line, *reach);
            },
        );
        let near = line.expand(reach).intersect(band);
        Self::with_dock(ctx, dock, |targets| {
            targets.add(Target { spot, rect: band, applies: band, over_strip: near, line: Some(line), zones: None, view: None });
        });
    }

    /// Registers `room`, the rect the dock `dock` lays its panels out in this pass: the docked tree's rect for a dock
    /// area, the column's rect for a floating window. A drop's mark lays the panels out in it as they land
    /// ([`placed_rect`](super::placed_rect)).
    pub fn register_room(ctx: &Context, dock: Id, room: Rect) {
        if !crate::runtime::measure::effect(ctx, "dock::register_room") {
            return;
        }
        Self::journal(ctx, || (dock, room), |ctx, &(dock, room)| Self::register_room(ctx, dock, room));
        Self::with_dock(ctx, dock, |targets| targets.room = Some(room));
    }

    /// Registers `rect` as `ground` of the dock `dock`: open ground in its room, or panels over it. A drop that no spot takes
    /// floats over bare open ground; anywhere else in the room it leaves the layout as it is.
    pub fn register_ground(ctx: &Context, dock: Id, ground: Ground, rect: Rect) {
        if !crate::runtime::measure::effect(ctx, "dock::register_target") {
            return;
        }
        Self::journal(ctx, || (dock, ground, rect), |ctx, &(dock, ground, rect)| Self::register_ground(ctx, dock, ground, rect));
        Self::with_dock(ctx, dock, |targets| targets.ground.push((ground, rect)));
    }

    /// Registers `column`, the rect of a column of the dock `dock` that shows icons (a collapsed column, a tool rail): a
    /// drag over it shows its panel's icon and name beside the union of adjoining columns instead of inside the mark,
    /// over the icons. The active clip limits the registered rect; an empty or non-finite result registers nothing.
    pub fn register_icons(ctx: &Context, dock: Id, column: Rect) {
        if !crate::runtime::measure::effect(ctx, "dock::register_target") {
            return;
        }
        Self::journal(ctx, || (dock, column), |ctx, &(dock, column)| Self::register_icons(ctx, dock, column));
        Self::with_dock(ctx, dock, |targets| {
            let column = targets.clip.map_or(column, |clip| column.intersect(clip));
            if column.is_finite() && column.is_positive() {
                targets.icons.push(column);
            }
        });
    }

    /// Registers `clip`, the view the spots and groups of the dock `dock` registered after it take drops and the
    /// pointer in, until the next call; `None` lifts it. A column whose groups scroll registers its view, so a group
    /// scrolled out of it takes no drop past the column's edges.
    pub fn register_clip(ctx: &Context, dock: Id, clip: Option<Rect>) {
        if !crate::runtime::measure::effect(ctx, "dock::register_target") {
            return;
        }
        Self::journal(ctx, || (dock, clip), |ctx, &(dock, clip)| Self::register_clip(ctx, dock, clip));
        Self::with_dock(ctx, dock, |targets| targets.clip = clip);
    }

    /// Registers the group `group` (its component id) of the dock `dock`, shown on `layer` at `rect` with `active` as
    /// its shown panel and `members` as the keys of its panels: [`Self::panel_at`] answers from it, and
    /// `open_panel_menu` finds the group holding a panel in it.
    pub(crate) fn register_group(
        ctx: &Context,
        dock: Id,
        group: Id,
        layer: crate::contract::overlay::LayerKey,
        rect: Rect,
        active: P,
        members: Vec<PanelKey>,
    ) {
        if !crate::runtime::measure::effect(ctx, "dock::register_group") {
            return;
        }
        let panels = GroupPanels { active, members };
        Self::journal(
            ctx,
            || (dock, group, layer, rect, panels.clone()),
            |ctx, (dock, group, layer, rect, panels)| {
                Self::register_group(ctx, *dock, *group, *layer, *rect, panels.active.clone(), panels.members.clone());
            },
        );
        if rect.is_finite() && rect.is_positive() {
            // A group scrolled out of the view still holds its panels; it answers no pointer there.
            Self::with_dock(ctx, dock, |targets| {
                let rect = targets.clip.map_or(rect, |clip| rect.intersect(clip));
                targets.groups.push(ShownGroup { group, layer, rect, panels });
            });
        }
    }

    /// Notes a registration in the records of the memoized views around the running code, so a region that settles
    /// registers its drop spots again when it replays its last run.
    fn journal<A, F>(ctx: &Context, args: impl FnOnce() -> A, again: F)
    where
        A: PartialEq + Debug + crate::runtime::Shift + Send + Sync + 'static,
        F: Fn(&Context, &A) + Copy + Send + Sync + 'static,
    {
        crate::runtime::journal(ctx, args, again);
    }
}

/// What a drag of a whole group, window or column carries, beside `PanelDrag` for one tab. Every such drag starts
/// through [`start_group_drag`](super::start_group_drag) or [`start_icon_drag`](super::start_icon_drag), so the type
/// is `non_exhaustive` and only the crate builds it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GroupDrag<P> {
    /// What the drag moves, named by a panel of it.
    pub unit: DragUnit<P>,
    /// The size of the group, window or column where the drag started, which a float of it takes; `None` where
    /// that size is not the unit's own (an iconic column's cells).
    pub source: Option<Vec2>,
    /// The size under its chrome of the window a float of a toolbar opens ([`FloatSpace::fitted`](super::FloatSpace::fitted)),
    /// which it takes instead of `source`; `None` for a unit whose window takes the size it is given.
    pub fitted: Option<Vec2>,
    /// The size of the icons the drag started on, for a unit dragged out of a collapsed column
    /// ([`start_icon_drag`](super::start_icon_drag)): a float of it lands collapsed, its strip under the pointer.
    pub strip: Option<Vec2>,
    /// The panel the unit shows, for the drag's preview.
    pub active: PanelKey,
    /// Where the press that started the drag was, for a drag that moves a floating window it is the whole of (a
    /// floating tool rail by its grip): the window moves by the pointer's travel from here, so the point grabbed stays
    /// under the pointer. `None` elsewhere.
    pub press: Option<egui::Pos2>,
    /// The arrangement the drag started on, when it started in a dock area.
    pub(crate) started: Option<super::drop::Arrangement>,
    /// The drag is a floating window's move by its title row, which docks only with `DockConfig::title_bar_docks`. A
    /// window that took over a panel's drag ([`FloatingGroup::continue_move`](super::FloatingGroup::continue_move))
    /// docks as that drag would.
    pub title_row: bool,
}

impl<P> GroupDrag<P> {
    /// Whether the drag started in the dock area `dock`. Areas that share a panel type see each other's drags.
    #[doc(hidden)]
    pub fn started_in(&self, dock: egui::Id) -> bool {
        self.started.is_some_and(|started| started.dock == dock)
    }
}
