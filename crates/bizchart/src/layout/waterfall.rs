//! The waterfall kinds: build-up and build-down are one engine, walked from the left or
//! from the right. See [`crate::Waterfall`] for the rules.

use std::collections::{BTreeSet, HashSet};

use super::model::{Column, Connector, EndLabel, Model, Segment, stack};
use crate::format::round_as_cells;
use crate::round::round_units;
use crate::spec::{ChartSpec, Decoration, Kind, SegmentOrder};
use crate::waterfall::{Edge, Ground, StepRole, StepRounding};
use crate::{LayoutError, NumberFormat, SignStyle, Warning};

/// How one column is built before its chain is placed: relative to its origin (the level it is
/// reached at, in walking order) for a step, from 0 for a total.
enum Shape {
    /// A step: its cells' spans from the origin, the stack's high and low ends, and its net.
    Step { cells: Vec<(usize, f64)>, spans: Vec<(f64, f64)>, pos: f64, neg: f64, net: f64 },
    /// A total: its other cells, the computed cell's series, and the other cells' sum.
    Total { cells: Vec<(usize, f64)>, series: usize, others: f64 },
}

impl Shape {
    /// Whether this is a total whose other cells are all 0.
    fn is_lone_total(&self) -> bool {
        matches!(self, Self::Total { cells, .. } if cells.iter().all(|&(_, v)| v == 0.0))
    }

    /// Where the edge `ground` names is, from a step's origin. `None` for a total, and for a cell
    /// that draws nothing.
    fn edge(&self, ground: &Ground) -> Option<f64> {
        let Self::Step { cells, spans, pos, neg, .. } = self else {
            return None;
        };
        let (top, bottom) = match ground.series {
            None => (*pos, *neg),
            Some(j) => {
                let (_, &(a, b)) = cells.iter().zip(spans).find(|((s, v), _)| *s == j && *v != 0.0)?;
                (a.max(b), a.min(b))
            }
        };
        Some(match ground.edge {
            Edge::Top => top,
            Edge::Bottom => bottom,
        })
    }
}

/// Two shifts closer than this (relative to their size) are one: rounding in the sums.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
}

fn finite(v: f64) -> Result<f64, LayoutError> {
    if v.is_finite() { Ok(v) } else { Err(LayoutError::ValueTooLarge) }
}

/// The number a step cell's label prints: its size, unsigned, unless the format asks for a sign
/// on every number (then the signed value, so falls read `-4` and rises `+4`).
fn step_label(v: f64, signed: bool) -> f64 {
    if signed { v } else { v.abs() }
}

/// Numbers as the labels show them: divided by 10^`magnitude`, then rounded to `decimals`, and
/// counted in whole units of the last decimal shown.
struct Units {
    decimals: u8,
    magnitude: i8,
    /// 10^`decimals`.
    per_unit: f64,
    /// 10^|`magnitude`|.
    scale: f64,
}

/// 2^52: counts of units stay below it, so they convert to and from `f64` exactly.
const MAX_UNITS: f64 = 4_503_599_627_370_496.0;

impl Units {
    /// The units of `format`; `None` when it has no `decimals` (layout always sets them).
    fn of(format: &NumberFormat) -> Option<Self> {
        let decimals = format.decimals?;
        Some(Self {
            decimals,
            magnitude: format.magnitude,
            per_unit: 10_f64.powi(i32::from(decimals)),
            scale: 10_f64.powi(i32::from(format.magnitude.unsigned_abs())),
        })
    }

    /// `v` as the display counts it (in thousands for magnitude 3), before rounding.
    fn display(&self, v: f64) -> f64 {
        if self.magnitude >= 0 { v / self.scale } else { v * self.scale }
    }

    /// The number of whole units `v` shows as, rounded as a cell shows it; `None` when that is
    /// 2^52 units or more.
    fn count(&self, v: f64) -> Option<i128> {
        let u = round_as_cells(self.display(v), self.decimals) * self.per_unit;
        (u.is_finite() && u.abs() < MAX_UNITS).then(|| u.round() as i128)
    }

    /// The value (in data units) that shows as `units` units.
    fn number(&self, units: i128) -> f64 {
        let x = units as f64 / self.per_unit;
        if self.magnitude >= 0 { x * self.scale } else { x / self.scale }
    }
}

