//! An independent statement of the waterfall rules (`craft_bizchart::Waterfall`), worked
//! out from the spec alone: each segment's extent, each column's levels, connectors, labels and
//! end labels, in value units. The tests and gates compare the crate's display list with it.

use craft_bizchart::{ChartSpec, Decoration, Edge, Kind, Orientation, SegmentOrder, SignStyle, TextRole};

/// One segment in value units.
#[derive(Clone, Debug, PartialEq)]
pub struct WSeg {
    pub series: usize,
    pub from: f64,
    pub to: f64,
    /// The computed cell.
    pub total: bool,
    /// The cell's value (a computed cell's: the level less the column's other cells).
    pub value: f64,
    /// The number its own label prints, before rounding, when it has one inside it.
    pub label: Option<f64>,
}

/// One column in value units.
#[derive(Clone, Debug, PartialEq)]
pub struct WCol {
    pub segs: Vec<WSeg>,
    /// The running level on its left and its right.
    pub left: f64,
    pub right: f64,
    /// Whether it is a total, the level it is reached at in walking order, and the level after
    /// it.
    pub is_total: bool,
    pub at: f64,
    pub out: f64,
    /// Its label beyond an end: the number, the value it sits beyond, and whether that is the
    /// low end.
    pub end: Option<(f64, f64, bool)>,
}

/// The whole waterfall in value units.
#[derive(Clone, Debug, PartialEq)]
pub struct Wf {
    pub cols: Vec<WCol>,
    /// Drawn connectors: (gap, level on the left, level on the right).
    pub connectors: Vec<(usize, f64, f64)>,
    /// Gaps whose connector is skewed by conflicting grounds.
    pub conflicts: Vec<usize>,
    /// The chains in walking order, and each column's shift.
    pub walk: Vec<Vec<usize>>,
    pub shift: Vec<f64>,
    /// The data's extent on the value axis, 0 included (0 to 1 when all is 0).
    pub lo: f64,
    pub hi: f64,
}

/// Whether the chart runs as bars.
pub fn bars(spec: &ChartSpec) -> bool {
    if spec.kind.is_waterfall() || spec.kind.is_line() {
        spec.orientation == Some(Orientation::Bars)
    } else {
        matches!(spec.kind, Kind::StackedBar | Kind::PercentBar | Kind::ClusteredBar)
    }
}

/// Whether the chart is flipped (only waterfalls honour it).
pub fn flipped(spec: &ChartSpec) -> bool {
    spec.kind.is_waterfall() && spec.flip
}

