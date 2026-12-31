//! Steps 11 and 15, apply: the events written to the binding.

use super::erased::StepsOf;
use super::measure::{MeasureIn, measure};
use crate::contract::cx::{CxCore, gesture_key};
use crate::contract::hooks::{Edited, Hooks, ask_edit};
use crate::contract::props::Resolved;
use crate::contract::run::ErasedPass;
use crate::contract::values::Checked;
use crate::contract::{BindMut, Component, Cx, EditCause, Validity};
use crate::runtime::egui::sizing;
use crate::runtime::keys::MadeBy;
use crate::runtime::reads::{self, BindKey};
use crate::style::StyleView;
use craft_behavior::{Applied, CancelReason, EditEvent, Gesture, GestureId, Mixed, Value};
use craft_keymap::Mods;
use egui::Vec2;
use std::sync::Arc;

/// What an apply step did to the component's value, for the rerun decision of [`rerun_after_edit`].
#[derive(Default)]
pub(crate) struct ValueEdit {
    /// The binding's key in the read record; none for a given binding.
    key: Option<BindKey>,
    /// A given binding's value changed: the app applies it, and the framework cannot see who read it.
    given: bool,
    /// The value in the binding's place or kept slot changed.
    written: bool,
    /// The component's shown value changed.
    shown: bool,
}

/// Steps 11 and 15, apply: the events not yet applied are checked and written to the binding. A read-only component refuses
/// every one but the cancel of a gesture that began before it was read-only, which takes the gesture's preview back.
pub(crate) fn apply_values<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>) -> ValueEdit {
    apply_of(&mut cx.steps(comp))
}

/// [`apply_values`] for a value type.
#[inline(never)]
pub(super) fn apply_of<V: Value>(s: &mut StepsOf<'_, '_, V>) -> ValueEdit {
    let from = *s.applied;
    *s.applied = s.vals.events.len();
    if s.vals.core.resolved.read_only {
        // A gesture's end still reaches the app and its binding; only events that carry a new value are refused.
        let mut at = 0;
        s.vals.events.retain(|event| {
            let keep = at < from || matches!(event, EditEvent::Cancel { .. });
            at += 1;
            keep
        });
        *s.applied = s.vals.events.len();
        if s.vals.events.len() <= from {
            *s.vals.shown_before_edits = None;
            return ValueEdit::default();
        }
    }
    let shown_before = s.vals.shown.clone();
    let Some(bind) = s.comp.bind_of() else {
        *s.vals.shown_before_edits = None;
        return ValueEdit::default();
    };
    let state = BindingState {
        events: &mut *s.vals.events,
        applied: &mut *s.applied,
        shown: &mut *s.vals.shown,
        mixed: &mut *s.vals.mixed,
        validity: &mut *s.validity,
        refused_set: &mut *s.refused_set,
        settled: &mut *s.settled,
        shown_before_edits: &mut *s.vals.shown_before_edits,
    };
    let edit = apply_binding(bind, &mut *s.vals.core, state, from, shown_before);
    if std::mem::take(&mut s.vals.core.retyped) {
        let shown = s.vals.shown.clone().map(|shown| shown as crate::contract::text::Shown);
        crate::contract::text::note_edited(s.vals.core.memory, s.vals.core.id, shown);
    }
    edit
}

/// The value the edit hooks left of a gesture's last proposal, with the gesture: one can begin while no hook is set.
#[derive(Clone)]
struct Accepted<V>(Option<(GestureId, V)>);

impl<V> Default for Accepted<V> {
    fn default() -> Self {
        Accepted(None)
    }
}

/// The app's edit hooks on the component, in one apply.
struct EditHooks<'p, V> {
    hooks: &'p Hooks,
    mods: Mods,
    /// What they left of a gesture's last proposal in an earlier pass.
    accepted: Option<(GestureId, V)>,
    /// What the hooks and the check left of the last proposal in this apply.
    proposed: Option<V>,
    /// That proposal as the control made it.
    raw: Option<V>,
}

impl<'p, V: Value> EditHooks<'p, V> {
    fn slot(core: &CxCore<'_>) -> egui::Id {
        crate::runtime::memory::sub(core.id, "hook_accepted")
    }

    /// `None` without a hook.
    fn of(core: &mut CxCore<'p>) -> Option<Self> {
        let hooks = core.resolved.hooks.filter(|hooks| hooks.asks_edit())?;
        let slot = Self::slot(core);
        Some(EditHooks {
            hooks,
            mods: crate::runtime::pointer::mods(&core.ctx),
            accepted: core.memory.recall::<Accepted<V>>(slot).0,
            proposed: None,
            raw: None,
        })
    }

