//! The one hold-until-release press of the audio widgets: pads, clip slots and piano keys call it.

use std::hash::Hash;

use craft_behavior::PressState;
use egui::{Pos2, Rect, Vec2};

/// Reads a press as a strike and a release, once each however long the hold. Each host calls [`Momentary::read`] once per
/// pass from its update step and maps the events to its own output. It keeps nothing between passes: each pass reads the
/// keys from the press's origin, position and movement.
#[derive(Clone, Copy, Debug, Default)]
#[allow(dead_code)] // P3(rack-mixer-w5): sp.S14
pub(crate) struct Momentary {
    slides: bool,
}

/// One strike or release of a key.
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)] // P3(rack-mixer-w5): sp.S14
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

#[allow(dead_code)] // P3(rack-mixer-w5): sp.S14
impl Momentary {
    /// A reader whose struck key is the one under the press's origin for the whole hold.
    pub(crate) fn new() -> Self {
        todo!("sp.S14")
    }

    /// Sets whether a drag onto another key releases the key held and strikes the new one.
    pub(crate) fn slides(self, on: bool) -> Self {
        let _ = on;
        todo!("sp.S14")
    }

    /// The strikes and releases of this pass. `delta` is the pass's pointer movement, `key_at` the key under a point and
    /// its rect, `lead` the lead member and its rect, and `activated` whether Enter or Space activated the lead.
    pub(crate) fn read<K: Clone + Eq + Hash>(
        &self,
        ctx: &egui::Context,
        press: &PressState,
        delta: Vec2,
        key_at: impl Fn(Pos2) -> Option<(K, Rect)>,
        lead: Option<(K, Rect)>,
        activated: bool,
    ) -> Vec<MomentaryEvent<K>> {
        let _ = (ctx, press, delta, key_at, lead, activated);
        todo!("sp.S14")
    }
}
