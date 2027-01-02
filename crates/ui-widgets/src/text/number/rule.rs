//! The range, step and rounding a number field holds values to, and the ruled codec.

use super::value::NumberValue;
use super::{DEFAULT_STEP, ON_GRID, whole_bounds};
use crate::runtime::env::UnitKind;
use craft_behavior::nav::{LARGE_STEPS, ValueSteps, snap_to_step};
use craft_behavior::{Codec, MoveMods, NotAValue, NumberCodec, ParseNote, decimals_for_step};
use std::borrow::Cow;
use std::marker::PhantomData;
use std::ops::RangeInclusive;

/// The least decimals a step that keeps the value's own is rounded to: few enough to drop the binary noise of a sum
/// (0.1 + 0.2). A step or scaled step with more decimals rounds to those instead, up to `MAX_KEPT_DECIMALS`.
const KEPT_DECIMALS: usize = 9;

/// The most decimals a field shows, and so the most a step that keeps the value's own is rounded to.
const MAX_KEPT_DECIMALS: usize = 12;

/// A custom step for a number field or slider whose values lie on a ladder instead of a grid.
pub struct NumberStepper<'a>(Box<dyn Fn(f64, i32, f64) -> f64 + 'a>);

impl<'a> NumberStepper<'a> {
    /// The stepper that runs `next(from, direction, scale)`: `scale` is 1 for a plain arrow, wheel notch or AccessKit
    /// step, `LARGE_STEPS` with Shift or a Page key, and a tenth with Alt where the field has one. A wheel share of
    /// several notches runs it once per notch, up to 1000 times, and stops at the first run that leaves the value
    /// where it was or gives a value that is not a number.
    pub fn new(next: impl Fn(f64, i32, f64) -> f64 + 'a) -> Self {
        NumberStepper(Box::new(next))
    }

    pub(crate) fn next(&self, from: f64, direction: i32, scale: f64) -> f64 {
        (self.0)(from, direction, scale)
    }
}

/// The text a number field shows for a value outside text edit, in place of its own formatting.
pub struct NumberFormat<'a>(Box<dyn Fn(f64) -> String + 'a>);

impl<'a> NumberFormat<'a> {
    /// The format that shows `format(value)` as the whole shown text of the value.
    pub fn new(format: impl Fn(f64) -> String + 'a) -> Self {
        NumberFormat(Box::new(format))
    }

    /// The text of `number`, in the shown unit.
    pub(crate) fn text(&self, number: f64) -> String {
        (self.0)(number)
    }
}

/// `text` cut before its last `decimal`: the whole part, and the fraction with its point. Text with no point is all
/// whole part. A split-fraction face sets the two in different sizes.
pub(super) fn split_fraction(text: &str, decimal: char) -> (&str, &str) {
    match text.rfind(decimal) {
        Some(at) => text.split_at(at),
        None => (text, ""),
    }
}

/// Keys and the wheel read in steps from zero, independently of a control's scale or grid, for a stepper.
pub(crate) fn ladder_steps() -> ValueSteps {
    ValueSteps::new(0.0, f64::NEG_INFINITY, f64::INFINITY, 1.0, LARGE_STEPS)
}

/// The most notches one wheel share steps a stepper by; a share that carries more steps this many.
pub(crate) const MOST_WHEEL_NOTCHES: f64 = 1000.0;

/// Walk at most [`MOST_WHEEL_NOTCHES`] notches. Each call returns the raw proposal and its checked stored value;
/// only the checked value feeds the next notch. Keep the last raw proposal so the edit pipeline checks it once,
/// even when a later notch cannot move. Preserve blank and named corrections for the next notch.
/// Allow the first callback to recover an initial NaN, but stop after a NaN proposal or checked landing.
/// `last` lets the final notch leave checking to that pipeline.
pub(crate) fn walk_notches<V: NumberValue>(from: V, count: f64, mut notch: impl FnMut(V, bool) -> Option<(V, V)>) -> Option<V> {
    let mut at = from;
    let mut proposal = None;
    let mut left = count.min(MOST_WHEEL_NOTCHES);
    #[expect(clippy::while_float, reason = "counts down by 1 from MOST_WHEEL_NOTCHES at most")]
    while left >= 1.0 {
        match notch(at.clone(), left < 2.0) {
            Some((raw, checked)) if raw != at && !raw.number().is_some_and(f64::is_nan) => {
                proposal = Some(raw);
                if checked == at || checked.number().is_some_and(f64::is_nan) {
                    break;
                }
                at = checked;
            }
            _ => break,
        }
        left -= 1.0;
    }
    proposal
}

/// The most an f32 rounding may put a value off a multiple of the step, in steps, for the value to count as on it. A
/// value farther off is off the grid at any size, so an f64 value a quarter of a step off a large multiple still goes to
/// the next multiple in the direction of the move.
const F32_OFF_GRID: f64 = 0.01;

/// The digits an f64 keeps of any decimal number: a value written with no more of them is told from a rounding.
const F64_DIGITS: usize = 15;

/// How far from a multiple of a step, in steps, `value` may lie and still count as on it: the f32 rounding of a value
/// `at` steps from zero, up to `F32_OFF_GRID`. In a control that writes values with `places` decimals, a value that has
/// no more than those is no f32 rounding (a typed 35.299999 is not 35.3), and has only the f64 rounding. One that an
/// f32 shown as a percent gives (51202.001953125 for 512.02) keeps the f32 rounding.
pub(crate) fn grid_tolerance(value: f64, at: f64, places: Option<usize>) -> f64 {
    let at = at.abs();
    let own = places.is_some_and(|places| {
        let whole = (value.abs().max(1.0).log10() as usize).saturating_add(1);
        let places = places.min(F64_DIGITS.saturating_sub(whole));
        // A number with this many decimals that an f32, or a whole multiple of one, holds exactly has at most as many
        // binary places.
        round_to(value, places) == value && (value * (1_u64 << places) as f64).fract() != 0.0
    });
    if own { at.max(1.0) * 4.0 * f64::EPSILON } else { (at * f64::from(f32::EPSILON)).clamp(ON_GRID, F32_OFF_GRID) }
}

