//! Where a shown layer goes: its anchor, the region and screen it stays in, and the room its body has.

use super::host::{Layer, LayerMemory, OffAvoided, memory_slot};
use super::opener::{Opener, Opening, opener_anchor};
use super::place::{Anchor, FloatPlace, OverlayFit, Place, ViewportShare};
use super::props::Overlay;
use crate::runtime::egui::areas::{self};
use crate::runtime::egui::{pass, repaint};
use crate::runtime::env::{Env, EnvView, PopupRegion};
use crate::runtime::memory::MemoryStage;
use crate::runtime::overlay::{self};
use craft_behavior::OwnerClass;
use craft_behavior::overlay::{PlaceRequest, Placement, Side, place, place_with_horizontal_fallback};
use egui::emath::GuiRounding as _;
use egui::{Context, Id, Pos2, Rect};

/// The anchor of `overlay` in screen space: the opener's rect through the opener's own layer, else `own` (the
/// owner's rect) or the given rect or point, in the space `own_to_screen` maps. `exiting`: the layer fades out.
pub(crate) fn resolve_anchor(
    ctx: &Context,
    (id, exiting): (Id, bool),
    overlay: &Overlay,
    own: Rect,
    own_to_screen: egui::emath::TSTransform,
) -> Rect {
    if let Some(first) = &overlay.opener {
        let (opener, opening) = first.active(ctx, id, stored_opening(ctx, id, overlay, exiting));
        let to_screen = areas::layer_to_screen(ctx, opener.layer);
        return match opener_anchor(opener, opening, &overlay.place) {
            Anchor::Rect(rect) | Anchor::Corner(rect, _) => to_screen * rect,
            Anchor::Point(at) => to_screen * Rect::from_min_max(at, at),
            Anchor::Parent => parent_rect(ctx).unwrap_or(to_screen * opener.rect),
            // Includes `Panel`: the container step turns one inside a panel into that panel's rect, so one left here
            // had no panel and hangs from the opener.
            _ => to_screen * opener.rect,
        };
    }
    match &overlay.place {
        Place::Anchored { anchor: Anchor::Rect(rect) | Anchor::Corner(rect, _), .. } => own_to_screen * *rect,
        Place::Anchored { anchor: Anchor::Point(at), .. } => own_to_screen * Rect::from_min_max(*at, *at),
        Place::Anchored { anchor: Anchor::Parent, .. } => parent_rect(ctx).unwrap_or(own_to_screen * own),
        _ => own_to_screen * own,
    }
}

/// The placed panel rect, in screen space, of the layer whose body is running: the parent a layer opened now has.
/// `None` outside a layer or before the parent has been placed.
fn parent_rect(ctx: &Context) -> Option<Rect> {
    let parent = overlay::drawing_parent(ctx)?;
    overlay::entry(ctx, parent).map(|entry| entry.rect)
}

/// The overlay with the place's anchor that of the opener that opened it, for the anchors the host reads from the
/// place (`Pointer`, `Corner`, `Parent`).
pub(super) fn opened_overlay(ctx: &Context, id: Id, overlay: &Overlay, stored: Option<Opening>) -> Option<(Overlay, Opening)> {
    let first = overlay.opener.as_ref()?;
    let (opener, opening) = first.active(ctx, id, stored);
    let mut resolved = overlay.clone();
    if let Place::Anchored { anchor, .. } = &mut resolved.place {
        *anchor = opener_anchor(opener, opening, &overlay.place);
    }
    Some((resolved, opening))
}

