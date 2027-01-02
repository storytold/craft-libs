//! The body step's `ShapeHooks`: the pipeline's calls into a container's body.

use super::inherit::{BodyScope, register_instances};
use super::open::open_now;
use super::placement::{Placement, measure_layer, overlay_of, shown_placement};
use super::regions::{
    LabelColumns, LabelsFound, PartSlots, RegionFrame, RegionSizes, Regions, RuleBands, end_full_height, end_gap_of, footer_gap_of, footer_in_body,
    footer_in_end, footer_rule_under, gap_of, header_gap_of, header_room_of, keeps_header_room, label_extra_of, least_of, most_of, pad_of,
    paint_bracket, paint_edge_rule, paint_rules, shared_labels, shared_line,
};
use super::reorder::REORDER_BAND;
use super::scroll::{
    ChildStarts, Glide, Jumps, STRIP_BACK, STRIP_FORWARD, ScrollState, aim_glide, follow_anchor, jump_frame, overflow_inset,
    overflows_by_less_than_a_view, past_end_room, placed_offset, scroll_of, strips_of, view_within,
};
use super::size::{AdjustedPad, MeasureKey};
use super::view::{BodyParts, ContainerMeasure, ContainerPass, ContainerView, MeasureOf, PartsAt, PassOf};
use super::window::{WindowMode, os_window, top_band, window_instance};
use super::{BodyHooks, BodyView};
use crate::contract::cx::CxCore;
use crate::contract::cx::{BodyCx, BodyOwner, RegionShare};
use crate::contract::label::{self, LabelIn};
use crate::contract::overlay::{Anchor, Opener, Place, fits_by_panel};
use crate::contract::run::{Measuring, ShapeHooks, ShowAt};
use crate::contract::steps::scroll_owner::AskedRect;
use crate::contract::{Container, ContainerProps, Cx, DragBand, Gap, Internal, Mount, PartsCx, Resolved, Scroll, SetPosition, Sizing, ValueOf};
use crate::layout::{self};
use crate::primitives::SurfaceSlot;
use crate::runtime::access::scope;
use crate::runtime::access::{self, Politeness};
use crate::runtime::commands;
use crate::runtime::egui::{alloc, areas, child, pass, repaint, response, sizing, style};
use crate::runtime::env::{
    AppValues, ArenaId, ColumnSweep, EnclosingPanel, Env, FooterSlotOf, Installed, Label, Message, RowLine, ScrollOwner, ThemeScope,
};
use crate::runtime::focus::FocusPolicy;
use crate::runtime::memory::{MemoryStage, sub};
use crate::runtime::motion::{Driver, Presence, spec};
use crate::runtime::overlay::CloseReason;
use crate::runtime::pass_state;
use crate::runtime::{keys, layout_memory, pointer, wheel, windows};
use crate::style::{StyleCx, SurfaceKind, band_color, surface_style};
use craft_behavior::layout_memory::measure_tolerance;
use craft_behavior::overlay::{MinWidth, Side};
use craft_behavior::{CancelRule, CursorIcon, EditEvent, KeyRole, Mixed, ReorderKeys, Roving, ScrollPos, ScrollSpan, WheelRoom, WheelTaker};
use craft_theme::variant::Tone;
use egui::layers::ShapeIdx;
use egui::{Context, CornerRadius, Id, Pos2, Rect, Shape, Ui, UiBuilder, Vec2};
use std::any::Any;
use std::sync::Arc;

/// Whether `layout` has no wrapping, non-start row alignment, or grid measurements of its own.
fn fixed_layout_ok(body_layout: &layout::BodyLayout) -> bool {
    matches!(body_layout, layout::BodyLayout::Stack | layout::BodyLayout::Row { wrap: false, align: layout::RowAlign::Start })
}

/// Persists whether a `fixed_extent` container has been measured once and whether its body layout needs
/// measuring records (`measure_sharing`, row line/shrink, content columns, first-line alignment, centered/end/spread/wrap rows, or grids).
#[derive(Clone, Copy, Default)]
struct FixedExtentProbe {
    measured: bool,
    needs_measure: bool,
    is_row: bool,
    least_height: Option<crate::contract::LeastHeight>,
    /// Minimum room along the shared axis needed by a single filling child (`0.0` when unconstrained).
    min_fill: f32,
    /// Measured `(shared_height, (centre, height))` for an unwrapped `Start` `Row` when the shortcut skips `record_line`.
    row_line: Option<(f32, Vec2)>,
}

/// The layout inputs and measured regions of a settled end-region footer.
#[derive(Clone, PartialEq)]
struct FooterFit {
    /// The labels of the column buttons that may reflow.
    labels: Vec<crate::runtime::env::Label>,
    /// The props, environment and room used to measure the body.
    key: super::size::MeasureKey,
    /// The room the mount offers before view constraints.
    room: Vec2,
    /// The window's available size.
    screen: Vec2,
    /// The container's frame size.
    frame: Vec2,
    /// The measured body, header, footer and end region.
    sizes: [Vec2; 4],
    /// The individual content measurements, including buttons narrower than the column.
    content: Vec<(Id, Vec<Vec2>)>,
    /// The inline header gap, end gap with its rule, upper rule band and stacked header space.
    spacing: [f32; 4],
    /// Whether the settled footer uses a row.
    squeezed: bool,
}

/// The height `filled` a container that fills down its room takes, raised to its `least` when its row line has a least
/// height (`ContainerProps::least_height`, with the container's frame): a column's share never cuts the container
/// below it, and its body's need counts it (in a body that scrolls along y, what is past the view scrolls). In the
/// first sweep of a sharing body's measuring run it takes no room, as every child that fills.
fn at_least_line(least: Option<f32>, ui: &Ui, place: &Env, filled: f32) -> f32 {
    match least {
        Some(least) if !layout::counting_fills(ui.ctx(), place, craft_behavior::Axis::Y) => filled.max(least),
        _ => filled,
    }
}

impl<C: Container> ShapeHooks<C> for BodyHooks<'_> {
    fn shared_looks(&mut self, scx: &StyleCx<'_>) {
        self.take_looks(super::looks::SharedLooks::of::<C::Style>(scx));
    }

    fn shape(&self) -> crate::contract::steps::ShapeKind {
        crate::contract::steps::ShapeKind::Body
    }

    #[inline(never)]
    fn regions(&self, id: Id) -> Vec<(Id, Vec2)> {
        self.region_records(id)
    }

    #[inline(never)]
    fn in_flow(&self, comp: &C) -> bool {
        in_flow(comp.props(Internal::new()))
    }

    #[inline(never)]
    fn host(&mut self, comp: &C, at: crate::contract::run::HostCx<'_>) -> Box<dyn crate::contract::run::Host> {
        self.host_in(comp.props(Internal::new()), at)
    }

    #[inline(never)]
    fn unhosted(&self, comp: &C, ctx: &Context, id: Id) {
        let props = comp.props(Internal::new());
        if matches!(props.mount, Mount::Layer(_) | Mount::FullWindow | Mount::Viewport { .. }) {
            crate::contract::overlay::forget_layer(ctx, id, props.owner.unwrap_or(id));
        }
    }

    /// A container that is an instance of its command scope sees itself in its own context's chain, so a focused
    /// container (a canvas) is the instance its chords and the commands it takes reach.
    #[inline(never)]
    fn instance_scope(&self, comp: &C) -> Option<commands::CommandScope> {
        comp.props(Internal::new()).command_scope
    }

    #[inline(never)]
    fn theme_scope(&self, comp: &C) -> Option<ThemeScope> {
        comp.props(Internal::new()).theme.clone()
    }

    #[inline(never)]
    fn fit_rank(&self, comp: &C) -> Option<u8> {
        comp.props(Internal::new()).fit_rank
    }

    #[inline(never)]
    fn memory_owner(&self, comp: &C) -> Option<Id> {
        comp.props(Internal::new()).owner
    }

    #[inline(never)]
    fn dismissed(&mut self, comp: &mut C, cx: &mut Cx<'_, C>, why: CloseReason) {
        self.dismissed_in(&mut PassOf { comp, cx }, why);
    }

    /// The scope of a layer, full-window or viewport mount is the host's (one scope per layer, from `Overlay.focus`;
    /// a full-window mount's overlay carries `props.focus`); `Inline` and `Pane` containers push `props.focus`.
    #[inline(never)]
    fn focus(&self, comp: &C) -> Option<FocusPolicy> {
        let props = comp.props(Internal::new());
        if matches!(props.mount, Mount::Layer(_) | Mount::Viewport { .. }) {
            debug_assert!(
                props.focus == FocusPolicy::NONE,
                "a layer or viewport mount takes its focus scope from `Overlay.focus`, not `ContainerProps.focus`"
            );
            return None;
        }
        if matches!(props.mount, Mount::FullWindow) {
            return None;
        }
        (props.focus != FocusPolicy::NONE).then_some(props.focus)
    }

    #[inline(never)]
    fn arena(&self, comp: &C) -> bool {
        comp.props(Internal::new()).arena
    }

    #[inline(never)]
    fn expanded(&self, comp: &C) -> Option<bool> {
        comp.props(Internal::new()).collapse.map(|_| self.open)
    }

    #[inline(never)]
    fn roving(&self, comp: &C) -> Option<Roving> {
        comp.props(Internal::new()).roving.as_deref().copied()
    }

    #[inline(never)]
    fn key_role(&self, comp: &C) -> KeyRole {
        let props = comp.props(Internal::new());
        KeyRole::new()
            .reorderable(props.header.is_some_and(|header| header.band == DragBand::Reorder).then_some(ReorderKeys::Stacking))
            .document(props.scroll_owner)
    }

    #[inline(never)]
    fn position(&self, comp: &C) -> Option<SetPosition> {
        comp.props(Internal::new()).position
    }

    #[inline(never)]
    fn live(&self, comp: &C) -> Option<Politeness> {
        comp.props(Internal::new()).live
    }

    #[inline(never)]
    fn scrolls(&self, comp: &C) -> (bool, bool) {
        scroll_of(comp.props(Internal::new())).map_or((false, false), |scroll| (scroll.vertical_on(), scroll.horizontal_on()))
    }

    #[inline(never)]
    fn read(&mut self, comp: &mut C, stage: &mut MemoryStage, id: Id, env: &Env) {
        self.read_in(comp, stage, id, env);
    }

    fn overflow(&self) -> f32 {
        self.overflow
    }

    fn asked_past(&self) -> f32 {
        self.asked_past
    }

    #[inline(never)]
    fn extent(&mut self, comp: &C, ui: &Ui, env: &Env, at: ShowAt, id: Id, scx: &StyleCx<'_>) -> Vec2 {
        self.extent_in(comp.props(Internal::new()), ui, env, at, id, scx)
    }

    #[inline(never)]
    fn measured_extent(&mut self, comp: &mut C, at: &Measuring<'_, '_>, cx: &mut Cx<'_, C>) -> Vec2 {
        self.adjusted_pad = AdjustedPad::of(comp, at.scx, cx.style);
        self.measured_extent_in(&mut PassOf { comp, cx }, at)
    }

    #[inline(never)]
    fn pass_extent(&mut self, comp: &mut C, at: &Measuring<'_, '_>, style: &C::Style, shown: Option<Arc<ValueOf<C>>>) -> Vec2 {
        self.adjusted_pad = AdjustedPad::of(comp, at.scx, style);
        self.pass_extent_in(&mut MeasureOf { comp, style, shown }, at)
    }

    #[inline(never)]
    fn sized(&self, comp: &C, ui: &Ui, place: &Env, id: Id, size: Vec2) -> Vec2 {
        self.sized_in(comp.props(Internal::new()), ui, place, id, size, layout::body::weight_of(comp.common(Internal::new())))
    }

    #[inline(never)]
    fn fills_width(&self, comp: &C) -> bool {
        self.sizing(comp.props(Internal::new())).fills_width()
    }

    #[inline(never)]
    fn takes_given_width(&self, comp: &C, place: &Env) -> bool {
        self.takes_given_width_in(comp.props(Internal::new()), place)
    }

    #[inline(never)]
    fn fills_width_only(&self, comp: &C) -> bool {
        self.sizing(comp.props(Internal::new())) == Sizing::FillWidth
    }

    /// The first line this pass's measuring run found: its header's first child's, else its body's
    /// (`layout::FirstLines`).
    #[inline(never)]
    fn first_line(&self, _comp: &C, ctx: &Context, id: Id, _height: f32) -> Option<f32> {
        layout_memory::measured(ctx, sub(id, "first")).map(|found| found.took.y)
    }

    /// A container with no header whose body is an unwrapped row reports that row's line as its first line, and one
    /// labelled above its body the line of its body's first control: it sits on a row's line by that control, as a
    /// control labelled above does.
    #[inline(never)]
    fn first_is_row_line(&self, comp: &C) -> bool {
        let props = comp.props(Internal::new());
        let above = props.label.as_deref().is_some_and(|side| {
            matches!(side.layout, label::FieldLayout::Above | label::FieldLayout::Caption(_)) && side.kind != label::LabelKind::Hidden
        });
        props.header.is_none() && (above || super::size::unwrapped_row(props))
    }

    #[inline(never)]
    fn member(&self, comp: &C) -> bool {
        comp.props(Internal::new()).label.is_some()
    }

    /// The slots of the container's own parts this pass, for `PartsCx::header_slot` and `PartsCx::footer_band`.
    #[inline(never)]
    fn geometry(&mut self, comp: &C, cx: &crate::contract::MeasureCx<'_, C>, rects: (Rect, Rect), _: bool) -> Option<std::rc::Rc<dyn Any>> {
        self.geometry_in((&|| comp.header_parts(cx), &|| comp.footer_parts(cx)), (cx.ui, cx.tokens, cx.id), rects)
    }

    #[inline(never)]
    fn parts(&mut self, _comp: &mut C, rect: Rect, pcx: &mut PartsCx<'_, C>) {
        self.scroll_wheel = self.parts_in(rect, pcx);
    }

    #[inline(never)]
    fn sensed(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        if let Some((taker, reset_room)) = self.scroll_wheel.take() {
            wheel::register_scroll_body(&cx.core.ctx, taker, reset_room, self.scroll_reader, cx.core.clip);
        }
        self.reorder_keys(comp.props(Internal::new()), cx.core);
    }

    #[inline(never)]
    fn updated(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        self.updated_in(&mut PassOf { comp, cx });
    }

    /// The body step. The children of the header, the body, the end region and the footer run inside their own step
    /// functions; between them this frame holds only the `BodyPlan` the regions share.
    #[inline(never)]
    fn content(&mut self, comp: &mut C, ui: &mut Ui, env: &Env, cx: &mut Cx<'_, C>, values: &AppValues) {
        self.content_in(&mut PassOf { comp, cx }, ui, env, values);
    }

    #[inline(never)]
    fn settle(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        self.settle_in(&mut PassOf { comp, cx });
    }

    #[inline(never)]
    fn record(&mut self, stage: &mut MemoryStage, ctx: &Context, id: Id) {
        self.record_in(stage, ctx, id);
    }
}

/// Whether a container with `props` takes its place in the flow: not a layer, a full-window or a viewport mount.
fn in_flow(props: &ContainerProps) -> bool {
    !matches!(props.mount, Mount::Layer(_) | Mount::FullWindow | Mount::Viewport { .. })
}

/// Notes for `overlay::end_popups` the open state the owner of the running container `id` holds, before a queued close
/// changes it.
fn note_owner_open(ctx: &Context, props: &ContainerProps, id: Id, open: bool) {
    if overlay_of(props).is_some() {
        crate::runtime::overlay::note_popup_run_open(ctx, id, open);
    }
}