/// The steps between two levels that are shown, or could be: from a total (or the start of a
/// chain, or of a part of one that a conflict cut off) to the next total (or the end).
struct Stretch {
    /// The step columns, in walking order.
    steps: Vec<usize>,
    /// The level before them and the level after them, in shown units.
    from: Option<i128>,
    to: Option<i128>,
    /// The total column that ends the stretch, if one does.
    total: Option<usize>,
}

/// The numbers the labels show, in data units; the formatter rounds them again to the same
/// digits.
struct Shown {
    /// Each column's parts (cells, a total's computed cell among them), in series order.
    parts: Vec<Vec<f64>>,
    /// Each column's net (a step) or total.
    end: Vec<f64>,
    /// A total's steps summed as shown, where that misses the total as shown.
    sums: Vec<Option<f64>>,
}

/// What the label rounding reads of the laid-out columns, by category.
struct Levels<'a> {
    shapes: &'a [Shape],
    chains: &'a [Vec<usize>],
    shift: &'a [f64],
    /// The level a column is reached at, after its chain's shift, and the level after it.
    level: Vec<f64>,
    after: Vec<f64>,
    /// The cells drawn, in series order, a total's computed cell among them.
    parts: Vec<Vec<(usize, f64)>>,
}

impl<'a> Levels<'a> {
    fn of(shapes: &'a [Shape], walk: &'a Walk, shift: &'a [f64]) -> Result<Self, LayoutError> {
        let n_cat = shapes.len();
        let (mut level, mut after, mut parts) = (Vec::with_capacity(n_cat), Vec::with_capacity(n_cat), Vec::with_capacity(n_cat));
        for (i, shape) in shapes.iter().enumerate() {
            let at = finite(Self::at(shift, i) + Self::at(&walk.reach, i))?;
            match shape {
                Shape::Step { cells, net, .. } => {
                    after.push(finite(at + net)?);
                    parts.push(cells.clone());
                }
                Shape::Total { cells, series, others } => {
                    after.push(at);
                    let mut all = cells.clone();
                    let k = all.partition_point(|&(j, _)| j < *series);
                    all.insert(k, (*series, finite(at - others)?));
                    parts.push(all);
                }
            }
            level.push(at);
        }
        Ok(Self { shapes, chains: &walk.chains, shift, level, after, parts })
    }

    fn at(v: &[f64], i: usize) -> f64 {
        v.get(i).copied().unwrap_or(0.0)
    }

    /// The level on each column's left and right.
    fn sides(&self, down: bool) -> Vec<(f64, f64)> {
        self.level.iter().zip(&self.after).map(|(&at, &out)| if down { (out, at) } else { (at, out) }).collect()
    }

    /// The stretches of every chain, in walking order.
    fn stretches(&self, units: &Units) -> Vec<Stretch> {
        let mut out = Vec::new();
        for chain in self.chains {
            let mut prev: Option<usize> = None;
            let mut from = None;
            let mut steps = Vec::new();
            for &i in chain {
                match prev {
                    None => from = units.count(Self::at(&self.level, i)),
                    // A conflict cut the chain here: a new part starts at its own level.
                    Some(p) if !same(Self::at(self.shift, p), Self::at(self.shift, i)) => {
                        out.push(Stretch { steps: std::mem::take(&mut steps), from, to: units.count(Self::at(&self.after, p)), total: None });
                        from = units.count(Self::at(&self.level, i));
                    }
                    Some(_) => {}
                }
                match self.shapes.get(i) {
                    Some(Shape::Step { .. }) => steps.push(i),
                    Some(Shape::Total { .. }) => {
                        let to = units.count(Self::at(&self.level, i));
                        out.push(Stretch { steps: std::mem::take(&mut steps), from, to, total: Some(i) });
                        from = to;
                    }
                    None => {}
                }
                prev = Some(i);
            }
            if let Some(p) = prev {
                out.push(Stretch { steps, from, to: units.count(Self::at(&self.after, p)), total: None });
            }
        }
        out
    }