/// Whether a layer of `overlay` may cover its anchor when it fits on neither side of it: a menu's layer (its key class
/// is [`OwnerClass::Menu`]) hung at the pointer, at a point, at the rect a context request named, or below or above
/// the control that opened it. No other overlay
/// covers its anchor: a tooltip or a popover at the pointer stays off it, unless its place asks for it
/// ([`Place::covering_anchor`]). `stored` is the opening the layer decided.
pub(super) fn layer_covers_anchor(ctx: &Context, id: Id, overlay: &Overlay, stored: Option<Opening>) -> bool {
    if matches!(overlay.place, Place::Anchored { covers: true, .. }) {
        return true;
    }
    if overlay.keys != OwnerClass::Menu {
        return false;
    }
    let (anchor, requested) = match &overlay.opener {
        Some(first) => {
            let (opener, opening) = first.active(ctx, id, stored);
            (opener_anchor(opener, opening, &overlay.place), opener.anchor.is_none() && matches!(opening, Opening::At(_)))
        }
        None => match &overlay.place {
            Place::Anchored { anchor, .. } => (anchor.clone(), false),
            Place::Float(_) => return false,
        },
    };
    match anchor {
        Anchor::Pointer | Anchor::Point(_) => true,
        // `opener_anchor` gives a requested rect only for a context request's opening.
        Anchor::Rect(_) => requested,
        // A menu that hangs below or above the control that opened it slides up over that control rather than
        // scrolling, as a context menu does: the release of the opening press picks a row only after a drag
        // (`overlay::begin_layer`), so a plain click on the control picks nothing that slid under the pointer. A
        // submenu beside its row keeps its side.
        Anchor::Response => matches!(overlay.place, Place::Anchored { side: Side::Below | Side::Above, .. }),
        _ => false,
    }
}

/// The opening the layer `id` of `overlay` decided when it appeared, `None` before the host has run for this showing.
/// `exiting`: the layer fades out.
pub(super) fn stored_opening(ctx: &Context, id: Id, overlay: &Overlay, exiting: bool) -> Option<Opening> {
    shown_memory(ctx, id, overlay, exiting).and_then(|memory| memory.opening)
}

/// What the layer `id` of `overlay` remembers of where it opened, read before its host runs in this pass. `None` where
/// the host decides that anew (`recall_shown`): in the pass the layer appears, also when it opens again while it fades
/// out, and in the pass of a right-click that hangs it at a new pointer.
fn shown_memory(ctx: &Context, id: Id, overlay: &Overlay, exiting: bool) -> Option<LayerMemory> {
    let anew = overlay::appears(ctx, id, exiting) || overlay.opener.as_ref().is_some_and(Opener::repoints);
    (!anew).then(|| MemoryStage::peek::<LayerMemory>(ctx, memory_slot(id)))
}

/// The region a layer opened in `env` is contained in: for a modal or floating window layer the region of the
/// embedded shell it is opened in (`AppShell::embedded`), for a popup the env's [`PopupRegion`]; `None` for a window's
/// own layers and for toasts and tooltips, which may reach past it.
pub(crate) fn region_for(env: &EnvView<'_>, overlay: &Overlay) -> Option<Rect> {
    match overlay.rank {
        crate::runtime::overlay::Rank::Popup => env.get::<PopupRegion>().0,
        rank if rank.is_modal() || matches!(rank, crate::runtime::overlay::Rank::Window) => {
            env.get::<crate::runtime::env::ShellEntry>().0.and_then(|shell| shell.region())
        }
        _ => None,
    }
}

/// The room a layer opened in the running viewport may take, in its points: the work area around a palette window,
/// whose layers show in popup windows of their own (`windows::popup_room`), else the window's safe rect.
pub fn layer_room(ctx: &Context) -> Rect {
    crate::runtime::windows::popup_room(ctx).map_or_else(|| areas::safe_rect(ctx), |popup| popup.room)
}

/// The screen rect a layer of `overlay` opened in `env` keeps inside: the layer room ([`layer_room`]), or the part of it
/// a contained layer's region leaves. A popup in a popup window of its own takes the whole room: the host places it
/// there without its [`PopupRegion`].
pub(crate) fn screen_for(ctx: &Context, env: &EnvView<'_>, overlay: &Overlay) -> Rect {
    let room = layer_room(ctx);
    if matches!(overlay.rank, crate::runtime::overlay::Rank::Popup) && crate::runtime::windows::popup_room(ctx).is_some() {
        return room;
    }
    region_for(env, overlay).map_or(room, |region| region.intersect(room))
}

