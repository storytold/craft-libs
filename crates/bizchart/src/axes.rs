//! The two value axes of a scatter or bubble chart, and their scales.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Kind, LayoutError};

/// The most tick intervals an axis is given. A step set by hand that would give more is
/// multiplied by the least whole number that brings it within this, so its ticks stay on
/// multiples of the step set.
pub const MAX_TICKS: usize = 500;

/// Ticks are at least this many times the height of a tick label apart, so there is about a line
/// of text from one to the next.
pub(crate) const TICK_PITCH_EM: f64 = 1.2;

/// A chart's value axes. Scatter and bubble charts draw them; the other kinds draw no axis and
/// ignore them.
///
/// Each axis has a range, a step, a side and a title of its own. JSON `axes`, left out when it is
/// the default, which draws none; [`ChartSpec::new`](crate::ChartSpec::new) shows both in a
/// scatter or bubble chart ([`Axes::for_kind`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Axes {
    /// The Y axis: up the left side of the plot, or with [`AxisSide::Opposite`] the right one.
    #[serde(skip_serializing_if = "ValueAxis::is_default")]
    pub value: ValueAxis,
    /// The X axis: along the bottom, or with [`AxisSide::Opposite`] along the top.
    #[serde(skip_serializing_if = "ValueAxis::is_default")]
    pub x: ValueAxis,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Axes {
    /// Whether these are the default axes (so they needn't be written).
    pub fn is_default(&self) -> bool {
        *self == Axes::default()
    }

    /// The axes a new chart of `kind` starts with: both shown in a scatter or bubble chart, which
    /// says little without them, and none in the other kinds.
    pub fn for_kind(kind: Kind) -> Self {
        if !kind.is_points() {
            return Self::default();
        }
        Self { value: ValueAxis::shown(), x: ValueAxis::shown(), extra: Map::new() }
    }
}

/// Which side of the plot an axis sits on. JSON `"default"` or `"opposite"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AxisSide {
    /// The usual side: the left for the Y axis, the bottom for the X axis.
    #[default]
    Default,
    /// The other side: the right for the Y axis, the top for the X axis.
    Opposite,
}

impl AxisSide {
    /// Whether this is [`AxisSide::Default`] (so it needn't be written).
    pub fn is_default(&self) -> bool {
        *self == AxisSide::Default
    }
}

