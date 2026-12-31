//! The `Edit` trait: edit gestures and their events, with the press facts a gesture reads.

use super::context::{Cx, CxCore};
use crate::contract::{Component, EditResponse, Pointer as _, Validity, ValueOf};
use crate::primitives::Adopted;
use crate::runtime::keys::MadeBy;
use crate::runtime::memory::{MemoryStage, sub};
use craft_behavior::{
    CancelReason, EditEvent, Gesture, GestureId, GestureNote, GesturePhase, Mixed, PartRef, PointerButton, PressCancel, PressPhase, Sense, Value,
    WheelPhase,
};
use egui::{Id, Pos2};
use std::sync::Arc;

/// The number of the wheel gesture whose later shares begin no run (`CxCore::wheel_blocked`).
#[derive(Clone, Default)]
struct WheelBlocked(Option<u64>);

/// The number of the wheel gesture whose notch last proposed the running wheel run.
#[derive(Clone, Default)]
struct WheelRunGesture(Option<u64>);

/// The running or last wheel run. The gesture slot forgets that its gesture was one when it ends.
#[derive(Clone, Default)]
struct LastWheelRun(Option<craft_behavior::GestureId>);

/// Blocks the rest of the wheel gesture that ran the canceled wheel run of the component `id`, so its later shares begin
/// no run. A gesture that opened since is not blocked.
pub(crate) fn block_canceled_wheel_run(memory: &mut MemoryStage, id: Id) {
    if let Some(gesture) = memory.recall::<WheelRunGesture>(sub(id, "wheel_run_gesture")).0 {
        block_wheel_gesture(memory, id, gesture);
    }
}

/// Blocks the rest of wheel gesture `gesture` for the component `id`, so its later shares, momentum included, begin no
/// run. A block of a gesture the wheel service has already closed ends at the next share and leaves the gesture that
/// follows alone.
fn block_wheel_gesture(memory: &mut MemoryStage, id: Id, gesture: u64) {
    *memory.shown::<WheelBlocked>(sub(id, "wheel_blocked")) = WheelBlocked(Some(gesture));
}

