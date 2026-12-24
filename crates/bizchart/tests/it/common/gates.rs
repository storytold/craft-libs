//! The layout gates' world: frame and font sizes, a measurer scaled to the font size, and a
//! catalogue of representative specs for every kind laid out, the waterfalls in each of their
//! four orientations. `gates.rs` runs the gates over it.

use super::{CH_H, CH_W, Rng, fixture_3x3, fixture_9x4, table};
use craft_bizchart::{
    Anchor, ChartSpec, DataTable, Decoration, Edge, Ground, Kind, MarkerShape, Missing, Orientation, Prim, Series, SeriesLabelPlacement,
    StepRounding, TextMeasurer, TextRole, TotalCell, Waterfall,
};

/// The gates' frame sizes in points, from 60 × 300 to 960 × 540: tall and narrow, short and
/// wide, square, and the common slide and sheet shapes.
pub const FRAMES: [(f64, f64); 8] =
    [(60.0, 300.0), (300.0, 60.0), (120.0, 120.0), (200.0, 150.0), (240.0, 320.0), (480.0, 270.0), (640.0, 480.0), (960.0, 540.0)];

/// The gates' label font sizes in points, from 6 to 32.
pub const FONTS: [f64; 7] = [6.0, 8.0, 10.0, 12.0, 16.0, 24.0, 32.0];

/// The font size [`super::Measure`] stands for: its `CH_H` is one line of an 8 pt font, and
/// its `CH_W` is 0.625 em a character (wider than most digits, so on the strict side).
pub const MEASURE_PT: f64 = 8.0;

/// [`super::Measure`] scaled to a font size, and aware of line breaks: the widest line's width
/// and every line's height, as the crate's `TextMeasurer` contract asks. A one-line text
/// measures exactly as `Measure` does at [`MEASURE_PT`].
#[derive(Clone, Copy, Debug)]
pub struct Sized(pub f64);

impl TextMeasurer for Sized {
    fn measure(&self, text: &str, _role: TextRole) -> (f64, f64) {
        let k = self.0 / MEASURE_PT;
        let widest = text.split('\n').map(|l| l.chars().count()).max().unwrap_or(0);
        let lines = text.split('\n').count();
        (CH_W * k * widest as f64, CH_H * k * lines as f64)
    }
}

/// An axis-aligned box in points: left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bx {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Bx {
    /// The overlap of two boxes along x and along y; both positive means they overlap.
    pub fn overlap(&self, o: &Bx) -> (f64, f64) {
        (self.x1.min(o.x1) - self.x0.max(o.x0), self.y1.min(o.y1) - self.y0.max(o.y0))
    }
}

/// The box a text of measured size `(w, h)` covers when placed at `(x, y)` by `anchor`, as
/// [`Prim::Text`] documents it.
pub fn text_box(x: f64, y: f64, anchor: Anchor, (w, h): (f64, f64)) -> Bx {
    let (x0, y0) = match anchor {
        Anchor::TopLeft => (x, y),
        Anchor::TopCenter => (x - w / 2.0, y),
        Anchor::Center => (x - w / 2.0, y - h / 2.0),
        Anchor::BottomCenter => (x - w / 2.0, y - h),
        Anchor::LeftCenter => (x, y - h / 2.0),
        Anchor::RightCenter => (x - w, y - h / 2.0),
    };
    Bx { x0, y0, x1: x0 + w, y1: y0 + h }
}