/// A value axis. Its parts are switched on one by one, and all are off by default.
///
/// **Range** (`min` and `max` unset): the values the axis has, with room for the markers at its
/// ends. It is not stretched to 0, but room for a marker never takes it across 0. A drawn axis
/// rounds an automatic end outward to a multiple of the step. A fixed end is kept as set if every
/// value stays on the scale; one that would cut a point off is automatic instead, so a change of
/// data never hides one.
///
/// **Step** (`step` unset): the smallest of 1, 2 or 5 × a power of ten whose ticks are at least 1.2
/// lines of text apart, and on the X axis far enough apart for the widest number to fit between
/// them.
///
/// JSON: `{"line": true, "ticks": true, "labels": true, "gridlines": true, "title": "EUR m",
/// "side": "opposite", "min": 0, "max": 50, "step": 10}`; every field left out when it is its
/// default, and unknown keys kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ValueAxis {
    /// The axis line, along the plot's edge.
    #[serde(skip_serializing_if = "is_false")]
    pub line: bool,
    /// Tick marks: 3 pt outward from the axis line, one per tick.
    #[serde(skip_serializing_if = "is_false")]
    pub ticks: bool,
    /// The number at each tick, in the chart's value format
    /// ([`crate::LabelOptions::format_abs`]) with as many decimals as the step needs. Drawn with
    /// [`crate::TextRole::AxisLabel`].
    #[serde(skip_serializing_if = "is_false")]
    pub labels: bool,
    /// Gridlines across the plot at every tick, drawn behind the markers.
    #[serde(skip_serializing_if = "is_false")]
    pub gridlines: bool,
    /// The title, drawn with [`crate::TextRole::AxisLabel`]: in a row above the plot for the Y
    /// axis, centred past the numbers for the X axis. `None` (the default) for the name of the
    /// series its values are in, when its line, tick marks or numbers are on; a blank one draws
    /// none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The side of the plot the axis sits on.
    #[serde(skip_serializing_if = "AxisSide::is_default")]
    pub side: AxisSide,
    /// The scale's lower end, fixed; `None` (the default) for automatic. See the type's docs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The scale's upper end, fixed; `None` (the default) for automatic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// The tick step, fixed (any positive number); `None` (the default) for automatic. Numbers
    /// that a fixed step crowds are drawn and marked crowded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ValueAxis {
    /// An axis with its line, tick marks and tick labels on (no gridlines, no title), on its
    /// default side, with an automatic range and step.
    pub fn shown() -> Self {
        Self { line: true, ticks: true, labels: true, ..Self::default() }
    }

    /// Whether this is the default, hidden axis (so it needn't be written).
    pub fn is_default(&self) -> bool {
        *self == ValueAxis::default()
    }

    /// Whether the axis is drawn: any of its line, tick marks, labels or gridlines is on. Its
    /// scale then has ticks.
    pub fn is_drawn(&self) -> bool {
        self.line || self.ticks || self.labels || self.gridlines
    }

    /// Checks `min`, `max` and `step`: each finite when set, `step` above 0, and `min` below
    /// `max` when both are set.
    ///
    /// # Errors
    ///
    /// [`LayoutError::BadAxisRange`] when one of them is not as above.
    pub fn check(&self) -> Result<(), LayoutError> {
        let finite = [self.min, self.max, self.step].iter().all(|v| v.is_none_or(f64::is_finite));
        let step_ok = self.step.is_none_or(|s| s > 0.0);
        let order_ok = match (self.min, self.max) {
            (Some(lo), Some(hi)) => lo < hi,
            _ => true,
        };
        if !(finite && step_ok && order_ok) {
            return Err(LayoutError::BadAxisRange);
        }
        Ok(())
    }

    /// The scale for values from `lo` to `hi` (`lo < hi`), by the rules in the type's docs:
    /// `fits` says whether the ticks of a candidate have room, and the candidates come finest
    /// first. For an axis that is not drawn, the ends alone and no step.
    ///
    /// # Errors
    ///
    /// [`LayoutError::BadAxisRange`] as for [`ValueAxis::check`], or when `lo < hi` does not hold
    /// or either is not finite; [`LayoutError::ValueTooLarge`] when the rounded scale overflows.
    pub(crate) fn scale_with(&self, lo: f64, hi: f64, fits: &dyn Fn(&Scale) -> bool) -> Result<Scale, LayoutError> {
        self.check()?;
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return Err(LayoutError::BadAxisRange);
        }
        // A fixed end is kept only if the values stay on the scale.
        let fixed_lo = self.min.filter(|&m| m <= lo);
        let fixed_hi = self.max.filter(|&m| m >= hi);
        let lo = fixed_lo.unwrap_or(lo);
        let hi = fixed_hi.unwrap_or(hi);
        if !self.is_drawn() {
            return finite_scale(Scale { min: lo, max: hi, step: None });
        }
        let span = hi - lo;
        if !span.is_finite() {
            return Err(LayoutError::ValueTooLarge);
        }
        let round = |step: Step| -> Result<Scale, LayoutError> {
            let s = step.value();
            // Rounded outward; the data's end itself if rounding fell short of it by a hair, so
            // the scale always holds the data.
            let min = match fixed_lo {
                Some(m) => m,
                None => step.times(floor_tol(lo / s)).min(lo),
            };
            let max = match fixed_hi {
                Some(m) => m,
                None => step.times(ceil_tol(hi / s)).max(hi),
            };
            finite_scale(Scale { min, max, step: Some(s) })
        };
        if let Some(fixed) = self.step {
            // A step set by hand, made coarse enough for MAX_TICKS.
            let k = (span / (fixed * MAX_TICKS as f64)).ceil().max(1.0);
            let step = Step::exact(fixed * k);
            return round(step);
        }
        // The finest 1-2-5 step to try: one giving at most MAX_TICKS intervals.
        let mut step = Step::at_least(span / MAX_TICKS as f64);
        // The coarsest worth trying: one step reaches the farther end from 0 (or covers the
        // span when 0 is not on it), so no coarser step has fewer ticks.
        let coarsest = if lo <= 0.0 && hi >= 0.0 { lo.abs().max(hi.abs()) } else { span };
        // Each 1-2-5 step is 2 to 2.5 times the one before, so 64 tries span over 10^19: far
        // more than the MAX_TICKS intervals the finest step starts from. A step whose rounded
        // scale overflows stops the search at the one before it.
        let mut last = None;
        for _ in 0..64 {
            let s = match round(step) {
                Ok(s) => s,
                Err(e) => return last.ok_or(e),
            };
            if fits(&s) || step.value() >= coarsest {
                return Ok(s);
            }
            last = Some(s);
            step = step.next();
        }
        last.ok_or(LayoutError::ValueTooLarge)
    }
}

/// An axis's scale: the values at the plot's two ends and, when the axis is drawn, the tick step.
/// [`crate::layout`] reports a scatter or bubble chart's in [`crate::DisplayList::scale`] and
/// [`crate::DisplayList::x_scale`], so an app can tell which values a place on the plot stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    /// The value at the plot's left edge, or its bottom.
    pub min: f64,
    /// The value at the plot's right edge, or its top.
    pub max: f64,
    /// The tick step, when the axis is drawn; `None` when it is not.
    pub step: Option<f64>,
}

impl Scale {
    /// The tick values, from the first multiple of the step at or above `min` to the last at or
    /// below `max` (within rounding), at most [`MAX_TICKS`] + 1 of them. Empty with no step.
    pub fn ticks(&self) -> Vec<f64> {
        let Some(step) = self.step.filter(|s| *s > 0.0 && s.is_finite()) else {
            return Vec::new();
        };
        let first = ceil_tol(self.min / step);
        let last = floor_tol(self.max / step);
        if !(first.is_finite() && last.is_finite()) || last < first {
            return Vec::new();
        }
        let n = ((last - first) as usize).min(MAX_TICKS);
        let exact = Step::exact(step);
        (0..=n).map(|k| exact.times(first + k as f64)).collect()
    }

