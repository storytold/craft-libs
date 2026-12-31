//! The body's scroll region: its offset and jumps, the scroll bars, their input and AccessKit scroll actions.

use super::BodyHooks;
use super::inherit::own_surface;
use super::placement::overlay_of;
use super::regions::rect_of;
use super::view::ContainerPass;
use crate::contract::cx::CxCore;
use crate::contract::{ContainerProps, PastEnd, Scroll};
use crate::primitives::{HiddenContent, ScrollBar};
use crate::runtime::egui::pass;
use crate::runtime::egui::{repaint, sizing};
use crate::runtime::env::Env;
use crate::runtime::lazy;
use crate::runtime::pass_state;
use crate::style::{SurfaceKind, UiTokens, surface_style};
use craft_behavior::{Axis, PartKey, ScrollPos, ScrollSpan};
use egui::emath::GuiRounding as _;
use egui::{Context, Id, Pos2, Rect, Ui, Vec2};
use std::sync::Arc;

impl crate::contract::cx::BodyCx<'_> {
    /// Of the keyed `Lazy` children, the index in `keys` of the one holding the view's start edge (the last at the end of
    /// the range), read from the run's own record of where it placed them.
    /// `None` when none of `keys` has a recorded start, and for a container that does not scroll.
    pub fn child_at_view_start<K: std::hash::Hash>(&self, keys: &[K]) -> Option<usize> {
        let ctx = self.memory.ctx();
        let state = crate::runtime::memory::MemoryStage::peek_session::<ScrollState>(ctx, crate::runtime::memory::sub(self.container, "scroll"));
        let starts = &state.starts;
        let along: fn(Vec2) -> f32 = if starts.horizontal { |at| at.x } else { |at| at.y };
        let position = scroll_position(ctx, self.container);
        let offset = if starts.horizontal { position.x } else { position.y } as f32;
        // The starts are places the content took, so the offset they are compared with is the one it is placed at.
        let placed = along(placed_offset(position, ctx.pixels_per_point()));
        let extent = if starts.horizontal { state.extent.0 } else { state.extent.1 };
        // At the end of the range a child that starts past the largest offset can never reach the view's start: the
        // last child holds it there.
        let most = (extent - along(starts.view)).max(0.0);
        // Content that fits has no end to reach: its first child holds the view's start.
        let at_end = most > lazy::ANCHOR_SLACK && offset >= most - lazy::ANCHOR_SLACK;
        let wanted: egui::IdMap<usize> =
            keys.iter().enumerate().map(|(index, key)| (lazy::lazy_child(self.container, lazy::lazy_key(key)), index)).collect();
        starts
            .content_starts()
            .filter_map(|(id, at)| wanted.get(&id).map(|&index| (index, along(at))))
            .filter(|(_, start)| at_end || *start <= placed + lazy::ANCHOR_SLACK)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// Where the container's own scroll area is: a queued jump's offset, else the offset shown. A pure read.
    pub fn scroll_position(&self) -> ScrollPos {
        scroll_position(self.memory.ctx(), self.container)
    }
}

/// Whether the scroll area of the scrolling body `owner` glides to a revealed `Lazy` child (`Lazy::reveal`), from the
/// pass that takes the reveal, before the glide has its aim, to the pass whose offset reaches it. A move of the area's
/// own ends the glide in the pass that takes the move. A pure read.
pub(crate) fn gliding(ctx: &Context, owner: Id) -> bool {
    crate::runtime::memory::MemoryStage::peek_session::<ScrollState>(ctx, crate::runtime::memory::sub(owner, "scroll")).glide.is_some()
}

/// How far the content of a scroll area at `offset` is placed behind the view's start, along each axis. The content
/// moves by whole physical pixels on steps of egui's UI rounding, the grids widget rects and paint are rounded to: a
/// settled run moved with the content then replays where a run would be (`lazy::keeps_placement`). A child's place in
/// the view is compared across offsets by this, not by the offset itself, which can lie between two pixels.
pub(super) fn placed_offset(offset: ScrollPos, pixels_per_point: f32) -> Vec2 {
    let place = |at: f64| (at as f32).round_to_pixels(pixels_per_point).round_ui();
    Vec2::new(place(offset.x), place(offset.y))
}

/// A reveal asks for a move from where the content is painted, but a fractional scroll offset can
/// round the jump short of that edge. In that case move one more physical pixel, only if there is
/// room on the far side of the control. An item as tall as the view must not bounce between edges.
pub(super) fn reveal_offset(from: ScrollPos, by: Vec2, spare: Vec2, pixels_per_point: f32) -> ScrollPos {
    let mut to = ScrollPos { x: from.x + f64::from(by.x), y: from.y + f64::from(by.y) };
    let moved = placed_offset(to, pixels_per_point) - placed_offset(from, pixels_per_point);
    let pixel = 1.0 / pixels_per_point;
    let extra = |asked: f32, placed: f32, room: f32| {
        if room >= pixel && (asked - placed) * asked > 0.0 { f64::from(pixel.copysign(asked)) } else { 0.0 }
    };
    to.x += extra(by.x, moved.x, spare.x);
    to.y += extra(by.y, moved.y, spare.y);
    to
}