/// The range and step values are held to.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Rule {
    pub(super) low: f64,
    pub(super) high: f64,
    pub(super) step: f64,
}

impl Rule {
    pub(super) fn new(range: Option<&RangeInclusive<f64>>, step: Option<f64>) -> Self {
        let (a, b) = range.map_or((f64::NEG_INFINITY, f64::INFINITY), |range| (*range.start(), *range.end()));
        let step = step.filter(|step| step.is_finite() && *step > 0.0).unwrap_or(DEFAULT_STEP);
        Rule { low: a.min(b), high: a.max(b), step }
    }

    /// `value` kept in the range.
    pub(super) fn settle(&self, value: f64) -> f64 {
        value.clamp(self.low, self.high)
    }

    /// Convert a landing in shown units, keeping the original stored bound when the landing reaches an endpoint.
    pub(super) fn store_shown(&self, shown: f64, scale: f64) -> f64 {
        if shown <= self.low * scale {
            return self.low;
        }
        if shown >= self.high * scale {
            return self.high;
        }
        shown / scale
    }

    /// Convert an offset to stored units, keeping exact endpoints and rounding interior values to the requested decimals.
    pub(super) fn store_offset(&self, shown: f64, scale: f64, places: Option<usize>) -> f64 {
        self.store_offset_from(shown, scale, places, None)
    }

    /// [`store_offset`](Self::store_offset), with interior values cut toward `start` at the requested decimals instead
    /// of rounded when `start` is given.
    pub(super) fn store_offset_from(&self, shown: f64, scale: f64, places: Option<usize>, start: Option<f64>) -> f64 {
        let stored = self.store_shown(shown, scale);
        if stored == self.low || stored == self.high {
            return stored;
        }
        let value = match (start, places) {
            (Some(start), Some(places)) => {
                let cut = truncate_toward(self.store_shown(start, scale), stored, places);
                if cut.is_finite() { cut } else { stored }
            }
            (None, places) => round_stored(stored, places),
            _ => stored,
        };
        self.settle(value)
    }

    /// A whole shown landing may need more storage precision after a unit conversion.
    pub(super) fn store_whole_offset(&self, shown: f64, scale: f64, places: Option<usize>, start: Option<f64>) -> f64 {
        let exact = self.store_shown(shown, scale);
        let rounded = self.store_offset_from(shown, scale, places, start);
        if rounded * scale == exact * scale { rounded } else { exact }
    }

    /// The visible/interaction origin may be bounded while the binding and edit history retain the stored value.
    pub(super) fn displayed(&self, value: f64, clamp: bool) -> f64 {
        // Non-finite origins show no number; do not expose a finite range endpoint in their place.
        if clamp && value.is_finite() && self.low <= self.high { self.settle(value) } else { value }
    }

    /// Where a blank field steps from: 0, kept in the range.
    pub(super) fn blank(&self) -> f64 {
        self.settle(0.0)
    }

    /// The finite ends of the range.
    pub(super) fn bounds(&self) -> RangeInclusive<f64> {
        self.settle(f64::MIN)..=self.settle(f64::MAX)
    }

    /// The value `notches` steps of `scale` times the step from `from`: a value off the grid of that size first goes
    /// to the next multiple in the direction of the move (by 1, 5.1 goes up to 6 and down to 5). A value within an f32
    /// rounding of a multiple, up to `F32_OFF_GRID` of a step, is on it: a host that keeps 0.51 in an f32 and shows it
    /// as a percent passes 50.99999904632568, which steps from 51. A 35.299999 in a field that commits `places`
    /// decimals, six or more, goes up to 35.3 ([`grid_tolerance`]). A value equal to a multiple rounded to the step's
    /// decimals is on it too: 0.3 by a step of 0.1 widened from an f32.
    pub(super) fn stepped(&self, from: f64, notches: i32, scale: f64, places: Option<usize>) -> f64 {
        let size = self.step * scale;
        let at = from / size;
        let nearest = at.round();
        let n = f64::from(notches);
        let on_multiple = |multiple: f64| round_to(multiple * size, decimals_for_step(size)) == from;
        let multiple = if (at - nearest).abs() < grid_tolerance(from, at, places) || on_multiple(nearest) {
            nearest + n
        } else if notches > 0 {
            at.ceil() + n - 1.0
        } else {
            at.floor() + n + 1.0
        };
        self.settle(round_to(multiple * size, decimals_for_step(size)))
    }

    /// The value `notches` steps of `scale` times the step from `from` as it is, without going to a multiple first (an
    /// options bar's field: 53 up by ten steps of 1 goes to 63), kept in the range. The sum is rounded to
    /// [`ADDED_DECIMALS`] places, so a step of 0.1 adds no float noise, unless that rounding would move the sum by more
    /// than noise: a step with digits past those places (1e-13 or 1.5e-12), or a value with them (1.4e-12 up by 1e-12
    /// stays 2.4e-12, so the step back returns to where it started). That sum stays as it is, so the step still moves
    /// the value by its size. A sum too large to round (1e300) stays as it is too, and so does a sum whose rounding is not
    /// past `from` in the step's direction (1.0000000000000002 up by 2e-16 would round back to 1).
    pub(super) fn added(&self, from: f64, notches: i32, scale: f64) -> f64 {
        let size = self.step * scale;
        let sum = from + f64::from(notches) * size;
        let rounded = round_to(sum, ADDED_DECIMALS);
        // Noise is a share of the step, or a few units in the last place of a large sum (1234567.1 + 0.1).
        let noise = (size * ADDED_TOLERANCE).max(sum.abs() * 4.0 * f64::EPSILON);
        // Rounding must not undo or reverse the step: the rounded sum lies past `from` on the sum's side.
        let forward = (rounded - from) * (sum - from) > 0.0;
        self.settle(if rounded.is_finite() && forward && (rounded - sum).abs() <= noise { rounded } else { sum })
    }

