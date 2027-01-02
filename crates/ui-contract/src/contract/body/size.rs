//! How big a container is: its sizing, the room its mount offers and the sizes its regions took.

use super::BodyHooks;
use super::placement::overlay_of;
use super::regions::{RegionSizes, end_full_height, footer_in_body, footer_in_end, least_of};
use super::scroll::{Thickness, overflow_inset, past_end_start, scroll_of, scroll_strip_height};
use crate::contract::run::ShowAt;
use crate::contract::{Component, ContainerProps, Mount, PadEdges, PaneEdge, ShellPane, Sizing};
use crate::layout;
use crate::runtime::egui::areas;
use crate::runtime::env::Env;
use crate::runtime::layout_memory;
use crate::runtime::memory::sub;
use crate::style::cache::unadjusted_style;
use crate::style::{ComponentStyle as _, StyleCx, UiTokens, grown};
use craft_behavior::Insets;
use craft_behavior::OwnerClass;
use craft_behavior::layout_memory::measure_tolerance;
use craft_behavior::overlay::Side;
use egui::{Context, Id, Rect, Ui, Vec2};
use std::sync::Arc;

/// What an app's adjustment of a container's padding changes for its body beside the place it lies in: none without one.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct AdjustedPad {
    /// The style's padding on both sides together, along each axis on which it is not the unadjusted one.
    sides: (Option<f32>, Option<f32>),
    /// The width of the padding, where it is wider than the unadjusted one: how much further the container's rows reach past
    /// the label columns of the group around it, and what its content has less of the room.
    pub(super) reach: f32,
}

impl AdjustedPad {
    /// Of `comp`, which shows with `style` where `scx` is.
    pub(super) fn of<C: Component>(comp: &C, scx: &StyleCx<'_>, style: &C::Style) -> AdjustedPad {
        let pad = style.metrics().padding;
        if pad == Insets::uniform(0.0) || !scx.adjusts::<C::Style>() {
            return AdjustedPad::default();
        }
        let own = unadjusted_style(scx, comp.style_key(), C::style).metrics().padding;
        if pad == own {
            return AdjustedPad::default();
        }
        let (across, along) = (pad.start + pad.end, pad.top + pad.bottom);
        AdjustedPad {
            sides: (
                (pad.start != own.start || pad.end != own.end).then_some(across),
                (pad.top != own.top || pad.bottom != own.bottom).then_some(along),
            ),
            reach: grown(across, own.start + own.end),
        }
    }

    /// The width of an adjusted padding.
    pub(super) fn width(self) -> f32 {
        self.sides.0.unwrap_or(0.0)
    }
}

/// A submenu measured at its natural size can need a shorter, vertical slot when the host places it.
pub(super) fn submenu_in_vertical_slot(props: &ContainerProps, ctx: &Context, id: Id) -> bool {
    overlay_of(props).is_some_and(|overlay| {
        overlay.keys == OwnerClass::Menu && matches!(overlay.place, crate::contract::overlay::Place::Anchored { side: Side::Start | Side::End, .. })
    }) && crate::runtime::overlay::drawing_parent(ctx) == Some(id)
        && matches!(crate::runtime::overlay::placed_side(ctx, id), Some(Side::Above | Side::Below))
}

/// The inputs a body's measuring run measures under, the content version of the memoized view it runs in among them
/// (`EnvFacts::view`). A later pass offering the same takes the body's kept transcript (`layout_memory::kept_serves`);
/// its real run checks that the content is the same.
#[derive(Clone, PartialEq)]
pub(super) struct MeasureKey {
    props: MeasuredProps,
    room: Vec2,
    given: (bool, bool),
    /// Whether the body is laid out across its room (`wide`): a transcript measured content-sized never serves a
    /// measure across the same room.
    wide: bool,
    /// Whether an end-region footer stood its buttons in a row (`BodyCx::footer_across`).
    squeezed: bool,
    width: Option<f32>,
    /// Whether the body shows, and how much of it an animated collapse shows.
    shows: (bool, f32),
    env: EnvFacts,
    /// Where its parent flow showed the container: as a row of a vertical flow (`label::in_column`), and with a rule
    /// just before it (a rule above its header is not drawn).
    flow: (bool, bool),
    /// Where the last child started in the last real run, for a body with room past its end (`past_end_start`): the
    /// room a measure adds is read from it, so a new start measures again.
    past_end: Option<Vec2>,
    /// An instance's own adjustment, which `env` doesn't tell.
    pad: AdjustedPad,
}

impl MeasureKey {
    /// Whether `other` was measured under the same props, use of width, footer orientation and line length.
    /// A content-sized column that settles wider than the line length sweeps again with its width as the line
    /// (`layout::run_column`), and a container whose paragraphs or wrapping rows broke at the old line measures again
    /// across the new one. A content-width record cannot serve a row that now fills its room, even at the same width.
    pub(super) fn same_layout(&self, other: &Self) -> bool {
        self.props == other.props && self.wide == other.wide && self.squeezed == other.squeezed && self.env.measure == other.env.measure
    }

    /// Where the body is placed among these inputs (`layout_memory::end_measure`).
    pub(super) fn placement(&self) -> Placement {
        Placement { room: self.room, given: self.given, wide: self.wide, width: self.width }
    }
}

/// Where a body was measured: its room, whether it was given the room on each axis or sized to its content, and the
/// line width it laid out at. A content-sized measure and one across the given room report other widths to the shared
/// columns around by design, so only measures in one placement compare their reports.
#[derive(PartialEq)]
pub(super) struct Placement {
    room: Vec2,
    given: (bool, bool),
    wide: bool,
    width: Option<f32>,
}

