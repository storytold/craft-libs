//! The wheel service (8.6): takers register their view rects, the begin hook splits the pass's wheel input
//! among them from last pass's registrations, and each taker reads its share once. The device reports lines and
//! pages; the service converts them to points with the notch each taker registered.

use crate::runtime::Clip;
use crate::runtime::egui::{input, pass, repaint};
use crate::runtime::focus;
use crate::runtime::frame::PerViewport;
use crate::runtime::pointer;
use crate::runtime::sampler;
use craft_behavior::nav::WheelCarry;
use craft_behavior::wheel::split;
use craft_behavior::{
    GESTURE_GAP, PointerButton, PointerEvent, Wheel, WheelEase, WheelFocus, WheelGesture, WheelNotch, WheelPhase, WheelRoom, WheelSource, WheelTaker,
    WheelUnit,
};
use craft_keymap::Mods;
use egui::{Context, Id, IdMap, Pos2, Rect, Vec2};
use std::sync::atomic::{AtomicU64, Ordering};

/// The process-unique identity of a wheel share that can be claimed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClaimToken(u64);

static NEXT_CLAIM_TOKEN: AtomicU64 = AtomicU64::new(0);

pub(crate) struct State {
    this: Vec<WheelTaker<Id>>,
    last: Vec<WheelTaker<Id>>,
    /// The overlay containing each taker, recorded with the same pass as its geometry.
    this_layers: IdMap<Option<Id>>,
    last_layers: IdMap<Option<Id>>,
    /// Owners with an empty clip in the pass that registered them.
    hidden_positions: egui::IdSet,
    /// The wheel room at offset zero for bodies registered for the next split.
    this_reset_rooms: IdMap<WheelRoom>,
    /// The last-pressed gated control while the pointer has stayed inside it since.
    armed: Option<Id>,
    shares: Vec<(Id, Wheel)>,
    /// The owner of each share and the recipient that can mark its gesture.
    recipients: Vec<(Id, Id)>,
    /// The gesture's owner and the scroll owner inside it that took the owner's latest vertical share in its place.
    stand_in: Option<(Id, Id)>,
    /// The wheel gesture the split tracks across passes.
    gesture: WheelGesture<Id>,
    /// The running gesture's gathered scroll in its owner's points, reset when the gesture closes.
    gathered: Vec2,
    /// The running gesture's gathered zoom-modifier wheel motion in the device's unit, reset when the gesture closes.
    zoom_gathered: Vec2,
    /// Whether the owner marked the running gesture moved, reset when the gesture closes.
    moved: bool,
    /// The modifiers held at any point of the running gesture, reset when the gesture closes.
    held: Mods,
    /// Whether a wheel event of the running gesture, or one just before it began, arrived while a modal held the wheel.
    modal: bool,
    /// The time of the last wheel event a modal held; −∞ before the first.
    modal_last: f64,
    /// The owner's claims on the running gesture, reset when the gesture closes.
    claim: Claim,
    /// The owner, token and motion of the running gesture's last share, which a claim in the same pass takes.
    last_share: Option<(Id, ClaimToken, Vec2, Vec2)>,
    /// This pass's claim of the last share, with the motion it spent; it joins `claim` when the next share gathers.
    pending: Option<(Vec2, Vec2, Vec2)>,
    /// Each registered owner remains here until it reads the cancellation of its claimed motion.
    cancellations: IdMap<()>,
    /// The last gesture the device ended, which a momentum run of the same owner within `GESTURE_GAP` resumes.
    device_ended: Option<Ended>,
    /// The wheel ease each owner holds.
    eases: egui::IdMap<WheelEase>,
    /// The part notch each value control's wheel turn left (`carry`), with the gesture it belongs to.
    carries: IdMap<(u64, WheelCarry)>,
    /// Counts the gestures opened; a momentum run that resumes a device-ended swipe keeps the swipe's number.
    serial: u64,
}

impl Default for State {
    fn default() -> Self {
        State {
            this: Vec::new(),
            last: Vec::new(),
            this_layers: IdMap::default(),
            last_layers: IdMap::default(),
            hidden_positions: egui::IdSet::default(),
            this_reset_rooms: IdMap::default(),
            armed: None,
            shares: Vec::new(),
            recipients: Vec::new(),
            stand_in: None,
            gesture: WheelGesture::default(),
            gathered: Vec2::ZERO,
            zoom_gathered: Vec2::ZERO,
            moved: false,
            held: Mods::NONE,
            modal: false,
            modal_last: f64::NEG_INFINITY,
            claim: Claim::default(),
            last_share: None,
            pending: None,
            cancellations: IdMap::default(),
            device_ended: None,
            eases: IdMap::default(),
            carries: IdMap::default(),
            serial: 0,
        }
    }
}

/// A gesture the device ended (fingers lifted), as a momentum run that follows it continues it.
#[derive(Clone, Copy)]
struct Ended {
    owner: Id,
    at: f64,
    gathered: Vec2,
    zoom_gathered: Vec2,
    moved: bool,
    held: Mods,
    modal: bool,
    claim: Claim,
}

/// What the owner of a gesture claimed of it: whether it claimed a share, the claimed shares' scroll and zoom lines,
/// and the motion it said it spent.
#[derive(Clone, Copy, Default)]
struct Claim {
    claimed: bool,
    gathered: Vec2,
    zoom_gathered: Vec2,
    spent: Vec2,
}

impl Claim {
    /// Gives `share` the claims made before it.
    fn give(self, share: &mut Wheel) {
        share.claimed = self.claimed;
        share.claimed_gathered = self.gathered;
        share.claimed_zoom_gathered = self.zoom_gathered;
        share.claimed_spent = self.spent;
    }