/// Where the keyed children of a scroll area started in the last real run that laid its content out, from the
/// content's start, with the view that run showed: the area's record for `BodyCx::child_at_view_start` and the room
/// past the end (`PastEnd`) of a measuring run.
#[derive(Clone, Debug, Default)]
pub(super) struct ChildStarts {
    /// The area scrolls along x only: its children follow each other along x.
    horizontal: bool,
    /// The size of the view the run showed.
    view: Vec2,
    /// The offset the run placed the content at (`placed_offset`): what takes a start from the view's start to one from
    /// the content's start.
    shown: Vec2,
    /// Each child noted and its start from the view's start, the run's own list.
    at: Arc<Vec<(Id, Vec2)>>,
}

impl ChildStarts {
    /// The starts a real run's children took (`lazy::Placed::starts`): the run laid the content out for the view
    /// `view` and placed it at `shown` (`placed_offset`).
    pub(super) fn of(placed: &lazy::Placed, shown: Vec2, view: Vec2) -> ChildStarts {
        let (x, y) = placed.axes();
        ChildStarts { horizontal: x && !y, view, shown, at: Arc::clone(&placed.starts) }
    }

    /// Each child noted and its start from the content's start.
    fn content_starts(&self) -> impl Iterator<Item = (Id, Vec2)> + '_ {
        self.at.iter().map(|&(id, at)| (id, at + self.shown))
    }

    /// The start of the last child along each axis: where the last child starts that the room past the end lets reach
    /// the view's start. `None` with no child noted.
    pub(super) fn last(&self) -> Option<Vec2> {
        self.content_starts().map(|(_, at)| at).reduce(|a, b| a.max(b))
    }
}

/// Where the last child of the scrolling body `id` started in its last real run, from the content's start, for a body
/// with room past its end (`past_end_room`): the input that room adds to its measure. `None` for every other body.
pub(super) fn past_end_start(ctx: &Context, id: Id, props: &ContainerProps) -> Option<Vec2> {
    scroll_of(props).filter(|scroll| scroll.past_end != PastEnd::None)?;
    crate::runtime::memory::MemoryStage::peek_session::<ScrollState>(ctx, crate::runtime::memory::sub(id, "scroll")).starts.last()
}

/// The room past the end of content of `extent` that `scroll.past_end` adds, behind a view of `view`, so the last
/// child, starting at `last_start` from the content's start, can reach the view's start: `view − (extent − last start)`
/// along each axis the area scrolls, never below zero. `WhenScrolling` adds it only where the content alone overflows
/// the view, as `overflow_inset` reads it; with no child noted there is no room.
pub(super) fn past_end_room(scroll: Scroll, extent: Vec2, view: Vec2, last_start: Option<Vec2>) -> Vec2 {
    let Some(last) = last_start else { return Vec2::ZERO };
    let room = |on: bool, extent: f32, view: f32, last: f32| {
        let adds = match scroll.past_end {
            PastEnd::None => false,
            PastEnd::Always => true,
            PastEnd::WhenScrolling => f64::from(extent) > f64::from(view) + 0.5,
        };
        if on && adds { (view - (extent - last)).max(0.0) } else { 0.0 }
    };
    Vec2::new(room(scroll.horizontal_on(), extent.x, view.x, last.x), room(scroll.vertical_on(), extent.y, view.y, last.y))
}

const SCROLL_Y: PartKey = PartKey::new("body_scroll_y");

const SCROLL_X: PartKey = PartKey::new("body_scroll_x");

/// The scroll strip above the view of a region with `ScrollIndicator::Strips`.
#[doc(hidden)]
pub const STRIP_BACK: PartKey = PartKey::new("body_scroll_strip_back");

/// The scroll strip below the view.
#[doc(hidden)]
pub const STRIP_FORWARD: PartKey = PartKey::new("body_scroll_strip_forward");

/// Rows per second a region scrolls at while the pointer rests on one of its strips, in rows a control high.
const STRIP_ROWS_PER_SECOND: f32 = 24.0;

/// The child the scroll position of the scrolling body `body` is named by (`lazy::Anchor`), for trials.
#[cfg(feature = "testing")]
pub(crate) fn anchor_of(ctx: &Context, body: Id) -> Option<Id> {
    crate::runtime::memory::with_session::<ScrollState, _>(ctx, crate::runtime::memory::sub(body, "scroll"), |state| {
        state.anchor.map(|anchor| anchor.child)
    })
}

/// The height of a scroll strip.
pub(super) fn scroll_strip_height(tokens: &UiTokens) -> f32 {
    tokens.size.control.sm
}