/// The props a body was measured under, compared on the fields its measure reads.
#[derive(Clone)]
struct MeasuredProps(Arc<ContainerProps>);

impl PartialEq for MeasuredProps {
    fn eq(&self, other: &Self) -> bool {
        self.0.measures_like(&other.0)
    }
}

/// What a measure reads of its env besides the room: a body's, and a collection's of its items.
#[derive(Clone, PartialEq)]
pub(crate) struct EnvFacts {
    style: crate::style::EnvKey,
    words: u64,
    size: craft_theme::ControlSize,
    enabled: bool,
    text_direction: crate::runtime::env::Direction,
    content: (bool, bool),
    content_column: bool,
    given_column: bool,
    unbounded: (bool, bool),
    room_from_scroll_y: bool,
    row_room: Option<f32>,
    rank_short: Option<f32>,
    row_line: Option<crate::runtime::env::RowLine>,
    offered: Option<f32>,
    measure: Option<f32>,
    grid: Option<Id>,
    egui_cell: bool,
    /// The content version of the memoized view the body runs in (`Scoped::view_version`).
    view: Option<u128>,
}

impl EnvFacts {
    pub(crate) fn of(env: &Env) -> EnvFacts {
        EnvFacts {
            style: env.key,
            words: env.words.generation(),
            size: env.size,
            enabled: env.enabled,
            text_direction: env.text_direction,
            content: env.content,
            content_column: env.content_column,
            given_column: env.given_column,
            unbounded: env.unbounded,
            room_from_scroll_y: env.room_from_scroll_y,
            row_room: env.row_room,
            rank_short: env.rank_short,
            row_line: env.row_line,
            offered: env.offered,
            measure: env.measure,
            grid: env.grid,
            egui_cell: env.egui_cell,
            view: env.view_version,
        }
    }
}

impl<'b> BodyHooks<'b> {
    /// The inputs the measuring run of the body `id` measures under, once `measured_extent` has its room.
    pub(super) fn measure_key(&self, env: &Env, width: Option<f32>, ctx: &Context, id: Id) -> MeasureKey {
        MeasureKey {
            props: MeasuredProps(Arc::clone(&self.props)),
            room: self.keyed_room(),
            given: self.given,
            wide: self.wide(),
            squeezed: self.squeezed,
            width,
            shows: (self.open, self.presence.t),
            env: EnvFacts::of(env),
            flow: (self.in_column, self.after_rule),
            past_end: past_end_start(ctx, id, &self.props),
            pad: self.adjusted_pad,
        }
    }

    /// The room the body's measure keys on, its records and its kept transcript: the room the mount offers, and along
    /// x, where that is unbounded in a view that scrolls along x, what the view shows from the container's start, to
    /// which the rows of the body shrink before the view scrolls (`layout::view_room`). A measure laid out in another
    /// view (a parent's measuring run in no room, a wider window) then serves only under the reuse rule
    /// (`Measured::serves`): its content did not reach the view's room then and fits it now.
    pub(super) fn keyed_room(&self) -> Vec2 {
        Vec2::new(self.view_room.unwrap_or(self.room.x), self.room.y)
    }

    /// How the container's size follows its content here: a pane or a rect the host gives is filled; a layer sizes
    /// from its content until the user sizes it; an inline container follows its props.
    pub(super) fn sizing(&self, props: &ContainerProps) -> Sizing {
        match &props.mount {
            Mount::Pane(pane) if pane.content_extent && matches!(pane.edge, PaneEdge::Start | PaneEdge::End) => Sizing::FillHeight,
            Mount::Pane(pane) if pane.content_extent => Sizing::FillWidth,
            Mount::Pane(_) | Mount::Window { .. } => Sizing::Fill,
            Mount::Layer(_) | Mount::Viewport { .. } | Mount::FullWindow if self.fixed => Sizing::Fill,
            Mount::Layer(_) | Mount::Viewport { .. } => Sizing::Content,
            _ => props.sizing,
        }
    }

    /// Whether the container fills the width of a content-sized column it sits in: the column holds it at its measured
    /// width and shows it across the width the column settles on (step 6).
    pub(super) fn held(&self, props: &ContainerProps, env: &Env) -> bool {
        env.content_column && matches!(props.mount, Mount::Inline) && self.sizing(props).fills_width()
    }

    /// Whether the container fills a `Grid` column whose width comes from the grid's cells
    /// (`layout::in_grid_sized_column`), where `place` is the env its parent's children are placed under. One with a most
    /// width keeps its content to it, whatever the column's width.
    pub(super) fn fills_cell(&self, props: &ContainerProps, (ctx, place): (&Context, &Env), at: ShowAt) -> bool {
        matches!((at, &props.mount), (ShowAt::Flow, Mount::Inline))
            && self.sizing(props).fills_width()
            && props.most_width.is_none()
            && !place.content_column
            && layout::in_grid_sized_column(ctx, place)
    }

    /// Lays the container out across its grid column, or as its flow places it for `None`. `width` is the part of the
    /// column in the grid's room; the room the container measures in is only what the other columns leave.
    pub(super) fn lay_across_cell(&mut self, width: Option<f32>) {
        self.cell = width;
        if let Some(width) = self.cell {
            (self.held, self.across) = (true, true);
            self.room.x = width;
        }
    }

