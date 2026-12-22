//! Stepping a numeric value from keys and the wheel.

use crate::intent::{MoveMods, NavMove};
use crate::wheel::{Wheel, WheelPhase};
use emath::Vec2;
use std::ops::RangeInclusive;

/// The axes a single-value control reads moves on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ValueAxes {
    /// Left and right arrows.
    Horizontal,
    /// Up and down arrows.
    Vertical,
    /// Both pairs.
    Both,
}

/// How many small steps one large step is, when a control sets no large step of its own.
pub const LARGE_STEPS: f64 = 10.0;

/// The share of a value's span that one small step is, when a control sets no step.
pub const STEP_SHARE: f64 = 0.01;

/// The value and steps of a single-value control.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ValueSteps {
    /// The current value.
    pub value: f64,
    /// The smallest value.
    pub min: f64,
    /// The largest value. Where `min` is above it, a step gives `max`.
    pub max: f64,
    /// One arrow press.
    pub small: f64,
    /// One Page key, or an arrow with the extend modifier.
    pub large: f64,
    /// An arrow with Alt.
    pub fine: f64,
    /// One wheel notch.
    pub notch: f64,
}

impl ValueSteps {
    /// Steps over `min..=max` from `value`. The fine step is `small / LARGE_STEPS` and a wheel notch is `small`.
    pub const fn new(value: f64, min: f64, max: f64, small: f64, large: f64) -> Self {
        ValueSteps { value, min, max, small, large, fine: small / LARGE_STEPS, notch: small }
    }

    /// The same steps with an Alt arrow of `fine`.
    pub const fn fine(mut self, fine: f64) -> Self {
        self.fine = fine;
        self
    }

    /// The same steps with a wheel notch of `notch`.
    pub const fn notch(mut self, notch: f64) -> Self {
        self.notch = notch;
        self
    }

    /// `value` between `min` and `max`; `max` where the two cross.
    fn within(&self, value: f64) -> f64 {
        if self.min <= self.max { value.clamp(self.min, self.max) } else { self.max }
    }
}

/// What a single-value move does.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum StepResult {
    /// The control takes this value.
    Set(f64),
    /// The move is not a value move on these axes.
    Ignored,
}

/// Maps a move to the new value of a slider, dial, rating, resize handle or colour pad. `Forward`, `Up` and
/// `PageUp` increase; `Start` and `End` go to the ends. An arrow steps by `small`; with Shift (`extend`) by `large`,
/// with Alt (`fine`) by `fine`, and with both by `small`.
pub fn step_value(steps: &ValueSteps, axes: ValueAxes, mv: NavMove, mods: MoveMods) -> StepResult {
    let horizontal = !matches!(axes, ValueAxes::Vertical);
    let vertical = !matches!(axes, ValueAxes::Horizontal);
    let small = match (mods.extend, mods.fine) {
        (true, false) => steps.large,
        (false, true) => steps.fine,
        _ => steps.small,
    };
    let delta = match mv {
        NavMove::Forward if horizontal => small,
        NavMove::Back if horizontal => -small,
        NavMove::Up if vertical => small,
        NavMove::Down if vertical => -small,
        NavMove::PageUp => steps.large,
        NavMove::PageDown => -steps.large,
        NavMove::Start => return StepResult::Set(steps.min),
        NavMove::End => return StepResult::Set(steps.max),
        _ => return StepResult::Ignored,
    };
    StepResult::Set(steps.within(steps.value + delta))
}

/// The value `step` reaches from `from`, stepped again while a step still moves it and `same` says the value is the
/// same one as `from` to the control: a control that reports quantised values (a web-safe colour) steps on to the
/// next value that differs, or as far as it can go.
pub fn step_until_changed<T: PartialEq + Copy>(from: T, step: impl Fn(T) -> T, same: impl Fn(T) -> bool) -> T {
    let mut next = from;
    loop {
        let after = step(next);
        let moved = after != next;
        next = after;
        if !(moved && same(next)) {
            return next;
        }
    }
}

