//! `ValueDrag`: the drag maths of sliders, dials, scrubbing number fields and rulers, written once (8.7).

use crate::flow::Axis;
use crate::press::{PressPhase, PressState};
use emath::Pos2;
use std::ops::{Range, RangeInclusive};

/// A modifier that changes continuous pointer-drag sensitivity. It does not remap input or keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragModifier {
    /// Alt (Option).
    Alt,
    /// Shift.
    Shift,
    /// Control.
    Control,
    /// The platform's command modifier.
    Command,
}

impl DragModifier {
    fn held(self, press: &PressState) -> bool {
        match self {
            Self::Alt => press.mods.alt,
            Self::Shift => press.mods.shift,
            Self::Control => press.mods.ctrl,
            Self::Command => press.mods.cmd,
        }
    }
}

/// The pointer-only fine/coarse bindings of a continuous drag. Fine wins when both bindings match.
/// Unbound modifiers leave travel normal. Defaults retain Alt fine, Shift coarse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DragModifiers {
    fine: Option<DragModifier>,
    coarse: Option<DragModifier>,
}

impl DragModifiers {
    /// Selects the fine and coarse bindings; `None` disables that binding.
    pub const fn new(fine: Option<DragModifier>, coarse: Option<DragModifier>) -> Self {
        Self { fine, coarse }
    }
}

impl Default for DragModifiers {
    fn default() -> Self {
        Self::new(Some(DragModifier::Alt), Some(DragModifier::Shift))
    }
}

/// How the pointer's position along the axis becomes a value.
#[derive(Clone, Debug, PartialEq)]
enum Mapping {
    /// The pointer position on a track from `track.start` to `track.end` along the axis, in layer points.
    Absolute { track: Range<f32> },
    /// Value units per point of travel from where the press began.
    Relative { rate: f64 },
}

/// Turns a press into a value. Components set it as data and call [`ValueDrag::value`] in `update`.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueDrag {
    mapping: Mapping,
    axis: Axis,
    range: RangeInclusive<f64>,
    hold_pointer: bool,
    fine: f64,
    coarse: Option<f64>,
    modifiers: DragModifiers,
}

/// The factor Alt (Option) applies to travel when a drag sets none.
const FINE: f64 = 0.1;

impl ValueDrag {
    /// The value follows the pointer on `track`: `range.start()` at `track.start`, `range.end()` at `track.end`.
    /// A track whose `start` lies after its `end` runs backwards, as a vertical slider's does, and a range whose start
    /// exceeds its end maps the track the other way; the value stays within the range either way.
    pub fn absolute(track: Range<f32>, range: RangeInclusive<f64>) -> Self {
        ValueDrag {
            mapping: Mapping::Absolute { track },
            axis: Axis::X,
            range,
            hold_pointer: false,
            fine: FINE,
            coarse: None,
            modifiers: DragModifiers::default(),
        }
    }

    /// The value changes by `rate` units per point of travel from the press. Vertical travel upwards increases it.
    pub fn relative(rate: f64, range: RangeInclusive<f64>) -> Self {
        ValueDrag {
            mapping: Mapping::Relative { rate },
            axis: Axis::X,
            range,
            hold_pointer: false,
            fine: FINE,
            coarse: None,
            modifiers: DragModifiers::default(),
        }
    }

    /// The axis the pointer travels on; the default is horizontal.
    pub const fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    /// The factor Alt (Option) applies to travel.
    pub const fn fine(mut self, factor: f64) -> Self {
        self.fine = factor;
        self
    }

    /// The factor Shift applies to travel. A drag sets none by default: on an absolute drag such as a slider's a
    /// larger step has no meaning, so Shift changes nothing.
    pub const fn coarse(mut self, factor: f64) -> Self {
        self.coarse = Some(factor);
        self
    }