    /// The axes the container is given where `env` is its parent's: a rect it is shown at gives both; an inline
    /// container that fills an axis takes the room only where its parent was given that axis.
    ///
    /// A container that fits its content in a bar (`ContainerProps::content_in_bar`) is not given the width there.
    /// A fill-width container whose body is a row, shown on the line of a row given its height, is given that height
    /// too: the line is a fixed cross extent, and the container fills it (a bar in a shell slot). A container that
    /// fills its height where its parent sizes from its content is capped (`capped`), and `given_room` decides whether
    /// it is given its room.
    ///
    /// `width` is the width a measure asks at (`Proposal::Width`): an inline container that fills its width is given
    /// it, also where its parent sizes from its content (a dock group measured in a flyout), as it is in the rect of
    /// that width its caller then shows it in.
    pub(super) fn given_axes(&self, props: &ContainerProps, env: &Env, at: ShowAt, width: Option<f32>) -> (bool, bool) {
        let sizing = self.sizing(props);
        let fills_line = sizing == Sizing::FillWidth && unwrapped_row(props) && env.row_line.is_some();
        let fits_bar = props.content_in_bar && env.values.get::<crate::contract::InBar>().0;
        let (x, y) = (!sizing.content_width() && !fits_bar, sizing.fills_height() || fills_line);
        // A role's width is its own, whatever the parent gives. In the least measure of the row around it, one the row
        // may narrow measures its content, unbounded, as a content-sized body does.
        let role = sizing.role_width().is_some() && !(sizing.role_width_narrows() && env.least);
        match (at, &props.mount) {
            (ShowAt::Rect(_), _) => (true, true),
            (ShowAt::Flow, Mount::Inline) => (x && (role || width.is_some_and(f32::is_finite) || env.gives_width()), y && !env.content.1),
            (ShowAt::Flow, _) => (x, y),
        }
    }

    /// Whether the container, shown in flow where `env` is its parent's, fills its width in a parent that has a width
    /// to give. One that fills in a parent sized from its content takes its content's width (`given_axes`), so a row
    /// that shrinks its children narrows it as it narrows a content-sized body. A container that fits its content in a
    /// bar (`ContainerProps::content_in_bar`) still counts as given one in a bar that has its width. In a bar that
    /// scrolls, whose room is unbounded, the bar narrows it all the same (`run::room_step`).
    pub(super) fn takes_given_width_in(&self, props: &ContainerProps, env: &Env) -> bool {
        self.sizing(props).fills_width() && (!matches!(props.mount, Mount::Inline) || env.gives_width())
    }

    /// The height of the line an inline container that fills its height stands on, where `env` is its parent's: the
    /// line of an unwrapped row that takes its height from its content, once this pass's measuring run of the row
    /// settled it. The container's room is that height (`mount_room`), and it is given the room (`given_room`): its
    /// body runs in it, so the children in it that fill share it (a ribbon group as tall as the tallest group, its
    /// title at its foot). In the row's measuring run there is no settled line, not even where the row shares a line
    /// with an inline header or an end region, and the container measures its content.
    pub(super) fn line_height(&self, props: &ContainerProps, env: &Env, at: ShowAt) -> Option<f32> {
        let inline = matches!((at, &props.mount), (ShowAt::Flow, Mount::Inline));
        if !(inline && self.sizing(props).fills_height() && env.content.1) {
            return None;
        }
        env.row_line.filter(|line| line.settled).and_then(|line| line.height).filter(|height| height.is_finite() && *height > 0.0)
    }

    /// Whether a content-sized inline container passes the width its column gives it on to its own body, where `env`
    /// is its parent's: in a `Stack` body given its width, a child of its body that fills takes that width, and the
    /// container takes what its content took. A content-sized mount, a row or a grid stops it.
    pub(super) fn passes_width(&self, props: &ContainerProps, env: &Env, at: ShowAt) -> bool {
        matches!((at, &props.mount), (ShowAt::Flow, Mount::Inline)) && self.sizing(props).content_width() && env.given_column
    }

    /// Whether a content-sized scrolling container is shown inline at a rect its parent laid out (`show_at`): it is
    /// given that rect (`given_axes`), and its body spans it, so it scrolls, and takes the wheel, across the whole frame
    /// and not only across its content. A content-sized container that does not scroll follows its content there.
    pub(super) fn framed(&self, props: &ContainerProps, at: ShowAt) -> bool {
        matches!((at, &props.mount), (ShowAt::Rect(_), Mount::Inline))
            && self.sizing(props).content_width()
            && super::scroll::scroll_of(props).is_some()
    }

    /// Whether the height the container is given (`given_axes`) is a fixed extent: a rect it is shown at, a pane's, or
    /// the row line a fill-width row fills. An inline container that fills takes a share of its parent's room, which
    /// follows the content.
    pub(super) fn fixed_height(&self, props: &ContainerProps, at: ShowAt) -> bool {
        self.given.1 && !(matches!((at, &props.mount), (ShowAt::Flow, Mount::Inline)) && self.sizing(props).fills_height())
    }

    /// Whether the container centres its body's line in the height it is given: its body is a row that does not scroll
    /// along the height and has a fixed extent or asks to centre in its share. Padding then keeps the members off the
    /// start and end edges only (`pad_edges`).
    pub(super) fn centres_line(&self, props: &ContainerProps) -> bool {
        self.given.1
            && (self.fixed_height || props.center_line)
            && unwrapped_row(props)
            && !scroll_of(props).is_some_and(|scroll| scroll.vertical_on())
    }

    /// The edges the container's padding tier applies to: `ContainerProps::pad_edges`, or the start and end edges where
    /// the container centres its line in its height.
    pub(super) fn pad_edges(&self, props: &ContainerProps) -> PadEdges {
        if self.centres_line(props) { PadEdges::Inline } else { props.pad_edges }
    }