/// The box a primitive covers: its rectangle, the line's or path's bounding box (control
/// points included), or the measured text placed by its anchor.
pub fn prim_box(p: &Prim, measure: &dyn TextMeasurer) -> Bx {
    match p {
        Prim::Rect { x, y, w, h, .. } => Bx { x0: *x, y0: *y, x1: x + w, y1: y + h },
        Prim::Line { x1, y1, x2, y2, .. } => Bx { x0: x1.min(*x2), y0: y1.min(*y2), x1: x1.max(*x2), y1: y1.max(*y2) },
        Prim::Marker { x, y, size, .. } => {
            let r = size / 2.0;
            Bx { x0: x - r, y0: y - r, x1: x + r, y1: y + r }
        }
        Prim::Path { d, .. } => {
            use craft_bizchart::Seg;
            let pts: Vec<(f64, f64)> = d
                .iter()
                .flat_map(|s| match *s {
                    Seg::MoveTo(x, y) | Seg::LineTo(x, y) => vec![(x, y)],
                    Seg::QuadTo(a, b, x, y) => vec![(a, b), (x, y)],
                    Seg::CubicTo(a, b, c, e, x, y) => vec![(a, b), (c, e), (x, y)],
                    Seg::Close => vec![],
                })
                .collect();
            let fold = |f: fn(f64, f64) -> f64, init: f64, sel: fn(&(f64, f64)) -> f64| pts.iter().map(sel).fold(init, f);
            Bx {
                x0: fold(f64::min, f64::INFINITY, |p| p.0),
                y0: fold(f64::min, f64::INFINITY, |p| p.1),
                x1: fold(f64::max, f64::NEG_INFINITY, |p| p.0),
                y1: fold(f64::max, f64::NEG_INFINITY, |p| p.1),
            }
        }
        Prim::Text { x, y, anchor, text, role, .. } => text_box(*x, *y, *anchor, measure.measure(text, *role)),
    }
}

/// A data table of the catalogue, with the decimals its labels are printed with.
pub struct Table {
    pub name: &'static str,
    pub data: DataTable,
    pub decimals: u8,
}

fn series(name: &str, values: &[Option<f64>]) -> (String, Vec<Option<f64>>) {
    (name.to_owned(), values.to_vec())
}

fn from_rows(categories: &[&str], rows: Vec<(String, Vec<Option<f64>>)>) -> DataTable {
    DataTable::new(categories.iter().map(|c| (*c).to_owned()).collect(), rows.into_iter().map(|(n, v)| Series::new(n, v)).collect())
}

/// The catalogue's tables, in a fixed order. Random values come from fixed seeds.
///
/// - `9x4`: 9 categories × 4 series of random values.
/// - `3x3`: small values, one category with a far larger third series.
/// - `3x3-thousands`: a 3 × 3 of thousands with longer names.
/// - `small`: 2 × 2 of small values.
/// - `wide`: 4 two-line categories × 10 long-named series, values in the tens of thousands.
/// - `mixed`: 6 × 4 with negative values. Not valid in the 100% kinds, which reject negatives.
/// - `sparse`: zeros and empty cells, a category of zeros and one of empty cells.
/// - `many`: 48 categories × 3 series.
/// - `crowded`: see [`twenty_categories`]; not valid in the 100% kinds.
pub fn tables() -> Vec<Table> {
    let mut rng = Rng::new(4242);
    let wide = DataTable::new(
        ["North\nregion", "South\nregion", "East\nregion", "West\nregion"].iter().map(|c| (*c).to_owned()).collect(),
        (1..=10)
            .map(|j| Series::new(format!("Business line {j}"), (0..4).map(|_| Some(f64::from(1000 + (rng.next() % 40_000) as u32))).collect()))
            .collect(),
    );
    let mut rng = Rng::new(8812);
    let many = DataTable::new(
        (1..=48).map(|i| format!("W{i:02}")).collect(),
        ["Plan", "Actual", "Forecast"].iter().map(|n| Series::new(*n, (0..48).map(|_| Some(rng.tenths(1, 30))).collect())).collect(),
    );
    vec![
        Table { name: "9x4", data: fixture_9x4(), decimals: 1 },
        Table { name: "3x3", data: fixture_3x3(), decimals: 1 },
        Table {
            name: "3x3-thousands",
            data: table(
                &["Period 1", "Period 2", "Period 3"],
                &[
                    ("First line", vec![Some(2000.0), Some(3000.0), Some(4000.0)]),
                    ("Second line", vec![Some(1000.0), Some(1500.0), Some(2500.0)]),
                    ("Third line", vec![Some(400.0), Some(300.0), Some(200.0)]),
                ],
            ),
            decimals: 0,
        },
        Table { name: "small", data: table(&["A", "B"], &[("X", vec![Some(0.4), Some(1.2)]), ("Y", vec![Some(0.9), Some(0.3)])]), decimals: 1 },
        Table { name: "wide", data: wide, decimals: 0 },
        Table {
            name: "mixed",
            data: from_rows(
                &["Q1", "Q2", "Q3", "Q4", "Q5", "Q6"],
                vec![
                    series("Core", &[Some(12.5), Some(8.0), Some(-4.0), Some(5.5), Some(-2.0), Some(9.0)]),
                    series("Growth", &[Some(6.0), Some(-3.5), Some(-6.0), Some(2.0), Some(-1.5), Some(4.0)]),
                    series("Exit", &[Some(-3.0), Some(-1.0), Some(-2.5), Some(0.0), Some(-7.0), None]),
                    series("Other", &[None, Some(2.5), Some(1.0), Some(-1.0), Some(-0.5), Some(3.0)]),
                ],
            ),
            decimals: 1,
        },
        Table {
            name: "sparse",
            data: table(
                &["One", "Two", "Three", "Four", "Five"],
                &[
                    ("A", vec![Some(5.0), Some(0.0), None, Some(0.0), Some(3.0)]),
                    ("B", vec![None, Some(0.0), None, Some(7.0), Some(0.0)]),
                    ("C", vec![Some(2.0), Some(0.0), None, None, Some(4.0)]),
                ],
            ),
            decimals: 0,
        },
        Table { name: "many", data: many, decimals: 1 },
        Table { name: "crowded", data: twenty_categories(), decimals: 0 },
    ]
}