/// Whether a layer of `overlay`, opened in `env`, has room on its side of the rect `panel` of its opener's panel or on
/// the opposite one: its least size and the size it opens at, and no less than a popup's least width and three controls'
/// height. `panel` is in the space of `layer`, the one the layer is opened in. A layer with no opener has no other rect to
/// hang from.
pub(crate) fn fits_by_panel(ctx: &Context, env: &Env, overlay: &Overlay, (layer, panel): (areas::Layer, Rect)) -> bool {
    let (Some(_), Place::Anchored { side, .. }) = (&overlay.opener, &overlay.place) else { return true };
    let to_screen = areas::layer_to_screen(ctx, layer);
    let (panel, overlay) = (to_screen * panel, overlay.in_screen(to_screen));
    // The rect the host places the layer in.
    let bounds = off_edge(&overlay, within_bounds(&overlay, screen_for(ctx, &env.view(), &overlay)), panel, env.tokens.space.pad.regular);
    let popup = egui::Vec2::new(env.tokens.size.popup_min, 3.0 * env.tokens.size.control.md);
    let least = overlay.size_limits.min.max(overlay.sized_by_body().size.unwrap_or_default()).max(popup);
    if matches!(side, Side::Below | Side::Above) {
        (panel.top() - bounds.top()).max(bounds.bottom() - panel.bottom()) >= least.y
    } else {
        (panel.left() - bounds.left()).max(bounds.right() - panel.right()) >= least.x.max(overlay.least_width(panel.width()))
    }
}

impl Overlay {
    /// The overlay as a layer opened in `env` shows: a modal or window layer contained in an embedded shell's region
    /// may take the whole region, since the region is what the host has to give; a popup kept in a [`PopupRegion`]
    /// keeps its cap.
    pub(crate) fn opened_in(&self, env: &Env) -> Overlay {
        let shell = self.rank.is_modal() || matches!(self.rank, crate::runtime::overlay::Rank::Window);
        let mut overlay = if shell && region_for(&env.view(), self).is_some() { self.in_region() } else { self.clone() };
        // Read the caller's current place before the host restores saved placement. A saved move alone must not
        // lift the opening cap, and public field updates must behave like the place builder.
        if matches!(self.place, Place::Float(FloatPlace { pos: Some(_), .. })) {
            overlay.opening_height = None;
        }
        // design: allow[style/token-read](an overlay has no style: the layer runtime turns its most-width role into points in the theme the layer opens in)
        overlay.most_points = overlay.most_width.map(|role| role.points(env.tokens.tokens()));
        overlay
    }

    /// The overlay as a layer contained in a region shows: its content may take the whole region.
    fn in_region(&self) -> Overlay {
        let mut overlay = self.clone();
        if let OverlayFit::ContentCapped(_) = overlay.fit {
            overlay.fit = OverlayFit::ContentCapped(ViewportShare::new(1.0, 1.0));
        }
        overlay.opening_height = None;
        overlay
    }

    /// `room` within what the safe rect `bounds`, cut to the overlay's own bounds (`within_bounds`) as the layer is
    /// placed in them, leaves a float placed by its top share ([`FloatPlace::room_in`](super::FloatPlace)).
    pub(crate) fn room_in(&self, bounds: Rect, room: egui::Vec2) -> egui::Vec2 {
        self.place.room_in(within_bounds(self, bounds), room)
    }
}

pub(super) fn anchor_rect(ctx: &Context, layer: &Layer<'_>, bounds: Rect, memory: &mut LayerMemory) -> Rect {
    resolved_anchor(ctx, layer.overlay, layer.anchor, bounds, layer.env.tokens.space.pad.regular, &mut memory.pointer_at)
}

/// The rect `layer` is placed inside: `kept_in` for its anchor as the host resolves it.
fn layer_bounds(layer: &Layer<'_>, bounds: Rect) -> Rect {
    kept_in(layer.overlay, layer.anchor, bounds, layer.env.tokens.space.pad.regular)
}

