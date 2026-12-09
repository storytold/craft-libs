//! `ValueDrag`: the drag maths of sliders, dials, scrubbing number fields and rulers, written once (8.7).

use crate::flow::Axis;
use crate::press::{PressPhase, PressState};
use emath::{Pos2, Rect, Vec2};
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
    warp: bool,
    hide_cursor: bool,
    fine: f64,
    coarse: Option<f64>,
    modifiers: DragModifiers,
    accelerates: bool,
}

/// The pointer speed, in points per second, up to which an accelerated drag moves at its normal rate.
const ACCEL_FLOOR: f64 = 300.0;

/// The pointer speed, in points per second, at which an accelerated drag reaches its cap.
const ACCEL_CEILING: f64 = 1500.0;

/// The most an accelerated drag multiplies its rate by.
const ACCEL_CAP: f64 = 4.0;

/// The factor a drag whose pointer moves at `speed` points per second multiplies its rate by: 1 up to 300, rising
/// linearly to 4 at 1500 and staying there. A speed that is not finite and positive gives 1.
pub fn acceleration_factor(speed: f64) -> f64 {
    if !(speed.is_finite() && speed > ACCEL_FLOOR) {
        return 1.0;
    }
    let along = ((speed - ACCEL_FLOOR) / (ACCEL_CEILING - ACCEL_FLOOR)).min(1.0);
    1.0 + (ACCEL_CAP - 1.0) * along
}

/// The factor Alt (Option) applies to travel when a drag sets none.
const FINE: f64 = 0.1;

/// How close to an edge of the window, in points, the pointer warps.
const EDGE: f32 = 2.0;

/// How far from the far edge the pointer lands after a warp: outside the zone that warps.
const LANDING: f32 = 2.0 * EDGE;

impl ValueDrag {
    /// The value follows the pointer on `track`: `range.start()` at `track.start`, `range.end()` at `track.end`.
    /// A track whose `start` lies after its `end` runs backwards, as a vertical slider's does, and a range whose start
    /// exceeds its end maps the track the other way; the value stays within the range either way.
    pub fn absolute(track: Range<f32>, range: RangeInclusive<f64>) -> Self {
        ValueDrag {
            mapping: Mapping::Absolute { track },
            axis: Axis::X,
            range,
            warp: false,
            hide_cursor: false,
            fine: FINE,
            coarse: None,
            modifiers: DragModifiers::default(),
            accelerates: false,
        }
    }