    /// The value `notches` steps of `scale` times the step from `from` as it is, its decimals kept (by 1, 2.5 goes up
    /// to 3.5 and down to 1.5), held to the range.
    pub(super) fn offset(&self, from: f64, notches: i32, scale: f64) -> f64 {
        let size = self.step * scale;
        let sum = from + f64::from(notches) * size;
        let decimals = KEPT_DECIMALS.max(decimals_for_step(size)).min(MAX_KEPT_DECIMALS);
        let rounded = round_to(sum, decimals);
        // A sum too large to scale by the decimals overflows to infinity: it is kept as it is.
        self.settle(if rounded.is_finite() { rounded } else { sum })
    }

    /// `value` on the nearest multiple of the step.
    fn snap(&self, value: f64) -> f64 {
        round_to(snap_to_step(value, self.step, 0.0, f64::NEG_INFINITY..=f64::INFINITY), decimals_for_step(self.step))
    }
}

/// The places [`Rule::added`] rounds its sum to: the most places a step's decimals are counted to (12), short of float
/// noise.
const ADDED_DECIMALS: usize = 12;

/// How far, relative to the step, rounding to [`ADDED_DECIMALS`] places may move a sum for [`Rule::added`] to round
/// it: float noise (0.001 × 10 is 0.010000000000000002) or a step with no finite decimal form (1/3) passes, a step or
/// a value with digits past those places (1.5e-12) does not.
const ADDED_TOLERANCE: f64 = 1e-9;

/// Round to a finite stored f32, choosing the adjacent representable value inward at a range edge.
/// A range narrower than the gap between f32 values may have no representable value.
pub(super) fn in_f32_range(value: f64, range: Option<&RangeInclusive<f64>>) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let (a, b) = range.map_or((f64::from(f32::MIN), f64::from(f32::MAX)), |r| (*r.start(), *r.end()));
    let (low, high) = (a.min(b).max(f64::from(f32::MIN)), a.max(b).min(f64::from(f32::MAX)));
    if low > high {
        return None;
    }
    let mut rounded = value.clamp(low, high) as f32;
    if f64::from(rounded) < low {
        rounded = rounded.next_up();
    }
    if f64::from(rounded) > high {
        rounded = rounded.next_down();
    }
    let rounded = f64::from(rounded);
    (rounded.is_finite() && (low..=high).contains(&rounded)).then_some(rounded)
}

/// Whether `step` is a whole number of at least one, up to the rounding error of a unit conversion (25.4 cm is
/// 9.999999999999998 in).
fn is_whole_grid(step: f64) -> bool {
    let whole = step.round();
    whole.is_finite() && whole >= 1.0 && (step - whole).abs() <= 1e-12 * step.abs()
}

/// `value` rounded to `decimals` decimal places.
pub(crate) fn round_to(value: f64, decimals: usize) -> f64 {
    let Ok(decimals) = i32::try_from(decimals) else { return value };
    let scale = 10f64.powi(decimals);
    let scaled = value * scale;
    if !scale.is_finite() || scale == 0.0 || !scaled.is_finite() {
        return value;
    }
    scaled.round() / scale
}

/// Round at the configured storage precision when that rounding can be represented.
pub(super) fn round_stored(value: f64, places: Option<usize>) -> f64 {
    let Some(places) = places.and_then(|places| i32::try_from(places).ok()) else { return value };
    let scale = 10f64.powi(places);
    let rounded = (value * scale).round() / scale;
    if rounded.is_finite() { rounded } else { value }
}

/// `value` cut toward zero to `decimals` decimal places. A value already at that precision stays: 1.15 scaled by 100 is
/// a hair under 115 in binary, and is still 1.15, while 1.159 is 1.15 and 2.5 at no decimals is 2. Only a few units of
/// the last place count as "already there", so a fraction just past the precision is still cut at many decimals.
fn truncate_to(value: f64, decimals: usize) -> f64 {
    truncate_within(value, decimals, 0.0)
}

/// [`truncate_to`] for a `value` worked out from numbers as large as `magnitude`, whose rounding error it carries: the
/// few units of the last place are those of the larger of the two.
fn truncate_within(value: f64, decimals: usize, magnitude: f64) -> f64 {
    let scale = 10f64.powi(i32::try_from(decimals).unwrap_or(0));
    let scaled = value * scale;
    let nearest = scaled.round();
    let tolerance = 16.0 * f64::EPSILON * nearest.abs().max(magnitude * scale).max(1.0);
    let cut = if (scaled - nearest).abs() <= tolerance { nearest } else { scaled.trunc() };
    cut / scale
}

/// The farthest from a whole number [`whole_within_error`] reads a value as that number. A few units of the last place
/// of a large number are a fraction someone can type (half a unit from 2^48 on), and this far off is one at any size.
const MOST_WHOLE_ERROR: f64 = 1e-6;

/// The whole number `value` is within a few units of the last place of, else `value`: what arithmetic on decimal
/// numbers leaves of a whole result (0.29*100 is a hair under 29), as [`truncate_to`] reads it, up to
/// [`MOST_WHOLE_ERROR`].
fn whole_within_error(value: f64) -> f64 {
    let nearest = value.round();
    let tolerance = (16.0 * f64::EPSILON * nearest.abs().max(1.0)).min(MOST_WHOLE_ERROR);
    if (value - nearest).abs() <= tolerance { nearest } else { value }
}

/// `value` cut toward `start` to `decimals` decimal places: the travel from `start` is cut toward zero and added back,
/// so the cut goes the way the scrub came from whatever the sign of the values. A `start` that is not at that
/// precision is rounded to it.
pub(super) fn truncate_toward(start: f64, value: f64, decimals: usize) -> f64 {
    round_to(start + truncate_within(value - start, decimals, start.abs().max(value.abs())), decimals)
}