/// The bodies of the shape hooks: they take the container and its contexts as trait objects, so they are compiled
/// once for every container type.
impl BodyHooks<'_> {
    /// What the regions took this run, by id, for `ShapeHooks::regions`.
    fn region_records(&self, id: Id) -> Vec<(Id, Vec2)> {
        // A non-scrolling `Stack` that takes its room (`takes_room`) skips body-size comparison with `Sizing::Fill`, or
        // with `Sizing::FillWidth` when its header is not inline. Rows, grids, other content-sized bodies, animated
        // collapses, children that fill a share, and bodies in unbounded flows still compare their measured body sizes.
        let inline = self.props.header.is_some_and(|header| header.inline);
        let skips = matches!(self.props.layout, layout::BodyLayout::Stack)
            && (self.sizing(&self.props) == Sizing::Fill || (self.sizing(&self.props) == Sizing::FillWidth && !inline))
            && !self.props.collapse.is_some_and(|collapse| collapse.animated)
            && !self.content_capped
            && !self.flow_unbounded
            && !self.fills_share;
        let body_fixed = self.takes_room && scroll_of(&self.props).is_none() && skips;
        [
            ("body", self.body_size.filter(|_| !body_fixed)),
            ("header", self.header_size),
            ("footer", self.footer_size),
            ("end", self.end_size),
            ("controls", self.controls_size),
            ("extent", self.extent),
        ]
        .into_iter()
        .filter_map(|(key, took)| took.map(|took| (sub(id, key), took)))
        .collect()
    }

    /// Resolves whether the container's viewport mount shows in its own OS window this pass: a fallback layer, or any
    /// non-viewport mount, keeps its body inset.
    pub(super) fn resolve_own_window(&mut self, props: &ContainerProps, ctx: &Context, id: Id) {
        self.own_window = matches!(&props.mount, Mount::Viewport { spec, .. } if windows::mount_window(ctx, id, spec.as_ref()));
    }

    /// The effective body inset: `props.body_inset`, clamped at zero, except that a viewport mount shown in its own OS
    /// window keeps none (the app draws its title bar in the body there).
    pub(super) fn body_inset(&self, props: &ContainerProps) -> f32 {
        if self.own_window { 0.0 } else { props.body_inset.max(0.0) }
    }

    /// `body` with its frame added on both axes when it is positive, as `Regions` insets it.
    pub(super) fn framed_body_size(&self, props: &ContainerProps, body: Vec2) -> Vec2 {
        if body.x > 0.0 && body.y > 0.0 { body + Vec2::splat(2.0 * self.body_inset(props)) } else { body }
    }

    fn host_in(&mut self, props: &ContainerProps, at: crate::contract::run::HostCx<'_>) -> Box<dyn crate::contract::run::Host> {
        let moving = overlay_of(props).filter(|overlay| overlay.movable).and_then(|_| self.mode.running_move(at.ui.ctx(), at.id));
        // A closed layer is placed nowhere: the pass that opens it runs the view it is in.
        if self.open {
            note_panel_read(at.ui.ctx(), props);
        }
        let resolved = on_panel_of(props, at.ui.ctx(), at.env);
        let props = resolved.as_deref().unwrap_or(props);
        self.resolve_own_window(props, at.ui.ctx(), at.id);
        let sized = self.body_sized(props, at.size);
        let mounted = crate::contract::mount::host(sized.as_ref().unwrap_or(props), &at, self.open, at.label, moving);
        if let Some(why) = self.ended {
            return crate::contract::mount::ended(why);
        }
        if mounted.exiting {
            self.exiting = true;
            self.open = true;
        }
        mounted.host
    }

    /// `props` with the default body size of its layer (`Overlay::body_size`) made the layer's default size: the
    /// regions this pass measured, laid around that body, and what `measured` (the container's size) holds past the
    /// regions it measured, its padding. `None` for a layer with no default body size or a default size of its own.
    fn body_sized(&self, props: &ContainerProps, measured: Vec2) -> Option<ContainerProps> {
        let body = overlay_of(props).filter(|overlay| overlay.size.is_none()).and_then(|overlay| overlay.body_size)?;
        let (header, footer, end) = (self.measured_header.unwrap_or(Vec2::ZERO), self.measured_footer, self.measured_end.unwrap_or(Vec2::ZERO));
        let took = self.regions_size(props, self.measured_body.unwrap_or(Vec2::ZERO), header, footer, end);
        let size = self.regions_size(props, body, header, footer, end) + (measured - took).max(Vec2::ZERO);
        let mut sized = props.clone();
        match &mut sized.mount {
            Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } => overlay.size = Some(size),
            _ => return None,
        }
        Some(sized)
    }

    fn dismissed_in(&mut self, pass: &mut dyn ContainerPass<'_>, why: CloseReason) {
        self.close = true;
        self.open = false;
        let (comp, core) = pass.split();
        comp.report_closed(why);
        crate::contract::overlay::note_layer_closed(&core.ctx, core.id, why);
        self.write_open(pass);
    }

    fn read_in(&mut self, comp: &mut dyn ContainerView, stage: &mut MemoryStage, id: Id, env: &Env) {
        let quiet = self.read_before_open(stage, id, env);
        self.open_bound = comp.open_binding().is_some();
        let props = Arc::clone(&self.props);
        self.open = open_now(comp, stage, id, &props);
        let ctx = stage.ctx().clone();
        self.resolve_own_window(&props, &ctx, id);
        note_owner_open(&ctx, &props, id, self.open);
        let ended = crate::runtime::overlay::close_ends(&ctx, id);
        self.read_close(&ctx, id, quiet);
        // The caller's scroll offset: the position it holds, the default when it is mixed or unset.
        let bound_scroll = comp.scroll_binding().map(|bind| match bind.get() {
            Some(Mixed::Same(pos)) => pos,
            _ => ScrollPos::default(),
        });
        self.read_after_open(stage, id, env, quiet, bound_scroll);
        // Nothing measures or shows the content in this run. A run that takes the close writes it (`host_in`).
        if ended && self.open {
            self.open = false;
            self.ended = self.reason.filter(|_| !quiet);
        }
    }

    fn extent_in(&mut self, props: &ContainerProps, ui: &Ui, env: &Env, at: ShowAt, id: Id, scx: &StyleCx<'_>) -> Vec2 {
        let resolved = on_panel_of(props, ui.ctx(), env);
        let props = resolved.as_deref().unwrap_or(props);
        self.resolve_own_window(props, ui.ctx(), id);
        self.room = self.mount_room(props, (ui, env), id, at, scx.tokens);
        self.given = self.given_axes(props, env, at, None);
        self.fixed_height = self.fixed_height(props, at);
        self.scroll_room = self.passes_scroll_room(props, (ui, env), at);
        self.least_width = self.least_width_of((ui.ctx(), id), props, env, scx.tokens);
        self.passes = self.passes_width(props, env, at);
        self.framed = self.framed(props, at);
        self.held = self.held(props, env);
        self.across = self.held && matches!(env.column, Some(ColumnSweep::Column(..)));
        self.lay_across_cell(self.held_cell(props, (ui, env), at, id));
        self.in_column = label::in_column(ui, env);
        self.egui_cell = env.egui_cell;
        self.content_capped = self.capped(props, env, at);
        self.given.1 |= self.given_room(props, env, at, ui.ctx(), id);
        // `props` are as the component gave them; the header's rule is as the container's look leaves it in `self.props`.
        self.header_room = header_room_of(&self.props, self.container_look(), self.pads(props, scx.tokens).y);
        let frame = self.frame_size(props, scx.tokens, top_band(props, ui.ctx(), id, scx.tokens));
        self.fit_header_room(props, frame.y, scx.tokens);
        let measured = self.measured_body.map(|body| Vec2::new(body.x, self.body_height())).unwrap_or(Vec2::ZERO);
        let body = self.shown_body(measured);
        let room = self.width_inside() - 2.0 * self.pads(props, scx.tokens).x;
        // A role-wide body is as wide as its room; one the row narrows, in the row's least measure, is what its content
        // took there (its room is unbounded).
        let narrows_least = self.sizing(props).role_width_narrows() && env.least;
        let width = match (self.sizing(props).role_width().filter(|_| !narrows_least), self.measured_body) {
            (Some(_), _) => room.max(0.0),
            (None, Some(_)) => self.shared_width(room, props),
            (None, None) => 0.0,
        };
        self.overflow = self.wanted_width(props).map_or(0.0, |wanted| (wanted - room.max(0.0)).max(0.0));
        self.note_asked((ui.ctx(), id), frame);
        let (header, end) = (self.measured_header.unwrap_or(Vec2::ZERO), self.measured_end.unwrap_or(Vec2::ZERO));
        let height = self.regions_size(props, body, header, self.measured_footer, end).y;
        Vec2::new(width, height) + frame
    }

    /// The regions run once in an invisible sizing pass over the room, as `content` runs them, and the container takes
    /// what they took: nothing an earlier pass recorded counts. Along an axis the body scrolls on it takes at most
    /// the room. What the regions took is recorded for the rest of the pass; a record this pass already holds serves
    /// instead when the room still allows it (`reusable`).
    fn measured_extent_in(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>) -> Vec2 {
        let mount_props = Arc::clone(&self.props);
        self.resolve_own_window(&mount_props, at.ui.ctx(), pass.core().id);
        self.footer_band = pass.footer_parts(at.ui, at.env).max(0.0);
        // `ShowContainer::measure_in` measures with hooks no `read` step ran.
        self.read_thickness(&at.env.tokens);
        // A layer measures under its opener's env and runs in its own, which flows in the layer's direction
        // (`Scoped::layer_direction`): its measuring run lays out in that direction too.
        let layer_env = matches!(self.props.mount, Mount::Layer(_) | Mount::Viewport { .. } | Mount::FullWindow)
            .then(|| at.env.derive(|scoped| scoped.direction = scoped.layer_direction()));
        let at = &Measuring { env: layer_env.as_ref().unwrap_or(at.env), command: at.command.clone(), ..*at };
        let scrolled_share = match self.measure_room(pass, at) {
            Ok(scrolled_share) => scrolled_share,
            Err(extent) => return extent,
        };
        let (ctx, id, props) = (at.ui.ctx().clone(), pass.core().id, Arc::clone(&self.props));
        let fills_cell = at.width.is_none() && self.fills_cell(&props, (&ctx, at.place), at.at);
        let settled = fills_cell.then(|| layout::settled_cell_width(at.ui, at.place)).flatten();
        let took = match settled {
            Some(width) => match self.measure_in_cell(pass, at, scrolled_share, width) {
                Ok(took) => took,
                Err(extent) => return extent,
            },
            None => self.measure_regions(pass, at, scrolled_share),
        };
        // What a layer holds is not in the body that opens it.
        let inline = matches!((at.at, &props.mount), (ShowAt::Flow, Mount::Inline));
        if inline && crate::runtime::measure::active(&ctx) && layout::holds_collection(&ctx, sub(id, "layout")) {
            let widths = self.cell_widths(at, id, took);
            if fills_cell {
                let given = Some(self.room.x).filter(|width| self.given.0 && width.is_finite());
                layout::keep_cell_width(&ctx, id, self.cell.or(given));
            }
            let narrow = widths.min == f32::NEG_INFINITY && self.sizing(&props).fills_width() && props.most_width.is_none();
            let widths = if fills_cell || narrow { widths } else { egui::Rangef::NOTHING };
            layout::report_view_held_cell(&ctx, at.place, widths);
        }
        took
    }

    /// The measuring run in a grid's sweep at its settled widths, for a container that fills a column `width` wide: one
    /// that holds a collection and measured at another width measures again across the column.
    // Kept out of `measured_extent_in`, whose frame is on the stack of every body.
    #[inline(never)]
    fn measure_in_cell(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>, scrolled_share: bool, width: f32) -> Result<Vec2, Vec2> {
        let (ctx, id) = (at.ui.ctx().clone(), pass.core().id);
        let ((took, _), kept) = crate::contract::draft(
            &ctx,
            || {
                let took = self.measure_regions(pass, at, scrolled_share);
                let again = layout::holds_collection(&ctx, sub(id, "layout")) && {
                    let widths = self.cell_widths(at, id, took);
                    widths.min == f32::NEG_INFINITY || layout::width_differs(widths, width)
                };
                (took, again)
            },
            |(_, again)| !again,
        );
        if kept {
            return Ok(took);
        }
        // A container sized from its content and wider than its column keeps its own width: its header can be wider than
        // the column. One given its width takes the column's.
        let width = if self.given.0 { width } else { width.max(took.x) };
        let scrolled_share = self.measure_room(pass, at)?;
        self.lay_across_cell(Some(width));
        Ok(self.measure_regions(pass, at, scrolled_share))
    }

    /// The widths a container that fills a grid column and `took` its measured size tells the grid: the width it laid its
    /// body out across where it is given one, else the width its content asks for. A narrow collection asks the grid to
    /// sweep again even when the container took the column's width.
    fn cell_widths(&self, at: &Measuring<'_, '_>, id: Id, took: Vec2) -> egui::Rangef {
        if (self.given.0 || self.cell.is_some()) && self.room.x.is_finite() {
            return egui::Rangef::new(self.room.x, self.room.x);
        }
        let ctx = at.ui.ctx();
        let pad = 2.0 * self.pads(&self.props, at.scx.tokens).x;
        let narrow = layout::holds_narrow_collection(ctx, sub(id, "layout"))
            || layout_memory::measured(ctx, id)
                .is_some_and(|body| layout::width_differs(egui::Rangef { min: body.took.x + pad, ..egui::Rangef::NOTHING }, took.x));
        egui::Rangef { min: if narrow { f32::NEG_INFINITY } else { took.x }, max: f32::NEG_INFINITY }
    }

    /// The width the container lays its content out across in a grid column in a real run, when its measure did: the
    /// column's, or the wider one it measured at.
    fn held_cell(&self, props: &ContainerProps, (ui, place): (&Ui, &Env), at: ShowAt, id: Id) -> Option<f32> {
        let (measured, column) = self.fills_cell(props, (ui.ctx(), place), at).then(|| layout::held_cell_width(ui, place, id)).flatten()?;
        Some(measured.max(column))
    }

    /// The measuring run of the regions in the room `measure_room` set, or a record that serves it.
    fn measure_regions(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>, scrolled_share: bool) -> Vec2 {
        let plan = self.measure_plan(at, pass.core().id, scrolled_share);
        let (vertical, pad) = (plan.vertical, plan.pad);
        let took = match plan.reused {
            Some(reused) => self.take_reused(&plan, reused),
            // A share of a scrolling view is laid out as given, so the children that fill share it as the real run
            // shows them; content taller than the share (the children that fill at their least) takes its height and
            // the view scrolls.
            None if plan.scrolled_share => self.measure_run(pass, at, &plan.key, None),
            // A capped body takes its content height while that fits its room. Taller, the run is taken back and the body
            // is laid out as given the room, at the footer and header this run measured, so the children that fill share
            // it; its record of the content height lets later runs of the pass and kept transcripts lay it out the same.
            None if self.capped(&self.props, at.env, at.at) => self.measure_capped(pass, at, &plan),
            None if self.footed() => self.measure_footed(pass, at, &plan, false),
            None if self.footed_ranks() => self.measure_footed(pass, at, &plan, true),
            None => self.measure_run(pass, at, &plan.key, None),
        };
        self.measured_took((at.ui.ctx(), pass.core().id), took, pad, vertical)
    }

    /// A real pass places the container by what its measuring run in this pass found: the record a measuring run of
    /// an enclosing container left when the room still allows it, else a measuring run of its own now. A closed
    /// layer that no longer shows runs none.
    fn pass_extent_in(&mut self, comp: &mut dyn ContainerMeasure, at: &Measuring<'_, '_>) -> Vec2 {
        let props = Arc::clone(&self.props);
        let (ctx, id) = (at.ui.ctx().clone(), at.resolved.id);
        let layer = matches!(props.mount, Mount::Layer(_) | Mount::FullWindow | Mount::Viewport { .. });
        let fading = layer && !self.open && crate::runtime::motion::layer_fading(&ctx, sub(id, "presence"));
        self.shown_closed = fading;
        self.takes_room = false;
        self.flow_unbounded = false;
        self.fixed_shortcut = false;
        if props.fixed_extent
            && !layer
            && self.open
            && props.header.is_none()
            && props.footer.is_none()
            && props.end.is_none()
            && props.label.is_none()
            && !props.label_column
            && scroll_of(&props).is_none()
            && fixed_layout_ok(&props.layout)
            && !matches!(props.mount, Mount::Pane(crate::contract::ShellPane { content_extent: true, .. }))
            && !at.place.content_column
            && at.place.first_line.is_none()
            && !(matches!(props.layout, layout::BodyLayout::Row { .. }) && at.place.row_line.is_some())
        {
            let probe = MemoryStage::peek_session::<FixedExtentProbe>(&ctx, sub(id, "fixed_probe"));
            let is_row = matches!(props.layout, layout::BodyLayout::Row { .. });
            if probe.measured && !probe.needs_measure && probe.is_row == is_row && probe.least_height == props.least_height {
                let room = match &props.mount {
                    Mount::Pane(crate::contract::ShellPane { at: Some(rect), .. }) => rect.size(),
                    _ => self.mount_room(&props, (at.ui, at.place), id, at.at, at.scx.tokens),
                };
                let inline = matches!((at.at, &props.mount), (ShowAt::Flow, Mount::Inline));
                let given = self.given_axes(&props, at.place, at.at, None);
                let shared_axis = inline
                    && [(craft_behavior::Axis::X, given.0), (craft_behavior::Axis::Y, given.1)]
                        .into_iter()
                        .any(|(axis, is_given)| is_given && crate::layout::fill_share(at.place, axis).is_some());
                if given == (true, true) && !shared_axis && room.x.is_finite() && room.y.is_finite() {
                    let (prev_room, prev_given, prev_fixed_height) = (self.room, self.given, self.fixed_height);
                    self.room = room;
                    self.given = given;
                    self.fixed_height = self.fixed_height(&props, at.at);
                    let pad = self.frame_size(&props, at.scx.tokens, top_band(&props, &ctx, id, at.scx.tokens));
                    let body_room = (room - pad).max(Vec2::ZERO);
                    let fill_room = match &props.layout {
                        layout::BodyLayout::Stack => body_room.y,
                        layout::BodyLayout::Row { .. } => body_room.x,
                        _ => f32::INFINITY,
                    };
                    let line_ok = match &props.layout {
                        layout::BodyLayout::Row { wrap: false, align: layout::RowAlign::Start } => {
                            probe.row_line.is_some_and(|(shared, _)| (body_room.y - shared).abs() <= 0.5)
                        }
                        _ => true,
                    };
                    if line_ok && (probe.min_fill <= 0.0 || fill_room >= probe.min_fill) {
                        if matches!(props.layout, layout::BodyLayout::Row { wrap: false, align: layout::RowAlign::Start })
                            && let Some((shared, took)) = probe.row_line
                        {
                            layout_memory::emit_record(
                                &ctx,
                                sub(sub(id, "layout"), "line"),
                                layout_memory::Measured::new(Vec2::new(0.0, shared), took),
                            );
                        }
                        self.takes_room = true;
                        self.fixed_shortcut = true;
                        self.measured_body = Some(body_room);
                        return self.extent_in(comp.view().container_props(), at.ui, at.place, at.at, id, at.scx);
                    }
                    (self.room, self.given, self.fixed_height) = (prev_room, prev_given, prev_fixed_height);
                }
            }
        }
        let fit_id = sub(id, "footer fit");
        let reflow = footer_in_end(&props) && comp.view().reflow_labels().is_some();
        let mut cached = if reflow { MemoryStage::peek::<Option<FooterFit>>(&ctx, fit_id) } else { None };
        self.squeezed = cached.as_ref().is_some_and(|fit| fit.squeezed);
        let mut column = Vec2::ZERO;
        let mut settled = false;
        let mut fit = None;
        let mut window = None;
        loop {
            let mut run = || {
                let squeezed = self.squeezed;
                if !layer || self.open || fading {
                    // The measuring run starts from what this run's `read` found: the measuring run of a sizing parent reads
                    // the same state.
                    let mut stage = MemoryStage::open_peek(&ctx, id);
                    let mut fresh = self.measuring_hooks(fading);
                    fresh.squeezed = squeezed;
                    let extent = comp.measuring_run(&mut fresh, at, &mut stage);
                    let (takes_room, flow_unbounded, band) = (fresh.takes_room, fresh.flow_unbounded, fresh.footer_band);
                    drop(fresh);
                    self.takes_room = takes_room;
                    self.flow_unbounded = flow_unbounded;
                    // The real run places the regions by the band the measuring run kept.
                    self.footer_band = band;
                    window = Some(extent);
                }
                layout_memory::with_measured(&ctx, |read| {
                    self.fills_share = read(sub(sub(id, "layout"), "share")).is_some_and(|found| found.took.y >= 1.0);
                    let took = |key: Id| read(key).map(|measured| measured.took);
                    // The real run decides the scroll from the content this pass measured: whether it overflows (the wheel, the
                    // bars, the strips) and how far it scrolls.
                    if let Some(extent) = took(sub(id, "extent")).filter(|_| scroll_of(&props).is_some()) {
                        self.last_extent = (extent.x, extent.y);
                    }
                    self.measured_body = took(id);
                    self.measured_header = props.header.and_then(|_| took(sub(id, "header")));
                    self.measured_footer = props.footer.as_ref().and_then(|_| took(sub(id, "footer"))).unwrap_or(Vec2::ZERO);
                    self.measured_end = props.end.as_ref().and_then(|_| took(sub(id, "end")));
                    self.measured_controls = took(sub(id, "controls"));
                });
                let extent = self.extent_in(comp.view().container_props(), at.ui, at.place, at.at, id, at.scx);
                let frame = self.frame_size(&props, at.scx.tokens, top_band(&props, &ctx, id, at.scx.tokens));
                // The fit keys on the labels the container was given and on those its footer last showed
                // (`BodyCx::shown_footer_labels`), since its host may change them in the footer step.
                fit = comp.view().reflow_labels().filter(|_| reflow).map(|labels| FooterFit {
                    labels: {
                        let shown = MemoryStage::peek::<Vec<Label>>(&ctx, sub(id, "footer labels"));
                        if shown == labels { labels } else { labels.into_iter().chain(shown).collect() }
                    },
                    key: self.measure_key(at.env, at.width, &ctx, id),
                    room: self.room,
                    screen: ctx.content_rect().size(),
                    frame,
                    sizes: [
                        self.measured_body.unwrap_or(Vec2::ZERO),
                        self.measured_header.unwrap_or(Vec2::ZERO),
                        self.measured_footer,
                        self.measured_end.unwrap_or(Vec2::ZERO),
                    ],
                    content: layout_memory::content_measurements(&ctx, id),
                    spacing: [
                        self.region_gap,
                        self.end_gap + self.rules.end,
                        self.rules.above_band(),
                        self.header_space(self.measured_header.map_or(0.0, |header| header.y)),
                    ],
                    squeezed,
                });
                if let Some(cached) = cached.take() {
                    if fit.as_ref() == Some(&cached) {
                        return (extent, true);
                    }
                    if squeezed {
                        self.squeezed = false;
                        return (extent, false);
                    }
                }
                if !reflow || settled || layer && !self.open && !fading {
                    return (extent, true);
                }
                if !squeezed {
                    column = self.measured_footer;
                }
                self.decide_squeezed(&ctx, &props, frame, column, squeezed.then_some(self.measured_footer));
                if self.squeezed == squeezed {
                    return (extent, true);
                }
                settled = squeezed;
                (extent, false)
            };
            let ((extent, done), _) = if reflow { crate::contract::draft(&ctx, run, |(_, done)| *done) } else { (run(), true) };
            if done {
                if reflow {
                    let mut stage = MemoryStage::open_after(&ctx, fit_id, id);
                    *stage.shown::<Option<FooterFit>>(fit_id) = fit;
                    stage.write_back();
                }
                // A window sized by its content takes the whole container as the measuring run sized it, recorded before
                // the host opens or keeps the window in this pass. The regions' sizes in the window would not serve: the
                // container fills the window there, so a size taken from them follows the window's own.
                if let Some(window) = window.filter(|_| self.window_from_content) {
                    let whole = crate::contract::steps::padded(comp.style(), window, at.resolved);
                    crate::contract::steps::record_window_size(&ctx, id, whole);
                }
                return extent;
            }
        }
    }

    fn sized_in(&self, props: &ContainerProps, ui: &Ui, place: &Env, id: Id, size: Vec2, weight: f32) -> Vec2 {
        match self.sizing(props) {
            Sizing::Fill => {
                use craft_behavior::Axis;
                // The available rect, not at least it: a fill child that took the whole room in an earlier pass (a
                // content-sized layer offers its whole room before the footer is known) must not keep its remembered
                // size once the room is less.
                let room = crate::layout::flow_room(ui, place);
                let (x, y) = (
                    crate::layout::fill_size(ui, place, id, Axis::X, size.x, room.x, self.given.0, weight),
                    crate::layout::fill_size(ui, place, id, Axis::Y, size.y, room.y, self.given.1, weight),
                );
                Vec2::new(self.cell.unwrap_or(x), at_least_line(self.least_line(props, place), ui, place, y))
            }
            Sizing::FillWidth => {
                let room = crate::layout::flow_fill_room(ui, place).x;
                // A fill-width child held in a content column is not given the width (it never sets the column's
                // width) but shows across the column. It widens to the column it is held in, never past it, and only
                // where it is shown: its measure never sets the column's width.
                let held = !self.given.0 && self.held(props, place);
                let room = if held { room.min(crate::layout::flow_room(ui, place).x) } else { room };
                // Given the height of the row line it sits on, it fills that line (`given_axes`).
                let height = if self.given.1 {
                    crate::layout::fill_size(ui, place, id, craft_behavior::Axis::Y, size.y, crate::layout::flow_room(ui, place).y, true, weight)
                } else {
                    size.y
                };
                let width = crate::layout::fill_size(ui, place, id, craft_behavior::Axis::X, size.x, room, self.given.0 || held, weight);
                Vec2::new(self.cell.unwrap_or(width), height)
            }
            // Its content's width, and the height as `Fill` takes it.
            Sizing::FillHeight => {
                let room = crate::layout::flow_room(ui, place);
                let height = crate::layout::fill_size(ui, place, id, craft_behavior::Axis::Y, size.y, room.y, self.given.1, weight);
                Vec2::new(size.x, at_least_line(self.least_line(props, place), ui, place, height))
            }
            Sizing::Content if super::size::submenu_in_vertical_slot(props, ui.ctx(), id) => size.min(ui.available_size()),
            Sizing::Content => size,
            // The role's width, and the height as `Fill` takes it.
            Sizing::RoleWidth(role) => {
                let room = crate::layout::flow_room(ui, place);
                let height = crate::layout::fill_size(ui, place, id, craft_behavior::Axis::Y, size.y, room.y, self.given.1, weight);
                Vec2::new(least_of(&place.tokens, Some(role)), height)
            }
            // The width its room gave it (the role's, capped by the row's shrink step), or in the row's least measure
            // what its content took, never more than the role's; and the height as `Fill` takes it.
            Sizing::RoleWidthAtMost(role) => {
                let room = crate::layout::flow_room(ui, place);
                let height = crate::layout::fill_size(ui, place, id, craft_behavior::Axis::Y, size.y, room.y, self.given.1, weight);
                let width = if place.least { size.x } else { self.room.x };
                Vec2::new(width.min(least_of(&place.tokens, Some(role))), height)
            }
        }
    }

    /// The slots of the container's own parts this pass, for `PartsCx::header_slot` and `PartsCx::footer_band`.
    /// `header_parts` and `footer_parts` ask the container for the room they take; `(ui, tokens, id)` are the measuring
    /// context's.
    fn geometry_in(
        &mut self,
        (header_parts, footer_parts): (&dyn Fn() -> crate::contract::HeaderParts, &dyn Fn() -> f32),
        (ui, tokens, id): (&Ui, &crate::style::UiTokens, Id),
        (rect, content): (Rect, Rect),
    ) -> Option<std::rc::Rc<dyn Any>> {
        let props = Arc::clone(&self.props);
        self.footer_band = layout_memory::boundary(ui.ctx(), true, footer_parts).max(0.0);
        let header = props.header.map(|header| (header, layout_memory::boundary(ui.ctx(), true, header_parts)));
        let header = header.filter(|(_, parts)| *parts != crate::contract::HeaderParts::NONE);
        if header.is_none() && self.footer_band <= 0.0 {
            return None;
        }
        let pad = self.pads(&props, tokens);
        let band = top_band(&props, ui.ctx(), id, tokens);
        let inner = self.inner_rect(&props, tokens, content, band);
        let room = self.room_size(&props, ui.ctx(), id, (rect, content, inner));
        let inner = self.fit_regions_to_room(inner, room);
        let regions = self.regions(&props, inner, pad, room, self.measured_sizes(), !ui.is_sizing_pass()).below(&props, content.min.y, band);
        let mut slots = header.map_or_else(PartSlots::default, |(_, parts)| {
            self.header_line(regions.header, self.header_inset(&props, tokens), parts, self.frame_rtl).1
        });
        slots.footer = (self.footer_band > 0.0).then_some(regions.parts_footer);
        Some(std::rc::Rc::new(slots))
    }

    fn parts_in(&mut self, rect: Rect, pcx: &mut dyn BodyParts<'_>) -> Option<(WheelTaker<Id>, WheelRoom)> {
        let props = Arc::clone(&self.props);
        let here = pcx.at();
        let ctx = here.ui.ctx().clone();
        let rtl = here.flow.is_rtl();
        let tokens = here.tokens;
        let pad = self.pads(&props, tokens);
        let band = top_band(&props, &ctx, here.id, tokens);
        let inner = self.inner_rect(&props, tokens, here.content_rect, band);
        let room = self.room_size(&props, &ctx, here.id, (rect, here.content_rect, inner));
        let inner = self.fit_regions_to_room(inner, room);
        let regions =
            self.regions(&props, inner, pad, room, self.measured_sizes(), !here.ui.is_sizing_pass()).below(&props, here.content_rect.min.y, band);
        let mut scroll_wheel = None;
        let scroll = scroll_of(&props);
        if self.open && scroll.is_some() {
            // The bars, the strips and the range are those of the control the label step leaves the body, as they are
            // painted; the wheel scrolls it from over its label too.
            let at = self.control_ahead(&props, &here, regions.body, room.x);
            self.view = Some(at);
            let view = scroll.map_or(at, |scroll| self.seen_view(scroll, at));
            if let Some(scroll) = scroll {
                self.clamp_offset(scroll, view.size());
            }
            for (bar, span) in self.scroll_geometry(&props, at, tokens) {
                pcx.scroll_bar(bar.key, bar.track, bar.axis, span, self.scroll_look().floating.min_thumb);
            }
            if let Some((back, forward)) = scroll.and_then(|scroll| self.strips(scroll, at)) {
                for (strip, rect) in [(STRIP_BACK, back), (STRIP_FORWARD, forward)] {
                    if rect.is_positive() {
                        pcx.part(strip, rect).pointer_only("The arrow keys, Page Up and Page Down and the wheel scroll the rows");
                    }
                }
            }
            if let Some(scroll) = scroll {
                let notch = scroll.notch.wheel(tokens.tokens().typography.body.line_height);
                // A region takes an axis only while its content overflows there, and hands the wheel on at its ends.
                let max = self.max_offset(view.size());
                let (vertical, horizontal) = (scroll.vertical_on() && max.y > 0.0, scroll.horizontal_on() && max.x > 0.0);
                if vertical || horizontal {
                    let reset_extent = Vec2::new(max.x as f32, max.y as f32);
                    let reset_positive = if rtl { Vec2::new(reset_extent.x, 0.0) } else { Vec2::ZERO };
                    scroll_wheel = Some((
                        WheelTaker::new(here.id, regions.body)
                            .vertical(vertical)
                            .horizontal(horizontal)
                            .scrolls(true)
                            .gated(here.scope.wheel == crate::runtime::env::WheelScope::Gated)
                            .notch(notch)
                            .room(self.wheel_room(max, rtl)),
                        WheelRoom::new(reset_positive, reset_extent - reset_positive),
                    ));
                }
            }
        }
        self.nudge = gap_of(tokens, Gap::Row);
        // The reorder band lies under the header's own parts and children: its default priority loses to theirs, so
        // their buttons keep their clicks.
        if props.header.is_some_and(|header| header.band == DragBand::Reorder) && regions.header.height() > 0.0 {
            pcx.part(REORDER_BAND, regions.header)
                .sense(craft_behavior::Sense::DRAG)
                .cursor(CursorIcon::Grab)
                .drag_cursor(CursorIcon::Grabbing)
                .pointer_only("Cmd+] and Cmd+[ move the section, with Shift to the ends");
        }
        Self::move_parts(&props, &regions, rect, self.mode.held(), pcx);
        self.pane_grip = Self::pane_grip(&props, rect, pcx);
        scroll_wheel
    }

    fn updated_in(&mut self, pass: &mut dyn ContainerPass<'_>) {
        let style_min = pass.style_min();
        let (comp, core) = pass.split();
        let surface = comp.senses().contains(craft_behavior::Sense::SURFACE);
        self.updated_core(comp.container_props(), surface, style_min, core);
        // The body moves and resizes the layer in screen space; the caller places it in its parent's layer space.
        let from_screen = crate::runtime::overlay::parent_space(&core.ctx, core.id).inverse();
        for mut change in std::mem::take(&mut self.reports) {
            change.rect = from_screen * change.rect;
            comp.report_placement(&change);
        }
    }

    fn content_in<'a>(&mut self, pass: &mut dyn ContainerPass<'a>, ui: &mut Ui, env: &Env, values: &AppValues) {
        let props = Arc::clone(&self.props);
        // The band of the container's own footer parts is reserved before any region is placed.
        self.footer_band = pass.footer_parts(ui, env).max(0.0);
        let mut plan = self.plan_content(&props, ui, env, pass, values);
        // B1 header
        if props.header.is_some() {
            self.header_step(pass, ui, env, &mut plan);
        }
        self.line_step(&mut plan);
        // The body is measured in the line the real run gives it: what the header and the end region leave. The
        // measuring run places it once both have measured, so its end region runs first (its content never depends
        // on the body); the real run places it from what they took and keeps reading order.
        if !plan.real && plan.is_open && props.end.is_some() {
            self.end_step(pass, ui, &mut plan);
        }
        // A footer the body places is measured before the body, as the end region is.
        if footer_in_body(&props) {
            self.footer_slot_step(pass, ui, &mut plan);
        }
        // B2 label: the control gets the rect the label leaves; the label column adds to the container's extent. The
        // lead slot before the label runs first, outside the label's scope.
        self.body_region(&mut plan);
        self.lead_step(pass, ui, env, &mut plan);
        self.label_step(ui, env, pass.core(), &mut plan);
        // B3 body, if open, under the body env; the gate is read after the header changed it.
        if plan.is_open {
            let fits_end = !plan.real && self.end_fit.is_none() && props.end.is_some_and(|end| end.fit);
            if fits_end {
                layout::ask_shortfall(&plan.ctx, plan.layout_id);
            }
            let (comp, core) = pass.split();
            self.body_step(comp, ui, env, core, &mut plan);
            // The end region's ranked units give up the body's shortfall.
            if fits_end && let Some(short) = layout::take_shortfall(&plan.ctx, plan.layout_id) {
                self.end_unfit = Some(short);
            }
            self.after_body(ui, env, &mut plan);
            if plan.real {
                crate::runtime::focus::end_body(&plan.ctx, plan.id);
            }
        } else {
            // A collapsed body keeps its last full size in layout memory, so opening it again places by that size
            // and asks for no discard pass.
            self.body_size = if props.collapse.is_some() { None } else { Some(Vec2::ZERO) };
            if plan.real {
                crate::runtime::focus::end_body(&plan.ctx, plan.id);
            }
        }
        self.close_label(&mut plan);
        // The end region's controls are not the label's: the real run shows them once the label scope closed, as the
        // measuring run did before it opened.
        // An end region that shows no control (a field's that only keeps its column group's trailing width) leaves
        // the label naming the one control alone.
        if plan.real && plan.is_open && props.end.is_some() {
            let before = scope::controls_registered(&plan.ctx);
            self.end_step(pass, ui, &mut plan);
            if props.label.is_some() && scope::controls_registered(&plan.ctx) != before {
                scope::name_the_container(&plan.ctx, plan.id);
            }
        }
        // B4 footer: under the control column of a label-scoped container, which starts where the label step put
        // the control.
        if props.footer.is_some() {
            self.footer_step(pass, ui, env, &mut plan);
        }
        self.finish_content(ui, env, pass, &plan);
    }

    fn settle_in(&mut self, pass: &mut dyn ContainerPass<'_>) {
        if self.gate != self.gate_at_read
            && let Some(gate) = self.gate
            && pass.set_gate(gate)
        {
            // A viewport mount settles once per child pass: the baseline moves so a change applies once.
            self.gate_at_read = self.gate;
        }
        let (comp, core) = pass.split();
        let id = core.id;
        let (collapsible, policy) = {
            let props = comp.container_props();
            (props.collapse.is_some(), props.focus)
        };
        // A collapse is the user's own toggle: Escape never folds an inline container, only closes one with an open state.
        let closable = !collapsible && comp.open_binding().is_some();
        // The focus inside the scope runs the scope's Escape step; with nothing focused, the window's untaken Escape
        // closes a scope whose rule is `Close`.
        if !self.layer
            && closable
            && policy.cancel != CancelRule::Ignore
            && match crate::runtime::focus::focus_in_scope(&core.ctx, id) {
                Some(true) => matches!(
                    keys::scope_escape(&core.ctx, policy.cancel, pointer::press_captured(&core.ctx), false),
                    Some(craft_behavior::focus::EscapeStep::CloseScope)
                ),
                Some(false) => false,
                None => policy.cancel == CancelRule::Close && keys::take_window_cancel(&core.ctx),
            }
        {
            self.close = true;
            self.reason = self.reason.or(Some(CloseReason::Escape));
        }
        if self.exiting {
            // The container closed already; the fade only keeps its body on screen.
            self.open = self.open_at_read;
            self.close = false;
        }
        if self.close {
            self.open = false;
            let why = self.reason.take().unwrap_or(CloseReason::Requested);
            comp.report_closed(why);
            crate::contract::overlay::note_layer_closed(&core.ctx, core.id, why);
        }
        self.write_open(pass);
        let (comp, core) = pass.split();
        // A drag held at the body's edge scrolls it, unless a scroller inside it took the step.
        if let Some(scroll) = scroll_of(comp.container_props())
            && let Some(to) = self.edge_step_body(scroll, &core.ctx, self.offset, core.flow.is_rtl())
        {
            // This step lands after placement, so follow_anchor has already accounted for the wheel and
            // any jumps. Move its child by just the edge step or the next pass will undo the scroll.
            if let Some(anchor) = self.anchor.as_mut() {
                anchor.at -= Vec2::new((to.x - self.offset.x) as f32, (to.y - self.offset.y) as f32);
            }
            self.offset = to;
        }
        if self.offset != self.offset_at_read || self.anchor != self.anchor_at_read {
            match comp.scroll_binding() {
                Some(mut bind) => {
                    let (label, doc_key) = (core.label_arc(), core.resolved.doc_key);
                    bind.apply(&EditEvent::set(Mixed::Same(self.offset_at_read), self.offset, label, doc_key));
                }
                None => {
                    let state = core.memory.session::<ScrollState>(sub(core.id, "scroll"));
                    state.offset = (self.offset.x, self.offset.y);
                    state.anchor = self.anchor;
                }
            }
            self.offset_at_read = self.offset;
            self.anchor_at_read = self.anchor;
        }
        if self.glide != self.glide_at_read {
            core.memory.session::<ScrollState>(sub(core.id, "scroll")).glide = self.glide;
            self.glide_at_read = self.glide;
        }
    }

    fn record_in(&mut self, stage: &mut MemoryStage, ctx: &Context, id: Id) {
        // A reset the body asked for while it ran (`reset_scroll`) is in context data until this stage first takes the
        // scroll slot, which the writes below may do: read it first.
        let reset_requested = !stage.is_peek() && MemoryStage::peek_session::<ScrollState>(ctx, sub(id, "scroll")).reset_pending;
        if let Some(size) = self.body_size {
            crate::contract::steps::record_body_size(ctx, &self.props.mount, id, size);
        }
        if let Some(size) = self.header_size {
            crate::contract::steps::record_size(ctx, sub(id, "header"), size);
        }
        if let Some(size) = self.footer_size {
            crate::contract::steps::record_size(ctx, sub(id, "footer"), size);
        }
        if let Some(size) = self.end_size {
            crate::contract::steps::record_size(ctx, sub(id, "end"), size);
        }
        if let Some(size) = self.controls_size {
            crate::contract::steps::record_size(ctx, sub(id, "controls"), size);
        }
        if let Some(extent) = self.extent {
            let state = stage.session::<ScrollState>(sub(id, "scroll"));
            // A bottom-anchored region that follows the end shows the rows that arrived this pass in this frame: the
            // repeated pass starts from the new extent.
            if self.follows_end && !self.moved && (extent.y - state.extent.1).abs() > 0.5 {
                layout_memory::ask_discard(ctx);
            }
            state.extent = (extent.x, extent.y);
            if let Some(starts) = self.child_starts.take() {
                state.starts = starts;
            }
        }
        if self.extent.is_some() || self.view.is_some() {
            let view = self.view.map(|view| [view.min.x, view.min.y, view.max.x, view.max.y]);
            *stage.shown::<BodyView>(sub(id, "view")) = BodyView { view, seen: self.seen };
        }
        if stage.recall_session::<WindowMode>(sub(id, "window_mode")) != self.mode {
            *stage.session::<WindowMode>(sub(id, "window_mode")) = self.mode.clone();
        }
        if self.moved {
            // In the view this pass moved the content through, which a pass that resized the body did not share with the last.
            let at_end = self.view.zip(scroll_of(&self.props)).is_some_and(|(view, scroll)| {
                let end = self.max_offset(self.seen_view(scroll, view).size()).y;
                self.offset.y >= end - 0.5
            });
            stage.session::<ScrollState>(sub(id, "scroll")).follow_end = Some(at_end);
        }
        if !self.props.fixed_extent {
            if MemoryStage::peek_session::<FixedExtentProbe>(ctx, sub(id, "fixed_probe")).measured {
                stage.session::<FixedExtentProbe>(sub(id, "fixed_probe")).measured = false;
            }
        } else if self.open {
            let layout_id = sub(id, "layout");
            let unmeasured_share = crate::runtime::pass_state::with::<crate::layout::body::FillCounts, _>(ctx, |counts| {
                counts.0.remove(&sub(layout_id, "needs_share")).is_some()
            });
            if !self.fixed_shortcut || unmeasured_share {
                let layout_needs = !fixed_layout_ok(&self.props.layout);
                let is_row = matches!(self.props.layout, layout::BodyLayout::Row { .. });
                let (needs, min_fill, row_line) = layout_memory::with_measured(ctx, |read| {
                    let share_needs = read(sub(layout_id, "share")).is_some_and(|found| found.took.y > 0.0 && found.took.x > 0.0)
                        || read(sub(layout_id, "share_hits")).is_some_and(|found| found.took.x >= 2.0);
                    let row_needs = read(sub(layout_id, "row_deps")).is_some_and(|found| found.took.x >= 2.0)
                        || read(sub(layout_id, "row_shrink")).is_some_and(|found| found.took.x > 0.0);
                    let min_fill = read(sub(layout_id, "share_least")).map_or(0.0, |found| found.took.x);
                    let row_line = matches!(self.props.layout, layout::BodyLayout::Row { wrap: false, align: layout::RowAlign::Start })
                        .then(|| read(sub(layout_id, "line")))
                        .flatten()
                        .map(|found| (found.room.y, found.took));
                    (share_needs || row_needs, min_fill, row_line)
                });
                let state = stage.session::<FixedExtentProbe>(sub(id, "fixed_probe"));
                state.measured = true;
                state.needs_measure = unmeasured_share || layout_needs || needs;
                state.is_row = is_row;
                state.least_height = self.props.least_height;
                state.min_fill = min_fill;
                state.row_line = row_line;
            }
        }
        // The body may have reset itself while this stage held its old scroll state. Apply that request after all
        // ordinary writes, so neither its offset, content anchor nor glide can bring the old reading position back.
        if reset_requested || (!stage.is_peek() && MemoryStage::peek_session::<ScrollState>(ctx, sub(id, "scroll")).reset_pending) {
            pass_state::with::<Jumps, _>(ctx, |jumps| jumps.0.retain(|(owner, ..)| *owner != id));
            let state = stage.session::<ScrollState>(sub(id, "scroll"));
            let reset_pending = !self.open_at_read || crate::runtime::overlay::drawing_exiting(ctx);
            *state = ScrollState { reset_pending, follow_end: Some(false), extent: state.extent, ..ScrollState::default() };
            if !reset_pending {
                sizing::request_discard(ctx, sizing::Rerun::HeldUpdate);
                if !ctx.will_discard() {
                    repaint::request(ctx);
                }
            }
        }
    }
}