/// The scroll offset a container with no `Component::scroll` binding keeps for the session, and the content extent
/// every scrolling container keeps with it.
#[derive(Clone, Default)]
pub(super) struct ScrollState {
    pub(super) offset: (f64, f64),
    /// A reset in context storage must replace any state an open owning stage still holds.
    pub(super) reset_pending: bool,
    /// A bottom-anchored region follows the end while nothing moved it away.
    pub(super) follow_end: Option<bool>,
    /// The same position named by content: the offset follows it while extents before its child change.
    pub(super) anchor: Option<crate::runtime::lazy::Anchor>,
    /// The glide to a `Lazy` child a reveal asked for, until the offset reaches it or something else moves it.
    pub(super) glide: Option<Glide>,
    /// The content's extent from the last run that laid it out, with the room past its end (`past_end_room`): it
    /// bounds the offset, so it is kept as long, a hidden body's included.
    pub(super) extent: (f32, f32),
    /// Where the children started in the last real run that laid the content out, kept as long as `extent`.
    pub(super) starts: ChildStarts,
}

/// A glide of the offset to the `Lazy` child `child` (`Lazy::reveal`). `to` is the offset that puts the child at the
/// view's start, from the last real run that placed it; it moves while extents before the child resolve, so the
/// offset follows it (`spec::FOLLOW`). `running` once the glide's tween started from the offset shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Glide {
    pub(super) child: Id,
    pub(super) to: Option<Vec2>,
    pub(super) running: bool,
}

/// The offsets the update step moved scroll bodies to (`scroll_input`, a reveal), with the frame that queued each, for
/// step 4 of each body's next pass. An entry no body took in that frame or the next belongs to a body that is no longer
/// shown: it is dropped.
#[derive(Default)]
pub(crate) struct Jumps(pub(super) Vec<(Id, ScrollPos, u64)>);

/// The frame a jump is queued and taken in: the root's, since one store serves the bodies of every viewport.
pub(super) fn jump_frame(ctx: &Context) -> u64 {
    pass::root_frame_nr(ctx)
}

/// The offset the update step of this pass queued for the body `id`, if it queued one.
pub(super) fn queued_jump(ctx: &Context, id: Id) -> Option<ScrollPos> {
    pass_state::with::<Jumps, _>(ctx, |jumps| jumps.0.iter().find(|(owner, ..)| *owner == id).map(|(_, offset, _)| *offset))
}

/// The scrolling body `owner`'s position, including a pending jump before its next layout pass. A body that has
/// never shown reads zero. Reading the position consumes no input or jump, so repeated passes read the same state
/// until a pass's own input or layout moves it.
pub fn scroll_position(ctx: &Context, owner: Id) -> ScrollPos {
    queued_jump(ctx, owner).unwrap_or_else(|| {
        let state = crate::runtime::memory::MemoryStage::peek_session::<ScrollState>(ctx, crate::runtime::memory::sub(owner, "scroll"));
        ScrollPos { x: state.offset.0, y: state.offset.1 }
    })
}

/// How far down the innermost scrolling body around `ui` is scrolled in this pass, in points; `None` outside every
/// scrolling body. A collection that scrolls its own rows, such as a list, is not one. The value includes the wheel,
/// scroll bar and glide moves the pass applied before it laid the content out, so a child that compares it with an
/// earlier pass's sees every scroll. A pure read.
pub fn scrolled_down_around(ui: &Ui) -> Option<f32> {
    let view = Env::of(ui).view().lazy_view()?;
    // A cached view around the caller runs again when the area scrolls.
    crate::runtime::replay::note_scroll_offset(ui.ctx());
    Some(view.down)
}

/// Whether the scrolling body `owner` is still bringing a `Lazy` child into view (`Lazy::reveal`): the request waits
/// for the body's next pass, or the glide has not reached the child yet. Once it reads false after a reveal, the pass
/// that ended the glide ran the child where it shows: a host that holds an automation request on a control inside the
/// child waits for this.
pub fn scroll_revealing(ctx: &Context, owner: Id) -> bool {
    crate::contract::steps::scroll_owner::child_reveal_queued(ctx, owner)
        || crate::runtime::memory::MemoryStage::peek_session::<ScrollState>(ctx, crate::runtime::memory::sub(owner, "scroll")).glide.is_some()
}

/// Clears a body's retained scroll position and pending moves. Its next layout starts at the top.
/// End-anchored bodies stop following the end. Resets made inside the body apply when its current layout finishes.
/// Cached views containing the body run again to show the reset position.
/// A container with a bound scroll position must reset its binding instead.
///
/// The newest request decides where the body rests. The reset drops every request to move the body made before it: the
/// wheel, keys and accessibility actions the pass brought, a reveal still on its way through a scroll region inside,
/// and the reveal of a focus change, which keeps its focus. A reveal or a focus change asked for after the reset moves
/// the body.
///
/// The scroll bar stays with the pointer that presses or drags it: a press on its track in the pass of the reset, and
/// the next move of a thumb the user holds, still set the position.
pub fn reset_scroll(ctx: &Context, owner: Id) {
    if !crate::runtime::measure::effect(ctx, "reset_scroll") {
        return;
    }
    let id = crate::runtime::memory::sub(owner, "scroll");
    let mut stage = crate::runtime::memory::MemoryStage::open_after(ctx, id, owner);
    let state = stage.session::<ScrollState>(id);
    *state = ScrollState { reset_pending: true, follow_end: Some(false), extent: state.extent, ..ScrollState::default() };
    stage.write_back();
    pass_state::with::<Jumps, _>(ctx, |jumps| jumps.0.retain(|(id, ..)| *id != owner));
    crate::contract::steps::scroll_owner::clear_scroll_requests(ctx, owner);
    lazy::invalidate_owner(ctx, owner);
    // The discard reason prevents replay even when no pass remains.
    sizing::request_discard(ctx, sizing::Rerun::HeldUpdate);
    repaint::request(ctx);
    if let Some(viewport) = crate::runtime::memory::owner_viewport(ctx, owner) {
        repaint::request_of(ctx, viewport);
    } else {
        for viewport in pass::live_viewports(ctx) {
            repaint::request_of(ctx, viewport);
        }
    }
}