    /// These claims and one more, of a share of `scroll` and `zoom_lines` that spent `spent`.
    fn with(self, scroll: Vec2, zoom_lines: Vec2, spent: Vec2) -> Self {
        Claim { claimed: true, gathered: self.gathered + scroll, zoom_gathered: self.zoom_gathered + zoom_lines, spent: self.spent + spent }
    }
}

/// The modifiers held in `a` or in `b`.
const fn either(a: Mods, b: Mods) -> Mods {
    Mods { cmd: a.cmd || b.cmd, ctrl: a.ctrl || b.ctrl, alt: a.alt || b.alt, shift: a.shift || b.shift }
}

/// Marks the wheel gesture `id` owns, while it runs, as moved.
pub(crate) fn mark_moved(ctx: &Context, id: Id) {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        if state.gesture.owner == Some(id) {
            state.moved = true;
        }
        // The swipe the device ended in this pass goes on in its momentum run, which must see the mark too.
        if let Some(ended) = state.device_ended.as_mut().filter(|ended| ended.owner == id) {
            ended.moved = true;
        }
    });
}

/// The token for the share `id` can claim in the running pass, including after it reads the share.
pub fn claim_token(ctx: &Context, id: Id) -> Option<ClaimToken> {
    let running = crate::runtime::frame::running(ctx)?;
    PerViewport::<State>::with(ctx, running.viewport, |state| state.last_share.filter(|(owner, _, _, _)| *owner == id).map(|share| share.1))
}

/// Claims for `id` this pass's share of the wheel gesture it owns, and records `spent`, the part of the claimed motion
/// it used up, in its own unit, returning whether the claim succeeded. The shares that follow in the gesture carry
/// `claimed` and the claimed motion (`Wheel::claimed_gathered`, `claimed_zoom_gathered` and `claimed_spent`); a share
/// the owner does not claim is not counted in them. A second claim in the same pass replaces the first, so a body
/// that runs twice claims once. Without a share for `id` in the running pass, or if `id` does not own the gesture,
/// it returns `false` without changing the claims. `token` must identify the share being claimed.
pub fn claim(ctx: &Context, id: Id, token: ClaimToken, spent: Vec2) -> bool {
    if !spent.is_finite() {
        return false;
    }
    let Some(running) = crate::runtime::frame::running(ctx) else { return false };
    PerViewport::<State>::with(ctx, running.viewport, |state| {
        let Some((owner, shared_token, scroll, zoom_lines)) = state.last_share else { return false };
        if owner != id || shared_token != token {
            return false;
        }
        if state.gesture.owner != Some(id) {
            return false;
        }
        state.pending = Some((scroll, zoom_lines, spent));
        state.cancellations.insert(id, ());
        // The eased wheel's owed motion stops with the claim: the owner's view moves no further by the gesture.
        state.eases.remove(&id);
        let now = crate::runtime::frame::clock(ctx);
        // The swipe the device ended in this pass goes on in its momentum run, which must see the claim too.
        let claimed = state.claim.with(scroll, zoom_lines, spent);
        if let Some(ended) = state.device_ended.as_mut().filter(|ended| ended.owner == id && ended.at == now) {
            ended.claim = claimed;
        }
        true
    })
}

/// Returns whether `id` claimed the running gesture or has an unread cancellation from a claim, and consumes that
/// cancellation. A cancellation persists after the gesture closes until the owner reads it or stops registering.
pub fn claimed(ctx: &Context, id: Id) -> bool {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        let canceled = state.cancellations.remove(&id).is_some();
        canceled || (state.gesture.owner == Some(id) && (state.claim.claimed || state.pending.is_some()))
    })
}

/// Marks the wheel gesture `id` owns or received a share of in this pass as begun or gone on under an app's own
/// modal window that the wheel service does not see as a modal layer. The gesture's later shares carry
/// `Wheel::modal` until it ends. When a scroll owner inside the owner took the owner's latest vertical share, that scroll
/// owner marks the gesture in the owner's place.
pub fn mark_modal(ctx: &Context, id: Id) {
    let running = crate::runtime::frame::running(ctx).is_some();
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        let received = running && state.recipients.iter().any(|(_, recipient)| *recipient == id);
        let stand_in = state.stand_in;
        let marks_for = |owner: Id| match stand_in.filter(|(taken, _)| *taken == owner) {
            Some((_, inside)) => inside == id,
            None => owner == id,
        };
        if state.gesture.owner.is_some_and(marks_for) || received {
            state.modal = true;
        }
        let now = crate::runtime::frame::clock(ctx);
        if let Some(ended) = state.device_ended.as_mut().filter(|ended| marks_for(ended.owner) || (received && ended.at == now)) {
            ended.modal = true;
        }
    });
}

/// Feeds `pan` to the wheel ease of `id` and returns this pass's eased step. The step is paid by the clock, so a
/// later pass of the same frame pays zero.
pub(crate) fn ease(ctx: &Context, id: Id, pan: Vec2) -> Vec2 {
    let viewport = pass::current_viewport(ctx);
    let now = crate::runtime::frame::clock(ctx);
    let (step, owes) = PerViewport::<State>::with(ctx, viewport, |state| {
        if pan == Vec2::ZERO && !state.eases.contains_key(&id) {
            return (Vec2::ZERO, false);
        }
        let ease = state.eases.entry(id).or_default();
        ease.feed(pan, now);
        (ease.step(now), ease.owes())
    });
    // The pass that fed the first notch asks for the next one itself: `begin` of this pass saw nothing owed.
    if owes {
        repaint::request_after(ctx, viewport, 0.0);
    }
    step
}

