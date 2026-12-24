//! The display list that [`crate::layout`] produces.

use crate::{MarkerShape, Scale};

/// What [`crate::layout`] produces: primitives in points, origin at the top left of the frame.
///
/// Primitives come in drawing order: segment rectangles first, then a waterfall's connectors, the
/// zero line, a line chart's lines (each followed by its markers) and text; in a scatter or bubble
/// chart the gridlines, the axes, the markers and then text. A segment label too big for its
/// segment comes right after its box: a [`Prim::Rect`] with no series, in the segment's fill.
///
/// Every label the chart calls for is drawn; none is hidden for want of room. A label that
/// cannot have its own place is drawn anyway and listed in [`DisplayList::crowded`], so the app
/// can warn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    /// The primitives, in drawing order.
    pub prims: Vec<Prim>,
    /// The plot area: the part of the frame the data is drawn in, inside the label bands. Every
    /// segment lies within it, and so does every segment label that fits its segment. Category
    /// and series labels lie outside it unless the bands had to be squeezed (see
    /// [`crate::layout`]); a total label sits just beyond its own column, so only the longest
    /// column's is always outside. Apps align and size other objects to it. `None` when nothing
    /// was laid out (no categories or no series).
    pub plot: Option<Area>,
    /// The scale of a scatter or bubble chart's Y axis, from the bottom of [`DisplayList::plot`] to
    /// its top. `None` for the other kinds.
    pub scale: Option<Scale>,
    /// The scale of its X axis, from the plot's left edge to its right.
    pub x_scale: Option<Scale>,
    /// The crowded labels: indices into [`DisplayList::prims`] of the [`Prim::Text`]s that
    /// overlap another label, or that reach outside their own place: a segment label drawn on a
    /// box because it does not fit inside its segment, a point's label that covers a marker, a category or total label longer than
    /// its category slot, a legend label longer than its slot, or a label that had to be moved
    /// to stay inside the frame (as when the label bands are squeezed). Two labels overlap when
    /// their boxes do (the measured text, or a boxed label's box). In ascending order; empty when
    /// every label has room.
    pub crowded: Vec<usize>,
    /// What the layout could not do as the spec asks, though it drew the chart: an app shows
    /// these so the user can fix the spec. Empty when there is nothing to report.
    pub warnings: Vec<Warning>,
    /// A line chart's lines, in series order: which [`Prim::Path`] is which series', and the
    /// category of each of its points. Its markers are [`Prim::Marker`]s, which name their series
    /// and category themselves. A series with no line isn't listed: one with a single point, or a
    /// line 0 wide. Empty for the other kinds.
    pub lines: Vec<LineRef>,
}

/// A line of a line chart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineRef {
    /// Its series: with no category, what an app records its colour against.
    pub series: usize,
    /// Its path: an index into [`DisplayList::prims`].
    pub prim: usize,
    /// The categories of its points, in the order the line runs. The path has a segment for each:
    /// it starts at the first point, and its `k`-th segment ends at the `k`-th.
    pub categories: Vec<usize>,
}