/// How a catalogue spec labels its chart. Every variant has total labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// Segment labels with raw values.
    Values,
    /// Segment labels with shares.
    Shares,
    /// Series names in a legend instead of segment labels.
    Legend,
    /// Series names beside the first category instead of segment labels.
    Beside,
}

pub const VARIANTS: [Variant; 4] = [Variant::Values, Variant::Shares, Variant::Legend, Variant::Beside];

impl Variant {
    pub fn name(self) -> &'static str {
        match self {
            Variant::Values => "values",
            Variant::Shares => "shares",
            Variant::Legend => "legend",
            Variant::Beside => "beside",
        }
    }
}

/// The catalogue spec for `kind`, `table` and `variant`, with labels at `font` points; `None`
/// when the table is not valid for the kind (negative values in a 100% kind or a Mekko). A unit
/// Mekko takes its widths from [`mekko_widths`].
pub fn catalogue_spec(kind: Kind, t: &Table, variant: Variant, font: f64) -> Option<ChartSpec> {
    if (kind.is_percent() || kind.is_mekko()) && t.data.series.iter().flat_map(|s| &s.values).any(|v| v.is_some_and(|x| x < 0.0)) {
        return None;
    }
    let mut s = ChartSpec::new(kind, t.data.clone());
    if kind == Kind::MekkoUnit {
        s.data.set_widths(mekko_widths(s.data.categories.len()));
    }
    s.decorations.push(Decoration::TotalLabels);
    s.labels.decimals = t.decimals;
    s.style.label_size = Some(font);
    match variant {
        Variant::Values => s.labels.percent = false,
        Variant::Shares => s.labels.percent = true,
        Variant::Legend => s.labels.segments = false,
        Variant::Beside => {
            s.labels.segments = false;
            s.labels.series_labels = SeriesLabelPlacement::Beside;
        }
    }
    if kind.is_line() {
        line_options(&mut s, variant);
    }
    Some(s)
}

/// The looks of a line chart's series in `variant`: a plain line, a smooth one with markers and a
/// dashed one that counts empty cells as 0, over and over; with thick lines and large markers beside
/// shares, and markers alone without point labels.
fn line_options(s: &mut ChartSpec, variant: Variant) {
    let shapes = MarkerShape::ALL;
    if variant == Variant::Shares {
        s.markers.size = 14.0;
    }
    for (j, series) in s.data.series.iter_mut().enumerate() {
        let line = &mut series.line;
        line.smooth = j % 3 == 1;
        line.marker = (j % 3 == 1).then(|| shapes[j % shapes.len()]);
        line.dash = j % 3 == 2;
        if j % 3 == 2 {
            line.missing = Missing::Zero;
        }
        match variant {
            Variant::Shares => (line.marker, line.width) = (Some(MarkerShape::Diamond), 4.0),
            Variant::Beside => line.width = 0.0,
            Variant::Values | Variant::Legend => {}
        }
    }
}

/// A unit Mekko's widths for `n` columns: 1 to 13 in an order that puts narrow columns beside wide
/// ones, with the third column 0.2 wide (a sliver) and the fourth without a width.
pub fn mekko_widths(n: usize) -> Vec<Option<f64>> {
    let width = |i: usize| match i {
        2 => Some(0.2),
        3 => None,
        _ => Some(((i * 7) % 13 + 1) as f64),
    };
    (0..n).map(width).collect()
}