    /// The container's padding on each side along each axis.
    pub(super) fn pads(&self, props: &ContainerProps, tokens: &crate::style::UiTokens) -> Vec2 {
        super::regions::pad_vec(tokens, props, self.pad_edges(props))
    }

    /// The least height of a container whose row line has a least height (`ContainerProps::least_height`): that line
    /// and the container's frame.
    pub(super) fn least_line(&self, props: &ContainerProps, place: &crate::runtime::env::Env) -> Option<f32> {
        props.least_height.map(|least| least.points(&place.tokens) + self.frame_size(props, &place.tokens, 0.0).y)
    }

    /// What the container's frame adds to its regions' size: the padding on each side, and on a layer that keeps
    /// `band` clear above its header for its top grip (`window::top_band`), the part of the band the padding leaves.
    pub(super) fn frame_size(&self, props: &ContainerProps, tokens: &crate::style::UiTokens, band: f32) -> Vec2 {
        let pad = self.pads(props, tokens);
        2.0 * pad + Vec2::new(0.0, (band - pad.y).max(0.0))
    }

    /// The rect the regions lie in within `content`: inside the padding, and below `band` at the top.
    pub(super) fn inner_rect(&self, props: &ContainerProps, tokens: &crate::style::UiTokens, content: Rect, band: f32) -> Rect {
        let mut inner = content.shrink2(self.pads(props, tokens));
        inner.min.y = inner.min.y.max(content.min.y + band);
        inner
    }

    /// A container laid out across a grid column keeps its regions to the width it measured at, from the start edge,
    /// since its cell can reach past the room the grid has left.
    pub(super) fn fit_regions_to_room(&self, mut inner: Rect, room: Vec2) -> Rect {
        let width = room.x.max(0.0);
        if self.cell.is_some() && width < inner.width() {
            if self.frame_rtl {
                inner.min.x = inner.max.x - width;
            } else {
                inner.max.x = inner.min.x + width;
            }
        }
        inner
    }

    /// Whether the container's body is laid out across the width it is offered: the container is given the width,
    /// passes it on, or is held across the width its column settled on.
    pub(super) fn wide(&self) -> bool {
        self.given.0 || self.passes || self.across
    }

    /// Whether the container fills a height its parent sizes from its content, in a room of finite height: it takes
    /// its content height, at most that room. A body that scrolls along the height keeps to the room by scrolling.
    /// A room that is a y-scrolling view's share (`Scoped::room_from_scroll_y`) caps nothing: the view scrolls to the
    /// content height, so a mixer's strips taller than the view stay whole and scroll.
    pub(super) fn capped(&self, props: &ContainerProps, env: &Env, at: ShowAt) -> bool {
        matches!((at, &props.mount), (ShowAt::Flow, Mount::Inline))
            && self.sizing(props).fills_height()
            && env.content.1
            && self.room.y.is_finite()
            && !env.room_from_scroll_y
            && !scroll_of(props).is_some_and(|scroll| scroll.vertical_on())
    }

    /// Whether the body's children see their room height as a y-scrolling view's share (`Scoped::room_from_scroll_y`).
    /// A container that sets a height of its own clears it for its subtree: a room height, a least line height, or a
    /// fixed extent (a rect, a pane). Otherwise a container that fills the height of a `Stack` body scrolling along y,
    /// and so is handed a share of what the view shows (`layout::view_room`), sets it; any other keeps its place's.
    pub(super) fn passes_scroll_room(&self, props: &ContainerProps, (ui, env): (&Ui, &Env), at: ShowAt) -> bool {
        if props.room_height.is_some() || props.least_height.is_some() || self.fixed_height {
            return false;
        }
        let shares_view = matches!(at, ShowAt::Flow)
            && self.sizing(props).fills_height()
            && self.line_height(props, env, at).is_none()
            && !crate::layout::flow_room(ui, env).y.is_finite()
            && crate::layout::shares_y(env)
            && crate::layout::view_room(ui, env, craft_behavior::Axis::Y).is_some();
        shares_view || env.room_from_scroll_y
    }

    /// Whether a capped container is given its room, so it lays its children out as given the height there and the
    /// children that fill share it: the room is the settled line of the row it stands on (`line_height`), or its
    /// content is taller than the room, as this pass's measure found it (the record `content` its measuring run leaves
    /// then). Otherwise it takes its content height.
    pub(super) fn given_room(&self, props: &ContainerProps, env: &Env, at: ShowAt, ctx: &Context, id: Id) -> bool {
        let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
        self.capped(props, env, at)
            && (self.line_height(props, env, at).is_some()
                || layout_memory::measured(ctx, sub(id, "content")).is_some_and(|content| content.took.y > self.room.y + tolerance))
    }

