//! Free-standing popups: their open slots and the pass's registry, handles, the `Overlays` trait and hover dwell.

use super::opener::{Opening, Trigger, secondary_release_in};
use crate::contract::cx::CxCore;
use crate::contract::{BindMut, Component, Cx};
use crate::runtime::access::PopupShown;
use crate::runtime::egui::areas::{self};
use crate::runtime::frame;
use crate::runtime::memory::{MemoryStage, sub};
use crate::runtime::overlay::{self, CloseReason};
use crate::runtime::pass_state;
use craft_behavior::Intent;
use craft_behavior::{EditEvent, Mixed};
use egui::{Context, Id, IdMap, IdSet, ViewportIdMap};

/// An id and a name; `Copy`, never a snapshot of the open state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupHandle {
    pub(super) id: Id,
    pub(super) name: &'static str,
}

impl PopupHandle {
    pub(crate) fn new(opener: Id, name: &'static str) -> Self {
        PopupHandle { id: sub(opener, ("popup", name)), name }
    }

    /// The popup of the repeat `index` of this name: a component with one popup per part or per entry gives each its
    /// own. Index 0 is the handle `cx.popup(name)` returns. `open`, `close`, `is_open` and `trigger` register the
    /// popup for the pass, so a handle derived in `update` needs no separate registration.
    #[must_use]
    pub fn at(self, index: usize) -> PopupHandle {
        match index {
            0 => self,
            _ => PopupHandle { id: sub(self.id, ("at", index)), name: self.name },
        }
    }

    pub(super) fn registered(self, core: &CxCore<'_>) {
        register(&core.ctx, core.id, self.id);
    }

    /// The popup's id: its open state's and its entry in the layer stack.
    pub fn id(self) -> Id {
        self.id
    }

    /// The name given to `cx.popup`.
    pub fn name(self) -> &'static str {
        self.name
    }
}

/// The open slot of a popup, in its opener's memory stage: the one owner of the popup's open state.
#[derive(Clone, Copy, Default)]
struct OpenSlot(bool);