/// The scale of a step by an arrow key: Shift moves `LARGE_STEPS` steps, Alt a share of one where the field's
/// decimals show that share (`fine_shows`), both together one.
pub(super) fn key_scale(mods: MoveMods, fine_shows: bool) -> f64 {
    match (mods.extend, mods.fine) {
        (true, false) => LARGE_STEPS,
        (false, true) if fine_shows => 1.0 / LARGE_STEPS,
        _ => 1.0,
    }
}

/// Whether `text` is a plain number rather than an expression, a ratio (`a/b`, `a:b`) or a relative input, which apply
/// on commit only.
fn is_plain(text: &str) -> bool {
    let text = text.trim();
    !text.starts_with(['+', '*', '/', ':']) && text.chars().skip(1).all(|c| !matches!(c, '+' | '-' | '*' | '/' | ':' | '(' | ')'))
}

/// Whether `text` has a product sign that [`is_plain`] lets through: `×`, `÷`, or an `x` or `X` with a number after
/// it. Any other `x` is part of a unit (`4px`, `4px²`).
fn has_product_sign(text: &str) -> bool {
    text.contains(['×', '÷'])
        || text.split(['x', 'X']).skip(1).any(|after| {
            let after = after.trim_start();
            let after = after.strip_prefix(['.', ',', '\u{66b}']).unwrap_or(after);
            after.starts_with(|c| craft_i18n::decimal_digit(c).is_some())
        })
}

/// The field's codec with what a committed value is held to: the range, the step grid when typed values snap, and
/// the decimals a committed value is rounded to. A plain number applies as it is typed unless typed values snap or
/// the inline look defers them, which apply on commit only, and unless the field applies on commit
/// (`NumberField::applies_on_commit`). While the field shows no value (a mixed binding) typed numbers apply on commit only,
/// and empty text is not a value: it would clear every target, so the draft stays open until Escape or a focus
/// loss restores the mixed display. Text that spells a name of the presets (case ignored) is that name.
pub(super) struct Ruled<V> {
    pub(super) inner: NumberCodec,
    pub(super) rule: Rule,
    pub(super) snap: bool,
    pub(super) commit_typed: bool,
    pub(super) live_expressions: bool,
    pub(super) defer_plain: bool,
    /// Typed text applies on commit only (`NumberField::applies_on_commit`).
    pub(super) on_commit: bool,
    /// The text a focused step put in the draft and the stored number it stands for: that text reads as that number,
    /// without the rounding or snapping of typed text, while the number is in the range (`SteppedDraft`).
    pub(super) stepped: Option<(String, f64)>,
    pub(super) round_trip_f32: bool,
    /// The original stored-unit range, before the display rule limits its samples to finite f32.
    pub(super) stored_range: Option<RangeInclusive<f64>>,
    /// An unsnapped typed number at or past a range end keeps that exact end ([`super::NumberField::stored_offsets`]).
    pub(super) exact_ends: bool,
    /// A typed number is cut toward zero to `decimals` instead of rounded.
    pub(super) truncate: bool,
    pub(super) decimals: Option<usize>,
    /// The most decimals the field shows when the caller sets them apart from the typed ones
    /// (`NumberField::display_max_decimals`, `NumberField::fixed_decimals`), so a value it holds can show more of them.
    pub(super) shown_places: Option<usize>,
    /// A typed number with a fraction is held like one past the range (`NumberField::whole_only`).
    pub(super) whole_only: bool,
    pub(super) reject_fractional_typing: bool,
    /// A typed decimal separator never reaches the text (`NumberField::refuse_typed_decimal`).
    pub(super) refuse_typed_decimal: bool,
    /// A typed period or letter never reaches the draft.
    pub(super) refuse_typed_period_and_letters: bool,
    /// A typed letter other than the product sign `x` or `X`, or the decimal separator the locale does not write, never
    /// reaches the text (`NumberField::refuse_typed_letters`).
    pub(super) refuse_typed_letters: bool,
    /// A typed letter, `x` and `X` included, never reaches the text (`NumberField::refuse_every_typed_letter`).
    pub(super) refuse_every_typed_letter: bool,
    /// A typed number with a fraction is not applied as typed; it waits for the commit (`NumberField::commit_fractions`).
    pub(super) fractions_wait: bool,
    pub(super) clamp_display: bool,
    pub(super) numeric_only: bool,
    /// A typed number that would round on commit keeps the field's value instead, and notes the hold; see
    /// `NumberField::keeps_on_rounding`.
    pub(super) keeps_on_rounding: bool,
    /// A typed fraction is cut toward zero, and a number typed in another unit than `shown_unit` goes to the nearest
    /// whole number without a hold (`NumberField::invalid_fractions`).
    pub(super) invalid_fractions: bool,
    /// The unit the field shows, which a typed number may name without being a conversion.
    pub(super) shown_unit: Option<UnitKind>,
    /// The unit a number typed without one is in, when the field's lengths name one (`LengthUnits::bare_in`).
    pub(super) bare_unit: Option<UnitKind>,
    pub(super) mixed: bool,
    pub(super) positive_only: bool,
    /// A typed number outside the range is not applied as typed; it waits for the commit.
    pub(super) outside_waits: bool,
    pub(super) names: Vec<(u32, String)>,
    /// The unit written before and after the number in the text itself (the status zoom's "100%", the inline look's
    /// "720 pt"): shown, typed over and read back with the number.
    pub(super) affixes: Option<(String, String)>,
    /// How many shown units make one stored unit (1 for a field that shows what it holds).
    pub(super) scale: f64,
    pub(super) value: PhantomData<fn() -> V>,
}