    /// What the hooks left of the last proposal of gesture `id` in an earlier pass.
    fn accepted_in(&self, id: GestureId) -> Option<&V> {
        self.accepted.as_ref().filter(|(of, _)| *of == id).map(|(_, value)| value)
    }

    /// What the refused commit `event` leaves of a drag that ends: the last value the hooks let through, if it changed
    /// anything. The release of a pointer can bring a new value with it, which is refused as it is on the way there; a
    /// typed value refused at its end still gives back the value from before the edit.
    fn kept(&self, event: &EditEvent<V>, drag_ended: Option<GestureId>) -> Option<V> {
        let EditEvent::Commit { id, before, .. } = event else { return None };
        let last = self.proposed.as_ref().or_else(|| self.accepted_in(*id))?;
        (drag_ended == Some(*id) && *before != Mixed::Same(last.clone())).then(|| last.clone())
    }

    /// Asks the hooks about event `at`, whose value was `old` before it, then the binding's check.
    fn checked(&mut self, bind: &mut BindMut<'_, V>, core: &mut CxCore<'_>, (at, event): (usize, &mut EditEvent<V>), old: Option<&V>) -> Checked<V> {
        let (MadeBy { cause, mods }, step) = core.causes.get(at).copied().unwrap_or_default();
        let raw = if let EditEvent::Update { value, .. } = &*event { Some(value.clone()) } else { None };
        // A gesture's commit of its last proposal, or of what that left in an earlier pass, has been through the hooks: a
        // rule that depends on the value before would give another one the second time.
        let mut decided = false;
        if let EditEvent::Commit { after, .. } = &mut *event
            && self.raw.as_ref() == Some(&*after)
            && let Some(proposed) = &self.proposed
        {
            (*after, decided) = (proposed.clone(), true);
        }
        let settled =
            decided || matches!(&*event, EditEvent::Commit { id, after, .. } if self.proposed.is_none() && self.accepted_in(*id) == Some(after));
        let mut edited =
            if settled { Edited::Keep { changed: false } } else { ask_edit(self.hooks, event, old, cause, step, mods.unwrap_or(self.mods)) };
        if matches!(edited, Edited::Cancel)
            && let Some(last) = self.kept(event, core.drag_ended)
            && let EditEvent::Commit { after, .. } = &mut *event
        {
            (*after, edited) = (last, Edited::Keep { changed: true });
        }
        let corrected = matches!((&edited, &*event), (Edited::Keep { changed: true }, EditEvent::Update { value, .. }) if Some(value) != old);
        if cfg!(debug_assertions) && corrected && core.adopted && !core.settles_child {
            warn_of_correction(core.resolved.label);
        }
        core.retyped |= matches!(edited, Edited::Keep { changed: true }) && matches!(event, EditEvent::Update { .. }) && cause == EditCause::Typing;
        let checked = match edited {
            Edited::Keep { .. } => bind.checked(event),
            Edited::Cancel => Checked::Cancel,
            // The value stays, valid or not.
            Edited::Drop => Checked::Drop(old.map_or(Validity::Ok, |old| bind.validity(old))),
        };
        // A dropped event leaves the list, and its cause with it.
        let dropped = matches!(checked, Checked::Drop(_));
        if dropped && at < core.causes.len() {
            core.causes.remove(at);
        }
        match &*event {
            EditEvent::Update { value, .. } if !dropped => (self.proposed, self.raw) = (Some(value.clone()), raw),
            // Another gesture begins.
            EditEvent::Begin { .. } => (self.proposed, self.raw) = (None, None),
            _ => {}
        }
        checked
    }

    /// Keeps the last proposal of the apply, `last_update`, for the commit of a gesture that is still open after `last`.
    fn keep(&self, core: &mut CxCore<'_>, last: Option<&EditEvent<V>>, last_update: Option<&V>) {
        let open = match last {
            Some(EditEvent::Update { id, .. }) => last_update.map(|value| (*id, value.clone())),
            _ => None,
        };
        core.memory.shown::<Accepted<V>>(Self::slot(core)).0 = open;
    }
}

/// Tells the app, once per control, that its hook corrects an edit where that breaks the edit off.
#[cold]
fn warn_of_correction(label: &str) {
    crate::style::log_once(format!("before_edit:{label}"), || {
        log::warn!(
            "`before_edit` of {label:?} corrects an edit of a control it shows, which ends the drag or drops the typed text: set the rule \
             on the control inside, with a `Change` for the area"
        );
    });
}