/// Drops the wheel ease of `id`.
pub(crate) fn stop_ease(ctx: &Context, id: Id) {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        state.eases.remove(&id);
    });
}

/// Notes that a modal layer held this pass's wheel in `viewport` before the begin hook saw it (a modal in another
/// viewport): the running gesture, and one that begins within `GESTURE_GAP`, began or went on under a modal.
pub(crate) fn note_held_by_modal(ctx: &Context, viewport: egui::ViewportId, now: f64) {
    PerViewport::<State>::with(ctx, viewport, |state| {
        state.modal_last = now;
        state.modal = state.modal || state.gesture.runs(now);
    });
}

impl State {
    /// Closes the gesture a press (`pressed`) or the gap at `now` ended, and returns the owner `WheelGesture::end`
    /// gave. A closed gesture's gathered scroll and mark go; a press also drops every ease and the ended swipe a
    /// momentum run would resume, and an ease or a part notch whose owner registered no taker last pass goes. A closed
    /// gesture's part notches go too.
    fn close_gesture(&mut self, pressed: bool, now: f64) -> Option<Id> {
        if pressed {
            self.eases.clear();
            self.device_ended = None;
        }
        let last = &self.last;
        self.eases.retain(|id, _| last.iter().any(|taker| taker.owner == *id));
        self.cancellations.retain(|id, _| last.iter().any(|taker| taker.owner == *id));
        self.carries.retain(|id, _| last.iter().any(|taker| taker.owner == *id));
        let open = self.gesture.last.is_finite();
        let ended = self.gesture.end(if pressed { f64::INFINITY } else { now });
        if open && !self.gesture.last.is_finite() {
            self.carries.clear();
            self.gathered = Vec2::ZERO;
            self.zoom_gathered = Vec2::ZERO;
            self.moved = false;
            self.held = Mods::NONE;
            self.modal = false;
            self.clear_claim(Claim::default());
        }
        ended
    }

    /// Before a split at `now` of a wheel from `source`: when the split opens a new gesture, its gathered scroll and
    /// mark start at zero, or at the swipe's a momentum run within `GESTURE_GAP` of the swipe's device end goes on
    /// from. Returns the owner of that swipe, which the run resumes only if it goes to the same owner.
    fn open_gesture(&mut self, source: WheelSource, now: f64) -> Option<Id> {
        if self.gesture.runs(now) {
            return None;
        }
        let swipe = self.device_ended.filter(|ended| source == WheelSource::Momentum && now - ended.at < GESTURE_GAP);
        if swipe.is_none() {
            self.serial = self.serial.wrapping_add(1);
        }
        self.stand_in = self.stand_in.filter(|(owner, _)| swipe.is_some_and(|ended| ended.owner == *owner));
        (self.gathered, self.zoom_gathered, self.moved, self.held) =
            swipe.map_or((Vec2::ZERO, Vec2::ZERO, false, Mods::NONE), |ended| (ended.gathered, ended.zoom_gathered, ended.moved, ended.held));
        // A turn that went on under a modal until just now goes on under it after the modal closes.
        self.modal = swipe.is_some_and(|ended| ended.modal) || now - self.modal_last < GESTURE_GAP;
        self.clear_claim(swipe.map_or(Claim::default(), |ended| ended.claim));
        swipe.map(|ended| ended.owner)
    }

    /// Starts the running gesture's claims at `claim`, with no claim pending.
    fn clear_claim(&mut self, claim: Claim) {
        self.claim = claim;
        self.last_share = None;
        self.pending = None;
    }

    /// Adds this pass's claim, if any, to the running gesture's claims.
    fn settle_claim(&mut self) {
        if let Some((scroll, zoom_lines, spent)) = self.pending.take() {
            self.claim = self.claim.with(scroll, zoom_lines, spent);
        }
        self.last_share = None;
    }

    /// Adds `share`, in its owner's points, to the gesture it belongs to and gives it the gesture's gathered scroll,
    /// mark and held modifiers; a share of another owner than the gesture's gathers only itself. Every share carries
    /// whether the gesture went on under a modal. A point share cancels its owner's
    /// owed ease on each axis it moves: direct input wins over an older line tail, and only on its own axis.
    fn gather(&mut self, owner: Id, share: &mut Wheel) {
        if share.unit == WheelUnit::Point
            && let Some(ease) = self.eases.get_mut(&owner)
        {
            ease.cancel_axis(share.scroll.x != 0.0, share.scroll.y != 0.0);
        }
        share.modal = self.modal;
        if self.gesture.owner == Some(owner) {
            self.claim.give(share);
            if self.last_share.is_none()
                && let Ok(token) = NEXT_CLAIM_TOKEN.try_update(Ordering::Relaxed, Ordering::Relaxed, |next| next.checked_add(1))
            {
                self.last_share = Some((owner, ClaimToken(token), share.scroll, share.zoom_lines));
            }
            self.gathered += share.scroll;
            self.zoom_gathered += share.zoom_lines;
            share.gathered = self.gathered;
            share.zoom_gathered = self.zoom_gathered;
            share.moved = self.moved;
            share.held = self.held;
        } else {
            share.gathered = share.scroll;
            share.zoom_gathered = share.zoom_lines;
        }
    }