impl CxCore<'_> {
    /// Blocks the rest of the wheel gesture this component owns when its edit target switches, so the gesture's later
    /// shares, momentum included, begin no run on the new target.
    pub(crate) fn block_wheel_run(&mut self) {
        if let Some(gesture) = crate::runtime::wheel::owned_gesture(&self.ctx, self.id) {
            block_wheel_gesture(self.memory, self.id, gesture);
        }
    }

    /// Whether this pass's wheel share belongs to a blocked gesture: one whose edit target switched, or whose run an
    /// Escape, a host change, an undo or a removal canceled. The block ends at a share of another gesture.
    pub(super) fn wheel_blocked(&mut self) -> bool {
        let id = sub(self.id, "wheel_blocked");
        let Some(blocked) = self.memory.recall::<WheelBlocked>(id).0 else { return false };
        // The share can hold the blocked gesture's last notches before those of the next one.
        crate::runtime::wheel::drop_notches(&self.ctx, self.id, blocked);
        let same = blocked == crate::runtime::wheel::read_gesture(&self.ctx, self.id);
        *self.memory.shown::<WheelBlocked>(id) = WheelBlocked(same.then_some(blocked));
        same
    }

    /// Whether an app's `before_edit` hook decides on the component's edits.
    fn asks_edit(&self) -> bool {
        self.resolved.hooks.is_some_and(|hooks| hooks.asks_edit())
    }

    /// Notes that the edits queued next come from the turn `wheel`.
    pub(super) fn note_wheel(&mut self, wheel: &craft_behavior::Wheel) {
        self.wheel_mods = Some(wheel.mods);
        self.intents.made_by = MadeBy { cause: crate::contract::EditCause::Wheel, mods: Some(wheel.mods) };
    }

    /// What makes an edit queued now.
    fn made_by(&self) -> MadeBy {
        let taken = self.intents.made_by;
        // A cause noted for the edits queued now is that of the last intent taken only where the two agree.
        let mods = match self.cause {
            Some(crate::contract::EditCause::Wheel) => self.wheel_mods,
            cause => taken.mods.filter(|_| cause.is_none_or(|cause| cause == taken.cause)),
        };
        MadeBy { cause: self.edit_cause(), mods }
    }

    fn edit_cause(&self) -> crate::contract::EditCause {
        use crate::contract::EditCause;
        let pressed = |press: craft_behavior::PressState| !matches!(press.phase, PressPhase::Idle | PressPhase::Hover);
        match (self.cause, self.intents.made_by.cause) {
            (Some(cause), _) => cause,
            (None, EditCause::Other) if self.activation.as_ref().is_some_and(|activation| activation.by_key) => {
                if self.intents.activated_by_access() { EditCause::Assistive } else { EditCause::Key }
            }
            (None, EditCause::Other) if pressed(self.press) || self.results.values().any(|part| pressed(part.press)) => EditCause::Pointer,
            (None, taken) => taken,
        }
    }

    /// The resolved label as the name an edit event carries.
    #[doc(hidden)]
    pub fn label_arc(&self) -> Arc<str> {
        Arc::from(self.resolved.label)
    }

    /// A press on the component or one of its parts is down: the press that carries a gesture.
    pub(crate) fn press_held(&self) -> bool {
        let held = |press: craft_behavior::PressState| press.phase.button_down() && !crate::contract::steps::scrub_press_blocked(self, press);
        held(self.press) || self.results.values().any(|result| held(result.press))
    }

    /// A press that went down in an earlier pass is still down on the component or one of its parts: the press a gesture
    /// from before this pass can have.
    pub(crate) fn press_carried(&self) -> bool {
        let carried = |press: craft_behavior::PressState| {
            press.phase.button_down() && !matches!(press.phase, PressPhase::Down { .. }) && !crate::contract::steps::scrub_press_blocked(self, press)
        };
        carried(self.press) || self.results.values().any(|result| carried(result.press))
    }

    /// The reason a press of the component or one of its parts was cancelled in this pass.
    pub(crate) fn press_cancelled(&self) -> Option<PressCancel> {
        let reason = |press: craft_behavior::PressState| match press.phase {
            PressPhase::Cancel { reason, .. } if !crate::contract::steps::scrub_press_blocked(self, press) => Some(reason),
            _ => None,
        };
        reason(self.press).or_else(|| self.results.values().find_map(|result| reason(result.press)))
    }

    /// A press of the component or one of its parts was released in this pass.
    pub(crate) fn press_released(&self) -> bool {
        let released = |press: craft_behavior::PressState| matches!(press.phase, PressPhase::Release { .. });
        released(self.press) || self.results.values().any(|result| released(result.press))
    }
}

/// Values and edits (chapter 10). `value`, `validity`, `gesture`, `gesture_before`, `adopt` and `edit_response` take
/// `&self`, so `paint` can call them.
pub trait Edit {
    /// The component's value type.
    type Value: Value;

    /// The shown value: the running gesture's proposal, else the binding's. `None` for a mixed binding, a kept
    /// binding with nothing in it, and a component with no value.
    fn value(&self) -> Option<&Self::Value>;

    /// What the binding's check says about the shown value. From the apply step on, a refused `Set` supplies the
    /// validity for the pass until a later accepted `Set` or `Commit` lands. A `Commit` that changes nothing leaves the
    /// refusal, and a later proposal can change the shown value while the refusal stays.
    fn validity(&self) -> Validity<Self::Value>;

    /// Where this pass's gesture stands.
    fn gesture(&self) -> Option<GesturePhase>;

    /// The value the running gesture began with, as its `Begin` reported it: the same in every pass of the gesture,
    /// while [`value`](Self::value) follows each proposal. A control whose proposals count from the press (a drag
    /// by its travel) reads its start here. `None` while no gesture runs, the pass that ends one included.
    fn gesture_before(&self) -> Option<Mixed<Self::Value>>;

    /// Maps each of the child's events onto a clone of this component's shown value and queues the resulting events, in
    /// the child's order, for step 15. A composite whose own value is mixed or not yet shown maps the edits onto
    /// `start` instead; its events then begin from a mixed value.
    fn adopt<V: Value>(&self, child: &EditResponse<V>, start: &Self::Value, map: impl Fn(&V, &mut Self::Value));

    /// The `EditResponse` a value component returns from `finish`.
    fn edit_response(&self) -> EditResponse<Self::Value>;

    /// Sets the running gesture's value, beginning a gesture if none runs and the press that carries it has had no
    /// gesture cancelled. A value equal to the gesture's last reported `Update` reports nothing again.
    fn propose(&mut self, v: Self::Value);