    /// What the regions took together, padding included, from the records a measuring run left in this pass, when they
    /// serve a run offered its keyed room (`keyed_room`): on each axis the room equals the recorded one, or the
    /// container is not given that axis, took less than the recorded room (the room did not bound it) and fits in the
    /// room now. A `Stack` measured in an unbounded height and now given the height it took serves too when no child
    /// fills its height (`layout::content_fills`): it lays its children out as measured. A record that holds no share
    /// for a run that shares the width (`lacks_share`) never serves, and one with a cut leaf in it (`Measured::cut`)
    /// serves no wider room, where the leaf shows more.
    pub(super) fn reusable(&self, props: &ContainerProps, ctx: &Context, id: Id, pad: Vec2, tolerance: f32) -> Option<Vec2> {
        let body = layout_memory::measured(ctx, id)?;
        if self.lacks_share(props, ctx, id, body) {
            return None;
        }
        let region =
            |key: &str, has: bool| if has { layout_memory::measured(ctx, sub(id, key)).map_or(Vec2::ZERO, |region| region.took) } else { Vec2::ZERO };
        let (header, footer, end) =
            (region("header", props.header.is_some()), region("footer", props.footer.is_some()), region("end", props.end.is_some()));
        let fits = |now: f32, was: f32, given: bool, took: f32| layout_memory::Measured::serves(now, was, given, took, tolerance);
        let full = self.regions_size(props, body.took, header, footer, end) + pad;
        let room = self.keyed_room();
        if body.cut && room.x > body.room.x + tolerance {
            return None;
        }
        let at_took = self.given.1
            && body.room.y.is_infinite()
            && (room.y - full.y).abs() <= tolerance
            && matches!(props.layout, layout::BodyLayout::Stack)
            && layout::content_fills(ctx, sub(id, "layout")) == Some(0);
        if !(fits(room.x, body.room.x, self.wide(), full.x) && (at_took || fits(room.y, body.room.y, self.given.1, full.y))) {
            return None;
        }
        let body = if self.open { body.took } else { Vec2::ZERO };
        Some(self.regions_size(props, body, header, footer, end) + pad)
    }

    /// Whether the record `body` of container `id` cannot serve this run because it holds no share of the width: the
    /// run lays the body out across its room (`wide`) as an unwrapped `Start` row, which shares the width among the
    /// children that fill it (`layout::body::run_sharing`), while the record was measured at the row's content, where
    /// they took their own width and no share was recorded (`sub(layout, "share")`), and the measure counted children
    /// that fill the width. A run that took the record would give them the whole room and push the members after them
    /// out. A record measured across the room, one whose row has nothing to share, a body that shares the height (a
    /// `Stack`), and a row a measure this pass already gave its share all serve.
    fn lacks_share(&self, props: &ContainerProps, ctx: &Context, id: Id, body: layout_memory::Measured) -> bool {
        let layout_id = sub(id, "layout");
        self.open
            && self.wide()
            && !body.wide
            && matches!(props.layout, layout::BodyLayout::Row { wrap: false, align: layout::RowAlign::Start })
            && layout_memory::measured(ctx, sub(layout_id, "share")).is_none()
            && layout::content_fills(ctx, layout_id) != Some(0)
    }

    /// What a header, footer or end region took: what its content allocated.
    pub(super) fn region_size(&self, ui: &Ui) -> Vec2 {
        ui.min_rect().size()
    }

    /// Decides from this pass's measures whether a footer placed in the end region lays its buttons out in a row
    /// (`BodyCx::footer_across`): the header and the end region's column with the footer in it, inside the container's
    /// frame `frame`, are taller than the room, so the column's last buttons would lie outside it. In a row the buttons
    /// stay in the room, and the body beside them scrolls.
    ///
    /// `column` is the footer as this pass measured it in a column, and `row` the footer as it measured in a row, when
    /// a measuring run of the row has run; without one, a row is tried and then measured.
    pub(super) fn decide_squeezed(&mut self, ctx: &Context, props: &ContainerProps, frame: Vec2, column: Vec2, row: Option<Vec2>) {
        self.squeezed = false;
        if !footer_in_end(props) || !self.room.y.is_finite() {
            return;
        }
        let (header, end) = (self.measured_header.unwrap_or(Vec2::ZERO), self.measured_end.unwrap_or(Vec2::ZERO));
        let height = self.regions_size(props, Vec2::ZERO, header, column, end).y;
        let body = self.measured_body.unwrap_or(Vec2::ZERO);
        let across = self.room.x.min(ctx.content_rect().width());
        self.squeezed = column.y > 0.0
            && height + frame.y > self.room.y
            && row.is_none_or(|row| self.regions_size(props, body, header, row, end).x + frame.x <= across + 0.5);
    }

    /// Decides from this pass's measures how much room a ruled stacked header keeps round its row: its whole
    /// `HeaderRoom` share while the header, the footer, the end region and a control row of the body
    /// (`size.control.md`), or the whole body when it is shorter, fit the room inside the container's frame `frame`,
    /// else its least share (`HeaderPlace::short`). On a short screen the body then keeps a row in view and the footer
    /// stays in the room. A body that scrolls over content taller than its view takes the room the header gives up, up
    /// to that content and its horizontal scrollbar lane (`BodyHooks::header_freed`); a collection body, whose content
    /// the container does not measure, takes all of it.
    pub(super) fn fit_header_room(&mut self, props: &ContainerProps, frame: f32, tokens: &UiTokens) {
        self.header_freed = 0.0;
        self.header_view_capped = false;
        if self.header_room.give <= 0.0 || !self.room.y.is_finite() {
            return;
        }
        let (header, end) = (self.measured_header.unwrap_or(Vec2::ZERO), self.measured_end.unwrap_or(Vec2::ZERO));
        // A body that scrolls measures at most its room: its content height follows the extent it scrolls over. A
        // collection that owns its scroll measures only its view, so its content counts as unbounded.
        let content = self.measured_body.map_or(0.0, |body| body.y);
        let content = if props.collection_body {
            f32::INFINITY
        } else if let Some(scroll) = scroll_of(props) {
            // The measured body includes its horizontal bar. The extent does not: reserve the lane too before
            // capping growth, or the real view will take that height away from otherwise-fitting content.
            let (width, height) = self.last_extent;
            let measured = self.measured_body.unwrap_or(Vec2::ZERO);
            // At that height the content fits along y: the vertical bar's lane is gone and causes no overflow along x.
            let thick = Thickness { strip: scroll_strip_height(tokens), bar: self.scroll_look().floating.lane() };
            let lane = overflow_inset(scroll, Vec2::new(width, 0.0), measured, thick).y;
            content.max(height + lane)
        } else {
            content
        };
        let body = self.shown_body(Vec2::new(0.0, content.min(tokens.size.control.md)));
        if self.regions_size(props, body, header, self.measured_footer, end).y + frame > self.room.y {
            let full = self.header_space(header.y);
            self.header_room = self.header_room.short();
            // A body that scrolls measured at most the room the whole header left it: it takes the room the header
            // gave up, up to its content and horizontal scrollbar lane, so the footer stays under its view.
            let freed = (full - self.header_space(header.y)).max(0.0);
            let measured = self.measured_body.map_or(0.0, |body| body.y);
            self.header_freed = freed.min((content - measured).max(0.0));
            self.header_view_capped = self.header_freed < freed;
        }
    }

