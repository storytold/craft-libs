//! The wheel service (8.6): takers register their view rects, the begin hook splits the pass's wheel input
//! among them from last pass's registrations, and each taker reads its share once. The device reports lines and
//! pages; the service converts them to points with the notch each taker registered.

use crate::runtime::Clip;
use crate::runtime::egui::input::{self, HeldSpan, WheelSide};
use crate::runtime::egui::{pass, repaint};
use crate::runtime::focus;
use crate::runtime::frame::PerViewport;
use crate::runtime::overlay::Under;
use crate::runtime::pointer::{self, PointerFrame};
use crate::runtime::sampler;
use craft_behavior::nav::WheelCarry;
use craft_behavior::wheel::{split, under_pointer};
use craft_behavior::{
    GESTURE_GAP, MultiTouch, PointerButton, PointerEvent, Wheel, WheelEase, WheelFocus, WheelGesture, WheelNotch, WheelPhase, WheelRoom, WheelSource,
    WheelTaker, WheelUnit,
};
use craft_keymap::Mods;
use egui::{Context, Id, IdMap, Pos2, Rect, Vec2};
use smallvec::SmallVec;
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
    /// For each body registered for the next split whose read runs in another viewport's pass: that viewport, and the
    /// body's taker's index in `this`.
    this_hosted: IdMap<(egui::ViewportId, usize)>,
    /// `this_hosted` as this pass began: the records of the takers this pass's split routes to, with their indices in
    /// `last`.
    last_hosted: IdMap<(egui::ViewportId, usize)>,
    /// The last-pressed gated control while the pointer has stayed inside it since.
    armed: Option<Id>,
    /// Where the pointer was in the last pass, and the value controls it was over.
    pointer: Option<Pos2>,
    over_values: SmallVec<[Id; 2]>,
    /// The value controls that came under the pointer while it stood still (`note_brought`). Until it moves or presses,
    /// they begin a gesture only while focused or armed.
    brought: SmallVec<[Id; 2]>,
    shares: Vec<(Id, Wheel)>,
    /// Shares left untaken when a discard repeated the pass, kept with their readers until the viewport's next frame.
    handed: Vec<(Id, Wheel, egui::ViewportId)>,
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
    /// `last_share` of each gesture that ended later in the pass, until the same owner's next share goes on with it: one
    /// for each owner.
    left_shares: SmallVec<[(Id, ClaimToken, Vec2, Vec2); 1]>,
    /// This pass's claim of the last share, with the motion it spent; it joins `claim` when the next share gathers.
    pending: Option<(Vec2, Vec2, Vec2)>,
    /// Each registered owner remains here until it reads the cancellation of its claimed motion.
    cancellations: IdMap<()>,
    /// The last gesture the device ended, which a momentum run of the same owner within `GESTURE_GAP` resumes.
    device_ended: Option<Ended>,
    /// Whether a held press took the running gesture's last motion, so the press's release can end the gesture
    /// (`let_go`).
    by_press: bool,
    /// The ends value controls hear in the next pass, their shares of the last one being motion: at most one each.
    late_ends: SmallVec<[LateEnd; 1]>,
    /// The wheel ease each owner holds.
    eases: egui::IdMap<WheelEase>,
    /// The part notch each value control's wheel turn left (`carry`), with the gesture it belongs to.
    carries: IdMap<(u64, WheelCarry)>,
    /// The notches of the value controls whose turn ended in this pass ahead of another one: at most one each.
    counted: SmallVec<[Counted; 1]>,
    /// The notches value controls read in the next pass, after those of the last one (`carry`): at most one each.
    waiting: SmallVec<[Waiting; 1]>,
    /// Counts the gestures opened; a momentum run that resumes a device-ended swipe keeps the swipe's number.
    serial: u64,
    /// The gesture of each owner's last share of the pass, by number: a later turn of the pass can open another one.
    serials: SmallVec<[(Id, u64); 2]>,
    /// The gesture, by number, of the notches each value control read in this pass (`carry`): one that ended in the pass
    /// can come before the one of its last share.
    notched: SmallVec<[(Id, u64); 1]>,
    /// The gestures, by number, that began on a value control with less than a notch in a pass whose share has notches of
    /// the gesture before: the first notches of each start it (`carry`).
    late_starts: SmallVec<[(Id, u64); 1]>,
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
            this_hosted: IdMap::default(),
            last_hosted: IdMap::default(),
            armed: None,
            pointer: None,
            over_values: SmallVec::new(),
            brought: SmallVec::new(),
            shares: Vec::new(),
            handed: Vec::new(),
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
            left_shares: SmallVec::new(),
            pending: None,
            cancellations: IdMap::default(),
            device_ended: None,
            by_press: false,
            late_ends: SmallVec::new(),
            eases: IdMap::default(),
            carries: IdMap::default(),
            counted: SmallVec::new(),
            waiting: SmallVec::new(),
            serial: 0,
            serials: SmallVec::new(),
            notched: SmallVec::new(),
            late_starts: SmallVec::new(),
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

/// The end of a value control's gesture that waits for the next pass, because the control's share of this one moves it.
#[derive(Clone, Copy)]
struct LateEnd {
    owner: Id,
    share: Wheel,
    /// The claims made before this pass.
    claim: Claim,
    /// The share of this pass whose claim the end carries too.
    token: Option<ClaimToken>,
}

/// The turns of a value control in a pass whose share joins the end of one and the start of the next, counted apart: a
/// part notch does not carry from one to the next (`carry`).
struct Counted {
    owner: Id,
    /// The whole notches of the turns that ended, in order.
    steps: Steps,
    /// The share of the turn after them; `None` while no input followed the notches an earlier pass left waiting.
    running: Option<Wheel>,
    /// The part notch that turn goes on from, with its gesture, when it began in an earlier pass.
    part: Option<(u64, WheelCarry)>,
}

/// Whole notches of a value control that one share can carry: a control reads one axis of a share under one set of
/// modifiers.
#[derive(Clone, Copy)]
struct Step {
    notches: Vec2,
    mods: Mods,
    /// `Start` when some of them are the first of a gesture.
    phase: WheelPhase,
    /// The gesture of the last of them, by number.
    gesture: u64,
    /// The gesture of the first of them, by number, with its notches.
    first: (u64, Vec2),
}

type Steps = SmallVec<[Step; 2]>;

/// The steps of a value control that its share of the pass had no room for.
struct Waiting {
    owner: Id,
    steps: Steps,
    /// The metadata of the share before them.
    share: Wheel,
    /// The gesture of that share, by number.
    serial: u64,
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
    /// The claims `share` carries.
    const fn of(share: &Wheel) -> Self {
        Claim { claimed: share.claimed, gathered: share.claimed_gathered, zoom_gathered: share.claimed_zoom_gathered, spent: share.claimed_spent }
    }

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
    PerViewport::<State>::with(ctx, running.viewport, |state| state.token_of(id))
}