/// The part of the safe rect `bounds` a layer of `overlay` stays inside: within the overlay's own
/// [`bounds`](Overlay::bounds) when it sets them, in every placement kind. Bounds that miss the safe rect leave it whole.
fn within_bounds(overlay: &Overlay, bounds: Rect) -> Rect {
    overlay.bounds.map(|own| own.intersect(bounds)).filter(|both| !both.is_negative()).unwrap_or(bounds)
}

/// The least width the host shows a layer of `overlay` at, beside `anchor` in the safe rect `bounds`: a layer that fills
/// its bounds is as wide as the part of them it stays inside, where a panel reaches past the window.
pub(super) fn shown_least_width(overlay: &Overlay, anchor: Rect, bounds: Rect) -> f32 {
    let width = overlay.least_width(anchor.width());
    if overlay.fill_width.is_some() { width.min(within_bounds(overlay, bounds).width()) } else { width }
}

/// The rect a layer of `overlay` is placed and measured inside, the one rule the host and the body's measuring run
/// share: the safe rect `bounds` within the overlay's own bounds (`within_bounds`), and for a `Corner` anchor the part
/// of its rect (`resolved`, in screen space) within that, less `inset`, so a toast stays inside the body whose corner
/// it sits at.
fn kept_in(overlay: &Overlay, resolved: Rect, bounds: Rect, inset: f32) -> Rect {
    let bounds = within_bounds(overlay, bounds);
    match &overlay.place {
        Place::Anchored { anchor: Anchor::Corner(..), .. } => resolved.intersect(bounds).shrink(inset),
        _ => bounds,
    }
}

/// The anchor rect of `overlay` in screen space, the one rule the host and the body's measuring run share: a
/// `Corner` anchor the corner of the rect it is kept in (`kept_in`), a `Pointer` anchor from `pointer_at` (the pointer
/// where the layer opened, taken from the pointer now when none is recorded), any other from `resolved`.
fn resolved_anchor(ctx: &Context, overlay: &Overlay, resolved: Rect, bounds: Rect, inset: f32, pointer_at: &mut Option<Pos2>) -> Rect {
    let point = |at: Pos2| Rect::from_min_max(at, at);
    match &overlay.place {
        Place::Anchored { anchor: Anchor::Corner(_, at), .. } => point(at.pos_in_rect(&kept_in(overlay, resolved, bounds, inset))),
        Place::Anchored { anchor: Anchor::Pointer, .. } => {
            point(*pointer_at.get_or_insert_with(|| areas::pointer_pos(ctx).unwrap_or(bounds.center())))
        }
        _ => resolved,
    }
}

/// The room a layer's body is measured in before the layer is placed: `content_room` for the anchor as the host
/// resolves it in this pass, inside the screen rect the layer opened in `env` keeps inside.
/// `id` is the layer, whose memory holds the pointer where it opened; `exiting`: it fades out. `own` and `own_to_screen`
/// are the owner's rect and its layer's map to screen space.
#[expect(
    clippy::too_many_arguments,
    reason = "the measuring room reads the pass facts the caller holds as separate values; a struct would only restate them"
)]
pub(crate) fn measuring_room(
    ctx: &Context,
    env: &Env,
    (id, exiting): (Id, bool),
    overlay: &Overlay,
    own: Rect,
    own_to_screen: egui::emath::TSTransform,
    inset: f32,
    rtl: bool,
) -> Option<egui::Vec2> {
    let memory = shown_memory(ctx, id, overlay, exiting).unwrap_or_default();
    let stored = memory.opening;
    let covers = layer_covers_anchor(ctx, id, overlay, stored);
    let opened = opened_overlay(ctx, id, overlay, stored);
    let overlay = opened.as_ref().map_or(overlay, |(overlay, _)| overlay);
    if !matches!(overlay.place, Place::Anchored { .. }) {
        return None;
    }
    // The caller's bounds are in the owner's layer space, as an anchor rect is.
    let mapped = overlay.in_screen(own_to_screen);
    let overlay = &*mapped;
    let bounds = screen_for(ctx, &env.view(), overlay);
    let resolved = resolve_anchor(ctx, (id, exiting), overlay, own, own_to_screen);
    let mut pointer_at = memory.pointer_at;
    let anchor = resolved_anchor(ctx, overlay, resolved, bounds, inset, &mut pointer_at);
    let kept = off_edge(overlay, kept_in(overlay, resolved, bounds, inset), anchor, inset);
    Some(content_room(overlay, covers, bounds, kept, anchor, rtl, env.tokens.space.inset.screen))
}