/// The value the component holds before the next event: what the events before it left (`effective`), else what it showed
/// before the edits of the pass. `None` when that is mixed.
fn held_before<'v, V>(effective: Option<&'v Mixed<V>>, shown: Option<&'v (Option<Arc<V>>, bool)>) -> Option<&'v V> {
    match (effective, shown) {
        (Some(Mixed::Same(value)), _) => Some(value),
        (None, Some((shown, false))) => shown.as_deref(),
        _ => None,
    }
}

/// Mutable value state for the apply step, shared by components that bind the same value type.
struct BindingState<'a, V> {
    events: &'a mut Vec<EditEvent<V>>,
    applied: &'a mut usize,
    shown: &'a mut Option<Arc<V>>,
    mixed: &'a mut bool,
    validity: &'a mut Validity<V>,
    refused_set: &'a mut Option<Mixed<V>>,
    settled: &'a mut Option<Mixed<V>>,
    shown_before_edits: &'a mut Option<(Option<Arc<V>>, bool)>,
}

fn apply_binding<V: Value>(
    mut bind: BindMut<'_, V>,
    core: &mut CxCore<'_>,
    state: BindingState<'_, V>,
    from: usize,
    shown_before: Option<Arc<V>>,
) -> ValueEdit {
    let key = bind.key(core.id);
    let slot = gesture_key(core.id);
    let (mut emitted, mut began, mut landing, mut last_update) = (None, false, None, None);
    let (mut given, mut written) = (false, false);
    let shown_before_edits = state.shown_before_edits.take();
    // A `Set` or a proposal of this apply reached nothing.
    let (mut dropped_set, mut dropped_update) = (false, false);
    // The value the events checked so far left, which a later `Set` or `Begin` of the pass starts from: the component
    // queued them before any check, so a value the check replaced or refused may stand in their `before`.
    let mut effective: Option<Mixed<V>> = None;
    // A `Begin` this apply started from `effective`, whose `Commit` or `Cancel` starts from the same value, and whether
    // its gesture proposed a value.
    let mut begun = None;
    // The check's refusal of a `Set` of this apply that no later `Set` or `Commit` replaced: the component shows
    // `effective` again, and the refusal is its validity for the pass, so the app learns of it. A proposal, a cancel and
    // a commit that changes nothing replace no refused `Set`; `refused_set` carries the refusal to the pass's other apply.
    let mut refusal = None;
    let mut hooks = EditHooks::of(core);
    let hooked = hooks.is_some();
    // A cancel of this apply left the value mixed or empty.
    let mut emptied = false;
    let mut at = from;
    while at < state.events.len() {
        rebase(&mut state.events[at], effective.as_ref(), &mut begun);
        let checked = match &mut hooks {
            Some(hooks) => {
                let old = held_before(effective.as_ref(), shown_before_edits.as_ref());
                hooks.checked(&mut bind, core, (at, &mut state.events[at]), old)
            }
            None => bind.checked(&mut state.events[at]),
        };
        match checked {
            Checked::Keep => {}
            Checked::Cancel => {
                if let EditEvent::Commit { id, before, .. } = state.events[at].clone() {
                    state.events[at] = EditEvent::cancel(id, CancelReason::Refused, Some(before));
                    let dead = core.press_held();
                    let gesture = core.memory.shown::<Gesture<V>>(slot);
                    *gesture = gesture.ended(dead);
                }
            }
            Checked::Drop(validity) => {
                match state.events.remove(at) {
                    EditEvent::Set { before, .. } => {
                        dropped_set = true;
                        refusal = Some(validity);
                        let shown = &*effective.get_or_insert(before);
                        *state.refused_set = Some(state.settled.as_ref().unwrap_or(shown).clone());
                    }
                    EditEvent::Update { .. } => dropped_update = true,
                    _ => {}
                }
                *state.applied = state.events.len();
                continue;
            }
        }
        let event = &state.events[at];
        match event {
            EditEvent::Begin { before, .. } => {
                emitted = Some(before.clone());
                began = true;
            }
            EditEvent::Update { value, .. } => {
                last_update = Some(value.clone());
                if bind.writes(event) || bind.is_given() {
                    emitted = Some(Mixed::Same(value.clone()));
                }
            }
            _ => {}
        }
        // Every event that changes the value counts: a proposal, commit or set, and a cancel that restores.
        if bind.is_given()
            && let Some(value) = event.landed()
        {
            given |= bind.get() != Some(Mixed::Same(value.clone()));
        }
        written |= bind.apply(event) != Applied::Unchanged;
        if let Some(value) = event.landed() {
            landing = Some(value.clone());
            effective = Some(Mixed::Same(value.clone()));
            if replaces_refusal(event, state.refused_set.as_ref()) {
                refusal = None;
                *state.refused_set = None;
            }
        } else if let EditEvent::Cancel { before: Some(Mixed::Mixed), .. } = event {
            // A cancel back to a mixed value, which `rebase` may have set, or to an empty kept value.
            (landing, effective, emptied) = (None, Some(Mixed::Mixed), true);
            *state.shown = None;
            *state.mixed = !bind.is_kept();
        }
        settle(event, effective.as_ref(), state.refused_set, state.settled);
        at += 1;
    }
    if let Some(hooks) = hooks.filter(|_| at > from) {
        hooks.keep(core, state.events.last(), last_update.as_ref());
    }
    // The given value of the pass a gesture began in, for step 4's host-change comparison next pass.
    let given_now = if began && bind.is_given() { bind.get() } else { None };
    let gesture = core.memory.shown::<Gesture<V>>(slot);
    if let Some((id, before, _)) = begun
        && gesture.is_running()
        && gesture.id == id
    {
        gesture.before = Some(before);
    }
    let (running, watched) = (gesture.is_running().then_some(gesture.id), gesture.watched);
    if running.is_some() {
        crate::runtime::edit::note_running(&core.ctx);
    }
    if gesture.is_running() {
        gesture.emitted = emitted.or(gesture.emitted.take());
        gesture.last_given = given_now.or(gesture.last_given.take());
        gesture.answered |= hooked && (last_update.is_some() || dropped_update);
        // A value the check replaced is the gesture's proposal, so the next pass shows it.
        if let Some(value) = last_update {
            gesture.proposal = Some(value);
        } else if dropped_update {
            gesture.proposal = None;
        }
    }
    // The owner's eviction while the gesture runs ends it as removed (7.2).
    if running.is_some() || watched {
        gesture.watched = running.is_some();
        let ctx = core.ctx.clone();
        let watch = core.memory.shown::<crate::runtime::edit::RemovalWatch>(slot);
        match running {
            Some(id) => watch.arm(&ctx, id),
            None => watch.disarm(),
        }
    }
    if let Some(value) = landing {
        if bind.is_kept() {
            let id = core.id;
            // After a refused `Set`, the shown value holds the refused candidate, so the kept value is compared with the
            // value shown before the edits were queued. A cancel has restored the shown value by now, while the slot can
            // still hold the proposal an earlier pass stored.
            let before = match (dropped_set, &shown_before_edits) {
                (true, Some((before, _))) => before,
                _ => &*state.shown,
            };
            written |= before.as_deref() != Some(&value) || bind.kept(&mut *core.memory, id, &*state.shown).as_deref() != Some(&value);
            bind.keep(&mut *core.memory, id, value.clone());
        }
        *state.shown = Some(Arc::new(value));
        *state.mixed = false;
    } else if bind.is_kept() && emptied {
        // A cancel left the kept value empty, and its slot may still hold a proposal an earlier pass stored.
        written |= bind.clear_kept(&mut *core.memory, core.id);
    } else if dropped_update && let Some((before, mixed)) = &shown_before_edits {
        // The refused proposal showed at once; the control shows what it held.
        (*state.shown, *state.mixed) = (before.clone(), *mixed);
    }
    if let (Some(refusal), Some(before)) = (refusal, effective) {
        // A kept value is never mixed: a `Mixed` before is a kept binding that held nothing yet.
        (*state.shown, *state.mixed) = match before {
            Mixed::Same(value) => (Some(Arc::new(value)), false),
            Mixed::Mixed => (None, !bind.is_kept()),
        };
        *state.validity = refusal;
    } else if state.refused_set.is_none()
        && let Some(value) = state.shown.as_deref()
    {
        *state.validity = bind.validity(value);
    }
    // After a refused `Set`, `shown_before` holds the value `set` showed before the check, so the change counts from the
    // value shown before the first of the events was queued, which earlier measures of the pass saw.
    let shown = match (dropped_set || dropped_update, shown_before_edits) {
        (true, Some((before, mixed))) => state.shown.as_deref() != before.as_deref() || *state.mixed != mixed,
        _ => state.shown.as_deref() != shown_before.as_deref(),
    };
    ValueEdit { key, given, written, shown }
}

