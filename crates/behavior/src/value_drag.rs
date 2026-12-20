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
            accelerates: false,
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

    /// Holds the pointer while the drag runs: hidden, its motion endless so no window edge stops the drag, and back at
    /// the press point when it ends. The component asks for the hold on each pass of the drag.
    pub const fn hold_pointer(mut self, on: bool) -> Self {
        self.hold_pointer = on;
        self
    }

    /// Opts a relative drag in to velocity acceleration ([`ValueDrag::value_accelerated`]): travel counts for more the
    /// faster the pointer moves. Off by default; an absolute drag ignores it.
    pub const fn accelerate(mut self, on: bool) -> Self {
        self.accelerates = on;
        self
    }

    /// Whether the drag accelerates with the pointer's speed.
    pub const fn accelerates(&self) -> bool {
        self.accelerates && matches!(self.mapping, Mapping::Relative { .. })
    }

    /// Whether the drag holds the pointer while it runs.
    pub const fn holds_pointer(&self) -> bool {
        self.hold_pointer
    }

    /// The value the press gives, `None` while it gives none: before a drag starts, and after a cancel. `start` is the
    /// value when the drag began. Horizontal travel mirrors when `rtl`.
    pub fn value(&self, start: f64, press: &PressState, rtl: bool) -> Option<f64> {
        let (travel, factor) = self.travel(press, rtl)?;
        Some(self.fit(Segment::first(self, start, factor, rtl, press).value_at(travel)))
    }

    /// [`ValueDrag::value`] where a fine or coarse modifier pressed or released mid-drag scales only the
    /// travel made after it: travel made before keeps the value it gave, so the value does not jump.
    /// `segments` carries the drag's segments from pass to pass; start each drag with a fresh one.
    pub fn value_segmented(&self, start: f64, press: &PressState, rtl: bool, segments: &mut DragSegments) -> Option<f64> {
        let (travel, factor) = self.travel(press, rtl)?;
        Some(self.fit(self.segment(start, press, rtl, travel, factor, segments)))
    }

    /// [`ValueDrag::value_segmented`] for a drag that accelerates: `time` is this pass's time in seconds. The speed
    /// between passes multiplies the travel made since the last one, on top of the Alt and Shift factors, and the gain
    /// is kept in the current segment, so a modifier change scales only the travel after it. The first pass only takes
    /// the pointer's first sample, as it has no speed yet. A drag that does not accelerate gives what
    /// `value_segmented` gives.
    pub fn value_accelerated(&self, start: f64, press: &PressState, rtl: bool, segments: &mut DragSegments, time: f64) -> Option<f64> {
        let (travel, factor) = self.travel(press, rtl)?;
        let raw = self.segment(start, press, rtl, travel, factor, segments);
        let Mapping::Relative { rate } = &self.mapping else { return Some(self.fit(raw)) };
        if !self.accelerates {
            return Some(self.fit(raw));
        }
        let (_, pos) = Self::points(press)?;
        let along = f64::from(self.along(pos));
        let sign = if self.axis == Axis::Y || rtl { -1.0 } else { 1.0 };
        match segments.sample {
            None => {
                segments.sample = Some((along, time));
                segments.pending = None;
            }
            // A second pass in the same instant has no speed; its travel counts with the next pass, weighted
            // by the factor held on this pass, so a modifier change before time advances cannot rescale it.
            Some((last_along, last_time)) if time > last_time => {
                let gain = acceleration_factor((along - last_along).abs() / (time - last_time)) - 1.0;
                let (weighted, from) = segments.pending.unwrap_or((0.0, last_along));
                let weighted = weighted + (along - from) * sign * rate * factor;
                if let Some(segment) = segments.segment.as_mut() {
                    segment.bonus += weighted * gain;
                }
                segments.sample = Some((along, time));
                segments.pending = None;
            }
            Some((sample_along, _)) => {
                let (weighted, from) = segments.pending.unwrap_or((0.0, sample_along));
                segments.pending = Some((weighted + (along - from) * sign * rate * factor, along));
            }
        }
        // The bonus rides on the unclamped value and `fit` runs once on the total, so either bound stays reachable.
        Some(self.fit(segments.segment.map_or(raw, |segment| segment.value_at(travel))))
    }

    /// Moves `segments` on to `travel` at `factor` and gives the value there, before it is kept in the range.
    fn segment(&self, start: f64, press: &PressState, rtl: bool, travel: f64, factor: f64, segments: &mut DragSegments) -> f64 {
        let segment = match segments.segment {
            Some(segment) if segment.factor == factor => segment,
            // The factor changed since the last pass: the travel up to that pass keeps its factor.
            Some(segment) => Segment { factor, travel: segments.last, value: segment.value_at(segments.last), bonus: 0.0 },
            None => Segment::first(self, start, factor, rtl, press),
        };
        *segments = DragSegments { segment: Some(segment), last: travel, ..*segments };
        segment.value_at(travel)
    }

    /// The segments a drag begins with when it starts ([`PressPhase::DragStart`]): the travel up to there at the
    /// factor of the modifiers held then, so a modifier pressed on a later pass scales only the travel after it.
    pub fn begin_segments(&self, start: f64, press: &PressState, rtl: bool) -> DragSegments {
        self.begin_held_segments(start, press, rtl, DragSegments::default())
    }

    /// Records a pass of a press still within slop ([`PressPhase::Held`]): the travel so far at the factor of the
    /// modifiers held now, so a fine or coarse modifier pressed or released before the drag starts scales only the
    /// travel made while it was down. It gives no value, the press is no drag yet; hand `segments` to
    /// [`ValueDrag::begin_held_segments`] when the drag starts. Start each press with fresh segments.
    pub fn hold_segments(&self, start: f64, press: &PressState, rtl: bool, segments: &mut DragSegments) {
        let PressPhase::Held { start: from, pos } = press.phase else { return };
        let (travel, factor) = self.travel_between(from.origin, pos, press, rtl);
        let _ = self.segment(start, press, rtl, travel, factor, segments);
    }

    /// [`ValueDrag::begin_segments`] for a press whose passes within slop went to [`ValueDrag::hold_segments`]: the
    /// travel made before the drag started keeps the factors held while it was made.
    pub fn begin_held_segments(&self, start: f64, press: &PressState, rtl: bool, held: DragSegments) -> DragSegments {
        let mut segments = held;
        let _ = self.value_segmented(start, press, rtl, &mut segments);
        segments
    }

    /// The travel of the press in value units before any modifier factor, and the factor the held modifiers apply.
    /// An absolute drag measures it from the track's start, a relative drag from the press. `None` while the press
    /// gives no value.
    fn travel(&self, press: &PressState, rtl: bool) -> Option<(f64, f64)> {
        let (origin, pos) = Self::points(press)?;
        Some(self.travel_between(origin, pos, press, rtl))
    }

    /// [`ValueDrag::travel`] from `origin`, where the press began, to the pointer at `pos`.
    fn travel_between(&self, origin: Pos2, pos: Pos2, press: &PressState, rtl: bool) -> (f64, f64) {
        let factor = if self.modifiers.fine.is_some_and(|binding| binding.held(press)) {
            self.fine
        } else if self.modifiers.coarse.is_some_and(|binding| binding.held(press)) {
            self.coarse.unwrap_or(1.0)
        } else {
            1.0
        };
        let travel = match &self.mapping {
            Mapping::Absolute { track } => self.on_track(pos, track, rtl),
            Mapping::Relative { rate } => {
                let (from, to) = (self.along(origin), self.along(pos));
                let travel = match self.axis {
                    Axis::X if rtl => from - to,
                    Axis::X => to - from,
                    Axis::Y => from - to,
                };
                f64::from(travel) * rate
            }
        };
        (travel, factor)
    }

    /// Where the press began and where the pointer is, `None` while the press gives no value.
    fn points(press: &PressState) -> Option<(Pos2, Pos2)> {
        match press.phase {
            PressPhase::DragStart { start, pos } | PressPhase::Drag { start, pos, .. } | PressPhase::Release { start, pos, .. } => {
                Some((start.origin, pos))
            }
            _ => None,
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

/// One stretch of a drag under one modifier factor: the factor, the unscaled travel where it began and the value
/// there, before the value is kept in the range, and the speed bonus earned within the segment. The bonus is already
/// at the segment's factor, so a modifier change leaves it as earned and scales only the travel after it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    factor: f64,
    travel: f64,
    value: f64,
    bonus: f64,
}

impl Segment {
    /// The segment a drag begins with. An absolute drag at its plain factor follows the pointer on the track; at
    /// another factor it moves `start` by the travel from the press, as a relative drag does.
    fn first(drag: &ValueDrag, start: f64, factor: f64, rtl: bool, press: &PressState) -> Self {
        match (&drag.mapping, press.phase.start().map(|from| from.origin)) {
            (Mapping::Absolute { .. }, _) if factor == 1.0 => Segment { factor, travel: 0.0, value: 0.0, bonus: 0.0 },
            (Mapping::Absolute { track }, Some(origin)) => Segment { factor, travel: drag.on_track(origin, track, rtl), value: start, bonus: 0.0 },
            _ => Segment { factor, travel: 0.0, value: start, bonus: 0.0 },
        }
    }

    fn value_at(self, travel: f64) -> f64 {
        self.value + (travel - self.travel) * self.factor + self.bonus
    }
}

/// The modifier segments of one drag ([`ValueDrag::value_segmented`]): a fine or coarse modifier pressed or released
/// mid-drag scales only the travel after it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DragSegments {
    segment: Option<Segment>,
    last: f64,
    /// The pointer's last `(position along the axis, time)` sample of an accelerating drag.
    sample: Option<(f64, f64)>,
    /// Travel made since that sample by passes that did not advance time, already weighted by the modifier
    /// factor held on each such pass, and the pointer position the last of them reached: when time does
    /// advance, the speed bonus is earned on this weighted travel at the factors it was made under, not at
    /// the factor held on the later pass.
    pending: Option<(f64, f64)>,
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
    fn a_modifier_pressed_mid_drag_scales_only_the_travel_after_it() {
        let (coarse, fine) = (10.0, 0.1);
        let scrub = ValueDrag::relative(1.0, 0.0..=1000.0).coarse(coarse).fine(fine);
        let mut segments = DragSegments::default();
        let mut at =
            |x: f32, mods: Mods| scrub.value_segmented(20.0, &drag(pos2(0.0, 0.0), pos2(x, 0.0), mods), false, &mut segments).expect("a drag");
        let plain = at(5.0, Mods::NONE);
        assert_eq!(at(5.0, Mods::SHIFT), plain, "pressing Shift without moving keeps the value");
        let shifted = at(7.0, Mods::SHIFT);
        assert_eq!(shifted - plain, 2.0 * coarse, "only the travel after Shift moves at its rate");
        assert_eq!(at(7.0, Mods::NONE), shifted, "releasing Shift without moving keeps the value");
        let alt = at(27.0, Mods::ALT);
        assert!((alt - shifted - 20.0 * fine).abs() < 1e-9, "Alt slows only the travel after it");
        assert_eq!(at(28.0, Mods::NONE) - alt, 1.0, "plain travel after Alt moves at the plain rate");
    }

    #[test]
    fn a_modifier_released_within_slop_keeps_the_travel_made_while_it_was_down() {
        let scrub = ValueDrag::relative(1.0, 0.0..=1000.0).coarse(10.0);
        let start = PressStart::new(pos2(0.0, 0.0), PointerButton::Primary, 0.0, 1);
        let mut segments = DragSegments::default();
        let held = PressState::new(PressPhase::Held { start, pos: pos2(2.0, 0.0) }).mods(Mods::SHIFT);
        scrub.hold_segments(20.0, &held, false, &mut segments);
        scrub.hold_segments(20.0, &held.mods(Mods::NONE), false, &mut segments);
        let begun = PressState::new(PressPhase::DragStart { start, pos: pos2(4.0, 0.0) }).mods(Mods::NONE);
        let mut segments = scrub.begin_held_segments(20.0, &begun, false, segments);
        let at = scrub.value_segmented(20.0, &drag(pos2(0.0, 0.0), pos2(7.0, 0.0), Mods::NONE), false, &mut segments);
        assert_eq!(at, Some(45.0), "Shift +2 within slop, Shift up, +5: 20 + 20 + 5");
        let fresh = scrub.begin_segments(20.0, &begun, false);
        assert_eq!(fresh, scrub.begin_held_segments(20.0, &begun, false, DragSegments::default()), "no held passes: as before");
    }

    #[test]
    fn a_modifier_held_the_whole_drag_gives_the_unsegmented_value() {
        let scrub = ValueDrag::relative(1.0, 0.0..=1000.0).coarse(10.0);
        let slider = ValueDrag::absolute(0.0..100.0, 0.0..=1.0);
        for drag_of in [&scrub, &slider] {
            for mods in [Mods::NONE, Mods::SHIFT, Mods::ALT] {
                let mut segments = DragSegments::default();
                for x in [30.0, 33.0, 41.0] {
                    let press = drag(pos2(20.0, 0.0), pos2(x, 0.0), mods);
                    assert_eq!(drag_of.value_segmented(0.5, &press, false, &mut segments), drag_of.value(0.5, &press, false));
                }
            }
        }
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
        let mut accel = DragSegments::default();
        let mut value = 0.0;
        for &(x, time) in samples {
            let press = drag(pos2(0.0, 0.0), pos2(x, 0.0), mods);
            value = scrub.value_accelerated(0.0, &press, false, &mut accel, time).expect("a drag gives a value");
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
        let mut accel = DragSegments::default();
        let start = PressStart::new(pos2(40.0, 0.0), PointerButton::Primary, 0.0, 1);
        let at_start = PressState::new(PressPhase::DragStart { start, pos: pos2(40.0, 0.0) });
        let _ = on.value_accelerated(0.0, &at_start, false, &mut accel, 0.0);
        // 10 points in 0.01 s is 1000 points a second: factor 1 + 3 * 700 / 1200 = 2.75, as for a second pass.
        let press = drag(pos2(40.0, 0.0), pos2(50.0, 0.0), Mods::NONE);
        assert_eq!(on.value_accelerated(0.0, &press, false, &mut accel, 0.01), Some(10.0 * 2.75));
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
    fn an_earned_bonus_keeps_its_factor_and_a_modifier_change_scales_only_later_travel() {
        let on = ValueDrag::relative(1.0, -10000.0..=10000.0).coarse(10.0).accelerate(true);
        let mut accel = DragSegments::default();
        let pass = |accel: &mut DragSegments, x: f32, time: f64, mods: Mods| {
            on.value_accelerated(0.0, &drag(pos2(0.0, 0.0), pos2(x, 0.0), mods), false, accel, time)
        };
        assert_eq!(pass(&mut accel, 10.0, 0.0, Mods::NONE), Some(10.0), "the first pass only seeds the speed sample");
        // 100 points in 0.05 s is 2000 points a second, past the cap: factor 4. With Shift held from here the travel
        // counts at 10 from the 10 already made: 10 + 100 x 10, plus the bonus earned at the same factor, 100 x (4 - 1) x 10.
        assert_eq!(pass(&mut accel, 110.0, 0.05, Mods::SHIFT), Some(4010.0));
        // Shift released with the pointer unmoved: nothing is rescaled. The bonus stays at the coarse factor it was
        // earned under, where the PR's rule would have dropped the value to 410.
        assert_eq!(pass(&mut accel, 110.0, 0.10, Mods::NONE), Some(4010.0));
        // Only travel made after the release counts at the new factor: 100 points at 4x, 100 + 100 x (4 - 1).
        assert_eq!(pass(&mut accel, 210.0, 0.15, Mods::NONE), Some(4410.0));
    }

    #[test]
    fn deferred_travel_keeps_the_factor_it_was_made_under() {
        let on = ValueDrag::relative(1.0, -10000.0..=10000.0).coarse(10.0).accelerate(true);
        let mut accel = DragSegments::default();
        let pass = |accel: &mut DragSegments, x: f32, time: f64, mods: Mods| {
            on.value_accelerated(0.0, &drag(pos2(0.0, 0.0), pos2(x, 0.0), mods), false, accel, time)
        };
        assert_eq!(pass(&mut accel, 0.0, 0.0, Mods::NONE), Some(0.0), "the first pass only seeds the speed sample");
        assert_eq!(pass(&mut accel, 20.0, 0.0, Mods::NONE), Some(20.0), "a pass in the same instant has no speed yet");
        // The 20 points were made at the plain factor; Shift arriving with the first timed pass must not
        // rescale them: 20 of travel plus a bonus of 20 x (4 - 1) at the plain factor, not x 10.
        assert_eq!(pass(&mut accel, 20.0, 0.01, Mods::SHIFT), Some(80.0));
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
            let mut accel = DragSegments::default();
            let mut value = 0.0;
            for &(x, time) in samples {
                let press = drag(pos2(0.0, 0.0), pos2(x, 0.0), Mods::NONE);
                value = scrub.value_accelerated(50.0, &press, false, &mut accel, time).expect("a drag gives a value");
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