/// The value a popup's open binding held after the last pass, to tell a change made outside from the popup's own.
#[derive(Clone, Copy, Default)]
struct BoundOpen(Option<bool>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OpenOp {
    Toggle,
    Open,
    Close,
}

/// Popups registered this pass, the open changes waiting for step 15 and the popups shown this pass.
#[derive(Default)]
pub(crate) struct Popups {
    /// What each owner registered and showed, by the owner: a component reads and resets only its own record.
    owners: IdMap<Owned>,
    pending: Vec<(Id, OpenOp)>,
    /// Each layer's first opener and the opener that fired.
    pub(super) opened_by: IdMap<(Id, (Id, Trigger, Opening))>,
    /// The popups a pointer press or click on a toggling part opened, until a toggle opens or closes them otherwise or
    /// their layer hides: an `Initial::FirstUnlessPointed` layer then leaves the focus where it was.
    pointed: IdSet,
    /// The popups whose layer is a container running now (`OverlayUi::show_container`), innermost last.
    pub(super) layers: Vec<PopupLayer>,
    visits: Visits,
    /// The popup shown last in each viewport by an opener that opens it under the pointer (`HoverOpen`).
    pub(super) hover_shown: ViewportIdMap<Id>,
}

/// How many registry entries the bookkeeping has looked at; counted with the `testing` feature only.
#[derive(Default)]
struct Visits(#[cfg(feature = "testing")] u64);

impl Visits {
    fn add(&mut self, entries: usize) {
        #[cfg(feature = "testing")]
        {
            self.0 += entries as u64;
        }
        #[cfg(not(feature = "testing"))]
        let _ = entries;
    }
}

/// One owner's popups in this pass.
#[derive(Default)]
struct Owned {
    /// The popups it registered, in the order it registered them.
    registered: Vec<Id>,
    /// Whether it showed one of them open.
    shown: bool,
    /// Every popup it showed or kept closed, for the anchor's access node.
    anchors: Vec<PopupShown>,
}

impl Popups {
    /// Records `popup`, open or closed, among the popups `owner` showed this pass.
    pub(super) fn anchor(&mut self, owner: Id, popup: PopupShown) {
        self.owners.entry(owner).or_default().anchors.push(popup);
    }

    /// Records that `owner` showed a popup open this pass.
    pub(super) fn mark_shown(&mut self, owner: Id) {
        self.owners.entry(owner).or_default().shown = true;
    }
}

/// A popup shown as a container's layer, while the container runs: the popup's open state, which the container takes
/// as its own, and the close the container decided, which `OverlayUi::show_container` records as the popup's.
#[derive(Clone, Copy)]
pub(super) struct PopupLayer {
    pub(super) id: Id,
    pub(super) open: bool,
    pub(super) closed: Option<CloseReason>,
}

/// The open state of the popup whose layer is the container `id`, while `OverlayUi::show_container` runs it; `None`
/// for a container that is no popup's layer.
pub(crate) fn popup_layer_open(ctx: &Context, id: Id) -> Option<bool> {
    with_popups(ctx, |popups| popups.layers.iter().rev().find(|layer| layer.id == id).map(|layer| layer.open))
}

/// The container `id` closed, and why. When it is a popup's layer, the popup closes for the same reason; any other
/// container is not recorded.
pub(crate) fn note_layer_closed(ctx: &Context, id: Id, why: CloseReason) {
    with_popups(ctx, |popups| {
        if let Some(layer) = popups.layers.iter_mut().rev().find(|layer| layer.id == id) {
            layer.closed.get_or_insert(why);
        }
    });
}

pub(super) fn with_popups<R>(ctx: &Context, f: impl FnOnce(&mut Popups) -> R) -> R {
    pass_state::with::<Popups, _>(ctx, f)
}

/// How many registry entries the popup bookkeeping of `ctx` has looked at.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn registry_visits(ctx: &Context) -> u64 {
    with_popups(ctx, |popups| popups.visits.0)
}

/// Step 8b, before the text part runs: the popups `owner` registers are registered again.
pub(crate) fn begin_owner(ctx: &Context, owner: Id) {
    with_popups(ctx, |popups| {
        // The record is cleared in place and keeps its capacity.
        if let Some(owned) = popups.owners.get_mut(&owner) {
            popups.visits.add(owned.registered.len() + owned.anchors.len());
            owned.registered.clear();
            owned.shown = false;
            owned.anchors.clear();
        }
    });
}

/// Has the records of owners and layers dropped once their shown life ends; called where one is added.
pub(super) fn drop_with_owners(ctx: &Context) {
    crate::runtime::memory::register_ended_hook(ctx, std::any::TypeId::of::<Popups>(), forget_owners);
}

/// Drops the records of `owners`, whose shown life ended (`memory::evict`, `memory::end_shown`).
fn forget_owners(ctx: &Context, owners: &IdSet) {
    with_popups(ctx, |popups| {
        for owner in owners {
            popups.owners.remove(owner);
            popups.opened_by.remove(owner);
            popups.pointed.remove(owner);
        }
    });
}

/// How many popup owner, layer opener and pointer opening records `ctx` holds.
#[cfg(feature = "testing")]
pub(crate) fn owner_records(ctx: &Context) -> usize {
    with_popups(ctx, |popups| popups.owners.len() + popups.opened_by.len() + popups.pointed.len())
}

fn register(ctx: &Context, owner: Id, popup: Id) {
    drop_with_owners(ctx);
    with_popups(ctx, |popups| {
        let owned = popups.owners.entry(owner).or_default();
        popups.visits.add(owned.registered.len());
        if !owned.registered.contains(&popup) {
            owned.registered.push(popup);
        }
    });
}

/// The popups `owner` registered this pass, in the order it registered them.
fn registered_by(ctx: &Context, owner: Id) -> Vec<Id> {
    with_popups(ctx, |popups| {
        let registered = popups.owners.get(&owner).map_or(&[][..], |owned| &owned.registered);
        popups.visits.add(registered.len());
        registered.to_vec()
    })
}

/// Notes how a toggle of `popup` in this pass went: `pointed` when a pointer press or click on the toggling part opened
/// it; a toggle that closes it, or opens it by key or accessibility action, notes false.
pub(super) fn note_pointed(ctx: &Context, popup: Id, pointed: bool) {
    drop_with_owners(ctx);
    with_popups(ctx, |popups| {
        if pointed {
            popups.pointed.insert(popup);
        } else {
            popups.pointed.remove(&popup);
        }
    });
}

/// Whether a pointer press or click on a toggling part opened `popup`, the layer of the same id.
pub(super) fn pointed(ctx: &Context, popup: Id) -> bool {
    with_popups(ctx, |popups| popups.pointed.contains(&popup))
}

/// Clears how the hidden layer opened.
pub(super) fn forget_opening(ctx: &Context, layer: Id) {
    with_popups(ctx, |popups| {
        popups.pointed.remove(&layer);
        popups.opened_by.remove(&layer);
    });
}

pub(super) fn queue(ctx: &Context, popup: Id, op: OpenOp) {
    with_popups(ctx, |popups| popups.pending.push((popup, op)));
}

fn folded(ctx: &Context, popup: Id, slot: bool) -> bool {
    with_popups(ctx, |popups| {
        popups.pending.iter().filter(|(id, _)| *id == popup).fold(slot, |open, (_, op)| match op {
            OpenOp::Toggle => !open,
            OpenOp::Open => true,
            OpenOp::Close => false,
        })
    })
}

/// Whether `popup` is open in this pass: its slot with the changes queued so far applied.
fn open_now(stage: &mut MemoryStage, popup: Id) -> bool {
    let slot = stage.shown::<OpenSlot>(popup).0;
    folded(&stage.ctx().clone(), popup, slot)
}

/// The popups of `owner` in this pass, open or closed, for the anchor's access node.
pub(crate) fn popups_shown(ctx: &Context, owner: Id) -> Vec<PopupShown> {
    with_popups(ctx, |popups| {
        let anchors = popups.owners.get(&owner).map_or(&[][..], |owned| &owned.anchors);
        popups.visits.add(anchors.len());
        anchors.to_vec()
    })
}

/// Whether a popup of `owner` was shown in this pass; step 12 reads it as the `OPEN` flag.
pub(crate) fn popup_shown(ctx: &Context, owner: Id) -> bool {
    with_popups(ctx, |popups| popups.owners.get(&owner).is_some_and(|owned| owned.shown))
}

/// Step 10: the open state of every popup `owner` registered, with the closes `request_close` queued applied.
pub(crate) fn open_map(stage: &mut MemoryStage, owner: Id) -> IdMap<bool> {
    let ctx = stage.ctx().clone();
    registered_by(&ctx, owner)
        .into_iter()
        .map(|popup| {
            // A popup that reads closed took its end already: one waiting since an earlier frame is not for the opening
            // queued in this pass.
            if overlay::close_ends(&ctx, popup) && !stage.shown::<OpenSlot>(popup).0 {
                overlay::forget_closes_before(&ctx, popup, crate::runtime::egui::pass::root_frame_nr(&ctx));
            }
            if overlay::take_close(&ctx, popup).is_some() {
                queue(&ctx, popup, OpenOp::Close);
            }
            (popup, open_now(stage, popup))
        })
        .collect()
}

/// Step 10, after the hook: the closes `show` decided become queued changes that step 15 writes.
pub(crate) fn apply_closes(ctx: &Context, closed: Vec<(Id, CloseReason)>) {
    for (popup, _) in closed {
        queue(ctx, popup, OpenOp::Close);
    }
}

/// Step 15: writes the open slots of the popups `owner` registered, then forgets the queued changes.
pub(crate) fn write_open(stage: &mut MemoryStage, owner: Id) {
    let ctx = stage.ctx().clone();
    for popup in registered_by(&ctx, owner) {
        let open = open_now(stage, popup);
        stage.shown::<OpenSlot>(popup).0 = open;
        crate::runtime::focus::note_popup(&ctx, popup, open);
        with_popups(&ctx, |popups| popups.pending.retain(|(id, _)| *id != popup));
    }
}

/// Closes at once, with no exit fade, every popup of the running viewport and any popup whose content a panic left
/// unfinished in this pass. The content runs again only after something opens the popup anew. Modal layers, windows and
/// toasts stay, and so does a popup of another window that the running one was opened from. A popup whose caller holds
/// its open state writes the close there when it next runs, within eight frames, which run at once: an app that shows
/// something else in place of its UI for longer clears the open values it holds.
///
/// A host that catches a panic around its whole UI and goes on calls it before the next pass: [`overlay::close_popups`]
/// lets a popup fade out, and content that panics would do so again in each pass of the fade.
pub fn end_popups(ctx: &Context) {
    let ended = overlay::end_popups(ctx);
    // The open changes that no owner wrote and the layers whose containers did not finish go too. A closed popup keeps
    // its change, which may be the close its owner has yet to write.
    with_popups(ctx, |popups| {
        popups.pending.retain(|(id, _)| ended.get(id) != Some(&true));
        popups.layers.retain(|layer| !ended.contains_key(&layer.id));
    });
}

/// Whether a close of [`end_popups`] waits for the popup `index` of the name `name` of the component `opener`
/// ([`PopupHandle::ended`]), for a component that shows under another id than it did when that popup opened.
#[doc(hidden)]
pub fn popup_ended(ctx: &Context, opener: Id, name: &'static str, index: usize) -> bool {
    overlay::close_ends(ctx, PopupHandle::new(opener, name).at(index).id)
}

/// The seconds a press must be held for `Trigger::Hold`.
pub const HOLD: f64 = 0.5;

/// The `Cx` trait that registers popups.
pub trait Overlays {
    /// Registers the popup `name` of this component for this pass and returns its handle. A component registers every
    /// popup its `overlay` hook shows in `update` or earlier; inside `overlay` the call only fetches the handle.
    fn popup(&mut self, name: &'static str) -> PopupHandle;
}

impl Overlays for CxCore<'_> {
    fn popup(&mut self, name: &'static str) -> PopupHandle {
        let handle = PopupHandle::new(self.id, name);
        handle.registered(self);
        handle
    }
}

impl<C: Component> Overlays for Cx<'_, C> {
    fn popup(&mut self, name: &'static str) -> PopupHandle {
        self.core.popup(name)
    }
}