/// Whether the landed `event` replaces the refusal of a `Set` over the value `refused_over`: an accepted `Set` does, and a
/// `Commit` does unless its gesture began and ended at that value.
fn replaces_refusal<V: Value>(event: &EditEvent<V>, refused_over: Option<&Mixed<V>>) -> bool {
    match event {
        EditEvent::Set { .. } => true,
        EditEvent::Commit { before, after, .. } => refused_over != Some(before) || !matches!(before, Mixed::Same(before) if before == after),
        _ => false,
    }
}

/// Notes in `settled` the value a `Set`, `Commit` or `Cancel` left. A cancel leaves a refusal standing over the value it
/// restored.
fn settle<V: Value>(event: &EditEvent<V>, effective: Option<&Mixed<V>>, refused_over: &mut Option<Mixed<V>>, settled: &mut Option<Mixed<V>>) {
    if matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. } | EditEvent::Cancel { before: None, .. }) {
        return;
    }
    *settled = effective.cloned();
    if let (EditEvent::Cancel { before: Some(before), .. }, Some(refused_over)) = (event, refused_over) {
        refused_over.clone_from(before);
    }
}

/// Starts a `Set` or `Begin` from `effective`, the value the earlier events of the apply left. Tracks the rebased
/// `Begin` and any proposal in `begun`, so its `Commit` or `Cancel` starts from the same value, and a commit with no
/// proposal holds it.
fn rebase<V: Value>(event: &mut EditEvent<V>, effective: Option<&Mixed<V>>, begun: &mut Option<(GestureId, Mixed<V>, bool)>) {
    match event {
        EditEvent::Set { before, .. } => {
            if let Some(effective) = effective {
                before.clone_from(effective);
            }
        }
        EditEvent::Begin { id, before, .. } => {
            if let Some(effective) = effective {
                before.clone_from(effective);
                *begun = Some((*id, effective.clone(), false));
            }
        }
        EditEvent::Update { id, .. } => {
            if let Some((gesture, _, proposed)) = begun.as_mut()
                && gesture == id
            {
                *proposed = true;
            }
        }
        EditEvent::Commit { id, before, after, .. } => {
            if let Some((gesture, began, proposed)) = begun.as_ref()
                && gesture == id
            {
                before.clone_from(began);
                if !*proposed {
                    match began {
                        Mixed::Same(value) => after.clone_from(value),
                        Mixed::Mixed => *event = EditEvent::cancel(*id, CancelReason::Dismissed, Some(Mixed::Mixed)),
                    }
                }
            }
        }
        EditEvent::Cancel { id, before: Some(before), .. } => {
            if let Some((gesture, began, _)) = begun.as_ref()
                && gesture == id
            {
                before.clone_from(began);
            }
        }
        _ => {}
    }
}