/// How long each category's slot is as a share of the plot, worked out independently of the
/// crate: a Mekko's by its width (a percent one's total, a unit one's entry in the widths row);
/// the other kinds' are all as long.
pub fn slot_shares(spec: &ChartSpec) -> Vec<f64> {
    let widths: Vec<f64> = match spec.kind {
        Kind::MekkoUnit => spec.data.widths().unwrap().iter().map(|w| w.unwrap_or(0.0)).collect(),
        Kind::MekkoPercent => super::totals(&spec.data),
        _ => vec![1.0; spec.data.categories.len()],
    };
    let total: f64 = widths.iter().sum();
    widths.into_iter().map(|w| w / total).collect()
}

/// More labels than most frames have room for: 20 categories, the odd ones named
/// "Long category name N" and the even ones "CN"; series North 3, 4, 5, 6, 7 repeating, West
/// 0.1, 0.2, 0.2, 0.2 repeating (shown as "0" with no decimals), South −1, −2, −3, −4
/// repeating. Stacked with totals, that is 60 segment labels and 20 totals.
pub fn twenty_categories() -> DataTable {
    let cycle = |values: &[f64]| -> Vec<Option<f64>> { (0..20).map(|i| Some(values[i % values.len()])).collect() };
    DataTable::new(
        (1..=20).map(|n| if n % 2 == 1 { format!("Long category name {n}") } else { format!("C{n}") }).collect(),
        vec![
            Series::new("North", cycle(&[3.0, 4.0, 5.0, 6.0, 7.0])),
            Series::new("West", cycle(&[0.1, 0.2, 0.2, 0.2])),
            Series::new("South", cycle(&[-1.0, -2.0, -3.0, -4.0])),
        ],
    )
}

/// The waterfall kinds.
pub const WATERFALLS: [Kind; 2] = [Kind::WaterfallBuildUp, Kind::WaterfallBuildDown];

/// A waterfall's four orientations (`orientation`, `flip`): column, flipped column, bar and
/// flipped bar.
pub const ORIENTATIONS: [(Option<Orientation>, bool); 4] =
    [(None, false), (None, true), (Some(Orientation::Bars), false), (Some(Orientation::Bars), true)];

/// A table of the waterfall catalogue and its computed cells, breaks and grounds.
pub struct WfTable {
    pub table: Table,
    pub waterfall: Waterfall,
}

fn wf(totals: &[(usize, usize)], breaks: &[usize], ground: Vec<Ground>) -> Waterfall {
    Waterfall { totals: totals.iter().map(|&(i, j)| TotalCell::new(i, j)).collect(), breaks: breaks.to_vec(), ground, ..Waterfall::default() }
}