impl PopupHandle {
    /// Toggles or opens the popup from `trigger` at step 9, as the pass's pending open change.
    pub fn trigger<C: Component>(self, trigger: Trigger, cx: &mut Cx<'_, C>) {
        self.trigger_with_hold(trigger, None, cx);
    }

    /// Opens after a primary press has lasted `seconds`; any other press keeps the default hold delay, as do other
    /// triggers and ordinary `Trigger::Hold` callers. A duration that is negative, not finite or too long for a [`Duration`] uses the
    /// default hold delay.
    ///
    /// [`Duration`]: std::time::Duration
    pub fn trigger_hold<C: Component>(self, seconds: f64, cx: &mut Cx<'_, C>) {
        let seconds = if std::time::Duration::try_from_secs_f64(seconds).is_ok() { seconds } else { HOLD };
        self.trigger_with_hold(Trigger::Hold, Some(seconds), cx);
    }

    /// `hold` is a caller's own hold delay for a primary press; other presses and `None` use the shared default.
    fn trigger_with_hold<C: Component>(self, trigger: Trigger, hold: Option<f64>, cx: &mut Cx<'_, C>) {
        debug_assert!(C::OVERLAYS, "`{}` hosts a popup but sets `OVERLAYS = false`", std::any::type_name::<C>());
        self.registered(cx.core);
        let core = &mut cx.core;
        let ctx = core.ctx.clone();
        let resting = core.response.hovered() || core.focus.visible;
        if trigger == Trigger::Context {
            crate::runtime::egui::access::offer_context_menu(&ctx, core.id);
        }
        let toggled = match trigger {
            // A key held on the opener toggles the popup at its press; the repeats would open and close it by turns.
            Trigger::Click => core.activation.is_some_and(|activation| !activation.repeat),
            Trigger::Press => {
                matches!(core.press.phase, craft_behavior::PressPhase::Down { start, .. } if start.button == craft_behavior::PointerButton::Primary)
                    || (core.response.enabled() && secondary_release_in(&core.response))
            }
            Trigger::Context => core.intents.take(Intent::ContextMenu) || (core.response.enabled() && crate::contract::steps::secondary_click(core)),
            Trigger::Hover => self.dwell(&ctx, core.memory, "dwell", resting, crate::contract::tooltip::DELAY),
            Trigger::Hold => {
                let phase = core.press.phase;
                match hold {
                    // A caller's hold counts only while the button is down: a dwell that comes due again on the
                    // release pass would reopen a flyout the release closes.
                    Some(hold) => {
                        let primary = phase.start().is_some_and(|start| start.button == craft_behavior::PointerButton::Primary);
                        self.dwell(&ctx, core.memory, "dwell", phase.button_down(), if primary { hold } else { HOLD })
                    }
                    None => self.dwell(&ctx, core.memory, "dwell", phase.is_press(), HOLD),
                }
            }
            Trigger::Manual => false,
        };
        // A repeat is the opener's activation too, so it does not close the popups around the opener.
        if trigger == Trigger::Click && core.activation.is_some() {
            overlay::claim_activation(&ctx, core.id);
        }
        if toggled {
            queue(&ctx, self.id, if matches!(trigger, Trigger::Click | Trigger::Press) { OpenOp::Toggle } else { OpenOp::Open });
        } else if trigger != Trigger::Manual && core.intents.take(Intent::Open) {
            queue(&ctx, self.id, OpenOp::Open);
        } else if trigger == Trigger::Hover && open_now(core.memory, self.id) {
            // The pointer may cross the gap between the opener and the popup: the popup closes after a grace period
            // with the pointer on neither.
            let over = resting || pointer_in_popup(&ctx, self.id);
            if self.dwell(&ctx, core.memory, "leave", !over, crate::contract::tooltip::GRACE) {
                // Only an open popup runs this timer: the close ends it, so the next opening starts it afresh.
                self.dwell(&ctx, core.memory, "leave", false, crate::contract::tooltip::GRACE);
                queue(&ctx, self.id, OpenOp::Close);
            }
        }
    }

