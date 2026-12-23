//! Shared test helpers: a fixed-width measurer, a plain formatter, fixtures built in code, and
//! an independent statement of the band rules.

pub mod gates;
pub mod waterfall;

use craft_bizchart::{
    Anchor, ChartSpec, DataTable, Decoration, DisplayList, Kind, NumberFormat, NumberFormatter, Prim, SegmentOrder, Series, TextMeasurer, TextRole,
};

/// Width of one character for [`Measure`].
pub const CH_W: f64 = 5.0;
/// Height of every label for [`Measure`].
pub const CH_H: f64 = 8.0;
/// Geometry tolerance in points.
pub const EPS: f64 = 1e-9;

/// The kinds this build lays out as stacks or clusters. The waterfalls are
/// [`gates::WATERFALLS`].
pub const LAID_OUT: [Kind; 6] =
    [Kind::StackedColumn, Kind::StackedBar, Kind::PercentColumn, Kind::PercentBar, Kind::ClusteredColumn, Kind::ClusteredBar];

/// The Mekko kinds, whose columns touch and differ in width.
pub const MEKKOS: [Kind; 2] = [Kind::MekkoPercent, Kind::MekkoUnit];

/// The kinds that draw a point for each category.
pub const POINTS: [Kind; 2] = [Kind::Scatter, Kind::Bubble];

/// Formats with Rust's fixed-precision formatting between the format's prefix and suffix (so
/// shares end in `%`); nothing else of the format is applied.
pub struct Fmt;
impl NumberFormatter for Fmt {
    fn format(&self, v: f64, f: &NumberFormat) -> String {
        let s = format!("{v:.*}", usize::from(f.decimals.unwrap_or(0)));
        format!("{}{s}{}", f.prefix, f.suffix)
    }
}

/// What [`Fmt`] writes for a total label of `s`.
pub fn total_text(s: &ChartSpec, v: f64) -> String {
    Fmt.format(v, &s.labels.number_format(false))
}

/// Every character is `CH_W` wide; every label is `CH_H` high.
pub struct Measure;
impl TextMeasurer for Measure {
    fn measure(&self, text: &str, _role: TextRole) -> (f64, f64) {
        (CH_W * text.chars().count() as f64, CH_H)
    }
}

/// xorshift64*, for fixture values that are random but fixed.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// A value with one decimal in `lo..=hi`.
    pub fn tenths(&mut self, lo: u32, hi: u32) -> f64 {
        let span = u64::from(hi - lo) * 10 + 1;
        f64::from(lo) + (self.next() % span) as f64 / 10.0
    }
}

pub fn table(categories: &[&str], series: &[(&str, Vec<Option<f64>>)]) -> DataTable {
    DataTable::new(categories.iter().map(|c| (*c).to_owned()).collect(), series.iter().map(|(n, v)| Series::new(*n, v.clone())).collect())
}

/// 9 categories × 4 series of random positive values (one decimal).
pub fn fixture_9x4() -> DataTable {
    let mut rng = Rng::new(8812);
    let cats: Vec<String> = (1..=9).map(|i| format!("C{i}")).collect();
    let series = (1..=4).map(|j| Series::new(format!("Series {j}"), (0..9).map(|_| Some(rng.tenths(1, 40))).collect())).collect();
    DataTable::new(cats, series)
}

/// 3 categories (the columns) × 3 series, each category totalling 10 or 3.
pub fn fixture_3x3() -> DataTable {
    table(
        &["A", "B", "C"],
        &[
            ("S1", vec![Some(2.5), Some(1.0), Some(0.2)]),
            ("S2", vec![Some(4.0), Some(1.0), Some(0.3)]),
            ("S3", vec![Some(3.5), Some(1.0), Some(9.5)]),
        ],
    )
}

pub fn spec(kind: Kind, data: DataTable) -> ChartSpec {
    ChartSpec::new(kind, data)
}

pub fn with_totals(mut s: ChartSpec) -> ChartSpec {
    s.decorations.push(Decoration::TotalLabels);
    s
}

pub fn run(s: &ChartSpec, w: f64, h: f64) -> DisplayList {
    craft_bizchart::layout(s, w, h, &Fmt, &Measure).expect("layout")
}

/// A segment rectangle from the display list.
#[derive(Clone, Copy, Debug)]
pub struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub series: usize,
}