/// The extent of the scrolling body `owner`'s content as its measuring run took it, which its real run scrolls over:
/// read from inside the body, it is the content of this pass. A body that has not measured reads zero.
pub fn scroll_extent(ctx: &Context, owner: Id) -> Vec2 {
    crate::runtime::layout_memory::measured(ctx, crate::runtime::memory::sub(owner, "extent")).map_or(Vec2::ZERO, |measured| measured.took)
}

/// Queues `offset` for step 4 of the body `id`'s next pass, in place of one queued before, and repeats the pass to show
/// it.
pub(super) fn queue_jump(ctx: &Context, id: Id, offset: ScrollPos) {
    let frame = jump_frame(ctx);
    pass_state::with::<Jumps, _>(ctx, |jumps| {
        jumps.0.retain(|(owner, _, queued)| *owner != id && queued + 1 >= frame);
        jumps.0.push((id, offset, frame));
    });
    // A bound offset reaches the app in the repeated pass.
    log::debug!(target: sizing::RERUN_LOG, "{id:?} jumps to {offset:?}");
    sizing::request_discard(ctx, sizing::Rerun::HeldUpdate);
    if !ctx.will_discard() {
        repaint::request(ctx);
    }
}

/// The lanes the bars of `scroll` take, each `bar` thick: the vertical bar's across the view's width and the horizontal
/// bar's across its height. Scroll strips stand in for the vertical bar, and overlay bars take none.
fn lanes_of(scroll: Scroll, bar: f32) -> Vec2 {
    let lane = if scroll.has_overlay() { 0.0 } else { bar };
    Vec2::new(if scroll.has_strips() { 0.0 } else { lane }, lane)
}

/// How thick a scroll strip and a scroll bar are.
#[derive(Clone, Copy)]
pub(super) struct Thickness {
    pub(super) strip: f32,
    pub(super) bar: f32,
}

/// Along which axes (horizontal, vertical) content of `extent` overflows a view of `view` and an indicator shows it.
/// Content that fits the whole view overflows it all the same where the bar of the other axis takes its lane from it. A
/// view too short for whole strips, as much content between them and the horizontal bar shows the strips alone, also
/// where the content overflows along y only beside that bar.
fn indicated(scroll: Scroll, extent: Vec2, view: Vec2, thick: Thickness) -> (bool, bool) {
    let over = |on: bool, extent: f32, view: f32| on && f64::from(extent) > f64::from(view) + 0.5;
    let wide = |view: f32| over(scroll.horizontal_on(), extent.x, view);
    let tall = |view: f32| over(scroll.vertical_on(), extent.y, view);
    let lanes = lanes_of(scroll, thick.bar);
    let x = wide(view.x);
    let y = tall(view.y) || (x && tall((view.y - lanes.y).max(0.0)));
    if y && scroll.has_strips() && view.y < thick.strip * 3.0 + lanes.y {
        return (false, true);
    }
    (x || (y && wide((view.x - lanes.x).max(0.0))), y)
}

/// The room the scroll bars of `scroll` take from a view of `view` over content of `extent`: a bar's thickness across
/// the view for each bar that shows (`indicated`). Scroll strips replace only the vertical bar, and overlay bars take no
/// lane on either axis.
pub(super) fn overflow_inset(scroll: Scroll, extent: Vec2, view: Vec2, thick: Thickness) -> Vec2 {
    let (x, y) = indicated(scroll, extent, view, thick);
    let lanes = lanes_of(scroll, thick.bar);
    Vec2::new(if y { lanes.x } else { 0.0 }, if x { lanes.y } else { 0.0 })
}

/// The scroll strips of a region with `ScrollIndicator::Strips` over the body rect `at`, whose content of `extent`
/// overflows it along y: the strip above the view and the strip below it, each at most a third of the height they
/// share with the view. The horizontal bar keeps its lane below them. `None` while the content fits, and for a region
/// with a bar.
pub(super) fn strips_of(scroll: Scroll, extent: Vec2, at: Rect, thick: Thickness) -> Option<(Rect, Rect)> {
    let over = scroll.has_strips() && indicated(scroll, extent, at.size(), thick).1;
    over.then(|| {
        let bottom = (at.max.y - overflow_inset(scroll, extent, at.size(), thick).y).max(at.min.y);
        let height = thick.strip.min((bottom - at.min.y) / 3.0).max(0.0);
        let strip = |top: f32| Rect::from_min_max(Pos2::new(at.min.x, top), Pos2::new(at.max.x, top + height));
        (strip(at.min.y), strip(bottom - height))
    })
}

