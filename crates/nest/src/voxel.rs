//! Voxel skyline nesting: rasterise each rotated piece to a cell mask and pack the masks by
//! column heights. Unlike the bounding-box skyline, a concave piece can settle over a gap.
//!
//! From StencilCraft's Nesting panel (storytold/stencilcraft#199), by Jorge Robles.

use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Vec2};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// A part to pack: its paths and the tight bounds they occupy, in the caller's units.
///
/// Build one with [`Part::new`]; the struct can grow fields without a break.
#[non_exhaustive]
pub struct Part<'a> {
    pub paths: &'a [BezPath],
    pub bounds: Rect,
}

impl<'a> Part<'a> {
    /// A part of `paths`, whose tight bounds are `bounds`.
    pub fn new(paths: &'a [BezPath], bounds: Rect) -> Self {
        Self { paths, bounds }
    }
}

/// How [`pack`] packs: the cell size, the angles to try and the spacing between parts, all in the
/// caller's units (angles in degrees).
///
/// Start from [`Options::new`] and set what differs from the defaults: a single angle of `0.0`
/// and no spacing. New options can be added without a break.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// The side of one voxel cell.
    pub cell: f64,
    /// The angles to try for each part, in degrees. A part with no angles is left unplaced.
    pub angles: Vec<f64>,
    /// The clear distance kept between solids.
    pub spacing: f64,
}

impl Options {
    /// Options with `cell`-sized voxels, the one angle `0.0` and no spacing.
    pub fn new(cell: f64) -> Self {
        Self { cell, angles: vec![0.0], spacing: 0.0 }
    }

    /// Sets the angles to try, in degrees.
    #[must_use]
    pub fn with_angles(mut self, angles: impl Into<Vec<f64>>) -> Self {
        self.angles = angles.into();
        self
    }

    /// Sets the spacing between solids.
    #[must_use]
    pub fn with_spacing(mut self, spacing: f64) -> Self {
        self.spacing = spacing;
        self
    }
}

/// Where one part went.
#[non_exhaustive]
pub struct Packed {
    /// The part's index in the `parts` passed to [`pack`] or [`PreparedParts::new`].
    pub index: usize,
    /// The angle it was turned by, in degrees, about its bounds' centre: clockwise in y-down
    /// coordinates (kurbo's `Affine::rotate`).
    pub deg: f64,
    /// Top-left of the rotated piece's bounds, from the area's top-left, in the caller's units.
    pub x: f64,
    pub y: f64,
    /// The whole placement, in the area's coordinates: the turn by `deg` about the part's bounds'
    /// centre, then the move that puts the rotated bounds' top-left at `area.origin() + (x, y)`.
    pub affine: Affine,
}

#[non_exhaustive]
pub struct Outcome {
    pub placed: Vec<Packed>,
    /// The parts that did not fit, by the same index as [`Packed::index`], in the order they were
    /// tried.
    pub unplaced: Vec<usize>,
}

struct Solid {
    w: usize,
    h: usize,
    cells: Vec<bool>,
    area: usize,
}

struct Column {
    dx: usize,
    r_min: i32,
    r_max: i32,
}

struct Inflated {
    w: usize,
    h: usize,
    columns: Vec<Column>,
}

struct Angle {
    deg: f64,
    rot: Affine,
    /// Top-left of the rotated bounds, where the mask's first cell is.
    origin: Point,
    inflated: Inflated,
}

struct Prepared {
    angles: Vec<Angle>,
}