/// How a single-value control reads the wheel's part notches and modifiers ([`wheel_step_by`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WheelRule {
    /// Every share steps at least one notch; Shift scales the notch by `large / small` and Alt by `fine / small`, both
    /// together keep it, as the arrow keys do. A control that carries part notches across shares ([`WheelCarry`])
    /// hands on only the shares that complete a notch.
    #[default]
    Scaled,
    /// An options bar's field: only whole wheel lines step, so a share of part of a notch steps nothing (the parts do
    /// not add up). Shift, with or without Ctrl/Cmd, scales the notch by `large / small`. Alt or Ctrl/Cmd alone step a
    /// plain notch on a field whose small step is whole, and nothing on a field with a fractional one. Shift with Alt
    /// keeps the notch, as with `Scaled`, whatever the field's step. A share of points or pages steps one notch.
    Bar,
}

/// Maps a wheel share to the new value of a single-value control: one `notch` per whole wheel line the share carries
/// ([`Wheel::lines`]), and one for a share of points or pages, up for positive scroll. Vertical scroll counts first;
/// horizontal scroll counts when there is none (a vertical-only control ignores it), flipped under right-to-left text.
/// Shift scales the notch by `large / small` and Alt by `fine / small`; both together keep the notch, as the arrow
/// keys do. Zero scroll is `Ignored`. This is [`wheel_step_by`] with [`WheelRule::Scaled`].
pub fn wheel_step(steps: &ValueSteps, axes: ValueAxes, wheel: &Wheel, rtl: bool) -> StepResult {
    wheel_step_by(steps, axes, wheel, rtl, WheelRule::Scaled)
}

/// [`wheel_step`] with part notches and modifiers read by `rule`.
pub fn wheel_step_by(steps: &ValueSteps, axes: ValueAxes, wheel: &Wheel, rtl: bool, rule: WheelRule) -> StepResult {
    let Some(turn) = wheel_notches(steps, axes, wheel, rtl, rule) else {
        return StepResult::Ignored;
    };
    let delta = steps.notch * turn.scale * turn.count * f64::from(turn.direction);
    StepResult::Set(steps.within(steps.value + delta))
}

/// The notches a wheel share turns a single-value control by, as [`wheel_step_by`] reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct WheelNotches {
    /// 1 for up (positive scroll), -1 for down.
    pub direction: i32,
    /// How many notches the share carries: a whole number, at least 1.
    pub count: f64,
    /// The size of each notch in notches of the control's step: `large / small` with Shift, `fine / small` with Alt,
    /// and 1 otherwise, as `rule` reads the modifiers.
    pub scale: f64,
}

/// The notches of a wheel share, read as [`wheel_step_by`] reads them: the direction, the count of notches and the
/// scale of each. A control whose next value is not a fixed distance away (a stepper over a ladder of values) steps
/// once per notch by the scale. `None` when the share steps nothing.
pub fn wheel_notches(steps: &ValueSteps, axes: ValueAxes, wheel: &Wheel, rtl: bool, rule: WheelRule) -> Option<WheelNotches> {
    let (along, lines) = if wheel.scroll.y != 0.0 {
        (wheel.scroll.y, wheel.lines.y)
    } else if matches!(axes, ValueAxes::Vertical) || wheel.scroll.x == 0.0 {
        return None;
    } else if rtl {
        (-wheel.scroll.x, wheel.lines.x)
    } else {
        (wheel.scroll.x, wheel.lines.x)
    };
    let scale = match rule {
        WheelRule::Scaled => match (wheel.mods.shift, wheel.mods.alt) {
            (true, false) if steps.small != 0.0 => steps.large / steps.small,
            (false, true) if steps.small != 0.0 => steps.fine / steps.small,
            _ => 1.0,
        },
        WheelRule::Bar => {
            let command = wheel.mods.cmd || wheel.mods.ctrl;
            match (wheel.mods.shift, wheel.mods.alt || command) {
                (true, _) if !wheel.mods.alt && steps.small != 0.0 => steps.large / steps.small,
                (false, true) if steps.small.fract() != 0.0 => return None,
                _ => 1.0,
            }
        }
    };
    // Non-finite line counts step nothing.
    if !lines.is_finite() {
        return None;
    }
    let count = match rule {
        WheelRule::Scaled => f64::from(lines.abs().trunc().max(1.0)),
        // Lines are zero for a share of points or pages: one notch, as `Scaled` takes it.
        WheelRule::Bar if lines == 0.0 => 1.0,
        WheelRule::Bar => f64::from(lines.abs().trunc()),
    };
    if count < 1.0 {
        return None;
    }
    // A scroll that is not a number has no direction.
    let direction = if along > 0.0 {
        1
    } else if along < 0.0 {
        -1
    } else {
        return None;
    };
    Some(WheelNotches { direction, count, scale })
}