    /// The distance between ticks along a plot `len` points long; `None` with no step.
    pub fn pitch(&self, len: f64) -> Option<f64> {
        let step = self.step?;
        let span = self.max - self.min;
        (span > 0.0).then(|| len * step / span)
    }
}

fn finite_scale(s: Scale) -> Result<Scale, LayoutError> {
    let ok = s.min.is_finite() && s.max.is_finite() && (s.max - s.min).is_finite() && s.min < s.max && s.step.is_none_or(f64::is_finite);
    if ok { Ok(s) } else { Err(LayoutError::ValueTooLarge) }
}

/// A tick step: `mantissa` × 10^`exp` for the 1-2-5 series, or a step set by hand.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// 1, 2 or 5 × 10^exp.
    Series { mantissa: u8, exp: i32 },
    /// A step given as it is.
    Exact(f64),
}

impl Step {
    fn exact(v: f64) -> Self {
        Step::Exact(v)
    }

    /// The smallest 1-2-5 step at or above `v` (positive and finite), or 1 otherwise.
    fn at_least(v: f64) -> Self {
        if !(v.is_finite() && v > 0.0) {
            return Step::Series { mantissa: 1, exp: 0 };
        }
        // An exponent near log10(v); the loop corrects rounding either way.
        let exp = (v.log10().floor() as i32).clamp(-320, 310);
        let mut s = Step::Series { mantissa: 1, exp };
        // Go down until below v, then up to the first at or above it.
        for _ in 0..8 {
            if s.value() < v {
                break;
            }
            s = s.prev();
        }
        for _ in 0..16 {
            if s.value() >= v {
                break;
            }
            s = s.next();
        }
        s
    }

    fn next(self) -> Self {
        match self {
            Step::Series { mantissa: 1, exp } => Step::Series { mantissa: 2, exp },
            Step::Series { mantissa: 2, exp } => Step::Series { mantissa: 5, exp },
            Step::Series { exp, .. } => Step::Series { mantissa: 1, exp: exp.saturating_add(1) },
            Step::Exact(v) => Step::Exact(v * 2.0),
        }
    }

    fn prev(self) -> Self {
        match self {
            Step::Series { mantissa: 5, exp } => Step::Series { mantissa: 2, exp },
            Step::Series { mantissa: 2, exp } => Step::Series { mantissa: 1, exp },
            Step::Series { exp, .. } => Step::Series { mantissa: 5, exp: exp.saturating_sub(1) },
            Step::Exact(v) => Step::Exact(v / 2.0),
        }
    }

    fn value(self) -> f64 {
        self.times(1.0)
    }

    /// `k` steps, computed so a decimal step lands on the nearest double (`27 × 0.2` is `5.4`,
    /// not `5.4000000000000004`).
    fn times(self, k: f64) -> f64 {
        match self {
            Step::Series { mantissa, exp } => {
                let m = k * f64::from(mantissa);
                if (0..=22).contains(&exp) {
                    // 10^exp is exact up to 10^22, so the product rounds once.
                    m * 10f64.powi(exp)
                } else if (-22..0).contains(&exp) {
                    m / 10f64.powi(-exp)
                } else {
                    // Beyond that, read the decimal `m`e`exp` back, which rounds once too.
                    format!("{m}e{exp}").parse().unwrap_or_else(|_| m * 10f64.powi(exp))
                }
            }
            Step::Exact(v) => {
                // A hand-set step with a short decimal form (0.25, 0.1) divides as the series
                // does; others multiply.
                match decimals_of(v) {
                    Some(d) if d > 0 => {
                        let p = 10f64.powi(i32::from(d));
                        (k * (v * p).round()) / p
                    }
                    _ => k * v,
                }
            }
        }
    }
}

/// The fewest decimals, at most 15, that write `v` exactly (within rounding); `None` if more.
pub(crate) fn decimals_of(v: f64) -> Option<u8> {
    if !v.is_finite() {
        return None;
    }
    (0u8..=15).find(|&d| {
        let p = 10f64.powi(i32::from(d));
        let scaled = v * p;
        scaled.abs() < 9.0e15 && (scaled - scaled.round()).abs() <= 1e-9 * scaled.abs().max(1.0)
    })
}

/// `x` rounded up, except that a value within rounding of a whole number is that number.
pub(crate) fn ceil_tol(x: f64) -> f64 {
    let r = x.round();
    if (x - r).abs() <= 1e-9 * r.abs().max(1.0) { r } else { x.ceil() }
}

/// `x` rounded down, except that a value within rounding of a whole number is that number.
pub(crate) fn floor_tol(x: f64) -> f64 {
    let r = x.round();
    if (x - r).abs() <= 1e-9 * r.abs().max(1.0) { r } else { x.floor() }
}

fn is_false(b: &bool) -> bool {
    !*b
}