/// How far below the container's top `top` the centre of its first line lies, from what the first children placed in
/// its header and body reported (`targets`): the header's first line, else the body's, moved by `moved` with the body
/// after its run. `None` when the first child there has no line of its own, or nothing was placed.
fn first_line_found(ctx: &Context, (header, body): (Id, Id), top: f32, moved: f32) -> Option<f32> {
    let (header, body) = (layout::close_first_line(ctx, header), layout::close_first_line(ctx, body));
    match header {
        Some(found) => found.map(|y| y - top),
        None => body.flatten().map(|y| y + moved - top),
    }
}

impl BodyHooks<'_> {
    /// The read step up to the container's open state, which needs the component: the same for every container type.
    /// Whether the stage only peeks (a peek or a measuring pass), which the rest of the step needs too.
    fn read_before_open(&mut self, stage: &mut MemoryStage, id: Id, env: &Env) -> bool {
        let ctx = stage.ctx().clone();
        // The measuring run places the content where and as wide as the host shows the layer (`host_in`).
        if let Some(resolved) = on_panel_of(&self.props, &ctx, env) {
            self.props = resolved;
        }
        // A header the OS title bar stands for is gone in a window whose frame the OS draws: every later step and
        // region reads the props without it.
        if let Mount::Viewport { spec, .. } = &self.props.mount
            && self.props.header.is_some_and(|header| header.os_title)
            && windows::os_title_bar(&ctx, id, spec.as_ref())
        {
            Arc::make_mut(&mut self.props).header = None;
        }
        let props = Arc::clone(&self.props);
        let props = &*props;
        self.save = props.save.clone();
        // The overlay host decides a layer's Escape; so does a full-window mount's.
        self.layer = matches!(props.mount, Mount::Layer(_) | Mount::Viewport { .. } | Mount::FullWindow);
        self.read_direction(env);
        self.region_gap = gap_of(&env.tokens, Gap::Tight);
        self.end_gap = end_gap_of(props, self.container_look(), &env.tokens);
        self.header_gap = header_gap_of(props, self.container_look(), &env.tokens);
        // The padding edges are the ones the last extent or measuring run set (`given`, `fixed_height`), which the real
        // run's frame keeps too.
        self.header_room = header_room_of(props, self.container_look(), self.pads(props, &env.tokens).y);
        let start = layout::flow_start(&ctx, env);
        self.after_rule = start == Some(true);
        self.rules = RuleBands::of(props, env, self.container_look(), (crate::runtime::egui::scale::pixels_per_point(&ctx), start));
        self.least_width = least_of(&env.tokens, props.least_width).max(props.least_points);
        self.most_width = most_of(&env.tokens, props.most_width);
        stage.is_peek() || crate::runtime::measure::active(&ctx)
    }

    /// The close queued for the container, read after its open state: an opener that opened it anew drops the closes
    /// queued for its last showing (`opener_open`). A `quiet` stage leaves the close queued.
    fn read_close(&mut self, ctx: &egui::Context, id: Id, quiet: bool) {
        if !matches!(self.props.mount, Mount::Inline | Mount::Pane(_))
            && let Some(why) = if quiet { crate::runtime::overlay::peek_close(ctx, id) } else { crate::runtime::overlay::take_close(ctx, id) }
        {
            self.close = true;
            self.reason = Some(why);
        }
    }

    /// Apply the scroll moves queued for the body, which shows `view` of its content.
    fn apply_moves(&mut self, ctx: &egui::Context, id: Id, env: &Env, quiet: bool, vertical: bool, view: Vec2) {
        let moves = crate::contract::steps::scroll_moves(ctx, id, quiet);
        let (visible, extent) = if vertical { (view.y, self.last_extent.1) } else { (view.x, self.last_extent.0) };
        // A body in flow whose content fits its room leaves the moves to the scrolling body around it. A layer's body
        // keeps them, so its keys never move what lies behind it.
        if let Some(around) = env.view().page_keys().filter(|_| extent <= visible + 0.5 && overlay_of(&self.props).is_none()) {
            if !quiet && !moves.is_empty() {
                crate::contract::steps::scroll_owner::queue_moves(ctx, around, moves);
            }
            return;
        }
        for (mv, _) in moves {
            let offset = if vertical { self.offset.y } else { self.offset.x };
            let span = ScrollSpan::new(0.0..f64::from(extent).max(f64::from(visible)), offset..offset + f64::from(visible));
            if let Some(range) = craft_behavior::scroll::jump(&span, mv) {
                if vertical {
                    self.offset.y = range.start;
                } else {
                    self.offset.x = range.start;
                }
                self.moved = true;
            }
        }
    }

    /// The read step from the open state on, given the caller's bound scroll offset: the same for every container type.
    fn read_after_open(&mut self, stage: &mut MemoryStage, id: Id, env: &Env, quiet: bool, bound_scroll: Option<ScrollPos>) {
        let ctx = stage.ctx().clone();
        let props = Arc::clone(&self.props);
        let props = &*props;
        let scroll = scroll_of(props);
        let collapse = props.collapse;
        let save = props.save.clone();
        self.open_at_read = self.open;
        self.presence = match collapse {
            Some(collapse) if collapse.animated => {
                Driver { stage: &*stage, base: id, policy: env.motion }.presence("collapse", self.open, spec::OPEN_RISE)
            }
            _ => Presence { t: f32::from(u8::from(self.open)), visible: self.open, exiting: false },
        };
        self.mode = stage.recall_session::<WindowMode>(sub(id, "window_mode"));
        self.window_from_content = match &props.mount {
            Mount::Viewport { fallback, spec } => {
                windows::mount_window(&ctx, id, spec.as_ref()) && crate::contract::mount::window_sized_by_content(fallback)
            }
            _ => false,
        };
        self.fixed = match &props.mount {
            Mount::FullWindow => true,
            // A viewport whose fallback covers the window is fixed in both modes, as a full-window mount is: its body
            // never sizes as a layer's content.
            Mount::Viewport { fallback, .. } if fallback.is_full_window() => true,
            Mount::Viewport { spec, .. } if windows::mount_window(&ctx, id, spec.as_ref()) => true,
            Mount::Layer(_) | Mount::Viewport { .. } => {
                // A default body size counts as a default size: the host shows the layer at a rect of its own
                // (`host_in`), so the container fills it, as one with `Overlay::size` does.
                let placement = overlay_of(props).map_or_else(Placement::default, |overlay| {
                    let overlay = overlay.sized_by_body();
                    let screen = crate::contract::overlay::screen_for(&ctx, &env.view(), &overlay);
                    shown_placement(&ctx, id, save.as_ref(), &overlay, None, screen, &env.tokens)
                });
                // A layer the user sized takes that size, at its saved position or where its anchor places it. A
                // resizable layer that opens at its default size (`Overlay::opening_size`) is shown at that size before
                // any resize (`LayerHost`), so its body fills that size too instead of the room its anchor leaves.
                let opens_sized = overlay_of(props).is_some_and(|overlay| {
                    overlay.opens_at_size && overlay.size.is_some() && overlay.fit == crate::contract::overlay::OverlayFit::Resizable
                });
                placement.size.is_some() || opens_sized
            }
            _ => false,
        };
        self.last = stage.recall::<BodyView>(sub(id, "view"));
        self.read_thickness(&env.tokens);
        self.row = env.tokens.size.control.md;
        let Some(scroll) = scroll else { return };
        // A layer opening resets saved scrolling unless the body already has an explicit reset. A viewport mount opens in
        // its own window, or as its fallback layer in this one. A layer that fades out keeps its place.
        let opening = match &props.mount {
            Mount::Viewport { spec, .. } if windows::mount_window(&ctx, id, spec.as_ref()) => {
                crate::runtime::overlay::appears_in_own_window(&ctx, id)
            }
            Mount::Layer(_) | Mount::Viewport { .. } => crate::runtime::overlay::appears(&ctx, id, !self.open),
            _ => crate::runtime::overlay::drawing_parent(&ctx).is_some_and(|layer| crate::runtime::overlay::opening(&ctx, layer)),
        };
        // A reset still pending from `reset_scroll` (held while the layer exits) is not reset again on opening; it ends
        // once the body shows open again.
        let pending = MemoryStage::peek_session::<ScrollState>(&ctx, sub(id, "scroll")).reset_pending;
        let reset = opening && bound_scroll.is_none() && !pending;
        if reset {
            *stage.session::<ScrollState>(sub(id, "scroll")) = ScrollState::default();
        }
        if pending && self.open && !stage.is_peek() && !crate::runtime::overlay::drawing_exiting(&ctx) {
            crate::runtime::memory::with_session::<ScrollState, _>(&ctx, sub(id, "scroll"), |state| state.reset_pending = false);
        }
        // The read step peeks the state and leaves it in context data: the body's own measuring runs (`past_end_start`)
        // and the reads of its regions (`BodyCx::child_at_view_start`) read it there during the run. The update and
        // record steps write it through the stage.
        let state = MemoryStage::peek_session::<ScrollState>(&ctx, sub(id, "scroll"));
        self.last_extent = state.extent;
        self.scroll_bound = bound_scroll.is_some();
        let held = match bound_scroll {
            Some(pos) => pos,
            None => {
                self.anchor = state.anchor;
                ScrollPos { x: state.offset.0, y: state.offset.1 }
            }
        };
        self.anchor_at_read = self.anchor;
        self.offset = held;
        self.offset_at_read = held;
        let rtl = self.flows_rtl(env);
        let view = self.last_seen(scroll);
        // Step 4 applies, in order, the scroll bar, AccessKit and reveal moves the update step of the last pass queued
        // (`Jumps`), this pass's wheel share and the scroll moves queued for the body.
        let frame = jump_frame(&ctx);
        let jump = pass_state::with::<Jumps, _>(&ctx, |jumps| {
            jumps.0.retain(|(.., queued)| queued + 1 >= frame);
            let at = jumps.0.iter().position(|(owner, ..)| *owner == id)?;
            Some(if quiet { jumps.0[at].1 } else { jumps.0.remove(at).1 })
        });
        if let Some(jump) = jump {
            self.offset = jump;
            self.moved = true;
        }
        if let Some(share) = if quiet { wheel::peek(&ctx, id) } else { wheel::take(&ctx, id) } {
            let sign = if rtl { 1.0 } else { -1.0 };
            self.offset.x += f64::from(sign * share.scroll.x);
            self.offset.y -= f64::from(share.scroll.y);
            self.moved = true;
        }
        self.apply_moves(&ctx, id, env, quiet, scroll.vertical_on(), view);
        // A move of the area's own ends a glide; a child reveal starts one. A running glide moves the offset toward
        // its aim. What was stored is what the write-back compares with, so a glide a move ended is cleared there.
        let stored = state.glide;
        self.glide = if self.moved { None } else { stored };
        if let Some(child) = crate::contract::child_reveal(&ctx, id, quiet) {
            self.glide = Some(Glide { child, to: None, running: false });
        }
        self.glide_at_read = stored;
        // A glide that starts or ends here is in the area's state at once, not only after the run: the regions of this
        // pass read it (`BodyCx::gliding`). The store takes the write unless the stage holds the slot it just reset.
        if !quiet && !stage.is_peek() && self.glide != stored {
            let glide = self.glide;
            if reset {
                stage.session::<ScrollState>(sub(id, "scroll")).glide = glide;
            } else {
                crate::runtime::memory::with_session::<ScrollState, _>(&ctx, sub(id, "scroll"), |state| state.glide = glide);
            }
            self.glide_at_read = glide;
        }
        if let Some(glide) = self.glide.as_mut()
            && let Some(to) = glide.to
            && (glide.running || !quiet)
        {
            let driver = Driver { stage: &*stage, base: id, policy: env.motion };
            if !glide.running {
                driver.jump("glide", Vec2::new(self.offset.x as f32, self.offset.y as f32));
                glide.running = true;
            }
            let at = driver.anim("glide", to, spec::FOLLOW);
            // The aim is worked out again after each run from where the child was placed, and children are placed on
            // whole pixels: it moves by a fraction of a point as the offset nears it, so the two may never be equal.
            // Within a pixel of the aim the child is where it will be, and the glide ends there.
            let pixel = 1.0 / ctx.pixels_per_point();
            let at = if (at - to).abs().max_elem() < pixel { to } else { at };
            self.offset = ScrollPos { x: f64::from(at.x), y: f64::from(at.y) };
            self.moved = true;
            if at == to {
                self.glide = None;
            }
        }
        let follows = state.follow_end.unwrap_or(true);
        self.follows_end = scroll.anchor == crate::contract::ScrollAnchor::End && follows;
        if self.follows_end && !self.moved {
            self.offset.y = f64::from((self.last_extent.1 - view.y).max(0.0));
        }
        self.clamp_offset(scroll, view);
        // A body in a window of its own uses the resolved offset when the window next splits the wheel.
        if !quiet {
            let reader = pass::current_viewport(&ctx);
            self.scroll_reader = Some(reader);
            wheel::update_hosted_room(&ctx, reader, id, self.wheel_room(self.max_offset(view), rtl));
        }
        self.view_offset = self.offset;
    }

    /// Whether the container is placed in a right-to-left flow under `env`, its caller's env or its host's: a layer
    /// flows in the interface's direction whatever scope opens it (`Scoped::layer_direction`).
    fn placed_rtl(&self, env: &Env) -> bool {
        let direction = if self.layer { env.layer_direction() } else { env.direction };
        direction.is_rtl()
    }

    /// Whether the container's content flows right to left under `env`. The horizontal scroll offset and thumb
    /// follow this direction. The side of the vertical bar and the corner follow `frame_rtl`.
    fn flows_rtl(&self, env: &Env) -> bool {
        self.placed_rtl(env) && !self.ltr_axis
    }

    /// Reads the direction the header, the body and the end region stand in: the content's, or in a labeled container
    /// the one it is placed in, so that its label and its regions line up with the rows around it.
    fn read_direction(&mut self, env: &Env) {
        self.frame_rtl = if self.props.label.is_some() { self.placed_rtl(env) } else { self.flows_rtl(env) };
    }

    /// The room the offset leaves on each axis between zero and `max`, as wheel scroll (`WheelRoom`).
    fn wheel_room(&self, max: ScrollPos, rtl: bool) -> WheelRoom {
        let before = Vec2::new(self.offset.x as f32, self.offset.y as f32);
        let after = Vec2::new((max.x - self.offset.x) as f32, (max.y - self.offset.y) as f32);
        // A positive wheel moves the offset back on y, and on x in left-to-right flow.
        let (positive, negative) = if rtl { (Vec2::new(after.x, before.y), Vec2::new(before.x, after.y)) } else { (before, after) };
        WheelRoom::new(positive, negative)
    }

    /// Step 13 of a body, without the component: what `updated` does for every container type, kept out of the
    /// generic hook so the web build carries it once. The placement changes it reports wait in `self.reports`.
    fn updated_core(&mut self, props: &ContainerProps, surface: bool, style_min: Vec2, core: &mut CxCore<'_>) {
        use crate::contract::Pointer as _;
        let (scroll, layer) = (scroll_of(props), matches!(props.mount, Mount::Layer(_) | Mount::Viewport { .. }));
        // The OS asked a viewport mount's window to close: the container closes at step 15.
        if matches!(props.mount, Mount::Viewport { .. }) && windows::take_close_request(core.memory.ctx(), core.id) {
            self.close = true;
            self.reason = self.reason.or(Some(CloseReason::Requested));
        }
        if scroll.is_some() {
            self.scroll_input(props, core);
        }
        let scrolled = self.moved || (scroll.is_some() && super::scroll::queued_jump(&core.ctx, core.id).is_some());
        if scrolled {
            crate::runtime::focus::note_body_scroll(&core.ctx, core.id);
        }
        if let Some((scroll, view)) = scroll.zip(self.view)
            && !core.memory.is_peek()
        {
            let view = self.seen_view(scroll, view);
            let placed = placed_offset(self.view_offset, core.ctx.pixels_per_point());
            let x = if core.flow.is_rtl() { view.max.x + placed.x } else { view.min.x - placed.x };
            crate::contract::steps::scroll_owner::note_content_start(&core.ctx, core.id, Pos2::new(x, view.min.y - placed.y));
        }
        // A reveal queued for the body moves its offset against the view this pass shows, on top of a move
        // `scroll_input` queued, within the offsets the content allows; the next pass takes the offset at step 4, as it
        // takes the scroll bar's, and places by it. A reveal that moves nothing queues no jump, so it costs no pass. The
        // part of the rect the moved view shows goes on to the scroll owner around.
        if let Some((scroll, view)) = scroll.zip(self.view)
            && let Some(AskedRect { rect, asked }) = crate::contract::take_reveal(&core.ctx, core.id, Some(core.response.layer_id))
        {
            let view = self.seen_view(scroll, view);
            let (by, _) = crate::contract::steps::reveal_move(rect, view);
            let rtl = core.flow.is_rtl();
            let id = core.id;
            let from = super::scroll::queued_jump(&core.ctx, id).unwrap_or(self.offset);
            let pixels_per_point = core.ctx.pixels_per_point();
            let by = Vec2::new(if rtl { -by.x } else { by.x }, by.y);
            let offset = super::scroll::reveal_offset(from, by, view.size() - rect.size(), pixels_per_point);
            let offset = self.clamped(scroll, view.size(), offset);
            // A reveal of what the view shows moves nothing: no jump, so no repeated pass.
            if offset != from {
                super::scroll::queue_jump(&core.ctx, id, offset);
            }
            let moved = placed_offset(offset, pixels_per_point) - placed_offset(from, pixels_per_point);
            let moved = Vec2::new(if rtl { -moved.x } else { moved.x }, moved.y);
            core.forwarded_reveal = Some(AskedRect { rect: rect.translate(-moved).intersect(view), asked });
        }
        if let Some((scroll, view)) = scroll.zip(self.view) {
            self.note_seen_view(core, self.seen_view(scroll, view), scrolled);
        }
        // AccessKit Expand, Collapse and Click reach a collapsible container as an activation: it folds or unfolds.
        if props.collapse.is_some() && core.activation().is_some_and(|activation| activation.by_key) {
            self.open = !self.open;
        }
        self.band_double(props, core);
        self.surface_press(surface, core);
        let band = props.header.is_some_and(|header| header.band == DragBand::Move);
        if (band || matches!(props.mount, Mount::Viewport { .. } | Mount::Window { .. }))
            && let Some(viewport) = os_window(props, core.memory.ctx(), core.id, &core.env)
        {
            self.window_os(viewport, props, core, style_min);
            self.window_movable(viewport, core);
        }
        self.pane_drag(props, core);
        let own_window = match &props.mount {
            Mount::Viewport { spec, .. } => windows::mount_window(core.memory.ctx(), core.id, spec.as_ref()),
            _ => false,
        };
        if layer && !own_window {
            self.window_keys(props, core, style_min);
            self.window_drag(props, core, style_min);
        }
        self.window_placed(props, core);
    }

    /// A resized view reveals a focused control the last pass showed whole. A scroll move keeps its priority, also that
    /// of a scroll owner around.
    fn note_seen_view(&mut self, core: &CxCore<'_>, seen: Rect, scrolled: bool) {
        self.seen = Some([seen.min.x, seen.min.y, seen.max.x, seen.max.y]);
        if let Some(around) = core.env.scroll_owner() {
            crate::runtime::focus::note_scroll_around(&core.ctx, core.id, around);
        }
        if !scrolled
            && let Some(last) = self.last.seen.map(super::regions::rect_of)
            && (seen.size() - last.size()).abs().max_elem() > 0.5
            && wheel::peek(&core.ctx, core.id).is_none()
            && !crate::contract::steps::scroll_owner::moves_queued(&core.ctx, core.id)
        {
            let asked = crate::contract::steps::scroll_owner::input_moment(&core.ctx);
            crate::runtime::focus::reveal_again(&core.ctx, core.id, core.response.layer_id, last, asked);
        }
    }

    /// The measuring run of the regions in `self.room`, under the inputs `key`: what they took together, padding
    /// included. `content`: the size the body's content took in the run taken back before this one, recorded with it.
    // `key` is borrowed: passed by value, an unoptimized build keeps a copy of it for every call in the caller's frame,
    // which stays on the stack while the body's children run.
    fn measure_run(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>, key: &MeasureKey, content: Option<Vec2>) -> Vec2 {
        let padding = pass.style_padding();
        let (layer, rect) = self.begin_measure_run(at, pass.core_mut(), padding);
        let mut values = AppValues::default();
        pass.content_env(&mut values);
        if let Some(scroll) = scroll_of(&self.props) {
            self.scrolled_sweeps(pass, at, (layer, rect), &values, scroll);
        } else {
            (self.last_extent, self.view_moves, self.lane_overflows) = ((0.0, 0.0), None, None);
            self.sweeps(pass, at, (layer, rect), &values);
        }
        self.end_measure_run(at, pass.core().id, key, content)
    }

    /// A scrolling body's view (a bar that takes room, the strips) follows from its content's overflow. Vertical
    /// scroll bodies assume overflow first so long overflowing lists measure once; horizontal-only and overlay
    /// bodies assume zero inset so non-overflowing bars/ribbons run one sweep (overlay bars without strips never
    /// shrink the view, so no draft re-sweep is needed at all). When the overflow leaves another view (content that
    /// fits), the sweep is taken back and the content runs once more at that view. Content that overflows beside the
    /// vertical bar's lane by less than a view (`lane_overflows`) runs once more at the full width, and keeps that
    /// run when it fits there: wrapped text that the lane pushed onto another line shows no bar. A body that overflowed
    /// by less than a view in the last pass asks the full width first: content that overflows there too then runs once
    /// more, beside the lane, and content that fits there runs as if it had not asked.
    // Kept out of `measure_run`, whose frame is on the stack of every body: only a scrolling body holds these locals.
    #[inline(never)]
    fn scrolled_sweeps(
        &mut self,
        pass: &mut dyn ContainerPass<'_>,
        at: &Measuring<'_, '_>,
        (layer, rect): (areas::LayerKey, Rect),
        values: &AppValues,
        scroll: Scroll,
    ) {
        let no_room_taken = scroll.has_overlay() && !scroll.has_strips();
        let assume = if no_room_taken || !scroll.vertical_on() { 0.0 } else { crate::contract::MAX_EXTENT };
        let asks = overflows_by_less_than_a_view(at.ui.ctx(), pass.core().id, scroll, self.last_extent.1);
        (self.last_extent, self.view_moves, self.lane_overflows) = ((assume, assume), None, None);
        if no_room_taken {
            self.sweeps(pass, at, (layer, rect), values);
            (self.view_moves, self.lane_overflows) = (None, None);
            return;
        }
        let ctx = at.ui.ctx().clone();
        let mut over = None;
        if asks {
            self.last_extent = (0.0, 0.0);
            (over, _) = crate::contract::draft(
                &ctx,
                || {
                    self.sweeps(pass, at, (layer, rect), values);
                    self.lane_overflows = None;
                    self.view_moves.take()
                },
                |_| false,
            );
            self.last_extent = over.unwrap_or((assume, assume));
        }
        let (outcome, _) = crate::contract::draft(
            &ctx,
            || {
                self.sweeps(pass, at, (layer, rect), values);
                (self.view_moves.take(), self.lane_overflows.take())
            },
            |(moves, lane)| moves.is_none() && (lane.is_none() || over.is_some()),
        );
        let overflow = match outcome {
            (Some(extent), _) => Some(extent),
            (None, Some((x, _))) if over.is_none() => {
                // Laid out as fitting along y, the content takes the full width; when it overflows there too, it
                // leaves the view with the lane and runs again beside it.
                self.last_extent = (x, 0.0);
                crate::contract::draft(
                    &ctx,
                    || {
                        self.sweeps(pass, at, (layer, rect), values);
                        self.lane_overflows = None;
                        self.view_moves.take()
                    },
                    Option::is_none,
                )
                .0
            }
            (None, _) => None,
        };
        if let Some(extent) = overflow {
            self.last_extent = extent;
            self.sweeps(pass, at, (layer, rect), values);
            (self.view_moves, self.lane_overflows) = (None, None);
        }
    }

    /// The measuring run's sweeps of the regions at the view it lays the content out for.
    fn sweeps(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>, (layer, rect): (areas::LayerKey, Rect), values: &AppValues) {
        if self.props.end.is_some_and(|end| end.fit) {
            self.fitting_sweeps(pass, at, (layer, rect), values);
        } else if self.props.label_column {
            self.settling_sweeps(pass, at, (layer, rect), values);
        } else {
            self.sweep(pass, at, (layer, rect), values);
        }
    }

    /// An end region that joins the body's fit (`EndRegion::fit`) gives way before the body: when the body's units ask
    /// for more than the line the region leaves, the sweep is taken back and the content runs once more with the
    /// region's first row giving up the body's shortfall by its ranked units, so they leave before a body unit narrows
    /// or leaves.
    #[inline(never)]
    fn fitting_sweeps(
        &mut self,
        pass: &mut dyn ContainerPass<'_>,
        at: &Measuring<'_, '_>,
        (layer, rect): (areas::LayerKey, Rect),
        values: &AppValues,
    ) {
        let ctx = at.ui.ctx().clone();
        let (unfit, _) = crate::contract::draft(
            &ctx,
            || {
                self.sweep(pass, at, (layer, rect), values);
                self.end_unfit.take()
            },
            Option::is_none,
        );
        if let Some(short) = unfit {
            self.end_fit = Some(short);
            self.sweep(pass, at, (layer, rect), values);
            (self.end_fit, self.end_unfit) = (None, None);
        }
    }

    /// A label group settles its columns before a measure inside stands: when a row of a body that shows at its
    /// measured width read a column narrower than the group's widest, the sweep is taken back and the content runs
    /// again with the group opened at the widths that sweep found (`layout::settle_columns`).
    // The draft's locals, which opt-level 2 would merge into `sweeps`, on the stack of every measuring run below.
    #[inline(never)]
    fn settling_sweeps(
        &mut self,
        pass: &mut dyn ContainerPass<'_>,
        at: &Measuring<'_, '_>,
        (layer, rect): (areas::LayerKey, Rect),
        values: &AppValues,
    ) {
        let ctx = at.ui.ctx().clone();
        layout::settle_columns(|seed, stands| {
            if seed.is_some() {
                (self.settle, self.reached) = (seed, None);
            }
            let (unsettled, _) = crate::contract::draft(
                &ctx,
                || {
                    self.sweep(pass, at, (layer, rect), values);
                    self.unsettled.take()
                },
                |unsettled| stands || unsettled.is_none(),
            );
            ((), unsettled)
        });
        self.settle = None;
    }

    /// Opens the measuring run of `cx`'s container: its rect at the room's start edge, which `cx` takes, and the layer
    /// the run lays the regions out on.
    // Kept out of `measure_run`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn begin_measure_run(&mut self, at: &Measuring<'_, '_>, core: &mut CxCore<'_>, padding: craft_behavior::Insets) -> (areas::LayerKey, Rect) {
        let (id, ctx) = (core.id, at.ui.ctx());
        #[cfg(feature = "testing")]
        crate::runtime::measure::count_body(ctx, id);
        layout_memory::begin_measure(ctx, id);
        layout::open_cuts(ctx, id);
        self.reached = None;
        let available = match at.at {
            ShowAt::Rect(rect) => rect,
            // Not the cursor: in a right-to-left layout it extends to -inf along the line.
            ShowAt::Flow => at.ui.available_rect_before_wrap(),
        };
        let origin = available.min;
        // The measuring rect starts at the room's start edge, where the real run places the container: in a
        // right-to-left layout that is the right edge, and the rect ends there. Along an axis with no room limit it
        // is as wide as a scrolling region, since egui lays nothing out leftwards from -inf.
        // Regions that stand left to right in such a layout grow from that edge instead.
        self.read_direction(at.env);
        let rect = if at.env.direction.is_rtl() && available.max.x.is_finite() {
            let (y, end) = (origin.y..=origin.y + self.room.y, available.max.x);
            let x = match (self.room.x.is_finite(), self.frame_rtl) {
                (true, _) => end - self.room.x..=end,
                (false, true) => end - crate::contract::MAX_EXTENT..=end,
                (false, false) => end..=f32::INFINITY,
            };
            Rect::from_x_y_ranges(x, y)
        } else {
            Rect::from_min_size(origin, self.room)
        };
        core.rect = rect;
        core.flow = craft_behavior::Flow::new(rect, self.flows_rtl(at.env));
        core.content_rect = core.flow.inset(padding);
        (measure_layer(&self.props, id, at.ui), rect)
    }

    /// One sweep of the measuring run: the regions in an invisible sizing pass at `rect` on `layer`, as `content` runs
    /// them. The regions take explicit scope ids under the container's id, so every component in them gets the id the
    /// real run gives it and the records it leaves match.
    fn sweep(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>, (layer, rect): (areas::LayerKey, Rect), values: &AppValues) {
        let ctx = at.ui.ctx();
        let mut measure_ui = measure_ui(ctx, pass.core().id, layer, rect);
        let installed = Env::install_for(&measure_ui, at.env.clone());
        self.content_in(pass, &mut measure_ui, at.env, values);
        Env::restore(ctx, installed);
    }

    /// Closes the measuring run: the records of what the regions took, the reach of a content-sized body's rows, and
    /// the regions' size with the padding.
    // Kept out of `measure_run`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn end_measure_run(&mut self, at: &Measuring<'_, '_>, id: Id, key: &MeasureKey, content: Option<Vec2>) -> Vec2 {
        let props = Arc::clone(&self.props);
        self.resolve_own_window(&props, at.ui.ctx(), id);
        let ctx = at.ui.ctx();
        let pad = self.frame_size(&props, at.scx.tokens, top_band(&props, ctx, id, at.scx.tokens));
        let room = self.keyed_room();
        let wide = self.wide();
        let record =
            |key: Id, took: Vec2| layout_memory::emit_record(ctx, key, layout_memory::Measured { wide, ..layout_memory::Measured::new(room, took) });
        let took = layout_memory::Measured { wide, ..layout_memory::Measured::new(room, self.body_size.unwrap_or(Vec2::ZERO)) };
        layout_memory::emit_record(ctx, id, layout_memory::Measured { cut: layout::close_cuts(ctx, id), ..took });
        if let Some(first) = self.first_line {
            record(sub(id, "first"), Vec2::new(0.0, first));
        }
        for (key, size) in [("header", self.header_size), ("footer", self.footer_size), ("end", self.end_size), ("controls", self.controls_size)] {
            if let Some(size) = size {
                record(sub(id, key), size);
            }
        }
        if let Some(content) = content {
            record(sub(id, "content"), content);
        }
        // What a scrolling body's content took, for the real run's scroll (`pass_extent`).
        if let Some(extent) = self.extent.filter(|_| scroll_of(&props).is_some()) {
            record(sub(id, "extent"), extent);
        }
        let asked = self.take_asked(ctx, id, pad);
        if asked > 0.0 {
            record(sub(id, "asked"), Vec2::new(asked, 0.0));
        }
        self.asked_here = asked;
        // The rows of a content-sized body reach past the columns of the group around by as much more as the
        // container does: a box's padding, or a row's members after its labelled one. The group measures its extent
        // from these, at its widest columns.
        if let Some((reached, row)) = self.reached.take().filter(|_| self.open) {
            let (body, [header, footer, end]) =
                (self.body_size.unwrap_or(Vec2::ZERO), [self.header_size, self.footer_size, self.end_size].map(Option::unwrap_or_default));
            let outer = (self.regions_size(&props, body, header, footer, end) + pad).x + self.adjusted_pad.reach;
            reached.forward(ctx, |columns, past| if row { outer - columns } else { past + outer - body.x });
        }
        let placement = key.placement();
        layout_memory::end_measure(ctx, id, key.clone(), placement);
        let body = if self.open { self.body_size.unwrap_or(Vec2::ZERO) } else { Vec2::ZERO };
        let (header, footer, end) =
            (self.header_size.unwrap_or(Vec2::ZERO), self.footer_size.unwrap_or(Vec2::ZERO), self.end_size.unwrap_or(Vec2::ZERO));
        self.regions_size(&props, body, header, footer, end) + pad
    }

    /// The width container `id` asks for with the children that fill its body at the widths they asked for, for
    /// `note_asked`; zero when they asked for no more than they got. The children took only the room the body gave
    /// them, so what the body took does not hold it. What a body scrolls along x counts for no more than its view.
    fn take_asked(&self, ctx: &Context, id: Id, pad: Vec2) -> f32 {
        let props = &self.props;
        let past = layout::take_asked_width(ctx, sub(id, "layout"), &props.layout);
        if past <= 0.0 || !self.open || scroll_of(props).is_some_and(|scroll| scroll.horizontal_on()) {
            return 0.0;
        }
        let [body, header, footer, end] = [self.body_size, self.header_size, self.footer_size, self.end_size].map(Option::unwrap_or_default);
        self.regions_size(props, body + Vec2::new(past, 0.0), header, footer, end).x + pad.x
    }
}