/// The part of the body rect `at` the content shows in: all of it, less the scroll strips and the lane below them
/// while they show.
pub(super) fn view_within(scroll: Scroll, extent: Vec2, at: Rect, thick: Thickness) -> Rect {
    strips_of(scroll, extent, at, thick)
        .map_or(at, |(back, forward)| Rect::from_min_max(Pos2::new(at.min.x, back.max.y), Pos2::new(at.max.x, forward.min.y)))
}

/// The part of the body rect `at` the content is laid out in and scrolls through: `view_within` less the lanes of the
/// bars that show. The vertical bar's lane is at the end edge, on the left when the regions stand right to left
/// (`frame_rtl`), as `BodyHooks::scroll_geometry` places it. The content's last points reach this rect's far edges at
/// the end of the range, so every bound of the offset reads it.
pub(super) fn seen_within(scroll: Scroll, extent: Vec2, at: Rect, thick: Thickness, frame_rtl: bool) -> Rect {
    let shows = view_within(scroll, extent, at, thick);
    let inset = overflow_inset(scroll, extent, at.size(), thick);
    // The strips already set the visible bottom edge used for whole-row clipping and reveal.
    let bottom = if shows == at { (shows.max.y - inset.y).max(shows.min.y) } else { shows.max.y };
    let (left, right) =
        if frame_rtl { ((shows.min.x + inset.x).min(shows.max.x), shows.max.x) } else { (shows.min.x, (shows.max.x - inset.x).max(shows.min.x)) };
    Rect::from_min_max(Pos2::new(left, shows.min.y), Pos2::new(right, bottom))
}

/// Whether content `height` tall overflows the view the body `id` last showed by less than that view's height, where a
/// vertical bar takes room across the view: the measuring run then starts at the full width (`BodyHooks::measure_run`).
/// It only orders the sweeps: a height or a view that has changed since costs a sweep, not another layout.
pub(super) fn overflows_by_less_than_a_view(ctx: &Context, id: Id, scroll: Scroll, height: f32) -> bool {
    use crate::runtime::memory::{MemoryStage, sub};
    if !scroll.vertical_on() || scroll.horizontal_on() || scroll.has_overlay() || scroll.has_strips() {
        return false;
    }
    let shown = MemoryStage::peek::<super::BodyView>(ctx, sub(id, "view")).view.map_or(0.0, |view| rect_of(view).height());
    let over = height - shown;
    over > 0.5 && over < shown
}

/// The scroll region of a container: its own, or for a layer the vertical one that takes the overflow of any fit
/// (none when the body is one collection, which owns the scroll, or the overlay turns its body scroll off). A
/// container whose body is one collection has no scroll of its own, whatever its constructor set.
pub(super) fn scroll_of(props: &ContainerProps) -> Option<Scroll> {
    if props.collection_body {
        return None;
    }
    props.scroll.or_else(|| overlay_of(props).filter(|overlay| overlay.body_scroll).map(|_| Scroll::vertical()))
}

/// After the real run of a scroll body laid out content of `extent` behind a view of `view`, from what its children
/// reported (`placed`): the anchor rule (`lazy::follow`) moves the offset, and the pass runs again at it. A body that
/// `keeps` no anchor (its offset is bound to the app, or it follows its end) has none.
pub(super) fn follow_anchor(
    ctx: &Context,
    (placed, scroll, keeps): (&lazy::Placed, Scroll, bool),
    (extent, view): (Vec2, Vec2),
    (offset, read): (&mut ScrollPos, ScrollPos),
    anchor: &mut Option<lazy::Anchor>,
) {
    if !keeps {
        *anchor = None;
        return;
    }
    // The children moved by what the content moved, from place to place, which the offset's own move can differ from by a
    // pixel.
    let ppp = ctx.pixels_per_point();
    let moved = placed_offset(*offset, ppp) - placed_offset(read, ppp);
    let back = Vec2::new(offset.x as f32, offset.y as f32);
    let ahead = (extent - view) - back;
    if let Some(shift) = lazy::follow(anchor, placed, moved, view, (back, ahead), (scroll.horizontal_on(), scroll.vertical_on())) {
        offset.x += f64::from(shift.x);
        offset.y += f64::from(shift.y);
        log::debug!(target: sizing::RERUN_LOG, "a scroll body keeps {:?} in place by {shift:?}", anchor.map(|anchor| anchor.child));
        sizing::request_discard(ctx, sizing::Rerun::Layout);
    }
}

/// One axis of a scroll region: its track and its span.
pub(super) struct Bar {
    pub(super) key: PartKey,
    pub(super) axis: Axis,
    pub(super) track: Rect,
}