    /// A one-shot change outside a gesture. It does nothing on a read-only or disabled component. Otherwise,
    /// [`value`](Self::value) shows `v` at once. If the binding's check refuses the `Set`, the apply step restores the
    /// prior value. [`validity`](Self::validity) reports the refusal for the pass until a later accepted `Set` or
    /// `Commit` lands. A `Commit` that changes nothing leaves the refusal, and a later proposal can change the shown
    /// value while the refusal stays.
    fn set(&mut self, v: Self::Value);

    /// Opens a gesture.
    fn begin(&mut self);

    /// Commits the proposed value.
    fn commit(&mut self);

    /// Cancels the running gesture.
    fn cancel(&mut self, reason: CancelReason);
}

pub(crate) use crate::runtime::edit::gesture_key;

/// The value half of a `Cx`: the pass core with the shown value and the pass's edit events, without the component
/// type. The edit methods run on it, so they compile once per value type rather than once per component type.
pub(crate) struct ValueCx<'r, 'a, V> {
    pub(crate) core: &'r mut CxCore<'a>,
    pub(crate) shown: &'r mut Option<Arc<V>>,
    pub(crate) mixed: &'r mut bool,
    pub(crate) events: &'r mut Vec<EditEvent<V>>,
    pub(crate) shown_before_edits: &'r mut Option<(Option<Arc<V>>, bool)>,
}

impl<'a, C: Component> Cx<'a, C> {
    /// Commits a running edit and blocks its still-held scrub press until release.
    /// The press block leaves keyboard edits and the next pointer press available.
    pub fn commit_and_block_held_scrub(&mut self) {
        let held = self.core.press_held();
        self.vals().commit();
        if held {
            crate::contract::steps::block_held_scrub(self.core);
        }
    }

    /// The value half of this `Cx`.
    fn vals(&mut self) -> ValueCx<'_, 'a, ValueOf<C>> {
        ValueCx {
            core: &mut *self.core,
            shown: &mut self.shown,
            mixed: &mut self.mixed,
            events: &mut self.events,
            shown_before_edits: &mut self.shown_before_edits,
        }
    }

    fn gesture_slot(&mut self) -> &mut Gesture<ValueOf<C>> {
        let id = gesture_key(self.core.id);
        self.core.memory.shown(id)
    }
}

/// Where this pass's gesture stands, from the pass's events and the gesture slot ([`Edit::gesture`]).
#[inline(never)]
fn gesture_phase<V: Value>(core: &CxCore<'_>, events: &[EditEvent<V>]) -> Option<GesturePhase> {
    if let Some(phase @ (GesturePhase::Commit | GesturePhase::Cancel)) = events.last().and_then(EditEvent::phase) {
        return Some(phase);
    }
    if !core.memory.recall::<Gesture<V>>(gesture_key(core.id)).is_running() {
        return None;
    }
    let began = events.iter().any(|event| matches!(event, EditEvent::Begin { .. }));
    let updated = events.iter().any(|event| matches!(event, EditEvent::Update { .. }));
    Some(if began && !updated { GesturePhase::Begin } else { GesturePhase::Update })
}

/// The value before an edit: the shown value, or mixed.
fn before_of<V: Value>(shown: &Option<Arc<V>>, mixed: bool) -> Mixed<V> {
    match (shown, mixed) {
        (Some(value), false) => Mixed::Same((**value).clone()),
        _ => Mixed::Mixed,
    }
}

impl CxCore<'_> {
    /// Whether this component is read-only or disabled.
    pub(super) fn refuses_edits(&self) -> bool {
        self.resolved.read_only || !self.resolved.enabled
    }

    /// Whether a press of the component or one of its parts is down, or ended in this pass.
    pub(super) fn press_busy(&self) -> bool {
        self.press_held() || self.press_released() || self.press_cancelled().is_some()
    }
}

impl<V: Value> ValueCx<'_, '_, V> {
    /// Notes the shown value and mixed flag before the first edit queued since the last apply step.
    fn record_shown_before_edits(&mut self) {
        if self.shown_before_edits.is_none() {
            *self.shown_before_edits = Some((self.shown.clone(), *self.mixed));
        }
    }