/// Packs `parts` into `area` with the `cell`, `angles` and `spacing` of `options` (in the
/// caller's units).
///
/// With a `spacing`, every part also keeps `r = ceil(spacing / (2 * cell)) * cell` clear at each
/// edge of `area`. A caller that needs parts to reach the edges passes `area.inflate(r, r)` and
/// subtracts `r` from each placement's `x` and `y`, which are from the top-left of the area passed.
///
/// Parts are placed in the order they come in, so the caller decides which get the room first and
/// which are left unplaced when the area runs out.
///
/// Returns `None` when there is no usable grid or the work would be too large, so callers can
/// fall back to the bounding-box skyline: when `cell` is not a positive finite size, when `area`
/// is not a finite size of at least one cell each way, when the grid is too large, when preparing
/// the parts' masks would exceed the preparation budget, or when the placement search would exceed
/// its step limit.
///
/// To fill several areas from one set of parts, use [`PreparedParts`], which makes the masks once.
pub fn pack(parts: &[Part<'_>], area: Rect, options: &Options) -> Option<Outcome> {
    // Decline an unusable grid before the masks are made.
    grid(area, options.cell)?;
    let order: Vec<usize> = (0..parts.len()).collect();
    PreparedParts::new(parts, options)?.pack(&order, area)
}

/// The whole columns and rows of `cell`-sized cells in `area`, or `None` when that is no usable
/// grid.
fn grid(area: Rect, cell: f64) -> Option<(usize, usize)> {
    if cell <= 0.0 || !cell.is_finite() {
        return None;
    }
    let cols_f = (area.width() / cell + 1e-9).floor();
    let rows_f = (area.height() / cell + 1e-9).floor();
    if !(cols_f >= 1.0 && rows_f >= 1.0) {
        return None;
    }
    if cols_f * rows_f > MAX_CELLS as f64 {
        return None;
    }
    Some((cols_f as usize, rows_f as usize))
}

/// Parts whose masks are made, ready to pack onto any number of areas.
///
/// Making the masks is most of the work of [`pack`]. A caller that fills sheet after sheet makes
/// them once here, then packs what the sheets before left over:
///
/// ```
/// use craft_nest::voxel::{Options, Part, PreparedParts};
/// use kurbo::{Rect, Shape};
///
/// let square = Rect::new(0.0, 0.0, 10.0, 10.0);
/// let paths = [square.to_path(0.1)];
/// let parts = [Part::new(&paths, square), Part::new(&paths, square), Part::new(&paths, square)];
/// let sheet = Rect::new(0.0, 0.0, 20.0, 10.0);
///
/// let prepared = PreparedParts::new(&parts, &Options::new(1.0)).unwrap();
/// let first = prepared.pack(&[0, 1, 2], sheet).unwrap();
/// assert_eq!(first.unplaced, [2]);
/// let second = prepared.pack(&first.unplaced, sheet).unwrap();
/// assert_eq!(second.placed[0].index, 2);
/// ```
pub struct PreparedParts {
    parts: Vec<Option<Prepared>>,
    cell: f64,
    radius: usize,
}

impl PreparedParts {
    /// Makes the masks of `parts` with the `cell`, `angles` and `spacing` of `options`.
    ///
    /// Returns `None` when `cell` is not a positive finite size, or when the masks would exceed the
    /// preparation budget, which is split evenly between `parts`.
    pub fn new(parts: &[Part<'_>], options: &Options) -> Option<Self> {
        let (cell, spacing) = (options.cell, options.spacing);
        if cell <= 0.0 || !cell.is_finite() {
            return None;
        }
        let radius = if spacing > 0.0 { (spacing / (2.0 * cell)).ceil() as usize } else { 0 };
        let part_budget = MAX_PREP_CELLS / parts.len().max(1);
        let parts = parts
            .iter()
            .map(|part| {
                let mut budget = part_budget;
                prepare(part, &options.angles, cell, radius, &mut budget)
            })
            .collect::<Result<_, OverBudget>>()
            .ok()?;
        Some(Self { parts, cell, radius })
    }

    /// Packs the parts named by `order` into an empty `area`, in that order, as [`pack`] does.
    ///
    /// `order` holds indices into the parts passed to [`PreparedParts::new`], and the outcome names
    /// parts by the same indices, so [`Outcome::unplaced`] is the `order` for the next area. A part
    /// named twice is placed twice; an index with no part is left unplaced.
    ///
    /// Returns `None` when `area` gives no usable grid or the placement search would exceed its
    /// step limit, which applies to each call.
    pub fn pack(&self, order: &[usize], area: Rect) -> Option<Outcome> {
        let (cols, rows) = grid(area, self.cell)?;
        place(self, order, area, cols, rows)
    }
}

/// The placement search of [`PreparedParts::pack`] on a grid of `cols` by `rows` cells.
fn place(prepared: &PreparedParts, order: &[usize], area: Rect, cols: usize, rows: usize) -> Option<Outcome> {
    let (cell, radius) = (prepared.cell, prepared.radius);
    let mut heights = vec![0_i32; cols];
    let mut placed = Vec::new();
    let mut unplaced = Vec::new();
    let mut steps = 0_usize;
    for &index in order {
        let Some(part) = prepared.parts.get(index).and_then(Option::as_ref) else {
            unplaced.push(index);
            continue;
        };
        let mut best: Option<(i32, usize, i32, usize)> = None;
        for (ai, angle) in part.angles.iter().enumerate() {
            let inf = &angle.inflated;
            if inf.w > cols || inf.h > rows || inf.columns.is_empty() {
                continue;
            }
            let max_x = cols - inf.w;
            for x in 0..=max_x {
                let mut y = 0_i32;
                let mut fits = true;
                for c in &inf.columns {
                    steps += 1;
                    if steps > MAX_SEARCH_STEPS {
                        return None;
                    }
                    let Some(&h) = heights.get(x + c.dx) else {
                        fits = false;
                        break;
                    };
                    y = y.max(h - c.r_min);
                    let top = y + inf.h as i32;
                    // `y` only grows along the columns, so once this place cannot beat the best
                    // one there is no need to look at the rest of it.
                    let beaten = best.is_some_and(|(bt, bx, ..)| top > bt || (top == bt && x >= bx));
                    if top > rows as i32 || beaten {
                        fits = false;
                        break;
                    }
                }
                if !fits {
                    continue;
                }
                let top = y + inf.h as i32;
                let better = best.is_none_or(|(bt, bx, ..)| top < bt || (top == bt && x < bx));
                if better {
                    best = Some((top, x, y, ai));
                }
            }
        }
        let Some((_, x, y, ai)) = best else {
            unplaced.push(index);
            continue;
        };
        let Some(angle) = part.angles.get(ai) else {
            unplaced.push(index);
            continue;
        };
        for c in &angle.inflated.columns {
            if let Some(h) = heights.get_mut(x + c.dx) {
                *h = (*h).max(y + c.r_max + 1);
            }
        }
        let (px, py) = ((x as f64 + radius as f64) * cell, (y as f64 + radius as f64) * cell);
        let affine = Affine::translate(area.origin() + Vec2::new(px, py) - angle.origin) * angle.rot;
        placed.push(Packed { index, deg: angle.deg, x: px, y: py, affine });
    }
    Some(Outcome { placed, unplaced })
}

const MAX_CELLS: usize = 8_000_000;
/// Total mask cells, inflated cells, dilation writes and outline-marking steps (the columns and
/// rows each flattened outline segment walks) allowed to prepare one set of parts, split evenly
/// between them so preparation does not depend on input order.
const MAX_PREP_CELLS: usize = 64_000_000;
/// Column checks allowed in the placement search of one pack attempt.
const MAX_SEARCH_STEPS: usize = 500_000_000;

/// A part's share of the preparation budget ran out before all its angles were prepared.
struct OverBudget;

/// `Ok(None)` when no angle gives a mask (an empty part, or one too large for any grid).
fn prepare(part: &Part<'_>, angles: &[f64], cell: f64, radius: usize, budget: &mut usize) -> Result<Option<Prepared>, OverBudget> {
    if *budget == 0 {
        return Err(OverBudget);
    }
    let mut out = Vec::new();
    for &deg in angles {
        let rot = Affine::rotate_about(deg.to_radians(), part.bounds.center());
        let mut rotated = Vec::with_capacity(part.paths.len());
        let mut bounds: Option<Rect> = None;
        // A path with no segments draws nothing, and kurbo gives it bounds at the origin.
        for path in part.paths.iter().filter(|p| p.segments().next().is_some()) {
            let path = rot * path.clone();
            let b = path.bounding_box();
            bounds = Some(bounds.map_or(b, |a| a.union(b)));
            rotated.push(path);
        }
        let Some(rb) = bounds else {
            continue;
        };
        // Less a little, as for the grid: a quarter turn leaves rounding noise in the bounds,
        // which must not cost a whole extra cell.
        let (pw, ph) = ((rb.width() / cell - 1e-9).ceil(), (rb.height() / cell - 1e-9).ceil());
        if !(pw >= 0.0 && ph >= 0.0) {
            continue;
        }
        // A straight open path is stroked one cell wide, so it needs at least one cell each way.
        let (pw, ph) = (pw.max(1.0), ph.max(1.0));
        let Ok(w) = u32::try_from(pw as usize) else {
            continue;
        };
        let Ok(h) = u32::try_from(ph as usize) else {
            continue;
        };
        let cells = (w as usize).saturating_mul(h as usize);
        if cells > MAX_CELLS {
            continue;
        }
        if cells > *budget {
            return Err(OverBudget);
        }
        // Charge rasterisation and extraction before doing the work, so the budget bounds the
        // pixel passes even when a later step rejects this angle.
        *budget -= cells;
        let Some(mut pixmap) = Pixmap::new(w, h) else {
            continue;
        };
        let transform = Transform::from_scale(1.0 / cell as f32, 1.0 / cell as f32);
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color_rgba8(0, 0, 0, 255);
        for path in &rotated {
            draw(&mut pixmap, &paint, path, rb, cell, transform);
        }
        let Some(solid) = solid(&pixmap, &rotated, rb, cell, budget)? else {
            continue;
        };
        let rim = radius.saturating_mul(2);
        let inflated_w = solid.w.saturating_add(rim);
        let inflated_h = solid.h.saturating_add(rim);
        let Some(inflated_cells) = inflated_w.checked_mul(inflated_h) else {
            continue;
        };
        if inflated_cells > MAX_CELLS {
            continue;
        }
        if inflated_cells > *budget {
            return Err(OverBudget);
        }
        *budget -= inflated_cells;
        // The dilation pass writes `span * span` cells per solid cell; charge it before inflate.
        let span = rim.saturating_add(1);
        let dilation = solid.area.saturating_mul(span.saturating_mul(span));
        if dilation > *budget {
            return Err(OverBudget);
        }
        *budget -= dilation;
        let inflated = inflate(&solid, radius);
        out.push(Angle { deg, rot, origin: rb.origin(), inflated });
    }
    if out.is_empty() {
        return Ok(None);
    }
    Ok(Some(Prepared { angles: out }))
}

fn draw(pixmap: &mut Pixmap, paint: &Paint, path: &BezPath, rb: Rect, cell: f64, transform: Transform) {
    let mut closed = PathBuilder::new();
    let mut open = PathBuilder::new();
    let mut group: Vec<PathEl> = Vec::new();
    let mut group_closed = false;
    let flush = |group: &mut Vec<PathEl>, closed: &mut bool, target_closed: &mut PathBuilder, target_open: &mut PathBuilder| {
        if let Some(first) = group.first() {
            let target = if *closed { target_closed } else { target_open };
            for el in std::iter::once(first).chain(group.iter().skip(1)) {
                push(target, *el, rb);
            }
        }
        group.clear();
        *closed = false;
    };
    let mut start = None;
    for el in path.elements() {
        match el {
            PathEl::MoveTo(p) => {
                flush(&mut group, &mut group_closed, &mut closed, &mut open);
                start = Some(*p);
                group.push(*el);
            }
            PathEl::ClosePath => {
                group_closed = true;
                group.push(*el);
                flush(&mut group, &mut group_closed, &mut closed, &mut open);
            }
            _ => {
                // After a ClosePath with no MoveTo, the next segment starts a new subpath at the
                // closed one's start, as in kurbo.
                if group.is_empty()
                    && let Some(p) = start
                {
                    group.push(PathEl::MoveTo(p));
                }
                group.push(*el);
            }
        }
    }
    flush(&mut group, &mut group_closed, &mut closed, &mut open);
    if let Some(path) = closed.finish() {
        pixmap.fill_path(&path, paint, FillRule::Winding, transform, None);
    }
    if let Some(path) = open.finish() {
        // Just over one cell: tiny-skia draws a stroke of one pixel or less as a hairline, which
        // leaves out horizontal and vertical lines.
        let stroke = Stroke { width: cell as f32 * 1.01, ..Stroke::default() };
        pixmap.stroke_path(&path, paint, &stroke, transform, None);
    }
}

fn push(builder: &mut PathBuilder, el: PathEl, rb: Rect) {
    let x = |p: kurbo::Point| (p.x - rb.x0) as f32;
    let y = |p: kurbo::Point| (p.y - rb.y0) as f32;
    match el {
        PathEl::MoveTo(p) => builder.move_to(x(p), y(p)),
        PathEl::LineTo(p) => builder.line_to(x(p), y(p)),
        PathEl::QuadTo(q, p) => builder.quad_to(x(q), y(q), x(p), y(p)),
        PathEl::CurveTo(a, b, p) => builder.cubic_to(x(a), y(a), x(b), y(b), x(p), y(p)),
        PathEl::ClosePath => builder.close(),
    }
}

/// How far, in cells, a control point may lie outside the part's bounds before its path is left
/// out of the outline marking. Flattening a curve with a control point far away takes ever more
/// subdivisions (and overflows kurbo's buffers at the extreme), and such a curve is malformed.
const MAX_REACH: f64 = MAX_CELLS as f64;

/// Whether every point of `path` is finite and within `MAX_REACH` cells of `rb`.
fn within_reach(path: &BezPath, rb: Rect, cell: f64) -> bool {
    let reach = MAX_REACH * cell;
    let (x0, x1, y0, y1) = (rb.x0 - reach, rb.x1 + reach, rb.y0 - reach, rb.y1 + reach);
    let ok = |p: &Point| p.x.is_finite() && p.y.is_finite() && p.x >= x0 && p.x <= x1 && p.y >= y0 && p.y <= y1;
    path.elements().iter().all(|el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => ok(p),
        PathEl::QuadTo(a, b) => ok(a) && ok(b),
        PathEl::CurveTo(a, b, c) => ok(a) && ok(b) && ok(c),
        PathEl::ClosePath => true,
    })
}

fn solid(pixmap: &Pixmap, paths: &[BezPath], rb: Rect, cell: f64, budget: &mut usize) -> Result<Option<Solid>, OverBudget> {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let (pixels, _) = pixmap.data().as_chunks::<4>();
    let mut cells: Vec<bool> = pixels.iter().map(|pixel| pixel.get(3).is_some_and(|a| *a > 0)).collect();
    // The fill samples coverage, so a feature thinner than its samples (a 0.1-cell arm) leaves
    // no cell on. Mark every cell an outline runs through as well, so the mask covers the part.
    let to_grid = |p: Point| Point::new(snap((p.x - rb.x0) / cell), snap((p.y - rb.y0) / cell));
    let mut over_budget = false;
    let mut mark = |cells: &mut [bool], a: Point, b: Point| {
        if !over_budget && mark_segment(cells, w, h, a, b, budget).is_err() {
            over_budget = true;
        }
    };
    for path in paths {
        // A path with a control point that is not finite or is absurdly far away is only filled.
        if !within_reach(path, rb, cell) {
            continue;
        }
        // After a ClosePath with no MoveTo, the next segment starts a new subpath at the closed
        // one's start, as in `draw`; kurbo's `flatten` drops a curve there, so say so with a MoveTo.
        let mut els: Vec<PathEl> = Vec::with_capacity(path.elements().len());
        let mut start = None;
        let mut closed = false;
        for el in path.elements() {
            match el {
                PathEl::MoveTo(p) => {
                    start = Some(*p);
                    closed = false;
                }
                PathEl::ClosePath => closed = true,
                _ => {
                    if closed && let Some(p) = start {
                        els.push(PathEl::MoveTo(p));
                    }
                    closed = false;
                }
            }
            els.push(*el);
        }
        let mut last = None;
        let mut first = None;
        kurbo::flatten(els, cell * 0.01, |el| match el {
            PathEl::MoveTo(p) => {
                last = Some(to_grid(p));
                first = last;
            }
            PathEl::LineTo(p) => {
                let p = to_grid(p);
                if let Some(a) = last {
                    mark(&mut cells, a, p);
                }
                last = Some(p);
            }
            PathEl::ClosePath => {
                if let (Some(a), Some(b)) = (last, first) {
                    mark(&mut cells, a, b);
                }
                last = first;
            }
            _ => {}
        });
    }
    if over_budget {
        return Err(OverBudget);
    }
    let area = cells.iter().filter(|c| **c).count();
    if area == 0 {
        return Ok(None);
    }
    Ok(Some(Solid { w, h, cells, area }))
}

/// Rounds grid coordinates within rounding noise of a cell line onto it, so an edge on a cell line
/// (a quarter turn leaves noise) does not mark the cell beside it.
fn snap(v: f64) -> f64 {
    let r = v.round();
    if (v - r).abs() < 1e-6 { r } else { v }
}

/// Marks the cells whose open interior the segment `a`–`b` (in cells) passes through. A segment
/// along a cell line marks nothing: the fill decides those cells.
///
/// Charges the columns and rows it walks to `budget`, and fails when they do not fit.
fn mark_segment(cells: &mut [bool], w: usize, h: usize, a: Point, b: Point, budget: &mut usize) -> Result<(), OverBudget> {
    if ![a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite()) {
        return Ok(());
    }
    let (wf, hf) = (w as f64, h as f64);
    // An upper bound on the work: each column the segment crosses, and the rows it passes through
    // in all of them (at most its height, and at most the grid's height in each column).
    let cols = (a.x.max(b.x).min(wf) - a.x.min(b.x).max(0.0)).max(0.0).ceil() + 1.0;
    let rows = (a.y - b.y).abs().min(hf * cols);
    let cost = (2.0 * cols + rows + 1.0) as usize;
    if cost > *budget {
        *budget = 0;
        return Err(OverBudget);
    }
    *budget -= cost;
    let mut mark_rows = |col: f64, y0: f64, y1: f64| {
        // The crossing is interpolated, so it carries rounding noise: snap it as the ends are.
        let (y0, y1) = (snap(y0), snap(y1));
        let (lo, hi) = (y0.min(y1).max(0.0), y0.max(y1).min(hf));
        let rows = if lo < hi {
            lo.floor()..hi.ceil()
        } else if lo == hi && lo.fract() != 0.0 {
            lo.floor()..lo.floor() + 1.0
        } else {
            return;
        };
        for row in rows.start as usize..rows.end as usize {
            if let Some(c) = cells.get_mut(row * w + col as usize) {
                *c = true;
            }
        }
    };
    if a.x == b.x {
        if a.x.fract() != 0.0 && a.x > 0.0 && a.x < wf {
            mark_rows(a.x.floor(), a.y, b.y);
        }
        return Ok(());
    }
    let (p, q) = if a.x < b.x { (a, b) } else { (b, a) };
    let slope = (q.y - p.y) / (q.x - p.x);
    for col in p.x.max(0.0) as usize..q.x.min(wf).ceil() as usize {
        let col = col as f64;
        let (x0, x1) = (p.x.max(col), q.x.min(col + 1.0));
        if x0 < x1 {
            mark_rows(col, p.y + (x0 - p.x) * slope, p.y + (x1 - p.x) * slope);
        }
    }
    Ok(())
}

fn inflate(solid: &Solid, radius: usize) -> Inflated {
    let w = solid.w + radius * 2;
    let h = solid.h + radius * 2;
    let mut cells = vec![false; w * h];
    for y in 0..solid.h {
        for x in 0..solid.w {
            if !solid.cells.get(y * solid.w + x).copied().unwrap_or(false) {
                continue;
            }
            for dy in 0..=radius * 2 {
                for dx in 0..=radius * 2 {
                    if let Some(c) = cells.get_mut((y + dy) * w + x + dx) {
                        *c = true;
                    }
                }
            }
        }
    }
    let mut columns = Vec::new();
    for x in 0..w {
        let mut r_min = None;
        let mut r_max = 0;
        for y in 0..h {
            if cells.get(y * w + x).copied().unwrap_or(false) {
                r_min.get_or_insert(y);
                r_max = y;
            }
        }
        if let Some(r_min) = r_min {
            columns.push(Column { dx: x, r_min: r_min as i32, r_max: r_max as i32 });
        }
    }
    Inflated { w, h, columns }
}