impl BodyHooks<'_> {
    /// The edge fades and the scroll bars over the body. The fades blend the content into the surface it sits on; an
    /// unfaded scroll has none.
    pub(super) fn paint_scroll_bars(&self, ui: &mut Ui, pass: &dyn ContainerPass<'_>, props: &ContainerProps, rtl: bool, env: &Env) {
        let tokens = &*env.tokens;
        let looks = self.scroll_look();
        if let Some(at) = self.view
            && let Some(scroll) = scroll_of(props)
            && let Some(strips) = self.strips(scroll, at)
        {
            let max = self.max_offset(self.seen_view(scroll, at).size()).y;
            let (live, dead) = (crate::style::rgba_color(tokens.color.text.normal), crate::style::rgba_color(tokens.color.text.disabled));
            for (strip, back, moves) in [(strips.0, true, self.offset.y > 0.5), (strips.1, false, self.offset.y < max - 0.5)] {
                let color = if moves { live } else { dead };
                let mark = if back { crate::style::marks::SCROLL_UP } else { crate::style::marks::SCROLL_DOWN };
                let square = egui::Rect::from_center_size(strip.center(), egui::Vec2::splat(strip.height()));
                if !crate::primitives::paint_own_mark(ui.painter(), tokens, square, mark, color, false) {
                    ui.painter().add(ScrollBar::strip_arrow(strip, back, color));
                }
            }
        } else if let Some(at) = self.view
            && let Some(scroll) = scroll_of(props)
            && scroll.fades
        {
            // The content shades off where it is cut, which is at the bars' lanes, not under them.
            let view = self.seen_view(scroll, at);
            let (ex, ey) = self.last_extent;
            let content = Vec2::new(if scroll.horizontal_on() { ex } else { view.width() }, if scroll.vertical_on() { ey } else { view.height() });
            let offset = Vec2::new(self.offset.x as f32, self.offset.y as f32);
            let background = surface_style(tokens, SurfaceKind::under(own_surface(props, pass), env.surface)).fill;
            let hidden = HiddenContent::new(content, view.size(), offset, rtl);
            // The lane by itself: the room's bottom can be infinite.
            let lane = overflow_inset(scroll, Vec2::new(ex, ey), at.size(), self.thickness()).y;
            let shown = view.with_max_y((self.shown_bottom(at) - lane).max(view.min.y));
            ui.painter().extend(ScrollBar::edges(shown, hidden, background, &looks.fade));
        }
        if let Some(view) = self.view {
            use crate::contract::Pointer as _;
            let core = pass.core();
            let overlay = scroll_of(props).is_some_and(|scroll| scroll.overlay_hides_at_rest());
            for (bar, span) in self.scroll_geometry(props, view, tokens) {
                // An overlay bar shows while the pointer is over the container, or keeps the press that drags it, unless
                // it shows at rest.
                let hidden = overlay && !core.response.contains_pointer() && !core.part_if_declared(bar.key).is_some_and(|track| track.pressed());
                if hidden {
                    continue;
                }
                let state = core.scroll_bar_state(bar.key);
                let bar_rtl = if bar.axis == Axis::Y { self.frame_rtl } else { rtl };
                ui.painter().extend(ScrollBar::shapes(&looks.floating, bar.track, bar.axis, bar_rtl, &span, &state));
            }
        }
    }

    /// Thumb drags, track presses and AccessKit scroll actions. They move the view at step 4 of the next pass, as the
    /// wheel does there, and that pass repeats this frame: the pass that paints an offset is the one whose step 4 set
    /// it, so the content laid out for the view (out-of-view children skip their run, `runtime::lazy`) is the content
    /// shown. Every input read here is the pass's own, and the strips step by the pass's elapsed time, so a pass that
    /// repeats a frame moves nothing.
    pub(super) fn scroll_input(&self, props: &ContainerProps, core: &mut CxCore<'_>) {
        use crate::contract::Pointer as _;
        let Some(scroll) = scroll_of(props) else { return };
        let ctx = core.ctx.clone();
        let mut offset = self.offset;
        if let Some(range) = core.scroll_moved(SCROLL_Y) {
            offset.y = range.start;
        }
        // Resting the pointer on a strip scrolls toward it at a steady speed.
        if self.view.is_some_and(|at| self.strips(scroll, at).is_some()) {
            let elapsed = crate::runtime::frame::facts(&ctx).elapsed.clamp(0.0, 0.1);
            let step = f64::from(STRIP_ROWS_PER_SECOND * self.row) * elapsed;
            for (strip, toward) in [(STRIP_BACK, -1.0), (STRIP_FORWARD, 1.0)] {
                if core.results.get(&(strip, None)).is_some_and(|result| result.hovered) {
                    offset.y += toward * step;
                }
            }
        }
        if let Some(range) = core.scroll_moved(SCROLL_X) {
            offset.x = range.start;
        }
        // Within the range of the bars this pass registered, which a pass that resized the body did not share with the last.
        let view = self.view.map_or(Vec2::ZERO, |view| self.seen_view(scroll, view).size());
        self.access_scroll(scroll, view, &mut offset, core);
        let offset = self.clamped(scroll, view, offset);
        if offset != self.offset {
            queue_jump(&ctx, core.id, offset);
        }
    }

    /// AccessKit scroll actions aimed at the container's node, applied to `offset`: a page of the `view` the content
    /// scrolls through along an axis, or an offset.
    fn access_scroll(&self, scroll: Scroll, view: Vec2, offset: &mut ScrollPos, core: &mut CxCore<'_>) {
        use craft_behavior::{AccessAction as Action, AccessData as ActionData};
        let rtl = core.flow.is_rtl();
        while let Some(request) = core.intents.take_scroll_access(false) {
            let (vertical, toward_end) = match request.action {
                Action::ScrollUp => (true, false),
                Action::ScrollDown => (true, true),
                Action::ScrollLeft => (false, rtl),
                Action::ScrollRight => (false, !rtl),
                _ => {
                    if let Some(ActionData::SetScrollOffset(point)) = request.data {
                        *offset = ScrollPos { x: point.x, y: point.y };
                    }
                    continue;
                }
            };
            let (visible, extent, at) = if vertical { (view.y, self.last_extent.1, offset.y) } else { (view.x, self.last_extent.0, offset.x) };
            let span = ScrollSpan::new(0.0..f64::from(extent).max(f64::from(visible)), at..at + f64::from(visible));
            let start = craft_behavior::scroll::page(&span, toward_end).start;
            if vertical {
                offset.y = start;
            } else {
                offset.x = start;
            }
            *offset = self.clamped(scroll, view, *offset);
        }
    }
}