/// A part notch this close to a whole one, in notches, counts as it: three thirds of a line, each rounded to a
/// thousandth, make a notch.
const WHOLE_NOTCH: f32 = 1e-3;

/// The part of a notch a value control's wheel turn has gone without stepping, on each axis.
///
/// A control that steps once per notch passes each share through [`carry`](Self::carry) before [`wheel_notches`] reads
/// it under [`WheelRule::Scaled`]: a line share counts its lines and a point or page share its scroll over the
/// control's notch, part notches add up until they make a whole one, and a share of several notches steps each of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelCarry {
    part: Vec2,
}

impl WheelCarry {
    /// `wheel` as a share of whole notches, with the part left over kept for the next share. `notch` is the control's
    /// notch in points on each axis, which a point or page share's scroll is counted in. The axis [`wheel_notches`]
    /// reads (vertical when it has scroll, else horizontal) gets `lines` of the whole notches its part and this share
    /// make; when they make none, the share comes back without scroll, so it steps nothing. A turn the other way drops
    /// the part, and a share that starts, ends or cancels a gesture drops it too. A share without scroll comes back
    /// unchanged, and so does one whose scroll or lines are not finite, which also drops the part.
    pub fn carry(&mut self, wheel: Wheel, notch: Vec2) -> Wheel {
        if wheel.phase == WheelPhase::Start {
            self.part = Vec2::ZERO;
        }
        let mut out = wheel;
        let axis = usize::from(wheel.scroll.y != 0.0);
        let (scroll, lines, notch) = (wheel.scroll[axis], wheel.lines[axis], notch[axis]);
        if !scroll.is_finite() || !lines.is_finite() {
            self.part = Vec2::ZERO;
            return wheel;
        }
        let turn = if lines != 0.0 {
            lines.abs() * scroll.signum()
        } else if notch.is_finite() && notch > 0.0 {
            scroll / notch
        } else {
            f32::NAN
        };
        if scroll != 0.0 {
            if turn.is_finite() {
                let part = if self.part[axis] * turn < 0.0 { 0.0 } else { self.part[axis] };
                let sum = part + turn;
                let whole = (sum + WHOLE_NOTCH.copysign(sum)).trunc();
                let left = sum - whole;
                self.part[axis] = if whole != 0.0 && (left.abs() < WHOLE_NOTCH || left * sum < 0.0) { 0.0 } else { left };
                out.lines[axis] = whole;
                if whole == 0.0 {
                    out.scroll = Vec2::ZERO;
                }
            } else {
                self.part = Vec2::ZERO;
            }
        }
        if matches!(wheel.phase, WheelPhase::End | WheelPhase::Cancel) {
            self.part = Vec2::ZERO;
        }
        out
    }

    /// Whether no part notch is kept.
    pub fn is_empty(&self) -> bool {
        self.part == Vec2::ZERO
    }
}

/// How near a stop, in steps, a value counts as on it.
const ON_STOP: f64 = 1e-9;

/// `value` clamped to `range`, then on the nearest of the stops `origin + k * step` and the ends of `range`; a tie
/// goes to the larger stop. A value on a stop comes back unchanged. A value that is not finite, or a step that is not
/// finite and positive, comes back only clamped.
pub fn snap_to_step(value: f64, step: f64, origin: f64, range: RangeInclusive<f64>) -> f64 {
    let (low, high) = (range.start().min(*range.end()), range.start().max(*range.end()));
    let value = value.clamp(low, high);
    if !(value.is_finite() && step.is_finite() && step > 0.0) {
        return value;
    }
    let at = (value - origin) / step;
    if (at - at.round()).abs() < ON_STOP {
        return value;
    }
    let below = (origin + at.floor() * step).max(low);
    let above = (origin + at.ceil() * step).min(high);
    if value - below < above - value { below } else { above }
}