/// Something the layout could not do as the spec asks, though it drew the chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Warning {
    /// Two grounds pull a waterfall's chain to different places, so the connector between
    /// category `after` and category `after + 1` cannot join one level: it is drawn skewed and
    /// dashed, from the level on one side to the level on the other.
    ConflictingConnector {
        /// The category before the connector.
        after: usize,
    },
    /// A second computed cell in one waterfall column: only one counts per column (the one with
    /// the lowest series index), and this one draws nothing.
    ExtraTotal {
        /// The category.
        category: usize,
        /// The series of the cell that was left out.
        series: usize,
    },
    /// A ground that cannot apply, and was ignored: on a total column (which always stands on
    /// the baseline), on a cell with no step segment, or on a column whose chain an earlier
    /// ground of the same column already places elsewhere.
    IgnoredGround {
        /// Index into `spec.waterfall.ground`.
        index: usize,
    },
    /// A waterfall rounding each label on its own ([`crate::StepRounding::Each`]) shows steps
    /// that don't add up to this total as shown; the total's label shows both numbers.
    RoundingDifference {
        /// The total's category.
        category: usize,
    },
    /// A unit Mekko's column has no width (its entry in the widths row is empty or 0), so its
    /// segments aren't drawn; its category label and total still are.
    NoColumnWidth {
        /// The category.
        category: usize,
    },
    /// No column of a unit Mekko has a width (the widths row is missing, or has no number above
    /// 0), so its columns are drawn equally wide.
    NoColumnWidths,
    /// A point of a scatter or bubble chart has some of its numbers but not all it needs, so it isn't
    /// drawn: its X or its Y is empty, or a bubble's size is empty, 0 or negative. (A point with
    /// none of them is an empty row, and is left out without a warning.)
    PointNotDrawn {
        /// The point.
        category: usize,
    },
    /// A scatter or bubble chart has more than [`crate::MAX_POINT_LABELS`] points, or a line chart
    /// more labels of points, so none is labelled.
    TooManyPointLabels,
}

impl DisplayList {
    /// Whether `prims[index]` is a crowded label (see [`DisplayList::crowded`]).
    pub fn is_crowded(&self, index: usize) -> bool {
        self.crowded.binary_search(&index).is_ok()
    }

    /// The line of a line chart that `prims[index]` is, if any (see [`DisplayList::lines`]).
    pub fn line_at(&self, index: usize) -> Option<&LineRef> {
        let k = self.lines.binary_search_by_key(&index, |l| l.prim).ok()?;
        self.lines.get(k)
    }
}

/// An axis-aligned rectangle in points, origin at the top left of the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width, never negative.
    pub w: f64,
    /// Height, never negative.
    pub h: f64,
}

impl Area {
    /// The right edge, `x + w`.
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    /// The bottom edge, `y + h`.
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
}

/// One drawing primitive.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    /// An axis-aligned rectangle; `w` and `h` are never negative.
    Rect {
        /// Left edge.
        x: f64,
        /// Top edge.
        y: f64,
        /// Width.
        w: f64,
        /// Height.
        h: f64,
        /// Fill.
        fill: Paint,
        /// The series this rectangle shows, when it is a data segment. `None` for the box behind
        /// a segment label too big for its segment, which comes right before that label.
        series: Option<usize>,
        /// The category this rectangle shows, when it is a data segment: with `series`, the
        /// cell an app records a hand recolour against (see [`crate::StyleRef::set_fill`]).
        category: Option<usize>,
    },
    /// A straight line.
    Line {
        /// Start x.
        x1: f64,
        /// Start y.
        y1: f64,
        /// End x.
        x2: f64,
        /// End y.
        y2: f64,
        /// Stroke.
        stroke: Stroke,
    },
    /// The marker of a point in a scatter, bubble or line chart.
    Marker {
        /// Centre x.
        x: f64,
        /// Centre y.
        y: f64,
        /// The side of the square its shape is drawn in: a circle's diameter. Always above 0.
        size: f64,
        /// Its shape, which fills that square: [`MarkerShape::path`] is its outline.
        shape: MarkerShape,
        /// Fill.
        fill: Paint,
        /// Outline, centred on the shape's edge: a bubble's, which keeps two that overlap apart.
        stroke: Option<Stroke>,
        /// The group its point is in ([`crate::PointGroups`]), which colours count as they count the
        /// series of the other kinds; in a line chart, its series.
        series: usize,
        /// The point (a line chart's category): with `series`, the cell an app records a hand
        /// recolour against (see [`crate::StyleRef::set_fill`]). `None` for a marker that is no
        /// point's; this build draws none.
        category: Option<usize>,
    },
    /// A path of line and curve segments: a line chart's line ([`DisplayList::lines`]).
    Path {
        /// The segments.
        d: Vec<Seg>,
        /// Fill, if any.
        fill: Option<Paint>,
        /// Stroke, if any.
        stroke: Option<Stroke>,
    },
    /// A text label, placed by its anchor point.
    ///
    /// The text may hold several lines, split at `\n` (never `\r`). The anchor places the
    /// whole block, as [`crate::TextMeasurer`] measured it, and lines are aligned within it by
    /// the anchor's side: left for `TopLeft` and `LeftCenter`, right for `RightCenter`, centred
    /// otherwise.
    Text {
        /// Anchor x.
        x: f64,
        /// Anchor y.
        y: f64,
        /// Which point of the text box sits at `(x, y)`.
        anchor: Anchor,
        /// The text, as the app's [`crate::NumberFormatter`] produced it or as given in the data.
        text: String,
        /// What the label is, which selects its font.
        role: TextRole,
        /// The text colour: [`Paint::TextOn`] for a label drawn on a data fill (a segment's, or a
        /// name on its bubble),
        /// else [`Paint::Text`].
        paint: Paint,
    },
}