/// What the regions of one body step share: where they lie, the envs they run under and the label step's placement.
/// `content` holds it, on the heap, while the regions' children run.
struct BodyPlan<'p> {
    props: &'p ContainerProps,
    resolved: &'p Resolved<'p>,
    owner: BodyOwner<'p>,
    ctx: Context,
    id: Id,
    /// Whether the container's viewport mount shows in an OS window of its own this pass.
    own_window: bool,
    body_id: Id,
    layout_id: Id,
    rect: Rect,
    /// The content flows right to left (`BodyHooks::flows_rtl`).
    rtl: bool,
    /// The container's regions, the footer included, and its label row run right to left (`BodyHooks::read_direction`).
    frame_rtl: bool,
    node: bool,
    /// Not a measuring run.
    real: bool,
    scroll: Option<Scroll>,
    pad: Vec2,
    inner: Rect,
    room: Vec2,
    gap: Vec2,
    regions: Regions,
    surface_slot: SurfaceSlot,
    band_slot: ShapeIdx,
    region_env: Env,
    /// What the body and the end region share: gate, roving group and commands.
    line_env: Env,
    footer_env: Env,
    body_env: Option<Env>,
    open: bool,
    gate: Option<bool>,
    gate_mixed: bool,
    close: Option<CloseReason>,
    field_message: Option<(Message, Tone)>,
    /// The ids the measuring run's first lines of the header and the body report under.
    first: (Id, Id),
    animated: bool,
    is_open: bool,
    content_column: bool,
    /// The body's shared line.
    line: Option<f32>,
    body_rect: Rect,
    label_rect: Rect,
    label_input: Option<LabelIn<'p>>,
    caption: f32,
    /// Where the body runs; a measuring run may move it once the control reported its minimum width.
    ran_top: f32,
    label_extra: Vec2,
    /// The lead slot's reach before a beside label (`lead_step`): the slot and its gap, when the label group around
    /// the container holds a lead; zero otherwise.
    lead_reach: f32,
    /// The room a scrolling body's bars take under or beside its content this run: no part of the line.
    bars_inset: Vec2,
}