    /// Queues `event` for the apply step, noting the shown value first if it is the first edit since the last apply.
    pub(crate) fn queue(&mut self, event: EditEvent<V>) {
        self.record_shown_before_edits();
        if self.core.asks_edit() {
            let cause = (self.core.made_by(), self.core.step);
            self.core.causes.resize(self.events.len(), Default::default());
            self.core.causes.push(cause);
        }
        self.events.push(event);
    }

    fn gesture_slot(&mut self) -> &mut Gesture<V> {
        let id = gesture_key(self.core.id);
        self.core.memory.shown(id)
    }

    /// [`Edit::value`].
    pub(crate) fn value(&self) -> Option<&V> {
        self.shown.as_deref()
    }

    /// [`Edit::gesture`].
    pub(crate) fn gesture(&self) -> Option<GesturePhase> {
        gesture_phase(self.core, self.events)
    }

    /// [`propose`](Edit::propose), saying whether the component took the proposal: `false` when it refuses edits or
    /// the gesture was cancelled under its press.
    #[inline(never)]
    pub(crate) fn take_proposal(&mut self, v: V) -> bool {
        if self.core.refuses_edits() {
            return false;
        }
        let before = self.before();
        let (label, doc_key) = (self.core.label_arc(), self.core.resolved.doc_key);
        let fresh = crate::runtime::edit::next_gesture_id(&self.core.ctx);
        let slot = self.gesture_slot();
        // A gesture cancelled under its press stays cancelled until the release.
        if slot.dead {
            return false;
        }
        let started = !slot.is_running();
        let report = slot.reported.as_ref() != Some(&v);
        // A press proposes again while the pointer rests.
        if slot.answered && !started && !report {
            return true;
        }
        if started {
            slot.id = fresh;
            slot.before = Some(before.clone());
        }
        slot.proposal = Some(v.clone());
        let id = slot.id;
        if report {
            (slot.reported, slot.answered) = (Some(v.clone()), false);
        }
        if started {
            self.queue(EditEvent::begin(id, before, label, doc_key));
        }
        if report {
            self.queue(EditEvent::update(id, v.clone()));
        }
        *self.shown = Some(Arc::new(v));
        *self.mixed = false;
        true
    }

    /// The value before an edit: the shown value, or mixed.
    fn before(&self) -> Mixed<V> {
        before_of(self.shown, *self.mixed)
    }