impl<V> Clone for Ruled<V> {
    fn clone(&self) -> Self {
        Ruled {
            inner: self.inner.clone(),
            rule: self.rule.clone(),
            snap: self.snap,
            commit_typed: self.commit_typed,
            live_expressions: self.live_expressions,
            defer_plain: self.defer_plain,
            on_commit: self.on_commit,
            stepped: self.stepped.clone(),
            round_trip_f32: self.round_trip_f32,
            stored_range: self.stored_range.clone(),
            exact_ends: self.exact_ends,
            truncate: self.truncate,
            decimals: self.decimals,
            shown_places: self.shown_places,
            whole_only: self.whole_only,
            reject_fractional_typing: self.reject_fractional_typing,
            refuse_typed_decimal: self.refuse_typed_decimal,
            refuse_typed_period_and_letters: self.refuse_typed_period_and_letters,
            refuse_typed_letters: self.refuse_typed_letters,
            refuse_every_typed_letter: self.refuse_every_typed_letter,
            fractions_wait: self.fractions_wait,
            clamp_display: self.clamp_display,
            numeric_only: self.numeric_only,
            keeps_on_rounding: self.keeps_on_rounding,
            invalid_fractions: self.invalid_fractions,
            shown_unit: self.shown_unit,
            bare_unit: self.bare_unit,
            mixed: self.mixed,
            positive_only: self.positive_only,
            outside_waits: self.outside_waits,
            names: self.names.clone(),
            affixes: self.affixes.clone(),
            scale: self.scale,
            value: PhantomData,
        }
    }
}

impl<V: NumberValue> Ruled<V> {
    /// The texts the field is sized for: both ends of the range and the number one place of the last decimal just
    /// inside each, with a longer one for an end too large to hold that place, at most six, each written with its unit;
    /// for a name or an open range, the value alone. These are the candidates [`NumberCodec::widest`] weighs by
    /// character count, kept apart so a field can weigh them by the width they take in the face it paints. A field
    /// fitted to its value ([`super::NumberFit::Value`]) is sized for the value alone. With a caller's `format` each sample is that format's text of the number, the whole text the
    /// field shows at rest.
    pub(super) fn samples(&self, current: &V, fit: super::NumberFit, format: Option<&NumberFormat<'_>>) -> impl Iterator<Item = String> {
        let ranged = fit == super::NumberFit::Range && self.rule.low.is_finite() && self.rule.high.is_finite();
        let samples: Vec<String> = if current.named().is_none() && ranged {
            // Cap ordinary samples at the commit precision. A display override keeps its own precision.
            let cap = self.decimals.map(|places| places.max(self.shown_places.unwrap_or(0)));
            let codec = cap.map_or_else(|| self.inner.clone(), |places| self.inner.clone().at_most(places));
            let range = self.rule.low..=self.rule.high;
            match format {
                Some(format) => codec.range_numbers(&range).map(|number| format.text(number)).collect(),
                None => codec.range_samples(&range).map(|text| self.written(text)).collect(),
            }
        } else {
            let formatted = format.zip(self.shown(current).filter(|_| current.named().is_none() && !self.mixed));
            vec![formatted.map_or_else(|| self.format(current), |(format, number)| format.text(number))]
        };
        samples.into_iter()
    }

    fn held(&self, number: f64) -> f64 {
        // A whole-only field does not snap to a fractional step: the snap would round a typed fraction a first time, so
        // 12.49 by 0.25 would commit 13.
        let snaps = self.snap && (!self.whole_only || is_whole_grid(self.rule.step));
        // A whole-only field stops at the last whole number inside a fractional end. A range with no whole number in it
        // keeps its own ends.
        let whole = self.whole_only.then(|| whole_bounds(self.rule.low, self.rule.high, self.scale)).filter(|(low, high)| low <= high);
        // With exact ends, an unsnapped typed value at or past a range end keeps that exact end instead of rounding first.
        if let Some(range) = self.stored_range.as_ref().filter(|_| self.exact_ends && !snaps && whole.is_none()) {
            if number <= self.rule.low || number >= self.rule.high {
                return self.rule.settle(number);
            }
            let stored = number / self.scale;
            if stored == *range.start() || stored == *range.end() {
                return number;
            }
        }
        let number = match self.decimals {
            Some(decimals) if self.truncate => truncate_to(number, decimals),
            _ => number,
        };
        let snapped = if snaps { self.rule.snap(number) } else { number };
        let rounded = self.decimals.map_or(snapped, |decimals| round_to(snapped, decimals));
        whole.map_or_else(|| self.rule.settle(rounded), |(low, high)| rounded.clamp(low, high))
    }

    /// The stored number in the field's units, before display clamping.
    fn in_shown_units(&self, v: &V) -> Option<f64> {
        v.number().filter(|number| number.is_finite()).map(|number| number * self.scale)
    }

    /// The number the value holds, as the field shows it; a non-finite number is shown as no number.
    fn shown(&self, v: &V) -> Option<f64> {
        self.in_shown_units(v).map(|number| self.rule.displayed(number, self.clamp_display))
    }