impl<'b> BodyHooks<'b> {
    /// The offset a drag held in an edge band of the view scrolls the body to from `from`, by the frame's time. The
    /// body takes the step only while no scroller inside it took one this pass (`reorder::edge_step_taken`), and marks
    /// it taken so a body around it does not step too. `None` when nothing moves, a rerun pass of a frame included: it
    /// has no elapsed time. Content that flows right to left (`rtl`) scrolls on toward the left edge.
    pub(super) fn edge_step_body(&self, scroll: Scroll, ctx: &Context, from: ScrollPos, rtl: bool) -> Option<ScrollPos> {
        use crate::contract::reorder;
        if !crate::runtime::drag::running(ctx) || reorder::edge_step_taken(ctx) {
            return None;
        }
        // The step of the body under a running drag's pointer: a memoized view around it runs while the drag is over it
        // (`lazy::pointer_reaches`), so the read is no input of the view's.
        let pos = crate::runtime::pointer::with_frame(ctx, |frame, _| frame.and_then(|frame| frame.pos))?;
        let at = rect_of(self.last.view?);
        let over_strip = self.strips(scroll, at).is_some_and(|(back, forward)| back.contains(pos) || forward.contains(pos));
        if !at.contains(pos) || over_strip {
            return None;
        }
        // The bands lie in what the bars leave: a pointer over a bar's lane is past its edge and scrolls on at the full
        // rate. A lane as wide as the body leaves nothing, and the bands lie in the whole body.
        let seen = self.seen_view(scroll, at);
        let view = Rect::from_x_y_ranges(
            if seen.width() > 0.0 { seen.x_range() } else { at.x_range() },
            if seen.height() > 0.0 { seen.y_range() } else { at.y_range() },
        );
        let max = self.max_offset(seen.size());
        let unit = |on: bool, at: f32, len: f32, room: f64| if on && room > 0.0 { reorder::edge_step(len, self.row, at, 1.0) } else { 0.0 };
        let from_start = if rtl { view.max.x - pos.x } else { pos.x - view.min.x };
        let x = unit(scroll.horizontal_on(), from_start, view.width(), max.x);
        let y = unit(scroll.vertical_on(), pos.y - view.min.y, view.height(), max.y);
        if x == 0.0 && y == 0.0 {
            return None;
        }
        reorder::mark_edge_step(ctx);
        let dt = crate::runtime::frame::facts(ctx).elapsed.clamp(0.0, 0.1);
        let to = self.clamped(scroll, seen.size(), ScrollPos { x: from.x + f64::from(x) * dt, y: from.y + f64::from(y) * dt });
        (to != from).then_some(to)
    }

    /// The scroll strips over the body rect `at`, from the content's last extent.
    pub(super) fn strips(&self, scroll: Scroll, at: Rect) -> Option<(Rect, Rect)> {
        strips_of(scroll, Vec2::new(self.last_extent.0, self.last_extent.1), at, self.thickness())
    }

    /// Takes the thickness of the strips from `tokens` and that of the bars from the scroll style, for `thickness`.
    pub(super) fn read_thickness(&mut self, tokens: &UiTokens) {
        self.strip = scroll_strip_height(tokens);
        self.bar = self.scroll_look().floating.lane();
    }

    /// How thick the body's strips and bars are.
    pub(super) fn thickness(&self) -> Thickness {
        Thickness { strip: self.strip, bar: self.bar }
    }

    /// The part of the body rect `at` the content scrolls through (`seen_within`), from the content's last extent.
    pub(super) fn seen_view(&self, scroll: Scroll, at: Rect) -> Rect {
        seen_within(scroll, Vec2::new(self.last_extent.0, self.last_extent.1), at, self.thickness(), self.frame_rtl)
    }

    /// The size of `seen_view` in the body rect the last pass showed; zero before the first.
    pub(super) fn last_seen(&self, scroll: Scroll) -> Vec2 {
        self.last.view.map_or(Vec2::ZERO, |view| self.seen_view(scroll, rect_of(view)).size())
    }

    /// The bottom of the body rect `at` as the container shows it: `at` is the room the body is offered, which reaches
    /// past the end of a container that hugs its height.
    pub(super) fn shown_bottom(&self, at: Rect) -> f32 {
        at.max.y.min(self.body_end).max(at.min.y)
    }