    /// The seconds until the pass the service needs next: a value control's gesture end at the gap, or the next
    /// frame while an ease owes motion.
    fn wake(&self, now: f64) -> Option<f64> {
        let value_owner = self.gesture.owner.is_some_and(|owner| self.last.iter().any(|taker| taker.owner == owner && taker.value));
        let gap = (value_owner && self.gesture.runs(now)).then_some(self.gesture.last + GESTURE_GAP - now);
        let ease = self.eases.values().any(WheelEase::owes).then_some(0.0);
        match (gap, ease) {
            (Some(gap), Some(ease)) => Some(gap.min(ease)),
            (gap, ease) => gap.or(ease),
        }
    }
}

/// Registers a taker for next pass's split. A layer that fades out takes no input, so a taker in its body registers
/// none: it would hold the wheel over what already shows through it.
pub(crate) fn register(ctx: &Context, taker: WheelTaker<Id>, clip: Option<Rect>) {
    register_in(ctx, taker, crate::runtime::overlay::drawing_parent(ctx), None, clip.map(Clip::new));
}

/// Registers a scroll body and the wheel room available at its reset offset.
pub(crate) fn register_scroll_body(ctx: &Context, taker: WheelTaker<Id>, reset_room: WheelRoom, clip: Rect) {
    register_in(ctx, taker, crate::runtime::overlay::drawing_parent(ctx), Some(reset_room), Some(Clip::new(clip)));
}

/// [`register`] for a taker drawn in the layer `layer`. A memoized view's replay registers its takers in the layers its
/// run drew them in: an overlay it shows (a menu's submenu) is not the layer drawing while it replays, and a taker of
/// the window's base there would hold no wheel over the overlay.
fn register_in(ctx: &Context, taker: WheelTaker<Id>, layer: Option<Id>, reset_room: Option<WheelRoom>, clip: Option<Clip>) {
    if crate::runtime::overlay::drawing_exiting(ctx) {
        return;
    }
    // Replay maps the clip as well as the hit rect. An empty clip removes the positional target
    // while keeping the taker available for focus and continuing gestures.
    crate::runtime::replay::journal(
        ctx,
        || (taker, layer, reset_room, clip),
        |ctx, &(taker, layer, reset_room, clip)| register_in(ctx, taker, layer, reset_room, clip),
    );
    crate::runtime::replay::note_taker(ctx, taker.owner);
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        state.this_layers.insert(taker.owner, layer);
        if let Some(room) = reset_room {
            state.this_reset_rooms.insert(taker.owner, room);
        }
        if clip.is_some_and(|clip| !clip.rect().is_positive()) {
            state.hidden_positions.insert(taker.owner);
        }
        state.this.push(taker);
    });
}

/// The innermost scroll owner inside the field `owner` under `at` that can still move by the vertical scroll `dy`: the
/// split gives a focused field the whole wheel, and a multi-line text part that scrolls its own text inside the field
/// (`text_adapter`) answers for it. `None` when `owner` is no field, the share is not vertical, or nothing inside it
/// scrolls that way, so the field keeps its share and a text at its end lets the wheel go as the field would.
fn scroll_owner_inside(takers: &[WheelTaker<Id>], owner: Id, at: Pos2, dy: f32) -> Option<Id> {
    if dy == 0.0 {
        return None;
    }
    let field = takers.iter().find(|taker| taker.owner == owner && taker.field)?;
    takers
        .iter()
        // Takers register outer first: of equal views the later one is the inner.
        .rev()
        .filter(|taker| taker.owner != owner && taker.scrolls && taker.vertical && taker.rect.contains(at) && field.rect.contains_rect(taker.rect))
        .filter(|taker| taker.room.is_none_or(|room| if dy > 0.0 { room.positive.y > 0.0 } else { room.negative.y > 0.0 }))
        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        .map(|taker| taker.owner)
}