    fn dwell(self, ctx: &Context, stage: &mut MemoryStage, name: &'static str, held: bool, delay: f64) -> bool {
        dwell(ctx, stage, self.id, name, held, delay)
    }

    /// Queues an open that step 15 writes. For `Trigger::Manual` this and the binding are the only ways it opens.
    pub fn open<C: Component>(self, cx: &mut Cx<'_, C>) {
        debug_assert!(C::OVERLAYS, "`{}` hosts a popup but sets `OVERLAYS = false`", std::any::type_name::<C>());
        self.open_in(cx.core);
    }

    pub(super) fn open_in(self, core: &CxCore<'_>) {
        self.registered(core);
        queue(&core.ctx, self.id, OpenOp::Open);
    }

    /// Queues a close; step 15 writes the slot, so this pass still shows the popup open.
    pub fn close<C: Component>(self, cx: &mut Cx<'_, C>) {
        debug_assert!(C::OVERLAYS, "`{}` hosts a popup but sets `OVERLAYS = false`", std::any::type_name::<C>());
        self.close_in(cx.core);
    }

    /// Queues a close like [`close`](Self::close); when the popup is open, the memoized view around the component also
    /// runs once more. For a close no pointer, press or focus on the view follows (a release away from the view and the
    /// popup), whose next passes would otherwise replay the run that showed the popup open.
    pub fn close_and_refresh<C: Component>(self, cx: &mut Cx<'_, C>) {
        if self.is_open_in(cx.core) {
            frame::request_repaint(&cx.core.ctx);
        }
        self.close(cx);
    }

