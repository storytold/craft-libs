//! `ValueDrag`: the drag maths of sliders, dials, scrubbing number fields and rulers, written once (8.7).

use crate::codec::decimals_for_step;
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

    /// The same bindings with no fine one, for a drag whose value shows no finer step.
    pub const fn without_fine(self) -> Self {
        Self { fine: None, coarse: self.coarse }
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
    Relative { rate: f64, both_axes: bool },
}

/// How travel in value units changes the value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    /// The value moves with every bit of the travel.
    Even,
    /// One `step` for each [`STEP_TRAVEL`] points, rounded to the step's decimals unless `keeps_decimals`.
    Steps { step: f64, keeps_decimals: bool },
    /// Twice the value for each [`DOUBLE_TRAVEL`] points, in whole numbers.
    Doubles,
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
    change: Change,
}

/// The factor Alt (Option) applies to travel when a drag sets none.
const FINE: f64 = 0.1;
/// The factor Shift applies to a stepped drag ([`ValueDrag::steps`]) that sets none.
const COARSE_STEPS: f64 = 10.0;
/// The points of travel that make one step of a [`ValueDrag::steps`] drag.
const STEP_TRAVEL: f64 = 2.0;
/// The points of travel that double the value of a [`ValueDrag::doubles`] drag.
const DOUBLE_TRAVEL: f64 = 100.0;
/// The part of a step by which travel may fall short of it and still count: the noise of `f32` positions.
const TRAVEL_NOISE: f64 = 1e-3;
/// The decimals a stepped drag that keeps the value's own rounds to at least: few enough to drop the noise of a sum.
const KEPT_DECIMALS: usize = 9;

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
            change: Change::Even,
        }
    }

    /// The value changes by `rate` units per point of travel from the press. Vertical travel upwards increases it.
    pub fn relative(rate: f64, range: RangeInclusive<f64>) -> Self {
        ValueDrag {
            mapping: Mapping::Relative { rate, both_axes: false },
            axis: Axis::X,
            range,
            hold_pointer: false,
            fine: FINE,
            coarse: None,
            modifiers: DragModifiers::default(),
            change: Change::Even,
        }
    }

    /// The value changes by one `step` for each 2 points of travel from the press, by ten with Shift and by a tenth with
    /// Alt (Option). Results are rounded to the decimals of the step (of the tenth with Alt), so by 1 a drag from 12.4
    /// goes to 13; [`keeps_decimals`](Self::keeps_decimals) turns that off. Where the pointer goes back to the press the
    /// drag gives its start again. At an end of the range the value stops, and it moves back as soon as the pointer turns
    /// round. A start outside the range stays until the pointer moves towards the range.
    pub fn steps(step: f64, range: RangeInclusive<f64>) -> Self {
        ValueDrag { change: Change::Steps { step, keeps_decimals: false }, ..ValueDrag::relative(1.0, range) }.coarse(COARSE_STEPS)
    }

    /// The value doubles for each 100 points the pointer travels to the right and upwards, and halves the other way, in
    /// whole numbers: a zoom in percent. Modifiers change nothing. It stops at the ends of the range as
    /// [`steps`](Self::steps) does, and where the low end is not above 0 it stops at 1, or at a start below 1. A value that is not
    /// positive once it is in the range stays as it is.
    pub fn doubles(range: RangeInclusive<f64>) -> Self {
        ValueDrag { change: Change::Doubles, ..ValueDrag::relative(1.0, range) }.both_axes(true).modifiers(DragModifiers::new(None, None))
    }

    /// Whether the steps of a [`steps`](Self::steps) drag are added to the value as it is: by 1, 665.5 goes to 666.5. Any
    /// other drag ignores it.
    pub const fn keeps_decimals(mut self, on: bool) -> Self {
        if let Change::Steps { keeps_decimals, .. } = &mut self.change {
            *keeps_decimals = on;
        }
        self
    }

    /// Whether the drag goes in steps ([`steps`](Self::steps)) or doubles the value ([`doubles`](Self::doubles)): it can
    /// run without a change, and then gives exactly its start.
    pub const fn is_stepped(&self) -> bool {
        !matches!(self.change, Change::Even)
    }

    /// The axis the pointer travels on; the default is horizontal.
    pub const fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    /// Add horizontal and upward travel in a relative drag. Right-to-left layout mirrors
    /// only the horizontal part. Absolute tracks still use their configured axis.
    pub const fn both_axes(mut self, on: bool) -> Self {
        if let Mapping::Relative { both_axes, .. } = &mut self.mapping {
            *both_axes = on;
        }
        self
    }

    /// The primary axis, also used for the cursor when both axes contribute.
    pub const fn travel_axis(&self) -> Axis {
        self.axis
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
        let (travel, factor) = self.travel(press, rtl)?;
        Some(self.reach(Segment::first(self, start, factor, rtl, press), travel).0)
    }

    /// [`ValueDrag::value`] where a fine or coarse modifier pressed or released mid-drag scales only the
    /// travel made after it: travel made before keeps the value it gave, so the value does not jump.
    /// `segments` carries the drag's segments from pass to pass; start each drag with a fresh one.
    pub fn value_segmented(&self, start: f64, press: &PressState, rtl: bool, segments: &mut DragSegments) -> Option<f64> {
        let (travel, factor) = self.travel(press, rtl)?;
        Some(self.segment(start, press, rtl, travel, factor, segments))
    }

    /// Moves `segments` on to `travel` at `factor` and gives the value there, kept in the range.
    fn segment(&self, start: f64, press: &PressState, rtl: bool, travel: f64, factor: f64, segments: &mut DragSegments) -> f64 {
        let mut segment = match segments.segment {
            Some(segment) if segment.factor == factor => segment,
            // The factor changed since the last pass: the travel up to that pass keeps its factor.
            Some(segment) => {
                let value = if self.is_stepped() { self.reach(segment, segments.last).0 } else { segment.value_at(segments.last) };
                Segment { factor, travel: segments.last, value }
            }
            None => Segment::first(self, start, factor, rtl, press),
        };
        let (value, past_end) = self.reach(segment, travel);
        if past_end {
            // Travel past an end of the range counts for nothing, so the value turns where the pointer does.
            segment = Segment { factor, travel, value };
        }
        *segments = DragSegments { segment: Some(segment), last: travel };
        value
    }

    /// The value of `segment` at `travel`, kept in the range, and whether a stepped drag would have left the range there.
    fn reach(&self, segment: Segment, travel: f64) -> (f64, bool) {
        if self.change == Change::Even {
            return (self.fit(segment.value_at(travel)), false);
        }
        let (from, travel) = (segment.value, travel - segment.travel);
        let base = self.fit(from);
        let (next, past_end) = match self.change {
            Change::Steps { step, keeps_decimals } => {
                let steps = (travel.abs() / STEP_TRAVEL + TRAVEL_NOISE).floor().copysign(travel);
                if steps == 0.0 {
                    return (from, false);
                }
                // A coarse step has the decimals of the plain one.
                let decimals = decimals_for_step(step * segment.factor.min(1.0));
                let decimals = if keeps_decimals { decimals.max(KEPT_DECIMALS) } else { decimals };
                let next = rounded(base + steps * step * segment.factor, decimals);
                (next, self.fit(next) != next)
            }
            _ if base > 0.0 => {
                let exact = base * (travel / DOUBLE_TRAVEL).exp2();
                // The least whole number, or a smaller start itself: 0 would never double again.
                let least = base.min(1.0);
                let low = self.fit(f64::NEG_INFINITY);
                let end = self.fit(exact).max(if low > 0.0 { low } else { least });
                // The exact value tells the end: one just past it can round back to it.
                if end != exact {
                    (end, true)
                } else {
                    let next = exact.round();
                    // Travel that reaches no whole number leaves a fraction alone.
                    let reached = (base.min(exact)..=base.max(exact)).contains(&next);
                    (if next == base.round() && !reached { base } else { next.max(least) }, false)
                }
            }
            _ => (base, false),
        };
        let fits = self.fit(next);
        // A start outside the range does not jump to its end on travel away from the range.
        (if fits == base { from } else { fits }, past_end)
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
            Mapping::Relative { rate, both_axes: true } => {
                let horizontal = if rtl { origin.x - pos.x } else { pos.x - origin.x };
                f64::from(horizontal + (origin.y - pos.y)) * rate
            }
            Mapping::Relative { rate, .. } => {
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
/// there, before the value is kept in the range.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    factor: f64,
    travel: f64,
    value: f64,
}

impl Segment {
    /// The segment a drag begins with. An absolute drag at its plain factor follows the pointer on the track; at
    /// another factor it moves `start` by the travel from the press, as a relative drag does.
    fn first(drag: &ValueDrag, start: f64, factor: f64, rtl: bool, press: &PressState) -> Self {
        match (&drag.mapping, press.phase.start().map(|from| from.origin)) {
            (Mapping::Absolute { .. }, _) if factor == 1.0 => Segment { factor, travel: 0.0, value: 0.0 },
            (Mapping::Absolute { track }, Some(origin)) => Segment { factor, travel: drag.on_track(origin, track, rtl), value: start },
            _ => Segment { factor, travel: 0.0, value: start },
        }
    }

    fn value_at(self, travel: f64) -> f64 {
        self.value + (travel - self.travel) * self.factor
    }
}

/// The modifier segments of one drag ([`ValueDrag::value_segmented`]): a fine or coarse modifier pressed or released
/// mid-drag scales only the travel after it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DragSegments {
    segment: Option<Segment>,
    last: f64,
}