    /// What of a body of size `body` shows this pass: all of it while a closed layer fades out, its presence's share
    /// while it shows, and nothing while it is collapsed.
    pub(super) fn shown_body(&self, body: Vec2) -> Vec2 {
        if self.shown_closed {
            body
        } else if self.presence.visible {
            Vec2::new(body.x, body.y * self.presence.t)
        } else {
            Vec2::ZERO
        }
    }

    /// The height the body takes this pass before its presence scales it: what it measured, and the room a header gave
    /// up for it (`BodyHooks::header_freed`).
    pub(super) fn body_height(&self) -> f32 {
        self.measured_body.map_or(0.0, |body| body.y) + self.header_freed
    }

    /// The size the regions take together, from what the body, header, footer and end region took (zero for a region
    /// the container lacks or that took the whole room). An inline header shares the line; a footer in the end region
    /// stacks with its content; a full-height end region stands beside the body and the footer.
    pub(super) fn regions_size(&self, props: &ContainerProps, body: Vec2, header: Vec2, footer: Vec2, end: Vec2) -> Vec2 {
        let in_end = footer_in_end(props);
        // A footer the body places is inside the body's size.
        let footer = if footer_in_body(props) { Vec2::ZERO } else { footer };
        let end = if in_end { Vec2::new(end.x.max(footer.x), end.y + footer.y) } else { end };
        // The band of the container's own footer parts lies under the body, across with a footer there.
        let across = (if in_end { Vec2::ZERO } else { footer }) + Vec2::new(0.0, self.footer_band);
        let gap = |width: f32, gap: f32| if width > 0.0 { width + gap } else { 0.0 };
        let end_gap = self.end_gap + self.rules.end;
        let inline = props.header.is_some_and(|header| header.inline);
        // The line: the body with an inline header before it.
        let line = if inline { Vec2::new(body.x + gap(header.x, self.region_gap), body.y.max(header.y)) } else { body };
        let (width, height) = if end_full_height(props) {
            (line.x.max(across.x) + gap(end.x, end_gap), (line.y + across.y).max(end.y))
        } else {
            ((line.x + gap(end.x, end_gap)).max(across.x), line.y.max(end.y) + across.y)
        };
        let above = self.rules.above_band();
        if inline {
            Vec2::new(width, height + above)
        } else {
            Vec2::new(width.max(header.x), above + header.y + self.header_space(header.y) + height)
        }
    }

    /// The least width of the regions: `ContainerProps::least_width`, and on a layer whose body is a collection the
    /// width its overlay asks for (`anchor_floor`) less the padding, within the layer's room, so a list layer is as wide
    /// whether a run measures it or places it, whatever its rows took (an empty result too). A layer that fills its
    /// bounds (`Overlay::fill_panel`) does so with any content. Another layer of other content (a popover) takes its
    /// content's width once placed, its padding all round.
    pub(super) fn least_width_of(&self, at: (&Context, Id), props: &ContainerProps, env: &Env, tokens: &UiTokens) -> f32 {
        let fills = props.collection_body || overlay_of(props).is_some_and(|overlay| overlay.fill_width.is_some());
        // The room holds the padding too.
        let inside = (self.room.x - 2.0 * self.pads(props, tokens).x).max(0.0);
        let floor = if fills { self.layer_floor(at, props, tokens).min(inside) } else { 0.0 };
        least_of(&env.tokens, props.least_width).max(props.least_points).max(floor)
    }

    /// The anchor floor of a layer's outer width (`anchor_floor`), as the room it leaves its regions inside the padding;
    /// 0 outside a layer. `id` is the container.
    pub(super) fn layer_floor(&self, (ctx, id): (&Context, Id), props: &ContainerProps, tokens: &UiTokens) -> f32 {
        (self.outer_floor((ctx, id), props) - 2.0 * self.pads(props, tokens).x).max(0.0)
    }

    /// The least outer width the overlay of the layer `id` asks for (`anchor_floor`); 0 outside a layer.
    pub(super) fn outer_floor(&self, (ctx, id): (&Context, Id), props: &ContainerProps) -> f32 {
        overlay_of(props).map_or(0.0, |overlay| crate::contract::overlay::anchor_floor(ctx, id, overlay, self.shown_closed))
    }

    /// The width the regions ask for in a content-sized container: what they took together in this pass's measuring run.
    pub(super) fn wanted_width(&self, props: &ContainerProps) -> Option<f32> {
        self.measured_body.map(|body| {
            let (header, end) = (self.measured_header.unwrap_or(Vec2::ZERO), self.measured_end.unwrap_or(Vec2::ZERO));
            self.regions_size(props, body, header, self.measured_footer, end).x.max(self.least_width).min(self.most_width)
        })
    }