    /// The numbers the labels show under `rounding` (see [`StepRounding`]). `labelled` says
    /// whether a total column's total is shown. Numbers too large to count in units keep their
    /// own values, and the formatter rounds each on its own.
    fn shown(&self, format: &NumberFormat, rounding: StepRounding, labelled: &dyn Fn(usize) -> bool, warnings: &mut Vec<Warning>) -> Shown {
        let mut shown = Shown {
            parts: self.parts.iter().map(|p| p.iter().map(|&(_, v)| v).collect()).collect(),
            end: (0..self.shapes.len())
                .map(|i| match self.shapes.get(i) {
                    Some(Shape::Step { net, .. }) => *net,
                    _ => Self::at(&self.level, i),
                })
                .collect(),
            sums: vec![None; self.shapes.len()],
        };
        let Some(units) = Units::of(format) else {
            return shown;
        };
        for s in self.stretches(&units) {
            match rounding {
                StepRounding::SumToTotal => {
                    if let Some(diff) = s.from.zip(s.to).and_then(|(a, b)| b.checked_sub(a)) {
                        self.round_steps(&s.steps, diff, &units, &mut shown);
                    }
                    if let (Some(i), Some(to)) = (s.total, s.to)
                        && self.round_parts(i, to, &units, &mut shown)
                        && let Some(e) = shown.end.get_mut(i)
                    {
                        *e = units.number(to);
                    }
                }
                StepRounding::Each => {
                    let (Some(i), Some(from), Some(to)) = (s.total, s.from, s.to) else {
                        continue;
                    };
                    if !labelled(i) {
                        continue;
                    }
                    // The steps as their labels show them, each rounded on its own.
                    let sum = s
                        .steps
                        .iter()
                        .flat_map(|&c| self.parts.get(c).into_iter().flatten())
                        .try_fold(from, |acc, &(_, v)| acc.checked_add(units.count(v)?));
                    if let Some(sum) = sum.filter(|&sum| sum != to) {
                        if let Some(slot) = shown.sums.get_mut(i) {
                            *slot = Some(units.number(sum));
                        }
                        warnings.push(Warning::RoundingDifference { category: i });
                    }
                }
            }
        }
        shown
    }

    /// Rounds the nets of `steps` together to add up to `diff` units, then each step's cells to
    /// its net. Leaves them as they are if they are too large to round together.
    fn round_steps(&self, steps: &[usize], diff: i128, units: &Units, shown: &mut Shown) {
        let nets: Vec<f64> = steps
            .iter()
            .map(|&i| match self.shapes.get(i) {
                Some(Shape::Step { net, .. }) => units.display(*net),
                _ => 0.0,
            })
            .collect();
        let Ok(rounded) = round_units(&nets, units.decimals, Some(diff)) else {
            return;
        };
        for (&i, &net) in steps.iter().zip(&rounded) {
            if self.round_parts(i, net, units, shown)
                && let Some(e) = shown.end.get_mut(i)
            {
                *e = units.number(net);
            }
        }
    }

    /// Rounds column `i`'s drawn parts together to add up to `target` units. Whether it could.
    fn round_parts(&self, i: usize, target: i128, units: &Units, shown: &mut Shown) -> bool {
        let Some(parts) = self.parts.get(i) else {
            return false;
        };
        let drawn: Vec<usize> = (0..parts.len()).filter(|&k| parts.get(k).is_some_and(|&(_, v)| v != 0.0)).collect();
        let values: Vec<f64> = drawn.iter().filter_map(|&k| parts.get(k).map(|&(_, v)| units.display(v))).collect();
        let Ok(rounded) = round_units(&values, units.decimals, Some(target)) else {
            return false;
        };
        if let Some(out) = shown.parts.get_mut(i) {
            for (&k, &u) in drawn.iter().zip(&rounded) {
                if let Some(slot) = out.get_mut(k) {
                    *slot = units.number(u);
                }
            }
        }
        true
    }
}

/// The computed cells inside the data, and the one that counts in each category: the one with the
/// lowest series index. The others are reported.
fn total_cells(spec: &ChartSpec, warnings: &mut Vec<Warning>) -> (BTreeSet<(usize, usize)>, Vec<Option<usize>>) {
    let (n_cat, n_ser) = (spec.data.categories.len(), spec.data.series.len());
    let inside = spec.waterfall.totals.iter().filter(|t| t.category < n_cat && t.series < n_ser);
    let cells: BTreeSet<(usize, usize)> = inside.map(|t| (t.category, t.series)).collect();
    let mut total_of = vec![None; n_cat];
    for &(category, series) in &cells {
        match total_of.get_mut(category) {
            Some(slot @ None) => *slot = Some(series),
            Some(Some(_)) => warnings.push(Warning::ExtraTotal { category, series }),
            None => {}
        }
    }
    (cells, total_of)
}