/// The begin hook (H7): rotates the registrations, ends the wheel gesture a press or the gap closed, and splits this
/// pass's wheel input.
pub(crate) fn begin(ctx: &Context, pointer_scoped_field_wheel: bool) {
    let viewport = pass::current_viewport(ctx);
    // Takes the pass's snapshot of the canvas a modal keeps open, which the input hook and the layer test read.
    let hole = sampler::hole_of_pass(ctx);
    let pass_pointer = pointer::pass_pointer(ctx);
    let frame = pass_pointer.frame.clone();
    let wheel_in = input::wheel_read(ctx, 1.0, 1.0);
    let pass_mods = input::pass_held_mods(ctx, input::HeldSpan::Pass);
    let wheel_mods = input::pass_held_mods(ctx, input::HeldSpan::FromWheel);
    let press_mods = input::pass_held_mods(ctx, input::HeldSpan::ToPress);
    let wheel_before_press = input::wheel_before_press(ctx);
    // A Ctrl+wheel the input layer folded into a pinch is wheel input too, for a modal's hold on the turn.
    let (pinched, pinch_zoom) = ctx.input(|input| {
        let mut pinched = false;
        let mut factor = 1.0_f32;
        for event in &input.raw.events {
            if let egui::Event::Zoom(zoom) = event {
                pinched = true;
                if zoom.is_finite() && *zoom > 0.0 {
                    factor *= *zoom;
                }
            }
        }
        // Keep explicit pinch provenance: frame.zoom also contains the modifier wheel's exponential factor.
        (pinched, factor.is_finite() && factor > 0.0 && factor != 1.0)
    });
    let (zoom_lines, zoom_points, zoom_fine, scroll_fine) = input::zoom_wheel_lines(ctx);
    let now = crate::runtime::frame::clock(ctx);
    let focused = focus::focused_stop(ctx).map(|(owner, _)| owner);
    // A drag-and-drop session wheels what it is carried over, not the component its press began on.
    let captured = pointer::primary_press_owner(ctx).filter(|_| !crate::runtime::drag::running(ctx));
    // A field its dialog focused on opening, which no press, key or request has moved since, was not the user's
    // choice: outside it the wheel goes by position, as with `pointer_scoped_field_wheel`.
    let field_by_pointer = pointer_scoped_field_wheel || (wheel_in.is_some() && focus::focus_came_with_open(ctx));
    // A text field the app drew itself holds key focus: it reads its own wheel.
    let app_field = wheel_in.is_some() && focus::record(ctx, viewport).host_text;
    let hover = pass_pointer.hover.or(frame.as_ref().and_then(|frame| frame.pos));
    // A popup the pointer is over, opened above the focused field's layer, and the canvas a modal keeps open below it
    // take the wheel by position.
    let by_position =
        wheel_in.is_some() && hover.is_some_and(|at| focus::popup_above_focus(ctx, at) || hole.as_ref().is_some_and(|hole| hole.answers(at)));
    let last_press = pass_pointer.events.iter().rposition(|event| matches!(event, PointerEvent::Pressed { button: PointerButton::Primary, .. }));
    let pressed_on = last_press
        .and_then(|at| match pass_pointer.events[at] {
            PointerEvent::Pressed { pos, .. } => Some(pos),
            _ => None,
        })
        .map(|at| pointer::press_winner(ctx, at, pass_pointer.press_targets).map(|(winner, _)| winner.owner));
    // The pointer's path through the pass after the press that may arm a control: a slow frame merges a move out of
    // the control and back into one pass, which still leaves it.
    let path = &pass_pointer.events[last_press.map_or(0, |at| at + 1)..];
    // A modal layer holds the wheel, except over the canvas it keeps open and inside its own family.
    let blocked = hover.is_some_and(|at| !sampler::wheel_allowed(ctx, at));
    let modal_family = crate::runtime::overlay::top_modal_in(ctx, viewport)
        .filter(|_| !hover.is_some_and(|at| hole.as_ref().is_some_and(|hole| hole.answers(at))))
        .map(|modal| crate::runtime::overlay::family(ctx, modal.id));
    // The layer under the pointer, read only in a pass that carries wheel, pinch or touch input.
    let wheel_like = wheel_in.is_some()
        || pinched
        || zoom_lines != Vec2::ZERO
        || zoom_fine
        || frame.as_ref().is_some_and(|frame| frame.multi_touch.is_some() || frame.zoom != 1.0 || frame.rotation != 0.0);
    let under = hover.filter(|_| wheel_like).and_then(|at| crate::runtime::overlay::layer_under(ctx, at));
    let wake = PerViewport::<State>::with(ctx, viewport, |state| {
        state.last = std::mem::take(&mut state.this);
        state.last_layers = std::mem::take(&mut state.this_layers);
        let hidden = std::mem::take(&mut state.hidden_positions);
        state.this_reset_rooms.clear();
        state.shares.clear();
        state.recipients.clear();
        // A scroll owner that missed last pass's registration no longer stands in for the owner until it takes another
        // of the owner's shares.
        if state.stand_in.is_some_and(|(_, inside)| !state.last.iter().any(|taker| taker.owner == inside)) {
            state.stand_in = None;
        }
        // Last pass's claim joins the gesture's; a claim in this pass takes only a share of this pass.
        state.settle_claim();
        if let Some(winner) = pressed_on {
            state.armed = winner.filter(|id| state.last.iter().any(|taker| taker.gated && taker.owner == *id));
        }
        if let Some(armed) = state.armed {
            let rect = state.last.iter().find(|taker| taker.owner == armed).map(|taker| taker.rect);
            let inside = rect.zip(hover).is_some_and(|(rect, at): (egui::Rect, Pos2)| rect.contains(at));
            let left = path.iter().any(|event| match event {
                PointerEvent::Moved { at, .. } => rect.is_none_or(|rect| !rect.contains(*at)),
                PointerEvent::Gone => true,
                _ => false,
            });
            if !inside || left {
                state.armed = None;
            }
        }
        // A press ends the gesture at once, the gap after its last event otherwise. A value control that owned it
        // hears the end as a zero-scroll `End` share; a scroll region and a canvas hear only the device's phases.
        // A key tapped in the pass before the press that ends a running gesture was held during that gesture.
        let closing_press = pressed_on.is_some() && state.gesture.runs(now);
        let held_before = if closing_press { either(state.held, press_mods) } else { state.held };
        // A wheel a modal held in the pass before that press arrived during the gesture too.
        let modal_before = state.modal || (closing_press && wheel_before_press && (blocked || modal_family.is_some()));
        let claim_before = state.claim;
        let gathered_before = (state.gathered, state.zoom_gathered);
        let ended = state.close_gesture(pressed_on.is_some(), now);
        let ended = ended.filter(|owner| state.last.iter().any(|taker| taker.owner == *owner && taker.value));
        // A key tapped between the running gesture's wheel events counts as held for the rest of it, and one tapped
        // between a swipe's device end and its momentum run counts for the run that resumes it.
        if state.gesture.runs(now) {
            state.held = either(state.held, pass_mods);
        } else if let Some(swipe) = state.device_ended.as_mut().filter(|swipe| now - swipe.at < GESTURE_GAP) {
            swipe.held = either(swipe.held, pass_mods);
        }
        // A wheel a modal holds marks the running gesture, and the one that follows within the gap.
        if (wheel_in.is_some() || pinched) && (blocked || modal_family.is_some()) {
            state.modal_last = now;
            state.modal = state.modal || state.gesture.runs(now);
        }
        if let Some(owner) = ended {
            let mods = frame.as_ref().map_or(Mods::NONE, |frame| frame.mods);
            // The end carries the metadata and the gathered total of the gesture it ends.
            let mut end = Wheel::new(Vec2::ZERO, mods, WheelUnit::Point, WheelPhase::End);
            (end.held, end.modal) = (held_before, modal_before);
            (end.gathered, end.zoom_gathered) = gathered_before;
            claim_before.give(&mut end);
            state.shares.push((owner, end));
        }
        if let (Some(frame), Some(at)) = (&frame, hover)
            && !blocked
        {
            let read = wheel_in.unwrap_or(input::WheelRead {
                scroll: Vec2::ZERO,
                line_speed: 1.0,
                unit: WheelUnit::Point,
                phase: WheelPhase::Move,
                mods: frame.mods,
                source: WheelSource::Unknown,
                held: Vec2::ZERO,
                held_zoom: 1.0,
            });
            let (unit, phase, mods, source) = (read.unit, read.phase, read.mods, read.source);
            let (touch_zoom, touch_rotation, touch_pan, touch_fingers) =
                frame.multi_touch.map_or((1.0, 0.0, Vec2::ZERO, 0), |touch| (touch.zoom, touch.rotation, touch.translation, touch.fingers));
            // The pass's own pinch steps and zoom-modifier wheel deltas; the fingers' factor is `touch_zoom` alone.
            let (mut scroll, mut zoom) = (read.scroll, frame.zoom);
            // A device's end reaches the gesture's owner even when it moves nothing.
            let device_end = wheel_in.is_some() && matches!(phase, WheelPhase::End | WheelPhase::Cancel);
            let moves = scroll != Vec2::ZERO
                || zoom != 1.0
                || zoom_lines != Vec2::ZERO
                || zoom_fine
                || touch_zoom != 1.0
                || frame.rotation != 0.0
                || touch_rotation != 0.0
                || touch_pan != Vec2::ZERO;
            if moves || device_end {
                let running = state.gesture.runs(now);
                let running_owner = state.gesture.owner.filter(|_| running);
                let held_mods = if running { pass_mods } else { wheel_mods };
                let swipe = state.open_gesture(source, now);
                let continuing_owner = running_owner.or(swipe);
                // A focused field can delegate vertical motion to the scroll target inside it.
                let continuing_scroll = state.stand_in.filter(|(owner, _)| Some(*owner) == continuing_owner).map(|(_, scroll)| scroll);
                // Clipping stops new pointer-scoped field gestures. A continuing gesture keeps its field route
                // while the pointer stays inside the field's bounds, including momentum just after a device end.
                let outside_field =
                    field_by_pointer
                        && state.last.iter().find(|taker| taker.field && Some(taker.owner) == focused).is_some_and(|taker| {
                            !taker.rect.contains(at) || (hidden.contains(&taker.owner) && continuing_owner != Some(taker.owner))
                        });
                let by_position = by_position || outside_field;
                // A point over a modal admits its own wheel takers, not a canvas below the modal.
                // A point over a layer admits the takers of that layer, not those of a floating panel or the canvas
                // below it. The captured press's owner, the focused field and the owner of the running gesture keep the
                // wheel wherever the pointer is, as the split has it.
                let layer_of = |taker: &WheelTaker<Id>| state.last_layers.get(&taker.owner).copied().flatten();
                // A modifier-gated taker (`WheelTaker::mods`) takes part only with its modifiers held: otherwise it, or
                // its gated axes, are left out, and the wheel goes on as if it were absent.
                let eligible: Vec<_> = state
                    .last
                    .iter()
                    .copied()
                    .filter(|taker| modal_family.as_ref().is_none_or(|family| layer_of(taker).is_some_and(|layer| family.contains(&layer))))
                    .filter(|taker| {
                        under.as_ref().is_none_or(|under| {
                            under.holds(layer_of(taker))
                                || captured == Some(taker.owner)
                                || running_owner == Some(taker.owner)
                                || (taker.field && focused == Some(taker.owner))
                        })
                    })
                    .filter_map(|taker| taker.for_mods(mods))
                    .map(|mut taker| {
                        if hidden.contains(&taker.owner) && continuing_owner != Some(taker.owner) && continuing_scroll != Some(taker.owner) {
                            taker.rect = egui::Rect::NOTHING;
                        }
                        taker
                    })
                    .collect();
                // An open sideways zone under the pointer (a timeline) gives the wheel under the zoom modifier its own
                // meaning: that wheel scrolls, and the split routes it by its modifiers (`SidewaysWheel::Command`). The
                // zoom keeps only the pass's pinch, which `pointer_read` multiplied in the same order.
                let armed = state.armed;
                let in_zone = eligible.iter().any(|taker| {
                    taker.sideways.is_some()
                        && taker.rect.contains(at)
                        && (!taker.gated || focused == Some(taker.owner) || armed == Some(taker.owner))
                });
                // The zoom's wheel lines go with it: in the zone that wheel scrolls.
                let (mut zoom_lines, mut zoom_points) = (zoom_lines, zoom_points);
                if read.held != Vec2::ZERO && in_zone {
                    scroll += read.held;
                    zoom /= read.held_zoom;
                    zoom_lines = Vec2::ZERO;
                    zoom_points = Vec2::ZERO;
                }
                let share = Wheel::new(scroll, mods, unit, phase)
                    .source(source)
                    .zoom(zoom)
                    .pinch_zoom(pinch_zoom)
                    .zoom_lines(zoom_lines)
                    .zoom_points(zoom_points)
                    .zoom_fine(zoom_fine)
                    .scroll_fine(scroll_fine)
                    .touch_zoom(touch_zoom)
                    .rotation(frame.rotation)
                    .touch_rotation(touch_rotation)
                    .touch_pan(touch_pan)
                    .touch_fingers(touch_fingers)
                    .at(at);
                let focus = WheelFocus::new(focused).app_field(app_field).by_position(by_position).captured(captured);
                let (previous_owner, held, modal, claimed) = (state.gesture.owner, state.held, state.modal, state.claim);
                let shares = split(&eligible, at, share, focus, state.armed, &mut state.gesture, now);
                // A momentum run resumes its swipe only on the swipe's owner; any split drops the ended swipe.
                if swipe.is_some() && state.gesture.owner != swipe {
                    state.stand_in = None;
                    (state.gathered, state.zoom_gathered, state.moved, state.held) = (Vec2::ZERO, Vec2::ZERO, false, Mods::NONE);
                    state.modal = now - state.modal_last < GESTURE_GAP;
                    state.clear_claim(Claim::default());
                }
                // A running gesture the split hands to another owner starts its claims again: the new owner claimed none.
                if previous_owner.is_some() && state.gesture.owner != previous_owner {
                    state.clear_claim(Claim::default());
                }
                state.held = either(state.held, either(mods, held_mods));
                state.device_ended = None;
                // The device's lines and pages become points of each taker: the notch is the scroll owner's to choose.
                for (split_owner, mut share) in shares {
                    let owner = scroll_owner_inside(&eligible, split_owner, at, share.scroll.y).unwrap_or(split_owner);
                    // The scroll owner inside the gesture's owner that takes its share marks the gesture in its place. A
                    // share with no vertical scroll, such as a device's end, leaves the stand-in as it was.
                    if state.gesture.owner == Some(split_owner) && share.scroll.y != 0.0 {
                        state.stand_in = (owner != split_owner).then_some((split_owner, owner));
                    }
                    if unit == WheelUnit::Line {
                        // The device's own lines, without the user's wheel speed that scaled the scroll: a notch is one
                        // line at any speed. The sum is rounded to a thousandth of a line, so the speed's rounding does
                        // not leave a whole notch just short of its line.
                        share.lines = (share.scroll / read.line_speed * 1000.0).round() / 1000.0;
                    }
                    if let Some(taker) = state.last.iter().find(|taker| taker.owner == owner) {
                        share.scroll = taker.points(share.scroll, unit);
                    }
                    state.gather(owner, &mut share);
                    // The `End` share of a gesture handed to another taker is a share of the gesture that goes on, so
                    // its owner's mark reaches the rest of that gesture.
                    if share.phase == WheelPhase::End && Some(owner) == previous_owner && state.gesture.owner != previous_owner {
                        (share.held, share.modal) = (held, modal);
                        claimed.give(&mut share);
                    }
                    // An `End` or `Cancel` share without motion uses its recipient's stand-in for modal marks.
                    let recipient = state
                        .stand_in
                        .filter(|(taken, _)| {
                            *taken == owner
                                && matches!(share.phase, WheelPhase::End | WheelPhase::Cancel)
                                && share.scroll == Vec2::ZERO
                                && share.zoom == 1.0
                                && share.zoom_lines == Vec2::ZERO
                                && share.touch_zoom == 1.0
                                && share.rotation == 0.0
                                && share.touch_rotation == 0.0
                                && share.touch_pan == Vec2::ZERO
                        })
                        .map_or(owner, |(_, inside)| inside);
                    state.recipients.push((owner, recipient));
                    state.shares.push((owner, share));
                }
                if device_end {
                    let (gathered, zoom_gathered, moved, held, modal, claim) =
                        (state.gathered, state.zoom_gathered, state.moved, state.held, state.modal, state.claim);
                    state.device_ended =
                        state.gesture.owner.map(|owner| Ended { owner, at: now, gathered, zoom_gathered, moved, held, modal, claim });
                }
            }
        }
        // One share per owner per pass: when the new input lands on the owner whose gesture this pass ended, the
        // two are one `Start` share, and the owner ends its last run as the new one begins.
        if let Some(owner) = ended
            && let Some(at) = state.shares.iter().skip(1).position(|(id, _)| *id == owner)
        {
            state.shares.remove(0);
            state.shares[at].1.phase = WheelPhase::Start;
        }
        // A value control that owns the running gesture hears its end without a timer of its own: a pass at the gap.
        // An owed ease pays in the passes that follow.
        state.wake(now)
    });
    if let Some(seconds) = wake {
        repaint::request_after(ctx, viewport, seconds.max(0.0));
    }
}