    /// The width the header, body and footer share in a content-sized container: the widest region's, at most the
    /// room; the whole room before any pass.
    pub(super) fn shared_width(&self, room: f32, props: &ContainerProps) -> f32 {
        self.wanted_width(props).map_or(room.max(0.0), |wanted| wanted.min(room.max(0.0)))
    }

    /// The sizes the regions are placed from before any of them ran in this run: the measuring run's.
    pub(super) fn measured_sizes(&self) -> RegionSizes {
        RegionSizes { header: self.measured_header, footer: self.measured_footer, end: self.measured_end }
    }

    /// The width of the room inside an adjusted padding, which the pipeline adds to the container's extent.
    pub(super) fn width_inside(&self) -> f32 {
        let around = self.adjusted_pad.reach;
        if around > 0.0 { (self.room.x - around).max(0.0) } else { self.room.x }
    }

    /// The room a content-sized body runs in: what the mount offers, less the padding. `content` is `rect` less the
    /// style's padding, and `inner` that less the padding tier.
    pub(super) fn room_size(&self, props: &ContainerProps, ctx: &Context, id: Id, (rect, content, inner): (Rect, Rect, Rect)) -> Vec2 {
        let room = if submenu_in_vertical_slot(props, ctx, id) { self.room.min(rect.size()) } else { self.room };
        let room = room - (inner.min - rect.min) * 2.0;
        // An adjusted padding may differ from side to side.
        let less = |room: f32, start: f32, sides: Option<f32>| sides.map_or(room, |sides| room + start * 2.0 - sides);
        let (start, (x, y)) = (content.min - rect.min, self.adjusted_pad.sides);
        Vec2::new(less(room.x, start.x, x), less(room.y, start.y, y))
    }