    /// Keep only existing affix text. A whitespace-trimmed unit must contain a nonnumeric character, or its
    /// digits could be new input instead ("12" must not lose a "2" suffix whose separator was deleted).
    fn draft_affix<'a>(&self, text: &str, affix: &'a str, prefix: bool) -> Option<&'a str> {
        [affix, affix.trim()].into_iter().find(|part| {
            !part.is_empty()
                && (*part == affix || part.chars().any(|c| !self.filter(c)))
                && if prefix { text.starts_with(*part) } else { text.ends_with(*part) }
        })
    }

    /// The number of `v` as the codec writes it, without the unit around it.
    pub(super) fn number_text(&self, v: &V) -> String {
        self.inner.format(&self.shown(v))
    }

    /// `text` with the unit written around it; empty text stays empty.
    fn written(&self, text: String) -> String {
        match &self.affixes {
            Some((before, after)) if !text.is_empty() => format!("{before}{text}{after}"),
            _ => text,
        }
    }

    /// A typed number outside the range, or with a fraction, in a field whose such entries wait for the commit
    /// (`outside_waits`, `fractions_wait`).
    fn waits(&self, text: &str) -> bool {
        if !self.outside_waits && !self.fractions_wait {
            return false;
        }
        let Ok((Some(number), _)) = self.read_draft(text, None) else { return false };
        (self.outside_waits && !(self.rule.low..=self.rule.high).contains(&number)) || (self.fractions_wait && number.fract() != 0.0)
    }

    fn check_unrounded_range(&self) -> bool {
        self.outside_waits && self.round_trip_f32 && self.stored_range.is_some()
    }

    fn read_draft(&self, text: &str, start: Option<f64>) -> Result<(Option<f64>, ParseNote), NotAValue> {
        let own = self.unwritten(text);
        if self.check_unrounded_range() {
            return self.inner.parse_unrounded(own, start);
        }
        if !self.round_trip_f32 || !self.whole_only {
            return self.inner.parse_tagged(own, &start);
        }
        let (number, note) = self.inner.parse_unrounded(own, start)?;
        let Some(number) = number else { return Ok((None, note)) };
        let rounded = number as f32;
        if !rounded.is_finite() {
            return Err(NotAValue);
        }
        let number = if self.types_exact_number(own, start, note) { whole_within_error(number) } else { f64::from(rounded) };
        Ok((Some(number), note))
    }

    /// Whether `own` is a plain number in an f32 field that takes whole numbers only: its fraction counts as typed,
    /// also where the nearest f32 is a whole number (50.0000001). An expression counts by its f32, since it can carry
    /// the rounding error of its parts and of the value it starts from, and so does a share of that value (`50%`). So
    /// does text that only a parser of the host's own reads, such as a word.
    fn types_exact_number(&self, own: &str, start: Option<f64>, note: ParseNote) -> bool {
        if self.inner.has_primary_reader() {
            return false;
        }
        let number = own.trim_start().strip_prefix('+').filter(|_| start.is_none() || self.inner.reads_plus_as_sign()).unwrap_or(own);
        if note.wrong_decimal {
            // Only built-in recovery sets this note. It reads a single leading number, which can begin with a
            // relative plus. The discarded suffix does not participate in the parse.
            return !number.trim_start().starts_with('+');
        }
        let literal = is_plain(number) && !has_product_sign(number) && self.inner.reader().read(number, None).is_ok();
        literal && !self.inner.reads_share_of_start(own)
    }

    /// `text` without a leading `+` that is the number's own sign: the one an explicit-plus field writes, as a negative
    /// number's `-` is, and the one of an opted-in absolute-plus reader. Any other `+` stays, and is relative.
    fn unsigned<'a>(&self, text: &'a str) -> &'a str {
        match text.trim_start().strip_prefix('+') {
            Some(rest) if self.inner.writes_sign() || self.inner.reader().leading_plus_is_absolute() => rest,
            _ => text,
        }
    }

    /// The number `start` holds when `text` is the spelling the f32 field shows for it. A scaled f32's shortest shown
    /// text need not divide back to the same stored f32, so keeping that spelling is not an edit; the range and
    /// positive-only checks still apply to the stored number.
    fn unchanged(&self, text: &str, start: &V) -> Option<f64> {
        start.number().filter(|&number| {
            self.round_trip_f32
                && !self.mixed
                && !text.trim().is_empty()
                && text == self.format(start)
                && (!self.positive_only || number > 0.0)
                && in_f32_range(number, self.stored_range.as_ref()) == Some(number)
        })
    }

    /// `text` without display-only affixes. Keep a suffix registered with the reader: removing it would turn an
    /// explicit unit into the bare-number unit. A suffix that only ends a longer unit stays too ("30mm" keeps mm).
    /// The affixes with no number between them are empty text.
    fn unwritten<'a>(&self, text: &'a str) -> &'a str {
        let Some((before, after)) = &self.affixes else { return text };
        let text = text.trim();
        let text = text.strip_prefix(before.trim()).unwrap_or(text);
        if text.trim() == after.trim() {
            return "";
        }
        if matches!(self.inner.reader().read_tagged(&format!("1 {}", after.trim()), None), Ok((_, Some(_)))) {
            return text;
        }
        match text.strip_suffix(after.trim()) {
            Some(rest) if !rest.ends_with(char::is_alphabetic) => rest,
            _ => text,
        }
    }

    /// The name `text` spells, as a value of the field's type.
    fn name_of(&self, text: &str) -> Option<V> {
        let text = text.trim();
        self.names.iter().find(|(_, name)| name.eq_ignore_ascii_case(text)).and_then(|(id, _)| V::from_name(*id))
    }

    /// Whether `text` is the number that the field shows for `start`, in any spelling (`4.0` for `4`), in a field that
    /// reads a number without a unit in another unit than the one it shows. Read as typed, it would change the value
    /// though the number stays. With the unit in the text itself, a number without it is an edit. A parser of the host's
    /// own reads every text its way.
    fn restates_shown(&self, text: &str, start: &V) -> bool {
        if self.affixes.is_some() || self.mixed || self.inner.has_primary_reader() || !is_plain(text) || has_product_sign(text) {
            return false;
        }
        // A strict field reports a wrong decimal mark.
        if !matches!(self.inner.parse_tagged(text, &None), Ok((Some(_), note)) if !note.wrong_decimal) {
            return false;
        }
        let own = self.inner.reader();
        let in_shown = own.clone().bare(1.0);
        let read = |text: &str| in_shown.read(text, None).ok();
        // Only a number without a unit reads otherwise with the field's own reader. A 0 is 0 in both, and is stored.
        read(text).is_some_and(|number| own.read(text, None) != Ok(number) && read(&self.format(start)) == Some(number))
    }
}

impl<V: NumberValue> Codec for Ruled<V> {
    type Value = V;