    /// The end padding right past the body, which holds an overlay bar. A footer parts the body from the padding below.
    pub(super) fn overlay_pad(&self, props: &ContainerProps, scroll: Scroll, tokens: &UiTokens) -> Vec2 {
        let pad = if scroll.has_overlay() { self.pads(props, tokens) } else { Vec2::ZERO };
        if self.footed { Vec2::new(pad.x, 0.0) } else { pad }
    }

    /// The tracks and spans of the bars that show in `view` and have room. The vertical bar stands at the body's end
    /// edge in the direction the regions stand in (`frame_rtl`).
    pub(super) fn scroll_geometry(&self, props: &ContainerProps, view: Rect, tokens: &UiTokens) -> Vec<(Bar, ScrollSpan)> {
        let Some(scroll) = scroll_of(props) else { return Vec::new() };
        let rtl = self.frame_rtl;
        let thickness = self.bar;
        let (ex, ey) = self.last_extent;
        let extent = Vec2::new(ex, ey);
        let (wide, tall) = indicated(scroll, extent, view.size(), self.thickness());
        let seen = self.seen_view(scroll, view).size();
        // An overlay bar's outer edge is the container's: the padding past the view's end edge holds it, and a vertical
        // bar keeps clear of the end edge within that padding.
        let mut past = self.overlay_pad(props, scroll, tokens);
        past.x -= scroll.clear.max(0.0).min(past.x);
        let mut bars = Vec::new();
        // Strips stand in for the vertical bar: an invisible track would compete for their hover.
        if tall && !scroll.has_strips() {
            let track = if rtl {
                let outer = view.min.x - past.x;
                Rect::from_min_max(Pos2::new(outer, view.min.y), Pos2::new((outer + thickness).min(view.max.x), view.max.y))
            } else {
                let outer = view.max.x + past.x;
                Rect::from_min_max(Pos2::new((outer - thickness).max(view.min.x), view.min.y), Pos2::new(outer, view.max.y))
            };
            let content = f64::from(ey).max(f64::from(seen.y));
            let span = ScrollSpan::new(0.0..content, self.offset.y..self.offset.y + f64::from(seen.y));
            bars.push((Bar { key: SCROLL_Y, axis: Axis::Y, track }, span));
        }
        if wide {
            let outer = self.shown_bottom(view) + past.y;
            // It leaves the corner to a vertical bar that shows in a lane of its own at the end edge.
            let corner = overflow_inset(scroll, extent, view.size(), self.thickness()).x.min(view.width().max(0.0));
            let (left, right) = if rtl { (view.min.x + corner, view.max.x) } else { (view.min.x, view.max.x - corner) };
            let track = Rect::from_min_max(Pos2::new(left, (outer - thickness).max(view.min.y)), Pos2::new(right, outer));
            let content = f64::from(ex).max(f64::from(seen.x));
            let span = ScrollSpan::new(0.0..content, self.offset.x..self.offset.x + f64::from(seen.x));
            bars.push((Bar { key: SCROLL_X, axis: Axis::X, track }, span));
        }
        bars.retain(|(bar, _)| bar.track.is_positive());
        bars
    }

    /// The largest offset of content seen through a view of `view`, the size of `seen_view`: the content's end is then
    /// at the view's.
    pub(super) fn max_offset(&self, view: Vec2) -> ScrollPos {
        ScrollPos { x: f64::from((self.last_extent.0 - view.x).max(0.0)), y: f64::from((self.last_extent.1 - view.y).max(0.0)) }
    }

    pub(super) fn clamp_offset(&mut self, scroll: Scroll, view: Vec2) {
        self.offset = self.clamped(scroll, view, self.offset);
    }

    pub(super) fn clamped(&self, scroll: Scroll, view: Vec2, offset: ScrollPos) -> ScrollPos {
        let max = self.max_offset(view);
        ScrollPos {
            x: if scroll.horizontal_on() { offset.x.clamp(0.0, max.x) } else { 0.0 },
            y: if scroll.vertical_on() { offset.y.clamp(0.0, max.y) } else { 0.0 },
        }
    }
}

/// After the real run of a scroll body that glides: the offset that puts the glide's child at the view's start, from
/// its place in this run (`at`, from the view shown at `shown`), within the offsets the content allows. A run that did
/// not reach the child ends the glide.
pub(super) fn aim_glide(glide: &mut Option<Glide>, at: Option<Vec2>, shown: ScrollPos, (extent, view): (Vec2, Vec2), scroll: Scroll) {
    let Some(aim) = glide.as_mut() else { return };
    let Some(at) = at else {
        *glide = None;
        return;
    };
    let most = (extent - view).max(Vec2::ZERO);
    let to = Vec2::new(
        if scroll.horizontal_on() { (shown.x as f32 + at.x).clamp(0.0, most.x) } else { shown.x as f32 },
        if scroll.vertical_on() { (shown.y as f32 + at.y).clamp(0.0, most.y) } else { shown.y as f32 },
    );
    aim.to = Some(to);
}