/// The waterfall catalogue's tables, in a fixed order; each is laid out as both kinds, so a
/// build-up table is also read from the right. Random values come from fixed seeds.
///
/// - `wf-small`: one row, 12, −5, e, −9, e (`e`: a computed cell).
/// - `wf-down`: a bridge read from the right, 7 × 3: a lone `e` first and an `e` in the middle
///   of a stack.
/// - `wf-mixed`: 8 × 2 with negatives, a break and a ground.
/// - `wf-conflict`: 6 × 1 with grounds that disagree, so connectors are skewed.
/// - `wf-many`: 48 × 3 with a computed cell every 8 categories and one extra.
/// - `wf-sparse`: zeros and empty cells, a column of empty cells as a total.
/// - `wf-20`: the crowded label case (see [`twenty_categories`]) with a subtotal every 5.
pub fn waterfall_tables() -> Vec<WfTable> {
    let mut rng = Rng::new(8812);
    let many = DataTable::new(
        (1..=48).map(|i| format!("W{i:02}")).collect(),
        ["Plan", "Actual", "Forecast"]
            .iter()
            .map(|n| {
                Series::new(
                    *n,
                    (0..48)
                        .map(|_| {
                            let v = rng.tenths(1, 30);
                            Some(if rng.next().is_multiple_of(3) { -v } else { v })
                        })
                        .collect(),
                )
            })
            .collect(),
    );
    let mut many_totals: Vec<(usize, usize)> = (0..6).map(|k| (8 * k + 7, 0)).collect();
    many_totals.push((47, 1));
    vec![
        WfTable {
            table: Table {
                name: "wf-small",
                data: table(&["Start", "Price", "Sub", "Cost", "End"], &[("Value", vec![Some(12.0), Some(-5.0), None, Some(-9.0), None])]),
                decimals: 0,
            },
            waterfall: wf(&[(2, 0), (4, 0)], &[], vec![]),
        },
        WfTable {
            table: Table {
                name: "wf-down",
                data: table(
                    &["FY26", "Price", "Volume", "Gross", "Cost", "FX", "FY25"],
                    &[
                        ("Core", vec![None, Some(4.5), Some(-2.0), None, Some(-3.0), Some(0.5), Some(40.0)]),
                        ("Growth", vec![None, Some(1.5), Some(3.0), None, Some(-1.0), Some(-0.5), Some(12.0)]),
                        ("Other", vec![None, Some(-0.5), Some(1.0), Some(2.0), None, Some(0.25), Some(6.0)]),
                    ],
                ),
                decimals: 1,
            },
            waterfall: wf(&[(0, 0), (3, 1)], &[], vec![]),
        },
        WfTable {
            table: Table {
                name: "wf-mixed",
                data: table(
                    &["Q1", "Q2", "Q3", "H1", "Q4", "Q5", "Q6", "H2"],
                    &[
                        ("Core", vec![Some(12.5), Some(-8.0), Some(4.0), None, Some(-6.0), Some(9.5), Some(-3.0), None]),
                        ("Growth", vec![Some(3.0), Some(2.5), Some(-7.5), None, Some(1.5), Some(-2.0), Some(4.0), None]),
                    ],
                ),
                decimals: 1,
            },
            waterfall: wf(&[(3, 0), (7, 0)], &[3], vec![Ground::new(5, None, Edge::Bottom)]),
        },
        WfTable {
            table: Table {
                name: "wf-conflict",
                data: table(&["a", "b", "c", "d", "e", "f"], &[("Value", vec![Some(5.0), Some(3.0), Some(-2.0), Some(4.0), Some(-6.0), Some(2.0)])]),
                decimals: 0,
            },
            waterfall: wf(
                &[],
                &[],
                vec![
                    Ground::new(0, None, Edge::Bottom),
                    Ground::new(2, None, Edge::Top),
                    Ground::new(3, Some(0), Edge::Top),
                    Ground::new(4, None, Edge::Bottom),
                ],
            ),
        },
        WfTable { table: Table { name: "wf-many", data: many, decimals: 1 }, waterfall: wf(&many_totals, &[], vec![]) },
        WfTable {
            table: Table {
                name: "wf-sparse",
                data: table(
                    &["One", "Two", "Three", "Four", "Five"],
                    &[
                        ("A", vec![Some(5.0), Some(0.0), None, Some(0.0), None]),
                        ("B", vec![None, Some(0.0), None, Some(7.0), Some(0.0)]),
                        ("C", vec![Some(2.0), Some(0.0), None, None, None]),
                    ],
                ),
                decimals: 0,
            },
            waterfall: wf(&[(4, 0), (2, 2)], &[], vec![]),
        },
        WfTable {
            table: Table { name: "wf-20", data: twenty_categories(), decimals: 0 },
            waterfall: wf(&[(4, 0), (9, 0), (14, 0), (19, 0)], &[], vec![]),
        },
    ]
}

/// The catalogue spec for a waterfall `kind` over `t`, as [`catalogue_spec`] makes it, with
/// connectors on and the chart turned and flipped as `(orientation, flip)` says. Total labels
/// stay on only for the variants without segment values or with shares, so lone totals'
/// own labels (beyond their ends) are laid out too.
pub fn waterfall_spec(kind: Kind, t: &WfTable, variant: Variant, (orientation, flip): (Option<Orientation>, bool), font: f64) -> Option<ChartSpec> {
    let mut s = catalogue_spec(kind, &t.table, variant, font)?;
    s.waterfall = t.waterfall.clone();
    s.orientation = orientation;
    s.flip = flip;
    s.decorations.push(Decoration::Connectors);
    if matches!(variant, Variant::Values) {
        s.decorations.retain(|d| *d != Decoration::TotalLabels);
    }
    // The shares variant opts out of rounding steps together, so totals whose steps don't add up
    // as shown carry a second line.
    if matches!(variant, Variant::Shares) {
        s.waterfall.rounding = StepRounding::Each;
    }
    Some(s)
}