/// Whether this pass's wheel reaches one of `takers`: a share of it goes to one, or one's ease owes motion it pays in
/// this pass.
pub(crate) fn reaches(ctx: &Context, takers: &[Id]) -> bool {
    !takers.is_empty()
        && PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
            state.shares.iter().any(|(owner, _)| takers.contains(owner))
                || state.eases.iter().any(|(owner, ease)| ease.owes() && takers.contains(owner))
        })
}

/// The number of the gesture `id` owns, open or device-ended within [`GESTURE_GAP`] so that momentum can resume it;
/// `None` when `id` owns neither.
pub(crate) fn owned_gesture(ctx: &Context, id: Id) -> Option<u64> {
    let now = crate::runtime::frame::clock(ctx);
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        let open = state.gesture.owner == Some(id) && state.gesture.last.is_finite();
        let ended = state.device_ended.is_some_and(|ended| ended.owner == id && now - ended.at < GESTURE_GAP);
        (open || ended).then_some(state.serial)
    })
}

/// The number of the last gesture opened.
pub(crate) fn gesture_serial(ctx: &Context) -> u64 {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| state.serial)
}

/// The component's share of this pass's wheel, left in place.
pub(crate) fn peek(ctx: &Context, id: Id) -> Option<Wheel> {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| state.shares.iter().find(|(owner, _)| *owner == id).map(|share| share.1))
}