impl DragSegments {
    /// Continues the drag from `value` at the travel it has reached, for a value another input moved during the drag
    /// (a wheel notch): the drag's later travel adds to `value`, and none of its travel so far does. Segments with no
    /// travel yet stay as they are.
    pub fn rebase(&mut self, value: f64) {
        if let Some(segment) = &mut self.segment {
            *segment = Segment { travel: self.last, value, ..*segment };
        }
    }
}

/// `value` rounded to `decimals`, or as it is when it is too large to round.
fn rounded(value: f64, decimals: usize) -> f64 {
    let scale = 10f64.powi(i32::try_from(decimals).unwrap_or(i32::MAX));
    let rounded = (value * scale).round() / scale;
    // No negative zero.
    if rounded.is_finite() { rounded + 0.0 } else { value }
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
    fn both_axes_add_only_for_relative_drags_and_only_horizontal_travel_mirrors() {
        let press = drag(pos2(5.0, 12.0), pos2(15.0, 6.0), Mods::NONE);
        let field = ValueDrag::relative(2.0, 0.0..=100.0);
        assert_eq!(field.value(50.0, &press, false), Some(70.0));
        let both = field.both_axes(true);
        assert_eq!(both.value(50.0, &press, false), Some(82.0));
        assert_eq!(both.value(50.0, &press, true), Some(42.0));
        assert_eq!(both.value(90.0, &press, false), Some(100.0));
        let cancel = drag(pos2(0.0, 0.0), pos2(10.0, 10.0), Mods::NONE);
        assert_eq!(both.value(50.0, &cancel, false), Some(50.0));
        let track = ValueDrag::absolute(0.0..20.0, 0.0..=100.0);
        assert_eq!(track.clone().both_axes(true).value(50.0, &press, false), track.value(50.0, &press, false));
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

    /// One drag: its name, its maths and its start, then where the pointer is in turn, with the modifiers held there, and
    /// the value the drag gives.
    type Row<'a> = (&'a str, ValueDrag, f64, &'a [(f32, Mods, f64)]);

    #[test]
    fn a_stepped_drag_counts_steps_from_the_press_and_turns_at_the_ends() {
        let plain = Mods::NONE;
        let steps = |step: f64, range: RangeInclusive<f64>| ValueDrag::steps(step, range);
        let open = || steps(1.0, 0.0..=200.0);
        let rows: &[Row<'_>] = &[
            (
                "whole steps from a fraction, and the start again at the press",
                open(),
                123.46,
                &[(1.9, plain, 123.46), (2.0, plain, 124.0), (5.0, plain, 125.0), (-40.0, plain, 103.0), (0.0, plain, 123.46)],
            ),
            ("a tenth with Alt", open(), 123.46, &[(5.0, Mods::ALT, 123.7)]),
            ("the decimals stay", open().keeps_decimals(true), 120.5, &[(5.0, plain, 122.5)]),
            ("sixteenths", steps(0.0625, 0.0..=10.0), 1.0, &[(6.0, plain, 1.1875), (-2.0, plain, 0.9375)]),
            ("no sum of rounding errors", steps(0.1, 0.0..=10.0), 0.3, &[(6.0, plain, 0.6), (14.0, plain, 1.0)]),
            (
                "a modifier counts from where it goes down or up",
                open(),
                10.0,
                &[(4.0, plain, 12.0), (4.0, Mods::SHIFT, 12.0), (8.0, Mods::SHIFT, 32.0), (8.0, plain, 32.0), (6.0, plain, 31.0)],
            ),
            (
                "no fine step without its binding",
                open().modifiers(DragModifiers::default().without_fine()),
                10.0,
                &[(4.0, Mods::ALT, 12.0), (8.0, Mods::SHIFT, 32.0)],
            ),
            ("it turns at an end at once", steps(1.0, 0.0..=20.0), 18.0, &[(40.0, plain, 20.0), (60.0, plain, 20.0), (58.0, plain, 19.0)]),
            ("equal ends", steps(1.0, 5.0..=5.0), 5.0, &[(20.0, plain, 5.0), (-20.0, plain, 5.0)]),
            ("a start outside moves only inwards", steps(1.0, 0.0..=100.0), 250.0, &[(10.0, plain, 250.0), (8.0, plain, 99.0)]),
            (
                "twice the value for each 100 points",
                ValueDrag::doubles(1.0..=6400.0),
                30.574,
                &[(1.0, plain, 30.574), (100.0, Mods::SHIFT, 61.0), (-100.0, plain, 15.0), (0.0, plain, 30.574)],
            ),
            ("doubling turns at an end at once", ValueDrag::doubles(1.0..=6400.0), 5000.0, &[(300.0, plain, 6400.0), (200.0, plain, 3200.0)]),
            ("so it does at the low end", ValueDrag::doubles(1.0..=6400.0), 2.0, &[(-190.0, plain, 1.0), (-90.0, plain, 2.0), (10.0, plain, 4.0)]),
            ("halving ends at 1 without a range", ValueDrag::doubles(f64::MIN..=f64::MAX), 1.0, &[(-200.0, plain, 1.0), (-100.0, plain, 2.0)]),
            ("halving leaves less than 1 alone", ValueDrag::doubles(0.0..=100.0), 0.3, &[(-200.0, plain, 0.3), (-100.0, plain, 1.0)]),
            (
                "halving goes to an end below 1",
                ValueDrag::doubles(0.25..=100.0),
                2.0,
                &[(-250.0, plain, 1.0), (-400.0, plain, 0.25), (-200.0, plain, 1.0)],
            ),
            (
                "a whole number past an end that rounds to it is not skipped",
                ValueDrag::doubles(0.5..=100.0),
                2.0,
                &[(-300.0, plain, 0.5), (-250.0, plain, 0.5), (-200.0, plain, 1.0), (-100.0, plain, 2.0)],
            ),
            ("nothing to double", ValueDrag::doubles(0.0..=100.0), 0.0, &[(200.0, plain, 0.0)]),
        ];
        for (name, drag_of, start, path) in rows {
            for rtl in [false, true] {
                let mut segments = DragSegments::default();
                for &(x, mods, expected) in *path {
                    let to = pos2(if rtl { -x } else { x }, 0.0);
                    let at = drag_of.value_segmented(*start, &drag(Pos2::ZERO, to, mods), rtl, &mut segments);
                    assert_eq!(at, Some(expected), "{name}: {x} points, right to left: {rtl}");
                }
            }
        }
        let up = drag(Pos2::ZERO, pos2(0.0, -100.0), plain);
        assert_eq!(ValueDrag::doubles(1.0..=6400.0).value(50.0, &up, true), Some(100.0), "up grows in either direction");
    }

    #[test]
    fn wrap_value_brings_values_into_one_period() {
        assert_eq!(wrap_value(-10.0, 0.0, 360.0), 350.0);
        assert_eq!(wrap_value(5.0, 0.0, 0.0), 5.0, "a period of 0 leaves the value, not NaN");
    }
}