    /// The room the mount offers: a layer's room, unless the host gives it a rect of its own size, else the rect the
    /// container is shown at, else the room of the flow. `tokens` are the container's own, as its token scope sets them:
    /// the layer keeps the inset from the screen edge the host places it with. `env` is the env `ui`'s children are
    /// placed under.
    pub(super) fn mount_room(&self, props: &ContainerProps, (ui, env): (&Ui, &Env), id: Id, at: ShowAt, tokens: &UiTokens) -> Vec2 {
        // A layer whose placement has a position and a size of its own (the user's, or a resizable float's default) shows
        // at that rect (`LayerHost`), so a run that has no rect yet, as a measuring run in the opener's flow, takes the
        // room of that rect: the flow the opener shows it from may have no room left (photocraft#18850). The placement
        // is read as the host reads it: in screen space, with the container's own tokens. A sized layer hung from its
        // anchor has no position; the host fits it to the room the anchor leaves, so it keeps the flow's room here.
        if let (Some(overlay), true, ShowAt::Flow) = (overlay_of(props), self.fixed, at)
            && !overlay.is_full_window()
        {
            let ctx = ui.ctx();
            // A default body size stands for the layer's default size here, as it does for `fixed`: the measuring run
            // takes about the room the host shows the layer in, which `host_in` then sizes exactly.
            let opened = overlay.sized_by_body().opened_in(env);
            let overlay = opened.in_screen(areas::layer_to_screen(ctx, ui.layer_id()));
            let screen = crate::contract::overlay::screen_for(ctx, &env.view(), &overlay);
            let placement = super::placement::shown_placement(ctx, id, props.save.as_ref(), &overlay, None, screen, tokens);
            if let (Some(_), Some(size)) = (placement.pos, placement.size) {
                return Vec2::from(size);
            }
            // A sized layer hung from its anchor (the user's size, or the size it opens at) shows at that size within
            // the room the anchor leaves (`LayerHost`); the opener's flow may offer no bounded room at all (an options
            // bar's row is unbounded along x), where a body that fills it would take an infinite width.
            let opening = overlay.opens_at_size.then_some(overlay.size).flatten().map(|size| size.max(overlay.size_limits.min));
            if let Some(size) = placement.size.map(Vec2::from).or(opening) {
                return size.min(Self::layer_room(ctx, env, &overlay).size());
            }
        }
        match (overlay_of(props), self.fixed) {
            (Some(overlay), false) => {
                let overlay = &overlay.opened_in(env);
                let room = Self::layer_room(ui.ctx(), env, overlay).size();
                // An anchored layer's body runs in the room the anchor leaves on the side it takes, as the host
                // offers it: a body taller than that scrolls instead of covering the anchor.
                let ctx = ui.ctx();
                let own = Rect::from_min_max(ui.cursor().min, ui.cursor().min);
                let rtl = env.layer_direction().is_rtl();
                match crate::contract::overlay::measuring_room(
                    ctx,
                    env,
                    (id, self.shown_closed),
                    overlay,
                    own,
                    areas::layer_to_screen(ctx, ui.layer_id()),
                    tokens.space.pad.regular,
                    rtl,
                ) {
                    Some(side) => side.min(room),
                    // A float that names its most width measures its body in it, or in its least width where that is
                    // larger, as the host shows it (`overlay::placement::cap`).
                    None => Vec2::new(overlay.most_points.map_or(room.x, |most| room.x.min(most.max(overlay.least_width(0.0)))), room.y),
                }
            }
            // A pane as large as its content runs in the rect its caller laid out.
            _ => match (&props.mount, at) {
                (Mount::Pane(ShellPane { at: Some(rect), content_extent: true, .. }), _) => rect.size(),
                (_, ShowAt::Rect(rect)) => rect.size(),
                // An edge pane with no rect of its own runs in the slot its host gives it (`PaneHost`): its extent
                // along its edge, out of the room of the flow and never more than it. A run that has no slot yet, as
                // the measuring run in the flow the pane is shown from, takes the room of that slot, so content that
                // wraps to the pane's width (a wrapping row, a paragraph, a field of several lines) measures the lines
                // the pane shows it on and a scrolling body scrolls to its end.
                (Mount::Pane(pane), ShowAt::Flow) if pane.at.is_none() && pane.edge != PaneEdge::Center => {
                    let room = crate::layout::flow_room(ui, env);
                    match crate::contract::mount::pane_extent(ui.ctx(), id, pane) {
                        Some(extent) if matches!(pane.edge, PaneEdge::Start | PaneEdge::End) => Vec2::new(extent.min(room.x), room.y),
                        Some(extent) => Vec2::new(room.x, extent.min(room.y)),
                        None => room,
                    }
                }
                (_, ShowAt::Flow) => {
                    let room = crate::layout::flow_room(ui, env);
                    // A row that shrinks its children to fit gives a body among them a width: it measures and shows
                    // in that room. A body that fills a bounded row it is given takes the rest of it instead.
                    let fills = self.takes_given_width_in(props, env) && room.x.is_finite();
                    let cap = match env.shrink {
                        Some(crate::layout::Shrink::Apply(row)) if !fills => crate::layout::shrink_cap(ui.ctx(), row, id).map(|cap| cap.width),
                        _ => None,
                    };
                    // A body that fills the height of a `Stack` body that scrolls along y takes a share of what the view
                    // shows (`layout::view_room`): it runs in that room, bounded like a body in a room that does not scroll.
                    let shares_view = !room.y.is_finite() && self.sizing(props).fills_height() && crate::layout::shares_y(env);
                    let y = shares_view.then(|| crate::layout::view_room(ui, env, craft_behavior::Axis::Y)).flatten().unwrap_or(room.y);
                    // A body that fills the height of the row line it stands on runs in that line.
                    let y = self.line_height(props, env, at).unwrap_or(y);
                    // A body a role's width wide runs in that width. One the row narrows runs in the width the row's
                    // shrink step gave it, never wider than the role's;
                    // in the row's least measure it runs in the unbounded room, so its content takes its least.
                    let sizing = self.sizing(props);
                    // Under `RowUnitCount::Asked`, and for a unit that carries a rank, what is left of the line in the
                    // counting sweep of a row given its width is no room a unit of it was given: the row counts the unit
                    // at the width it asks for, as a leaf reports its ideal in no room, and narrows it or leaves it out
                    // after. A row sized from its content counts it in the room that row runs in, and so does every row
                    // under `RowUnitCount::Room` (the default).
                    let counted = matches!(env.shrink, Some(crate::layout::Shrink::Count(_))) && !env.content.0;
                    let counting = crate::layout::counts_in_no_room(env, props.fit_rank.is_some());
                    let x = match sizing.role_width() {
                        Some(_) if sizing.role_width_narrows() && env.least => room.x,
                        Some(role) if sizing.role_width_narrows() => {
                            // Not narrowed by a row's shrink step, it runs at most in its room: a unit around it (a
                            // `Lazy` the row narrowed) holds its room. Counted, it takes the role's width.
                            let most = super::regions::least_of(tokens, Some(role));
                            let within = (!counted).then_some(room.x);
                            cap.map_or(within.map_or(most, |within| most.min(within)), |cap| cap.min(most))
                        }
                        Some(role) => super::regions::least_of(tokens, Some(role)),
                        // Counted, it measures its content unbounded along x (`scope_regions`), as the row's probe for
                        // its units' leasts runs it.
                        None if counting && !fills => f32::INFINITY,
                        // Given its width, it runs in that width, as a leaf shows at its: a row that cannot fit its
                        // units at their least keeps their widths and runs past its end, so what is left of the line
                        // for its last units is less than the row gave them. Under `RowUnitCount::Room` it runs at most
                        // in what is left of the line, as it was counted there.
                        None if env.values.get::<crate::layout::RowUnitCount>() == crate::layout::RowUnitCount::Room => {
                            cap.map_or(room.x, |cap| room.x.min(cap))
                        }
                        None => cap.unwrap_or(room.x),
                    };
                    // A most height is a share of the flow's whole height, not of what the earlier siblings left: in the
                    // real run a sibling above that fills has taken its share already, which the measuring run counted as
                    // nothing. It never exceeds what is left.
                    let whole = if env.unbounded.1 { f32::INFINITY } else { ui.max_rect().height() };
                    let most = props.most_height.map(|crate::contract::MostHeight::Share(share)| (whole * share).min(y));
                    Vec2::new(x, props.room_height.or(most).unwrap_or(y))
                }
            },
        }
    }

    /// The room a layer offers its content: the safe rect (the region of a contained layer), or the share of it the overlay caps its content at;
    /// for a float placed by its top share, no taller than the room below its top.
    fn layer_room(ctx: &Context, env: &Env, overlay: &crate::contract::Overlay) -> Rect {
        let bounds = crate::contract::overlay::screen_for(ctx, &env.view(), overlay);
        Rect::from_min_size(bounds.min, overlay.room_in(bounds, overlay.capped_size(bounds.size(), env.tokens.space.inset.screen)))
    }
}

/// Whether the container's body is a `Row` that does not wrap: its children sit on one line.
pub(super) fn unwrapped_row(props: &ContainerProps) -> bool {
    matches!(props.layout, crate::layout::BodyLayout::Row { wrap: false, .. })
}
