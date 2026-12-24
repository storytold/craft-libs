//! How a line chart's series are drawn: the options of each one's line. The layout side is in
//! `layout/lines.rs`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::points::MarkerShape;

/// The width of a line chart's lines, unless set by hand ([`LineStyle::width`]), in points.
pub const LINE_PT: f64 = 2.25;
/// The largest [`LineStyle::width`], in points.
pub const MAX_LINE_PT: f64 = 6.0;

/// How a series is drawn in a line chart. The other kinds ignore it. The line is in the series' own
/// colour, and its markers in each point's ([`crate::StyleRef::segment_fill`]).
///
/// JSON: `{"width": 1.5, "dash": true, "smooth": true, "marker": "circle", "missing": "zero"}`;
/// every key is left out at its default, and unknown keys are kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LineStyle {
    /// The line's width in points, `0..=`[`MAX_LINE_PT`]. 0 draws no line, only the markers.
    /// Default: [`LINE_PT`].
    #[serde(skip_serializing_if = "is_line_pt")]
    pub width: f64,
    /// Dashed. Default: solid.
    #[serde(skip_serializing_if = "is_false")]
    pub dash: bool,
    /// Drawn as a smooth curve through its points instead of straight from one to the next. The
    /// curve never goes above or below the two points it is between.
    #[serde(skip_serializing_if = "is_false")]
    pub smooth: bool,
    /// The marker on each point, as large as [`crate::Markers::size`] says; `None` (the default)
    /// for none. A series with a single point, which has no line, or with a line 0 wide, has
    /// circles.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker: Option<MarkerShape>,
    /// What an empty cell is.
    #[serde(skip_serializing_if = "Missing::is_default")]
    pub missing: Missing,
    /// Unknown JSON keys, kept for the next save. Must not repeat a field name above.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What an empty cell is in a line chart's series.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Missing {
    /// Passed over: the line runs straight from the point before it to the point after it, with no
    /// point of its own there. Before a series' first number and after its last there is no line.
    #[default]
    Bridge,
    /// A point at 0, without a label.
    Zero,
}

impl Missing {
    /// True for [`Missing::Bridge`].
    pub fn is_default(&self) -> bool {
        *self == Missing::Bridge
    }
}

impl Default for LineStyle {
    fn default() -> Self {
        Self { width: LINE_PT, dash: false, smooth: false, marker: None, missing: Missing::Bridge, extra: Map::new() }
    }
}

impl LineStyle {
    /// True when every field is at its default.
    pub fn is_default(&self) -> bool {
        *self == LineStyle::default()
    }

    /// Whether the width is in range.
    pub(crate) fn is_valid(&self) -> bool {
        // `contains` is false for NaN and the infinities too.
        (0.0..=MAX_LINE_PT).contains(&self.width)
    }
}

fn is_line_pt(width: &f64) -> bool {
    *width == LINE_PT
}

fn is_false(b: &bool) -> bool {
    !*b
}