    /// The value changes by `rate` units per point of travel from the press. Vertical travel upwards increases it.
    pub fn relative(rate: f64, range: RangeInclusive<f64>) -> Self {
        ValueDrag {
            mapping: Mapping::Relative { rate },
            axis: Axis::X,
            range,
            warp: false,
            hide_cursor: false,
            fine: FINE,
            coarse: None,
            modifiers: DragModifiers::default(),
            accelerates: false,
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

    /// Warps the pointer to the other side of the window when the drag reaches an edge, so the drag has no end
    /// ([`ValueDrag::warp_by`], [`DragWarp`]). It sets no wrap of the value.
    pub const fn warp(mut self, on: bool) -> Self {
        self.warp = on;
        self
    }

    /// Hides the pointer while the drag runs, as a scrub does that warps the pointer.
    pub const fn hide_cursor(mut self, on: bool) -> Self {
        self.hide_cursor = on;
        self
    }

    /// Opts a relative drag in to velocity acceleration ([`DragAccel`], [`ValueDrag::value_accelerated`]): travel counts
    /// for more the faster the pointer moves. Off by default; an absolute drag ignores it.
    pub const fn accelerate(mut self, on: bool) -> Self {
        self.accelerates = on;
        self
    }

    /// Whether the drag accelerates with the pointer's speed.
    pub const fn accelerates(&self) -> bool {
        self.accelerates && matches!(self.mapping, Mapping::Relative { .. })
    }

    /// Whether the pointer warps at a window edge.
    pub const fn warps(&self) -> bool {
        self.warp
    }

    /// Whether the pointer is hidden while the drag runs.
    pub const fn hides_cursor(&self) -> bool {
        self.hide_cursor
    }

    /// How far to move the pointer when the drag at `pos` has reached an edge of `bounds` on the drag's axis: to
    /// the far side, inside the zone that warps. `None` away from the edges and for a drag that does not warp.
    pub fn warp_by(&self, pos: Pos2, bounds: Rect) -> Option<Vec2> {
        if !self.warp {
            return None;
        }
        let (at, min, max) = match self.axis {
            Axis::X => (pos.x, bounds.min.x, bounds.max.x),
            Axis::Y => (pos.y, bounds.min.y, bounds.max.y),
        };
        let to = if at <= min + EDGE {
            max - LANDING
        } else if at >= max - EDGE {
            min + LANDING
        } else {
            return None;
        };
        Some(match self.axis {
            Axis::X => Vec2::new(to - at, 0.0),
            Axis::Y => Vec2::new(0.0, to - at),
        })
    }

    /// The value the press gives, `None` while it gives none: before a drag starts, and after a cancel. `start` is the
    /// value when the drag began. Horizontal travel mirrors when `rtl`.
    pub fn value(&self, start: f64, press: &PressState, rtl: bool) -> Option<f64> {
        self.value_shifted(start, press, rtl, Vec2::ZERO)
    }

    /// [`ValueDrag::value`] for a pointer that warped by `shift` in total ([`DragWarp::shift`]): the pointer
    /// counts as where it would be without the warps, so the value stays continuous across them.
    pub fn value_shifted(&self, start: f64, press: &PressState, rtl: bool, shift: Vec2) -> Option<f64> {
        Some(self.fit(self.raw_shifted(start, press, rtl, shift)?))
    }

    /// [`ValueDrag::value_shifted`] before the value is kept in the range: an accelerating drag adds its bonus to
    /// this, so the one `fit` at the end can still reach either bound.
    fn raw_shifted(&self, start: f64, press: &PressState, rtl: bool, shift: Vec2) -> Option<f64> {
        let (origin, pos) = match press.phase {
            PressPhase::DragStart { start, pos } | PressPhase::Drag { start, pos, .. } | PressPhase::Release { start, pos, .. } => {
                (start.origin, pos)
            }
            _ => return None,
        };
        let pos = pos - shift;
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
        Some(raw)
    }

    /// [`ValueDrag::value_shifted`] for a drag that accelerates: `accel` follows the pointer's speed from pass to pass
    /// and `time` is this pass's time in seconds. The factor applies on top of the Alt and Shift factors, and not on
    /// the first pass, which has no speed yet. A drag that does not accelerate gives what `value_shifted` gives.
    pub fn value_accelerated(&self, start: f64, press: &PressState, rtl: bool, shift: Vec2, accel: &mut DragAccel, time: f64) -> Option<f64> {
        let base = self.value_shifted(start, press, rtl, shift)?;
        let Mapping::Relative { rate } = &self.mapping else { return Some(base) };
        if !self.accelerates {
            return Some(base);
        }
        // The bonus goes on the unclamped value and `fit` runs once, on the total: adding it to the clamped base
        // would lose any travel past a bound, so the scrub could never reach that bound while a bonus stood.
        // The bonus is stored without a modifier factor and takes the one held on this pass, like the base:
        // a modifier pressed or released mid-drag rescales the whole bonus, not only the travel after it.
        let raw = self.raw_shifted(start, press, rtl, shift)?;
        let pos = match press.phase {
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } | PressPhase::Release { pos, .. } => pos - shift,
            _ => return None,
        };
        let along = f64::from(self.along(pos));
        match accel.last {
            None => accel.last = Some((along, time)),
            // A second pass in the same instant has no speed; its travel counts with the next pass.
            Some((last_along, last_time)) if time > last_time => {
                let sign = if self.axis == Axis::Y || rtl { -1.0 } else { 1.0 };
                let travel = (along - last_along) * sign;
                let factor = acceleration_factor((along - last_along).abs() / (time - last_time));
                accel.bonus += travel * rate * (factor - 1.0);
                accel.last = Some((along, time));
            }
            Some(_) => {}
        }
        Some(self.fit(raw + accel.bonus * self.modifier_factor(press)))
    }

    /// The factor the held modifiers apply to travel.
    fn modifier_factor(&self, press: &PressState) -> f64 {
        if self.modifiers.fine.is_some_and(|binding| binding.held(press)) {
            self.fine
        } else if self.modifiers.coarse.is_some_and(|binding| binding.held(press)) {
            self.coarse.unwrap_or(1.0)
        } else {
            1.0
        }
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

/// The pointer warps of one drag. The OS reports the pointer at its new place a frame after a warp, so a warp
/// counts once the pointer is seen there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DragWarp {
    shift: Vec2,
    sent: Option<(Pos2, Vec2)>,
}

impl DragWarp {
    /// The total warp so far, given the pointer `pos` of this pass. Pass it to [`ValueDrag::value_shifted`].
    pub fn shift(&mut self, pos: Pos2) -> Vec2 {
        if let Some((from, by)) = self.sent
            && (pos - (from + by)).length() < (pos - from).length()
        {
            self.shift += by;
            self.sent = None;
        }
        self.shift
    }

    /// Whether a warp waits for the pointer to show up at its new place: no second warp starts before it does.
    pub const fn pending(&self) -> bool {
        self.sent.is_some()
    }

    /// Records that the pointer at `from` was warped by `by`.
    pub fn sent(&mut self, from: Pos2, by: Vec2) {
        self.sent = Some((from, by));
    }
}

/// What an accelerating drag remembers between passes: the pointer's last sample and the value its speed has added.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DragAccel {
    last: Option<(f64, f64)>,
    bonus: f64,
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
    fn a_warped_scrub_keeps_its_value_continuous() {
        let scrub = ValueDrag::relative(1.0, 0.0..=1000.0).warp(true);
        let bounds = Rect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
        let origin = pos2(400.0, 100.0);
        let mut warp = DragWarp::default();
        let at = |warp: &mut DragWarp, pos: Pos2| scrub.value_shifted(100.0, &drag(origin, pos, Mods::NONE), false, warp.shift(pos));

        assert_eq!(at(&mut warp, pos2(450.0, 100.0)), Some(150.0));
        let edge = pos2(499.0, 100.0);
        assert_eq!(at(&mut warp, edge), Some(199.0));
        let by = scrub.warp_by(edge, bounds).expect("the pointer is at the right edge");
        assert_eq!(edge + by, pos2(LANDING, 100.0), "the pointer lands inside the left edge");
        warp.sent(edge, by);
        let landed = edge + by;
        assert_eq!(at(&mut warp, landed), Some(199.0), "the first pass at the new place continues from the value before the warp");
        assert_eq!(at(&mut warp, landed + Vec2::new(10.0, 0.0)), Some(209.0));
        assert_eq!(scrub.warp_by(pos2(250.0, 100.0), bounds), None, "no warp away from the edges");
        assert_eq!(ValueDrag::relative(1.0, 0.0..=1.0).warp_by(edge, bounds), None, "a drag that does not warp stays put");
    }

    #[test]
    fn acceleration_factor_is_flat_then_linear_then_capped() {
        assert_eq!(acceleration_factor(0.0), 1.0);
        assert_eq!(acceleration_factor(300.0), 1.0);
        assert_eq!(acceleration_factor(900.0), 2.5);
        assert_eq!(acceleration_factor(1500.0), 4.0);
        assert_eq!(acceleration_factor(9000.0), 4.0);
        assert_eq!(acceleration_factor(f64::NAN), 1.0);
        assert!(acceleration_factor(600.0) < acceleration_factor(700.0));
    }

    /// The value after a drag from x = 0 that is at `at` points at each `(x, time)` sample.
    fn accelerated(scrub: &ValueDrag, mods: Mods, samples: &[(f32, f64)]) -> f64 {
        let mut accel = DragAccel::default();
        let mut value = 0.0;
        for &(x, time) in samples {
            let press = drag(pos2(0.0, 0.0), pos2(x, 0.0), mods);
            value = scrub.value_accelerated(0.0, &press, false, Vec2::ZERO, &mut accel, time).expect("a drag gives a value");
        }
        value
    }

    #[test]
    fn acceleration_changes_a_fast_drag_only_when_on_and_not_on_the_first_pass() {
        let off = ValueDrag::relative(1.0, -10000.0..=10000.0);
        let on = off.clone().accelerate(true);
        // 10 points per pass at 100 passes a second is 1000 points a second: 1 + 3 * 700 / 1200 = 2.75.
        let fast = [(10.0, 0.0), (20.0, 0.01)];
        assert_eq!(accelerated(&off, Mods::NONE, &fast), 20.0);
        assert_eq!(accelerated(&on, Mods::NONE, &fast), 10.0 + 10.0 * 2.75, "the first pass has no speed; the second is accelerated");
        let slow = [(10.0, 0.0), (20.0, 0.1)];
        assert_eq!(accelerated(&on, Mods::NONE, &slow), 20.0, "100 points a second is below the floor");
        assert_eq!(accelerated(&on, Mods::NONE, &[(10.0, 0.0)]), 10.0, "one pass alone is not accelerated");
    }

    #[test]
    fn acceleration_seeds_on_drag_start_so_the_first_drag_pass_accelerates() {
        let on = ValueDrag::relative(1.0, -10000.0..=10000.0).accelerate(true);
        let mut accel = DragAccel::default();
        let start = PressStart::new(pos2(40.0, 0.0), PointerButton::Primary, 0.0, 1);
        let at_start = PressState::new(PressPhase::DragStart { start, pos: pos2(40.0, 0.0) });
        let _ = on.value_accelerated(0.0, &at_start, false, Vec2::ZERO, &mut accel, 0.0);
        // 10 points in 0.01 s is 1000 points a second: factor 1 + 3 * 700 / 1200 = 2.75, as for a second pass.
        let press = drag(pos2(40.0, 0.0), pos2(50.0, 0.0), Mods::NONE);
        assert_eq!(on.value_accelerated(0.0, &press, false, Vec2::ZERO, &mut accel, 0.01), Some(10.0 * 2.75));
    }

    #[test]
    fn acceleration_stacks_on_the_modifier_factors() {
        let on = ValueDrag::relative(1.0, -10000.0..=10000.0).coarse(10.0).accelerate(true);
        let fast = [(10.0, 0.0), (20.0, 0.01)];
        let plain = accelerated(&on, Mods::NONE, &fast);
        let coarse = accelerated(&on, Mods::SHIFT, &fast);
        let fine = accelerated(&on, Mods::ALT, &fast);
        assert_eq!(coarse, 10.0 * plain, "Shift scales the accelerated travel");
        assert!((fine - 0.1 * plain).abs() < 1e-9, "Alt scales the accelerated travel");
    }

    #[test]
    fn acceleration_bonus_takes_the_modifier_held_now_not_when_it_was_earned() {
        let on = ValueDrag::relative(1.0, -10000.0..=10000.0).coarse(10.0).accelerate(true);
        let mut accel = DragAccel::default();
        let pass = |accel: &mut DragAccel, x: f32, time: f64, mods: Mods| {
            on.value_accelerated(0.0, &drag(pos2(0.0, 0.0), pos2(x, 0.0), mods), false, Vec2::ZERO, accel, time)
        };
        assert_eq!(pass(&mut accel, 10.0, 0.0, Mods::NONE), Some(10.0), "the first pass only seeds the speed sample");
        // 100 points in 0.05 s is 2000 points a second, past the cap: factor 4. With Shift held the
        // value is the coarse base (110 x 10) plus the bonus at the same factor (100 x (4 - 1) x 10).
        assert_eq!(pass(&mut accel, 110.0, 0.05, Mods::SHIFT), Some(4100.0));
        // Shift released with the pointer unmoved: the base falls to 110 and the bonus rescales with
        // it, 100 x (4 - 1) at factor 1, instead of keeping the coarse factor it was earned under.
        assert_eq!(pass(&mut accel, 110.0, 0.10, Mods::NONE), Some(410.0));
    }

    #[test]
    fn acceleration_follows_the_drag_back() {
        let on = ValueDrag::relative(1.0, -10000.0..=10000.0).accelerate(true);
        let value = accelerated(&on, Mods::NONE, &[(0.0, 0.0), (100.0, 0.05), (0.0, 10.0)]);
        assert!(value > 0.0, "the way out was fast and the way back slow, so the drag ends past where it began");
        let left = accelerated(&on, Mods::NONE, &[(0.0, 0.0), (-100.0, 0.05)]);
        assert!(left < -100.0, "leftward travel is accelerated too");
    }

    #[test]
    fn acceleration_can_still_reach_either_bound() {
        let on = ValueDrag::relative(1.0, 0.0..=100.0).accelerate(true);
        let from = |scrub: &ValueDrag, samples: &[(f32, f64)]| {
            let mut accel = DragAccel::default();
            let mut value = 0.0;
            for &(x, time) in samples {
                let press = drag(pos2(0.0, 0.0), pos2(x, 0.0), Mods::NONE);
                value = scrub.value_accelerated(50.0, &press, false, Vec2::ZERO, &mut accel, time).expect("a drag gives a value");
            }
            value
        };
        // A fast pass right earns a +60 bonus; a long slow pass left must still reach 0, not stop at the bonus.
        assert_eq!(from(&on, &[(0.0, 0.0), (20.0, 0.01), (-200.0, 2.01)]), 0.0);
        // And the mirror image: a -60 bonus must not keep a long slow pass right from reaching 100.
        assert_eq!(from(&on, &[(0.0, 0.0), (-20.0, 0.01), (200.0, 2.01)]), 100.0);
    }

    #[test]
    fn wrap_value_brings_values_into_one_period() {
        assert_eq!(wrap_value(-10.0, 0.0, 360.0), 350.0);
        assert_eq!(wrap_value(5.0, 0.0, 0.0), 5.0, "a period of 0 leaves the value, not NaN");
    }
}