impl<'p> BodyPlan<'p> {
    /// What a region's `BodyCx` takes of the container; `gate` for the header, whose gate check box shows the mixed state.
    fn share(&self, gate: bool) -> RegionShare<'p> {
        RegionShare { gate_mixed: gate && self.gate_mixed, field_message: self.field_message.clone(), owner: self.owner }
    }

    fn frame(&self) -> RegionFrame<'_> {
        RegionFrame { id: self.id, rtl: self.rtl, node: self.node, env: &self.region_env, gap: self.gap }
    }
}

/// What the body region's run reads of the plan, apart from the gate and open state its `BodyCx` holds.
struct BodyRun<'r> {
    ctx: &'r Context,
    id: Id,
    body_id: Id,
    layout_id: Id,
    rtl: bool,
    node: bool,
    real: bool,
    gap: Vec2,
    room_x: f32,
    scroll: Option<Scroll>,
    layout: &'r layout::BodyLayout,
    line: layout::BodyLine,
    columns: LabelColumns,
    env: &'r Env,
    /// While the body opens or closes, it shows only the part of its last height that the presence reaches.
    reveal_clip: Option<Rect>,
    /// The body shows through a view of its own (`ContainerProps::scroll_owner`): its region is its clip.
    view_clip: bool,
}

/// The region a scrolling body's content runs in, and what its run reads after the content.
struct ScrollRegion {
    ui: Ui,
    /// The env the content runs under, with the view, and the one it replaced in the region.
    env: Env,
    installed: Installed,
    /// The part of the body the view shows, beside the bars.
    seen: Rect,
    /// The region's rect, as large as the scrolling axes allow.
    max: Rect,
    /// The view this pass shows.
    shown: ScrollPos,
    /// The run lays the content out for the view.
    lays_out: bool,
    /// The bars' inset and the part of the body the content shows in, as the extent the run starts from gives them.
    laid_for: (Vec2, Rect),
}

/// The `Ui` a measuring run lays a transformed body out in: on the body layer the real run shows it on.
// Not inlined, as `body_ui`.
#[inline(never)]
fn measure_layer_ui(ui: &mut Ui, layer: areas::Layer, body_rect: Rect) -> Box<Ui> {
    Box::new(alloc::child(ui, UiBuilder::new().layer_id(layer).max_rect(body_rect)))
}

/// The body region's `Ui` at `at` in `parent`, with the gap between its children and the clip of an opening body. It
/// lives on the heap: the body's children run in it.
// Not inlined: opt-level 2 would build the `Ui` in the caller's frame before boxing it, and keep that room there while
// the children run.
#[inline(never)]
fn body_ui(run: &BodyRun<'_>, parent: &mut Ui, at: Rect) -> Box<Ui> {
    let builder = UiBuilder::new().max_rect(at).layout(child::column_layout(run.rtl)).scope_id(run.body_id);
    let mut body_ui = Box::new(alloc::child(parent, if run.node { access::with_parent(builder, run.id) } else { builder }));
    if run.real && run.node {
        crate::runtime::egui::access::note_layout_body(body_ui.ctx(), body_ui.unique_id());
    }
    style::set_item_spacing(&mut body_ui, run.gap);
    if let Some(clip) = run.reveal_clip {
        body_ui.set_clip_rect(clip.intersect(body_ui.clip_rect()));
    }
    if run.view_clip {
        body_ui.set_clip_rect(at.intersect(body_ui.clip_rect()));
    }
    body_ui
}

/// Whether the place of `overlay` or one of its openers names `Anchor::Panel`.
fn names_panel(overlay: &crate::contract::Overlay) -> bool {
    matches!(&overlay.place, Place::Anchored { anchor: Anchor::Panel, .. })
        || overlay.opener.as_ref().is_some_and(|opener| std::iter::once(opener).chain(&opener.others).any(|one| one.anchor == Some(Anchor::Panel)))
}

/// Notes that the running code reads the panel around the container's caller, for a layer of `props` that is placed from
/// it (`panel_anchored`) or fills it (`panel_filling`), so a memoized view around the caller does not replay the layer
/// at the place an earlier panel gave it. A caller outside a panel notes it too: a panel can come to enclose it.
fn note_panel_read(ctx: &Context, props: &ContainerProps) {
    if overlay_of(props).is_some_and(|overlay| overlay.fill_panel || names_panel(overlay)) {
        crate::runtime::replay::note_app_values(ctx, &[AppValues::enclosing_panel()]);
    }
}

/// `props` with every `Anchor::Panel` of its layer (the place's and each opener's) turned into the rect of the panel the
/// container's caller runs in (`env`, the caller's): in that caller's layer space for the place and in each opener's for
/// the opener, from which the host places the layer as from any rect anchor. An opener with no anchor of its own takes
/// the place's `Panel` (`opener_anchor`), which as a rect would leave the layer at the opener. An opener whose caller no
/// panel encloses, or whose panel leaves the layer no room beside it (`fits_by_panel`), takes its own rect
/// (`Anchor::Response`) instead. `None` when nothing changes. `Opener::new` sees only the opener's response, so this is
/// the first step that holds both the layer's overlay and the caller's env.
fn panel_anchored(props: &ContainerProps, ctx: &Context, env: &Env) -> Option<ContainerProps> {
    let overlay = overlay_of(props)?;
    let placed = matches!(&overlay.place, Place::Anchored { anchor: Anchor::Panel, .. });
    let on_panel = |opener: &Opener| match &opener.anchor {
        Some(anchor) => *anchor == Anchor::Panel,
        None => placed,
    };
    let opened = overlay.opener.as_ref().is_some_and(|opener| std::iter::once(opener).chain(&opener.others).any(on_panel));
    if !placed && !opened {
        return None;
    }
    let panel = env.panel.map(|panel| (panel.layer, panel.rect)).filter(|panel| fits_by_panel(ctx, env, overlay, *panel));
    if panel.is_none() && !opened {
        return None;
    }
    let mut resolved = props.clone();
    let overlay = match &mut resolved.mount {
        Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } => overlay,
        _ => return None,
    };
    if let (Some((layer, panel)), Place::Anchored { anchor, side, .. }) = (panel, &mut overlay.place)
        && *anchor == Anchor::Panel
    {
        *anchor = Anchor::Rect(panel);
        // The place's rect names no layer, so a layer with no opener takes the panel's width on screen here.
        if overlay.opener.is_none() && overlay.min_width == MinWidth::Anchor && matches!(side, Side::Below | Side::Above) {
            overlay.min_width = MinWidth::Points(areas::layer_to_screen(ctx, layer).scaling * panel.width());
        }
    }
    let to_rect = |opener: &mut Opener| {
        if on_panel(opener) {
            opener.anchor = Some(match panel {
                Some((layer, panel)) if layer != opener.layer => Anchor::Rect(areas::between_layers(ctx, layer, opener.layer, panel)),
                Some((_, panel)) => Anchor::Rect(panel),
                None => Anchor::Response,
            });
            opener.on_panel = panel.is_some();
            opener.panel_shown = env.panel.is_none_or(|panel| panel.shown);
        }
    };
    if let Some(opener) = &mut overlay.opener {
        to_rect(opener);
        opener.others.iter_mut().for_each(to_rect);
    }
    Some(resolved)
}

/// `props` with its layer held to the panel it fills (`panel_filling`) and hung from the panel it names
/// (`panel_anchored`), for a container whose caller's env is `env`: every step that reads, measures and places the
/// container takes the least width and the room the host gives the layer. The filling comes first: the room beside a
/// panel is what the layer's bounds leave. `None` when nothing changes.
// Not inlined: the callers' frames stay on the stack while a body is measured, and the props would take room in them.
#[inline(never)]
fn on_panel_of(props: &ContainerProps, ctx: &Context, env: &Env) -> Option<Arc<ContainerProps>> {
    let filling = panel_filling(props, env);
    panel_anchored(filling.as_ref().unwrap_or(props), ctx, env).or(filling).map(Arc::new)
}

/// `props` with a layer that fills its panel (`Overlay::fill_panel`) held to the panel's width (`Overlay::filling`),
/// the panel being the one the container's caller, whose env is `env`, runs in. `None` for any other props and
/// outside a panel.
fn panel_filling(props: &ContainerProps, env: &Env) -> Option<ContainerProps> {
    let filling = overlay_of(props)?.filling(&env.panel?, env.tokens.space.pad.regular)?;
    let mut resolved = props.clone();
    match &mut resolved.mount {
        Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } => *overlay = filling,
        _ => return None,
    }
    Some(resolved)
}

struct BodyFacts<'p> {
    node: bool,
    owner: BodyOwner<'p>,
    surface: Option<SurfaceKind>,
    gap: Vec2,
    gate_mixed: bool,
}

