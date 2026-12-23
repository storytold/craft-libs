//! Lifted layers: a palette window is an OS window above the main window, so it would cover a menu, a list or a flyout
//! the main window draws under it. Such a layer stays in its window, where its input, focus and keys are, and is also
//! painted into an OS window above the palettes, at the place it has on the desktop. The pointer events that window
//! gets go back to the layer's own window.
//!
//! The mark of a drop target is lifted too while a drag moves another window over it ([`lift_drop_mark`]).

use super::host::desktop_scale_of;
use super::native::{WindowAction, act};
use super::shell::{SeeThrough, base_shell, os_of, see_through};
use super::viewport::{ViewportOpen, show_viewport, stands_above_layers, take_close_request, yield_to_inline_popup};
use super::{Cut, FOCUS_HANDOFF_WAIT, Record, WindowHost, WindowLevel, WindowSpec, app_away, is_document, mark_window, opens_over, shared};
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
    rect: Rect,
    /// The factor from the owner's points to the lifted window's points.
    ratio: f32,
    /// The root frame it was last shown in.
    frame: u64,
    /// The root frame in which this lift first showed.
    since: u64,
    /// The windows it goes above that had come in front in an earlier frame, the palettes and the lifted windows of the
    /// layers around it: this window comes in front of one that joins them.
    below: Vec<ViewportId>,
    /// The buttons pressed in the lifted window that have not come up, and where the pointer last was, in the owner's
    /// points: a window that closes under a press gets no release.
    down: Vec<HeldButton>,
    at: Pos2,
    /// The files hovering over this window, repeated in every input of the owner until they leave.
    hovered_files: Vec<egui::HoveredFile>,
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
    /// The popup and tooltip layers whose bodies are running, each with its window, the outermost first.
    running: Vec<(ViewportId, Id)>,
    /// The layers whose bodies ran inside one that is still running.
    waiting: Vec<Waiting>,
    /// Keeps each owner's ghost paint in screen space for its lifted windows' next pass.
    ghosts: Vec<(ViewportId, Vec<egui::epaint::ClippedShape>)>,
    /// The windows whose targets the drag that began in this root frame has marked while it moved a window: each has a
    /// window for its marks until the drag ends ([`lift_drop_mark`]).
    marked: (Option<u64>, Vec<ViewportId>),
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

    /// Whether `lift` shows its layer above the palettes in the root frame `frame`: its window was shown in it and did
    /// not fail after. The record of a window shown before stays for its pending releases and drops ([`Lift::live`]).
    fn stands(&self, lift: &Lift, frame: u64) -> bool {
        lift.frame == frame && !self.refused(lift.owner, lift.layer)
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
        lifts.marked.1.retain(|target| open.contains(target));
    });
}

/// Whether a lifted layer shown in this root frame has a topmost window.
pub(super) fn has_topmost_window(ctx: &Context) -> bool {
    let frame = pass::root_frame_nr(ctx);
    let shown: Vec<_> = shared(ctx, |shared| {
        let lifts = &shared.lifts;
        lifts.shown.iter().filter(|lift| lift.marks.is_none() && lifts.stands(lift, frame)).map(|lift| lift.window).collect()
    });
    shown.into_iter().any(|window| {
        PerViewport::<Record>::with_existing(ctx, window, |record| !record.is_hidden() && record.stood_at == Some(egui::WindowLevel::AlwaysOnTop))
            .unwrap_or(false)
    })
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
    })
}

/// Keeps the running owner's ghost paint for its lifted windows and schedules a pass when that paint changes.
pub(crate) fn keep_lifted_ghost(ctx: &Context) {
    let (owner, frame) = (pass::current_viewport(ctx), pass::root_frame_nr(ctx));
    let live = shared(ctx, |shared| shared.lifts.shown.iter().any(|lift| lift.owner == owner && lift.marks.is_none() && lift.live(frame)));
    if !live {
        shared(ctx, |shared| shared.lifts.ghosts.retain(|(of, _)| *of != owner));
        return;
    }
    let shapes = areas::layer_shapes(ctx, areas::ghost_layer(), egui::Vec2::ZERO);
    let changed = shared(ctx, |shared| {
        let ghosts = &mut shared.lifts.ghosts;
        if let Some((_, kept)) = ghosts.iter_mut().find(|(of, _)| *of == owner) {
            if *kept == shapes {
                return false;
            }
            *kept = shapes;
        } else if shapes.is_empty() {
            return false;
        } else {
            ghosts.push((owner, shapes));
        }
        true
    });
    if changed {
        raw_input::request_repaint_of(ctx, owner);
    }
}