    /// Selects pointer fine/coarse bindings without changing keyboard or wheel behavior.
    pub const fn modifiers(mut self, modifiers: DragModifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    /// Holds the pointer while the drag runs: hidden, its motion endless so no window edge stops the drag, and back at
    /// the press point when it ends. The component asks for the hold on each pass of the drag.
    pub const fn hold_pointer(mut self, on: bool) -> Self {
        self.hold_pointer = on;
        self
    }

    /// Whether the drag holds the pointer while it runs.
    pub const fn holds_pointer(&self) -> bool {
        self.hold_pointer
    }

    /// The value the press gives, `None` while it gives none: before a drag starts, and after a cancel. `start` is the
    /// value when the drag began. Horizontal travel mirrors when `rtl`.
    pub fn value(&self, start: f64, press: &PressState, rtl: bool) -> Option<f64> {
        let (origin, pos) = match press.phase {
            PressPhase::DragStart { start, pos } | PressPhase::Drag { start, pos, .. } | PressPhase::Release { start, pos, .. } => {
                (start.origin, pos)
            }
            _ => return None,
        };
        let fine = if self.modifiers.fine.is_some_and(|binding| binding.held(press)) {
            self.fine
        } else if self.modifiers.coarse.is_some_and(|binding| binding.held(press)) {
            self.coarse.unwrap_or(1.0)
        } else {
            1.0
        };
        let raw = match &self.mapping {
            Mapping::Absolute { track } => {
                let at = |point: Pos2| self.on_track(point, track, rtl);
                if fine == 1.0 { at(pos) } else { start + (at(pos) - at(origin)) * fine }
            }
            Mapping::Relative { rate } => {
                let (from, to) = (self.along(origin), self.along(pos));
                let travel = match self.axis {
                    Axis::X if rtl => from - to,
                    Axis::X => to - from,
                    Axis::Y => from - to,
                };
                let travel = f64::from(travel);
                start + travel * rate * fine
            }
        };
        Some(self.fit(raw))
    }

    /// The value at `pos` on an absolute drag's track, in the range: what a press there sets. `None` for a relative
    /// drag, whose value comes from travel, not from a place. Horizontal travel mirrors when `rtl`.
    pub fn at(&self, pos: Pos2, rtl: bool) -> Option<f64> {
        match &self.mapping {
            Mapping::Absolute { track } => Some(self.fit(self.on_track(pos, track, rtl))),
            Mapping::Relative { .. } => None,
        }
    }

    /// The value at `point` on `track`, before it is kept in the range.
    fn on_track(&self, point: Pos2, track: &Range<f32>, rtl: bool) -> f64 {
        self.fraction(point, track, rtl) * (self.range.end() - self.range.start()) + self.range.start()
    }

    fn along(&self, point: Pos2) -> f32 {
        match self.axis {
            Axis::X => point.x,
            Axis::Y => point.y,
        }
    }

    /// Where along the track `point` lies, 0 at its start and 1 at its end, mirrored under `rtl` on the horizontal axis.
    fn fraction(&self, point: Pos2, track: &Range<f32>, rtl: bool) -> f64 {
        let span = track.end - track.start;
        let x = if self.axis == Axis::X && rtl { track.start + track.end - self.along(point) } else { self.along(point) };
        if span == 0.0 { 0.0 } else { f64::from((x - track.start) / span) }
    }

    fn fit(&self, value: f64) -> f64 {
        let (low, high) = (self.range.start().min(*self.range.end()), self.range.start().max(*self.range.end()));
        value.clamp(low, high)
    }
}

/// `value` moved by whole periods into `low..low + period`, as a wrapping slider or dial holds it. A period that is
/// not finite and positive leaves the value as it is.
pub fn wrap_value(value: f64, low: f64, period: f64) -> f64 {
    if !(period.is_finite() && period > 0.0) {
        return value;
    }
    low + (value - low).rem_euclid(period)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::press::{PointerButton, PressStart};
    use craft_keymap::Mods;
    use emath::{Vec2, pos2};

    #[test]
    fn pointer_modifier_policy_preserves_defaults_and_raw_modifiers() {
        let base = ValueDrag::relative(1.0, -1000.0..=1000.0).coarse(10.0);
        let mut both = Mods::ALT;
        both.shift = true;
        for (mods, expected) in [(Mods::NONE, 20.0), (Mods::SHIFT, 200.0), (Mods::ALT, 2.0), (both, 2.0)] {
            let press = drag(pos2(0.0, 0.0), pos2(20.0, 0.0), mods);
            assert_eq!(base.value(0.0, &press, false), Some(expected));
            assert_eq!(press.mods, mods);
        }
    }

    #[test]
    fn pointer_modifier_policy_selects_shift_fine_and_alt_normal() {
        let base = ValueDrag::relative(1.0, -1000.0..=1000.0).coarse(10.0).modifiers(DragModifiers::new(Some(DragModifier::Shift), None));
        let mut both = Mods::ALT;
        both.shift = true;
        for (mods, expected) in [(Mods::NONE, 20.0), (Mods::SHIFT, 2.0), (Mods::ALT, 20.0), (both, 2.0)] {
            let press = drag(pos2(0.0, 0.0), pos2(20.0, 0.0), mods);
            assert_eq!(base.value(0.0, &press, false), Some(expected));
            assert_eq!(press.mods, mods);
        }
    }

    #[test]
    fn pointer_modifier_policy_unbound_and_overlapping_bindings_are_explicit() {
        let base = ValueDrag::relative(1.0, -1000.0..=1000.0).coarse(10.0);
        let shift = drag(pos2(0.0, 0.0), pos2(20.0, 0.0), Mods::SHIFT);
        assert_eq!(base.clone().modifiers(DragModifiers::new(None, None)).value(0.0, &shift, false), Some(20.0));
        assert_eq!(base.modifiers(DragModifiers::new(Some(DragModifier::Shift), Some(DragModifier::Shift))).value(0.0, &shift, false), Some(2.0));
    }

    fn drag(from: Pos2, to: Pos2, mods: Mods) -> PressState {
        let start = PressStart::new(from, PointerButton::Primary, 0.0, 1);
        PressState::new(PressPhase::Drag { start, pos: to, delta: Vec2::ZERO }).mods(mods)
    }

    #[test]
    fn wrap_value_brings_values_into_one_period() {
        assert_eq!(wrap_value(-10.0, 0.0, 360.0), 350.0);
        assert_eq!(wrap_value(5.0, 0.0, 0.0), 5.0, "a period of 0 leaves the value, not NaN");
    }
}
