//! The one hold-until-release press of the audio widgets: pads, clip slots and piano keys call it.

use std::hash::Hash;

use craft_behavior::{PointerButton, PressPhase, PressState};
use craft_keymap::Key;
use craft_ui::runtime::keys;
use egui::{Pos2, Rect, Vec2};

/// The keys that strike the lead while held: Enter, and Space where the host's Space activates its lead.
const STRIKE_KEYS: [Key; 2] = [Key::Enter, Key::Space];

/// Reads a press as a strike and a release, once each however long the hold. Each host calls [`Momentary::read`] once per
/// pass from its update step and maps the events to its own output. It keeps nothing between passes: each pass reads the
/// keys from the press's origin, position and movement.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Momentary {
    slides: bool,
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

    /// The strikes and releases of this pass. `delta` is the pass's pointer movement, `key_at` the key under a point and
    /// its rect, `lead` the lead member and its rect, and `activated` whether Enter or Space activated the lead.
    ///
    /// The pointer strikes once in the pass of its `Down` and releases once on its `Release` or `Cancel`; the press
    /// machine reports each of those phases in one pass only, so a hold of any length gives one of each. A pass run
    /// again in the same frame has no input: its phase is `Held` or `Drag` with no movement, and it reports nothing.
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
        delta: Vec2,
        key_at: impl Fn(Pos2) -> Option<(K, Rect)>,
        lead: Option<(K, Rect)>,
        activated: bool,
    ) -> Vec<MomentaryEvent<K>> {
        let mut events = Vec::new();
        self.pointer(ctx, press, delta, &key_at, &mut events);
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
        ctx: &egui::Context,
        press: &PressState,
        delta: Vec2,
        key_at: &impl Fn(Pos2) -> Option<(K, Rect)>,
        out: &mut Vec<MomentaryEvent<K>>,
    ) {
        let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { return };
        match press.phase {
            PressPhase::Down { .. } => {
                if let Some((key, rect)) = key_at(start.origin) {
                    out.push(MomentaryEvent::Strike { key, at: across(rect, start.origin) });
                }
            }
            // The passes between `Down` and `DragStart` stay within slop of the origin and change no key.
            PressPhase::DragStart { pos, .. } if self.slides => slide(key_at, start.origin, pos, out),
            PressPhase::Drag { pos, .. } if self.slides => slide(key_at, pos - delta, pos, out),
            PressPhase::Release { pos, .. } => {
                let at = if self.slides { pos } else { start.origin };
                if let Some((key, _)) = key_at(at) {
                    out.push(MomentaryEvent::Release(key));
                }
            }
            PressPhase::Cancel { .. } => {
                // `PressPhase::Cancel` carries no position and `PressState` keeps none, so a sliding press that moved
                // past slop finds the key it holds under egui's latest pointer position: the one read here that the
                // press state does not give. A press that never passed slop still holds the key at its origin.
                let moved = self.slides && press.passed_slop();
                let at = if moved { ctx.pointer_latest_pos().unwrap_or(start.origin) } else { start.origin };
                if let Some((key, _)) = key_at(at) {
                    out.push(MomentaryEvent::Release(key));
                }
            }
            _ => {}
        }
    }
}

/// A sliding press that moved from `from` to `to` this pass: the key left is released and the key reached struck, in
/// that order; nothing when both points are on one key, or both on none.
fn slide<K: Clone + Eq>(key_at: &impl Fn(Pos2) -> Option<(K, Rect)>, from: Pos2, to: Pos2, out: &mut Vec<MomentaryEvent<K>>) {
    let (was, now) = (key_at(from), key_at(to));
    if was.as_ref().map(|(key, _)| key) == now.as_ref().map(|(key, _)| key) {
        return;
    }
    if let Some((key, _)) = was {
        out.push(MomentaryEvent::Release(key));
    }
    if let Some((key, rect)) = now {
        out.push(MomentaryEvent::Strike { key, at: across(rect, to) });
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
