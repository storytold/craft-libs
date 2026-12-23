//! The waterfall kinds' settings: which cells are computed totals, where connectors are
//! broken, which edges are grounded, how labels are rounded, and the colours of rises, falls and
//! totals.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ColorSpec;

/// What a waterfall ([`crate::Kind::WaterfallBuildUp`], [`crate::Kind::WaterfallBuildDown`])
/// needs besides its data. The other kinds ignore it. JSON `waterfall`, left out when it is the
/// default (no totals, breaks or grounds).
///
/// **One engine for both kinds.** Each column is a step (its cells, stacked) or a total (it has
/// a cell in [`Waterfall::totals`], written `e` here). The chart is walked from one end,
/// keeping a running level that starts at 0: from the left for build-up, from the right for
/// build-down. A step's cells stack from the level it is reached at (positive cells up, negative
/// cells down, in [`crate::SegmentOrder`]), and the level moves by their sum. A total stands on
/// the baseline: its computed cell holds the running level less the column's other cells, and
/// the level carries on through it unchanged. So in build-down, `e, 2, 5` draws a total of 7, a
/// 2 hanging from 7 to 5 and a 5 from 5 to 0: the first `e` is the total of the steps after it.
///
/// **Connectors** ([`crate::Decoration::Connectors`]) join neighbouring columns at the running
/// level between them, so they enter and leave a total at its far end. A break
/// ([`Waterfall::breaks`]) removes one and starts a new summation from 0 on its far side. A
/// ground ([`Waterfall::ground`]) moves its chain (the columns between breaks) so the grounded
/// edge sits on the baseline; two grounds that pull one chain to different places cannot both
/// hold, so the chain is cut at the connector before the later one, each part follows its own
/// ground, and that connector is drawn skewed and dashed from one level to the other, with a
/// [`crate::Warning::ConflictingConnector`].
///
/// **Labels add up** ([`Waterfall::rounding`]). By default the numbers the labels show are
/// rounded together, so the steps as shown add up to the totals as shown: three steps of 100.04,
/// 50.03 and 99.93 into a total of 250.0 show 100.1, 50.0 and 99.9 at one decimal, not 100.0,
/// 50.0 and 99.9 (249.9).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Waterfall {
    /// The computed cells (`e`): subtotals and totals. At most one counts per category, the one
    /// with the lowest series index; any other in that category draws nothing and is reported
    /// ([`crate::Warning::ExtraTotal`]). A cell's own value in `data` is ignored. Entries whose
    /// category or series is not in the data have no effect. JSON `totals`, left out when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub totals: Vec<TotalCell>,
    /// Connectors removed by hand: `i` removes the one between category `i` and category
    /// `i + 1`, and the summation starts again from 0 on the far side. Indices without a
    /// next category have no effect. JSON `breaks`, left out when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub breaks: Vec<usize>,
    /// Edges forced onto the baseline. Each moves its whole chain. A ground on a total
    /// column (which always stands on the baseline), on a cell with no step segment, or outside
    /// the data has no effect; the first two are reported ([`crate::Warning::IgnoredGround`]).
    /// JSON `ground`, left out when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ground: Vec<Ground>,
    /// How the labels' numbers are rounded. Default: [`StepRounding::SumToTotal`]. JSON
    /// `rounding`, left out when it is the default.
    #[serde(skip_serializing_if = "StepRounding::is_default")]
    pub rounding: StepRounding,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How a waterfall's labels round their numbers. JSON `"sumToTotal"` or `"each"`.
///
/// Rounding works in the units the labels show: the value format's `magnitude` applied, at its
/// `decimals`. A total shows its level rounded as a cell would show it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum StepRounding {
    /// The steps as shown add up to the totals as shown. The steps from one total (or from the
    /// start of a chain) to the next are rounded together with the largest-remainder rounding
    /// of [`crate::round_preserving_total`], to the difference between the two totals as shown;
    /// the cells of a stacked step add up to its net as shown, and the parts of a total's
    /// column to the total. Each number stays within one unit of its own rounding. Where a
    /// ground moves a chain, its start counts as a total of the level it is moved to; where
    /// conflicting grounds cut a chain, each part counts on its own.
    #[default]
    SumToTotal,
    /// Every number rounded on its own, as a cell showing it would be. Where the steps as shown
    /// then miss a total that is labelled, the difference is shown, not hidden: the total's
    /// label gets a second line, `Σ` and the steps' sum as shown (`250.0` over `Σ 249.9`), and
    /// [`crate::Warning::RoundingDifference`] names the category.
    Each,
}

