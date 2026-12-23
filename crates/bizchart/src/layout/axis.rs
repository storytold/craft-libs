//! An axis's ticks for a given plot length: its scale, and its tick labels formatted and
//! measured.

use super::frame::{lines, size_of};
use crate::axes::{TICK_PITCH_EM, decimals_of};
use crate::{LayoutError, MAX_DECIMALS, NumberFormat, NumberFormatter, Scale, TextMeasurer, TextRole, ValueAxis};

/// Room between tick labels side by side along a horizontal axis, in ems of the label font.
const SIDE_GAP_EM: f64 = 0.2;
/// The font size assumed when neither `style.labelSize` nor a measurement gives one.
const FALLBACK_FONT: f64 = 12.0;

/// One tick label: the tick's value, its text, and its measured size (`None` when the
/// measurement was negative or not finite, and then it is not drawn).
pub(super) struct Tick {
    pub value: f64,
    pub text: String,
    pub size: Option<(f64, f64)>,
}

/// A value scale and its tick labels (empty unless the axis has labels on).
pub(super) struct Ticks {
    pub scale: Scale,
    pub labels: Vec<Tick>,
}

impl Ticks {
    /// The widest and the tallest tick label.
    pub fn extent(&self) -> (f64, f64) {
        self.labels.iter().filter_map(|t| t.size).fold((0.0, 0.0), |(w, h), (tw, th)| (w.max(tw), h.max(th)))
    }

    /// The sizes of the labels at the scale's two ends (its first and last tick).
    pub fn ends(&self) -> ((f64, f64), (f64, f64)) {
        let size = |t: Option<&Tick>| t.and_then(|t| t.size).unwrap_or((0.0, 0.0));
        (size(self.labels.first()), size(self.labels.last()))
    }
}

/// Everything needed to work out an axis's ticks for a plot of any length.
pub(super) struct Ticker<'a> {
    pub axis: &'a ValueAxis,
    /// The tick-label font size, in points.
    pub font: f64,
    /// The axis runs across the frame, so its labels sit side by side.
    pub horizontal: bool,
    /// The number format of the tick labels; its decimals are set per step.
    pub format: NumberFormat,
    pub fmt: &'a dyn NumberFormatter,
    pub measure: &'a dyn TextMeasurer,
}

impl Ticker<'_> {
    /// The font size the tick pitch is reckoned in: `label_size`, else the measured height of
    /// a tick label, else 12 pt.
    pub fn font_of(label_size: Option<f64>, measure: &dyn TextMeasurer) -> f64 {
        label_size.or_else(|| size_of(measure, "0", TextRole::AxisLabel).map(|(_, h)| h).filter(|h| *h > 0.0)).unwrap_or(FALLBACK_FONT)
    }

    /// The scale that reaches from `lo` to `hi` (`lo < hi`), and its tick labels, along a plot `len`
    /// points long.
    pub fn ticks(&self, (lo, hi): (f64, f64), len: f64) -> Result<Ticks, LayoutError> {
        let min_pitch = TICK_PITCH_EM * self.font;
        let fits = |s: &Scale| {
            let Some(pitch) = s.pitch(len) else {
                return true;
            };
            if pitch < min_pitch {
                return false;
            }
            if !(self.horizontal && self.axis.labels) {
                return true;
            }
            let widest = self.labels(s).iter().filter_map(|t| t.size).map(|(w, _)| w).fold(0.0, f64::max);
            pitch >= widest + SIDE_GAP_EM * self.font
        };
        let scale = self.axis.scale_with(lo, hi, &fits)?;
        let labels = if self.axis.labels { self.labels(&scale) } else { Vec::new() };
        Ok(Ticks { scale, labels })
    }

    /// The tick labels of `scale`, formatted with as many decimals as its step needs.
    fn labels(&self, scale: &Scale) -> Vec<Tick> {
        let Some(step) = scale.step else {
            return Vec::new();
        };
        // The step as shown: divided by the format's magnitude.
        let shown = step / 10f64.powi(i32::from(self.format.magnitude));
        let decimals = decimals_of(shown).map_or(MAX_DECIMALS, |d| d.min(MAX_DECIMALS));
        let format = NumberFormat { decimals: Some(decimals), ..self.format.clone() };
        scale
            .ticks()
            .into_iter()
            .map(|v| {
                // +0.0 turns a -0.0 tick into 0, so it never reads "-0".
                let value = v + 0.0;
                let text = lines(self.fmt.format(value, &format));
                let size = size_of(self.measure, &text, TextRole::AxisLabel);
                Tick { value, text, size }
            })
            .collect()
    }
}