impl BodyHooks<'_> {
    /// The regions and the envs the body step runs them under; registers the container's command instances.
    // Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
    #[inline(never)]
    fn plan_content<'p, 'a: 'p>(
        &mut self,
        props: &'p ContainerProps,
        ui: &mut Ui,
        env: &Env,
        pass: &mut dyn ContainerPass<'a>,
        values: &AppValues,
    ) -> Box<BodyPlan<'p>> {
        // Only a container that declares its value a gate (a group box) gates its content; a radio group whose value
        // is a bool does not.
        // A mixed gate reads as off, and its check box shows the mixed face.
        self.gate = pass.shown_bool().filter(|_| props.gates);
        let gate_mixed = props.gates && pass.mixed();
        self.gate = self.gate.or(gate_mixed.then_some(false));
        self.gate_at_read = self.gate;
        let gap = Vec2::splat(gap_of(&env.tokens, props.body_gap));
        let facts = BodyFacts { node: pass.is_node(), owner: pass.owner(gap.y), surface: super::inherit::own_surface(props, pass), gap, gate_mixed };
        self.plan_regions(props, ui, env, pass.core(), values, facts)
    }

    #[inline(never)]
    fn plan_regions<'p, 'a: 'p>(
        &mut self,
        props: &'p ContainerProps,
        ui: &mut Ui,
        env: &Env,
        core: &CxCore<'a>,
        values: &AppValues,
        facts: BodyFacts<'p>,
    ) -> Box<BodyPlan<'p>> {
        let BodyFacts { node, owner, surface, gap, gate_mixed } = facts;
        let (id, ctx, rect) = (core.id, core.ctx.clone(), core.rect);
        self.resolve_own_window(props, &ctx, id);
        let own_window = self.own_window;
        let rtl = self.flows_rtl(env);
        let scroll = scroll_of(props);
        let pad = self.pads(props, &env.tokens);
        let band = top_band(props, &ctx, id, &env.tokens);
        let inner = self.inner_rect(props, &env.tokens, core.content_rect, band);
        let room = self.room_size(props, &ctx, id, (rect, core.content_rect, inner));
        let inner = self.fit_regions_to_room(inner, room);
        // A measuring run lays out and measures: it registers no instance, focus body, scroll region or body layer,
        // and claims no room in a parent flow.
        let real = !ui.is_sizing_pass();
        // A held container whose width its least width decides, not its content, shows across the width its column
        // settles on with its fill children at their measures. It asks the column to sweep again with that width: laid
        // out across it its own fill children take it, and its content-sized record was not made across it.
        if !self.wide()
            && self.held
            && self.least_width > 0.0
            && matches!(props.layout, layout::BodyLayout::Stack)
            && let Some(ColumnSweep::Count(column)) = env.column
        {
            crate::layout::report_held(&ctx, column, id, crate::layout::HeldKind::Column, self.room.x);
        }
        let regions = self.regions(props, inner, pad, room, self.measured_sizes(), real).below(props, core.content_rect.min.y, band);
        let surface_slot = SurfaceSlot::reserve(ui, matches!(props.mount, Mount::Layer(_)));
        let band_slot = ui.painter().add(Shape::Noop);
        let window = window_instance(props, id).filter(|window| *window != id);
        if real {
            register_instances(&ctx, props, id, window);
        }
        let shown = rect.intersect(ui.clip_rect()).is_positive();
        let region_env = env.derive(|scoped| {
            self.scope_regions(scoped, props, core, window, values, real);
            scoped.surface = SurfaceKind::under(surface, scoped.surface);
            if surface == Some(SurfaceKind::Panel) {
                let layer = ui.layer_id();
                scoped.panel = Some(EnclosingPanel { shown, ..EnclosingPanel::placed((layer, rect), areas::layer_to_screen(&ctx, layer)) });
            }
        });
        // The size and glyph role the container gives its children reach every region: header, body, end region and
        // footer.
        let region_env = if props.child_size.is_none() && props.child_glyphs.is_none() {
            region_env
        } else {
            region_env.derive_local(|scoped| {
                if let Some(size) = props.child_size {
                    scoped.size = size;
                }
                if let Some(role) = props.child_glyphs {
                    scoped.glyphs = role;
                }
            })
        };
        let field_message = if props.label.is_some() { scope::last_message(&ctx, id) } else { None };
        // A measuring run finds the container's first line: the first child its header or body places in flow reports
        // it (`layout::FirstLines`).
        let first = (sub(id, "first_header"), sub(id, "first_body"));
        if !real {
            layout::open_first_lines(&ctx, &[first.0, first.1]);
        }
        Box::new(BodyPlan {
            props,
            resolved: core.resolved,
            owner,
            id,
            own_window,
            body_id: sub(id, "body"),
            layout_id: sub(id, "layout"),
            rect,
            rtl,
            frame_rtl: self.frame_rtl,
            node,
            real,
            scroll,
            pad,
            inner,
            room,
            gap,
            regions,
            surface_slot,
            band_slot,
            line_env: region_env.clone(),
            footer_env: region_env.clone(),
            region_env,
            body_env: None,
            open: self.open,
            gate: self.gate,
            gate_mixed,
            close: None,
            field_message,
            first,
            animated: false,
            is_open: false,
            content_column: false,
            line: None,
            body_rect: Rect::NOTHING,
            label_rect: Rect::NOTHING,
            label_input: None,
            caption: 0.0,
            ran_top: 0.0,
            label_extra: Vec2::ZERO,
            lead_reach: 0.0,
            bars_inset: Vec2::ZERO,
            ctx,
        })
    }

    /// B1: the header region, with the container's own header parts beside it.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn header_step(&mut self, pass: &mut dyn ContainerPass<'_>, ui: &mut Ui, env: &Env, plan: &mut BodyPlan<'_>) {
        let props = plan.props;
        let header_parts = pass.header_parts(ui, env);
        let (comp, core) = pass.split();
        // The stops of the parts at the header's end edge come after the header's children.
        let after_header = std::mem::take(&mut core.header_stops);
        let share = plan.share(true);
        let mut bcx = BodyCx::new(
            plan.body_id,
            plan.region_env.view(),
            plan.resolved,
            plan.regions.header,
            &mut *core.memory,
            &mut plan.open,
            plan.gate.as_mut(),
            Some(share),
            plan.id,
            plan.own_window,
        )
        .with_header_room(keeps_header_room(props, self.container_look()).then_some(self.header_room.under));
        let trailing = props.header.is_some_and(|header| header.trailing);
        let inset = self.header_inset(props, &env.tokens);
        // An inline header's width also places the body beside it, so its band counts whole.
        let bleed = if props.header.is_some_and(|header| header.fill.is_some() && !header.inline) { plan.pad.x } else { 0.0 };
        // A container that takes its width from its content holds a fill-width child of its header at its measured
        // width and shows it across the header's band in the real run too, as it does in its body.
        let column = !self.wide();
        // A header is as high as its content: its band is placed from what the measuring run found, so that run has
        // no height to give it (a band of none). The room along y is unbounded there, as in a body that scrolls along
        // y, so a container that fills the header's width (a strip of tabs) takes its content's height in both runs,
        // not the band's.
        let header_env = plan.region_env.derive_local(|scoped| {
            if !plan.real {
                scoped.first_line = Some(plan.first.0);
            }
            scoped.content_column |= column;
            scoped.unbounded.1 = true;
        });
        let frame = RegionFrame { id: plan.id, rtl: plan.rtl, node: plan.node, env: &header_env, gap: plan.gap };
        // A container the header shows marks no body in the scope: only the body below the header is one.
        let clear_header_mark = plan.real && !crate::runtime::focus::has_body_mark(&plan.ctx);
        let closed = self.header_region(comp, ui, &mut bcx, &frame, plan.regions.header, (trailing, inset, bleed, header_parts));
        if clear_header_mark {
            crate::runtime::focus::clear_body_mark(&plan.ctx);
        }
        plan.close = plan.close.or(closed);
        for stop in after_header {
            crate::runtime::focus::register_stop(&plan.ctx, stop);
        }
    }

    /// The env the body and the end region share, the footer's, and whether the body shows.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn line_step(&mut self, plan: &mut BodyPlan<'_>) {
        let props = plan.props;
        plan.animated = props.collapse.is_some_and(|collapse| collapse.animated);
        plan.is_open = plan.open || (plan.animated && self.presence.visible);
        let enabled = plan.gate.unwrap_or(true);
        // What the body and the end region share: gate, roving group and commands. The body adds its arena,
        // transform and scroll owner; the end region lies outside them.
        if !enabled || props.roving.is_some() {
            let id = plan.id;
            plan.line_env = plan.region_env.derive_local(|scoped| {
                scoped.enabled &= enabled;
                if props.roving.is_some() {
                    scoped.roving = Some(crate::contract::steps::body_group(id));
                }
            });
        }
        // A footer in the end region is part of a column sized from its content: a fill-width child takes its
        // measured width there and shows across the column, so it never sets the column's width. A footer the body
        // places shows across its slot the same way, and so does a footer in its own band under a container that takes
        // its width from its content.
        if props.footer.is_some() {
            let column = footer_in_end(props) || footer_in_body(props) || !self.wide();
            // A footer the body places scrolls with the body, so a control of it that takes the focus out of view is
            // brought into view by the container, as one of the body is.
            let owner = (footer_in_body(props) && plan.scroll.is_some()).then_some(ScrollOwner { id: plan.id, view: false, covered: 0.0 });
            plan.footer_env = plan.region_env.derive_local(|scoped| {
                scoped.content_column |= column;
                // A footer the body places already measures in a region of unbounded height. Other footers need
                // unbounded height here so a tile grid takes the height of its lines in both runs.
                if !footer_in_body(props) {
                    scoped.unbounded.1 = true;
                }
                scoped.scroll_owner = owner.or(scoped.scroll_owner);
            });
        }
        // A container that passes its body on leaves the mark to the container it wraps.
        if plan.real && !props.passes_body {
            crate::runtime::focus::begin_body(&plan.ctx, plan.id);
        }
        // A stack is a content column where its width comes from its content: a content-sized stack in flow, or a
        // held fill-width container. A stack given its width (a rect it is shown at, or a column's width it passes
        // on) is a given column, so the width reaches down through nested stacks.
        plan.content_column = !self.wide() && matches!(props.layout, layout::BodyLayout::Stack);
    }

    /// The end region: in the measuring run before the body, at the region's place; in the real run after it, on the
    /// body's line.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn end_step(&mut self, pass: &mut dyn ContainerPass<'_>, ui: &mut Ui, plan: &mut BodyPlan<'_>) {
        let props = plan.props;
        let share = plan.share(false);
        let (comp, core) = pass.split();
        let mut end_cx = BodyCx::new(
            plan.body_id,
            plan.line_env.view(),
            plan.resolved,
            plan.regions.end,
            &mut *core.memory,
            &mut plan.open,
            plan.gate.as_mut(),
            Some(share),
            plan.id,
            plan.own_window,
        )
        .with_exiting(self.exiting);
        // The end region shares the body's line, above a scroll bar under the body: its children sit on the
        // members' line, from the body's top (a label may stand above the body).
        let mut end = plan.regions.end;
        let mut line = None;
        if plan.real && !end_full_height(props) {
            end.max.y = (end.max.y - plan.bars_inset.y).max(end.min.y);
            let down = plan.body_rect.min.y - end.min.y;
            line = layout::members_line(&plan.ctx, plan.layout_id).map(|line| RowLine {
                centre: line.centre.map(|centre| centre + down),
                height: line.height.map(|height| height + down),
                ..line
            });
            // With the label above the control and no members' line, the region is centred beside the control alone,
            // higher only where it is taller than the control.
            let above = props.label.as_deref().is_some_and(|side| {
                matches!(side.layout, label::FieldLayout::Above | label::FieldLayout::Caption(_)) && side.kind != label::LabelKind::Hidden
            });
            if above && line.is_none() {
                let took = self.measured_end.map_or(0.0, |took| took.y);
                end.min.y = plan.body_rect.min.y.min(end.max.y - took).max(end.min.y);
            }
        }
        // With the footer in it, the end region is a column as wide as the wider of its content and the footer, as the
        // footer is: a fill-width child takes its measured width there and shows across the region, so a last side
        // column takes the room a wider footer leaves beside it and never sets the region's width.
        let in_end = footer_in_end(props);
        let fitted = self.end_fit.filter(|_| !plan.real);
        // Where the container takes its height from its content, the measuring run has no height to give the region: a
        // tile grid in it takes the height of its lines, as in a header.
        let unbounded = !plan.real && !self.given.1;
        let end_env = (fitted.is_some() || in_end || unbounded).then(|| {
            plan.line_env.derive_local(|scoped| {
                scoped.unbounded.1 |= unbounded;
                if let Some(short) = fitted {
                    scoped.rank_short = Some(short);
                }
                scoped.content_column |= in_end;
            })
        });
        let frame = RegionFrame { id: plan.id, rtl: plan.rtl, node: plan.node, env: end_env.as_ref().unwrap_or(&plan.line_env), gap: plan.gap };
        let closed = self.end_region(comp, ui, &mut end_cx, &frame, props, end, line);
        plan.close = plan.close.or(closed);
    }

    /// The body's place beside the regions the measuring run measured so far; the real run placed it with the regions.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn body_region(&mut self, plan: &mut BodyPlan<'_>) {
        if plan.real {
            return;
        }
        let beside = RegionSizes { header: self.header_size, footer: self.measured_footer, end: self.end_size };
        let placed = self.regions(plan.props, plan.inner, plan.pad, plan.room, beside, false);
        (plan.regions.body, plan.regions.beside) = (placed.body, placed.beside);
    }

    /// How far a beside label starts past the row's start edge for the lead slot (`lead_step`): the group's lead column,
    /// or the container's own slot and gap. Zero if neither the group nor the container has a lead, or the label is elsewhere.
    fn lead_reach(ctx: &Context, props: &ContainerProps, tokens: &crate::style::UiTokens) -> f32 {
        if !props.label.as_deref().is_some_and(|side| side.layout == label::FieldLayout::Beside) {
            return 0.0;
        }
        let own = if props.lead { tokens.size.icon.glyph_sm + tokens.space.gap.inline } else { 0.0 };
        layout::ambient_width(ctx, &layout::LEAD, own).unwrap_or(own).max(0.0)
    }

    /// What the label step reads to place the label `side` of a container and its control in the row `at`. The bars of a
    /// scrolling body are placed from it before the label step runs (`control_ahead`), so the two agree.
    fn label_in<'p>(&self, props: &'p ContainerProps, side: &'p label::SideLabel, resolved: &'p Resolved<'_>, at: &LabelRow<'_>) -> LabelIn<'p> {
        let (ctx, id, body) = (at.ctx, at.id, at.body);
        // A row of a group with a lead leaves the lead slot before its label.
        let reach = at.lead_reach.min(body.width().max(0.0));
        let row = if self.frame_rtl { body.with_max_x(body.max.x - reach) } else { body.with_min_x(body.min.x + reach) };
        let content_width = self.sizing(props).content_width();
        LabelIn {
            scope: id,
            owner: id,
            parent: at.node.then_some(id),
            row,
            content_width,
            room: if content_width { layout::ambient_room(ctx).map_or(at.room, |offered| at.room.max(offered)) } else { row.width() },
            content_row: false,
            egui_cell: self.egui_cell,
            text: resolved.label_value,
            side,
            help: props.help.as_deref(),
            enabled: resolved.enabled,
            size: resolved.size,
            control_min: scope::measured_control_min(ctx, id),
            reports_control_min: true,
            leaf: false,
            in_column: self.in_column,
            claims: false,
            status: props.footer.is_some_and(|footer| footer.status),
            tooltip: resolved.tooltip,
            trailing: Vec2::ZERO,
        }
    }

    /// The rect the label step will leave the control in the body rect `body` this pass: all of it without a label.
    /// `room` is the width of the container's room.
    fn control_ahead(&self, props: &ContainerProps, here: &PartsAt<'_>, body: Rect, room: f32) -> Rect {
        let Some(side) = props.label.as_deref() else { return body };
        let ctx = here.ui.ctx();
        // The label step reports the row's lead again: no transcript keeps this read.
        let lead_reach = layout_memory::boundary(ctx, true, || Self::lead_reach(ctx, props, here.tokens));
        let row = LabelRow { ctx, id: here.id, node: false, body, lead_reach, room };
        label::control_ahead(here.ui, here.scope, &self.label_in(props, side, here.resolved, &row)).control
    }

    /// The lead slot of a beside label (`ContainerProps::lead`): a glyph-wide slot at the row's start edge, inside the
    /// container's rect, with the inline gap before the label. Every beside-labelled row of a label group reads the
    /// group's lead column, so when one row has a lead every row's label starts past the slot and the group's labels
    /// keep one column; a group with no lead reserves nothing. The lead's control shows at its glyph's size
    /// (`GlyphRole::Lead`). It runs before the label step, outside the label's scope, so the label names the body's
    /// control.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn lead_step(&mut self, pass: &mut dyn ContainerPass<'_>, ui: &mut Ui, env: &Env, plan: &mut BodyPlan<'_>) {
        let props = plan.props;
        plan.lead_reach = Self::lead_reach(&plan.ctx, props, &env.tokens);
        if !props.lead || plan.lead_reach <= 0.0 {
            return;
        }
        let side = env.tokens.size.icon.glyph_sm;
        let body = plan.regions.body;
        let height = env.control(plan.resolved.size).height;
        let start = if plan.frame_rtl { body.max.x - side } else { body.min.x };
        let slot = Rect::from_min_size(Pos2::new(start, body.min.y), Vec2::new(side, height));
        let share = plan.share(false);
        let (comp, core) = pass.split();
        let mut lead_cx = BodyCx::new(
            plan.body_id,
            plan.line_env.view(),
            plan.resolved,
            slot,
            &mut *core.memory,
            &mut plan.open,
            plan.gate.as_mut(),
            Some(share),
            plan.id,
            plan.own_window,
        )
        .with_exiting(self.exiting);
        let lead_env = plan.line_env.derive_local(|scoped| scoped.glyphs = crate::style::GlyphRole::Lead);
        let frame = RegionFrame { id: plan.id, rtl: plan.rtl, node: plan.node, env: &lead_env, gap: plan.gap };
        let layout = egui::Layout::top_down(egui::Align::Center).with_main_align(egui::Align::Center).with_main_justify(true);
        let builder = egui::UiBuilder::new().max_rect(slot).layout(layout).scope_id(sub(plan.id, "lead"));
        let mut lead_ui = frame.open(ui, builder, frame.gap);
        let installed = Env::install_for(&lead_ui, lead_env.clone());
        comp.fill_lead(&mut lead_ui, &mut lead_cx);
        Env::restore(ui.ctx(), installed);
    }

    /// B2: the body's place beside the regions measured so far, the label step and the body's env.
    // Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
    #[inline(never)]
    fn label_step(&mut self, ui: &mut Ui, env: &Env, core: &CxCore<'_>, plan: &mut BodyPlan<'_>) {
        let props = plan.props;
        let (ctx, id, real) = (&plan.ctx, plan.id, plan.real);
        let beside =
            if real { self.measured_sizes() } else { RegionSizes { header: self.header_size, footer: self.measured_footer, end: self.end_size } };
        let line = shared_line(props, beside);
        // A row given its height sets its line at the middle of its band: the line is as high as the band.
        plan.line = if self.centres_line(props) { Some(line.unwrap_or(0.0).max(plan.regions.body.height())) } else { line };
        plan.body_rect = plan.regions.body;
        if let Some(side) = props.label.as_deref() {
            let row = LabelRow { ctx, id, node: plan.node, body: plan.regions.body, lead_reach: plan.lead_reach, room: plan.room.x };
            let input = self.label_in(props, side, plan.resolved, &row);
            let placed = label::run(ui, env, &input, None);
            (plan.body_rect, plan.label_rect, plan.caption) = (placed.control, placed.label, placed.caption);
            plan.label_input = Some(input);
        }
        plan.ran_top = plan.body_rect.min.y;
        plan.label_extra = label_extra_of(plan.regions.body, plan.body_rect, plan.label_rect, plan.frame_rtl);
        // The body's control shows an inside label in its slot, in the measuring run and the real run alike.
        let inside = props.label.as_deref().and_then(|side| label::inside(env.view(), side, core.resolved.enabled));
        // In an inspector the control beside its label fills the width the label leaves, and so does a form's select
        // or text field under `FormControls::Fill`.
        let beside = props.label.as_deref().is_some_and(|side| side.layout == label::FieldLayout::Beside);
        let cell_fills = match env.values.get::<label::LabelScheme>() {
            _ if !beside => crate::runtime::env::CellFill::Own,
            label::LabelScheme::Inspector => crate::runtime::env::CellFill::Every,
            label::LabelScheme::Form if env.values.get::<label::FormControls>() == label::FormControls::Fill => crate::runtime::env::CellFill::Fields,
            _ => crate::runtime::env::CellFill::Own,
        };
        let (room, content_column, scroll, beside, label_width) =
            (plan.room, plan.content_column, plan.scroll, plan.regions.beside, plan.label_extra.x);
        let (first_body, layout_id) = (plan.first.1, plan.layout_id);
        // The slot of a footer the body places takes the size the measuring run's footer took.
        let footer_slot = footer_in_body(props)
            .then(|| FooterSlotOf { owner: id, size: if real { self.measured_footer } else { self.footer_size.unwrap_or(Vec2::ZERO) } });
        plan.body_env = Some(plan.line_env.derive_local(|scoped| {
            self.scope_body(
                scoped,
                props,
                id,
                BodyScope { room, real, content_column, scroll, label_width, caption: plan.caption, beside, layout: layout_id },
            );
            // The body sees the panel around the container through the transform it is shown through.
            if let (Some(transform), Some(panel)) = (props.transform, scoped.panel) {
                let body = areas::body_transform(plan.body_rect.min, transform.scale, transform.offset);
                let parent = ui.layer_id();
                scoped.panel = Some(panel.seen_from(areas::body_layer(parent, id), areas::layer_to_screen(ctx, parent), body));
            }
            scoped.inside_label = inside.map(|inside| inside as crate::runtime::env::Held);
            if props.label.is_some()
                && let Some(view) = env.lazy.filter(|view| view.whole_rows)
            {
                scoped.hold_strip_row(view, view.rect_from(ui, plan.rect));
            }
            scoped.cell_fills = cell_fills;
            if footer_slot.is_some() {
                scoped.footer_slot = footer_slot;
            }
            // A scrolling body shows its first child wherever the view is: the container has no first line there.
            scoped.first_line = (!real && scroll.is_none()).then_some(first_body);
        }));
    }

    /// B3: the body region, on the body layer when the container transforms its body.
    #[expect(clippy::expect_used, reason = "the label step sets the body env before the body step")]
    // Kept out of `content_in`: opt-level 2 inlines it there, so the header's and footer's locals would stay on the stack
    // while the body's children run.
    #[inline(never)]
    fn body_step(&mut self, comp: &mut dyn ContainerView, ui: &mut Ui, env: &Env, core: &mut CxCore<'_>, plan: &mut BodyPlan<'_>) {
        let props = plan.props;
        let body_env = plan.body_env.as_ref().expect("the label step ran");
        let reveal_clip = (plan.animated && self.presence.t < 1.0).then(|| {
            let body_rect = plan.body_rect;
            Rect::from_min_max(body_rect.min, Pos2::new(body_rect.max.x, body_rect.min.y + self.body_height() * self.presence.t))
        });
        let least = props.least_height.map_or(0.0, |least| least.points(&env.tokens));
        // A row that centres its line sets its children on the middle of its least height, as on a line it shares.
        let centred = props.center_line && least > 0.0 && super::size::unwrapped_row(props);
        let (shared, least) = if centred { (Some(plan.line.unwrap_or(0.0).max(least)), 0.0) } else { (plan.line, least) };
        let run = BodyRun {
            ctx: &plan.ctx,
            id: plan.id,
            body_id: plan.body_id,
            layout_id: plan.layout_id,
            rtl: plan.rtl,
            node: plan.node,
            real: plan.real,
            gap: plan.gap,
            room_x: plan.room.x,
            scroll: plan.scroll,
            layout: &props.layout,
            line: layout::BodyLine { shared, least },
            columns: LabelColumns::of(props, !self.wide() && !self.held(props, env)),
            env: body_env,
            reveal_clip,
            view_clip: props.scroll_owner && props.transform.is_none(),
        };
        let body_rect = plan.body_rect;
        let share = plan.share(false);
        let mut bcx = BodyCx::new(
            plan.body_id,
            body_env.view(),
            plan.resolved,
            body_rect,
            &mut *core.memory,
            &mut plan.open,
            plan.gate.as_mut(),
            Some(share),
            plan.id,
            plan.own_window,
        )
        .with_exiting(self.exiting);
        let mut bars = Vec2::ZERO;
        let mut end = |ui: &mut Ui, bcx: &mut BodyCx<'_>| comp.fill_body_end(ui, bcx);
        self.body_size = match props.transform {
            Some(transform) => self.run_transformed(&run, ui, (transform, core.root_sense, plan.rect, body_rect), &mut bcx, &mut bars, &mut end),
            None => self.run_body(&run, ui, body_rect, &mut bcx, &mut bars, &mut end),
        };
        plan.close = plan.close.or(bcx.close_requested());
        plan.bars_inset = bars;
    }

    /// The body region on its own layer, under the container's transform. The measuring run lays the body out on the
    /// layer the real run shows it on.
    // Kept out of `body_step`: opt-level 2 inlines it there, so its layer's locals would stay on every body's stack.
    #[inline(never)]
    fn run_transformed(
        &mut self,
        run: &BodyRun<'_>,
        ui: &mut Ui,
        (transform, root_sense, rect, body_rect): (craft_behavior::CanvasTransform, craft_behavior::Sense, Rect, Rect),
        bcx: &mut BodyCx<'_>,
        bars: &mut Vec2,
        end: &mut dyn FnMut(&mut Ui, &mut BodyCx<'_>),
    ) -> Option<Vec2> {
        let parent = ui.layer_id();
        let layer = areas::body_layer(parent, run.id);
        let tf = areas::body_transform(body_rect.min, transform.scale, transform.offset);
        if !run.real {
            // Coordinate reads during sizing need the current mapping. Restore it afterward because egui keeps
            // layer transforms across frames, and a sizing run may never show the layer.
            return areas::with_layer_transform(run.ctx, layer, tf, || {
                self.run_body(run, &mut measure_layer_ui(ui, layer, body_rect), body_rect, bcx, bars, end)
            });
        }
        if self.props.arena {
            crate::primitives::sensing::set_layer(run.ctx, ArenaId::new(run.id), layer);
        }
        let forward = areas::Forward { root: run.id, sense: response::to_egui(root_sense), rect: rect.intersect(ui.clip_rect()) };
        let body_layer =
            areas::BodyLayer { parent, layer, transform: tf, at: body_rect.min, clip: body_rect.intersect(ui.clip_rect()), forward: Some(forward) };
        areas::show_body_layer(run.ctx, body_layer, |area_ui| self.run_body(run, area_ui, body_rect, bcx, bars, end))
    }

    /// The body region's run at `at` in `parent`: its `Ui`, its layout and the label columns its rows share, then the
    /// body-end hook `end`. Returns the size the body took.
    fn run_body(
        &mut self,
        run: &BodyRun<'_>,
        parent: &mut Ui,
        at: Rect,
        bcx: &mut BodyCx<'_>,
        bars: &mut Vec2,
        end: &mut dyn FnMut(&mut Ui, &mut BodyCx<'_>),
    ) -> Option<Vec2> {
        let mut body_ui = body_ui(run, parent, at);
        let installed = Env::install_for(&body_ui, run.env.clone());
        let mut labels = LabelsFound::default();
        // The size the body took: a scrolling body takes the visible part of its content, since its region is a
        // child that allocates nothing in `body_ui`.
        let took = match run.scroll {
            Some(scroll) => self.run_scrolled(run, scroll, &mut body_ui, at, bcx, &mut labels, bars),
            // A row that places its block itself asks for its children's width, not the room it spans.
            None => {
                let (body, settle) = (&mut *self.body, &self.settle);
                let body_id = body_ui.unique_id();
                let (_, natural) = layout::run_body_measured(&mut body_ui, run.env, run.layout_id, run.layout, run.gap, run.line, |ui| {
                    shared_labels(ui, (run.id, run.layout_id), run.columns, run.room_x, settle.clone(), &mut labels, |ui| {
                        if run.real && run.node && ui.unique_id() != body_id {
                            crate::runtime::egui::access::note_layout_body(ui.ctx(), ui.unique_id());
                        }
                        body(ui, bcx)
                    })
                });
                natural.map(|width| Vec2::new(width, body_ui.min_rect().height()))
            }
        };
        // The body-end hook runs in the body's own column below its layout and scroll region, outside the shared label
        // columns, so it lies under the body and above the footer in every footer place: beside an `EndTop` footer
        // column too. A scrolling body's region allocates nothing in `body_ui`, so the hook starts below the part it
        // shows.
        if run.scroll.is_some() {
            crate::runtime::egui::alloc::space(&mut body_ui, Vec2::new(0.0, took.map_or(0.0, |size| size.y)));
        }
        let before = body_ui.min_rect().height();
        end(&mut body_ui, bcx);
        let ended = body_ui.min_rect().height() - before;
        let took = took.map(|size| Vec2::new(size.x, size.y + ended));
        Env::restore(run.ctx, installed);
        let took = took.unwrap_or_else(|| body_ui.min_rect().size());
        self.body_took(run, took, labels)
    }

    /// What the body took, as its container counts it, and what its rows found of the label columns.
    fn body_took(&mut self, run: &BodyRun<'_>, took: Vec2, labels: LabelsFound) -> Option<Vec2> {
        // A content-sized column of rows takes, in a measuring run, the width they take at its group's widest
        // label: the rows measured before the widest one measured against a narrower column.
        let wide = self.wide();
        let stacked = matches!(run.layout, layout::BodyLayout::Stack) && !wide;
        let took = match labels.extent.filter(|_| stacked && !run.real) {
            Some(width) => Vec2::new(took.x.max(width), took.y),
            None => took,
        };
        // A content-sized body hands its rows' reaches on to the group around once its measure is known.
        if !run.real && !wide {
            self.reached = labels.reached.map(|reached| (reached, !matches!(run.layout, layout::BodyLayout::Stack)));
        }
        if !run.real {
            self.unsettled = labels.unsettled;
        }
        Some(took)
    }

    /// A scrolling body's run: its content lies in a region of its own, offset by the view, and only the run that
    /// lays the content out for the view places its children. Returns the visible part of what the content took.
    #[allow(clippy::too_many_arguments, reason = "the body region's run, its scroll, its `Ui` and the three results it writes")]
    // A scrolling body's second `Ui` and view; opt-level 2 inlines it into `run_body`, where every body would hold them.
    #[inline(never)]
    fn run_scrolled(
        &mut self,
        run: &BodyRun<'_>,
        scroll: Scroll,
        body_ui: &mut Ui,
        at: Rect,
        bcx: &mut BodyCx<'_>,
        labels: &mut LabelsFound,
        bars: &mut Vec2,
    ) -> Option<Vec2> {
        let mut region = self.scroll_region(run, scroll, body_ui, at);
        // An enclosing field labels the viewport, whose first line stays at its top. The
        // scrolled descendants would otherwise report a moving baseline and displace the
        // viewport itself. Labels opened inside the scroll region still line up normally.
        if run.real && scroll.vertical_on() && self.last_extent.1 > region.seen.height() + 0.5 && scope::in_label(run.ctx) {
            let env = crate::primitives::text::TextEnv {
                tokens: &run.env.tokens,
                direction: run.env.text_direction,
                ink: crate::style::ink_color(&run.env.tokens, run.env.ink),
                fonts: crate::fonts::stack_facts(run.ctx),
            };
            let line = crate::primitives::TextRun::new("x").layout(run.ctx, &env, f32::INFINITY);
            scope::record_line(run.ctx, region.seen, Some(region.seen.top() + line.first_baseline), None);
        }
        let (body, settle) = (&mut *self.body, &self.settle);
        layout::run_body_measured(&mut region.ui, &region.env, run.layout_id, run.layout, run.gap, run.line, |ui| {
            shared_labels(ui, (run.id, run.layout_id), run.columns, run.room_x, settle.clone(), labels, |ui| body(ui, bcx))
        });
        self.scrolled(run, scroll, at, region, bars)
    }

    /// The region a scrolling body's content lies in this run, and the view it shows.
    fn scroll_region(&mut self, run: &BodyRun<'_>, scroll: Scroll, body_ui: &mut Ui, at: Rect) -> ScrollRegion {
        let (ctx, id, rtl) = (run.ctx, run.id, run.rtl);
        let off = self.offset;
        let big = crate::contract::MAX_EXTENT;
        let last = Vec2::new(self.last_extent.0, self.last_extent.1);
        let inset = overflow_inset(scroll, last, at.size(), self.thickness());
        let shows = view_within(scroll, last, at, self.thickness());
        let whole_rows = shows != at;
        let seen = self.seen_view(scroll, at);
        let (width, height) = (if scroll.horizontal_on() { big } else { seen.width() }, if scroll.vertical_on() { big } else { seen.height() });
        let Vec2 { x, y } = placed_offset(off, ctx.pixels_per_point());
        let x = if scroll.horizontal_on() { x } else { 0.0 };
        let min_x = if rtl { seen.max.x - width + x } else { seen.min.x - x };
        let max = Rect::from_min_size(Pos2::new(min_x, seen.min.y - y), Vec2::new(width, height));
        let layout_of = *body_ui.layout();
        let mut region_ui = alloc::child(body_ui, UiBuilder::new().scope_id(sub(id, "scroll_region")).layout(layout_of).max_rect(max));
        // Content that scrolls along both axes runs on past both lanes: cut there, it neither paints under a bar nor takes
        // its presses. Content laid out beside its one bar keeps what it paints past its edge, as a focus ring.
        let clip = if scroll.horizontal_on() && scroll.vertical_on() { seen } else { shows };
        region_ui.set_clip_rect(clip.intersect(body_ui.clip_rect()));
        // The view this pass shows, where this run lays the content out.
        let shown = self.view_offset;
        let shift = Vec2::new(
            if scroll.horizontal_on() { (shown.x - off.x) as f32 * if rtl { -1.0 } else { 1.0 } } else { 0.0 },
            if scroll.vertical_on() { (shown.y - off.y) as f32 } else { 0.0 },
        );
        let view = crate::runtime::lazy::View {
            owner: id,
            rect: seen.translate(shift),
            content: max,
            down: if scroll.vertical_on() { y } else { 0.0 },
            layer: region_ui.layer_id(),
            axes: (scroll.horizontal_on(), scroll.vertical_on()),
            whole_rows,
            rtl,
            no_room_x: false,
        };
        // Only the run that lays the content out for the view places its children; a measure lays it out for its
        // own question.
        let lays_out = run.real && !crate::runtime::measure::active(ctx);
        if lays_out {
            crate::runtime::lazy::begin(ctx, view, self.anchor.map(|anchor| anchor.child), self.glide.map(|glide| glide.child));
        }
        // The children fill what the view shows: the width the body was offered counts the bar's lane, so a child that
        // fills the offered width would lie under the bar.
        let env = run.env.derive_local(|scoped| {
            scoped.lazy = Some(view);
            if let Some(offered) = scoped.offered.as_mut() {
                *offered = (*offered - inset.x).max(0.0);
            }
            if let Some(least) = scoped.shown_least.as_mut() {
                *least = (*least - inset.x).max(0.0);
            }
        });
        let installed = Env::install_for(&region_ui, env.clone());
        ScrollRegion { ui: region_ui, env, installed, seen, max, shown, lays_out, laid_for: (inset, shows) }
    }

    /// After a scrolling body's content ran: the anchor and glide follow what it placed, and the body takes what the
    /// view shows of it.
    fn scrolled(&mut self, run: &BodyRun<'_>, scroll: Scroll, at: Rect, region: ScrollRegion, bars: &mut Vec2) -> Option<Vec2> {
        let (ctx, id) = (run.ctx, run.id);
        let ScrollRegion { ui: region_ui, installed, seen, max, shown, lays_out, laid_for, .. } = region;
        Env::restore(ctx, installed);
        let content = region_ui.min_rect().size();
        let placed = lays_out.then(|| crate::runtime::lazy::placed(ctx, id));
        // The room past the end is measured from the last child's start: this run's where it placed the children, else
        // the last real run's.
        let last_start = match &placed {
            Some(placed) => {
                let starts = ChildStarts::of(placed, placed_offset(shown, ctx.pixels_per_point()), seen.size());
                let last = starts.last();
                self.child_starts = Some(starts);
                last
            }
            None => MemoryStage::peek_session::<ScrollState>(ctx, sub(id, "scroll")).starts.last(),
        };
        // Everything that bounds or sizes the scroll reads the content with that room.
        let extent = content + past_end_room(scroll, content, seen.size(), last_start);
        if let Some(placed) = placed {
            crate::contract::run::draw_bar_rules(&region_ui, &placed.line);
            let keeps = !self.scroll_bound && !self.follows_end;
            follow_anchor(ctx, (&placed, scroll, keeps), (extent, seen.size()), (&mut self.offset, self.offset_at_read), &mut self.anchor);
            aim_glide(&mut self.glide, placed.reveal, shown, (extent, seen.size()), scroll);
            if self.glide.is_some_and(|glide| glide.to != Some(Vec2::new(shown.x as f32, shown.y as f32))) {
                repaint::request(ctx);
            }
        }
        if run.real {
            crate::runtime::egui::widgets::note_scroll_region(ctx, region_ui.clip_rect(), region_ui.min_rect().intersect(max));
        }
        self.extent = Some(extent);
        // A measuring run whose content leaves another view than the one it laid the content out for runs again there.
        // Content laid out beside the vertical bar's lane that overflows by less than a view may fit at the full width.
        // Each measuring sweep sets both, so the last of the sweeps that settle a label column decides them.
        if !run.real {
            let leaves = (overflow_inset(scroll, extent, at.size(), self.thickness()), view_within(scroll, extent, at, self.thickness()));
            let shown = laid_for.1.height();
            self.view_moves = (leaves != laid_for).then_some((extent.x, extent.y));
            self.lane_overflows = (leaves == laid_for && laid_for.0.x > 0.0 && extent.y - shown < shown).then_some((extent.x, extent.y));
        }
        // Along an axis it scrolls the body took what the view shows; along the other it took its content.
        *bars = overflow_inset(scroll, extent, at.size(), self.thickness());
        // Strips take their height from the view: a body that overflows takes all of its room.
        let strips = strips_of(scroll, extent, at, self.thickness()).map_or(0.0, |(back, forward)| back.height() + forward.height());
        let took = extent + *bars + Vec2::new(0.0, strips);
        Some(Vec2::new(
            if scroll.horizontal_on() { took.x.min(at.width()) } else { took.x },
            if scroll.vertical_on() { took.y.min(at.height()) } else { took.y },
        ))
    }

    /// After the body: a measuring run decides the label again from the control's reported minimum, and the body's
    /// size counts the label column.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn after_body(&mut self, ui: &mut Ui, env: &Env, plan: &mut BodyPlan<'_>) {
        let (props, ctx, real) = (plan.props, &plan.ctx, plan.real);
        if let Some(bracket) = props.bracket {
            let took = layout::take_bracket(ctx, plan.layout_id);
            if let (true, crate::contract::Bracket::Linked, Some(took)) = (real, bracket, took) {
                paint_bracket(ui, env, &took, plan.rtl);
            }
        }
        // A measuring run decided the label before the control reported its minimum width: it decides again
        // from the minimum this run recorded, so the extent it measures is the one the real run lays out.
        let mut read = None;
        if let (false, Some(input)) = (real, plan.label_input.as_mut()) {
            input.control_min = scope::open_control_min(ctx, plan.id);
            // The footer starts under the control column this decision gives, not the one before the control
            // reported its minimum.
            let placed = label::control_after(ui, env, input);
            (plan.body_rect, plan.label_rect, plan.caption) = (placed.control, placed.label, placed.caption);
            plan.label_extra = label_extra_of(plan.regions.body, plan.body_rect, plan.label_rect, plan.frame_rtl);
            read = placed.column.filter(|_| scope::open_control_wraps(ctx, plan.id));
        }
        if let Some(size) = &mut self.body_size {
            // A control that wraps at its width, placed past the group's label column, keeps the lines it measured
            // while the control is at least as wide as they took: lines broken greedily break the same at any width
            // from their widest up. A group whose column ends wider than that measures the row again at it.
            if let Some((column, width)) = &read {
                layout::note_beside(ctx, column, width + (plan.body_rect.width() - size.x).max(0.0));
            }
            // A labelled row of a bracketed row reports where its control lies: the bracket runs from it.
            if let (Some(row), Some(_)) = (env.bracket, props.label.as_deref()) {
                let body = plan.body_rect;
                let left = if plan.rtl { body.max.x - size.x } else { body.min.x };
                layout::report_bracket_control(ctx, row, Rect::from_min_size(egui::pos2(left, body.min.y), *size), plan.frame_rtl);
            }
            // A label after the control counts the height it reaches below the body the control took, not below the
            // row: a measuring run's row can be taller than its body, and a label that wraps there is taller than it.
            let after = plan.label_rect.is_positive() && props.label.as_deref().is_some_and(|side| side.layout == label::FieldLayout::After);
            let label_extra = if after {
                let control = Rect::from_min_size(plan.body_rect.min, Vec2::new(plan.body_rect.width(), size.y));
                label_extra_of(plan.regions.body, control, plan.label_rect, plan.frame_rtl)
            } else {
                plan.label_extra
            };
            // A body beside its label in a content-sized column of rows reports how far it reaches past the label
            // column, so that column's container measures its rows at the widest label.
            let beside = |side: &&label::SideLabel| side.layout != label::FieldLayout::After && label_extra.x > 0.0 && label_extra.y <= 0.0;
            if let (false, true, Some(side)) = (real, env.content.0, props.label.as_deref().filter(beside)) {
                let column = if matches!(side.kind, label::LabelKind::Glyph(_)) { layout::GLYPHS } else { layout::LABELS };
                // A row that leaves the lead slot sits after the lead column too.
                let columns = if plan.lead_reach > 0.0 { vec![layout::LEAD, column] } else { vec![column] };
                layout::report_beyond(ctx, &columns, label::label_gap(env) + size.x + self.adjusted_pad.reach);
            }
            *size += label_extra;
            // A beside label can wrap below its control. Its full height is part of the row's measured extent.
            if props.label.as_deref().is_some_and(|side| side.layout == label::FieldLayout::Beside) && plan.label_rect.is_positive() {
                let label_bottom = plan.label_rect.bottom() - plan.regions.body.top();
                if label_bottom.is_finite() {
                    size.y = size.y.max(label_bottom);
                }
            }
            // A caption above the control counts whole toward the container's width, so a row never narrows the
            // field below it.
            size.x = size.x.max(plan.caption);
            if let (false, true, Some(side)) = (real, env.content.0, props.label.as_deref()) {
                label::report_after_reach(ctx, env, side, (plan.regions.body, plan.body_rect), size.x + self.adjusted_pad.reach);
            }
        }
        self.view = Some(plan.body_rect);
    }

    /// The label scope covers the body only: footer controls are not the field's controls. A measuring run registers
    /// no control, so it leaves the facts the real run records alone; it finds the container's first line.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn close_label(&mut self, plan: &mut BodyPlan<'_>) {
        let (ctx, id) = (&plan.ctx, plan.id);
        if plan.props.label.is_some() {
            if plan.real {
                scope::finish(ctx, id, None);
            } else {
                scope::discard(ctx, id);
            }
        }
        if !plan.real {
            self.first_line = first_line_found(ctx, plan.first, plan.rect.min.y, plan.body_rect.min.y - plan.ran_top);
        }
    }

    /// A footer the body places: a measuring run of an open body measures it before the body, in a content column of
    /// unbounded room, so it takes its content's size and the slot takes that; the real run takes the size from the
    /// measuring run's record and draws the footer in the slot after the body, in the footer step.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn footer_slot_step(&mut self, pass: &mut dyn ContainerPass<'_>, ui: &mut Ui, plan: &mut BodyPlan<'_>) {
        if plan.real {
            crate::contract::footer_slot::clear(&plan.ctx, plan.id);
            return;
        }
        if !plan.is_open {
            return;
        }
        // Right to left the content starts at the right edge, which must be finite to give the content a width: the room
        // is as wide as a scrolling region there, as the body's is (`regions`).
        let width = if plan.rtl { crate::contract::MAX_EXTENT } else { f32::INFINITY };
        let at = Rect::from_min_size(plan.regions.body.min, Vec2::new(width, f32::INFINITY));
        let mut footer_ui = plan.frame().region(ui, "footer", at);
        let share = plan.share(false);
        let (comp, core) = pass.split();
        let mut bcx = BodyCx::new(
            plan.body_id,
            plan.region_env.view(),
            plan.resolved,
            at,
            &mut *core.memory,
            &mut plan.open,
            plan.gate.as_mut(),
            Some(share),
            plan.id,
            plan.own_window,
        );
        let installed = Env::install_for(&footer_ui, plan.footer_env.clone());
        comp.fill_footer(&mut footer_ui, &mut bcx);
        Env::restore(&plan.ctx, installed);
        plan.close = plan.close.or(bcx.close_requested());
        self.footer_size = Some(self.region_size(&footer_ui));
    }

    /// B4: the footer region. A footer the body places is drawn at the slot the body showed, keeping the size it
    /// measured before the body: it stretched to its cell, not to the footer.
    // Kept out of `content_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    #[inline(never)]
    fn footer_step(&mut self, pass: &mut dyn ContainerPass<'_>, ui: &mut Ui, env: &Env, plan: &mut BodyPlan<'_>) {
        let props = plan.props;
        let in_body = footer_in_body(props);
        let slot = (in_body && plan.real).then(|| crate::contract::footer_slot::take(&plan.ctx, plan.id)).flatten();
        if in_body {
            debug_assert!(
                !(plan.real && plan.is_open) || slot.is_some(),
                "a container whose footer stands in its body (FooterPlace::Body) shows one FooterSlot in it"
            );
            if plan.real {
                self.footer_size = Some(self.measured_footer);
            }
            if slot.is_none() {
                return;
            }
        }
        let (mut footer_rect, offset) = match slot {
            Some(slot) => (slot, 0.0),
            None => self.place_footer(props, &mut plan.regions, plan.inner, plan.body_rect, plan.frame_rtl),
        };
        // The region's size counts the rule's band, the gap and the inset (they are part of what the footer took), so
        // the content starts below the band and the gap and stays the inset away from the sides and the foot.
        let lead = footer_gap_of(props, self.container_look(), &env.tokens);
        let inset = props.footer.map_or(0.0, |footer| pad_of(&env.tokens, footer.inset));
        let (rule_over, rule_under) = if footer_rule_under(props) { (0.0, self.rules.footer) } else { (self.rules.footer, 0.0) };
        footer_rect.min.y += rule_over + lead;
        footer_rect.max.y = (footer_rect.max.y - inset - rule_under).max(footer_rect.min.y);
        footer_rect.min.x += inset;
        footer_rect.max.x = (footer_rect.max.x - inset).max(footer_rect.min.x);
        let mut footer_ui = plan.frame().region(ui, "footer", footer_rect);
        // A footer in the body shows only where the body's view does.
        if let (Some(_), Some(view)) = (slot, self.view) {
            footer_ui.set_clip_rect(view.intersect(footer_ui.clip_rect()));
        }
        let frame = self.frame_size(props, &env.tokens, top_band(props, &plan.ctx, plan.id, &env.tokens));
        let (header, end) = (self.measured_header.unwrap_or(Vec2::ZERO), self.measured_end.unwrap_or(Vec2::ZERO));
        let height = self.regions_size(props, Vec2::ZERO, header, self.measured_footer, end).y;
        let retry = footer_in_end(props) && (self.squeezed || self.measured_footer.y > 0.0 && height + frame.y > self.room.y);
        let share = plan.share(false);
        let (comp, core) = pass.split();
        let mut bcx = BodyCx::new(
            plan.body_id,
            plan.region_env.view(),
            plan.resolved,
            footer_rect,
            &mut *core.memory,
            &mut plan.open,
            plan.gate.as_mut(),
            Some(share),
            plan.id,
            plan.own_window,
        )
        .with_footer_fit(self.squeezed, retry);
        let installed = Env::install_for(&footer_ui, plan.footer_env.clone());
        comp.fill_footer(&mut footer_ui, &mut bcx);
        Env::restore(&plan.ctx, installed);
        plan.close = plan.close.or(bcx.close_requested());
        let mut took = self.region_size(&footer_ui);
        // The footer's width counts from the container's edge, past the column it starts after.
        if took.x > 0.0 {
            took.x += offset + 2.0 * inset;
        }
        // A footer that drew nothing takes no band, gap or rule: a rule over nothing would part the body from empty room.
        if took.y > 0.0 {
            took.y += lead + inset + self.rules.footer;
        }
        if slot.is_none() {
            self.footer_size = Some(took);
        }
    }

    /// The open and gate state the regions left, the scroll bars, the surface at the final rect and the rules.
    // Kept out of the recursive frame above it: opt-level 2 inlines it there, so its locals stay on the stack while children run.
    #[inline(never)]
    fn finish_content(&mut self, ui: &mut Ui, env: &Env, pass: &dyn ContainerPass<'_>, plan: &BodyPlan<'_>) {
        let props = plan.props;
        self.open = plan.open;
        self.gate = plan.gate;
        if plan.close.is_some() {
            self.close = true;
            self.reason = self.reason.or(plan.close);
        }
        if plan.is_open && plan.scroll.is_some() {
            self.paint_scroll_bars(ui, pass, props, plan.rtl, env);
        }
        // The surface at the final rect, then the rules.
        if let Some(kind) = props.surface {
            let rect = if props.surface_below_header {
                // Keep the surface inside the component's content rect: the header row stays transparent, and a
                // component style that adds padding must not have the body surface fill it.
                let content = Rect::from_min_max(plan.inner.min - plan.pad, plan.inner.max + plan.pad);
                let top = plan.regions.header.max.y.clamp(content.min.y, content.max.y);
                Rect::from_min_max(Pos2::new(content.min.x, top), content.max)
            } else {
                plan.rect
            };
            plan.surface_slot.paint(&env.tokens, kind, rect, env.direction, props.framed_surface);
        }
        let look = self.container_look();
        let own = props.header.and_then(|header| header.fill);
        let fill = look.header_fill.map(|fill| fill.egui()).or_else(|| own.and_then(|band| band_color(&env.tokens, band)));
        if let (Some(band), Some(fill)) = (plan.regions.band, fill) {
            let style = surface_style(&env.tokens, props.surface.unwrap_or(SurfaceKind::Panel));
            let radius = look.header_radius.unwrap_or(CornerRadius { sw: 0, se: 0, ..style.radius });
            ui.painter().set(plan.band_slot, Shape::rect_filled(band, radius, fill));
        }
        let core = pass.core();
        paint_rules(ui, (env, &plan.region_env), look, &plan.regions, &self.rules, core.flow_gap, core.clip);
        paint_edge_rule(ui, props, env, look.rule, plan.rect);
        super::window::paint_corner_marks(ui, props, env, pass.core());
    }
}