/// Each column's shape, by category.
fn shapes(spec: &ChartSpec, order: SegmentOrder, warnings: &mut Vec<Warning>) -> Result<Vec<Shape>, LayoutError> {
    let (computed, total_of) = total_cells(spec, warnings);
    let mut shapes = Vec::with_capacity(total_of.len());
    for (i, total) in total_of.into_iter().enumerate() {
        let cells: Vec<(usize, f64)> = spec
            .data
            .series
            .iter()
            .enumerate()
            .filter(|(j, _)| !computed.contains(&(i, *j)))
            .filter_map(|(j, s)| s.values.get(i).copied().flatten().map(|v| (j, v)))
            .collect();
        // Folded from +0.0, so an empty column sums to 0, not -0.
        let sum = finite(cells.iter().fold(0.0_f64, |a, &(_, v)| a + v))?;
        shapes.push(match total {
            Some(series) => Shape::Total { cells, series, others: sum },
            None => {
                let extents: Vec<f64> = cells.iter().map(|&(_, v)| v).collect();
                let (spans, pos, neg) = stack(&extents, order);
                Shape::Step { cells, spans, pos: finite(pos)?, neg: finite(neg)?, net: sum }
            }
        });
    }
    Ok(shapes)
}

/// The chains (runs of columns no break separates), each walked from its start.
struct Walk {
    /// Each chain's columns, in walking order.
    chains: Vec<Vec<usize>>,
    /// Each column's chain, and its position in walking order there.
    chain_of: Vec<usize>,
    step_no: Vec<usize>,
    /// The level each column is reached at, before its chain's shift.
    reach: Vec<f64>,
}

/// What a ground asks of its chain.
#[derive(Clone, Copy)]
struct Pull {
    /// The grounded column's position in walking order.
    step: usize,
    /// The shift that puts the grounded edge on the baseline.
    shift: f64,
    /// The ground's index in the spec.
    ground: usize,
}

impl Walk {
    /// `breaks` holds gaps `i` (between `i` and `i + 1`) that have a next column.
    fn of(shapes: &[Shape], breaks: &HashSet<usize>, down: bool) -> Result<Self, LayoutError> {
        let n_cat = shapes.len();
        let mut chains = Vec::new();
        let mut run = Vec::new();
        for i in 0..n_cat {
            run.push(i);
            if breaks.contains(&i) || i + 1 == n_cat {
                chains.push(std::mem::take(&mut run));
            }
        }
        let mut walk = Self { chains, chain_of: vec![0; n_cat], step_no: vec![0; n_cat], reach: vec![0.0; n_cat] };
        for (c, chain) in walk.chains.iter_mut().enumerate() {
            if down {
                chain.reverse();
            }
            let mut level = 0.0_f64;
            for (k, &i) in chain.iter().enumerate() {
                walk.reach[i] = level;
                walk.chain_of[i] = c;
                walk.step_no[i] = k;
                if let Some(Shape::Step { net, .. }) = shapes.get(i) {
                    level = finite(level + net)?;
                }
            }
        }
        Ok(walk)
    }

    /// What the grounds ask of each chain, in spec order. A ground on an edge that isn't drawn is
    /// reported.
    fn pulls(&self, spec: &ChartSpec, shapes: &[Shape], warnings: &mut Vec<Warning>) -> Result<Vec<Vec<Pull>>, LayoutError> {
        let mut pulls = vec![Vec::new(); self.chains.len()];
        for (index, ground) in spec.waterfall.ground.iter().enumerate() {
            let i = ground.category;
            let Some(shape) = shapes.get(i) else { continue };
            if ground.series.is_some_and(|j| j >= spec.data.series.len()) {
                continue;
            }
            match shape.edge(ground) {
                Some(at) => pulls[self.chain_of[i]].push(Pull { step: self.step_no[i], shift: finite(-(self.reach[i] + at))?, ground: index }),
                None => warnings.push(Warning::IgnoredGround { index }),
            }
        }
        Ok(pulls)
    }
}