/// The rect an anchored layer of `overlay` is placed in from the rect `bounds` it is kept in: for a layer that keeps
/// off the edges ([`Overlay::off_edge`]) `bounds` less `inset` on every side, widened to take in the part of its
/// `anchor` inside `bounds`, so a list still lines up with a control nearer the edge than `inset`. `bounds` when the
/// inset leaves no room, and for every other layer. The fit's cap stays a share of `bounds`.
fn off_edge(overlay: &Overlay, bounds: Rect, anchor: Rect, inset: f32) -> Rect {
    let shrunk = bounds.shrink(inset);
    if !overlay.off_edge || !shrunk.is_positive() {
        return bounds;
    }
    let held = anchor.intersect(bounds);
    if held.is_negative() { shrunk } else { shrunk.union(held) }
}

/// The most a layer's body may take: the fit's share of the safe rect `bounds` (`Overlay::capped_size`, with the
/// screen inset `gap`), at least as wide as the layer's least width, or the whole safe rect; for a float placed by its
/// top share, no taller than the room below its top.
fn cap(overlay: &Overlay, bounds: Rect, anchor: Rect, gap: f32) -> egui::Vec2 {
    let cap = overlay.capped_size(bounds.size(), gap);
    let cap = match overlay.fit {
        OverlayFit::ContentCapped(_) => egui::Vec2::new(cap.x.max(overlay.least_width(anchor.width())), cap.y),
        _ => cap,
    };
    // A layer that names its most width offers its body no more across, at least its least width.
    let cap = match overlay.most_points {
        Some(most) => egui::Vec2::new(cap.x.min(most.max(overlay.least_width(anchor.width()))), cap.y),
        None => cap,
    };
    overlay.room_in(bounds, cap)
}

/// The room a layer offers its content before it is placed: the cap (a share of the safe rect `bounds`), and for an
/// anchored layer the cap within the larger side of its anchor along the side's axis, inside `kept` (`kept_in`), or
/// within `kept` for a layer that `covers` its anchor. Content measured in it fits wherever `placement` puts it: on its
/// preferred side when it fits there, else on the larger side, or over the anchor.
pub(crate) fn content_room(overlay: &Overlay, covers: bool, bounds: Rect, kept: Rect, anchor: Rect, rtl: bool, gap: f32) -> egui::Vec2 {
    let cap = cap(overlay, bounds, anchor, gap);
    let Place::Anchored { side, .. } = &overlay.place else { return cap.min(bounds.size()) };
    if overlay.keys == OwnerClass::Menu && matches!(side, Side::Start | Side::End) {
        // Measure the menu before deciding whether it fits beside its opener or needs the vertical fallback.
        return cap.min(kept.size());
    }
    let request = PlaceRequest::new(anchor, cap, kept).side(*side).rtl(rtl).min_width(overlay.min_width).covers_anchor(covers);
    let on = |side: Side| place(&request.kept(Some(side))).size;
    let (vertical, other) = match side {
        Side::Below => (true, Side::Above),
        Side::Above => (true, Side::Below),
        Side::Start => (false, Side::End),
        _ => (false, Side::Start),
    };
    let (preferred, other) = (on(*side), on(other));
    if vertical { egui::Vec2::new(preferred.x, preferred.y.max(other.y)) } else { egui::Vec2::new(preferred.x.max(other.x), preferred.y) }
}