    /// Turns an adopted child event into the composite's own and records its gesture, as `begin`, `propose`, `commit`
    /// and `cancel` do for the component's own. The composite's gesture takes a fresh id; its `Commit` and `Cancel`
    /// carry the value the gesture began with, not the latest proposal. An event with no gesture of the composite's
    /// to end is dropped, and so is the rest of a child gesture whose adopted gesture already ended here: the child does
    /// not see the composite's value change when its own value stays the same. A proposal after the child's `Set` opens a
    /// gesture of its own. A read-only composite refuses a child gesture that begins, with all of its later events, and the
    /// gesture that runs here goes on.
    #[inline(never)]
    pub(crate) fn absorb(&mut self, event: EditEvent<V>) -> Option<EditEvent<V>> {
        let dead = self.core.press_held();
        let fresh = crate::runtime::edit::next_gesture_id(&self.core.ctx);
        let read_only = self.core.resolved.read_only;
        let slot = self.gesture_slot();
        if read_only && matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. } | EditEvent::Set { .. }) {
            // No gesture of the composite's has the id `fresh`, so what the child gesture sends later is dropped below.
            if let EditEvent::Begin { id, .. } | EditEvent::Update { id, .. } = &event
                && slot.adopted.is_none_or(|(child, _)| child != *id)
            {
                slot.adopted = Some((*id, fresh));
            }
            return None;
        }
        if let EditEvent::Update { id, .. } | EditEvent::Commit { id, .. } | EditEvent::Cancel { id, .. } = &event
            && let Some((_, own)) = slot.adopted.filter(|(child, _)| child == id)
        {
            if !matches!(event, EditEvent::Update { .. }) {
                slot.adopted = None;
            }
            if !slot.is_running() || slot.id != own {
                return None;
            }
        }
        match event {
            EditEvent::Begin { id, before, label, doc_key, .. } => {
                *slot = slot.ended(false);
                slot.adopted = Some((id, fresh));
                slot.id = fresh;
                slot.before = Some(before.clone());
                Some(EditEvent::begin(fresh, before, label, doc_key))
            }
            EditEvent::Update { id, value, .. } => {
                if !slot.is_running() {
                    if slot.dead {
                        return None;
                    }
                    self.begin_adopted(id, fresh);
                }
                let slot = self.gesture_slot();
                slot.proposal = Some(value.clone());
                Some(EditEvent::update(slot.id, value))
            }
            EditEvent::Commit { before, after, .. } => {
                let running = slot.is_running();
                let began = slot.before.clone().filter(|_| running);
                let id = if running { slot.id } else { fresh };
                *slot = slot.ended(false);
                Some(EditEvent::commit(id, began.unwrap_or(before), after))
            }
            EditEvent::Cancel { reason, .. } => {
                if !slot.is_running() {
                    return None;
                }
                let id = slot.id;
                let began = slot.before.clone().filter(|_| !reason.document_moved());
                *slot = slot.ended(dead);
                if let Some(before) = began.clone() {
                    self.record_shown_before_edits();
                    *self.shown = match before {
                        Mixed::Same(value) => Some(Arc::new(value)),
                        Mixed::Mixed => None,
                    };
                    *self.mixed = self.shown.is_none();
                }
                Some(EditEvent::cancel(id, reason, began))
            }
            EditEvent::Set { before, after, label, doc_key, .. } => {
                // The composite's binding can still refuse a `Set` sent during the child's gesture, so the commit after it
                // counts. A gesture that was canceled before the `Set` stays canceled.
                if slot.is_running() {
                    slot.adopted = None;
                }
                *slot = slot.ended(false);
                Some(EditEvent::set(before, after, label, doc_key))
            }
            _ => None,
        }
    }

    /// Opens the gesture `fresh` for a child whose gesture `child` goes on after its `Set` ended the one adopted from it,
    /// as a proposal of the component's own opens one when none runs.
    fn begin_adopted(&mut self, child: GestureId, fresh: GestureId) {
        let before = self.before();
        let (label, doc_key) = (self.core.label_arc(), self.core.resolved.doc_key);
        let slot = self.gesture_slot();
        *slot = slot.ended(false);
        slot.adopted = Some((child, fresh));
        slot.id = fresh;
        slot.before = Some(before.clone());
        self.queue(EditEvent::begin(fresh, before, label, doc_key));
    }

    /// [`Edit::set`].
    #[inline(never)]
    pub(crate) fn set(&mut self, v: V) {
        if self.core.refuses_edits() {
            return;
        }
        let before = self.before();
        let (label, doc_key) = (self.core.label_arc(), self.core.resolved.doc_key);
        self.queue(EditEvent::set(before, v.clone(), label, doc_key));
        *self.shown = Some(Arc::new(v));
        *self.mixed = false;
    }

    /// [`Edit::begin`].
    #[inline(never)]
    pub(crate) fn begin(&mut self) {
        if self.core.refuses_edits() {
            return;
        }
        let before = self.before();
        let (label, doc_key) = (self.core.label_arc(), self.core.resolved.doc_key);
        let fresh = crate::runtime::edit::next_gesture_id(&self.core.ctx);
        let slot = self.gesture_slot();
        if !slot.is_running() && !slot.dead {
            slot.id = fresh;
            slot.before = Some(before.clone());
            let id = slot.id;
            self.queue(EditEvent::begin(id, before, label, doc_key));
        }
    }

    /// [`Edit::commit`].
    #[inline(never)]
    pub(crate) fn commit(&mut self) {
        let slot = self.gesture_slot();
        if !slot.is_running() {
            return;
        }
        let ended = slot.ended(false);
        let running = std::mem::replace(slot, ended);
        let (id, Some(before)) = (running.id, running.before) else { return };
        let event = match (running.proposal, before) {
            (Some(after), before) => EditEvent::commit(id, before, after),
            (None, Mixed::Same(held)) => EditEvent::commit(id, Mixed::Same(held.clone()), held),
            (None, Mixed::Mixed) => EditEvent::cancel(id, CancelReason::Dismissed, Some(Mixed::Mixed)),
        };
        // An adopted commit says itself whether a drag ended: a press here can end a child's text.
        if !running.wheel && self.core.edit_cause() == crate::contract::EditCause::Pointer {
            self.core.drag_ended = Some(id);
        }
        self.queue(event);
    }

    /// [`Edit::cancel`].
    #[inline(never)]
    pub(crate) fn cancel(&mut self, reason: CancelReason) {
        let dead = self.core.press_held();
        let slot = self.gesture_slot();
        if !slot.is_running() {
            return;
        }
        let ended = slot.ended(dead);
        let running = std::mem::replace(slot, ended);
        // As a press's gesture stays canceled until the release, a wheel run Escape ended stays so for the wheel gesture
        // that ran it. A gesture that opened since, in the pass the Escape came in, is not blocked.
        if running.wheel && reason == CancelReason::Escape {
            block_canceled_wheel_run(self.core.memory, self.core.id);
        }
        let restored = running.before.clone().filter(|_| !reason.document_moved());
        self.queue(EditEvent::cancel(running.id, reason, restored.clone()));
        if let Some(before) = restored {
            *self.shown = match before {
                Mixed::Same(value) => Some(Arc::new(value)),
                Mixed::Mixed => None,
            };
            *self.mixed = self.shown.is_none();
        }
    }
}