    pub(super) fn close_in(self, core: &CxCore<'_>) {
        self.registered(core);
        queue(&core.ctx, self.id, OpenOp::Close);
    }

    /// Whether a toggle, `open` or `close` queued in this pass leaves the popup's open state different from the
    /// state the pass began with. Valid from step 9.
    pub fn changed<C: Component>(self, cx: &mut Cx<'_, C>) -> bool {
        self.registered(cx.core);
        let began = cx.core.memory.shown::<OpenSlot>(self.id).0;
        open_now(cx.core.memory, self.id) != began
    }

    /// Whether [`end_popups`] closed the popup and its owner takes that close in this pass. A component that keeps which
    /// of its popups is open in a value of its own clears the value here and opens nothing from it: the popup would else
    /// open again from the value it still holds. [`bind_open`](Self::bind_open) does so itself. Valid in `update`.
    pub fn ended<C: Component>(self, cx: &mut Cx<'_, C>) -> bool {
        self.registered(cx.core);
        overlay::close_ends(&cx.core.ctx, self.id)
    }

    /// Binds the popup's open state to `open`: call it in `update`, after the toggles and closes the component
    /// queues. A change of the bound value since the last pass opens or closes the popup through the open slot; an
    /// open state that differs from the bound value is written to it. A value the bind refuses to take (a given one)
    /// never forces the popup. Returns whether the popup is open in this pass.
    pub fn bind_open<C: Component>(self, cx: &mut Cx<'_, C>, mut open: BindMut<'_, bool>) -> bool {
        self.registered(cx.core);
        let began = cx.core.memory.shown::<OpenSlot>(self.id).0;
        let seen = cx.core.memory.session::<BoundOpen>(sub(self.id, "bound")).0.unwrap_or(began);
        let held = match open.read(cx) {
            Some(Mixed::Same(held)) => Some(held),
            _ => None,
        };
        if let Some(held) = held
            && held != seen
            // The panic behind a waiting close can have lost the slots of the owner's run, so the open value the caller
            // still holds looks new here: it is closed below, not opened again.
            && !(held && overlay::close_ends(&cx.core.ctx, self.id))
        {
            queue(&cx.core.ctx, self.id, if held { OpenOp::Open } else { OpenOp::Close });
        }
        // Step 10 takes the close `end_popups` left for an open popup; the caller's value gets it here, in the same run.
        let ended = began && overlay::close_ends(&cx.core.ctx, self.id);
        let now = !ended && open_now(cx.core.memory, self.id);
        let mut seen = held;
        if let Some(held) = held
            && held != now
        {
            let label = cx.core.label_arc();
            if open.write(cx, &EditEvent::set(Mixed::Same(held), now, label, None)) {
                seen = Some(now);
            }
        }
        cx.core.memory.session::<BoundOpen>(sub(self.id, "bound")).0 = seen;
        now
    }