/// The body of the popup or tooltip layer `id` is about to run; [`lift_layer`] ends it.
pub(crate) fn begin_liftable(ctx: &Context, id: Id) {
    let owner = pass::current_viewport(ctx);
    // A body a panic ended has left its layer here.
    let around = overlay::drawing_layers(ctx);
    shared(ctx, |shared| {
        shared.lifts.running.retain(|(of, layer)| *of != owner || around.contains(layer));
        shared.lifts.running.push((owner, id));
    });
}

/// Shows the layer `open`, whose body ran, in a window above the palettes too, while a palette window covers part of it.
/// The layer stays inline where a visible palette above the owner's layers ([`stands_above_layers`]) covers it.
/// A layer opened from inside another one waits until that one's body has run as well, so the windows open in the
/// order the layers stack in and the inner one stands above. Where the platform cannot place such a window, or it does
/// not open, the palettes hide for a layer of the root window instead ([`super::PalettesYield`]).
pub(crate) fn lift_layer(ctx: &Context, open: LiftOpen) {
    let owner = pass::current_viewport(ctx);
    let lifts_here = !crate::runtime::measure::active(ctx)
        && (owner == ViewportId::ROOT || is_document(ctx, owner))
        && base_shell(ctx).window_positions()
        && opens_over(ctx, owner);
    let palettes = if lifts_here { palettes_beside(ctx, owner) } else { Vec::new() };
    if !palettes.is_empty() {
        // A lifted window shows this pass of its layer: a replay of a record around it would open no window.
        crate::runtime::replay::block(ctx);
    }
    let frame = pass::root_frame_nr(ctx);
    let ready = shared(ctx, |shared| {
        let lifts = &mut shared.lifts;
        lifts.failed.retain(|(_, _, shown)| *shown + 1 >= frame);
        if let Some((_, _, shown)) = lifts.failed.iter_mut().find(|(of, layer, _)| *of == owner && *layer == open.id) {
            *shown = frame;
        }
        lifts.running.retain(|running| *running != (owner, open.id));
        let around: Vec<Id> = lifts.running.iter().filter(|(of, _)| *of == owner).map(|(_, id)| *id).collect();
        let outermost = around.is_empty();
        if !palettes.is_empty() && open.rect.is_positive() && open.rect.is_finite() {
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

/// Opens or keeps the window of the layer `waiting` when a palette below the owner's layers or an enclosing lift
/// overlaps it. An overlapping visible palette above the owner's layers keeps it inline.
fn show_lifted(ctx: &Context, waiting: &Waiting, palettes: &[PaletteAt]) {
    let Waiting { owner, around, open } = waiting;
    let owner = *owner;
    if shared(ctx, |shared| shared.lifts.refused(owner, open.id)) {
        return;
    }
    let facts = viewports::current(ctx);
    let Some(origin) = facts.inner.map(|inner| inner.min.to_vec2()) else { return };
    let frame = pass::root_frame_nr(ctx);
    // A layer opened from inside a lifted one goes above that one's window too.
    let over_lifted = shared(ctx, |shared| {
        // The layers around it were decided first in this pass.
        let lifted = |lift: &&Lift| lift.owner == owner && shared.lifts.stands(lift, frame) && around.contains(&lift.layer);
        shared.lifts.shown.iter().filter(lifted).map(|lift| lift.rect.intersects(open.rect)).reduce(|any, over| any || over)
    });
    if open.tooltip && over_lifted.is_none() {
        return;
    }
    let placed = on_desktop(open.rect.translate(origin), desktop_scale_of(ctx, &facts));
    let overlaps = |palette: &PaletteAt| palette.place.is_none_or(|place| place.intersects(placed));
    let below_palettes = palettes.iter().filter(|palette| !palette.above);
    if over_lifted != Some(true) && !below_palettes.clone().any(overlaps) {
        return;
    }
    // While the app is away the palettes stand among the ordinary windows behind the other app's windows.
    // The popup stays in its owner until the app returns.
    if app_away(ctx) {
        shared(ctx, |shared| {
            let resting = &mut shared.lifts.resting;
            resting.retain(|(of, layer, _)| (*of, *layer) != (owner, open.id));
            resting.push((owner, open.id, frame));
        });
        return;
    }
    // An opening or translucent popup stays in its owner, where it can blend with the background, if a window of its own
    // cannot. Overlapping palettes yield while the popup opens, and ignore an exiting popup.
    if see_through(ctx) == SeeThrough::Never && (open.fading || open.opacity < 1.0) {
        if open.takes_pointer {
            for palette in below_palettes.filter(|palette| overlaps(palette)) {
                yield_to_inline_popup(ctx, palette.window);
            }
        }
        return;
    }
    if palettes.iter().any(|palette| palette.above && palette.shown && overlaps(palette)) {
        return;
    }
    let ratio = lift_ratio(ctx, open.id, &facts);
    let mut shapes = areas::layer_shapes(ctx, open.layer, -open.rect.min.to_vec2());
    let ghost = shared(ctx, |shared| shared.lifts.ghosts.iter().find(|(of, _)| *of == owner).map(|(_, shapes)| shapes.clone()));
    if let Some(mut ghost) = ghost {
        for shape in &mut ghost {
            shape.transform(egui::emath::TSTransform::from_translation(-open.rect.min.to_vec2()));
        }
        shapes.extend(ghost);
    }
    if ratio != 1.0 {
        for shape in &mut shapes {
            shape.transform(egui::emath::TSTransform::from_scaling(ratio));
        }
    }
    // The layers around it were decided first in this pass, so their windows are known.
    let outer: Vec<ViewportId> = shared(ctx, |shared| {
        let outer = |lift: &&Lift| lift.owner == owner && shared.lifts.stands(lift, frame) && around.contains(&lift.layer);
        shared.lifts.shown.iter().filter(outer).map(|lift| lift.window).collect()
    });
    let lift = LiftWindow {
        layer: open.id,
        owner,
        marks: None,
        rect: open.rect,
        origin,
        ratio,
        takes_pointer: open.takes_pointer,
        under_modal: overlay::popup_under_modal(ctx, open.id),
        below: below_palettes.filter(|palette| palette.shown).map(|palette| palette.window).chain(outer).collect(),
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

/// Opens or keeps the window `lift` and runs `body` in it. Returns whether the window was on the screen before this
/// frame, or `None` where it did not open.
fn open_lift(ctx: &Context, lift: &LiftWindow, mut body: impl FnMut(&mut egui::Ui)) -> Option<bool> {
    let LiftWindow { layer, owner, marks, rect, origin, ratio, .. } = *lift;
    let frame = pass::root_frame_nr(ctx);
    let (id, window) = lift_window(layer);
    // The owner keeps the first frame's paint while the lifted window opens.
    let (known, above) = shared(ctx, |shared| {
        let known = shared.lifts.shown.iter().find(|lift| lift.window == window && lift.since < frame && lift.live(frame));
        (known.is_some(), known.is_some_and(|known| lift.below.iter().all(|window| known.below.contains(window))))
    });
    let on_screen = known && PerViewport::<Record>::with(ctx, window, |record| record.is_on_screen());
    // A drop mark's window is as large as the window of the target: it may cover nothing but the mark.
    let cut = marks.is_some() && see_through(ctx) == SeeThrough::Never;
    PerViewport::<Record>::with(ctx, window, |record| {
        record.opener = Some(owner);
        record.lifted = true;
        record.under_modal = lift.under_modal;
        record.marks = marks.map(|(target, shows)| MarkOf { target, ratio, shows });
        record.cut = record.cut.take().filter(|_| cut && known).or_else(|| cut.then(Cut::default));
    });
    // On macOS the window opens shown, as showing it later would give it the keys a second time. Elsewhere its first
    // pass runs hidden: on Windows that pass routes the window's messages, so the window shows with a press in it
    // already leaving the focus alone. Where the OS window is not found then, a press can activate it, and the owner
    // takes the focus back below.
    let late = os_of(ctx) != Os::Mac;
    let spec = WindowSpec::popup().takes_focus(false).passes_pointer(!lift.takes_pointer && !cut).shown_after_first_paint(late);
    // The title is never shown; the platform layer finds the OS window by it.
    let title = format!("layer {:x}", id.value());
    let place = on_desktop(rect.translate(origin), ratio);
    let mount = ViewportOpen {
        id,
        title: &title,
        size: Some(place.size()),
        follows_size: true,
        save: None,
        spec: &spec,
        limits: (None, None),
        position: Some(place.min),
        resizable: false,
        moved_by_app: false,
        fits_opener: false,
        app_modal: false,
    };
    let pointed = cursor::for_lift(ctx);
    show_viewport(ctx, &mount, |ui| {
        body(ui);
        cursor::request(ui.ctx(), Cursor::System(pointed), CursorPriority::Part);
    });
    if take_close_request(ctx, id) {
        shared(ctx, |shared| shared.lifts.failed.push((owner, layer, frame)));
        return None;
    }
    if PerViewport::<Record>::with(ctx, window, |record| record.cut.as_ref().is_some_and(|cut| cut.refused)) {
        // The window has no shape, or an old one: it hides now and closes with the next frame.
        viewports::set_visible(ctx, window, false);
        PerViewport::<Record>::with(ctx, window, |record| record.hidden = true);
        shared(ctx, |shared| {
            shared.shown.retain(|shown| *shown != window);
            shared.lifts.failed.push((owner, layer, frame));
        });
        return None;
    }
    // What one frame's output tells several windows reaches them in no set order. This window comes in front of another
    // one in the frame after that one came in front, so it always ends above.
    let in_front = |window: &ViewportId| PerViewport::<Record>::with(ctx, *window, |record| record.in_front_since).is_some_and(|since| since < frame);
    let (below, coming): (Vec<ViewportId>, Vec<ViewportId>) = lift.below.iter().copied().partition(in_front);
    if !coming.is_empty() {
        raw_input::request_repaint_of(ctx, owner);
    }
    let on_top = on_screen && above;
    // The window is part of its owner, not one of the app's windows; one that could not open is not among the shown.
    let (opens, covered) = shared(ctx, |shared| {
        let before = shared.shown.len();
        shared.shown.retain(|shown| *shown != window);
        if shared.shown.len() == before {
            return None;
        }
        match shared.lifts.shown.iter_mut().find(|lift| lift.window == window) {
            Some(lift) => {
                let covered = below.iter().any(|window| !lift.below.contains(window));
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
                    rect,
                    ratio,
                    frame,
                    since: frame,
                    below,
                    down: Vec::new(),
                    at: rect.min,
                    hovered_files: Vec::new(),
                });
                Some((true, false))
            }
        }
    })?;
    if covered && !PerViewport::<Record>::with(ctx, window, |record| record.lowered) {
        viewports::restack(ctx, window);
        PerViewport::<Record>::with(ctx, window, |record| record.in_front_since = Some(frame));
    }
    let owner_focused = lift.owner_facts.focus_reported;
    if opens && os_of(ctx) != Os::Windows && owner_focused {
        // The window system may give the new window the focus.
        let until = pass::now(ctx) + FOCUS_HANDOFF_WAIT;
        shared(ctx, |shared| shared.lifts.focus_until = until);
    }
    // A change of the focus ends the move loop Windows runs for a dragged window, and the drag with it. Nothing is asked of
    // the owner until the loop is over.
    if os_of(ctx) == Os::Windows && shared(ctx, |shared| shared.tracked_move.is_some()) {
        return Some(on_screen);
    }
    // The keys belong to the owner. A press may give the window the focus, and macOS gives it to a window that appears:
    // an owner that had the focus takes it back, in the same frame where the window appears in it.
    let (focused, before) = PerViewport::<Record>::with(ctx, window, |record| {
        let focused = record.facts.is_some_and(|facts| facts.focus_reported);
        (focused, std::mem::replace(&mut record.lift_focused, focused))
    });
    if !lift.owner_facts.minimized && ((focused && !before) || (opens && os_of(ctx) == Os::Mac && owner_focused)) {
        act(ctx, owner, WindowAction::Focus);
        if lift.below.contains(&owner) {
            // The focus brings a palette in front of this window, which goes above it again in the next frame.
            PerViewport::<Record>::with(ctx, owner, |record| record.in_front_since = Some(frame));
            shared(ctx, |shared| {
                if let Some(lift) = shared.lifts.shown.iter_mut().find(|lift| lift.window == window) {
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
/// A window that is see-through where it paints nothing takes the mark over from the target's window once it is on the
/// screen ([`mark_is_lifted`]). One that never is ([`SeeThrough::Never`]) is cut to the mark's opaque lines ([`is_cut`])
/// and the target's window paints the whole mark under it. Where no window can be placed, or it does not open or take its
/// shape, the target's window alone paints the mark, which then shows through the moved window as far as that one is faded.
///
/// On X11 one window outside egui shows the opaque lines instead ([`mark_window`]), as the root's pass ends.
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
/// above it now. `None` without such a drag, and where no window can be placed.
pub(super) fn lifted_mark(ctx: &Context, moving: ViewportId) -> Option<(u64, Option<ViewportId>)> {
    if crate::runtime::measure::active(ctx) || !base_shell(ctx).window_positions() {
        return None;
    }
    let (drag, marked) = drag::marked_window(ctx, moving)?;
    // While the app is away the palettes stand among the ordinary windows behind the other app's windows.
    Some((drag, marked.filter(|_| !app_away(ctx))))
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
        below: palettes_beside(ctx, window).into_iter().filter(|palette| palette.shown).map(|palette| palette.window).collect(),
        owner_facts: facts_of(owner).unwrap_or_default(),
    };
    open_lift(ctx, &lift, |_| {});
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
/// ([`lift_drop_mark`]), since two paints of a translucent mark add up. It does so only once that window is on the screen
/// above the palettes, so every frame shows the mark, and never where that window shows only the mark's opaque lines.
pub(crate) fn mark_is_lifted(ctx: &Context, target: ViewportId) -> bool {
    if see_through(ctx) == SeeThrough::Never {
        return false;
    }
    let frame = pass::root_frame_nr(ctx);
    // The root pass ends after every other window's. Another window's pass can end before the moved window's, which then
    // still has to show the mark in this frame.
    let shows = |lift: &Lift, shown: bool| if lift.frame == frame { shown } else { target != ViewportId::ROOT && lift.live(frame) };
    shared(ctx, |shared| {
        let lifts = &shared.lifts;
        let lifted = |lift: &Lift| lift.marks.is_some_and(|(of, shown)| of == target && shows(lift, shown));
        lifts.shown.iter().any(|lift| lifted(lift) && lift.on_top && !lifts.refused(lift.owner, lift.layer))
    })
}

/// Whether `window` is cut to the opaque lines of the drop mark it shows ([`lift_drop_mark`]).
pub(crate) fn is_cut(ctx: &Context, window: ViewportId) -> bool {
    PerViewport::<Record>::with_existing(ctx, window, |record| record.cut.is_some()).unwrap_or(false)
}

/// Takes `parts`, in points, as the opaque parts of the running window, one that is cut ([`is_cut`]): once its pass has
/// painted, the window ends at their edges, on whole physical pixels.
pub(crate) fn cut_to(ctx: &Context, parts: impl Iterator<Item = Rect>) {
    let scale = ctx.pixels_per_point();
    let parts = parts.map(|part| pixels_of(part, scale)).collect();
    PerViewport::<Record>::with(ctx, pass::current_viewport(ctx), |record| {
        if let Some(cut) = &mut record.cut {
            cut.parts = parts;
        }
    });
}

/// The left, top, right and bottom of `rect`, in points, on whole physical pixels.
pub(super) fn pixels_of(rect: Rect, pixels_per_point: f32) -> [i32; 4] {
    [rect.min.x, rect.min.y, rect.max.x, rect.max.y].map(|at| (at * pixels_per_point).round() as i32)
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
    /// Whether this palette stands above the owner's layers.
    above: bool,
}

/// The palette windows other than `owner` that show or would show once a popup is lifted.
fn palettes_beside(ctx: &Context, owner: ViewportId) -> Vec<PaletteAt> {
    let covering = |(window, listed): (ViewportId, viewports::Facts)| {
        let (facts, shown) = PerViewport::<Record>::with_existing(ctx, window, |record| {
            let palette = record.level == Some(WindowLevel::Palette) && record.opener.is_none();
            let covers = (!record.hidden || record.yields_to_popup.is_some()) && !record.awaiting_first_paint;
            (palette && covers).then(|| (record.facts.unwrap_or(listed), !record.hidden))
        })??;
        let place = facts.outer.or(facts.inner).map(|place| on_desktop(place, desktop_scale_of(ctx, &facts)));
        (!facts.minimized).then(|| PaletteAt { window, place, shown, above: stands_above_layers(ctx, window, owner) })
    };
    viewports::reported(ctx).into_iter().filter(|(window, _)| *window != owner).filter_map(covering).collect()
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
/// user. Files hovering over a lifted window repeat in the owner's inputs until they leave; drops move once.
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
        let windows = os_of(ctx) == Os::Windows;
        let (sent, drop_at) = shared(ctx, |shared| {
            let queued = shared.lifts.events.len();
            for event in events {
                if windows
                    && let Event::MouseWheel { .. } = event
                    && let Some(at) = position
                {
                    shared.lifts.place_wheel(owner, viewport, at, frame);
                }
                shared.lifts.send(viewport, owner, event, keys);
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
    let (windows, queued, buttons, needs_input) = shared(ctx, |shared| {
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
    if !dropping {
        input.events.splice(0..0, queued);
    }
    let has_focus = focused(viewport, input) || windows.iter().any(|window| focused(*window, input));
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
    /// (`keys`) only what the pointer does goes.
    fn send(&mut self, window: ViewportId, owner: ViewportId, event: Event, keys: bool) {
        if !self.follow_pointer(owner, window, &event) {
            return;
        }
        let Some(index) = self.shown.iter().position(|lift| lift.window == window) else { return };
        let lift = &self.shown[index];
        let Some(event) = raw_input::for_owner(event, lift.rect.min.to_vec2(), lift.ratio, keys) else { return };
        if let Event::PointerMoved(pos) | Event::PointerButton { pos, .. } = &event {
            self.shown[index].at = *pos;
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
            rect: Rect::ZERO,
            ratio: 1.0,
            frame: 0,
            since: 0,
            below: Vec::new(),
            down: Vec::new(),
            at: Pos2::ZERO,
            hovered_files: Vec::new(),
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
        lifts.send(window, owner, button(primary, true), false);
        lifts.discard_input(owner, &[]);
        assert!(lifts.shown[0].down.is_empty(), "an undelivered press creates no hold");
        assert!(lifts.take_events(owner).is_empty());

        lifts.send(window, owner, button(primary, true), false);
        assert_eq!(deliver(&mut lifts, owner).len(), 1);
        lifts.send(window, owner, button(secondary, true), false);
        lifts.discard_input(owner, &[]);
        assert_eq!(delivered_buttons(&lifts.shown[0]), [primary], "a delivered press stays held until its release");
        lifts.discard_input(owner, &[button(primary, false)]);
        assert!(lifts.shown[0].down.is_empty(), "a release during discarded input clears the native hold");
        assert_eq!(lifts.cancelled, [(owner, primary)], "only the delivered press needs cancellation");
        assert!(lifts.take_events(owner).is_empty(), "discarded input never replays");
    }

    /// The pointer goes through a window cut to a drop mark, and a press there activates nothing; a lifted layer's window
    /// takes it.
    #[trial]
    fn the_pointer_goes_through_a_window_cut_to_a_drop_mark() {
        use craft_window::native::{Hits as _, Zone};
        let sink = |cut| super::super::HitSink::linked(&egui::Context::default(), ViewportId::from_hash_of("lift"), true, cut);
        assert_eq!(sink(true).zone_at([4.0, 4.0]), Some(Zone::Through));
        assert_eq!(sink(false).zone_at([4.0, 4.0]), None);
        assert!(!sink(true).activates());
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

        lifts.send(a, root, button(primary, true), false);
        lifts.send(a, root, button(secondary, true), false);
        lifts.send(c, document, button(primary, true), false);
        lifts.send(b, root, button(primary, false), false);
        let mut delivered = deliver(&mut lifts, root);
        deliver(&mut lifts, document);
        assert_eq!(delivered_buttons(&lifts.shown[0]), [secondary], "the release from the second lift clears only the first lift's primary hold");
        assert!(lifts.shown[1].down.is_empty(), "the lift that reported the release holds nothing");
        assert_eq!(delivered_buttons(&lifts.shown[2]), [primary], "a different owner still holds its primary button");

        lifts.send(a, root, button(primary, true), false);
        lifts.send(b, root, button(primary, true), false);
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