/// The room a body has when its layer stands off the rect it avoids: `room` (`content_room` for its anchor) less what the
/// rect takes. `None` when the rect takes nothing or leaves less than half of `room`. `content` gives `content_room` for
/// another anchor.
fn room_off_avoided(overlay: &Overlay, anchor: Rect, room: egui::Vec2, content: impl Fn(Rect) -> egui::Vec2) -> Option<egui::Vec2> {
    let Place::Anchored { side, avoid: Some(avoid), .. } = &overlay.place else { return None };
    let (vertical, reach) = (is_vertical(*side), anchor.union(*avoid));
    let (across, down) = if vertical { (anchor, reach) } else { (reach, anchor) };
    let off = content(Rect::from_x_y_ranges(across.x_range(), down.y_range()));
    let (left, whole) = (along(*side, off), along(*side, room));
    if left >= whole || left < whole / 2.0 {
        return None;
    }
    Some(rounded_along(*side, if vertical { egui::vec2(room.x, left) } else { egui::vec2(left, room.y) }))
}

const fn is_vertical(side: Side) -> bool {
    matches!(side, Side::Above | Side::Below)
}

/// The part of `size` on the axis a layer on `side` hangs along.
const fn along(side: Side, size: egui::Vec2) -> f32 {
    if is_vertical(side) { size.y } else { size.x }
}

/// `room` rounded down, along the axis a layer on `side` hangs along, to a step egui rounds a size to, so the rounded size
/// of a body that fills it is not larger than the room.
fn rounded_along(side: Side, room: egui::Vec2) -> egui::Vec2 {
    let rounded = |room: f32| (room - TOUCHING).floor_ui().max(0.0);
    if is_vertical(side) { egui::vec2(room.x, rounded(room.y)) } else { egui::vec2(rounded(room.x), room.y) }
}

/// A body this much smaller than its room fills it: its size is rounded to a fraction of a point.
const ROUNDED: f32 = 0.05;

/// An overlap no deeper than this is two edges that meet, rounded, as `craft_behavior::overlay` places by.
const TOUCHING: f32 = 0.01;

/// The room of a layer without a measured size in the place `placed` it took for `request`, where `room` is left: the size
/// its body takes in it is the one the layer is placed by next pass. A body that filled the room beside the anchor and
/// covers the rect the layer avoids is laid out again in the room off that rect (`off_avoided`). One that takes more than
/// that room has no use for it and gets its whole room back.
fn unmeasured_room(
    ctx: &Context,
    request: &PlaceRequest,
    placed: &Placement,
    room: egui::Vec2,
    off_avoided: impl Fn() -> Option<egui::Vec2>,
    memory: &mut LayerMemory,
) -> egui::Vec2 {
    if placed.anchor != request.anchor {
        // It is laid out in the room there now, which is larger than the offered one once the rect takes less.
        memory.off_avoided = memory.off_avoided.and_then(|offer| match offer.least {
            Some(_) => Some(offer),
            None => off_avoided().map(|room| OffAvoided { room, ..offer }),
        });
        // A body that fits here keeps the room it takes.
        return rounded_along(placed.side, room).max(request.size.min(room));
    }
    let covers = request.avoid.is_some_and(|avoid| avoid.intersect(placed.rect).size().min_elem() > TOUCHING);
    let taken = along(placed.side, request.size);
    let Some(off) = off_avoided() else {
        // The body gets its whole room this pass, so the length it takes next is not its least in an offered one. A least
        // length it already showed still holds.
        memory.off_avoided = memory.off_avoided.filter(|offer| offer.least.is_some());
        return room;
    };
    let holds = |length: f32| length <= along(placed.side, off) + ROUNDED;
    let same = |offered: egui::Vec2| (offered - off).abs().max_elem() <= TOUCHING;
    let offered = match memory.off_avoided {
        // The body was laid out in a room of another size: what it takes in this one is not known yet.
        Some(OffAvoided { least: None, room: before, .. }) if !same(before) => None,
        // The body was laid out in the offered room last pass, so what it takes now is its least.
        Some(OffAvoided { least: None, .. }) if covers && !holds(taken) => Some(taken),
        Some(OffAvoided { least: None, .. }) => return off,
        // A body whose least length the room does not hold is not asked again, so it does not alternate.
        Some(OffAvoided { least: Some(least), .. }) if !holds(least) => return room,
        _ if taken < along(placed.side, room) - ROUNDED || !covers => return room,
        _ => None,
    };
    memory.off_avoided = Some(OffAvoided { anchor: request.anchor, room: off, least: offered });
    repaint::request_next_frame(ctx, pass::current_viewport(ctx));
    if offered.is_some() { room } else { off }
}

