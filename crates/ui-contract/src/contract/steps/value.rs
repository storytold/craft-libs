//! Step 4, value: the shown value and its copies.

use crate::contract::cx::{block_canceled_wheel_run, gesture_key};
use crate::contract::values::reuse_arc;
use crate::contract::{BindMut, Component, ValueOf};
use crate::runtime::commands::{CommandKind, ResolvedCommand};
use crate::runtime::memory::MemoryStage;
use crate::runtime::motion::StateTweens;
use craft_behavior::{CancelReason, EditEvent, Gesture, Mixed, Value};
use egui::{Context, Id};
use std::sync::Arc;

/// What a component showed last pass, in one shown slot under its id: the shown copy of its value, the
/// `(hovered, focus_visible)` that `PartsCx::hovered` and `focus_visible` read, whether it was enabled, and its eased
/// hover, press and on.
pub(crate) struct Shown<V> {
    pub copy: Option<Arc<V>>,
    pub state: ShownState,
}

/// The part of a `Shown` record that does not depend on the value type.
#[derive(Clone, Default)]
pub(crate) struct ShownState {
    pub last_state: (bool, bool),
    /// Keep the keyboard indication and its part while painted focus fades out.
    pub focus_paint: (bool, Option<craft_behavior::PartRef>),
    /// A pointer click on the control, while the pointer has stayed over it since.
    pub clicked_over: bool,
    /// Whether the component was enabled; `None` before its first pass.
    pub enabled: Option<bool>,
    pub tweens: Option<StateTweens>,
    pub ring: Option<crate::runtime::motion::Tween<f32>>,
}

impl<V> Clone for Shown<V> {
    fn clone(&self) -> Self {
        Shown { copy: self.copy.clone(), state: self.state.clone() }
    }
}

impl<V> Default for Shown<V> {
    fn default() -> Self {
        Shown { copy: None, state: ShownState::default() }
    }
}

/// What step 4 reads: the shown value, whether the binding is mixed, and the `Cancel` of a gesture step 4 ended.
pub(crate) struct ValueStep<V> {
    pub value: Option<Arc<V>>,
    pub mixed: bool,
    pub cancelled: Option<EditEvent<V>>,
}

/// The held copy when `v` equals it, else a new copy.
fn reuse_or_new<V: Value>(held: &Option<Arc<V>>, v: V) -> Arc<V> {
    match held {
        Some(held) if **held == v => held.clone(),
        _ => Arc::new(v),
    }
}

/// The value of a `bool` component that has no binding of its own and is bound to a toggle or radio command: the
/// command's `checked` state, as a given value (10.4).
fn command_given<V: Value>(command: Option<&ResolvedCommand>) -> Option<V> {
    let command = command.filter(|command| matches!(command.kind, CommandKind::Toggle | CommandKind::Radio { .. }))?;
    let checked = command.checked?;
    (&checked as &dyn std::any::Any).downcast_ref::<V>().cloned()
}

/// The two component-specific operations used while resolving a shown value.
trait ValueSource<V: Value> {
    fn binding(&mut self) -> Option<BindMut<'_, V>>;
    fn matches_host(&self, proposed: &V, host: &V) -> bool;
}

impl<C: Component> ValueSource<ValueOf<C>> for C {
    #[inline(never)]
    fn binding(&mut self) -> Option<BindMut<'_, ValueOf<C>>> {
        self.bind()
    }

    #[inline(never)]
    fn matches_host(&self, proposed: &ValueOf<C>, host: &ValueOf<C>) -> bool {
        self.same_value(proposed, host)
    }
}

/// Whether a value is unequal to itself, as a NaN is.
fn unordered<V: PartialEq>(value: &V) -> bool {
    let same = value;
    value != same
}

/// Step 4, value: the shown value is the running gesture's proposal, else the binding's value. The one shown copy is
/// replaced only when the binding differs from it. A gesture ends here when `cancel_all` ran, or when the app changed the
/// value under it, unless the gesture follows the host (`Cx::follow_host`) and the value answers its last update. The
/// rest of a wheel gesture whose run ends here changes nothing.
pub(crate) fn value<C: Component>(comp: &mut C, stage: &mut MemoryStage, id: Id, command: Option<&ResolvedCommand>) -> ValueStep<ValueOf<C>> {
    resolve_value(comp, stage, id, command)
}