/// A colour role; the app maps it to a theme colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Paint {
    /// The colour of series `n`: its theme accent (see [`crate::StyleRef::accent`]). In a scatter
    /// or bubble chart, of the `n`-th group of points ([`crate::ChartSpec::styled_names`]).
    Series(usize),
    /// A colour set by hand: the `fill` of `spec.style.cells[k]` (see [`crate::CellStyle`]).
    Custom(usize),
    /// Text colour, for text on the chart's background.
    Text,
    /// Text drawn on a data fill, such as a label inside its segment: the app picks a text
    /// colour that contrasts with that fill, so the label stays readable on dark and light
    /// fills alike. [`crate::contrasting_text`] is the rule: of the app's dark and light text
    /// colours, the one with the higher contrast ratio.
    TextOn(Backdrop),
    /// Gridline and axis colour.
    Gridline,
    /// Background colour.
    Background,
}

/// A data fill: what fills a segment, so what a label inside it sits on. Turn it into a
/// [`Paint`] with `Paint::from`, or into a colour with [`crate::StyleRef::fill_color`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backdrop {
    /// Series `n`'s accent: [`Paint::Series`].
    Series(usize),
    /// `spec.style.cells[k]`'s fill: [`Paint::Custom`].
    Custom(usize),
}

impl From<Backdrop> for Paint {
    fn from(b: Backdrop) -> Self {
        match b {
            Backdrop::Series(j) => Paint::Series(j),
            Backdrop::Custom(k) => Paint::Custom(k),
        }
    }
}

/// A line style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// Colour role.
    pub paint: Paint,
    /// Width in points.
    pub width: f64,
    /// Dashed when true.
    pub dash: bool,
}

/// A path segment, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    /// Starts a new subpath at `(x, y)`.
    MoveTo(f64, f64),
    /// A straight line to `(x, y)`.
    LineTo(f64, f64),
    /// A quadratic curve: control point, then end point.
    QuadTo(f64, f64, f64, f64),
    /// A cubic curve: two control points, then end point.
    CubicTo(f64, f64, f64, f64, f64, f64),
    /// Closes the subpath.
    Close,
}

/// Which point of a text box sits at the label's `(x, y)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// Top-left corner.
    TopLeft,
    /// Middle of the top edge.
    TopCenter,
    /// Centre.
    Center,
    /// Middle of the bottom edge.
    BottomCenter,
    /// Middle of the left edge.
    LeftCenter,
    /// Middle of the right edge.
    RightCenter,
}

/// What a label is; the app picks a font for each role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextRole {
    /// A value inside a segment or beside a line's point, or the name of a scatter chart's point.
    SegmentLabel,
    /// A column or bar total.
    TotalLabel,
    /// A category name.
    CategoryLabel,
    /// A series name.
    SeriesLabel,
    /// A number on an axis, or an axis's title.
    AxisLabel,
}