    /// Whether the popup is open in this pass: valid from step 8, with the changes queued so far applied.
    pub fn is_open<C: Component>(self, cx: &mut Cx<'_, C>) -> bool {
        debug_assert!(C::OVERLAYS, "`{}` hosts a popup but sets `OVERLAYS = false`", std::any::type_name::<C>());
        self.is_open_in(cx.core)
    }

    /// [`is_open_in`](Self::is_open_in) for a stage that only reads: it registers nothing.
    pub(crate) fn is_open_at(self, stage: &MemoryStage) -> bool {
        folded(stage.ctx(), self.id, stage.recall::<OpenSlot>(self.id).0)
    }

    pub(crate) fn is_open_in(self, core: &mut CxCore<'_>) -> bool {
        self.registered(core);
        open_now(core.memory, self.id)
    }
}

/// Whether the pointer is over the shown layer `popup`: a hover popup stays while the pointer is on it.
fn pointer_in_popup(ctx: &Context, popup: Id) -> bool {
    let shown = overlay::entry(ctx, popup);
    shown.zip(areas::pointer_pos(ctx)).is_some_and(|(entry, at)| entry.rect.contains(at))
}

/// Where a dwell stands: not held, held since a time, or come due in the stretch that is still held.
#[derive(Clone, Copy, Default)]
enum Dwell {
    #[default]
    Idle,
    Since(f64),
    Fired,
}

/// Whether `held` has lasted `delay` seconds, timed in the slot `name` of `id`: true in the pass it comes due, then
/// false until `held` ends and starts again. It asks for a pass at the deadline and for none once it fired, so a
/// pointer resting on an opener costs one frame for the whole rest, not one every `delay`.
pub(crate) fn dwell(ctx: &Context, stage: &mut MemoryStage, id: Id, name: &'static str, held: bool, delay: f64) -> bool {
    let now = frame::clock(ctx);
    let state = stage.shown::<Dwell>(sub(id, name));
    if !held {
        *state = Dwell::Idle;
        return false;
    }
    let start = match *state {
        Dwell::Fired => return false,
        Dwell::Since(start) => start,
        Dwell::Idle => now,
    };
    let due = start + delay;
    if now >= due {
        *state = Dwell::Fired;
        return true;
    }
    *state = Dwell::Since(start);
    crate::runtime::egui::repaint::request_after(ctx, crate::runtime::egui::pass::current_viewport(ctx), due - now);
    false
}

impl From<PopupHandle> for Id {
    fn from(popup: PopupHandle) -> Id {
        popup.id
    }
}