    fn format(&self, v: &V) -> String {
        // A mixed field of a type with no blank value is handed a placeholder number; it shows empty.
        if self.mixed && V::blank().is_none() {
            return String::new();
        }
        match v.named().and_then(|id| self.names.iter().find(|(name, _)| *name == id)) {
            Some((_, label)) => label.clone(),
            None => self.written(self.number_text(v)),
        }
    }

    fn parse(&self, text: &str, start: &V) -> Result<V, NotAValue> {
        self.parse_tagged(text, start).map(|(value, _)| value)
    }

    /// The inner codec's note, with `held` set to the number read (in shown units) when it lies outside the range, or
    /// has a fraction in a field that takes whole numbers only; snapping and rounding are not holding, except in a
    /// field that keeps on rounding: a number there that would round in place keeps the value the field held, and the
    /// read number stands in the note as a hold. A name or a blank gives the default note.
    fn parse_tagged(&self, text: &str, start: &V) -> Result<(V, ParseNote), NotAValue> {
        if let Some(name) = self.name_of(text) {
            return Ok((name, ParseNote::default()));
        }
        // A range that changed since the step no longer holds the stepped number: the text reads as typed text then.
        if let Some((stepped, number)) = &self.stepped
            && stepped == text
            && (self.rule.low..=self.rule.high).contains(&(number * self.scale))
        {
            return Ok((V::of_number(*number), ParseNote::default()));
        }
        if text.trim().is_empty() && (self.mixed || V::blank().is_none()) {
            return Err(NotAValue);
        }
        if let Some(number) = start.number()
            && (!self.positive_only || number > 0.0)
            && (self.rule.low..=self.rule.high).contains(&(number * self.scale))
            && self.restates_shown(text, start)
        {
            return Ok((V::of_number(number), ParseNote::default()));
        }
        let unchanged = self.unchanged(text, start);
        let rejects_fraction = self.whole_only && self.reject_fractional_typing && !self.mixed;
        if !rejects_fraction && let Some(number) = unchanged {
            return Ok((V::of_number(number), ParseNote::default()));
        }
        let shown = self.in_shown_units(start);
        let refused = self.inner.misreads(self.unwritten(text), &shown);
        // The fallback replaces text that is no number. The unchanged display spelling is the number it shows, also
        // where the codec's own parser refuses it.
        let misread = refused && unchanged.is_none();
        // Check a rejecting field's input before f32 conversion can round a fractional value to a whole number.
        // The fallback for text that is no number is in shown units: it is read unrounded, so the f32 check below
        // follows the scale.
        let parsed = if misread {
            self.inner.parse_unrounded(self.unwritten(text), shown)
        } else if rejects_fraction && self.round_trip_f32 {
            self.inner.clone().round_trip_f32(false).parse_tagged(self.unwritten(text), &shown)
        } else {
            self.read_draft(text, shown)
        };
        // For the unchanged display spelling, the ordinary reader can supply the shown value when the custom parser
        // refuses it: the number without its unit, in the unit the field shows. Put that value through the same
        // fraction check.
        let (read, mut note) = match parsed {
            result if unchanged.is_some() && (refused || result.is_err()) => {
                let in_shown = self.inner.reader().clone().bare(1.0);
                (in_shown.read(&self.number_text(start), None).ok(), ParseNote::default())
            }
            result => result?,
        };
        // The value that stands in for text that is no number is the field's own: it is neither held to the range,
        // rounded or refused as a typed number would be, so the commit has no alert and holds nothing back.
        if misread && let Some(fallback) = read {
            let mut stored = fallback / self.scale;
            if self.round_trip_f32 {
                let rounded = stored as f32;
                if !rounded.is_finite() {
                    return Err(NotAValue);
                }
                stored = f64::from(rounded);
            }
            return Ok((V::of_number(stored), ParseNote::default()));
        }
        if let Some(number) = unchanged
            && !read.is_some_and(|read| read.fract() != 0.0)
        {
            return Ok((V::of_number(number), ParseNote::default()));
        }
        match read {
            Some(typed) => {
                let number = if self.check_unrounded_range() { f64::from(typed as f32) } else { typed };
                if self.check_unrounded_range() && !number.is_finite() {
                    return Err(NotAValue);
                }
                if self.positive_only && number <= 0.0 {
                    return Err(NotAValue);
                }
                // The f32 of a plain number can be whole where the typed number is not.
                let number = if number != typed && self.whole_only && self.types_exact_number(self.unwritten(text), shown, note) {
                    whole_within_error(typed)
                } else {
                    number
                };
                // A length converted from another unit is not a typed fraction: it goes to the nearest whole number
                // before the range and the whole-number rule read it, so neither reports its decimals.
                // A number with no unit is in the unit the field reads bare numbers in, which need not be the shown one.
                let typed_in = note.unit.map_or(self.bare_unit.or(self.shown_unit), UnitKind::from_tag);
                let converted = self.invalid_fractions && typed_in != self.shown_unit;
                // An expression's rounding error is no typed fraction either: 0.29*100 is a hair under 29 and is 29.
                let (typed, number) = match (converted, self.invalid_fractions) {
                    (true, _) => (typed.round(), number.round()),
                    (false, true) => (whole_within_error(typed), whole_within_error(number)),
                    (false, false) => (typed, number),
                };
                let outside = typed < self.rule.low || typed > self.rule.high;
                let fraction = self.whole_only && number.fract() != 0.0;
                let rounds = self.keeps_on_rounding && !outside && self.decimals.is_some_and(|places| round_to(number, places) != number);
                note.held = if outside { Some(typed) } else { (fraction || rounds).then_some(number) };
                // Reject before the text step changes the shown value: a scrub may begin in this same pass.
                // A mixed field's start is only a text placeholder, never a value to write over every target.
                if fraction && self.reject_fractional_typing && !self.mixed {
                    return Ok((start.clone(), note));
                }
                // Where the range holds no whole number, a number past it takes the end it passed: rounding it first
                // could pass the other end (0.45 past 0.2..=0.4 rounds to 0).
                let (low, high) = whole_bounds(self.rule.low, self.rule.high, self.scale);
                let passed = self.invalid_fractions && outside && low > high;
                let kept = if passed || self.check_unrounded_range() && outside && !self.whole_only {
                    self.rule.settle(typed)
                } else {
                    // An invalid fraction is cut, not rounded: 12.5 keeps 12. A number past the range is held to it as
                    // it is, not cut first.
                    let whole = if fraction && self.invalid_fractions && !outside { number.trunc() } else { number };
                    if rounds { self.shown(start) } else { None }.unwrap_or_else(|| self.held(whole))
                };
                let stored = if self.round_trip_f32 {
                    in_f32_range(kept / self.scale, self.stored_range.as_ref()).ok_or(NotAValue)?
                } else {
                    Rule::new(self.stored_range.as_ref(), None).store_shown(kept, self.scale)
                };
                Ok((V::of_number(stored), note))
            }
            None => V::blank().map(|blank| (blank, ParseNote::default())).ok_or(NotAValue),
        }
    }