/// Where the layer goes and the room its body has there.
pub(super) struct Placed {
    pub(super) at: Pos2,
    /// The side of the anchor an anchored layer took by its size; `None` while its size is unknown.
    pub(super) side: Option<Side>,
    /// The side the layer asked for when it took `side`.
    pub(super) asked: Option<Side>,
    /// The most the body may take from `at`: what the viewport leaves, within the fit's cap.
    pub(super) room: egui::Vec2,
}

/// The pure placement of the anchored forms; the center or the given position for floats, kept inside the safe rect
/// within the overlay's bounds (`within_bounds`). An automatically centered float keeps its whole rect inside when it fits and
/// remembers its opening top edge (`memory`, [`LayerMemory::kept_top`]) as its height changes. Other floats follow
/// the keep rule moves follow (`Overlay::drag_bounds`). A float that keeps only its title strip inside has the room
/// it would have with the whole of it inside, so a move past an edge
/// leaves its size as it was. An anchored layer takes its side by its size: below its anchor, above when the room below
/// is too short and the room above is larger, and keeps that side while it stays open, asks for the same side, and the
/// content fits there or that side is the larger. A layer that follows its anchor ([`Place::following_anchor`]) takes
/// its side anew in each pass. A layer that `covers` its anchor ([`layer_covers_anchor`]) and fits
/// neither side keeps its height within the bounds and slides over the anchor. Before its size is known (a popup's
/// first, hidden pass) it takes no side and its body is offered `content_room`, so the size it measures decides the
/// side. A body that fills that room and covers the rect it avoids is offered the room off the rect from then on, while
/// its anchor stays where it is, unless its least size is larger than that room ([`LayerMemory::off_avoided`]).
pub(super) fn placement(
    ctx: &Context,
    layer: &Layer<'_>,
    covers: bool,
    size: Option<egui::Vec2>,
    bounds: Rect,
    anchor: Rect,
    memory: &mut LayerMemory,
) -> Placed {
    let rtl = layer.env.layer_direction().is_rtl();
    let gap = layer.env.tokens.space.inset.screen;
    let cap = cap(layer.overlay, bounds, anchor, gap);
    match &layer.overlay.place {
        Place::Anchored { side, align, flips_across, offset, clear, avoid, follows, .. } => {
            memory.forget_top();
            memory.off_avoided = memory.off_avoided.filter(|offer| offer.anchor == anchor);
            let kept = off_edge(layer.overlay, layer_bounds(layer, bounds), anchor, layer.env.tokens.space.pad.regular);
            let content = |anchor: Rect| content_room(layer.overlay, covers, bounds, kept, anchor, rtl, gap);
            let off_avoided = || room_off_avoided(layer.overlay, anchor, content(anchor), content);
            let Some(size) = size else {
                let off = memory.off_avoided.filter(|offer| offer.least.is_none()).and_then(|_| off_avoided());
                let room = off.unwrap_or_else(|| content(anchor));
                return Placed { at: anchor.left_bottom().clamp(kept.min, kept.max), side: None, asked: None, room };
            };
            // The side taken in an earlier pass is the preferred one while the layer stays open and asks for the same side:
            // it stays while the content fits there or that side is the larger, so a size measured later (a body that
            // grew) still flips it. A host that asks for another side gets that side's placement. A layer that follows its
            // anchor keeps no side, since the side was taken for an anchor that stood elsewhere.
            let taken = overlay::entry(ctx, layer.id)
                .filter(|entry| !*follows && entry.asked == Some(*side))
                .and_then(|entry| entry.side)
                .filter(|taken| is_vertical(*taken) == is_vertical(*side))
                .unwrap_or(*side);
            let request = PlaceRequest::new(anchor, size, kept)
                .side(taken)
                .align(*align)
                .rtl(rtl)
                .min_width(layer.overlay.min_width)
                .flips_across(*flips_across)
                .covers_anchor(covers)
                .offset(offset.unwrap_or(egui::Vec2::ZERO))
                .clear(*clear)
                .avoid(*avoid);
            let menu = layer.overlay.keys == OwnerClass::Menu;
            let placed = place_with_horizontal_fallback(&request, menu);
            // The room is what the side the layer took leaves for a body as large as the cap, or for a layer that covers
            // its anchor, what the bounds leave. It counts from where the layer stands: a layer that stood off `avoid`
            // has the room past it, however large its body grows.
            let mut most = request.kept(Some(placed.side)).size(cap).avoid(None);
            most.anchor = placed.anchor;
            let room = place(&most).size;
            let room = if layer.size.is_some() { room } else { unmeasured_room(ctx, &request, &placed, room, off_avoided, memory) };
            Placed { at: placed.rect.min, side: Some(placed.side), asked: Some(*side), room }
        }
        Place::Float(float) => {
            let kept = within_bounds(layer.overlay, bounds);
            let mut min = float.top_left_in(kept, size.unwrap_or_default());
            if !float.is_centered() {
                if !layer.gesture {
                    memory.forget_top();
                }
            } else if size.is_some() {
                min.y = memory.kept_top(ctx, kept, min.y);
            }
            let size = size.unwrap_or_default();
            let rect = Rect::from_min_size(min, size);
            let inside = crate::contract::body::keep_inside(rect, kept).min;
            // Automatic centering uses whole-rectangle containment; explicit and user-moved positions still use
            // the configured drag rule. Keep the opening top unchanged for shrinking.
            let at = if float.is_centered() { inside } else { layer.overlay.drag_bounds.keep(rect, kept, &layer.env.tokens).min };
            Placed { at, side: None, asked: None, room: (kept.max - inside).max(egui::Vec2::ZERO).min(cap) }
        }
    }
}

