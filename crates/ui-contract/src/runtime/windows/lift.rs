//! Lifted layers: a palette window is an OS window above the main window, so it would cover a menu, a list or a flyout
//! the main window draws under it. A dialog would be covered too, by a floating document window and, on Windows, by a
//! palette the main window owns. Such a layer stays in its window, where its input, focus and keys are, and is also
//! painted into an OS window above the palettes, at the place it has on the desktop. The pointer events that window
//! gets go back to the layer's own window.
//!
//! The mark of a drop target is lifted too while a drag moves another window over it ([`lift_drop_mark`]).

use super::host::desktop_scale_of;
use super::native::{WindowAction, act, restack, stands_on_top};
use super::shell::{SeeThrough, base_shell, os_of, see_through};
use super::viewport::{
    SizeOwner, ViewportOpen, applied_level, os_owners, show_viewport, stands_above_layers, take_close_request, yield_to_inline_popup,
};
use super::{FOCUS_HANDOFF_WAIT, Record, WindowHost, WindowLevel, WindowSpec, app_away, is_document, mark_window, note_raised, opens_over, shared};
use crate::runtime::egui::{areas, files, input as raw_input, pass, viewports};
use crate::runtime::frame::{PerViewport, WindowInput, window_input};
use crate::runtime::memory::{sub, unique};
use crate::runtime::{cursor, drag, overlay};
use craft_behavior::{Cursor, CursorPriority};
use craft_host::target::Os;
use egui::{Context, Event, Id, PointerButton, Pos2, Rect, ViewportId};

/// A layer to lift, once its body ran in its own window.
pub(crate) struct LiftOpen {
    /// The layer's id.
    pub id: Id,
    /// Its egui layer, whose shapes are painted.
    pub layer: areas::Layer,
    /// Its rect in its window's points.
    pub rect: Rect,
    /// Its opacity after the open or close fade and the overlay's own opacity.
    pub opacity: f32,
    /// Whether it fades in or out in this pass.
    pub fading: bool,
    /// A tooltip is lifted only over a layer that is.
    pub tooltip: bool,
    /// An app-modal layer is lifted over the document windows that stand above its window and, on Windows, over the
    /// palettes its window owns. Every other palette hides for it or goes behind its window.
    pub modal: bool,
    /// Whether the layer takes the pointer; the window of one that does not lets it through.
    pub takes_pointer: bool,
}

/// A layer or a drop mark shown in a window above the palettes.
#[derive(Clone, Debug)]
struct Lift {
    window: ViewportId,
    /// The window the layer is in, which the lifted window's input and focus belong to. For a drop mark, the window that
    /// had the focus as the mark appeared.
    owner: ViewportId,
    layer: Id,
    /// The window whose drop marks this one is for, and whether it showed one in the frame it was last shown in; `None`
    /// for a layer.
    marks: Option<(ViewportId, bool)>,
    /// Whether the window was on the screen above every palette before the frame it was last shown in.
    on_top: bool,
    /// The root frame in which `rect` last moved to another place.
    moved: Option<u64>,
    rect: Rect,
    /// The factor from the owner's points to the lifted window's points.
    ratio: f32,
    /// The root frame it was last shown in.
    frame: u64,
    /// The root frame in which this lift first showed.
    since: u64,
    /// The windows it goes above that had come in front in an earlier frame, the palettes and the lifted windows of the
    /// layers around it: this window comes in front of one that joined them since.
    below: Vec<ViewportId>,
    /// The buttons pressed in the lifted window that have not come up, and where the pointer last was, in the owner's
    /// points: a window that closes under a press gets no release.
    down: Vec<HeldButton>,
    at: Pos2,
    /// Where that move was in the lifted window. A button event repeats it although the window may have moved since.
    moved_at: Option<Pos2>,
    /// The files hovering over this window, repeated in every input of the owner until they leave.
    hovered_files: Vec<egui::HoveredFile>,
    /// The egui layer of an app-modal layer, and what the layers above it in the owner last painted: the window covers
    /// them there, so it shows them too. `None` for other layers.
    modal: Option<(areas::Layer, Kept)>,
}

impl Lift {
    /// Whether the window's input still counts in `frame`: it was shown in it or in the one before. Whether the layer
    /// is above the palettes now is [`Lifts::stands`].
    fn live(&self, frame: u64) -> bool {
        self.frame + 1 >= frame
    }
}

/// The lifted layers of one context.
#[derive(Default)]
pub(super) struct Lifts {
    shown: Vec<Lift>,
    /// Keeps layers whose windows could not open, with their owner and last shown root frame.
    failed: Vec<(ViewportId, Id, u64)>,
    /// The layers that show in no window above the palettes while the app is away or they fade, with their owner and the
    /// root frame they were last shown in. The palettes stay as they are for them.
    resting: Vec<(ViewportId, Id, u64)>,
    /// The pass time until which the focus may be on its way between a lifted window and its owner
    /// ([`focus_on_its_way`]).
    focus_until: f64,
    /// The events of the lifted windows on their way to the window their layer is in.
    events: Vec<LiftInput>,
    /// Delivered presses whose lift closed or whose native release was discarded.
    cancelled: Vec<(ViewportId, PointerButton)>,
    /// For each owner, the window of its own or of a lifted layer of it that the pointer was last reported in. A leave
    /// another of them reports after it is an old one.
    pointer: Vec<(ViewportId, ViewportId)>,
    /// The layers whose bodies are running and that can show above the palettes, each with its window, the outermost first.
    running: Vec<(ViewportId, Id)>,
    /// The layers whose bodies ran inside one that is still running.
    waiting: Vec<Waiting>,
    /// The windows whose top modal shows above the document windows or can, with that modal and the root frame that said
    /// so last ([`lifts_modal_of`]).
    modals: Vec<(ViewportId, Id, u64)>,
    /// Keeps each owner's ghost paint in screen space for its lifted windows' next pass.
    ghosts: Vec<(ViewportId, Kept)>,
    /// The windows whose targets the drag that began in this root frame has marked while it moved a window: each has a
    /// window for its marks until the drag ends ([`lift_drop_mark`]).
    marked: (Option<u64>, Vec<ViewportId>),
}

/// Paint of an owner's layers, in its screen space, for its lifted windows' next pass.
#[derive(Clone, Debug, Default)]
struct Kept {
    shapes: Vec<egui::epaint::ClippedShape>,
    /// The root frame of the last change that asked for a pass.
    asked: Option<u64>,
}

/// The frames egui paints for one repaint request: the one asked for, and one more to let things settle.
const FRAMES_PER_REQUEST: u64 = 2;

impl Kept {
    /// Keeps `shapes`, painted in the root frame `frame`, and returns whether the lifted windows need another pass to
    /// show them. Content may make its paint callback anew in each pass, so a new callback at the same place asks for
    /// none in the frames an earlier change brought, and the owner comes to rest.
    fn keep(&mut self, shapes: Vec<egui::epaint::ClippedShape>, frame: u64) -> bool {
        let brought = self.asked.is_some_and(|asked| frame <= asked + FRAMES_PER_REQUEST);
        let asks = !same_paint(&self.shapes, &shapes) || (!brought && self.shapes != shapes);
        self.shapes = shapes;
        if asks {
            self.asked = Some(frame);
        }
        asks
    }
}

/// A native event received in a lift and waiting for its owner.
struct LiftInput {
    owner: ViewportId,
    window: ViewportId,
    event: Event,
}