impl<C: Component> Edit for Cx<'_, C> {
    type Value = ValueOf<C>;

    fn value(&self) -> Option<&ValueOf<C>> {
        self.shown.as_deref()
    }

    fn validity(&self) -> Validity<ValueOf<C>> {
        self.validity.clone()
    }

    fn gesture(&self) -> Option<GesturePhase> {
        gesture_phase(self.core, &self.events)
    }

    fn gesture_before(&self) -> Option<Mixed<ValueOf<C>>> {
        self.core.memory.recall::<Gesture<ValueOf<C>>>(gesture_key(self.core.id)).before
    }

    fn adopt<V: Value>(&self, child: &EditResponse<V>, start: &ValueOf<C>, map: impl Fn(&V, &mut ValueOf<C>)) {
        let before = before_of(&self.shown, self.mixed);
        for event in &child.events {
            let mut mine = match &before {
                Mixed::Same(value) => value.clone(),
                Mixed::Mixed => start.clone(),
            };
            if let Some(value) = event.value() {
                map(value, &mut mine);
            }
            let before = before.clone();
            let adopted = match event {
                EditEvent::Begin { id, label, doc_key, .. } => EditEvent::begin(*id, before, label.clone(), *doc_key),
                EditEvent::Update { id, .. } => EditEvent::update(*id, mine),
                EditEvent::Commit { id, .. } => EditEvent::commit(*id, before, mine),
                EditEvent::Cancel { id, reason, .. } => EditEvent::cancel(*id, *reason, Some(before)),
                EditEvent::Set { label, doc_key, .. } => EditEvent::set(before, mine, label.clone(), *doc_key),
                _ => continue,
            };
            let drag_ended = matches!(event, EditEvent::Commit { id, .. } if child.drag_ended == Some(*id));
            self.core.paint.borrow_mut().adopted.push(Adopted::new(adopted, drag_ended));
        }
    }

    fn edit_response(&self) -> EditResponse<ValueOf<C>> {
        let mut response = EditResponse::new(self.core.response.clone(), self.events.iter().cloned().collect(), self.validity.clone());
        response.escaped = self.core.escaped || matches!(self.events.last(), Some(EditEvent::Cancel { reason: CancelReason::Escape, .. }));
        response.submitted = self.core.submitted;
        response.drag_ended = self.core.drag_ended;
        response.rejected = self.core.rejected;
        response.submit_mods = self.core.texts.as_ref().map_or(craft_keymap::Mods::NONE, |(_, text)| text.submit_mods());
        response.activation_mods =
            if self.events.is_empty() { craft_keymap::Mods::NONE } else { self.activation().map_or(craft_keymap::Mods::NONE, |a| a.mods) };
        response.left_by_tab = self.core.texts.as_ref().and_then(|(_, text)| text.left_by_tab());
        response.text_lost_focus = self.core.texts.as_ref().is_some_and(|(_, text)| text.text_lost_focus());
        response.tab = self.core.texts.as_ref().and_then(|(_, text)| text.tab());
        response.up_down = self.core.texts.as_ref().and_then(|(_, text)| text.up_down());
        response.caret = self.core.texts.as_ref().and_then(|(_, text)| text.caret());
        response.line_break = self.core.texts.as_ref().and_then(|(_, text)| text.line_break());
        response.unparsed = self.core.text_invalid;
        response.value_text = self.core.value_text.borrow().clone();
        response.hover = self.core.hover();
        response.shown = match (&self.shown, self.mixed) {
            (_, true) => Some(Mixed::Mixed),
            (Some(value), false) => Some(Mixed::Same(Arc::clone(value))),
            (None, false) => None,
        };
        response
    }

    fn propose(&mut self, v: ValueOf<C>) {
        self.vals().take_proposal(v);
    }

    fn set(&mut self, v: ValueOf<C>) {
        self.vals().set(v);
    }

    fn begin(&mut self) {
        self.vals().begin();
    }

    fn commit(&mut self) {
        self.vals().commit();
    }

    fn cancel(&mut self, reason: CancelReason) {
        self.vals().cancel(reason);
    }
}