/// The component's share of this pass's wheel, once.
pub(crate) fn take(ctx: &Context, id: Id) -> Option<Wheel> {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        let at = state.shares.iter().position(|(owner, _)| *owner == id)?;
        Some(state.shares.remove(at).1)
    })
}

/// Drops the wheel input routed to a reset scroll owner in any viewport and releases its gesture.
pub(crate) fn reset_scroll_owner(ctx: &Context, id: Id) {
    PerViewport::<State>::each(ctx, |state| {
        if let Some(room) = state.this_reset_rooms.get(&id).copied() {
            for taker in state.this.iter_mut().filter(|taker| taker.owner == id) {
                taker.room = Some(room);
            }
        }
        state.shares.retain(|(owner, _)| *owner != id);
        state.recipients.retain(|(owner, recipient)| *owner != id && *recipient != id);
        state.eases.remove(&id);
        state.device_ended = state.device_ended.filter(|ended| ended.owner != id);
        state.stand_in = state.stand_in.filter(|(owner, child)| *owner != id && *child != id);
        if state.gesture.owner == Some(id) {
            state.gesture.end(f64::INFINITY);
            state.clear_claim(Claim::default());
        }
    });
}

/// `wheel`, a share `id` took, as whole notches of the value control `id` ([`WheelCarry::carry`]): the part notch an
/// earlier share of the running gesture left carries into it, and the part it leaves waits for the next share. A new
/// gesture starts from no part. Point and page scroll count in the notch `id` registered, else the default notch.
pub(crate) fn carry(ctx: &Context, id: Id, wheel: Wheel) -> Wheel {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        let notch = state.last.iter().find(|taker| taker.owner == id).map_or_else(
            || Vec2::splat(WheelNotch::DEFAULT.points(0.0)),
            |taker| Vec2::new(taker.notch.points(taker.rect.width()), taker.notch.points(taker.rect.height())),
        );
        let serial = state.serial;
        let mut kept = state.carries.remove(&id).filter(|(at, _)| *at == serial).map_or_else(WheelCarry::default, |(_, kept)| kept);
        let out = kept.carry(wheel, notch);
        if !kept.is_empty() {
            state.carries.insert(id, (serial, kept));
        }
        out
    })
}