/// A part of a chain that one shift holds for.
struct Piece {
    /// Its first column, in walking order.
    start: usize,
    shift: f64,
    /// The position of the column whose ground set the shift.
    by: usize,
}

/// One chain's pieces: a ground that disagrees with the one before it starts a new piece at its
/// column. `pulls` is in spec order.
fn pieces(mut pulls: Vec<Pull>, warnings: &mut Vec<Warning>) -> Vec<Piece> {
    // Walking order, then spec order (the sort is stable).
    pulls.sort_by_key(|p| p.step);
    let mut pieces: Vec<Piece> = Vec::new();
    for Pull { step, shift, ground } in pulls {
        match pieces.last() {
            None => pieces.push(Piece { start: 0, shift, by: step }),
            Some(last) if same(last.shift, shift) => {}
            // An earlier ground of this column already placed it.
            Some(last) if last.by == step => warnings.push(Warning::IgnoredGround { index: ground }),
            Some(_) => pieces.push(Piece { start: step, shift, by: step }),
        }
    }
    if pieces.is_empty() {
        pieces.push(Piece { start: 0, shift: 0.0, by: 0 });
    }
    pieces
}

/// Each column's shift, and the skewed connectors (by the category before them): those where
/// grounds that disagree cut a chain.
fn place(walk: &Walk, pulls: Vec<Vec<Pull>>, warnings: &mut Vec<Warning>) -> (Vec<f64>, HashSet<usize>) {
    let mut shift = vec![0.0_f64; walk.reach.len()];
    let mut skewed = HashSet::new();
    for (chain, pulls) in walk.chains.iter().zip(pulls) {
        let pieces = pieces(pulls, warnings);
        for (p, piece) in pieces.iter().enumerate() {
            let end = pieces.get(p + 1).map_or(chain.len(), |next| next.start);
            for &i in chain.get(piece.start..end).unwrap_or(&[]) {
                shift[i] = piece.shift;
            }
            if piece.start > 0
                && let (Some(&a), Some(&b)) = (chain.get(piece.start - 1), chain.get(piece.start))
            {
                let after = a.min(b);
                skewed.insert(after);
                warnings.push(Warning::ConflictingConnector { after });
            }
        }
    }
    (shift, skewed)
}

/// Which labels the chart shows.
#[derive(Clone, Copy)]
struct Labels {
    segments: bool,
    totals: bool,
    /// A step's label is signed.
    signed_steps: bool,
}

impl Labels {
    /// Whether a total column's total is shown beyond its end. A lone total's always is when
    /// segments are labelled.
    fn total(self, shape: &Shape) -> bool {
        self.totals || (self.segments && shape.is_lone_total())
    }
}

/// Draws the columns at their levels.
struct Columns<'a> {
    levels: &'a Levels<'a>,
    shown: &'a Shown,
    labels: Labels,
    order: SegmentOrder,
}

impl Columns<'_> {
    /// The number column `i`'s part `k` shows; `raw` is its own value.
    fn number(&self, i: usize, k: usize, raw: f64) -> f64 {
        self.shown.parts.get(i).and_then(|p| p.get(k)).copied().unwrap_or(raw)
    }

    /// The segment of a cell that isn't computed: column `i`'s part `k`, worth `v`.
    fn cell(&self, (i, k): (usize, usize), series: usize, v: f64, (from, to): (f64, f64)) -> Segment {
        let label = self.labels.segments.then(|| (step_label(self.number(i, k, v), self.labels.signed_steps), false));
        Segment { series, from, to, label, role: Some(if v > 0.0 { StepRole::Up } else { StepRole::Down }) }
    }

    fn column(&self, i: usize, shape: &Shape) -> Result<Column, LayoutError> {
        let at = Levels::at(&self.levels.level, i);
        let end = self.shown.end.get(i).copied();
        match shape {
            Shape::Step { cells, spans, pos, neg, net } => {
                let mut segments = Vec::with_capacity(cells.len());
                for (k, (&(series, v), &(a, b))) in cells.iter().zip(spans).enumerate() {
                    if v != 0.0 {
                        segments.push(self.cell((i, k), series, v, (finite(at + a)?, finite(at + b)?)));
                    }
                }
                let end_label = self.labels.totals.then_some(EndLabel { value: end.unwrap_or(*net), low: *net < 0.0, sum: None });
                Ok(Column { segments, end_label, hi: finite(at + pos)?, lo: finite(at + neg)? })
            }
            Shape::Total { series, .. } => {
                let parts = self.levels.parts.get(i).map_or(&[][..], Vec::as_slice);
                let extents: Vec<f64> = parts.iter().map(|&(_, v)| v).collect();
                let (spans, pos, neg) = stack(&extents, self.order);
                // A total keeps its sign; alone in its column it is labelled beyond its end.
                let inside = self.labels.segments && !shape.is_lone_total();
                let mut segments = Vec::with_capacity(parts.len());
                for (k, (&(j, v), &(from, to))) in parts.iter().zip(&spans).enumerate() {
                    if v == 0.0 {
                        continue;
                    }
                    segments.push(if j == *series {
                        let label = inside.then(|| (self.number(i, k, v), false));
                        Segment { series: j, from, to, label, role: Some(StepRole::Total) }
                    } else {
                        self.cell((i, k), j, v, (from, to))
                    });
                }
                let sum = self.shown.sums.get(i).copied().flatten();
                let end_label = self.labels.total(shape).then_some(EndLabel { value: end.unwrap_or(at), low: at < 0.0, sum });
                Ok(Column { segments, end_label, hi: finite(pos)?, lo: finite(neg)? })
            }
        }
    }
}