/// The row a container's label and its control share, as `BodyHooks::label_in` reads it.
struct LabelRow<'r> {
    ctx: &'r Context,
    id: Id,
    /// The container has a node of its own in AccessKit.
    node: bool,
    /// The body rect of the regions, the lead slot included.
    body: Rect,
    /// How far the label starts past the row's start edge (`BodyHooks::lead_reach`).
    lead_reach: f32,
    /// The width of the container's room.
    room: f32,
}

/// The invisible sizing-pass `Ui` a measuring sweep of container `id` lays its regions out in.
// Not inlined, as `body_ui`.
#[inline(never)]
fn measure_ui(ctx: &Context, id: Id, layer: areas::LayerKey, rect: Rect) -> Box<Ui> {
    // A dialog measured for its own window can then be shown on a layer in the same pass.
    // Only the invisible sizing UIs need distinct ids. Their children keep the container's scope.
    Box::new(Ui::new(ctx.clone(), sub(id, ("measure", layer)), UiBuilder::new().layer_id(layer).max_rect(rect).sizing_pass().invisible()))
}

/// What the room and reuse decision of a measuring run leaves for the run itself. It lives on the heap: the measuring
/// run's frame holds it while the regions' children run.
struct MeasurePlan {
    ctx: Context,
    id: Id,
    /// The inputs the run's record is kept under.
    key: MeasureKey,
    tolerance: f32,
    /// The container's padding on both sides, along each axis.
    pad: Vec2,
    /// The body scrolls vertically: it takes at most the room's height.
    vertical: bool,
    /// The body shares a scrolling view along y.
    scrolled_share: bool,
    /// A record this pass or a kept transcript holds, and whether this pass's run left it.
    reused: Option<(Vec2, bool)>,
}