impl<C: Component> Cx<'_, C> {
    /// Runs the gesture of `part`, a part declared with [`Sense::SETS_ON_PRESS`], whose value is what lies under the
    /// pointer (a colour field, a point on a well): its primary press begins the gesture with the value `at` its
    /// origin, shown in the press pass; a drag proposes the value `at` the pointer; the release proposes it and
    /// commits, so a press released within slop is a one-value gesture. `at` gives `None` where the pointer names no
    /// value. A press of another button is the caller's; a cancelled press ends the gesture through the press (the
    /// update step).
    pub fn follow_press(&mut self, part: impl Into<PartRef>, mut at: impl FnMut(Pos2) -> Option<ValueOf<C>>) {
        let Some(result) = self.part_if_declared(part) else { return };
        debug_assert!(result.sense.contains(Sense::SETS_ON_PRESS), "follow_press drives a part declared with Sense::SETS_ON_PRESS");
        let press = result.press;
        if crate::contract::steps::scrub_press_blocked(self.core, press) {
            return;
        }
        let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { return };
        match press.phase {
            PressPhase::Down { .. } => match at(start.origin) {
                Some(value) => self.propose(value),
                None => self.begin(),
            },
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } if self.gesture().is_some() => {
                if let Some(value) = at(pos) {
                    self.propose(value);
                }
            }
            PressPhase::Release { pos, .. } if self.gesture().is_some() => {
                if let Some(value) = at(pos) {
                    self.propose(value);
                }
                self.commit();
            }
            _ => {}
        }
    }
}