/// The connectors between neighbouring columns that no break separates.
fn connectors(sides: &[(f64, f64)], breaks: &HashSet<usize>, skewed: &HashSet<usize>) -> Vec<Connector> {
    let gaps = sides.iter().zip(sides.iter().skip(1)).enumerate().filter(|(after, _)| !breaks.contains(after));
    gaps.map(|(after, (&(_, from), &(to, _)))| {
        // Skewed exactly where grounds cut the chain; elsewhere the levels agree.
        Connector { after, from, to: if skewed.contains(&after) { to } else { from } }
    })
    .collect()
}

/// Builds a waterfall in value units. `order` is the stacking order along the value axis (see
/// `value_axis_order`). `format` is the value format, with its decimals set: labels are rounded
/// in its units (see [`StepRounding`]), and a step's label is signed when it signs every number.
pub(super) fn build(spec: &ChartSpec, order: SegmentOrder, format: &NumberFormat) -> Result<Model, LayoutError> {
    let n_cat = spec.data.categories.len();
    let down = spec.kind == Kind::WaterfallBuildDown;
    let labels = Labels {
        segments: spec.labels.segments,
        totals: spec.decorations.iter().any(|d| matches!(d, Decoration::TotalLabels)),
        signed_steps: format.sign == SignStyle::Always,
    };
    let mut warnings = Vec::new();

    let shapes = shapes(spec, order, &mut warnings)?;
    let breaks: HashSet<usize> = spec.waterfall.breaks.iter().copied().filter(|&b| b.checked_add(1).is_some_and(|n| n < n_cat)).collect();
    let walk = Walk::of(&shapes, &breaks, down)?;
    let pulls = walk.pulls(spec, &shapes, &mut warnings)?;
    let (shift, skewed) = place(&walk, pulls, &mut warnings);

    let levels = Levels::of(&shapes, &walk, &shift)?;
    let labelled = |i: usize| shapes.get(i).is_some_and(|s| labels.total(s));
    let shown = levels.shown(format, spec.waterfall.rounding, &labelled, &mut warnings);
    let draw = Columns { levels: &levels, shown: &shown, labels, order };
    let columns = shapes.iter().enumerate().map(|(i, s)| draw.column(i, s)).collect::<Result<Vec<Column>, LayoutError>>()?;
    let sides = levels.sides(down);

    let ends = columns.iter().map(|c| (c.lo, c.hi)).chain(sides.iter().map(|&(l, r)| (l.min(r), l.max(r))));
    let (lo, mut hi) = ends.fold((0.0_f64, 0.0_f64), |(lo, hi), (l, h)| (lo.min(l), hi.max(h)));
    if hi - lo == 0.0 {
        hi = 1.0;
    }
    finite(hi - lo)?;
    let connectors_on = spec.decorations.iter().any(|d| matches!(d, Decoration::Connectors));
    let connectors = if connectors_on { connectors(&sides, &breaks, &skewed) } else { Vec::new() };
    Ok(Model { columns, connectors, warnings, lo, hi })
}