#[cfg(feature = "suite")]
pub(crate) mod fill_panel_tests {
    use super::{Overlay, Rect, shown_least_width};
    use crate::runtime::env::EnclosingPanel;
    use crate::testing::trial;
    use egui::emath::TSTransform;
    use egui::pos2;

    /// A layer that fills its panel shows as wide as the part of the panel inside the window, less the padding on the
    /// side that is inside.
    #[trial]
    fn a_filling_layer_is_no_wider_than_the_part_of_its_panel_in_the_window() {
        let (window, pad) = (Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0)), 10.0);
        let anchor = Rect::from_min_max(pos2(20.0, 20.0), pos2(60.0, 40.0));
        let panel = |left: f32, right: f32| {
            let rect = Rect::from_min_max(pos2(left, 0.0), pos2(right, 500.0));
            EnclosingPanel::placed((crate::runtime::egui::LayerId::background(), rect), TSTransform::IDENTITY)
        };
        let width = |panel: EnclosingPanel| {
            let filling = Overlay::popover().fill_panel(true).filling(&panel, pad);
            filling.map(|filling| shown_least_width(&filling, anchor, window))
        };
        assert_eq!(width(panel(0.0, 400.0)), Some(380.0), "a panel in the window is filled");
        assert_eq!(width(panel(-200.0, 200.0)), Some(190.0), "past the left edge");
        assert_eq!(width(panel(700.0, 1100.0)), Some(90.0), "past the right edge");
        assert_eq!(width(panel(0.0, 2.0 * pad)), None, "padding alone leaves no column");
        assert!(Overlay::popover().filling(&panel(0.0, 400.0), pad).is_none(), "a layer without the option keeps its own width");
    }
}