/// Whether the current pass recorded an empty wheel clip for this owner.
#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) fn position_is_hidden(ctx: &Context, owner: Id) -> bool {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| state.hidden_positions.contains(&owner))
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod clipping_tests {
    use super::{register, take};
    use crate::runtime::env::RootEnv;
    use crate::runtime::focus::{FocusTarget, KeyUse, focused_stop, request};
    use crate::runtime::memory::unique;
    use crate::testing::focus::{Stop, register_stop, widget};
    use crate::testing::{Frames, pointer, trial};
    use craft_behavior::{GESTURE_GAP, Input, WheelTaker};
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Ui, Vec2};
    use std::cell::Cell;

    /// Fixture bounds with room for an inset wheel target inside the focused field.
    const FIELD_SIZE: Vec2 = Vec2::splat(200.0);

    #[trial]
    fn a_continuing_wheel_gesture_reaches_the_clipped_scroll_inside_its_focused_field() {
        let swipe = |dy, phase, source| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, dy),
            phase,
            modifiers: Modifiers::NONE,
            source,
        };
        for momentum in [false, true] {
            let field = unique("field with inner scroll");
            let editor = field.with("editor");
            let cut = Cell::new(false);
            let editor_moved = Cell::new(false);
            let field_rect = Rect::from_min_size(Pos2::ZERO, FIELD_SIZE);
            let editor_rect = field_rect.shrink(20.0);
            let mut show = |ui: &mut Ui| {
                widget(ui, field);
                register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text)));
                let clip = Some(if cut.get() { Rect::NOTHING } else { ui.clip_rect() });
                register(ui.ctx(), WheelTaker::new(field, field_rect).vertical(true).value(true).field(true), clip);
                register(ui.ctx(), WheelTaker::new(editor, editor_rect).vertical(true).scrolls(true), clip);
                if take(ui.ctx(), editor).is_some_and(|share| share.scroll.y < 0.0) {
                    editor_moved.set(true);
                }
            };
            let mut frames = Frames::new();
            frames.root(RootEnv::default().pointer_scoped_field_wheel(true));
            frames.idle(2, &mut show);
            request(&frames.ctx, FocusTarget::Id(field));
            frames.frame(vec![pointer::moved(editor_rect.center())], &mut show);
            assert_eq!(focused_stop(&frames.ctx).map(|(owner, _)| owner), Some(field));
            frames.frame(vec![pointer::trackpad(-10.0)], &mut show);
            assert!(editor_moved.replace(false), "the focused field initially delegates to the visible editor");
            if momentum {
                frames.frame(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)], &mut show);
            }
            cut.set(true);
            frames.frame(vec![], &mut show);
            let source = if momentum { MouseWheelSource::Momentum } else { MouseWheelSource::Trackpad };
            frames.frame(vec![swipe(-10.0, TouchPhase::Move, source)], &mut show);
            assert!(editor_moved.replace(false), "the focused field still delegates to the clipped editor (momentum = {momentum})");

            frames.advance(GESTURE_GAP * 2.0);
            frames.frame(vec![pointer::trackpad(-10.0)], &mut show);
            assert!(!editor_moved.get(), "a new gesture leaves the clipped editor alone");
        }
    }
}