impl<C: Component> Cx<'_, C> {
    /// Ends the running edit of a control whose edit target changed and shows the new target's value: the gesture is
    /// cancelled without a value to put back, the rest of a wheel gesture over the control changes nothing, and the
    /// binding is read again. Call it before the component reads this pass's input.
    pub fn drop_edit(&mut self, comp: &mut C) {
        self.core.block_wheel_run();
        self.cancel(CancelReason::HostChanged);
        // Step 4 may already have cancelled the gesture. Keep its reason, but never restore the old target's value.
        for event in &mut self.events {
            if let EditEvent::Cancel { before, .. } = event {
                *before = None;
            }
        }
        let value = crate::contract::steps::value(comp, self.core.memory, self.core.id, self.core.command.as_deref());
        self.shown = value.value;
        self.mixed = value.mixed;
    }

    /// Makes `now`, what this component holds, the value of the running gesture of `child`, a control it shows over the
    /// same value and whose edits it adopts. An app's `before_edit` hook left it of the child's last proposal, and the
    /// child would take it for a value set from outside and end the gesture. Call it before the child is shown, with the
    /// child's id once it has one. It does nothing without such a hook, nor when this component's own gesture has ended,
    /// as it has when the host changed the value.
    #[doc(hidden)]
    pub fn settle_child_gesture<V: Value>(&mut self, child: Option<Id>, now: &Mixed<V>) {
        if !self.core.asks_edit() {
            return;
        }
        self.core.settles_child = true;
        let Some(child) = child.filter(|_| matches!(self.gesture(), Some(GesturePhase::Begin | GesturePhase::Update))) else { return };
        crate::runtime::memory::edit_shown::<Gesture<V>>(&self.core.ctx, gesture_key(child), |gesture| {
            if gesture.is_running() {
                gesture.proposal = match now {
                    Mixed::Same(value) => Some(value.clone()),
                    Mixed::Mixed => None,
                };
                (gesture.emitted, gesture.answered) = (Some(now.clone()), true);
            }
        });
    }

    /// Notes `step`, in the value's unit, as the size of the key press or notch that makes the edits queued until the
    /// next call, for the app's `before_edit` hook (`EditAsk::step`).
    pub fn note_step(&mut self, step: Option<f64>) {
        self.core.step = step;
    }

    /// Advances the component's wheel run, one edit gesture through the gesture slot: a notch with `Some(next)`
    /// proposes it (the first notch begins the run), and a `WheelPhase::End` share, which the runtime hands a value
    /// control when the wheel gesture ends, commits a running run. A `WheelPhase::Start` share, which the runtime
    /// hands when a new gesture begins in the pass the last one ended, commits the running run first, so its notch
    /// begins the next run. A notch inside a gesture a press carries joins that gesture; inside one no press carries
    /// (an open list's key preview) it makes the gesture a wheel run, which the wheel's end commits. A scrub's drag that
    /// starts while a run is running commits it first, so the drag is an edit of its own. A run that Escape, a host
    /// change, an undo or a removal canceled stays canceled: the notches left in its wheel gesture and the end change
    /// nothing, and the next gesture begins a run.
    pub fn wheel_run(&mut self, phase: WheelPhase, next: Option<ValueOf<C>>) {
        if self.core.wheel_blocked() {
            return;
        }
        if phase == WheelPhase::Start && self.in_wheel_run() {
            self.commit();
        }
        if let Some(next) = next {
            let pressed = self.core.press_held() || self.label_scrub_held();
            let cause = self.core.cause.replace(crate::contract::EditCause::Wheel);
            self.propose(next);
            self.core.cause = cause;
            let slot = self.gesture_slot();
            if slot.is_running() && !pressed {
                slot.wheel = true;
                let run = slot.id;
                *self.core.memory.shown::<LastWheelRun>(sub(self.core.id, "last_wheel_run")) = LastWheelRun(Some(run));
                let gesture = crate::runtime::wheel::read_gesture(&self.core.ctx, self.core.id);
                *self.core.memory.shown::<WheelRunGesture>(sub(self.core.id, "wheel_run_gesture")) = WheelRunGesture(Some(gesture));
            }
        }
        if phase == WheelPhase::End && self.in_wheel_run() {
            self.commit();
        }
    }

    /// [`propose`](Edit::propose) for a change of what the value stands for rather than of the value: an editor whose
    /// host's text changed under an unchanged selection (an equal-length composition replacing its text). The running
    /// gesture reports an `Update` whatever the last one carried, so the host sees every change.
    pub fn propose_changed(&mut self, v: ValueOf<C>) {
        if !self.gesture_slot().dead {
            self.gesture_slot().reported = None;
        }
        self.vals().take_proposal(v);
    }

    /// [`propose`](Edit::propose)s `v` and sets `note` on the running gesture, for readers outside the pass
    /// ([`gesture_note`](crate::runtime::edit::gesture_note)): what the gesture is doing beyond its value, such as which
    /// guide a guides drag moves. The note replaces the last one and goes when the gesture ends; a proposal the
    /// component refuses sets none.
    pub fn propose_with<N: Send + Sync + 'static>(&mut self, v: ValueOf<C>, note: N) {
        if self.vals().take_proposal(v) {
            self.gesture_slot().note = Some(GestureNote::new(note));
        }
    }

    /// Whether the gesture of this pass is a press's, for which keys and the wheel wait: one that runs, or that ended in
    /// this pass. A wheel run is none, also in the pass that ends it: a key or a new wheel gesture of that pass is an
    /// edit of its own.
    pub fn in_press_gesture(&self) -> bool {
        let last_run = || self.core.memory.recall::<LastWheelRun>(sub(self.core.id, "last_wheel_run")).0;
        let wheels = self.events.last().and_then(EditEvent::id).is_some_and(|id| last_run() == Some(id));
        self.gesture().is_some() && !self.in_wheel_run() && !wheels
    }

    /// Whether the running gesture is a wheel run.
    pub fn in_wheel_run(&self) -> bool {
        let slot = self.core.memory.recall::<Gesture<ValueOf<C>>>(gesture_key(self.core.id));
        slot.is_running() && slot.wheel
    }
}
