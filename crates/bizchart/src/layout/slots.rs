//! How the category axis is divided among the categories: evenly, or by a Mekko's column widths.

use crate::spec::{ChartSpec, Kind};
use crate::{LayoutError, Warning};

/// One category's place along the category axis.
#[derive(Clone, Copy)]
pub(super) struct Slot {
    /// The slot's length and its middle.
    pub len: f64,
    pub mid: f64,
    /// Where its column (or cluster) starts, and how wide it is.
    pub bar: f64,
    pub bar_len: f64,
}

/// How the category axis is divided.
pub(super) enum Division {
    /// This many slots of one length, each with a column 2/3 as wide, centred in it.
    Even(usize),
    /// A Mekko's columns, which touch and fill the plot.
    Widths {
        /// Each column's width, in the widths' own units.
        widths: Vec<f64>,
        /// The widths added up; above 0.
        total: f64,
        /// No column has a width, so all are drawn equally wide.
        unset: bool,
    },
}

impl Division {
    /// The division of `spec`, which has at least one category and was checked by `validate`.
    ///
    /// A percent Mekko's column is as wide as its values add up to, and a unit Mekko's as its entry
    /// in the widths row says. With no width at all, the columns are equally wide.
    ///
    /// # Errors
    ///
    /// [`LayoutError::ValueTooLarge`] when the widths add up to more than a number holds.
    pub fn of(spec: &ChartSpec) -> Result<Self, LayoutError> {
        let n = spec.data.categories.len();
        let mut widths: Vec<f64> = match spec.kind {
            // Folded from +0.0 and in series order, as the column's total is.
            Kind::MekkoPercent => {
                (0..n).map(|i| spec.data.series.iter().fold(0.0_f64, |acc, s| acc + s.values.get(i).copied().flatten().unwrap_or(0.0))).collect()
            }
            Kind::MekkoUnit => spec.data.widths()?.into_iter().map(|w| w.unwrap_or(0.0)).collect(),
            _ => return Ok(Self::Even(n)),
        };
        let sum = |list: &[f64]| list.iter().fold(0.0_f64, |acc, w| acc + w);
        let mut total = sum(&widths);
        let unset = total <= 0.0;
        if unset {
            widths = vec![1.0; n];
            total = sum(&widths);
        }
        if !total.is_finite() {
            return Err(LayoutError::ValueTooLarge);
        }
        Ok(Self::Widths { widths, total, unset })
    }

    /// Each category's slot along a plot from `origin`, `len` long.
    pub fn slots(&self, origin: f64, len: f64) -> Vec<Slot> {
        match self {
            Self::Even(n) => {
                let slot = len / *n as f64;
                (0..*n)
                    .map(|i| Slot {
                        len: slot,
                        mid: origin + slot * (i as f64 + 0.5),
                        bar: origin + slot * i as f64 + slot / 6.0,
                        bar_len: slot * 2.0 / 3.0,
                    })
                    .collect()
            }
            Self::Widths { widths, total, .. } => {
                // From the widths so far, not the last edge, so the last column ends exactly where
                // the plot does.
                let (mut so_far, mut start) = (0.0_f64, origin);
                let column = |w: &f64| {
                    so_far += w;
                    let end = origin + len * (so_far / total);
                    let slot = Slot { len: end - start, mid: (start + end) / 2.0, bar: start, bar_len: end - start };
                    start = end;
                    slot
                };
                widths.iter().map(column).collect()
            }
        }
    }

    /// Whether category `i` has no width of its own, so its segments can't be drawn.
    pub fn is_flat(&self, i: usize) -> bool {
        matches!(self, Self::Widths { widths, .. } if widths.get(i).is_none_or(|w| *w <= 0.0))
    }

    /// What to report about a unit Mekko's widths; `drawn` says whether a category has a segment
    /// to draw.
    pub fn warnings(&self, kind: Kind, drawn: impl Fn(usize) -> bool) -> Vec<Warning> {
        match self {
            Self::Widths { unset: true, .. } if kind == Kind::MekkoUnit => vec![Warning::NoColumnWidths],
            Self::Widths { widths, .. } => {
                (0..widths.len()).filter(|&i| self.is_flat(i) && drawn(i)).map(|category| Warning::NoColumnWidth { category }).collect()
            }
            Self::Even(_) => Vec::new(),
        }
    }
}