#[inline(never)]
fn resolve_value<V: Value>(comp: &mut dyn ValueSource<V>, stage: &mut MemoryStage, id: Id, command: Option<&ResolvedCommand>) -> ValueStep<V> {
    let held = stage.shown::<Shown<V>>(id).copy.clone();
    let slot = gesture_key(id);
    let (serial, all_reason) = crate::runtime::edit::latest(stage.ctx());
    let mut cancelled = None;
    if stage.shown::<Gesture<V>>(slot).is_running() {
        // A component not shown for a pass, by a run or a replay of one, loses its press at the end hook; its running gesture
        // ends here, the first pass it is shown again.
        let removed = !crate::runtime::memory::shown_last_pass(stage.ctx(), id);
        // A typing run cut short by the removal is forgotten: its text reached the binding as it was typed, and the value
        // from before it may be long stale by the time the component is shown again.
        let typing_cut_short = removed && crate::contract::text::run_open(stage, id);
        // `(given, value)` of a binding the app owns; a kept binding reads none.
        let host = comp.binding().and_then(|bind| Some((bind.is_given(), bind.get()?)));
        let gesture = stage.shown::<Gesture<V>>(slot);
        let answers = std::mem::take(&mut gesture.awaits_host) && gesture.follows_host;
        let reason = match all_reason.filter(|_| serial > gesture.cancel_seen) {
            _ if removed => Some(CancelReason::Removed),
            Some(reason) => Some(reason),
            None => {
                // A given source: the app changed it when it differs from last pass's given value and from the last value
                // emitted, so an app that applies only `Commit` keeps its drag. Any other source: it differs from the
                // last value an apply step wrote, or from the value the gesture began with while none was written. A mixed
                // value differs from every single value and equals another mixed one. Two given values that hold a NaN never
                // compare equal, so the component says whether they are the same.
                let changed = host.as_ref().is_some_and(|(given, value)| {
                    let moved = !given
                        || gesture.last_given.as_ref().is_some_and(|last| match (last, value) {
                            (Mixed::Same(last), Mixed::Same(value)) if unordered(last) && unordered(value) => !comp.matches_host(last, value),
                            _ => last != value,
                        });
                    moved
                        && gesture.emitted.as_ref().is_some_and(|emitted| match (emitted, value) {
                            (Mixed::Same(emitted), Mixed::Same(value)) => !comp.matches_host(emitted, value),
                            (Mixed::Mixed, Mixed::Mixed) => false,
                            _ => true,
                        })
                });
                match &host {
                    // The first value read after an update is what the host made of it: the gesture goes on from there.
                    Some((_, Mixed::Same(value))) if changed && answers => {
                        gesture.proposal = Some(value.clone());
                        gesture.reported = Some(value.clone());
                        gesture.emitted = Some(Mixed::Same(value.clone()));
                        None
                    }
                    _ => changed.then_some(CancelReason::HostChanged),
                }
            }
        };
        if let (Some((true, value)), None) = (&host, reason) {
            gesture.last_given = Some(value.clone());
        }
        if let Some(reason) = reason {
            // The document moved under the gesture, so there is nothing to restore; nor for a typing run cut short.
            let before = gesture.before.clone().filter(|_| !reason.document_moved() && !typing_cut_short);
            cancelled = Some(EditEvent::cancel(gesture.id, reason, before));
            let wheel = gesture.wheel;
            *gesture = gesture.ended(true);
            if wheel {
                block_canceled_wheel_run(stage, id);
            }
        }
    }
    stage.shown::<Gesture<V>>(slot).cancel_seen = serial;
    let proposal = stage.shown::<Gesture<V>>(slot).proposal.clone();
    // A binding equal to the held copy is not read: no clone, no new copy.
    let bound = comp.binding().map(|bind| {
        let unchanged = held.as_deref().is_some_and(|held| bind.shown_matches(held));
        let got = if unchanged { None } else { bind.get() };
        (unchanged, got, bind.is_kept())
    });
    let mut out = ValueStep { value: None, mixed: false, cancelled };
    match (proposal, bound) {
        (Some(proposal), _) => out.value = Some(reuse_or_new(&held, proposal)),
        (None, Some((true, ..))) => out.value = held.clone(),
        (None, Some((false, Some(Mixed::Same(value)), ..))) => out.value = Some(Arc::new(value)),
        (None, Some((false, Some(Mixed::Mixed), ..))) => out.mixed = true,
        // A kept binding with a `SaveKey` reads the saved tier, one without reads session memory under the id.
        (None, Some((false, None, _))) => {
            out.value = comp.binding().and_then(|bind| bind.kept(stage, id, &held));
        }
        (None, None) => out.value = command_given::<V>(command).map(|value| reuse_arc(&held, &value)),
    }
    let shown = &mut stage.shown::<Shown<V>>(id).copy;
    let same = match (&*shown, &out.value) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !same {
        *shown = out.value.clone();
    }
    out
}

/// The shown value for measuring and faces: reads the binding, applies nothing, opens no stage. A kept binding reads
/// shown memory.
/// Returns the value and whether the binding is mixed.
pub(crate) fn peek_value<C: Component>(comp: &mut C, ctx: &Context, id: Id, command: Option<&ResolvedCommand>) -> (Option<Arc<ValueOf<C>>>, bool) {
    let held = MemoryStage::peek::<Shown<ValueOf<C>>>(ctx, id).copy;
    let Some(bind) = comp.bind() else {
        let given = command_given::<ValueOf<C>>(command).map(|value| reuse_arc(&held, &value));
        return (given.or(held), false);
    };
    if held.as_deref().is_some_and(|held| bind.shown_matches(held)) {
        return (held, false);
    }
    match bind.get() {
        Some(Mixed::Same(value)) => (Some(Arc::new(value)), false),
        Some(Mixed::Mixed) => (None, true),
        None => (held, false),
    }
}