pub fn rects(dl: &DisplayList) -> Vec<R> {
    dl.prims
        .iter()
        .filter_map(|p| match *p {
            Prim::Rect { x, y, w, h, series: Some(series), .. } => Some(R { x, y, w, h, series }),
            _ => None,
        })
        .collect()
}

/// A text label from the display list.
#[derive(Clone, Debug)]
pub struct T {
    pub x: f64,
    pub y: f64,
    pub anchor: Anchor,
    pub text: String,
}

pub fn texts(dl: &DisplayList, role: TextRole) -> Vec<T> {
    dl.prims
        .iter()
        .filter_map(|p| match p {
            Prim::Text { x, y, anchor, text, role: r, .. } if *r == role => Some(T { x: *x, y: *y, anchor: *anchor, text: text.clone() }),
            _ => None,
        })
        .collect()
}

pub fn lines(dl: &DisplayList) -> Vec<(f64, f64, f64, f64)> {
    dl.prims
        .iter()
        .filter_map(|p| match *p {
            Prim::Line { x1, y1, x2, y2, .. } => Some((x1, y1, x2, y2)),
            _ => None,
        })
        .collect()
}

pub fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS * (1.0 + a.abs().max(b.abs()))
}

#[track_caller]
pub fn assert_close(a: f64, b: f64, what: &str) {
    assert!(close(a, b), "{what}: {a} != {b}");
}

/// The most primitives a layout may have.
pub fn prim_bound(n_cat: usize, n_ser: usize) -> usize {
    3 * n_cat * n_ser + 2 * n_cat + n_ser + 8
}

pub fn is_bar(kind: Kind) -> bool {
    matches!(kind, Kind::StackedBar | Kind::PercentBar | Kind::ClusteredBar)
}

/// The column totals (raw values, `None` as 0), summed in series order.
pub fn totals(d: &DataTable) -> Vec<f64> {
    (0..d.categories.len())
        .map(|i| {
            let mut t = 0.0;
            for s in &d.series {
                t += s.values[i].unwrap_or(0.0);
            }
            t
        })
        .collect()
}

/// The numbers total labels should print: the signed sum of each category's values (`None` as
/// 0).
pub fn label_totals(s: &ChartSpec) -> Vec<f64> {
    (0..s.data.categories.len()).map(|i| s.data.series.iter().fold(0.0, |t, sr| t + sr.values[i].unwrap_or(0.0))).collect()
}

/// The plot area `(x, y, w, h)` for the [`Measure`]/[`Fmt`] pair, written out from the spec's
/// band rules independently of the crate.
pub fn plot_area(s: &ChartSpec, fw: f64, fh: f64) -> (f64, f64, f64, f64) {
    let cats_w = s.data.categories.iter().map(|c| CH_W * c.chars().count() as f64).fold(0.0, f64::max);
    // Total labels take a band on each side of the plot that has one: negative totals beyond the
    // low end (below columns, left of bars), the others beyond the high end.
    let shown = if s.decorations.contains(&Decoration::TotalLabels) { label_totals(s) } else { Vec::new() };
    let totals_band = |low: bool| {
        shown
            .iter()
            .filter(|t| (**t < 0.0) == low)
            .map(|t| if is_bar(s.kind) { CH_W * total_text(s, *t).chars().count() as f64 + 4.0 } else { CH_H + 4.0 })
            .fold(0.0, f64::max)
    };
    let (high, low) = (totals_band(false), totals_band(true));
    let ser_w = s.data.series.iter().map(|x| CH_W * x.name.chars().count() as f64).fold(0.0, f64::max);
    let has_series = !s.labels.segments && s.data.series.len() > 1;
    if is_bar(s.kind) {
        let left = cats_w + 4.0 + low;
        let top = if has_series { CH_H + 6.0 } else { 0.0 };
        (left, top, fw - left - high, fh - top)
    } else {
        let bottom = CH_H + 4.0 + low;
        let left = if has_series { ser_w + 6.0 } else { 0.0 };
        (left, high, fw - left, fh - high - bottom)
    }
}

fn is_percent(s: &ChartSpec) -> bool {
    matches!(s.kind, Kind::PercentColumn | Kind::PercentBar)
}