impl StepRounding {
    /// Whether this is the default (so it needn't be written).
    pub fn is_default(&self) -> bool {
        *self == StepRounding::default()
    }
}

impl Waterfall {
    /// Whether this is the default, with nothing set (so it needn't be written).
    pub fn is_default(&self) -> bool {
        *self == Waterfall::default()
    }
}

/// A computed cell: the cell of `series` in `category`. It may be any one segment of a stacked
/// column.
///
/// JSON: `{"category": 2, "series": 0}`; unknown keys are kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotalCell {
    /// The category (column).
    pub category: usize,
    /// The series (segment).
    pub series: usize,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl TotalCell {
    /// The cell of `series` in `category`.
    pub fn new(category: usize, series: usize) -> Self {
        Self { category, series, extra: Map::new() }
    }
}

/// An edge forced onto the baseline: the `edge` of the whole column of `category`
/// (`series` `None`), or of the segment of `series` in it.
///
/// JSON: `{"category": 3, "edge": "bottom"}`, or with `"series": 1`; unknown keys are kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ground {
    /// The category (column).
    pub category: usize,
    /// The segment; `None` for the column's whole stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<usize>,
    /// Which edge.
    pub edge: Edge,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Ground {
    /// Grounds the `edge` of the column of `category` (`series` `None`) or of one segment.
    pub fn new(category: usize, series: Option<usize>, edge: Edge) -> Self {
        Self { category, series, edge, extra: Map::new() }
    }
}

/// An edge of a segment or column, by value: `Top` is its larger end, `Bottom` its smaller one
/// (the right and left ends of a bar, and the other way round when the chart is flipped).
/// JSON `"top"` or `"bottom"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Edge {
    /// The larger end.
    Top,
    /// The smaller end.
    Bottom,
}

/// What a waterfall segment shows: a rise (a positive step cell), a fall (a negative one) or a
/// total (the computed cell). In build-down a positive cell is a rise too, though it hangs from
/// the level before it: the roles go by the cell's sign, not by which way the bar points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepRole {
    /// A positive step cell, and the other cells of a total's column when positive.
    Up,
    /// A negative step cell, and the other cells of a total's column when negative.
    Down,
    /// A computed cell.
    Total,
}

impl StepRole {
    /// Its place after `style.cells` among the `Custom` paints: 0, 1, 2 for up, down, total.
    pub(crate) fn offset(self) -> usize {
        match self {
            StepRole::Up => 0,
            StepRole::Down => 1,
            StepRole::Total => 2,
        }
    }
}

/// The colours of a waterfall's rises, falls and totals. Each that is set fills the
/// segments of its [`StepRole`] instead of their series' colour; a colour set by hand on a
/// segment's own cell (`style.cells` with a category) still wins. JSON `style.waterfall`, left
/// out when nothing is set: `{"up": {...}, "down": {...}, "total": {...}}`, each a
/// [`ColorSpec`].
///
/// A segment so filled is painted [`crate::Paint::Custom`] with an index past `style.cells`:
/// `cells.len()` for up, `+ 1` for down, `+ 2` for total (see
/// [`crate::StyleRef::step_fill`]), so [`crate::StyleRef::fill_color`] resolves it like any
/// hand-set fill.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WaterfallColors {
    /// Rises.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<ColorSpec>,
    /// Falls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<ColorSpec>,
    /// Totals.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<ColorSpec>,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl WaterfallColors {
    /// Whether nothing is set (so it needn't be written).
    pub fn is_default(&self) -> bool {
        *self == WaterfallColors::default()
    }

    /// The colour for `role`, if one is set.
    pub fn get(&self, role: StepRole) -> Option<&ColorSpec> {
        match role {
            StepRole::Up => self.up.as_ref(),
            StepRole::Down => self.down.as_ref(),
            StepRole::Total => self.total.as_ref(),
        }
    }
}