    fn applies_as_typed(&self, text: &str) -> bool {
        if self.commit_typed || self.waits(text) {
            return false;
        }
        let text = self.unwritten(text);
        let trimmed = text.trim_start();
        let plain = self.unsigned(text);
        let live = if !self.live_expressions {
            is_plain(plain)
        } else if trimmed.starts_with('+') {
            // The custom reader sees the original sign and may add the expression to the starting value.
            // Keep plain signed values like +4px, but also recognize the reader's other product operators.
            is_plain(plain) && !has_product_sign(plain)
        } else {
            !trimmed.starts_with(['*', '/', '×', '÷']) && !trimmed.contains(':')
        };
        // Cleared text waits for the commit, also where the codec reads it as a number (`NumberCodec::empty_as`). A
        // strict field's wrong decimal mark is an invalid entry: it waits for the commit, which reports it.
        !(self.whole_only && self.reject_fractional_typing)
            && !self.snap
            && !self.defer_plain
            && !self.on_commit
            && !self.mixed
            && !text.trim().is_empty()
            && live
            && matches!(self.inner.parse_tagged(text, &None), Ok((Some(_), note)) if !note.wrong_decimal)
            // Text that is no number commits as the field's fallback, but a draft shown invalid proposes nothing.
            && !self.inner.misreads(text, &None)
    }

    fn is_blank(&self, text: &str) -> bool {
        self.unwritten(text).trim().is_empty()
    }

    fn misreads(&self, text: &str, start: &V) -> bool {
        self.name_of(text).is_none()
            && self.inner.misreads(self.unwritten(text), &self.in_shown_units(start))
            && self.unchanged(text, start).is_none()
    }

    /// A waiting entry stays as typed, so the commit after a Tab or a held press still clamps it and reports the range.
    fn rewrites(&self, text: &str) -> bool {
        !self.waits(text)
    }

    fn filter(&self, c: char) -> bool {
        self.inner.filter(c) || (!self.numeric_only && !self.names.is_empty() && c.is_alphabetic())
    }

    fn filter_draft(&self, text: &str) -> String {
        // Retain recognizable affixes already in the draft, including a unit whose separator was deleted.
        // Keeping the matched substrings prevents unit digits joining the number without recreating deleted text.
        let (prefix, body, suffix) = if self.numeric_only
            && let Some((before, after)) = &self.affixes
        {
            let prefix = self.draft_affix(text, before, true).unwrap_or("");
            let body = text.strip_prefix(prefix).unwrap_or(text);
            let suffix = self.draft_affix(body, after, false).unwrap_or("");
            let body = body.strip_suffix(suffix).unwrap_or(body);
            (prefix, body, suffix)
        } else {
            ("", text, "")
        };
        let mut filtered = String::with_capacity(text.len());
        filtered.push_str(prefix);
        filtered.extend(body.chars().filter(|c| self.filter(*c)));
        filtered.push_str(suffix);
        filtered
    }

    /// A field that refuses a typed decimal separator takes none of ".", "," and U+066B (the Arabic one), whatever the
    /// locale writes; a pasted fraction keeps its separator. One that refuses typed letters takes neither them, except
    /// the reader's product signs `x` and `X`, nor a separator the locale does not write. One that refuses every typed
    /// letter takes no letter, those signs included, and every separator. One that refuses typed periods and letters
    /// takes no "." and no letter in any locale. Paste and composition use the ordinary parser.
    fn key_rule(&self, c: char) -> bool {
        let separator = matches!(c, '.' | ',' | '\u{66b}');
        let foreign = separator && c != self.inner.reader().decimal_separator();
        let letter = c.is_alphabetic() && !matches!(c, 'x' | 'X');
        let refused_period_or_letter = self.refuse_typed_period_and_letters && (c == '.' || c.is_alphabetic());
        !(self.refuse_typed_decimal && separator)
            && !(self.refuse_typed_letters && (letter || foreign))
            && !(self.refuse_every_typed_letter && c.is_alphabetic())
            && !refused_period_or_letter
            && self.inner.key_rule(c)
    }

    fn normalise(&self, text: &str, v: &V) -> String {
        match v.named() {
            Some(_) => self.format(v),
            None => self.written(self.inner.normalise(self.unwritten(text), &self.shown(v))),
        }
    }

    fn caret_on_focus(&self, text: &str) -> craft_behavior::Caret {
        self.inner.caret_on_focus(text)
    }

    fn sample(&self, current: &V) -> Cow<'_, str> {
        // The codec outlives a pass and holds no caller's format; the field measures a formatted range itself
        // (`samples` with the format), so this is the codec's own text.
        Cow::Owned(self.samples(current, super::NumberFit::Range, None).max_by_key(|text| text.chars().count()).unwrap_or_default())
    }
}
