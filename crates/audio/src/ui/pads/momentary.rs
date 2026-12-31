//! The one hold-until-release press of the audio widgets: pads, clip slots and piano keys call it.

use std::hash::Hash;

use craft_behavior::{PointerButton, PressPhase, PressState};
use craft_keymap::Key;
use craft_ui::runtime::keys;
use egui::{Pos2, Rect, Vec2};

/// The keys that strike the lead while held: Enter, and Space where the host's Space activates its lead.
const STRIKE_KEYS: [Key; 2] = [Key::Enter, Key::Space];

/// Reads a press as a strike and a release, once each however long the hold. Each host calls [`Momentary::read`] once per
/// pass from its update step and maps the events to its own output. The key the pointer holds is the host's to keep
/// between passes ([`Struck`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Momentary {
    slides: bool,
}

/// The key the pointer struck and has not released, kept by the host in its session memory. The release names this key,
/// not one looked up where the button came up: the press may drift onto another key within slop, or move onto it in the
/// pass of its release.
#[derive(Clone, Debug)]
pub(crate) struct Struck<K>(Option<K>);

impl<K> Default for Struck<K> {
    fn default() -> Self {
        Struck(None)
    }
}

/// One strike or release of a key.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MomentaryEvent<K> {
    /// The key was struck, `at` 0..1 across its rect.
    Strike {
        /// The key.
        key: K,
        /// Where across the key's rect.
        at: Vec2,
    },
    /// The key was released.
    Release(K),
}

impl Momentary {
    /// A reader whose struck key is the one under the press's origin for the whole hold.
    pub(crate) fn new() -> Self {
        Momentary { slides: false }
    }

    /// Sets whether a drag onto another key releases the key held and strikes the new one.
    pub(crate) fn slides(mut self, on: bool) -> Self {
        self.slides = on;
        self
    }

    /// The strikes and releases of this pass. `struck` is the host's kept key, `key_at` the key under a point and its
    /// rect, `lead` the lead member and its rect, and `activated` whether Enter or Space activated the lead.
    ///
    /// The pointer strikes once in the pass of its `Down` and releases that key once on its `Release` or `Cancel`; the
    /// press machine reports each of those phases in one pass only, so a hold of any length gives one of each. A pass
    /// run again in the same frame has no input: its phase is `Held` or `Drag` with no movement, and it reports nothing.
    /// A press that is gone without either phase releases its key in the next pass that reads none.
    ///
    /// A key strikes the lead at its centre in the pass of a fresh key press (an auto-repeat activates nothing new) and
    /// releases it on the key's release. An activation with no key down and none released in the pass (an assistive
    /// technology's click) strikes and releases at once, since no key-up will follow it. A release of Enter or Space
    /// releases the lead: a host whose keys move the lead hands each move to [`Momentary::lead_moved`], so the lead is
    /// the key that Enter or Space holds.
    pub(crate) fn read<K: Clone + Eq + Hash>(
        &self,
        ctx: &egui::Context,
        press: &PressState,
        struck: &mut Struck<K>,
        key_at: impl Fn(Pos2) -> Option<(K, Rect)>,
        lead: Option<(K, Rect)>,
        activated: bool,
    ) -> Vec<MomentaryEvent<K>> {
        let mut events = Vec::new();
        self.pointer(press, struck, &key_at, &mut events);
        keyed(ctx, lead, activated, &mut events);
        events
    }

    /// The strike that follows the lead: the host's keys moved its lead from `from` to `to` in this pass. While Enter or
    /// Space is down, the key left is released and the key reached struck at its centre, in that order, so the key that
    /// comes up later releases the key it holds. Nothing while no strike key is down, or when both ends are one key.
    /// A host calls it before [`Momentary::read`], whose key release then names the new lead.
    pub(crate) fn lead_moved<K: Clone + Eq>(&self, ctx: &egui::Context, from: Option<K>, to: Option<K>) -> Vec<MomentaryEvent<K>> {
        let mut events = Vec::new();
        if from == to || !STRIKE_KEYS.iter().any(|held| keys::key_down(ctx, *held)) {
            return events;
        }
        if let Some(key) = from {
            events.push(MomentaryEvent::Release(key));
        }
        if let Some(key) = to {
            events.push(MomentaryEvent::Strike { key, at: Vec2::splat(0.5) });
        }
        events
    }

    /// The pointer's strikes and releases this pass, primary button only: a secondary press asks for a menu.
    fn pointer<K: Clone + Eq>(
        &self,
        press: &PressState,
        Struck(struck): &mut Struck<K>,
        key_at: &impl Fn(Pos2) -> Option<(K, Rect)>,
        out: &mut Vec<MomentaryEvent<K>>,
    ) {
        let primary = press.phase.start().is_some_and(|start| start.button == PointerButton::Primary);
        let (ends, reached) = match press.phase {
            PressPhase::Down { start, .. } if primary => (true, Some(start.origin)),
            PressPhase::DragStart { pos, .. } if primary && self.slides => (false, Some(pos)),
            PressPhase::Drag { pos, delta, .. } if primary && self.slides && delta != Vec2::ZERO => (false, Some(pos)),
            PressPhase::Held { .. } | PressPhase::DragStart { .. } | PressPhase::Drag { .. } if primary => return,
            // A release, a cancel, or no primary press at all.
            _ => (true, None),
        };
        let next = reached.and_then(|at| key_at(at).map(|(key, rect)| (key, across(rect, at))));
        if !ends && struck.as_ref() == next.as_ref().map(|(key, _)| key) {
            return;
        }
        out.extend(struck.take().map(MomentaryEvent::Release));
        if let Some((key, at)) = next {
            *struck = Some(key.clone());
            out.push(MomentaryEvent::Strike { key, at });
        }
    }
}

/// The keys' strike and release of the lead this pass.
fn keyed<K: Clone>(ctx: &egui::Context, lead: Option<(K, Rect)>, activated: bool, out: &mut Vec<MomentaryEvent<K>>) {
    let Some((key, _)) = lead else { return };
    let released = STRIKE_KEYS.iter().any(|held| keys::release(ctx, *held).is_some());
    let held = STRIKE_KEYS.iter().any(|held| keys::key_down(ctx, *held));
    if activated {
        let untracked = !held && !released;
        if fresh_key_press(ctx) || untracked {
            out.push(MomentaryEvent::Strike { key: key.clone(), at: Vec2::splat(0.5) });
        }
        if untracked {
            out.push(MomentaryEvent::Release(key.clone()));
        }
    }
    if released {
        out.push(MomentaryEvent::Release(key));
    }
}

/// Whether this pass holds a press of Enter or Space that is not an auto-repeat. A held key repeats its key-down while
/// its key-up stays single; a repeat that activates the lead again must not strike it again.
fn fresh_key_press(ctx: &egui::Context) -> bool {
    keys::pass_events(ctx)
        .iter()
        .any(|(_, event)| matches!(event, egui::Event::Key { key: egui::Key::Enter | egui::Key::Space, pressed: true, repeat: false, .. }))
}

/// Where `point` lies across `rect`, 0..1 on each axis with y up, held inside the rect.
fn across(rect: Rect, point: Pos2) -> Vec2 {
    let share = |from: f32, length: f32| if length > 0.0 { (from / length).clamp(0.0, 1.0) } else { 0.5 };
    Vec2::new(share(point.x - rect.left(), rect.width()), share(rect.bottom() - point.y, rect.height()))
}