impl BodyHooks<'_> {
    /// The room of a measuring run, and whether the body shares a scrolling view; `Err` with the extent when no run is
    /// needed.
    // Kept out of `measured_extent_in`: opt-level 2 inlines it there, and every child of the body runs under that frame.
    // The same holds for `measure_plan` and the measuring runs below.
    #[inline(never)]
    fn measure_room(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>) -> Result<bool, Vec2> {
        let props = &self.props;
        // A mount outside the flow takes no room in a parent's sizing pass, so its regions run only when it is
        // measured itself. A pane as large as its content takes its extent in the flow.
        let flows = match &props.mount {
            Mount::Inline => true,
            Mount::Pane(pane) => pane.content_extent,
            _ => false,
        };
        if !flows && at.ui.is_sizing_pass() {
            return Err(self.extent_in(pass.view().container_props(), at.ui, at.place, at.at, pass.core().id, at.scx));
        }
        let (comp, core) = pass.split();
        let id = core.id;
        let open = if self.open_given {
            self.open
        } else {
            let open = open_now(comp, &mut *core.memory, id, props);
            note_owner_open(&core.ctx, props, id, open);
            open && !crate::runtime::overlay::close_ends(&core.ctx, id)
        };
        let flows = matches!(at.at, ShowAt::Flow) && in_flow(comp.container_props());
        let weight = comp.fill_weight();
        self.measure_open_room(at, id, open, flows, weight)
    }

    /// `measure_room` once the body knows whether it is open; `weight` is the body's fill weight (`weight_of`).
    fn measure_open_room(&mut self, at: &Measuring<'_, '_>, id: Id, open: bool, flows: bool, weight: f32) -> Result<bool, Vec2> {
        let props = Arc::clone(&self.props);
        self.open = open || self.shown_closed;
        self.open_at_read = self.open;
        // An animated collapse shows a share of the full body height, so the body is measured while any of it shows.
        let shows = self.open || (props.collapse.is_some_and(|collapse| collapse.animated) && self.presence.visible);
        self.presence = Presence { t: f32::from(u8::from(shows)), visible: shows, exiting: false };
        self.measured_body = None;
        self.measured_header = None;
        self.measured_footer = Vec2::ZERO;
        self.measured_end = None;
        self.measured_controls = None;
        // The measuring run lays a scrolling body's content out at the width the real run of this pass gives it: beside
        // the bars the kept content extent asks for, so the records it leaves serve that run.
        self.last = BodyView::default();
        self.offset = ScrollPos::default();
        self.region_gap = gap_of(&at.env.tokens, Gap::Tight);
        self.end_gap = end_gap_of(&props, self.container_look(), &at.env.tokens);
        self.header_gap = header_gap_of(&props, self.container_look(), &at.env.tokens);
        let start = layout::flow_start(at.ui.ctx(), at.env);
        self.after_rule = start == Some(true);
        self.rules = RuleBands::of(&props, at.env, self.container_look(), (crate::runtime::egui::scale::pixels_per_point(at.ui.ctx()), start));
        self.most_width = most_of(&at.env.tokens, props.most_width);
        // A body a role's width wide measures in that width at any width it is asked at.
        // One the row narrows measures as a content-sized body in the row's least measure.
        let role_room = props.sizing.role_width().is_some() && !(props.sizing.role_width_narrows() && at.env.least);
        self.room = match at.width.filter(|_| !role_room) {
            Some(width) => Vec2::new(width, props.room_height.unwrap_or(f32::INFINITY)),
            None => self.mount_room(&props, (at.ui, at.place), id, at.at, at.scx.tokens),
        };
        self.given = self.given_axes(&props, at.env, at.at, at.width);
        self.content_capped = self.capped(&props, at.env, at.at);
        self.given.1 |= self.given_room(&props, at.env, at.at, at.ui.ctx(), id);
        self.fixed_height = self.fixed_height(&props, at.at);
        self.scroll_room = self.passes_scroll_room(&props, (at.ui, at.place), at.at);
        // The room round a ruled header comes from the padding above the regions, which depends on the padding edges
        // `given` and `fixed_height` set.
        self.header_room = header_room_of(&props, self.container_look(), self.pads(&props, at.scx.tokens).y);
        // A body at most `most_width` wide measures its content in that width, as the real run places it: a child that
        // wraps to its width (a swatch table) takes as many rows here as it shows. A body that fills the width it is
        // given lays its content across that room instead (`regions`). Its frame's padding edges depend on `given` and
        // `fixed_height`, so it is read after they are set. An adjusted padding of its style stands around that width.
        if self.most_width.is_finite() && (self.sizing(&props).content_width() || !self.given.0) {
            self.room.x = self.room.x.min(self.most_width + self.frame_size(&props, at.scx.tokens, 0.0).x + self.adjusted_pad.width());
        }
        let no_room = crate::layout::counts_in_no_room(at.place, props.fit_rank.is_some());
        self.view_room = crate::layout::view_room(at.ui, at.place, craft_behavior::Axis::X).filter(|_| self.room.x.is_infinite() && !no_room);
        self.least_width = self.least_width_of((at.ui.ctx(), id), &props, at.env, at.scx.tokens);
        self.passes = self.passes_width(&props, at.env, at.at);
        self.framed = self.framed(&props, at.at);
        self.held = self.held(&props, at.env);
        self.across = self.held && matches!(at.env.column, Some(ColumnSweep::Column(..)));
        // A held container across its column measures at the column's width.
        if let Some(ColumnSweep::Column(_, width)) = at.env.column.filter(|_| self.across && at.width.is_none()) {
            self.room.x = width;
        }
        let cell = if at.width.is_none() { self.held_cell(&props, (at.ui, at.place), at.at, id) } else { None };
        self.lay_across_cell(cell);
        self.in_column = label::in_column(at.ui, at.place);
        self.egui_cell = at.env.egui_cell;
        // A body that fills the main axis of the body it sits in is measured and shown at its share of it. The first
        // sweep of that body's measuring run only counts it: its contents run in the second sweep, at the share.
        let (x, y) = (craft_behavior::Axis::X, craft_behavior::Axis::Y);
        // Along an axis the flow does not bound it fills nothing (`sized`): it measures its content there. In a `Stack`
        // body that scrolls along y it shares what the view shows.
        let bounded = crate::layout::flow_room(at.ui, at.place);
        let scrolled_y = !bounded.y.is_finite() && crate::layout::shares_y(at.place) && crate::layout::view_room(at.ui, at.place, y).is_some();
        let (fills_x, fills_y) = (self.given.0 && bounded.x.is_finite(), self.given.1 && (bounded.y.is_finite() || scrolled_y));
        if flows
            && at.ui.is_sizing_pass()
            && ((fills_x && crate::layout::counting_fills(at.ui.ctx(), at.place, x))
                || (fills_y && crate::layout::counting_fills(at.ui.ctx(), at.place, y)))
        {
            return Err(Vec2::ZERO);
        }
        if let Some(share) = crate::layout::fill_share(at.place, x).filter(|_| flows && self.given.0) {
            self.room.x = share * weight;
        }
        let mut scrolled_share = false;
        if let Some(share) = crate::layout::fill_share(at.place, y).filter(|_| flows && self.given.1) {
            self.room.y = share * weight;
            scrolled_share = scrolled_y;
        }
        // A body that fills both axes its parent gives it takes the room, whatever its contents take: a parent's
        // measuring run does not run them. It measures them in its own real run. A share of a scrolling view is the
        // least of what it takes, and so is a room inside one (`Scoped::room_from_scroll_y`, a mixer's strip): its
        // content may be taller.
        self.takes_room = self.given == (true, true) && self.room.is_finite() && !scrolled_share && !at.env.room_from_scroll_y;
        self.flow_unbounded = flows && !bounded.is_finite();
        if at.ui.is_sizing_pass() && self.takes_room {
            return Err(self.room);
        }
        Ok(scrolled_share)
    }

    /// Whether a record serves the measuring run of container `id` in the room `measure_room` set.
    #[inline(never)]
    fn measure_plan(&mut self, at: &Measuring<'_, '_>, id: Id, scrolled_share: bool) -> Box<MeasurePlan> {
        let props = Arc::clone(&self.props);
        let ctx = at.ui.ctx().clone();
        let pad = self.frame_size(&props, at.scx.tokens, top_band(&props, &ctx, id, at.scx.tokens));
        let vertical = scroll_of(&props).is_some_and(|scroll| scroll.vertical_on());
        let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(&ctx));
        // A record a run of this pass left serves as before; a kept one serves only while the inputs it was measured
        // under hold.
        let key = self.measure_key(at.env, at.width, &ctx, id);
        // In its column's second sweep a held container measures across the column: its first-sweep record is
        // content-sized. Its own measuring run in a real run takes the record of that second sweep.
        let sweeps_across = self.across && at.ui.is_sizing_pass() && !(self.cell.is_some() && layout::measures_in_real_run(&ctx));
        let reused = ((self.reuse || at.ui.is_sizing_pass()) && !sweeps_across)
            .then(|| {
                let afresh = layout_memory::measures_afresh(&ctx);
                let found = layout_memory::run_found(&ctx, id)
                    && layout_memory::run_key_matches(&ctx, id, |was| if afresh { &key == was } else { key.same_layout(was) });
                let serves = found || layout_memory::kept_serves(&ctx, id, &key);
                serves.then(|| self.reusable(&props, &ctx, id, pad, tolerance)).flatten().map(|took| (took, found))
            })
            .flatten();
        Box::new(MeasurePlan { ctx, id, key, tolerance, pad, vertical, scrolled_share, reused })
    }

    /// A record that serves: it stands for the run, and a kept one is noted under this run's inputs too. The controls
    /// inside do not run, so a measuring run around the container gives its label scope what they reported before.
    fn take_reused(&mut self, plan: &MeasurePlan, (took, found): (Vec2, bool)) -> Vec2 {
        if found {
            layout_memory::kept_also_under(&plan.ctx, plan.id, plan.key.clone());
            if !crate::runtime::measure::outermost(&plan.ctx) {
                scope::report_again(&plan.ctx, plan.id);
            }
        }
        took
    }

    /// The measuring run of a capped body: its content height while that fits the room, else laid out as given the room.
    /// A body already given its room (`given_room`: on its row's settled line, which holds the content the row measured)
    /// fits it as laid out.
    #[inline(never)]
    fn measure_capped(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>, plan: &MeasurePlan) -> Vec2 {
        let fits = self.room.y + plan.tolerance;
        let (content, kept) = crate::contract::draft(&plan.ctx, || self.measure_run(pass, at, &plan.key, None), |took| took.y <= fits);
        if kept {
            content
        } else {
            self.given.1 = true;
            self.measured_footer = self.footer_size.unwrap_or(Vec2::ZERO);
            self.measure_run(pass, at, &plan.key, Some(content))
        }
    }

    /// Whether the container has a footer under a body that may fill a bounded height: a layer, or a container that fills
    /// the height of a room that is a y-scrolling view's share (`scroll_room`: a mixer's strip in a row as tall as its
    /// view), where its measured height is the scroll range. Its body is laid out before the footer runs, so a body that
    /// fills the room takes the footer's height too, unless the run knows the footer from an earlier one. A container
    /// that fills any other room (a panel) keeps its one measuring run: its real run places the footer at its foot,
    /// and a second run would run its header's memoized views again.
    fn footed(&self) -> bool {
        let fills_scroll_share = self.scroll_room && self.sizing(&self.props).fills_height();
        (overlay_of(&self.props).is_some() || fills_scroll_share) && self.props.footer.is_some() && self.room.y.is_finite()
    }

    /// Whether the container has a footer under a body that fills a bounded height, where a `Stack` body may leave
    /// ranked children out (`ContainerProps::fit_rank`): the body decides that from the room it is measured in, so it
    /// must be measured beside the footer (`measure_footed` with `ranks`). A body with no ranked child keeps its one run.
    fn footed_ranks(&self) -> bool {
        self.props.footer.is_some() && self.room.y.is_finite() && self.sizing(&self.props).fills_height()
    }

    /// The measuring run of a container with a footer under a body that may fill its height (`footed`, photocraft#16326):
    /// while what the regions took fits the room it stands; taller (a body that fills, such as a scrolling list, took
    /// the room the footer needs), the run is taken back and the body is laid out again beside the footer this run
    /// measured, so the container keeps to its room with the footer as its last row. An end-region footer in a row also
    /// reserves its width before the body is measured again.
    ///
    /// With `ranks` (`footed_ranks`) only a body that holds ranked children is laid out again: it decides which leave
    /// from the room it is measured in, which then is what the footer leaves.
    #[inline(never)]
    fn measure_footed(&mut self, pass: &mut dyn ContainerPass<'_>, at: &Measuring<'_, '_>, plan: &MeasurePlan, ranks: bool) -> Vec2 {
        let fits = self.room.y + plan.tolerance;
        // Reserve side actions before retaining a width-dependent measurement.
        // An unranked panel can still keep its single measurement pass.
        let reserve = footer_in_end(&self.props);
        let body = sub(pass.core().id, "layout");
        let keep = |took: &Vec2| (took.y <= fits && !reserve) || (ranks && !layout::stack_ranked(&plan.ctx, body));
        let (took, kept) = crate::contract::draft(&plan.ctx, || self.measure_run(pass, at, &plan.key, None), keep);
        if kept {
            return took;
        }
        self.measured_footer = self.footer_size.unwrap_or(Vec2::ZERO);
        self.measure_run(pass, at, &plan.key, None)
    }

    /// The extent a measuring run reports from what its regions `took`.
    fn measured_took(&mut self, (ctx, id): (&Context, Id), took: Vec2, pad: Vec2, vertical: bool) -> Vec2 {
        // A layer hung from an opener or a rect is at least as wide as its overlay asks for, in the measuring run too,
        // so the rows of a content-sized list inside it are placed at that width.
        let took = Vec2::new(took.x.max(self.outer_floor((ctx, id), &self.props)), took.y);
        // The least width holds in the measure a parent places it by, as in its own extent (`wanted_width`): a row
        // measuring a side menu among its children gave it only its content's width, so the menu shrank to its widest
        // row's name.
        let took = Vec2::new(took.x.max(self.least_width + pad.x).min(self.most_width + pad.x), took.y);
        self.overflow = (took.x + self.adjusted_pad.reach - self.room.x).max(0.0);
        self.note_asked((ctx, id), pad);
        // A body wider than the room overflows it, or scrolls along it; either way the container keeps to the room.
        Vec2::new(took.x.min(self.width_inside()), if vertical { took.y.min(self.room.y) } else { took.y })
    }

    /// Sets how far past the room the content asks for width: `overflow`, or more where a measuring run of this pass
    /// recorded a wider request of the children that fill the body (`end_measure_run`). `pad` is the frame's.
    fn note_asked(&mut self, (ctx, id): (&Context, Id), pad: Vec2) {
        let recorded = layout_memory::measured(ctx, sub(id, "asked")).map(|asked| asked.took.x);
        let asked = recorded.unwrap_or(self.asked_here).min(self.most_width + pad.x);
        self.asked_past = (asked + self.adjusted_pad.reach - self.room.x).max(self.overflow);
    }
}

impl BodyHooks<'_> {
    /// The hooks of the measuring run a real pass runs: they start from what this run's `read` found, as the
    /// measuring run of a sizing parent does.
    fn measuring_hooks(&mut self, fading: bool) -> Box<BodyHooks<'_>> {
        Box::new(BodyHooks {
            save: self.save.clone(),
            layer: self.layer,
            fixed: self.fixed && !self.window_from_content,
            open_bound: self.open_bound,
            scroll_bound: self.scroll_bound,
            last_extent: self.last_extent,
            strip: self.strip,
            bar: self.bar,
            row: self.row,
            anchor: self.anchor,
            follows_end: self.follows_end,
            view_offset: self.view_offset,
            open: self.open,
            open_at_read: self.open,
            presence: self.presence,
            looks: self.looks.clone(),
            open_given: true,
            shown_closed: fading,
            reuse: true,
            own_window: self.own_window,
            ..BodyHooks::new(&mut *self.body, Arc::clone(&self.props), self.ltr_axis)
        })
    }
}
