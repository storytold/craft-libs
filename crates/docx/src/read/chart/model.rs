use super::Rgb;

/// A data label to draw once the chart is: the value at (`x`, `y`), centred there (`inside`, in
/// white on the fill) or just beside it (above, or right of a horizontal bar's end).
pub(super) struct DataLabel {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) text: String,
    pub(super) inside: bool,
    /// Where a label that is not `inside` sits relative to (`x`, `y`).
    pub(super) pos: LabelPos,
    /// Distance from (`x`, `y`) to the label for `pos` other than `Center`, points (half the marker).
    pub(super) off: f32,
}

/// Where a data label sits beside its point (`c:dLblPos`: `t`, `b`, `l`, `r`, `ctr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LabelPos {
    Above,
    Below,
    Left,
    Right,
    Center,
}

impl LabelPos {
    pub(super) fn parse(v: &str) -> Option<LabelPos> {
        Some(match v.trim() {
            "t" => LabelPos::Above,
            "b" => LabelPos::Below,
            "l" => LabelPos::Left,
            "r" => LabelPos::Right,
            "ctr" => LabelPos::Center,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    Scatter,
    Radar,
    Bubble,
}

impl Kind {
    /// The kind of a plot-area chart type element (`c:barChart`, `c:bubbleChart`…); `None` for
    /// types WordCraft doesn't draw.
    pub(super) fn of(name: &str) -> Option<Kind> {
        Some(match name {
            "c:barChart" => Kind::Bar,
            "c:lineChart" => Kind::Line,
            "c:areaChart" => Kind::Area,
            "c:pieChart" => Kind::Pie,
            "c:doughnutChart" => Kind::Doughnut,
            "c:scatterChart" => Kind::Scatter,
            "c:radarChart" => Kind::Radar,
            "c:bubbleChart" => Kind::Bubble,
            _ => return None,
        })
    }

    /// Whether points sit at their own x values (`c:xVal`) on a horizontal value axis, not in
    /// categories: scatter and bubble charts.
    pub(super) fn xy(self) -> bool {
        matches!(self, Kind::Scatter | Kind::Bubble)
    }
}

/// A bubble chart's sizing (`c:bubbleChart`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BubbleOpts {
    /// `c:bubbleScale`, percent of the default size, 0..=300.
    pub(super) scale: f64,
    /// `c:sizeRepresents val="w"`: sizes set the bubbles' widths, not their areas.
    pub(super) by_width: bool,
    /// `c:showNegBubbles`: negative sizes are drawn, at their magnitude.
    pub(super) negative: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grouping {
    Clustered,
    Stacked,
    Percent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pos {
    Right,
    Left,
    Top,
    Bottom,
}

/// One value axis (or category axis) as the file states it.
#[derive(Default)]
pub(crate) struct Axis {
    pub(crate) deleted: bool,
    pub(crate) grid: bool,
    pub(crate) line: bool,
    /// `c:crossBetween val="midCat"`: categories sit on the tick marks, not between them.
    pub(super) mid: bool,
    pub(crate) min: Option<f64>,
    pub(crate) max: Option<f64>,
    /// Number format of the tick labels, when not linked to the source data.
    pub(crate) fmt: Option<String>,
    /// The axis title, when the file gives it one.
    pub(crate) title: Option<String>,
    /// The title's `a:bodyPr/@rot` in degrees clockwise (`-5400000` is 90° counter-clockwise),
    /// when the file gives one.
    pub(crate) title_rot: Option<f32>,
    /// Tick labels, as `c:tickLblPos` says (`none` hides them; a file that says nothing shows
    /// them, as Word does).
    pub(crate) labels: bool,
}

/// The shape of a series' point markers (`ST_MarkerStyle`, ECMA-376 §21.2.3.28).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Symbol {
    #[default]
    Circle,
    Square,
    Diamond,
    Triangle,
    X,
    Plus,
    Star,
    Dash,
    Dot,
}

impl Symbol {
    /// The symbol a `c:symbol` value names; anything unknown (`auto`, `picture`) is a circle.
    pub(super) fn parse(name: &str) -> Symbol {
        match name {
            "square" => Symbol::Square,
            "diamond" => Symbol::Diamond,
            "triangle" => Symbol::Triangle,
            "x" => Symbol::X,
            "plus" => Symbol::Plus,
            "star" => Symbol::Star,
            "dash" => Symbol::Dash,
            "dot" => Symbol::Dot,
            _ => Symbol::Circle,
        }
    }
}

/// One point's own colours, from its `c:dPt`: the fill (bars, slices, bubbles), the line into
/// it (line, scatter and radar: `c:spPr/a:ln`) and its marker (`c:marker/c:spPr`). `no_fill`
/// is an explicit `c:spPr/a:noFill` (a hollow bubble), unlike an absent fill.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PointFmt {
    pub(super) fill: Option<Rgb>,
    pub(super) no_fill: bool,
    pub(super) line: Option<Rgb>,
    /// The width of that line in points (`c:spPr/a:ln/@w`), when the point gives one.
    pub(super) line_w: Option<f32>,
    /// Whether the point has an `a:ln` of its own, and whether that turns its line off
    /// (`a:ln/a:noFill`). Either way it replaces the series line.
    pub(super) own_ln: bool,
    pub(super) ln_off: bool,
    pub(super) marker: Option<Rgb>,
}

impl PointFmt {
    /// Whether the point has a colour of its own (fill, line or marker).
    pub(super) fn coloured(&self) -> bool {
        self.fill.is_some() || self.line.is_some() || self.marker.is_some()
    }
}

pub(super) struct Series {
    pub(super) name: String,
    /// The series' `c:idx` (an `xsd:unsignedInt`), which picks its automatic colour; `None`
    /// when missing or not a valid number.
    pub(super) idx: Option<usize>,
    pub(super) color: Option<Rgb>,
    /// The series' own fill (`c:spPr` fill, not its outline or marker): what keeps a bar, slice
    /// or bubble from varying by point.
    pub(super) fill: Option<Rgb>,
    /// Fixed line width in points, `None`: the chart's default.
    pub(super) line_w: Option<f32>,
    /// Whether the series is drawn as a line (scatter series without one get markers).
    pub(super) line: bool,
    /// The series' own fill: `Some` colour, `None` colour with `no_fill` set, else the chart's
    /// accent for the series.
    pub(super) no_fill: bool,
    /// Markers on the series' points, when the file says.
    pub(super) markers: Option<bool>,
    /// The marker shape (`c:marker/c:symbol`; a circle when missing or unknown) and its size in
    /// points (`c:marker/c:size`), when the file gives one.
    pub(super) symbol: Symbol,
    pub(super) marker_size: Option<f32>,
    /// Draw the series' line as a smooth curve (`c:smooth`).
    pub(super) smooth: bool,
    pub(super) values: Vec<Option<f64>>,
    /// Scatter x values (index + 1 when the file has none).
    pub(super) xs: Vec<Option<f64>>,
    /// Bubble sizes (`c:bubbleSize`): `None` for other chart types or when the series has no
    /// `c:bubbleSize`, empty when it has one with no cached values.
    pub(super) sizes: Option<Vec<Option<f64>>>,
    /// Per-point colours from `c:dPt`.
    pub(super) points: Vec<PointFmt>,
    /// Outline colour of each point (bubbles): its `c:dPt`'s `a:ln` when it has one, else the
    /// series'; `None` for no line (`a:noFill`, or no colour).
    pub(super) outlines: Vec<Option<Rgb>>,
    pub(super) fmt: Option<String>,
    /// Format code of the scatter x values' cache.
    pub(super) x_fmt: Option<String>,
    /// Data labels on or off for this series (`c:dLbls` of its own), when it says.
    pub(super) labels: Option<bool>,
    /// The labels' number format (`c:dLbls/c:numFmt`): `None` when not given (the chart type's
    /// applies), `Some(None)` when linked to the source, else `Some(Some(code))`.
    pub(super) label_fmt: Option<Option<String>>,
    /// The data labels' `c:dLblPos`, when the file gives a known one.
    pub(super) label_pos: Option<LabelPos>,
    /// The marker's own fill (`c:marker/c:spPr`); without it markers take the automatic colour.
    pub(super) marker_color: Option<Rgb>,
    /// The values as the file has them, for data labels (`values` become shares in a 100%
    /// stacked chart); empty when the series shows no labels.
    pub(super) raw: Vec<Option<f64>>,
}

impl Series {
    /// Whether point `i` (a bar or bubble) is filled: the point's own fill or `a:noFill` wins,
    /// else the series' `a:noFill` leaves it empty.
    pub(super) fn fills(&self, i: usize) -> bool {
        match self.points.get(i) {
            Some(p) if p.fill.is_some() => true,
            Some(p) if p.no_fill => false,
            _ => !self.no_fill,
        }
    }

    /// The outline of point `i` when its own `a:noFill` hides it (a bar or slice): only a
    /// visible line of its own, in its width, else the series', else [`POINT_LINE_W`]. Such a
    /// point doesn't take the series outline (Word); `None` when it has no line of its own.
    pub(super) fn hidden_point_line(&self, i: usize) -> Option<(Rgb, f32)> {
        let p = self.points.get(i).filter(|p| p.no_fill && p.fill.is_none())?;
        Some((p.line?, p.line_w.or(self.line_w).unwrap_or(POINT_LINE_W)))
    }

    /// The outline of point `i` when it is empty but not hidden by its own `a:noFill` (a bar or
    /// slice in a series with `a:noFill`), as `(colour, width)`. The point's own `a:ln` replaces
    /// the series': a line turned off (`a:noFill`) draws nothing; a line without a colour takes
    /// `auto` (the varied accent), but only when the point or the series gives a width, as no
    /// `a:ln` at all draws nothing. The width is the point's, else the series', else
    /// [`POINT_LINE_W`].
    pub(super) fn empty_point_line(&self, i: usize, auto: impl FnOnce() -> Rgb) -> Option<(Rgb, f32)> {
        let own = self.points.get(i).filter(|p| p.own_ln);
        if own.is_some_and(|p| p.ln_off) || (own.is_none() && !self.line) {
            return None;
        }
        let point_w = own.and_then(|p| p.line_w);
        let colour = match own {
            Some(p) => p.line,
            None => self.outlines.get(i).copied().flatten(),
        };
        let w = point_w.or(self.line_w);
        match colour {
            Some(col) => Some((col, w.unwrap_or(POINT_LINE_W))),
            None => w.map(|w| (auto(), w)),
        }
    }

    /// Whether point `i` is hidden by its own `a:noFill`.
    pub(super) fn hidden_point(&self, i: usize) -> bool {
        self.points.get(i).is_some_and(|p| p.no_fill && p.fill.is_none())
    }
}

/// Width in points of a point's own outline when neither the point nor its series gives one
/// (our choice: a thin rule).
pub(super) const POINT_LINE_W: f32 = 0.75;