/// The rerun an edit asks for, so every value shown is current in the frame it changes: a written value another
/// component read earlier in the pass, in a real or a measuring run; or a shown value whose size the earlier measures
/// of this component took from the old value. A leaf measures itself again at each room and proposal it was measured
/// at and asks only when a size differs; a body, whose measure runs its content, asks when any measuring run read the
/// value. A given value has no read record, so its edit asks for no rerun: the component shows the edit itself, and
/// the app's other views of the value show it in the next frame, which the edit requests: the app writes the edit into
/// its model, and the memoized views whose props hold that model run.
pub(crate) fn rerun_after_edit(
    p: &mut dyn ErasedPass<'_>,
    style: &dyn StyleView,
    edit: ValueEdit,
    input: &MeasureIn<'_>,
    resolved: &Resolved<'_>,
    leaf: bool,
) {
    if edit.given {
        p.core_ref().ctx.request_repaint();
        return;
    }
    let Some(key) = edit.key.filter(|_| edit.written || edit.shown) else { return };
    let (ctx, id) = (p.core_ref().ctx.clone(), p.core_ref().id);
    if edit.written {
        crate::runtime::lazy::note_edit(&ctx, key);
    }
    let earlier = reads::earlier(&ctx, key, id);
    if edit.written && earlier.other {
        log::debug!(target: sizing::RERUN_LOG, "{id:?} wrote {key:?}, which another component read earlier in the pass");
        return sizing::request_discard(&ctx, sizing::Rerun::Edit);
    }
    let resized = if leaf {
        earlier.samples.iter().any(|sample| {
            let input = MeasureIn { ui: input.ui, env: input.env, proposal: sample.proposal, room: sample.room };
            measure(style, &input, p.measure_content(&input, resolved).0, Vec2::ZERO, resolved) != sample.took
        })
    } else {
        earlier.measured
    };
    if resized {
        log::debug!(target: sizing::RERUN_LOG, "{id:?} changed {key:?}, which an earlier measure in the pass took its size from");
        sizing::request_discard(&ctx, sizing::Rerun::Edit);
    }
}