/// The rules, from the spec.
pub fn oracle(spec: &ChartSpec) -> Wf {
    let d = &spec.data;
    let n = d.categories.len();
    let m = d.series.len();
    let wf = &spec.waterfall;
    let has = |dec: Decoration| spec.decorations.contains(&dec);
    let (segment_labels, total_labels) = (spec.labels.segments, has(Decoration::TotalLabels));
    let signed = spec.labels.number_format(false).sign == SignStyle::Always;
    // Stacks build out from the level in sheet order along the value axis when this holds: a
    // column reads top to bottom in sheet order; a bar is a column turned clockwise; a flipped
    // chart keeps its reading order through the mirror.
    let sheet = (spec.segment_order == SegmentOrder::Sheet) ^ bars(spec) ^ flipped(spec);

    // Computed cells: every listed one inside the data is `e`; the lowest series counts.
    let is_e = |i: usize, j: usize| wf.totals.iter().any(|t| t.category == i && t.series == j && i < n && j < m);
    let counted = |i: usize| (0..m).find(|&j| is_e(i, j));
    // The non-`e` cells of a column.
    let cells = |i: usize| -> Vec<(usize, f64)> { (0..m).filter(|&j| !is_e(i, j)).filter_map(|j| d.series[j].values[i].map(|v| (j, v))).collect() };
    // Each cell's span out from 0 in a stack of `cs`.
    let stacked = |cs: &[(usize, f64)]| -> Vec<(usize, f64, f64)> {
        cs.iter()
            .map(|&(j, v)| {
                let nearer = |k: usize| {
                    if v > 0.0 { (k > j) == sheet } else { (k < j) == sheet }
                };
                let base: f64 = cs.iter().filter(|&&(k, w)| k != j && nearer(k) && (w > 0.0) == (v > 0.0) && w != 0.0).map(|&(_, w)| w).sum();
                (j, base, base + v)
            })
            .collect()
    };
    let label_of = |v: f64| if signed { v } else { v.abs() };

    // Walking order: chains between breaks, from the left (build-up) or the right (build-down).
    let broken = |g: usize| wf.breaks.contains(&g) && g + 1 < n;
    let down = spec.kind == Kind::WaterfallBuildDown;
    let mut chains: Vec<Vec<usize>> = vec![vec![]];
    for i in 0..n {
        chains.last_mut().unwrap().push(i);
        if broken(i) && i + 1 < n {
            chains.push(vec![]);
        }
    }
    let mut reach = vec![0.0; n];
    let mut net = vec![0.0; n];
    for chain in &mut chains {
        if down {
            chain.reverse();
        }
        let mut level = 0.0;
        for &i in chain.iter() {
            reach[i] = level;
            if counted(i).is_none() {
                net[i] = cells(i).iter().fold(0.0, |a, c| a + c.1);
                level += net[i];
            }
        }
    }

    // Shifts from grounds, piece by piece along each chain.
    let mut shift = vec![0.0; n];
    let mut conflicts = Vec::new();
    for chain in &chains {
        // (position in the chain, shift asked for)
        let mut asks: Vec<(usize, f64)> = Vec::new();
        for g in &wf.ground {
            let Some(pos) = chain.iter().position(|&i| i == g.category) else {
                continue;
            };
            let i = g.category;
            if counted(i).is_some() || g.series.is_some_and(|j| j >= m) {
                continue;
            }
            let spans = stacked(&cells(i));
            let edge = match g.series {
                None => {
                    let (top, bottom) = spans.iter().fold((0.0_f64, 0.0_f64), |(t, b), s| (t.max(s.1).max(s.2), b.min(s.1).min(s.2)));
                    Some(if g.edge == Edge::Top { top } else { bottom })
                }
                Some(j) => spans
                    .iter()
                    .zip(cells(i))
                    .find(|(s, c)| s.0 == j && c.1 != 0.0)
                    .map(|(s, _)| if g.edge == Edge::Top { s.1.max(s.2) } else { s.1.min(s.2) }),
            };
            if let Some(e) = edge {
                asks.push((pos, -(reach[i] + e)));
            }
        }
        asks.sort_by_key(|a| a.0);
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()));
        // Cut before each ask that disagrees with the piece it falls in (and is not on that
        // piece's own grounded column).
        let mut cuts: Vec<(usize, f64)> = vec![];
        let mut by = usize::MAX;
        for (pos, s) in asks {
            match cuts.last() {
                None => {
                    cuts.push((0, s));
                    by = pos;
                }
                Some(&(_, cur)) if near(cur, s) => {}
                Some(_) if pos == by => {}
                Some(_) => {
                    cuts.push((pos, s));
                    by = pos;
                }
            }
        }
        for (k, &i) in chain.iter().enumerate() {
            shift[i] = cuts.iter().rev().find(|c| c.0 <= k).map_or(0.0, |c| c.1);
        }
        for &(pos, _) in cuts.iter().skip(1) {
            let (a, b) = (chain[pos - 1], chain[pos]);
            conflicts.push(a.min(b));
        }
    }
    conflicts.sort_unstable();

    let mut cols = Vec::new();
    for i in 0..n {
        let level = shift[i] + reach[i];
        let col = match counted(i) {
            None => {
                let cs = cells(i);
                let segs: Vec<WSeg> = stacked(&cs)
                    .into_iter()
                    .zip(&cs)
                    .filter(|(_, c)| c.1 != 0.0)
                    .map(|((j, a, b), c)| WSeg {
                        series: j,
                        from: level + a,
                        to: level + b,
                        total: false,
                        value: c.1,
                        label: segment_labels.then_some(label_of(c.1)),
                    })
                    .collect();
                let out = level + net[i];
                let (left, right) = if down { (out, level) } else { (level, out) };
                let top = segs.iter().fold(level, |t, s| t.max(s.from).max(s.to));
                let bottom = segs.iter().fold(level, |t, s| t.min(s.from).min(s.to));
                let end = total_labels.then_some(if net[i] < 0.0 { (net[i], bottom, true) } else { (net[i], top, false) });
                WCol { segs, left, right, is_total: false, at: level, out, end }
            }
            Some(e_series) => {
                let mut cs = cells(i);
                let others: f64 = cs.iter().fold(0.0, |a, c| a + c.1);
                let alone = cs.iter().all(|c| c.1 == 0.0);
                cs.push((e_series, level - others));
                cs.sort_by_key(|c| c.0);
                let segs: Vec<WSeg> = stacked(&cs)
                    .into_iter()
                    .zip(&cs)
                    .filter(|(_, c)| c.1 != 0.0)
                    .map(|((j, a, b), c)| {
                        let total = j == e_series;
                        let label = if total { (segment_labels && !alone).then_some(c.1) } else { segment_labels.then_some(label_of(c.1)) };
                        WSeg { series: j, from: a, to: b, total, value: c.1, label }
                    })
                    .collect();
                let top = segs.iter().fold(0.0_f64, |t, s| t.max(s.from).max(s.to));
                let bottom = segs.iter().fold(0.0_f64, |t, s| t.min(s.from).min(s.to));
                let end =
                    (total_labels || (alone && segment_labels)).then_some(if level < 0.0 { (level, bottom, true) } else { (level, top, false) });
                WCol { segs, left: level, right: level, is_total: true, at: level, out: level, end }
            }
        };
        cols.push(col);
    }

    let mut connectors = Vec::new();
    if has(Decoration::Connectors) {
        for g in 0..n.saturating_sub(1) {
            if !broken(g) {
                connectors.push((g, cols[g].right, cols[g + 1].left));
            }
        }
    }
    let mut lo = 0.0_f64;
    let mut hi = 0.0_f64;
    for c in &cols {
        for v in c.segs.iter().flat_map(|s| [s.from, s.to]).chain([c.left, c.right]) {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if hi == lo {
        hi = 1.0;
    }
    Wf { cols, connectors, conflicts, walk: chains, shift, lo, hi }
}

/// How many labels of each role a waterfall spec calls for.
pub fn wanted(spec: &ChartSpec) -> Vec<(TextRole, usize)> {
    let w = oracle(spec);
    let n_cat = spec.data.categories.len();
    let mut out = vec![(TextRole::CategoryLabel, n_cat)];
    if spec.labels.segments {
        let n = w.cols.iter().flat_map(|c| &c.segs).filter(|s| s.label.is_some()).count();
        out.push((TextRole::SegmentLabel, n));
    } else if spec.data.series.len() > 1 {
        let n = match spec.labels.series_labels {
            craft_bizchart::SeriesLabelPlacement::Legend => spec.data.series.len(),
            _ => w.cols.first().map_or(0, |c| c.segs.len()),
        };
        out.push((TextRole::SeriesLabel, n));
    }
    out.push((TextRole::TotalLabel, w.cols.iter().filter(|c| c.end.is_some()).count()));
    out
}