/// Claims for `id` this pass's share of the wheel gesture it owns, and records `spent`, the part of the claimed motion
/// it used up, in its own unit, returning whether the claim succeeded. The shares that follow in the gesture carry
/// `claimed` and the claimed motion (`Wheel::claimed_gathered`, `claimed_zoom_gathered` and `claimed_spent`); a share
/// the owner does not claim is not counted in them. A second claim in the same pass replaces the first, so a body
/// that runs twice claims once. A share of a gesture that ended later in the pass can be claimed too. Without a share
/// for `id` in the running pass, or if `id` does not own the gesture, it returns `false` without changing the claims.
/// `token` must identify the share being claimed.
pub fn claim(ctx: &Context, id: Id, token: ClaimToken, spent: Vec2) -> bool {
    if !spent.is_finite() {
        return false;
    }
    let Some(running) = crate::runtime::frame::running(ctx) else { return false };
    PerViewport::<State>::with(ctx, running.viewport, |state| {
        // An end that waits for the next pass carries the claim of the share before it.
        let share = state.last_share.iter().chain(&state.left_shares).copied().find(|(owner, shared, ..)| *owner == id && *shared == token);
        if let Some((_, _, scroll, zoom_lines)) = share
            && let Some(late) = state.late_ends.iter_mut().find(|late| late.token == Some(token))
        {
            late.claim.with(scroll, zoom_lines, spent).give(&mut late.share);
        }
        // Of a gesture that ended later in the pass, no other share follows that could carry the claim.
        if state.left_shares.iter().any(|(owner, left, ..)| *owner == id && *left == token) {
            state.cancellations.insert(id, ());
            state.eases.remove(&id);
            return true;
        }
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
        self.late_starts.retain(|(id, _)| last.iter().any(|taker| taker.owner == *id));
        let open = self.gesture.last.is_finite();
        let ended = self.gesture.end(if pressed { f64::INFINITY } else { now });
        if open && !self.gesture.last.is_finite() {
            // An owner that has yet to read its share of the pass still adds its part notch to it.
            let serials = &self.serials;
            self.carries.retain(|id, _| serials.iter().any(|(owner, _)| owner == id));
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
        if let Some(ended) = swipe {
            // The swipe ended earlier in the pass goes on: its share and the run's are one to claim.
            self.last_share = self.take_left(ended.owner);
        } else {
            // A mark from a share of the gesture before does not reach the one that begins.
            self.recipients.clear();
        }
        swipe.map(|ended| ended.owner)
    }

    /// Starts the running gesture's claims at `claim`, with no claim pending. A share the pass already gave of the
    /// gesture before stays its owner's to claim.
    fn clear_claim(&mut self, claim: Claim) {
        self.claim = claim;
        self.left_shares.extend(self.last_share.take());
        self.pending = None;
    }

    /// Takes the share of a gesture of `owner` that ended earlier in the pass.
    fn take_left(&mut self, owner: Id) -> Option<(Id, ClaimToken, Vec2, Vec2)> {
        let at = self.left_shares.iter().position(|(left, ..)| *left == owner)?;
        Some(self.left_shares.remove(at))
    }

    /// Notes `mods` as held during the running gesture. A key tapped between the gesture's wheel events counts as held for
    /// the rest of it, and one tapped between a swipe's device end and its momentum run for the run that resumes it.
    fn note_held(&mut self, mods: Mods, now: f64) {
        if self.gesture.runs(now) {
            self.held = either(self.held, mods);
        } else if let Some(swipe) = self.device_ended.as_mut().filter(|swipe| now - swipe.at < GESTURE_GAP) {
            swipe.held = either(swipe.held, mods);
        }
    }

    /// The token of this pass's share of a gesture `id` owns or owned.
    fn token_of(&self, id: Id) -> Option<ClaimToken> {
        self.last_share.iter().chain(&self.left_shares).find(|(owner, ..)| *owner == id).map(|share| share.1)
    }

    /// Whether `owner` registered a taker for this pass's split or for the next one.
    fn registers(&self, owner: Id) -> bool {
        self.last.iter().chain(&self.this).any(|taker| taker.owner == owner)
    }

    /// Whether the registration of `owner` for this pass's split names `reader` as the viewport that runs its read.
    fn reads_in(&self, owner: Id, reader: egui::ViewportId) -> bool {
        self.last_hosted.get(&owner).is_some_and(|&(hosted, _)| hosted == reader)
    }

    fn share_index(&self, list: ShareList, id: Id, reader: egui::ViewportId) -> Option<usize> {
        match list {
            ShareList::Pass => self.shares.iter().position(|&(owner, _)| owner == id),
            ShareList::Handed => self.handed.iter().position(|&(owner, _, saved)| owner == id && saved == reader),
        }
    }

    /// Adds this pass's claim, if any, to the running gesture's claims.
    fn settle_claim(&mut self) {
        if let Some((scroll, zoom_lines, spent)) = self.pending.take() {
            self.claim = self.claim.with(scroll, zoom_lines, spent);
        }
        self.last_share = None;
        self.left_shares.clear();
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
                && let Some(left) = self.take_left(owner)
            {
                // The gesture begins in a share with the motion of one that ended earlier in the pass, so it gathers both.
                let (_, _, scroll, zoom_lines) = left;
                self.last_share = Some(left);
                self.gathered += scroll;
                self.zoom_gathered += zoom_lines;
            }
            if let Some((_, _, scroll, zoom_lines)) = self.last_share.as_mut().filter(|(shared, ..)| *shared == owner) {
                // The share of the pass's second turn is one with the first's, and so is the claim of both.
                *scroll += share.scroll;
                *zoom_lines += share.zoom_lines;
            } else if self.last_share.is_none()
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

    /// Notes the value controls that the last pass's layout moved under a pointer that stood still, `at` in this pass
    /// (`brought`): a scroll of the panel around a control must not hand it the next turn. `before` holds the takers of
    /// the pass before the last one. A control that a scroll moves while the pointer stays over it counts too; one that
    /// its own steps move does not, and neither does one that shows for the first time where nothing scrolled (a dialog
    /// that opens under the pointer, or a control that shows while the wheel steps another value control or moves a canvas).
    fn note_brought(&mut self, at: Option<Pos2>, events: &[PointerEvent], before: &[WheelTaker<Id>], hidden: &egui::IdSet) {
        let acted = at != self.pointer
            || events.iter().any(|event| match event {
                PointerEvent::Moved { at, .. } => Some(*at) != self.pointer,
                PointerEvent::Pressed { .. } | PointerEvent::Gone => true,
                _ => false,
            });
        self.pointer = at;
        let over: SmallVec<[(Id, Rect); 2]> = self
            .last
            .iter()
            .filter(|taker| taker.value && !hidden.contains(&taker.owner) && at.is_some_and(|at| taker.rect.contains(at)))
            .map(|taker| (taker.owner, taker.rect))
            .collect();
        if acted {
            self.brought.clear();
        } else {
            let last = &self.last;
            // Whether a scroll region under the pointer takes the running gesture, or moved without the wheel (Page Down, a
            // glide to a row). A region whose content now fits registers no more, so the pass before says which took it.
            let scrolled = || {
                before.iter().filter(|old| old.scrolls && at.is_some_and(|at| old.rect.contains(at))).any(|old| {
                    self.gesture.owner == Some(old.owner)
                        || last.iter().find(|taker| taker.owner == old.owner).is_some_and(|taker| offset_moved(old.room, taker.room))
                })
            };
            self.brought.retain(|id| over.iter().any(|(owner, _)| *owner == *id));
            for &(owner, rect) in &over {
                if self.gesture.owner == Some(owner) || self.brought.contains(&owner) {
                    continue;
                }
                let old = before.iter().find(|taker| taker.owner == owner).map(|taker| taker.rect);
                let entered = old.is_some() && !self.over_values.contains(&owner);
                if entered || (old != Some(rect) && scrolled()) {
                    self.brought.push(owner);
                }
            }
        }
        self.over_values = over.into_iter().map(|(owner, _)| owner).collect();
    }

    /// What the split takes of `turn` while the gesture of `latched` runs: the takers it may go to, its share of the
    /// wheel and the focus it is split by.
    fn offer(&self, turn: &Turn, over: &Over, hidden: &egui::IdSet, latched: Latched) -> (Vec<WheelTaker<Id>>, Wheel, WheelFocus<Id>) {
        let (at, focused) = (over.at, over.focused);
        // Clipping stops new pointer-scoped field gestures. A continuing gesture keeps its field route while the pointer
        // stays inside the field's bounds, including momentum just after a device end.
        let outside_field = over.field_by_pointer
            && self
                .last
                .iter()
                .find(|taker| taker.field && Some(taker.owner) == focused)
                .is_some_and(|taker| !taker.rect.contains(at) || (hidden.contains(&taker.owner) && latched.continuing != Some(taker.owner)));
        let by_position = over.by_position || outside_field;
        // A point over a modal admits its own wheel takers, not a canvas below the modal.
        // A point over a layer admits the takers of that layer, not those of a floating panel or the canvas below it. The
        // captured press's owner, the focused field and the owner of the running gesture keep the wheel wherever the
        // pointer is, as the split has it.
        let layer_of = |taker: &WheelTaker<Id>| self.last_layers.get(&taker.owner).copied().flatten();
        let eligible: Vec<_> = self
            .last
            .iter()
            .copied()
            .filter(|taker| over.modal_family.as_ref().is_none_or(|family| layer_of(taker).is_some_and(|layer| family.contains(&layer))))
            .filter(|taker| {
                over.under.as_ref().is_none_or(|under| {
                    under.holds(layer_of(taker))
                        || turn.captured == Some(taker.owner)
                        || latched.running == Some(taker.owner)
                        || (taker.field && focused == Some(taker.owner))
                })
            })
            .filter_map(|taker| taker.for_mods(turn.read.mods))
            .map(|mut taker| {
                if hidden.contains(&taker.owner) && latched.continuing != Some(taker.owner) && latched.scroll != Some(taker.owner) {
                    taker.rect = Rect::NOTHING;
                }
                if self.brought.contains(&taker.owner) && latched.continuing != Some(taker.owner) {
                    taker.gated = true;
                }
                taker
            })
            .collect();
        // An open sideways zone under the pointer (a timeline) gives the wheel under the zoom modifier its own meaning:
        // that wheel scrolls, and the split routes it by its modifiers (`SidewaysWheel::Command`). The zoom keeps only
        // the turn's pinch, which `zoom_and_rotation` multiplied in the same order.
        // A held press whose owner takes no wheel leaves it to the running gesture, as in the split.
        let takes_wheel = |owner: &Id| eligible.iter().any(|taker| taker.owner == *owner && (taker.horizontal || taker.vertical || taker.zoom));
        let in_zone = under_pointer(&eligible, at, turn.captured.filter(takes_wheel).or(latched.running))
            .into_iter()
            .any(|taker| taker.sideways.is_some() && (!taker.gated || focused == Some(taker.owner) || self.armed == Some(taker.owner)));
        let mut share = turn.share.at(at);
        // The zoom's wheel lines go with it: in the zone that wheel scrolls.
        if turn.read.held != Vec2::ZERO && in_zone {
            share.scroll += turn.read.held;
            share.zoom /= turn.read.held_zoom;
            share.zoom_lines = Vec2::ZERO;
            share.zoom_points = Vec2::ZERO;
        }
        (eligible, share, WheelFocus::new(focused).app_field(over.app_field).by_position(by_position).captured(turn.captured))
    }

    /// Ends the running gesture of a press that no longer holds the wheel when its owner does not take `turn` by
    /// position: the motion after a release begins a gesture of its own where the pointer is. The owner's eases run on,
    /// and a device's end without motion still reaches the owner, whose glide starts from it. A value control keeps its
    /// gesture while the pointer is over it, and hears its end here once the pointer is off it; `first` is as in `route`.
    fn let_go(&mut self, turn: &Turn, over: &Over, hidden: &egui::IdSet, first: usize) {
        let released = self.by_press && self.gesture.runs(over.now);
        let Some(owner) = self.gesture.owner.filter(|owner| released && turn.captured != Some(*owner)) else { return };
        let value = self.last.iter().find(|taker| taker.owner == owner && taker.value).map(|taker| taker.rect);
        if value.is_some_and(|rect| rect.contains(over.at)) {
            return;
        }
        let (mut takers, share, focus) = self.offer(turn, over, hidden, Latched::default());
        // A view scrolled to its end keeps its running gesture, so the turn does not go on in the view around it.
        for taker in takers.iter_mut().filter(|taker| taker.owner == owner) {
            taker.room = None;
        }
        let mut fresh = WheelGesture::default();
        split(&takers, over.at, share, focus, self.armed, &mut fresh, over.now);
        if fresh.owner != Some(owner) {
            // The end carries the metadata of the gesture it ends.
            let mut end = Wheel::new(Vec2::ZERO, turn.read.mods, WheelUnit::Point, WheelPhase::End);
            (end.held, end.modal) = (self.held, self.modal);
            self.claim.give(&mut end);
            self.close_gesture(false, f64::INFINITY);
            if value.is_some() {
                self.give(owner, end, first);
            }
        }
    }

    /// Splits `turn` among last pass's takers and gives each its share. The pass's shares from `first` on are those of
    /// its turns, and one owner's shares of two turns are one.
    fn route(&mut self, turn: &Turn, over: &Over, hidden: &egui::IdSet, first: usize) {
        let (at, now) = (over.at, over.now);
        let (unit, mods, source) = (turn.read.unit, turn.read.mods, turn.read.source);
        // A device's end reaches the gesture's owner even when it moves nothing.
        let moves = !still(&turn.share);
        if !moves && !turn.device_end {
            return;
        }
        if moves {
            self.let_go(turn, over, hidden, first);
        }
        let running = self.gesture.runs(now);
        let running_owner = self.gesture.owner.filter(|_| running);
        let held_mods = if running { turn.passed } else { turn.held };
        let swipe = self.open_gesture(source, now);
        let continuing = running_owner.or(swipe);
        // A focused field can delegate vertical motion to the scroll target inside it.
        let scroll = self.stand_in.filter(|(owner, _)| Some(*owner) == continuing).map(|(_, scroll)| scroll);
        let (eligible, share, focus) = self.offer(turn, over, hidden, Latched { running: running_owner, continuing, scroll });
        let (previous_owner, held, modal, claimed) = (self.gesture.owner, self.held, self.modal, self.claim);
        let shares = split(&eligible, at, share, focus, self.armed, &mut self.gesture, now);
        self.by_press = turn.captured.is_some() && self.gesture.owner == turn.captured;
        // A momentum run resumes its swipe only on the swipe's owner; any split drops the ended swipe.
        if swipe.is_some() && self.gesture.owner != swipe {
            self.stand_in = None;
            (self.gathered, self.zoom_gathered, self.moved, self.held) = (Vec2::ZERO, Vec2::ZERO, false, Mods::NONE);
            self.modal = now - self.modal_last < GESTURE_GAP;
            self.clear_claim(Claim::default());
            self.recipients.clear();
        }
        // A running gesture the split hands to another owner starts its claims again: the new owner claimed none.
        if previous_owner.is_some() && self.gesture.owner != previous_owner {
            self.clear_claim(Claim::default());
        }
        self.held = either(self.held, either(mods, held_mods));
        self.device_ended = None;
        // The device's lines and pages become points of each taker: the notch is the scroll owner's to choose.
        for (split_owner, mut share) in shares {
            let owner = scroll_owner_inside(&eligible, split_owner, at, share.scroll.y).unwrap_or(split_owner);
            // The scroll owner inside the gesture's owner that takes its share marks the gesture in its place. A share
            // with no vertical scroll, such as a device's end, leaves the stand-in as it was.
            if self.gesture.owner == Some(split_owner) && share.scroll.y != 0.0 {
                self.stand_in = (owner != split_owner).then_some((split_owner, owner));
            }
            if unit == WheelUnit::Line {
                // The device's own lines, without the user's wheel speed that scaled the scroll: a notch is one line at
                // any speed. The sum is rounded to a thousandth of a line, so the speed's rounding does not leave a
                // whole notch just short of its line.
                share.lines = (share.scroll / turn.read.line_speed * 1000.0).round() / 1000.0;
            }
            if let Some(taker) = self.last.iter().find(|taker| taker.owner == owner) {
                share.scroll = taker.points(share.scroll, unit);
            }
            self.gather(owner, &mut share);
            // The `End` share of a gesture handed to another taker is a share of the gesture that goes on, so its owner's
            // mark reaches the rest of that gesture.
            let left = share.phase == WheelPhase::End && Some(owner) == previous_owner && self.gesture.owner != previous_owner;
            if left {
                (share.held, share.modal) = (held, modal);
                claimed.give(&mut share);
            }
            self.give(owner, share, first);
        }
        if turn.device_end {
            let (gathered, zoom_gathered, moved, held, modal, claim) =
                (self.gathered, self.zoom_gathered, self.moved, self.held, self.modal, self.claim);
            self.device_ended = self.gesture.owner.map(|owner| Ended { owner, at: now, gathered, zoom_gathered, moved, held, modal, claim });
        }
    }

    /// Hands `owner` its `share` of a turn. With a share of an earlier turn of the pass (one of those from `first` on) the
    /// two are one. A value control reads no motion in an `End` share, so an end that comes with motion waits for the next
    /// pass, unless the control's next gesture begins in this one.
    fn give(&mut self, owner: Id, mut share: Wheel, first: usize) {
        let serial = self.serials.iter().find(|(id, _)| *id == owner).map(|(_, serial)| *serial);
        self.serials.retain(|(id, _)| *id != owner);
        self.serials.push((owner, self.serial));
        // An `End` or `Cancel` share without motion uses its recipient's stand-in for modal marks.
        let recipient = self
            .stand_in
            .filter(|(taken, _)| *taken == owner && matches!(share.phase, WheelPhase::End | WheelPhase::Cancel) && still(&share))
            .map_or(owner, |(_, inside)| inside);
        let (owns, notch) = (self.gesture.owner == Some(owner), self.notch(owner));
        let value = self.last.iter().any(|taker| taker.owner == owner && taker.value);
        let earlier = self.shares[first..].iter().position(|(id, _)| *id == owner).map(|at| first + at);
        // The motion of two turns can cancel in their share and still step the control by the notches of each.
        let moved = earlier.is_some_and(|at| !still(&self.shares[at].1)) || self.counted.iter().any(|counted| counted.owner == owner);
        let ended_before = self.late_ends.iter().position(|late| late.owner == owner).map(|at| self.late_ends.remove(at)).is_some();
        if value && matches!(share.phase, WheelPhase::End | WheelPhase::Cancel) && (moved || !still(&share)) {
            let late = LateEnd { owner, share: motionless(&share), claim: Claim::of(&share), token: self.token_of(owner) };
            self.late_ends.push(late);
            if still(&share) {
                return;
            }
            share.phase = WheelPhase::Move;
        }
        if ended_before && share.phase == WheelPhase::Move {
            share.phase = WheelPhase::Start;
        }
        if let Some(at) = earlier {
            let first = self.shares[at].1;
            if value {
                self.count_turns(owner, first, share, ended_before, serial);
            }
            let mut joined = join(first, share, owns, notch, value);
            // The gesture gathers, and a claim of the share counts, the motion as the owner reads it.
            let read = joined.scroll - (share.scroll + first.scroll);
            if owns && read != Vec2::ZERO {
                self.gathered += read;
                joined.gathered += read;
                if let Some((_, _, scroll, _)) = self.last_share.as_mut().filter(|(shared, ..)| *shared == owner) {
                    *scroll += read;
                }
            }
            // The end that waits gathered what the share before it did.
            if let Some(late) = self.late_ends.iter_mut().find(|late| late.owner == owner) {
                (late.share.gathered, late.share.zoom_gathered) = (joined.gathered, joined.zoom_gathered);
            }
            self.shares[at].1 = joined;
        } else {
            self.shares.push((owner, share));
        }
        self.recipients.push((owner, recipient));
    }

    /// Counts the turns of the value control `owner` apart, as its share `so_far` takes in `next`, when one of them
    /// `ended` before `next`. The turn the share began with goes on from the part notch an earlier pass left of
    /// its gesture, number `serial`.
    fn count_turns(&mut self, owner: Id, so_far: Wheel, next: Wheel, ended: bool, serial: Option<u64>) {
        let notch = self.notch(owner);
        let gesture = serial.unwrap_or(self.serial);
        match self.counted.iter_mut().find(|counted| counted.owner == owner) {
            Some(counted) if ended => {
                let mut part = part_of(counted.part.take(), serial);
                if let Some(running) = counted.running {
                    add_step(&mut counted.steps, whole_notches(&mut part, running, notch), &running, gesture);
                }
                counted.running = Some(next);
            }
            Some(counted) => counted.running = Some(counted.running.map_or(next, |running| join(running, next, true, notch, true))),
            None if ended => {
                let mut part = part_of(self.carries.remove(&owner), serial);
                let mut steps = Steps::new();
                add_step(&mut steps, whole_notches(&mut part, so_far, notch), &so_far, gesture);
                self.counted.push(Counted { owner, steps, running: Some(next), part: None });
            }
            None => {}
        }
    }

    /// Gives a value control the first of the steps that waited for this pass. What this pass turns for it counts after
    /// them.
    fn give_waiting(&mut self, waiting: Waiting) {
        let Waiting { owner, steps, mut share, serial } = waiting;
        let Some(step) = steps.first() else { return };
        (share.lines, share.scroll) = (step.notches, step.notches * self.notch(owner));
        (share.mods, share.phase) = (step.mods, step.phase);
        let part = self.carries.remove(&owner);
        self.serials.push((owner, serial));
        self.counted.push(Counted { owner, steps, running: None, part });
        self.shares.push((owner, share));
    }

    /// The notch `id` registered last pass, in points on each axis, else the default notch.
    fn notch(&self, id: Id) -> Vec2 {
        self.last.iter().find(|taker| taker.owner == id).map_or_else(
            || Vec2::splat(WheelNotch::DEFAULT.points(0.0)),
            |taker| Vec2::new(taker.notch.points(taker.rect.width()), taker.notch.points(taker.rect.height())),
        )
    }

    /// The seconds until the pass the service needs next: a value control's gesture end at the gap, or the next
    /// frame while an ease owes motion or an end waits.
    fn wake(&self, now: f64) -> Option<f64> {
        if !self.late_ends.is_empty() {
            return Some(0.0);
        }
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
    register_in(ctx, taker, crate::runtime::overlay::drawing_parent(ctx), None, None, clip.map(Clip::new));
}

/// Whether a scroll region's offset changed between two passes that left it the rooms `old` and `new`. Content that grows
/// or shrinks changes the room past the offset alone: the negative room on y, and one of the two on x, by the flow.
fn offset_moved(old: Option<WheelRoom>, new: Option<WheelRoom>) -> bool {
    let (Some(old), Some(new)) = (old, new) else { return false };
    old.positive.y != new.positive.y || (old.positive.x != new.positive.x && old.negative.x != new.negative.x)
}

/// Registers a scroll body and the wheel room available at its reset offset. `reader` is the viewport whose pass ran
/// the body's read, when it ran one.
pub(crate) fn register_scroll_body(ctx: &Context, taker: WheelTaker<Id>, reset_room: WheelRoom, reader: Option<egui::ViewportId>, clip: Rect) {
    register_in(ctx, taker, crate::runtime::overlay::drawing_parent(ctx), Some(reset_room), reader, Some(Clip::new(clip)));
}

/// [`register`] for a taker drawn in the layer `layer`. A memoized view's replay registers its takers in the layers its
/// run drew them in: an overlay it shows (a menu's submenu) is not the layer drawing while it replays, and a taker of
/// the window's base there would hold no wheel over the overlay.
/// `reader` names the viewport whose pass ran the body's wheel read, if it ran one.
fn register_in(
    ctx: &Context,
    taker: WheelTaker<Id>,
    layer: Option<Id>,
    reset_room: Option<WheelRoom>,
    reader: Option<egui::ViewportId>,
    clip: Option<Clip>,
) {
    if crate::runtime::overlay::drawing_exiting(ctx) {
        return;
    }
    // Replay maps the clip as well as the hit rect. An empty clip removes the positional target
    // while keeping the taker available for focus and continuing gestures.
    crate::runtime::replay::journal(
        ctx,
        || (taker, layer, reset_room, reader, clip),
        |ctx, &(taker, layer, reset_room, reader, clip)| register_in(ctx, taker, layer, reset_room, reader, clip),
    );
    crate::runtime::replay::note_taker(ctx, taker.owner);
    let viewport = pass::current_viewport(ctx);
    PerViewport::<State>::with(ctx, viewport, |state| {
        state.this_layers.insert(taker.owner, layer);
        if let Some(room) = reset_room {
            state.this_reset_rooms.insert(taker.owner, room);
        }
        if clip.is_some_and(|clip| !clip.rect().is_positive()) {
            state.hidden_positions.insert(taker.owner);
        }
        if let Some(reader) = reader.filter(|&reader| reader != viewport) {
            state.this_hosted.insert(taker.owner, (reader, state.this.len()));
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

/// The wheel, pinch, rotation and touch input of a pass that is split at once: all of it, or what came on one side of
/// the release that ends a held press, divided at each device's end that more input follows.
struct Turn {
    /// The side of the release it came on, or the whole pass.
    side: WheelSide,
    /// Its events: all of its side's, or those of one turn of it.
    span: WheelSide,
    /// The component whose held press takes it, wherever the pointer is.
    captured: Option<Id>,
    read: input::WheelRead,
    /// What it moves, as the device reports it.
    share: Wheel,
    /// Its last wheel event ended the device's gesture.
    device_end: bool,
    /// The modifiers held at any point from its first wheel event to its span's end: those of a gesture it begins.
    held: Mods,
    /// The modifiers held at any point of its span: those of a gesture it goes on with.
    passed: Mods,
}

/// What every turn of a pass is split by: the pointer, the focus and the layers under the pointer.
struct Over {
    at: Pos2,
    now: f64,
    focused: Option<Id>,
    field_by_pointer: bool,
    by_position: bool,
    app_field: bool,
    modal_family: Option<SmallVec<[Id; 4]>>,
    under: Option<Under>,
}

/// The owners a running gesture keeps: its own, the one a momentum run goes on with, and the scroll owner inside it.
#[derive(Clone, Copy, Default)]
struct Latched {
    running: Option<Id>,
    continuing: Option<Id>,
    scroll: Option<Id>,
}

/// Whether `share` moves nothing: a device's end alone.
fn still(share: &Wheel) -> bool {
    share.scroll == Vec2::ZERO
        && share.zoom == 1.0
        && share.zoom_lines == Vec2::ZERO
        && !share.zoom_fine
        && share.touch_zoom == 1.0
        && share.rotation == 0.0
        && share.touch_rotation == 0.0
        && share.touch_pan == Vec2::ZERO
}

/// The end in `share` without its motion, with the gesture's metadata.
fn motionless(share: &Wheel) -> Wheel {
    let mut end = Wheel::new(Vec2::ZERO, share.mods, share.unit, share.phase).source(share.source);
    (end.at, end.gathered, end.zoom_gathered) = (share.at, share.gathered, share.zoom_gathered);
    (end.moved, end.held, end.modal) = (share.moved, share.held, share.modal);
    Claim::of(share).give(&mut end);
    end
}

/// The pass's turns. A held press takes what came before its release, wherever the pointer is; what came after goes by
/// position, as in the passes after. A drag-and-drop session wheels what it is carried over, not the component its press
/// began on. A device's end closes its turn, so it still ends the swipe when other input follows it.
fn turns(ctx: &Context, frame: &PointerFrame) -> SmallVec<[Turn; 3]> {
    let turn = |side, span, captured, touch: Option<MultiTouch>| {
        let wheel_in = input::wheel_read_on(ctx, span, 1.0, 1.0);
        // A pinch or a rotation carries no modifiers: those held as it came are its own. They are the ones its side ends
        // with, unless they changed after it.
        let release = frame.releases.iter().find(|release| side == WheelSide::BeforeRelease && release.button == PointerButton::Primary);
        let mods = match input::mods_at_last_step(ctx, span) {
            Some(mods) => either(mods, crate::runtime::frame::latched(ctx)),
            None => release.map_or(frame.mods, |release| release.mods),
        };
        let read = wheel_in.unwrap_or(input::WheelRead {
            scroll: Vec2::ZERO,
            line_speed: 1.0,
            unit: WheelUnit::Point,
            phase: WheelPhase::Move,
            mods,
            source: WheelSource::Unknown,
            held: Vec2::ZERO,
            held_zoom: 1.0,
        });
        // The turn's own pinch steps and zoom-modifier wheel deltas; the fingers' factor is `touch_zoom` alone.
        let (zoom, rotation) = input::zoom_and_rotation(ctx, span);
        let (zoom_lines, zoom_points, zoom_fine, scroll_fine) = input::zoom_wheel_lines(ctx, span);
        let (touch_zoom, touch_rotation, touch_pan, touch_fingers) =
            touch.map_or((1.0, 0.0, Vec2::ZERO, 0), |touch| (touch.zoom, touch.rotation, touch.translation, touch.fingers));
        let share = Wheel::new(read.scroll, read.mods, read.unit, read.phase)
            .source(read.source)
            .zoom(zoom)
            // Explicit pinch provenance: `zoom` also contains the modifier wheel's exponential factor.
            .pinch_zoom(input::pinch_steps(ctx, span).1)
            .zoom_lines(zoom_lines)
            .zoom_points(zoom_points)
            .zoom_fine(zoom_fine)
            .scroll_fine(scroll_fine)
            .touch_zoom(touch_zoom)
            .rotation(rotation)
            .touch_rotation(touch_rotation)
            .touch_pan(touch_pan)
            .touch_fingers(touch_fingers)
            .touch_center(touch.map(|touch| touch.center));
        let device_end = wheel_in.is_some() && matches!(read.phase, WheelPhase::End | WheelPhase::Cancel);
        let held = input::pass_held_mods(ctx, HeldSpan::FromWheel(span));
        Turn { side, span, captured, read, share, device_end, held, passed: input::pass_held_mods(ctx, HeldSpan::Pass(span)) }
    };
    let captured = pointer::primary_press_owner(ctx).filter(|_| !crate::runtime::drag::running(ctx));
    let mut turns: SmallVec<[Turn; 3]> = SmallVec::new();
    let mut add = |side, captured, touch: Option<MultiTouch>| {
        let spans = input::turn_spans(ctx, side);
        // The fingers' motion is not divided: the side's last turn has it.
        let last = spans.len() - 1;
        turns.extend(spans.into_iter().enumerate().map(|(at, span)| turn(side, span, captured, touch.filter(|_| at == last))));
    };
    match captured.and_then(|_| input::wheel_around_release(ctx)) {
        Some((true, after)) => {
            // The fingers' motion is the whole pass's: the press, held as they moved, keeps it.
            add(WheelSide::BeforeRelease, captured, frame.multi_touch);
            if after {
                add(WheelSide::AfterRelease, None, None);
            }
        }
        Some((false, true)) => add(WheelSide::AfterRelease, None, frame.multi_touch),
        Some((false, false)) => add(WheelSide::Whole, None, frame.multi_touch),
        None => add(WheelSide::Whole, captured, frame.multi_touch),
    }
    turns
}

/// The whole notches `share` makes with the part in `kept`, on the axis a value control reads, by the direction of its
/// scroll. `kept` keeps the part left over.
fn whole_notches(kept: &mut WheelCarry, share: Wheel, notch: Vec2) -> Vec2 {
    let turned = kept.carry(share, notch);
    let axis = usize::from(share.scroll.y != 0.0);
    let mut notches = Vec2::ZERO;
    if turned.scroll[axis] != 0.0 && turned.scroll[axis].is_finite() && turned.lines[axis].is_finite() {
        notches[axis] = turned.lines[axis];
    }
    notches
}

/// The part notch in `kept` when it is of the gesture number `serial`, else none.
fn part_of(kept: Option<(u64, WheelCarry)>, serial: Option<u64>) -> WheelCarry {
    kept.filter(|(at, _)| Some(*at) == serial).map_or_else(WheelCarry::default, |(_, part)| part)
}

/// Adds the whole `notches` that `turn` made to `steps`: to the last one when it goes the same way under the same
/// modifiers, else as a step of their own. Notches that go back do not cancel the ones before them: at a limit of the
/// control only the later ones move it. A step with notches of a new gesture starts it, as the share of two turns does.
/// `gesture` is the number of the turn's gesture.
fn add_step(steps: &mut Steps, notches: Vec2, turn: &Wheel, gesture: u64) {
    if notches == Vec2::ZERO {
        return;
    }
    match steps.last_mut() {
        Some(last) if last.mods == turn.mods && last.notches.dot(notches) > 0.0 => {
            last.notches += notches;
            last.gesture = gesture;
            if last.first.0 == gesture {
                last.first.1 += notches;
            }
            if turn.phase == WheelPhase::Start {
                last.phase = WheelPhase::Start;
            }
        }
        _ => steps.push(Step { notches, mods: turn.mods, phase: turn.phase, gesture, first: (gesture, notches) }),
    }
}

/// Drops the notches of gesture number `gesture` from those `id` has yet to read in this pass, and leaves the ones of the
/// gestures after it. [`carry`] would hand them out first.
pub(crate) fn drop_notches(ctx: &Context, id: Id, gesture: u64) {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        let Some(counted) = state.counted.iter_mut().find(|counted| counted.owner == id) else { return };
        counted.steps.retain(|step| step.gesture != gesture);
        for step in counted.steps.iter_mut().filter(|step| step.first.0 == gesture) {
            step.notches -= step.first.1;
            step.first = (step.gesture, step.notches);
        }
    });
}

/// The shares `first` and `next` of one owner's two turns in a pass as one: their motion together, with the metadata of
/// the later one. `owns` says whether the gesture is the owner's, so that `next` gathered both, `notch` is the owner's
/// notch in points on each axis, and `value` says whether the owner is a value control.
fn join(first: Wheel, next: Wheel, owns: bool, notch: Vec2, value: bool) -> Wheel {
    let mut share = next;
    share.scroll += first.scroll;
    // A taker reads no points of a share that has lines, so points beside lines count as the lines they make.
    // `first` can be a share of two turns already, whose lines count both whatever its unit.
    let in_lines = |share: &Wheel| share.unit == WheelUnit::Line || share.lines != Vec2::ZERO;
    let mixed = in_lines(&first) != in_lines(&next);
    let in_notches = |scroll: f32, notch: f32| if notch > 0.0 { scroll / notch } else { 0.0 };
    let lines = |share: &Wheel| {
        if mixed && !in_lines(share) { Vec2::new(in_notches(share.scroll.x, notch.x), in_notches(share.scroll.y, notch.y)) } else { share.lines }
    };
    share.lines = lines(&first) + lines(&next);
    if value && (in_lines(&first) || in_lines(&next)) {
        // A value control steps in the direction of the scroll, which the wheel speed scales for the lines alone. The
        // two can point apart when `first` already counted points as lines.
        let side = |motion: f32| motion.partial_cmp(&0.0);
        for axis in 0..2 {
            if mixed || side(share.scroll[axis]) != side(share.lines[axis]) {
                share.scroll[axis] = share.lines[axis] * notch[axis];
            }
        }
    }
    share.scroll_fine |= first.scroll_fine;
    let zoom = share.zoom * first.zoom;
    let valid = zoom.is_finite() && zoom > 0.0;
    share.zoom = if valid { zoom } else { 1.0 };
    share.pinch_zoom = valid && (share.pinch_zoom || first.pinch_zoom);
    share.zoom_lines += first.zoom_lines;
    share.zoom_points += first.zoom_points;
    share.zoom_fine |= first.zoom_fine;
    share.zooms |= first.zooms;
    share.touch_zoom *= first.touch_zoom;
    share.rotation += first.rotation;
    share.touch_rotation += first.touch_rotation;
    share.touch_pan += first.touch_pan;
    share.touch_fingers = share.touch_fingers.max(first.touch_fingers);
    share.touch_center = share.touch_center.or(first.touch_center);
    // A device's end that moves nothing says nothing of the motion after it.
    if !still(&first) && first.source.fingers() && !share.source.fingers() {
        share.source = first.source;
    }
    let ended = matches!(first.phase, WheelPhase::End | WheelPhase::Cancel);
    if share.phase == WheelPhase::Move && (ended || first.phase == WheelPhase::Start) {
        share.phase = WheelPhase::Start;
    }
    if !owns {
        (share.gathered, share.zoom_gathered) = (share.scroll, share.zoom_lines);
    }
    share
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
    let press_mods = input::pass_held_mods(ctx, HeldSpan::ToPress);
    let wheel_before_press = input::wheel_before_press(ctx);
    // A Ctrl+wheel the input layer folded into a pinch is wheel input too, for a modal's hold on the turn.
    let (pinched, _) = input::pinch_steps(ctx, WheelSide::Whole);
    let (zoom_lines, _, zoom_fine, _) = input::zoom_wheel_lines(ctx, WheelSide::Whole);
    let now = crate::runtime::frame::clock(ctx);
    let focused = focus::focused_stop(ctx).map(|(owner, _)| owner);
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
        // Motion on both sides of a release can cancel over the pass and still move what each side goes to.
        || input::wheel_around_release(ctx) == Some((true, true))
        || frame.as_ref().is_some_and(|frame| frame.multi_touch.is_some() || frame.zoom != 1.0 || frame.rotation != 0.0);
    let under = hover.filter(|_| wheel_like).and_then(|at| crate::runtime::overlay::layer_under(ctx, at));
    let turns = frame.as_ref().filter(|_| wheel_like).map(|frame| turns(ctx, frame)).unwrap_or_default();
    // The modifiers the gesture running as the pass starts was held with: those of the first turn, which goes on with it,
    // or those up to the release before that turn.
    let running_span = turns.first().map_or(WheelSide::Whole, |turn| match turn.side {
        WheelSide::AfterRelease => WheelSide::BeforeRelease,
        _ => turn.span,
    });
    let pass_mods = input::pass_held_mods(ctx, HeldSpan::Pass(running_span));
    // What is held after the last turn, past a device's end or the release, counts for the gesture that goes on.
    let span_after = turns.last().and_then(|turn| match (turn.span, turn.side) {
        (WheelSide::ToEnd(_, to), _) => Some(WheelSide::From(to)),
        (_, WheelSide::BeforeRelease) => Some(WheelSide::AfterRelease),
        _ => None,
    });
    let mods_after = span_after.map_or(Mods::NONE, |span| input::pass_held_mods(ctx, HeldSpan::Pass(span)));
    let held_by_modal = blocked || modal_family.is_some();
    let over = hover.filter(|_| !blocked).map(|at| Over { at, now, focused, field_by_pointer, by_position, app_field, modal_family, under });
    let first = pass::first_of_frame(ctx);
    let (wake, readers) = PerViewport::<State>::with(ctx, viewport, |state| {
        // A pass that repeats a discarded one carries no input, so its own reads get no share; the shares the
        // discarded pass left untaken for reads in other viewports wait there until this viewport's next frame.
        let mut readers = SmallVec::<[egui::ViewportId; 1]>::new();
        if first {
            state.handed.clear();
        }
        for (owner, wheel) in std::mem::take(&mut state.shares).into_iter().filter(|_| !first) {
            if let Some(&(reader, _)) = state.last_hosted.get(&owner) {
                state.handed.push((owner, wheel, reader));
                readers.push(reader);
            }
        }
        let registered = std::mem::take(&mut state.this);
        let before = std::mem::replace(&mut state.last, registered);
        state.last_layers = std::mem::take(&mut state.this_layers);
        state.last_hosted = std::mem::take(&mut state.this_hosted);
        let hidden = std::mem::take(&mut state.hidden_positions);
        state.note_brought(hover, &pass_pointer.events, &before, &hidden);
        state.this_reset_rooms.clear();
        state.serials.clear();
        state.notched.clear();
        state.counted.clear();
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
        let modal_before = state.modal || (closing_press && wheel_before_press && held_by_modal);
        let claim_before = state.claim;
        let gathered_before = (state.gathered, state.zoom_gathered);
        let ended = state.close_gesture(pressed_on.is_some(), now);
        let ended = ended.filter(|owner| state.last.iter().any(|taker| taker.owner == *owner && taker.value));
        state.note_held(pass_mods, now);
        // A wheel a modal holds marks the running gesture, and the one that follows within the gap.
        if (wheel_in.is_some() || pinched) && held_by_modal {
            state.modal_last = now;
            state.modal = state.modal || state.gesture.runs(now);
        }
        let mut waiting = std::mem::take(&mut state.waiting);
        waiting.retain(|steps| state.last.iter().any(|taker| taker.owner == steps.owner && taker.value));
        let waits = |owner: Id| waiting.iter().any(|steps| steps.owner == owner);
        if let Some(owner) = ended {
            let mods = frame.as_ref().map_or(Mods::NONE, |frame| frame.mods);
            // The end carries the metadata and the gathered total of the gesture it ends.
            let mut end = Wheel::new(Vec2::ZERO, mods, WheelUnit::Point, WheelPhase::End);
            (end.held, end.modal) = (held_before, modal_before);
            (end.gathered, end.zoom_gathered) = gathered_before;
            claim_before.give(&mut end);
            if waits(owner) {
                state.late_ends.retain(|late| late.owner != owner);
                state.late_ends.push(LateEnd { owner, share: end, claim: claim_before, token: None });
            } else {
                state.shares.push((owner, end));
            }
        }
        // The ends the last pass had no room for: their owners had shares of that pass already. An end comes after the
        // steps that wait.
        for late in std::mem::take(&mut state.late_ends) {
            if waits(late.owner) {
                state.late_ends.push(late);
            } else if ended != Some(late.owner) && state.last.iter().any(|taker| taker.owner == late.owner) {
                state.shares.push((late.owner, late.share));
            }
        }
        let mut ends = state.shares.len();
        for steps in waiting {
            state.give_waiting(steps);
        }
        if let Some(over) = &over {
            for turn in &turns {
                state.route(turn, over, &hidden, ends);
            }
        }
        state.note_held(mods_after, now);
        // One share per owner per pass: when the new input lands on the owner whose gesture this pass ended, the
        // two are one `Start` share, and the owner ends its last run as the new one begins.
        for at in (0..ends).rev() {
            let owner = state.shares[at].0;
            if let Some((_, share)) = state.shares[ends..].iter_mut().find(|(id, _)| *id == owner) {
                share.phase = WheelPhase::Start;
                // Of turns counted apart, the first one with a notch is what the last run ends before.
                if let Some(step) = state.counted.iter_mut().find(|counted| counted.owner == owner).and_then(|counted| counted.steps.first_mut()) {
                    step.phase = WheelPhase::Start;
                }
                state.shares.remove(at);
                ends -= 1;
            }
        }
        // A value control that owns the running gesture hears its end without a timer of its own: a pass at the gap.
        // An owed ease pays in the passes that follow.
        (state.wake(now), readers)
    });
    if let Some(seconds) = wake {
        repaint::request_after(ctx, viewport, seconds.max(0.0));
    }
    // Another viewport reads a share handed on in its next pass, which this asks for: the input's own request for a pass
    // can be older than the passes the discards added.
    for reader in readers {
        repaint::request_of(ctx, reader);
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

/// The number of the gesture `id` read in this pass: that of the notches [`carry`] gave it, else that of its last share,
/// else the last gesture opened.
pub(crate) fn read_gesture(ctx: &Context, id: Id) -> u64 {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        state.notched.iter().chain(&state.serials).find(|(owner, _)| *owner == id).map_or(state.serial, |(_, gesture)| *gesture)
    })
}

/// The component's wheel share, left in place. Another viewport may route it or keep it through a discard.
pub(crate) fn peek(ctx: &Context, id: Id) -> Option<Wheel> {
    read_share(ctx, id, false)
}

/// Takes the component's wheel share once, including one another viewport routed or kept through a discard.
pub(crate) fn take(ctx: &Context, id: Id) -> Option<Wheel> {
    read_share(ctx, id, true)
}

fn read_share(ctx: &Context, id: Id, take: bool) -> Option<Wheel> {
    let reader = pass::current_viewport(ctx);
    let (holder, list) = share_holder(ctx, id, reader)?;
    PerViewport::<State>::with_existing(ctx, holder, |state| {
        let at = state.share_index(list, id, reader)?;
        Some(match (list, take) {
            (ShareList::Pass, false) => state.shares[at].1,
            (ShareList::Pass, true) => state.shares.remove(at).1,
            (ShareList::Handed, false) => state.handed[at].1,
            (ShareList::Handed, true) => state.handed.remove(at).1,
        })
    })
    .flatten()
}

/// Sets to `room` the room of the taker `owner` registered for the next split in a viewport whose pass does not run its
/// read, when `reader`, the viewport whose pass runs it, is the one that registration names (`register_scroll_body`). A
/// container in a window of its own registers in the window's pass and reads in its opener's pass, before the window's
/// next split.
pub(crate) fn update_hosted_room(ctx: &Context, reader: egui::ViewportId, owner: Id, room: WheelRoom) {
    PerViewport::<State>::each(ctx, |state| {
        if let Some(&(hosted_reader, index)) = state.this_hosted.get(&owner)
            && hosted_reader == reader
            && let Some(registered) = state.this.get_mut(index).filter(|taker| taker.owner == owner).and_then(|taker| taker.room.as_mut())
        {
            *registered = room;
        }
    });
}

/// Which of a viewport's records of shares holds a share.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ShareList {
    /// The shares of the viewport's running or latest pass.
    Pass,
    /// The shares no read took before a discard repeated the pass (`State::handed`).
    Handed,
}

/// The viewport and list that hold `id`'s share. A taker in the running viewport keeps its own route.
/// Another viewport's pass share uses the reader from its split's registrations. A share kept through a discard
/// uses the reader saved with it.
fn share_holder(ctx: &Context, id: Id, running: egui::ViewportId) -> Option<(egui::ViewportId, ShareList)> {
    let mut holders = SmallVec::<[(egui::ViewportId, ShareList); 2]>::new();
    PerViewport::<State>::each_viewport(ctx, |viewport, state| {
        if (viewport == running || state.reads_in(id, running)) && state.share_index(ShareList::Pass, id, running).is_some() {
            holders.push((viewport, ShareList::Pass));
        }
        if state.share_index(ShareList::Handed, id, running).is_some() {
            holders.push((viewport, ShareList::Handed));
        }
    });
    let routed = holders.into_iter().min_by_key(|&(viewport, list)| (viewport != running, list))?;
    if routed.0 == running {
        return Some(routed);
    }
    let registered_here = PerViewport::<State>::with_existing(ctx, running, |state| state.registers(id)).unwrap_or(false);
    (!registered_here).then_some(routed)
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
        state.handed.retain(|(owner, ..)| *owner != id);
        state.recipients.retain(|(owner, recipient)| *owner != id && *recipient != id);
        state.eases.remove(&id);
        state.device_ended = state.device_ended.filter(|ended| ended.owner != id);
        state.stand_in = state.stand_in.filter(|(owner, child)| *owner != id && *child != id);
        if state.gesture.owner == Some(id) {
            state.gesture.end(f64::INFINITY);
            state.clear_claim(Claim::default());
        }
        state.left_shares.retain(|(owner, ..)| *owner != id);
        state.late_ends.retain(|late| late.owner != id);
        state.counted.retain(|counted| counted.owner != id);
        state.waiting.retain(|waiting| waiting.owner != id);
        state.late_starts.retain(|(owner, _)| *owner != id);
    });
}

/// Whether [`carry`] makes a whole notch for the value control `id` of `wheel`, its share of this pass, with no part notch
/// or waiting notch taken. The notches of the gesture number `blocked` do not count.
pub(crate) fn completes_notch(ctx: &Context, id: Id, wheel: Wheel, blocked: Option<u64>) -> bool {
    PerViewport::<State>::with(ctx, pass::current_viewport(ctx), |state| {
        let notch = state.notch(id);
        let serial = state.serials.iter().find(|(owner, _)| *owner == id).map_or(state.serial, |(_, serial)| *serial);
        let ends = matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel);
        match state.counted.iter().find(|counted| counted.owner == id && !ends) {
            Some(counted) => {
                counted.steps.iter().any(|step| Some(step.gesture) != blocked)
                    || counted.running.is_some_and(|running| whole_notches(&mut part_of(counted.part, Some(serial)), running, notch) != Vec2::ZERO)
            }
            None => whole_notches(&mut part_of(state.carries.get(&id).copied(), Some(serial)), wheel, notch) != Vec2::ZERO,
        }
    })
}

/// `wheel`, a share `id` took, as whole notches of the value control `id` ([`WheelCarry::carry`]): the part notch an
/// earlier share of the running gesture left carries into it, and the part it leaves waits for the next share. A new
/// gesture starts from no part, also when the share joins it with the one that ended before it in the pass. Notches of
/// such turns that go different ways or have different modifiers do not fit in one share: the later ones wait for the next
/// pass, which this function asks for. A gesture that begins with less than a notch beside them starts in its own first
/// share after theirs. Point and page scroll count in the notch `id` registered, else the default notch.
pub(crate) fn carry(ctx: &Context, id: Id, wheel: Wheel) -> Wheel {
    let viewport = pass::current_viewport(ctx);
    let (out, waits) = PerViewport::<State>::with(ctx, viewport, |state| {
        let notch = state.notch(id);
        let serial = state.serials.iter().find(|(owner, _)| *owner == id).map_or(state.serial, |(_, serial)| *serial);
        let mut kept = part_of(state.carries.remove(&id), Some(serial));
        let mut waits = false;
        let mut gesture = serial;
        let counted = state.counted.iter().position(|counted| counted.owner == id).map(|at| state.counted.remove(at));
        let mut out = match counted.filter(|_| !matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel)) {
            Some(Counted { mut steps, running, part, .. }) => {
                kept = part_of(part, Some(serial));
                let mut started_late = false;
                if let Some(running) = running {
                    let notches = whole_notches(&mut kept, running, notch);
                    started_late = notches == Vec2::ZERO && running.phase == WheelPhase::Start && !steps.is_empty();
                    add_step(&mut steps, notches, &running, serial);
                }
                let mut out = wheel;
                out.lines = Vec2::ZERO;
                waits = steps.len() > 1;
                if !steps.is_empty() {
                    // The share has the modifiers of its last turn, which scale no notch of an earlier one.
                    let step = steps.remove(0);
                    // Its `Start` can be that of a later turn, which the steps after this one or a later share begin.
                    (out.lines, out.mods, out.phase) = (step.notches, step.mods, step.phase);
                    gesture = step.gesture;
                    // Part of its scroll is that of the steps after this one.
                    if waits {
                        out.scroll = step.notches * notch;
                        state.waiting.push(Waiting { owner: id, steps, share: motionless(&wheel), serial });
                    }
                }
                if started_late {
                    state.late_starts.push((id, serial));
                }
                for axis in 0..2 {
                    // A turn back can leave the share's scroll pointing the other way than the notches of both.
                    if out.lines[axis] == 0.0 || out.lines[axis] * wheel.scroll[axis] <= 0.0 {
                        out.scroll[axis] = out.lines[axis] * notch[axis];
                    }
                }
                out
            }
            None => kept.carry(wheel, notch),
        };
        if let Some(at) = state.late_starts.iter().position(|start| *start == (id, gesture)) {
            // The gestures before this one get no more shares.
            state.late_starts.drain(..=at);
            if out.phase == WheelPhase::Move {
                out.phase = WheelPhase::Start;
            }
        }
        state.notched.push((id, gesture));
        if !kept.is_empty() {
            state.carries.insert(id, (serial, kept));
        }
        (out, waits)
    });
    if waits {
        repaint::request_after(ctx, viewport, 0.0);
    }
    out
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