fn is_clustered(s: &ChartSpec) -> bool {
    matches!(s.kind, Kind::ClusteredColumn | Kind::ClusteredBar)
}

/// The two ends of category `i`'s column on the value axis, `(high, low)`: the two sides of its
/// stack, its longest bars in a cluster, or 0 to 100 in a 100% chart.
fn column_ends(s: &ChartSpec, i: usize) -> (f64, f64) {
    let cells = || s.data.series.iter().map(|sr| sr.values[i].unwrap_or(0.0));
    if is_percent(s) {
        (if cells().sum::<f64>() > 0.0 { 100.0 } else { 0.0 }, 0.0)
    } else if is_clustered(s) {
        (cells().fold(0.0, f64::max), cells().fold(0.0, f64::min))
    } else {
        // Folded from +0.0, as an empty sum of floats is -0.0.
        (cells().filter(|v| *v > 0.0).fold(0.0, |a, v| a + v), cells().filter(|v| *v < 0.0).fold(0.0, |a, v| a + v))
    }
}

/// The value scale `(lo, hi)`, from the layout's rules: every column's ends and 0, always 0 to 100
/// in a 100% chart, and 0 to 1 when all is 0.
fn value_scale(s: &ChartSpec) -> (f64, f64) {
    if is_percent(s) {
        return (0.0, 100.0);
    }
    let ends = (0..s.data.categories.len()).map(|i| column_ends(s, i));
    let (hi, lo) = ends.fold((0.0_f64, 0.0_f64), |(h, l), (high, low)| (h.max(high), l.min(low)));
    (lo, if hi - lo == 0.0 { 1.0 } else { hi })
}

/// Where values and categories lie in points, worked out from the layout's rules.
struct Grid {
    bar: bool,
    /// The plot area: left, top, width, height.
    plot: (f64, f64, f64, f64),
    lo: f64,
    hi: f64,
    /// A category's slot along the category axis.
    slot: f64,
}

impl Grid {
    fn of(s: &ChartSpec, fw: f64, fh: f64) -> Self {
        let plot = plot_area(s, fw, fh);
        let (lo, hi) = value_scale(s);
        let bar = is_bar(s.kind);
        let slot = if bar { plot.3 } else { plot.2 } / s.data.categories.len() as f64;
        Self { bar, plot, lo, hi, slot }
    }

    /// Where value `v` is along the value axis.
    fn at(&self, v: f64) -> f64 {
        let (x, y, w, h) = self.plot;
        let span = self.hi - self.lo;
        if self.bar { x + w * (v - self.lo) / span } else { y + h * (self.hi - v) / span }
    }

    /// The length of an extent of size `v` along the value axis.
    fn len(&self, v: f64) -> f64 {
        v.abs() / (self.hi - self.lo) * if self.bar { self.plot.2 } else { self.plot.3 }
    }

    /// Where category `i`'s slot starts along the category axis.
    fn slot_start(&self, i: usize) -> f64 {
        let start = if self.bar { self.plot.1 } else { self.plot.0 };
        start + self.slot * i as f64
    }
}

/// Checks that the total labels equal the formatted raw sums and sit 4 pt beyond their column's
/// end on their own side of zero.
fn check_totals(s: &ChartSpec, dl: &DisplayList, grid: &Grid) {
    let tl = texts(dl, TextRole::TotalLabel);
    assert_eq!(tl.len(), s.data.categories.len(), "{:?}: one total label per category", s.kind);
    for (i, (t, total)) in tl.iter().zip(label_totals(s)).enumerate() {
        assert_eq!(t.text, total_text(s, total), "total {i}");
        let mid = grid.slot_start(i) + grid.slot / 2.0;
        let (high_end, low_end) = column_ends(s, i);
        let low = total < 0.0;
        let end = grid.at(if low { low_end } else { high_end });
        let (anchor, x, y) = match (grid.bar, low) {
            (true, true) => (Anchor::RightCenter, end - 4.0, mid),
            (true, false) => (Anchor::LeftCenter, end + 4.0, mid),
            (false, true) => (Anchor::TopCenter, mid, end + 4.0),
            (false, false) => (Anchor::BottomCenter, mid, end - 4.0),
        };
        assert_eq!(t.anchor, anchor, "total {i}");
        assert_close(t.x, x, "total label x");
        assert_close(t.y, y, "total label y");
    }
}