impl LiftInput {
    fn button(&self) -> Option<ForwardedButton> {
        match self.event {
            Event::PointerButton { button, pressed, .. } => Some(ForwardedButton::new(self.window, button, pressed)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct HeldButton {
    native: PointerButton,
    delivered: PointerButton,
}

struct ForwardedButton {
    window: ViewportId,
    held: HeldButton,
    pressed: bool,
}

impl ForwardedButton {
    fn new(window: ViewportId, button: PointerButton, pressed: bool) -> Self {
        Self { window, held: HeldButton { native: button, delivered: button }, pressed }
    }
}

/// Button events forwarded to an owner, in the order in which its raw input sees them.
#[derive(Default)]
pub(crate) struct LiftedButtons(Vec<ForwardedButton>);

/// A layer whose body ran: its window, and the layers it was opened inside, the outermost first.
struct Waiting {
    owner: ViewportId,
    around: Vec<Id>,
    open: LiftOpen,
}

impl Lifts {
    /// Discards the native input waiting for an owner while the host drives the app with injected input.
    fn discard_input(&mut self, owner: ViewportId, native: &[Event]) -> bool {
        let released = |event: &Event| match event {
            Event::PointerButton { button, pressed: false, .. } => Some(*button),
            _ => None,
        };
        let mut buttons: Vec<_> = native.iter().filter_map(released).collect();
        self.events.retain(|queued| {
            if queued.owner != owner {
                return true;
            }
            buttons.extend(released(&queued.event));
            false
        });
        let cancelled = self.cancel_native_buttons(owner, &buttons);
        self.pointer.retain(|(of, _)| *of != owner);
        for lift in self.shown.iter_mut().filter(|lift| lift.owner == owner) {
            lift.hovered_files.clear();
        }
        cancelled
    }

    fn take_events(&mut self, owner: ViewportId) -> Vec<LiftInput> {
        let (queued, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.events).into_iter().partition(|input| input.owner == owner);
        self.events = others;
        queued
    }

    fn cancel_buttons(&mut self, owner: ViewportId, buttons: &[PointerButton]) -> bool {
        let before = self.cancelled.len();
        for button in buttons {
            if self.shown.iter().any(|lift| lift.owner == owner && lift.down.iter().any(|held| held.delivered == *button))
                && !self.cancelled.contains(&(owner, *button))
            {
                self.cancelled.push((owner, *button));
            }
        }
        self.release_buttons(owner, buttons);
        self.cancelled.len() > before
    }

    fn cancel_native_buttons(&mut self, owner: ViewportId, buttons: &[PointerButton]) -> bool {
        let delivered: Vec<_> = self
            .shown
            .iter()
            .filter(|lift| lift.owner == owner)
            .flat_map(|lift| &lift.down)
            .filter(|held| buttons.contains(&held.native))
            .map(|held| held.delivered)
            .collect();
        self.cancel_buttons(owner, &delivered)
    }

    fn finish_buttons(&mut self, owner: ViewportId, buttons: LiftedButtons, admitted: bool) {
        for ForwardedButton { window, held, pressed } in buttons.0 {
            if admitted {
                if !pressed || window != owner {
                    self.release_buttons(owner, &[held.delivered]);
                }
                if pressed && let Some(lift) = self.shown.iter_mut().find(|lift| lift.window == window) {
                    lift.down.push(held);
                }
            } else if !pressed {
                self.cancel_native_buttons(owner, &[held.native]);
            }
        }
    }

    fn release_buttons(&mut self, owner: ViewportId, buttons: &[PointerButton]) {
        for lift in self.shown.iter_mut().filter(|lift| lift.owner == owner) {
            lift.down.retain(|held| !buttons.contains(&held.delivered));
        }
    }

    /// Whether the window of the layer `id` of `owner` could not open the last time the layer tried.
    fn refused(&self, owner: ViewportId, id: Id) -> bool {
        self.failed.iter().any(|(of, layer, _)| *of == owner && *layer == id)
    }

    /// The layer `id` stays in its window `owner` although a document window overlaps it: the documents make way for it
    /// if it is a modal ([`lifts_modal_of`]).
    fn stays_inline(&mut self, owner: ViewportId, id: Id) {
        self.modals.retain(|(of, layer, _)| (*of, *layer) != (owner, id));
    }

    /// Whether `lift` shows its layer above the palettes in the root frame `frame`: its window was shown in it and did
    /// not fail after. The record of a window shown before stays for its pending releases and drops ([`Lift::live`]).
    fn stands(&self, lift: &Lift, frame: u64) -> bool {
        lift.frame == frame && !self.refused(lift.owner, lift.layer)
    }

    /// Whether a button pressed in the window of the layer `id` of `owner` is still down.
    fn holds_press(&self, owner: ViewportId, id: Id) -> bool {
        self.shown.iter().any(|lift| lift.owner == owner && lift.layer == id && !lift.down.is_empty())
    }

    /// Whether `event`, reported by `window`, stands for `owner`: a leave does only while the pointer is in `window`.
    fn follow_pointer(&mut self, owner: ViewportId, window: ViewportId, event: &Event) -> bool {
        let inside = self.pointer.iter().position(|(of, _)| *of == owner);
        match event {
            Event::PointerMoved(_) | Event::PointerButton { .. } => match inside {
                Some(at) => self.pointer[at].1 = window,
                None => self.pointer.push((owner, window)),
            },
            Event::PointerGone => match inside {
                Some(at) if self.pointer[at].1 != window => return false,
                Some(at) => _ = self.pointer.swap_remove(at),
                None => {}
            },
            _ => {}
        }
        true
    }

    /// Windows can deliver the first wheel to a lift before it reports a pointer move.
    /// Locate that wheel over the lift in the owner's coordinates, where the menu reads it.
    fn place_wheel(&mut self, owner: ViewportId, window: ViewportId, at: Pos2, frame: u64) {
        if self.pointer.contains(&(owner, window)) {
            return;
        }
        let Some(lift) = self.shown.iter_mut().find(|lift| lift.window == window && lift.live(frame) && lift.rect.contains(at)) else {
            return;
        };
        lift.at = at;
        let moved = Event::PointerMoved(at);
        self.follow_pointer(owner, window, &moved);
        self.events.push(LiftInput { owner, window, event: moved });
    }
}

/// Drops every lifted-layer entry of an owner that is no longer open. A newly opened owner may not be reported yet,
/// so a lift shown in this root frame or the last keeps its owner, and the root is always open.
pub(super) fn drop_closed_owners(ctx: &Context) {
    let frame = pass::root_frame_nr(ctx);
    let mut open: Vec<ViewportId> = viewports::reported(ctx).into_iter().map(|(window, _)| window).collect();
    open.push(ViewportId::ROOT);
    shared(ctx, |shared| {
        let lifts = &mut shared.lifts;
        open.extend(lifts.shown.iter().filter(|lift| lift.live(frame)).map(|lift| lift.owner));
        open.extend(lifts.failed.iter().filter(|(_, _, shown)| *shown + 1 >= frame).map(|(owner, _, _)| *owner));
        lifts.resting.retain(|(_, _, shown)| *shown + 1 >= frame);
        lifts.shown.retain(|lift| open.contains(&lift.owner));
        lifts.failed.retain(|(owner, _, shown)| open.contains(owner) && *shown + 1 >= frame);
        lifts.events.retain(|input| open.contains(&input.owner));
        lifts.cancelled.retain(|(owner, _)| open.contains(owner));
        lifts.pointer.retain(|(owner, _)| open.contains(owner));
        lifts.waiting.retain(|waiting| open.contains(&waiting.owner));
        lifts.running.retain(|(owner, _)| open.contains(owner));
        lifts.ghosts.retain(|(owner, _)| open.contains(owner));
        lifts.modals.retain(|(owner, _, _)| open.contains(owner));
        lifts.marked.1.retain(|target| open.contains(target));
    });
}

/// Whether a lifted layer shown in this root frame has a topmost window.
pub(super) fn has_topmost_window(ctx: &Context) -> bool {
    any_shown(ctx, |record| record.marks.is_none() && !record.is_hidden() && record.stood_at == Some(egui::WindowLevel::AlwaysOnTop))
}

/// Whether the window of a lifted layer shown in this root frame still has to come in front, or has a focus that its
/// owner has not been asked to take back.
pub(super) fn waits(ctx: &Context) -> bool {
    let owes_focus = |record: &Record| !record.lift_focused && record.facts.is_some_and(|facts| facts.focus_reported);
    any_shown(ctx, |record| record.lift_restack_owed || owes_focus(record))
}

/// Whether `test` holds for the window of a lifted layer shown in this root frame.
fn any_shown(ctx: &Context, test: impl Fn(&Record) -> bool) -> bool {
    let frame = pass::root_frame_nr(ctx);
    let shown: Vec<_> = shared(ctx, |shared| {
        let lifts = &shared.lifts;
        lifts.shown.iter().filter(|lift| lifts.stands(lift, frame)).map(|lift| lift.window).collect()
    });
    shown.into_iter().any(|window| PerViewport::<Record>::with_existing(ctx, window, |record| test(record)).unwrap_or(false))
}

/// Whether any lifted-layer state belongs to `owner`.
#[cfg(feature = "testing")]
pub(crate) fn has_lift_state(ctx: &Context, owner: ViewportId) -> bool {
    shared(ctx, |shared| {
        let lifts = &shared.lifts;
        lifts.shown.iter().any(|lift| lift.owner == owner)
            || lifts.failed.iter().chain(&lifts.resting).any(|(of, _, _)| *of == owner)
            || lifts.events.iter().any(|input| input.owner == owner)
            || lifts.cancelled.iter().any(|(of, _)| *of == owner)
            || lifts.pointer.iter().any(|(of, _)| *of == owner)
            || lifts.waiting.iter().any(|waiting| waiting.owner == owner)
            || lifts.running.iter().any(|(of, _)| *of == owner)
            || lifts.ghosts.iter().any(|(of, _)| *of == owner)
            || lifts.modals.iter().any(|(of, _, _)| *of == owner)
    })
}

/// Whether two passes painted the same, up to the paint callbacks, which compare by their place.
fn same_paint(before: &[egui::epaint::ClippedShape], after: &[egui::epaint::ClippedShape]) -> bool {
    fn same(before: &egui::Shape, after: &egui::Shape) -> bool {
        match (before, after) {
            (egui::Shape::Callback(before), egui::Shape::Callback(after)) => before.rect == after.rect,
            (egui::Shape::Vec(before), egui::Shape::Vec(after)) => {
                before.len() == after.len() && before.iter().zip(after).all(|(before, after)| same(before, after))
            }
            (egui::Shape::PaintChunk(before), egui::Shape::PaintChunk(after)) => std::sync::Arc::ptr_eq(before, after) || same_paint(before, after),
            _ => before == after,
        }
    }
    let placed = |shape: &egui::epaint::ClippedShape| (shape.clip_rect, shape.transform_after_tessellation);
    before.len() == after.len()
        && before.iter().zip(after).all(|(before, after)| placed(before) == placed(after) && same(&before.shape, &after.shape))
}

/// Keeps what the layers above each lifted modal of the running owner painted for that modal's window, and schedules a
/// pass when it changes. A popup that fades in over the modal, a translucent one and a floating layer show in no window
/// of their own.
fn keep_paint_above_modals(ctx: &Context, owner: ViewportId, frame: u64) {
    let modals: Vec<(ViewportId, areas::Layer)> = shared(ctx, |shared| {
        let live = shared.lifts.shown.iter().filter(|lift| lift.owner == owner && lift.live(frame));
        live.filter_map(|lift| lift.modal.as_ref().map(|(layer, _)| (lift.window, *layer))).collect()
    });
    for (window, layer) in modals {
        let shapes = areas::shapes_above(ctx, layer);
        let changed = shared(ctx, |shared| {
            let lift = shared.lifts.shown.iter_mut().find(|lift| lift.window == window);
            lift.and_then(|lift| lift.modal.as_mut()).is_some_and(|(_, kept)| kept.keep(shapes, frame))
        });
        if changed {
            raw_input::request_repaint_of(ctx, owner);
        }
    }
}

/// Keeps the running owner's ghost paint, and its paint above a lifted modal, for its lifted windows and schedules a
/// pass when that paint changes.
pub(crate) fn keep_lifted_paint(ctx: &Context) {
    let (owner, frame) = (pass::current_viewport(ctx), pass::root_frame_nr(ctx));
    let live = shared(ctx, |shared| shared.lifts.shown.iter().any(|lift| lift.owner == owner && lift.marks.is_none() && lift.live(frame)));
    if !live {
        shared(ctx, |shared| shared.lifts.ghosts.retain(|(of, _)| *of != owner));
        return;
    }
    keep_paint_above_modals(ctx, owner, frame);
    let shapes = areas::layer_shapes(ctx, areas::ghost_layer(), egui::Vec2::ZERO);
    let changed = shared(ctx, |shared| {
        let ghosts = &mut shared.lifts.ghosts;
        if let Some((_, kept)) = ghosts.iter_mut().find(|(of, _)| *of == owner) {
            return kept.keep(shapes, frame);
        }
        let mut kept = Kept::default();
        let changed = kept.keep(shapes, frame);
        if changed {
            ghosts.push((owner, kept));
        }
        changed
    });
    if changed {
        raw_input::request_repaint_of(ctx, owner);
    }
}

/// The body of the popup, tooltip or app-modal layer `id` is about to run; [`lift_layer`] ends it.
pub(crate) fn begin_liftable(ctx: &Context, id: Id) {
    let owner = pass::current_viewport(ctx);
    // A body a panic ended has left its layer here.
    let around = overlay::drawing_layers(ctx);
    shared(ctx, |shared| {
        shared.lifts.running.retain(|(of, layer)| *of != owner || around.contains(layer));
        shared.lifts.running.push((owner, id));
    });
}

/// Whether the top modal of `window` shows above the document windows, or would where one overlaps it. Otherwise they
/// make way for it ([`super::spec::AppState::documents_yield`]).
pub(super) fn lifts_modal_of(ctx: &Context, window: ViewportId) -> bool {
    let frame = pass::root_frame_nr(ctx);
    shared(ctx, |shared| shared.lifts.modals.iter().any(|(owner, _, at)| *owner == window && at + 1 >= frame))
}

/// Shows the layer `open`, whose body ran, in a window above the palettes too, while a palette window covers part of it.
/// The layer stays inline where a visible palette above the owner's layers ([`stands_above_layers`]) covers it.
/// A layer opened from inside another one waits until that one's body has run as well, so the windows open in the
/// order the layers stack in and the inner one stands above. Where the platform cannot place such a window, or it does
/// not open, the palettes hide for a layer of the root window instead ([`super::PalettesYield`]).
///
/// An app-modal layer shows above the document windows and, on Windows, the palettes its window owns
/// ([`LiftOpen::modal`]). It keeps its window while a button pressed in that window is down, so a drag that takes a
/// dialog off the palettes goes on to its release. The window also shows what the layers above the modal paint over it
/// ([`keep_lifted_paint`]).
pub(crate) fn lift_layer(ctx: &Context, open: LiftOpen) {
    let owner = pass::current_viewport(ctx);
    let lifts_here = !crate::runtime::measure::active(ctx)
        && (owner == ViewportId::ROOT || is_document(ctx, owner))
        && base_shell(ctx).window_positions()
        && opens_over(ctx, owner);
    let palettes = if lifts_here { palettes_beside(ctx, owner) } else { Vec::new() };
    let held = lifts_here && open.modal && shared(ctx, |shared| shared.lifts.holds_press(owner, open.id));
    let lifts_now = !palettes.is_empty() || held;
    if lifts_now {
        // A lifted window shows this pass of its layer: a replay of a record around it would open no window.
        crate::runtime::replay::block(ctx);
    }
    let frame = pass::root_frame_nr(ctx);
    let top_modal = open.modal && lifts_here && !overlay::popup_under_modal(ctx, open.id);
    let ready = shared(ctx, |shared| {
        let lifts = &mut shared.lifts;
        lifts.failed.retain(|(_, _, shown)| *shown + 1 >= frame);
        // Another layer of the window says nothing about its top modal.
        lifts.modals.retain(|(of, layer, at)| at + 1 >= frame && (*of != owner || !(top_modal || *layer == open.id)));
        if top_modal && !lifts.refused(owner, open.id) {
            lifts.modals.push((owner, open.id, frame));
        }
        if let Some((_, _, shown)) = lifts.failed.iter_mut().find(|(of, layer, _)| *of == owner && *layer == open.id) {
            *shown = frame;
        }
        lifts.running.retain(|running| *running != (owner, open.id));
        let around: Vec<Id> = lifts.running.iter().filter(|(of, _)| *of == owner).map(|(_, id)| *id).collect();
        let outermost = around.is_empty();
        if lifts_now && open.rect.is_positive() && open.rect.is_finite() {
            lifts.waiting.push(Waiting { owner, around, open });
        }
        if !outermost {
            return Vec::new();
        }
        let (mut ready, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut lifts.waiting).into_iter().partition(|waiting| waiting.owner == owner);
        lifts.waiting = rest;
        ready.sort_by_key(|waiting| waiting.around.len());
        ready
    });
    for waiting in ready {
        show_lifted(ctx, &waiting, &palettes);
    }
}

/// Opens or keeps the window of the layer `waiting` when a palette below the owner's layers, an enclosing lift or the
/// lift of a modal layer below it overlaps it. An overlapping visible palette above the owner's layers keeps it inline.
fn show_lifted(ctx: &Context, waiting: &Waiting, palettes: &[PaletteAt]) {
    let Waiting { owner, around, open } = waiting;
    let owner = *owner;
    if shared(ctx, |shared| shared.lifts.refused(owner, open.id)) {
        return;
    }
    let facts = viewports::current(ctx);
    let Some(origin) = facts.inner.map(|inner| inner.min.to_vec2()) else { return };
    let frame = pass::root_frame_nr(ctx);
    // A layer opened from inside a lifted one goes above that one's window too, and so does any layer above a lifted
    // modal, which can run its body before that modal's.
    let modals = overlay::modals_below(ctx, open.id);
    let beneath = |lifts: &Lifts, lift: &Lift| {
        // The layers around it were decided first in this pass.
        let encloses = around.contains(&lift.layer) && lifts.stands(lift, frame);
        lift.owner == owner && (encloses || (modals.contains(&lift.layer) && lift.live(frame) && !lifts.refused(owner, lift.layer)))
    };
    let (over_lifted, held) = shared(ctx, |shared| {
        let lifts = &shared.lifts;
        let over = lifts.shown.iter().filter(|lift| beneath(lifts, lift)).map(|lift| lift.rect.intersects(open.rect)).reduce(|any, over| any || over);
        (over, open.modal && lifts.holds_press(owner, open.id))
    });
    if open.tooltip && over_lifted.is_none() {
        return;
    }
    let placed = on_desktop(open.rect.translate(origin), desktop_scale_of(ctx, &facts));
    let overlaps = |palette: &PaletteAt| palette.place.is_none_or(|place| place.intersects(placed));
    let os = os_of(ctx);
    let windows = os == Os::Windows;
    // A palette that hides or is lowered under a modal does not keep the modal lifted. A document that made way for it
    // does, as it would cover the modal again once shown.
    let lifts_over =
        |palette: &&PaletteAt| !palette.above && if open.modal { palette.document || (windows && palette.owned) } else { !palette.made_way };
    let below_palettes = palettes.iter().filter(lifts_over);
    if over_lifted != Some(true) && !held && !below_palettes.clone().any(overlaps) {
        return;
    }
    let (_, window) = lift_window(open.id);
    // A modal's window belongs to the owner as the palettes under it do, and stands among the ordinary windows. A system
    // dialog that opens from the modal comes in front of it, also one that holds up the app's frames while it is open.
    // Over a topmost owner the window is topmost without belonging to it: Windows would take the owner's level away
    // along with the window's when the window comes in front again. It is topmost too over a document that is, as no
    // owner keeps that one above the main window.
    let owned = open.modal && !stands_on_top(ctx, owner) && !below_palettes.clone().any(|palette| palette.topmost);
    // While the app is away the palettes stand among the ordinary windows behind the other app's windows.
    // The popup stays in its owner until the app returns. So does a modal, and the palettes over it hide meanwhile. Over
    // a document the modal's window stays, as the document does, unless no owner would keep it up there.
    let away = app_away(ctx);
    let over_document = below_palettes.clone().any(|palette| palette.document && overlaps(palette));
    // The documents make way for a modal that stays inline only where it overlaps one.
    let stays_inline = || {
        if over_document {
            shared(ctx, |shared| shared.lifts.stays_inline(owner, open.id));
        }
    };
    let kept_up = match os {
        Os::Mac => true,
        Os::Windows => owned,
        _ => owned && PerViewport::<Record>::with(ctx, window, |record| record.kept_above_owner(os)),
    };
    if away && !(open.modal && (over_document || over_lifted == Some(true)) && kept_up) {
        if open.modal {
            stays_inline();
            return;
        }
        shared(ctx, |shared| {
            let resting = &mut shared.lifts.resting;
            resting.retain(|(of, layer, _)| (*of, *layer) != (owner, open.id));
            resting.push((owner, open.id, frame));
        });
        return;
    }
    // An opening or translucent popup stays in its owner, where it can blend with the background, if a window of its own
    // cannot. Overlapping palettes yield while the popup opens, and ignore an exiting popup. The document under a
    // modal stays shown, and the modal comes above it once it has faded in.
    if see_through(ctx) == SeeThrough::Never && (open.fading || open.opacity < 1.0) {
        if open.takes_pointer && !open.modal {
            for palette in below_palettes.filter(|palette| overlaps(palette)) {
                yield_to_inline_popup(ctx, palette.window);
            }
        }
        if !open.fading {
            stays_inline();
        }
        return;
    }
    if palettes.iter().any(|palette| palette.above && palette.shown && overlaps(palette)) {
        stays_inline();
        return;
    }
    let ratio = lift_ratio(ctx, open.id, &facts);
    let mut shapes = areas::layer_shapes(ctx, open.layer, -open.rect.min.to_vec2());
    let mut over = shared(ctx, |shared| {
        let lifts = &shared.lifts;
        let above = lifts.shown.iter().find(|lift| lift.window == window).and_then(|lift| lift.modal.as_ref()).map(|(_, kept)| &kept.shapes);
        let ghost = lifts.ghosts.iter().find(|(of, _)| *of == owner).map(|(_, kept)| &kept.shapes);
        above.into_iter().chain(ghost).flatten().cloned().collect::<Vec<_>>()
    });
    for shape in &mut over {
        shape.transform(egui::emath::TSTransform::from_translation(-open.rect.min.to_vec2()));
    }
    shapes.extend(over);
    if ratio != 1.0 {
        for shape in &mut shapes {
            shape.transform(egui::emath::TSTransform::from_scaling(ratio));
        }
    }
    // The layers around it were decided first in this pass, so their windows are known.
    let outer: Vec<ViewportId> =
        shared(ctx, |shared| shared.lifts.shown.iter().filter(|lift| beneath(&shared.lifts, lift)).map(|lift| lift.window).collect());
    let others = if open.modal { others_under_modal(ctx, owner) } else { Vec::new() };
    let lift = LiftWindow {
        layer: open.id,
        owner,
        marks: None,
        modal: open.modal.then_some(open.layer),
        owned,
        away,
        rect: open.rect,
        origin,
        ratio,
        takes_pointer: open.takes_pointer,
        // A modal under a newer one of its window keeps its level: the newer one's window comes in front of it.
        under_modal: !open.modal && overlay::popup_under_modal(ctx, open.id),
        below: below_palettes.filter(|palette| palette.shown).map(|palette| palette.window).chain(others).chain(outer).collect(),
        owner_facts: facts,
    };
    let on_screen = open_lift(ctx, &lift, |ui| areas::paint_shapes(ui.ctx(), shapes.clone()));
    if open.opacity < 1.0 && on_screen == Some(true) {
        areas::clip_layer_out(ctx, open.layer, open.rect);
    }
}

/// The OS window of the lifted layer or drop mark `layer`.
fn lift_window(layer: Id) -> (Id, ViewportId) {
    let id = sub(layer, "lifted");
    (id, viewports::viewport_id(id))
}

/// The factor from the points of the window with `facts` to those of the window `layer` is lifted into, which may be on a
/// display of another density.
fn lift_ratio(ctx: &Context, layer: Id, facts: &viewports::Facts) -> f32 {
    let lifted = PerViewport::<Record>::with(ctx, lift_window(layer).1, |record| record.facts);
    lifted.map_or(1.0, |lifted| desktop_scale_of(ctx, facts) / desktop_scale_of(ctx, &lifted))
}

/// A window above the palettes, as [`open_lift`] opens or keeps it.
struct LiftWindow {
    layer: Id,
    owner: ViewportId,
    /// For a drop mark's window: the window of the target, and whether the mark shows in this frame.
    marks: Option<(ViewportId, bool)>,
    /// The egui layer of an app-modal layer.
    modal: Option<areas::Layer>,
    /// Whether the window belongs to `owner` and stands among the ordinary windows.
    owned: bool,
    /// Whether the app is away: the window then stays where it is among the others.
    away: bool,
    /// What it shows, in the points of the window it is lifted from, whose corner on the desktop is `origin`.
    rect: Rect,
    origin: egui::Vec2,
    /// The factor from those points to the lifted window's.
    ratio: f32,
    takes_pointer: bool,
    under_modal: bool,
    /// The shown windows it goes above.
    below: Vec<ViewportId>,
    owner_facts: viewports::Facts,
}

/// Whether the lifted window `window` was on the screen before this frame, and also in front of all of `below`.
fn on_screen_above(ctx: &Context, window: ViewportId, below: &[ViewportId]) -> (bool, bool) {
    let frame = pass::root_frame_nr(ctx);
    let (known, above) = shared(ctx, |shared| {
        let known = shared.lifts.shown.iter().find(|lift| lift.window == window && lift.since < frame && lift.live(frame));
        (known.is_some(), known.is_some_and(|known| below.iter().all(|window| known.below.contains(window))))
    });
    let on_screen =
        known && PerViewport::<Record>::with(ctx, window, |record| record.has_reported_place && !record.hidden && !record.awaiting_first_paint);
    (on_screen, on_screen && above)
}

/// Opens or keeps the window `lift` and runs `body` in it. Returns whether the window was on the screen before this
/// frame, or `None` where it did not open.
fn open_lift(ctx: &Context, lift: &LiftWindow, mut body: impl FnMut(&mut egui::Ui)) -> Option<bool> {
    let LiftWindow { layer, owner, marks, modal, away, rect, origin, ratio, .. } = *lift;
    let frame = pass::root_frame_nr(ctx);
    let (id, window) = lift_window(layer);
    // The owner keeps the first frame's paint while the lifted window opens.
    let (on_screen, on_top) = on_screen_above(ctx, window, &lift.below);
    PerViewport::<Record>::with(ctx, window, |record| {
        record.opener = Some(owner);
        record.lifted = true;
        record.under_modal = lift.under_modal;
        record.marks = marks.map(|(target, shows)| MarkOf { target, ratio, shows });
    });
    // On macOS the window opens shown, as showing it later would give it the keys a second time. Elsewhere its first
    // pass runs hidden: on Windows that pass routes the window's messages, so the window shows with a press in it
    // already leaving the focus alone. Where the OS window is not found then, a press can activate it, and the owner
    // takes the focus back below.
    let late = os_of(ctx) != Os::Mac;
    let spec = WindowSpec::popup().takes_focus(false).passes_pointer(!lift.takes_pointer).shown_after_first_paint(late).owned(lift.owned);
    // The title is never shown; the platform layer finds the OS window by it.
    let title = format!("layer {:x}", id.value());
    let place = on_desktop(rect.translate(origin), ratio);
    let mount = ViewportOpen {
        id,
        title: &title,
        size: Some(place.size()),
        size_owner: SizeOwner::Caller,
        save: None,
        spec: &spec,
        limits: (None, None),
        position: Some(place.min),
        resizable: false,
        moved_by_app: false,
        fits_opener: false,
        app_modal: false,
        beside_modal: false,
    };
    let pointed = cursor::for_lift(ctx);
    let own_since = || PerViewport::<Record>::with(ctx, window, |record| record.in_front_since);
    let stood_since = own_since();
    show_viewport(ctx, &mount, |ui| {
        body(ui);
        cursor::request(ui.ctx(), Cursor::System(pointed), CursorPriority::Part);
    });
    if take_close_request(ctx, id) {
        // The documents make way for the layer in the next frame.
        shared(ctx, |shared| {
            shared.lifts.stays_inline(owner, layer);
            shared.lifts.failed.push((owner, layer, frame));
        });
        raw_input::request_repaint_of(ctx, ViewportId::ROOT);
        return None;
    }
    // What one frame's output tells several windows reaches them in no set order. This window comes in front of another
    // one in the frame after that one came in front, so it always ends above.
    // A press or the focus brings an ordinary window in front of the others at that level, a modal's window included.
    let since = |window: ViewportId| {
        PerViewport::<Record>::with(ctx, window, |record| {
            let forward = record.came_forward.filter(|_| modal.is_some());
            record.in_front_since.map(|since| forward.map_or(since, |forward| since.max(forward)))
        })
    };
    let in_front = |window: &ViewportId| since(*window).is_some_and(|since| since < frame);
    let (below, coming): (Vec<ViewportId>, Vec<ViewportId>) = lift.below.iter().copied().partition(in_front);
    let after = since(window).is_some_and(|own| below.iter().any(|beneath| since(*beneath).is_some_and(|since| since >= own)));
    // Windows does not always show a new ordinary window in front, so a modal's comes in front of the windows beneath
    // it once more when it shows and when the backend replaces it.
    let appears = modal.is_some() && !below.is_empty() && own_since() == Some(frame) && stood_since != Some(frame);
    if !coming.is_empty() {
        raw_input::request_repaint_of(ctx, owner);
    }
    // The window is part of its owner, not one of the app's windows; one that could not open is not among the shown.
    let (opens, covered) = shared(ctx, |shared| {
        let before = shared.shown.len();
        shared.shown.retain(|shown| *shown != window);
        if shared.shown.len() == before {
            return None;
        }
        match shared.lifts.shown.iter_mut().find(|lift| lift.window == window) {
            Some(lift) => {
                // A window beneath that came in front in the frame this one did, or after it, may stand above it.
                let covered = after || appears || below.iter().any(|window| !lift.below.contains(window));
                if lift.rect.min != rect.min {
                    lift.moved = Some(frame);
                }
                (lift.rect, lift.ratio, lift.frame, lift.below, lift.on_top, lift.marks) = (rect, ratio, frame, below, on_top, marks);
                Some((false, covered))
            }
            None => {
                shared.lifts.shown.push(Lift {
                    window,
                    owner,
                    layer,
                    marks,
                    on_top,
                    moved: None,
                    rect,
                    ratio,
                    frame,
                    since: frame,
                    below,
                    down: Vec::new(),
                    at: rect.min,
                    moved_at: None,
                    hovered_files: Vec::new(),
                    modal: modal.map(|layer| (layer, Kept::default())),
                });
                Some((true, appears))
            }
        }
    })?;
    // The system's report is of this frame, and `away` of the last root pass.
    let waits = crate::runtime::frame::external_modal_open(ctx) || shared(ctx, |shared| shared.system_active == Some(false));
    // Coming in front of its own app's windows would put it in front of the active app's as well.
    let level = PerViewport::<Record>::with(ctx, window, |record| {
        if opens {
            record.lift_restack_owed = false;
        }
        // `covered` lasts one frame, so a restack that has to wait is owed.
        record.lift_restack_owed |= covered && waits;
        if away || waits || record.lowered || !(covered || record.lift_restack_owed) {
            return None;
        }
        record.lift_restack_owed = false;
        record.in_front_since = Some(frame);
        Some(record.stood_at.unwrap_or(egui::WindowLevel::AlwaysOnTop))
    });
    if let Some(level) = level {
        restack(ctx, window, level);
        // A lift above this one whose body ran earlier in the pass comes in front of it in the next frame.
        raw_input::request_repaint_of(ctx, owner);
    }
    let owner_focused = lift.owner_facts.focus_reported;
    if opens && os_of(ctx) != Os::Windows && owner_focused {
        // The window system may give the new window the focus.
        let until = pass::now(ctx) + FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| shared.lifts.focus_until = until);
    }
    // The keys belong to the owner. A press may give the window the focus, and macOS gives it to a window that appears:
    // an owner that had the focus takes it back, in the same frame where the window appears in it. The focus would bring
    // the owner over a native dialog or another app. A focus the window gets meanwhile goes back once the dialog is
    // closed and the system no longer reports the app inactive.
    let (focused, before) = PerViewport::<Record>::with(ctx, window, |record| {
        let focused = record.facts.is_some_and(|facts| facts.focus_reported);
        let before = record.lift_focused;
        record.lift_focused = focused && (before || !waits);
        (focused, before)
    });
    if !lift.owner_facts.minimized && !waits && ((focused && !before) || (opens && os_of(ctx) == Os::Mac && owner_focused)) {
        act(ctx, owner, WindowAction::Focus);
        // The owner has reported the focus all along, so nothing else tells that it comes in front.
        note_raised(ctx, owner, applied_level(ctx, owner));
        let covers = lift.below.contains(&owner) || shared(ctx, |shared| shared.lifts.shown.iter().any(|lift| lift.below.contains(&owner)));
        if covers {
            // The focus brings a palette in front of this window and of every other lifted one above it. They go above it
            // again in the next frame.
            PerViewport::<Record>::with(ctx, owner, |record| record.in_front_since = Some(frame));
            shared(ctx, |shared| {
                for lift in shared.lifts.shown.iter_mut().filter(|lift| lift.below.contains(&owner)) {
                    lift.below.retain(|window| *window != owner);
                    lift.on_top = false;
                }
            });
            raw_input::request_repaint_of(ctx, owner);
        }
    }
    Some(on_screen)
}

/// The drop mark a window above the palettes shows ([`lift_drop_mark`]).
#[derive(Clone, Copy)]
pub(super) struct MarkOf {
    /// The window whose target marks the drop.
    target: ViewportId,
    /// The factor from the points of that window to those of the window that shows the mark.
    ratio: f32,
    /// Whether the mark shows in this frame; otherwise the window stays open and shows nothing.
    shows: bool,
}

/// Shows the mark of the drop target the running drag is over in a window above the container window `moving`, while the
/// drag moves that window and the target lies in another one. The mark's window has the place and size of the target
/// window's content, so the drag does not move it, and it lets the pointer through. Its own pass paints the mark
/// ([`drag::ghost`]). Call it after the pass of `moving`, in the window that shows it.
///
/// Each window whose targets the drag marks gets a window for its marks, which stays open until the drag ends. It shows
/// nothing while the drag is over no target of that window or the app is away, so a mark that comes back needs no new OS
/// window.
///
/// It takes the mark over from the target's window once it is on the screen ([`mark_is_lifted`]). Where no window can be
/// placed or it does not open, the target's window alone paints the mark, which then shows through the moved window as far as
/// that one is faded.
///
/// This window is as large as the target's, so it must show what lies behind it. Where that is not certain
/// ([`SeeThrough`]) one window outside egui shows the mark's opaque lines, as the root's pass ends ([`mark_window`]), and the
/// target's window paints only the translucent part under it, the wash of a region or the tint of a tab strip.
pub(crate) fn lift_drop_mark(ctx: &Context, moving: Id) {
    let moving = viewports::viewport_id(moving);
    if mark_window::is_used(ctx) {
        mark_window::note_moving(ctx, moving);
        return;
    }
    let Some((drag, marked)) = lifted_mark(ctx, moving) else { return };
    let targets = shared(ctx, |shared| {
        let (of, targets) = &mut shared.lifts.marked;
        if *of != Some(drag) {
            (*of, *targets) = (Some(drag), Vec::new());
        }
        if let Some(target) = marked.filter(|target| !targets.contains(target)) {
            targets.push(target);
        }
        targets.clone()
    });
    for target in targets {
        show_mark_window(ctx, moving, target, marked == Some(target));
    }
}

/// While a drag moves the window `moving`: the root frame the drag began in, and the window, if any, whose drop mark shows
/// above it now. `None` without such a drag, and where no window can be placed. This alone decides which mark is lifted.
pub(super) fn lifted_mark(ctx: &Context, moving: ViewportId) -> Option<(u64, Option<ViewportId>)> {
    if crate::runtime::measure::active(ctx) || !base_shell(ctx).window_positions() {
        return None;
    }
    let (drag, marked) = drag::marked_window(ctx, moving)?;
    // While the app is away the palettes stand among the ordinary windows behind the other app's windows.
    Some((drag, marked.filter(|target| !app_away(ctx) && mark_place(ctx, *target).is_some())))
}

/// The window of a drop target as it stands on the desktop.
pub(super) struct MarkPlace {
    facts: viewports::Facts,
    /// Its content, in its points.
    pub(super) inner: Rect,
}

/// Where the drop marks of `target` show, `None` while a window above it can show none.
pub(super) fn mark_place(ctx: &Context, target: ViewportId) -> Option<MarkPlace> {
    if !opens_over(ctx, target) {
        return None;
    }
    let facts = PerViewport::<Record>::with_existing(ctx, target, |record| record.facts).flatten()?;
    let inner = facts.inner.filter(|inner| !facts.minimized && inner.is_positive() && inner.is_finite())?;
    Some(MarkPlace { facts, inner })
}

/// Opens or keeps the window above the palettes for the drop marks of `target`, while a drag moves the window `moving`.
/// It shows the running drag's mark when `shows`, else nothing.
fn show_mark_window(ctx: &Context, moving: ViewportId, target: ViewportId, shows: bool) {
    let frame = pass::root_frame_nr(ctx);
    let layer = unique("craft_ui.drop_mark").with(target);
    let (refused, kept) = shared(ctx, |shared| {
        let lifts = &mut shared.lifts;
        // A window that closed since opens anew.
        lifts.shown.retain(|lift| lift.layer != layer || lift.live(frame));
        let refused = lifts.failed.iter_mut().find(|(_, failed, _)| *failed == layer).map(|(_, _, shown)| *shown = frame);
        (refused.is_some(), lifts.shown.iter().find(|lift| lift.layer == layer).map(|lift| lift.owner))
    });
    if refused {
        return;
    }
    let Some(MarkPlace { facts, inner }) = mark_place(ctx, target) else { return };
    let facts_of = |window: ViewportId| PerViewport::<Record>::with_existing(ctx, window, |record| record.facts).flatten();
    let owner = kept.unwrap_or_else(|| {
        let has_focus = |window: &ViewportId| facts_of(*window).is_some_and(|facts| facts.focus_reported);
        let open = viewports::reported(ctx).into_iter().map(|(window, _)| window);
        std::iter::once(moving).chain(open).find(has_focus).unwrap_or(moving)
    });
    let (_, window) = lift_window(layer);
    let lift = LiftWindow {
        layer,
        owner,
        marks: Some((target, shows)),
        rect: Rect::from_min_size(Pos2::ZERO, inner.size()),
        origin: inner.min.to_vec2(),
        ratio: lift_ratio(ctx, layer, &facts),
        takes_pointer: false,
        under_modal: false,
        modal: None,
        owned: false,
        away: false,
        below: palettes_under_mark(ctx, window),
        owner_facts: facts_of(owner).unwrap_or_default(),
    };
    open_lift(ctx, &lift, |_| {});
}

/// The windows the window `window` of a drop mark goes above: every palette that shows.
fn palettes_under_mark(ctx: &Context, window: ViewportId) -> Vec<ViewportId> {
    palettes_beside(ctx, window).into_iter().filter(|palette| palette.shown).map(|palette| palette.window).collect()
}

/// Whether `window` is one for the drop marks of another window ([`lift_drop_mark`]).
pub(crate) fn shows_mark(ctx: &Context, window: ViewportId) -> bool {
    PerViewport::<Record>::with_existing(ctx, window, |record| record.marks.is_some()).unwrap_or(false)
}

/// The factor from the points of the window `target` to those of `window`, when `window` shows the drop mark of `target`
/// ([`lift_drop_mark`]).
pub(crate) fn shows_mark_of(ctx: &Context, window: ViewportId, target: ViewportId) -> Option<f32> {
    let marks = PerViewport::<Record>::with_existing(ctx, window, |record| record.marks).flatten()?;
    (marks.shows && marks.target == target).then_some(marks.ratio)
}

/// Whether the running window `target` leaves its drop mark to the window that shows it above the palettes
/// ([`lift_drop_mark`]), since two paints of a translucent mark add up. It does so only in a frame in which that window
/// shows the mark, and once it is on the screen above the palettes, so every frame shows the mark.
pub(crate) fn mark_is_lifted(ctx: &Context, target: ViewportId) -> bool {
    let frame = pass::root_frame_nr(ctx);
    let lifted = shared(ctx, |shared| {
        let lifts = &shared.lifts;
        let lift = lifts.shown.iter().find(|lift| lift.marks.is_some_and(|(of, _)| of == target) && lift.live(frame))?;
        let shows = lift.on_top && lift.marks.is_some_and(|(_, shows)| shows);
        (!lifts.refused(lift.owner, lift.layer)).then_some((lift.window, (lift.frame == frame).then_some(shows)))
    });
    let window = match lifted {
        None => return false,
        Some((_, Some(shows))) => return shows,
        Some((window, None)) => window,
    };
    // The mark's window runs after the moved one. If that one is still to come in this frame, what decides then decides now.
    // The root's pass ends after every other window's.
    let to_come = |moving: &ViewportId| target != ViewportId::ROOT && !shared(ctx, |shared| shared.shown.contains(moving));
    let marked = drag::moving_window(ctx).filter(to_come).and_then(|moving| lifted_mark(ctx, moving)).and_then(|(_, marked)| marked);
    marked == Some(target) && on_screen_above(ctx, window, &palettes_under_mark(ctx, window)).1
}

/// `rect` of a window with the desktop scale `scale` ([`desktop_scale_of`]), in the space the app's windows share.
fn on_desktop(rect: Rect, scale: f32) -> Rect {
    Rect::from_min_max(rect.min * scale, rect.max * scale)
}

/// A palette window that covers the layers under it.
struct PaletteAt {
    window: ViewportId,
    /// Its place on the desktop; `None` while unknown, when it may cover anything.
    place: Option<Rect>,
    /// Whether it shows; otherwise only a popup hides it, and it shows again once the popup is lifted.
    shown: bool,
    /// Whether it is a document window, which stays shown under a modal.
    document: bool,
    /// Whether it is a document window that is hidden, as one that makes way for a modal is.
    made_way: bool,
    /// Whether this palette stands above the owner's layers.
    above: bool,
    /// Whether the layers' window owns this palette, directly or through other owned windows.
    owned: bool,
    /// Whether it is a document window that no owner keeps above the main window: it stands above the ordinary windows.
    topmost: bool,
}

/// The palette windows other than `owner` that show or would show once a layer is lifted.
fn palettes_beside(ctx: &Context, owner: ViewportId) -> Vec<PaletteAt> {
    let covering = |(window, listed): (ViewportId, viewports::Facts)| {
        let document = is_document(ctx, window);
        let (facts, shown, made_way) = PerViewport::<Record>::with_existing(ctx, window, |record| {
            let palette = record.level == Some(WindowLevel::Palette) && record.opener.is_none();
            let covers = !record.hidden || record.yields_to_popup.is_some();
            let made_way = document && !covers;
            (palette && (covers || made_way) && !record.awaiting_first_paint).then(|| (record.facts.unwrap_or(listed), !record.hidden, made_way))
        })??;
        let place = facts.outer.or(facts.inner).map(|place| on_desktop(place, desktop_scale_of(ctx, &facts)));
        (!facts.minimized).then(|| {
            let (above, owned) = (stands_above_layers(ctx, window, owner), os_owners(ctx, window).contains(&owner));
            let topmost = document && !PerViewport::<Record>::with(ctx, window, |record| record.kept_above_owner(os_of(ctx)));
            PaletteAt { window, place, shown, document, made_way, above, owned, topmost }
        })
    };
    viewports::reported(ctx).into_iter().filter(|(window, _)| *window != owner).filter_map(covering).collect()
}

/// The shown windows other than palettes that a modal of `owner` goes above among the ordinary windows: those `owner`
/// owns on Windows, such as a modeless dialog or a palette's popup, and the windows of its lifted layers under the
/// modal. One that stands above the owner's layers is left out.
fn others_under_modal(ctx: &Context, owner: ViewportId) -> Vec<ViewportId> {
    let beside = |window: ViewportId| {
        let (shown, palette, lifted, under) = PerViewport::<Record>::with_existing(ctx, window, |record| {
            let palette = record.level == Some(WindowLevel::Palette) && record.opener.is_none();
            let under = record.under_modal && record.opener == Some(owner);
            (!record.is_hidden() && !record.awaiting_first_paint, palette, record.lifted, under)
        })
        .unwrap_or_default();
        shown && !palette && if lifted { under } else { os_owners(ctx, window).contains(&owner) && !stands_above_layers(ctx, window, owner) }
    };
    viewports::reported(ctx).into_iter().map(|(window, _)| window).filter(|window| beside(*window)).collect()
}

/// Whether the layer `id` of the running viewport, whose body ran in this pass, shows above the palettes, or only waits to
/// ([`Lifts::resting`]).
pub(super) fn is_lifted(ctx: &Context, id: Id) -> bool {
    let (owner, frame) = (pass::current_viewport(ctx), pass::root_frame_nr(ctx));
    shared(ctx, |shared| {
        let lifts = &shared.lifts;
        lifts.shown.iter().any(|lift| lift.layer == id && lift.owner == owner && lifts.stands(lift, frame))
            || lifts.resting.contains(&(owner, id, frame))
    })
}

/// The pass time until which the focus may be on its way between a lifted window and its owner, at the pass time `now`:
/// [`FOCUS_HANDOFF_WAIT`] after such a window appeared where the window system may give it the focus, was last pressed or
/// last had the focus. No window of the app reports the focus meanwhile, and the app is not away.
pub(super) fn focus_on_its_way(ctx: &Context, now: f64) -> Option<f64> {
    let frame = pass::root_frame_nr(ctx);
    let live: Vec<(ViewportId, bool)> =
        shared(ctx, |shared| shared.lifts.shown.iter().filter(|lift| lift.live(frame)).map(|lift| (lift.window, !lift.down.is_empty())).collect());
    let has_focus = |window: ViewportId| {
        PerViewport::<Record>::with_existing(ctx, window, |record| record.facts.is_some_and(|facts| facts.focus_reported)).unwrap_or(false)
    };
    let held = live.into_iter().any(|(window, pressed)| pressed || has_focus(window));
    shared(ctx, |shared| {
        let until = &mut shared.lifts.focus_until;
        if held {
            *until = now + FOCUS_HANDOFF_WAIT;
        }
        (now < *until).then_some(*until)
    })
}

/// The first step of the input hook, ahead of the input filter. The pointer events of a lifted window go to the window its layer is in, at the
/// same place, and so do its keys while it has the focus. They join that window's next input, ahead of its own events,
/// which came later. While a lifted window has the focus, its owner reads as focused: the two are one window to the
/// user, and the owner is blurred when the focus leaves the lifted window for another application. Files hovering over
/// a lifted window repeat in the owner's inputs until they leave; drops move once.
pub(crate) fn lifted_input(ctx: &Context, input: &mut raw_input::RawInput) -> LiftedButtons {
    let viewport = input.viewport_id;
    let frame = pass::root_frame_nr(ctx);
    let dropping = window_input(ctx) == WindowInput::Dropped;
    let focused = |window: ViewportId, input: &raw_input::RawInput| input.viewports.get(&window).is_some_and(|info| info.focused == Some(true));
    let (lifted, owns) = shared(ctx, |shared| {
        let lifted = shared.lifts.shown.iter().find(|lift| lift.window == viewport).map(|lift| lift.owner);
        (lifted, shared.lifts.shown.iter().any(|lift| lift.owner == viewport))
    });
    if let Some(owner) = lifted {
        if dropping {
            if shared(ctx, |shared| shared.lifts.discard_input(owner, &input.events)) {
                raw_input::request_repaint_of(ctx, owner);
            }
            return LiftedButtons::default();
        }
        let keys = focused(viewport, input);
        let events = std::mem::take(&mut input.events);
        let hovered = std::mem::take(&mut input.hovered_files);
        let dropped = std::mem::take(&mut input.dropped_files);
        // The OS can drag files without pointer events, so its desktop pointer supplies their place when available.
        let position = WindowHost::of(ctx).system_pointer_in(owner);
        let place = lifted_place(ctx, input, owner);
        let windows = os_of(ctx) == Os::Windows;
        let (sent, drop_at) = shared(ctx, |shared| {
            let queued = shared.lifts.events.len();
            // A dialog moves under the pointer that drags it, and its OS window follows a frame later: the events are
            // placed by where that window was as they came.
            let moving = shared.lifts.shown.iter().any(|lift| lift.window == viewport && lift.moved.is_some_and(|moved| moved + 2 >= frame));
            let place = place.filter(|_| moving);
            for event in events {
                if windows
                    && let Event::MouseWheel { .. } = event
                    && let Some(at) = position
                {
                    shared.lifts.place_wheel(owner, viewport, at, frame);
                }
                shared.lifts.send(viewport, owner, event, keys, place);
            }
            let mut files_changed = false;
            let mut file_pointer = None;
            let mut drop_at = None;
            if let Some(lift) = shared.lifts.shown.iter_mut().find(|lift| lift.window == viewport) {
                files_changed = !lift.hovered_files.is_empty() || !hovered.is_empty() || !dropped.is_empty();
                if !hovered.is_empty() || !dropped.is_empty() {
                    let at = position.unwrap_or(lift.at);
                    lift.at = at;
                    file_pointer = Some(Event::PointerMoved(at));
                }
                lift.hovered_files = hovered;
                if !dropped.is_empty() {
                    drop_at = Some(lift.at);
                }
            }
            if let Some(event) = file_pointer {
                shared.lifts.follow_pointer(owner, viewport, &event);
                shared.lifts.events.push(LiftInput { owner, window: viewport, event });
            }
            (files_changed || shared.lifts.events.len() > queued, drop_at)
        });
        if let Some(at) = drop_at {
            files::note_lifted_drop(ctx, owner, at, dropped);
        }
        if sent {
            raw_input::request_repaint_of(ctx, owner);
        }
        return LiftedButtons::default();
    }
    if !owns {
        return LiftedButtons::default();
    }
    let palettes = palettes_beside(ctx, viewport);
    let place = PerViewport::<Record>::with(ctx, viewport, |record| record.facts)
        .and_then(|facts| facts.inner.map(|inner| (inner.min.to_vec2(), desktop_scale_of(ctx, &facts))));
    let (windows, mut queued, buttons, needs_input) = shared(ctx, |shared| {
        let lifts = &mut shared.lifts;
        let mut queued = if dropping {
            lifts.discard_input(viewport, &input.events);
            Vec::new()
        } else {
            input.events.retain(|event| lifts.follow_pointer(viewport, viewport, event));
            lifts.take_events(viewport)
        };
        let mut buttons = Vec::new();
        queued.retain(|input| {
            let Some(button) = input.button() else { return true };
            if button.pressed && !lifts.shown.iter().any(|lift| lift.window == button.window && lift.live(frame)) {
                return false;
            }
            buttons.push(button);
            true
        });
        let mut queued: Vec<_> = queued.into_iter().map(|input| input.event).collect();
        for event in &input.events {
            if let Event::PointerButton { button, pressed, .. } = event {
                buttons.push(ForwardedButton::new(viewport, *button, *pressed));
            }
        }
        // A window that closed under a press sent no release.
        let expired: Vec<_> = lifts
            .shown
            .iter()
            .filter(|lift| lift.owner == viewport && !lift.live(frame))
            .flat_map(|lift| lift.down.iter().map(|button| button.delivered))
            .collect();
        lifts.cancel_buttons(viewport, &expired);
        let mut pointer_gone = false;
        for lift in lifts.shown.iter().filter(|lift| lift.owner == viewport && !lift.live(frame)) {
            if let Some(at) = lifts.pointer.iter().position(|(of, window)| *of == viewport && *window == lift.window) {
                lifts.pointer.swap_remove(at);
                pointer_gone = place.is_some_and(|(origin, scale)| {
                    let at = (lift.at + origin) * scale;
                    palettes.iter().any(|palette| palette.shown && palette.place.is_some_and(|place| place.contains(at)))
                });
            }
        }
        if pointer_gone {
            queued.push(Event::PointerGone);
        }
        for lift in lifts.shown.iter().filter(|lift| lift.owner == viewport && lift.live(frame)) {
            input.hovered_files.extend(lift.hovered_files.iter().cloned());
        }
        lifts.shown.retain(|lift| lift.owner != viewport || lift.live(frame));
        let own = || lifts.shown.iter().filter(|lift| lift.owner == viewport);
        let windows: Vec<ViewportId> = own().map(|lift| lift.window).collect();
        let needs_input = own().any(|lift| {
            lift.frame < frame && (!lift.down.is_empty() || lifts.pointer.iter().any(|(of, window)| *of == viewport && *window == lift.window))
        });
        if windows.is_empty() {
            lifts.pointer.retain(|(of, _)| *of != viewport);
        }
        (windows, queued, LiftedButtons(buttons), needs_input)
    });
    if needs_input {
        // The next input ends a press or clears the pointer when its lifted window closed.
        raw_input::request_repaint_of(ctx, viewport);
    }
    let has_focus = focused(viewport, input) || windows.iter().any(|window| focused(*window, input));
    if has_focus {
        // A lifted window that lost the focus to the owner or to another lifted window of it left it with the group.
        queued.retain(|event| !matches!(event, Event::WindowFocused(false)));
    }
    if !dropping {
        input.events.splice(0..0, queued);
    }
    if has_focus && !windows.is_empty() {
        // The focus that went to a lifted window, or came back from one since the last input, never left the owner.
        input.focused = true;
        input.events.retain(|event| !matches!(event, Event::WindowFocused(false)));
        for (window, info) in &mut input.viewports {
            if *window == viewport {
                info.focused = Some(true);
            } else if windows.contains(window) {
                info.focused = Some(false);
            }
        }
    }
    buttons
}

/// Where the OS window of the lifted window that `input` is for starts, in `owner`'s points. Its place comes from `input`,
/// which was read along with the events. The place its last pass saw is a move behind: a drag that followed it would
/// overshoot by that move, and further with each one.
fn lifted_place(ctx: &Context, input: &raw_input::RawInput, owner: ViewportId) -> Option<Pos2> {
    let at = |facts: viewports::Facts| Some((facts.inner?.min, desktop_scale_of(ctx, &facts)));
    let (lifted, lifted_scale) = at(viewports::facts_of(input.viewports.get(&input.viewport_id)?))?;
    let (origin, scale) = at(PerViewport::<Record>::with_existing(ctx, owner, |record| record.facts)??)?;
    Some((lifted.to_vec2() * lifted_scale / scale - origin.to_vec2()).to_pos2())
}

/// Track forwarded buttons as the owner sees them after admission and normalization.
pub(crate) fn finish_lifted_input(ctx: &Context, input: &raw_input::RawInput, mut buttons: LiftedButtons, admitted: bool) {
    if admitted {
        // Preparation keeps the order of pointer buttons. Injected events join after the native events.
        let delivered = input.events.iter().filter_map(|event| match event {
            Event::PointerButton { button, .. } => Some(*button),
            _ => None,
        });
        for (tracked, delivered) in buttons.0.iter_mut().zip(delivered) {
            tracked.held.delivered = delivered;
        }
    }
    if !buttons.0.is_empty() {
        shared(ctx, |shared| shared.lifts.finish_buttons(input.viewport_id, buttons, admitted));
    }
}

pub(super) fn take_cancelled_buttons(ctx: &Context, owner: ViewportId) -> Vec<PointerButton> {
    shared(ctx, |shared| shared.lifts.cancelled.extract_if(.., |(window, _)| *window == owner).map(|(_, button)| button).collect())
}

/// The OS samples the physical button even when the owner mapped its press to another button.
pub(super) fn native_held_button(ctx: &Context, owner: ViewportId, delivered: PointerButton) -> PointerButton {
    shared(ctx, |shared| {
        shared
            .lifts
            .shown
            .iter()
            .filter(|lift| lift.owner == owner)
            .flat_map(|lift| &lift.down)
            .find(|held| held.delivered == delivered)
            .map_or(delivered, |held| held.native)
    })
}

/// Refreshes the owner's lifts after cursor arbitration chooses a different system fallback.
pub(crate) fn owner_cursor_changed(ctx: &Context, owner: ViewportId) {
    let frame = pass::root_frame_nr(ctx);
    if shared(ctx, |shared| shared.lifts.shown.iter().any(|lift| lift.owner == owner && lift.live(frame))) {
        raw_input::request_repaint_of(ctx, owner);
    }
}

/// A release recovered in the owner's later input stage also ends the lifted press.
pub(super) fn owner_released_buttons(ctx: &Context, owner: ViewportId, buttons: &[PointerButton]) {
    shared(ctx, |shared| shared.lifts.release_buttons(owner, buttons));
}

impl Lifts {
    /// Queues `event` of the lifted `window` for `owner`, with its place in `owner`'s points. Without the focus
    /// (`keys`) only what the pointer does goes. `place` is where the window is, when it is not yet where its layer is.
    fn send(&mut self, window: ViewportId, owner: ViewportId, event: Event, keys: bool, place: Option<Pos2>) {
        if !self.follow_pointer(owner, window, &event) {
            return;
        }
        let Some(index) = self.shown.iter().position(|lift| lift.window == window) else { return };
        let lift = &self.shown[index];
        let moved_at = match &event {
            Event::PointerMoved(pos) => Some(*pos),
            _ => lift.moved_at,
        };
        let still = matches!(&event, Event::PointerButton { pos, .. } if Some(*pos) == lift.moved_at);
        let Some(mut event) = raw_input::for_owner(event, place.unwrap_or(lift.rect.min).to_vec2(), lift.ratio, keys) else { return };
        let lift = &mut self.shown[index];
        lift.moved_at = moved_at;
        if let Event::PointerMoved(pos) | Event::PointerButton { pos, .. } = &mut event {
            if still {
                *pos = lift.at;
            }
            lift.at = *pos;
        }
        self.events.push(LiftInput { owner, window, event });
    }
}

#[cfg(feature = "suite")]
pub(crate) mod trials {
    use super::{Lift, LiftInput, LiftedButtons, Lifts};
    use crate::runtime::egui::memory;
    use crate::testing::trial;
    use egui::{Event, PointerButton, Pos2, Rect, ViewportId};

    fn lift(owner: ViewportId, id: &str) -> Lift {
        Lift {
            window: ViewportId::from_hash_of(id),
            owner,
            layer: memory::unique(("lift trial", id)),
            marks: None,
            on_top: false,
            moved: None,
            rect: Rect::ZERO,
            ratio: 1.0,
            frame: 0,
            since: 0,
            below: Vec::new(),
            down: Vec::new(),
            at: Pos2::ZERO,
            moved_at: None,
            hovered_files: Vec::new(),
            modal: None,
        }
    }

    fn deliver(lifts: &mut Lifts, owner: ViewportId) -> Vec<Event> {
        let delivered = lifts.take_events(owner);
        let buttons = LiftedButtons(delivered.iter().filter_map(LiftInput::button).collect());
        lifts.finish_buttons(owner, buttons, true);
        delivered.into_iter().map(|input| input.event).collect()
    }

    fn delivered_buttons(lift: &Lift) -> Vec<PointerButton> {
        lift.down.iter().map(|held| held.delivered).collect()
    }

    /// Kept paint counts as changed when a shape, its clip or a callback's place does, and not when only the callback is
    /// made anew, alone or inside another shape.
    #[trial]
    fn paint_with_a_new_callback_at_the_same_place_is_the_same() {
        use egui::epaint::{ClippedShape, PaintCallback, Shape};
        let square = |size: f32| Rect::from_min_size(Pos2::ZERO, egui::Vec2::splat(size));
        let callback = |rect: Rect| Shape::Callback(PaintCallback { rect, callback: std::sync::Arc::new(()) });
        let paint = |clip: Rect, shape: Shape| vec![ClippedShape::new(clip, shape)];
        let nests: [fn(Shape) -> Shape; 3] =
            [|shape| shape, |shape| Shape::Vec(vec![shape]), |shape| Shape::PaintChunk([ClippedShape::new(Rect::EVERYTHING, shape)].into())];
        for (case, nest) in nests.into_iter().enumerate() {
            let before = paint(square(9.0), nest(callback(square(4.0))));
            assert!(super::same_paint(&before, &paint(square(9.0), nest(callback(square(4.0))))), "case {case}: a new callback");
            assert!(!super::same_paint(&before, &paint(square(9.0), nest(callback(square(5.0))))), "case {case}: a callback elsewhere");
            assert!(!super::same_paint(&before, &paint(square(8.0), nest(callback(square(4.0))))), "case {case}: another clip");
            assert!(!super::same_paint(&before, &paint(square(9.0), nest(Shape::Noop))), "case {case}: another shape");
            assert!(!super::same_paint(&before, &[]), "case {case}: no paint");
            // The window shows a new callback in the pass after, and content that makes one in each pass comes to rest.
            let mut kept = super::Kept::default();
            let asks: Vec<bool> = (0..4).map(|frame| kept.keep(paint(square(9.0), nest(callback(square(4.0)))), frame)).collect();
            assert_eq!(asks, [true, false, false, true], "case {case}: a new callback asks once the frames of the last change are over");
            assert!(kept.keep(paint(square(9.0), nest(callback(square(5.0)))), 4), "case {case}: a move always asks for a pass");
        }
    }

    /// Only button events delivered to the owner establish a hold that must be balanced.
    #[trial]
    fn dropping_lift_input_preserves_only_holds_the_owner_received() {
        let owner = ViewportId::ROOT;
        let lift = lift(owner, "menu");
        let window = lift.window;
        let mut lifts = Lifts { shown: vec![lift], ..Default::default() };
        let button = |button, pressed| Event::PointerButton { pos: Pos2::ZERO, button, pressed, modifiers: egui::Modifiers::NONE };
        let primary = PointerButton::Primary;
        let secondary = PointerButton::Secondary;
        lifts.send(window, owner, button(primary, true), false, None);
        lifts.discard_input(owner, &[]);
        assert!(lifts.shown[0].down.is_empty(), "an undelivered press creates no hold");
        assert!(lifts.take_events(owner).is_empty());

        lifts.send(window, owner, button(primary, true), false, None);
        assert_eq!(deliver(&mut lifts, owner).len(), 1);
        lifts.send(window, owner, button(secondary, true), false, None);
        lifts.discard_input(owner, &[]);
        assert_eq!(delivered_buttons(&lifts.shown[0]), [primary], "a delivered press stays held until its release");
        lifts.discard_input(owner, &[button(primary, false)]);
        assert!(lifts.shown[0].down.is_empty(), "a release during discarded input clears the native hold");
        assert_eq!(lifts.cancelled, [(owner, primary)], "only the delivered press needs cancellation");
        assert!(lifts.take_events(owner).is_empty(), "discarded input never replays");
    }

    /// The owner learns that the lifted window lost the focus even though that window had no keys to send, so a key held
    /// down as the focus left both windows is let go (`RightAlt`).
    #[trial]
    fn a_lifted_window_losing_the_focus_reaches_its_owner() {
        let owner = ViewportId::ROOT;
        let lift = lift(owner, "menu");
        let window = lift.window;
        let mut lifts = Lifts { shown: vec![lift], ..Default::default() };
        lifts.send(window, owner, Event::WindowFocused(true), false, None);
        lifts.send(window, owner, Event::WindowFocused(false), false, None);
        lifts.send(window, owner, crate::testing::input::text("a"), false, None);
        assert_eq!(deliver(&mut lifts, owner), [Event::WindowFocused(false)], "only the loss of the focus goes without keys");
    }

    /// A release or new press in a neighboring lift updates only the same owner's hold of that button.
    #[trial]
    fn a_button_crossing_lifts_leaves_one_hold_in_its_owner() {
        let root = ViewportId::ROOT;
        let document = ViewportId::from_hash_of("document");
        let first = lift(root, "first");
        let second = lift(root, "second");
        let other = lift(document, "other");
        let (a, b, c) = (first.window, second.window, other.window);
        let mut lifts = Lifts { shown: vec![first, second, other], ..Default::default() };
        let primary = PointerButton::Primary;
        let secondary = PointerButton::Secondary;
        let button = |button, pressed| Event::PointerButton { pos: Pos2::ZERO, button, pressed, modifiers: egui::Modifiers::NONE };

        lifts.send(a, root, button(primary, true), false, None);
        lifts.send(a, root, button(secondary, true), false, None);
        lifts.send(c, document, button(primary, true), false, None);
        lifts.send(b, root, button(primary, false), false, None);
        let mut delivered = deliver(&mut lifts, root);
        deliver(&mut lifts, document);
        assert_eq!(delivered_buttons(&lifts.shown[0]), [secondary], "the release from the second lift clears only the first lift's primary hold");
        assert!(lifts.shown[1].down.is_empty(), "the lift that reported the release holds nothing");
        assert_eq!(delivered_buttons(&lifts.shown[2]), [primary], "a different owner still holds its primary button");

        lifts.send(a, root, button(primary, true), false, None);
        lifts.send(b, root, button(primary, true), false, None);
        delivered.extend(deliver(&mut lifts, root));
        assert_eq!(delivered_buttons(&lifts.shown[0]), [secondary], "a new primary press in another lift takes over the hold");
        assert_eq!(delivered_buttons(&lifts.shown[1]), [primary], "the latest press remains held");
        assert_eq!(delivered_buttons(&lifts.shown[2]), [primary], "another owner's hold is still intact");
        let primary_events: Vec<_> = delivered
            .iter()
            .filter_map(|event| match event {
                Event::PointerButton { button, pressed, .. } if *button == primary => Some(*pressed),
                _ => None,
            })
            .collect();
        assert_eq!(primary_events, [true, false, true, true], "bookkeeping leaves the reported event order intact");
    }
}