/// Checks every segment of a laid-out chart against the layout's rules, independently of the
/// crate's own arithmetic: slot and bar widths, stack order (as `segment_order` says), extents
/// proportional to value / scale, and the total labels ([`check_totals`]). Returns the number of
/// segments checked.
pub fn check_geometry(s: &ChartSpec, dl: &DisplayList, fw: f64, fh: f64) -> usize {
    let d = &s.data;
    let (n_cat, n_ser) = (d.categories.len(), d.series.len());
    let grid = Grid::of(s, fw, fh);
    let (percent, clustered) = (is_percent(s), is_clustered(s));
    let tot = totals(d);
    let bar_w = grid.slot * 2.0 / 3.0;

    // The plot area the display list reports is the one the band rules give.
    let p = dl.plot.expect("a laid-out chart reports its plot area");
    assert_close(p.x, grid.plot.0, "plot x");
    assert_close(p.y, grid.plot.1, "plot y");
    assert_close(p.w, grid.plot.2, "plot width");
    assert_close(p.h, grid.plot.3, "plot height");

    let rs = rects(dl);
    let mut k = 0;
    let mut checked = 0;
    // Sheet order along the value axis. A column reads top to bottom and a bar left to right in
    // sheet order, and values run up a column but right along a bar, so a bar stacks as a column
    // of the other order does.
    let sheet = (s.segment_order == SegmentOrder::Sheet) != grid.bar;
    for (i, &col_total) in tot.iter().enumerate() {
        // Each cell's extent: its value, or its share in a 100% chart.
        let extent = |raw: f64| {
            if percent { raw / col_total * 100.0 } else { raw }
        };
        let extents: Vec<Option<f64>> = d.series.iter().map(|sr| sr.values[i].filter(|_| !percent || col_total != 0.0).map(extent)).collect();
        for (j, sr) in d.series.iter().enumerate() {
            let Some(raw) = sr.values[i] else { continue };
            let Some(v) = extents[j] else { continue };
            // A column reads top to bottom in series order in sheet order, bottom to top when
            // reversed (a bar: left to right, right to left; `sheet` already accounts for it).
            // So between a segment and zero lie the segments of the same sign that come after it
            // in reading order: with `sheet` the later positive and the earlier negative series;
            // without, the earlier positive and the later negative ones.
            let nearer_zero = |m: usize| {
                if v > 0.0 { (m > j) == sheet } else { (m < j) == sheet }
            };
            let base: f64 = extents
                .iter()
                .enumerate()
                .filter(|&(m, _)| m != j && nearer_zero(m))
                .filter_map(|(_, e)| *e)
                .filter(|e| if v > 0.0 { *e > 0.0 } else { *e < 0.0 })
                .sum();
            let (from, to) = if clustered { (0.0, v) } else { (base, base + v) };
            if raw == 0.0 {
                continue;
            }
            let r = rs[k];
            k += 1;
            assert_eq!(r.series, j, "{:?} cat {i}: series order", s.kind);
            let (c_start, c_len, v_start, v_len) = if grid.bar { (r.y, r.h, r.x, r.w) } else { (r.x, r.w, r.y, r.h) };
            let (want_start, want_len) = if clustered {
                let sub = bar_w / n_ser as f64;
                (grid.slot_start(i) + grid.slot / 6.0 + sub * j as f64, sub)
            } else {
                (grid.slot_start(i) + grid.slot / 6.0, bar_w)
            };
            assert_close(c_start, want_start, "category-axis start");
            assert_close(c_len, want_len, "category-axis width");
            // Extent proportional to value / scale.
            assert!((v_len - grid.len(v)).abs() < 1e-6, "{:?} cat {i} series {j}: extent {v_len} vs {}", s.kind, grid.len(v));
            let (a, b) = (grid.at(from), grid.at(to));
            assert!((v_start - a.min(b)).abs() < 1e-6, "{:?} cat {i} series {j}: start", s.kind);
            checked += 1;
        }
    }
    assert_eq!(k, rs.len(), "{:?}: no extra rectangles", s.kind);

    if s.decorations.contains(&Decoration::TotalLabels) {
        check_totals(s, dl, &grid);
    }
    assert!(dl.prims.len() <= prim_bound(n_cat, n_ser));
    checked
}
