use super::graph::nearest_for;
use super::index::segment_footprint;
use super::map::build;
use super::touch::{Turning, can_be_parallel, gap_contact};
use super::*;
use std::hash::{Hash, Hasher};

/// The Live Paint planar map of `shapes` (back → front).
///
/// Faces are the bounded areas the paths enclose, holes included, each with the inputs whose fill
/// covers it (ascending; empty for an area only enclosed by paths). Edges are the paths split
/// wherever they meet another path, keyed by the input they came from (the front-most where
/// inputs share one). Empty when the paths can't be swept (non-finite or too degenerate), or when
/// the sweep cuts them into more than [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces or the inputs exceed
/// the sweep's work budget ([`try_live_paint`] reports either limit).
pub fn live_paint(shapes: &[Shape]) -> (Vec<Region>, Vec<Shape>) {
    try_live_paint(shapes).unwrap_or_default()
}

/// [`live_paint`], or [`TooManyPieces`] when the sweep cuts the paths into more than
/// [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces or the inputs exceed the sweep's work budget.
/// No faces or edges are built in either case.
pub fn try_live_paint(shapes: &[Shape]) -> Result<(Vec<Region>, Vec<Shape>), TooManyPieces> {
    Ok(build(shapes, DEFAULT_PRECISION, shapes.len())?.map(|(faces, edges, _)| (faces, edges)).unwrap_or_default())
}

/// Faces, edges and gaps, as [`live_paint_with_gaps`] gives them.
type WithGaps = (Vec<Region>, Vec<Shape>, Vec<[Point; 2]>);

type Capped<T> = Result<T, TooManyPieces>;

type CappedWithGaps = (Capped<Vec<Region>>, Capped<Vec<Shape>>, Vec<[Point; 2]>);

/// [`live_paint`] with Gap Detection: the faces are those of `shapes` with a line across each gap
/// [`find_gaps`] finds up to `max_gap`, so paint stops at the gaps, and the edges are those of
/// `shapes` alone (the lines add none). Also returns the gaps. If the closed-contour search
/// exceeds its work budget, only loose-end gaps are used, and if the loose-end search exceeds its
/// own, only closed-contour gaps.
pub fn live_paint_with_gaps(shapes: &[Shape], max_gap: f64) -> (Vec<Region>, Vec<Shape>, Vec<[Point; 2]>) {
    let (faces, edges, gaps) = faces_and_edges_with_gaps(shapes, max_gap);
    (faces.unwrap_or_default(), edges.unwrap_or_default(), gaps)
}

/// [`live_paint_with_gaps`], or [`TooManyPieces`] when the sweep cuts the paths, or the paths with
/// the lines across their gaps, into more than [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces, or either
/// set of paths exceeds the sweep's work budget. This also returns [`TooManyPieces`] if the
/// closed-contour or the loose-end gap search exceeds its work budget, before building any faces
/// or edges.
pub fn try_live_paint_with_gaps(shapes: &[Shape], max_gap: f64) -> Result<WithGaps, TooManyPieces> {
    let gaps = try_find_gaps(shapes, max_gap)?;
    let Some(closed) = with_gap_lines(shapes, &gaps) else {
        let (faces, edges) = try_live_paint(shapes)?;
        return Ok((faces, edges, gaps));
    };
    let (faces, _) = try_live_paint(&closed)?;
    let (_, edges) = try_live_paint(shapes)?;
    Ok((faces, edges, gaps))
}

/// The faces and the edges of [`live_paint_with_gaps`], each built on its own, and the gaps.
fn faces_and_edges_with_gaps(shapes: &[Shape], max_gap: f64) -> CappedWithGaps {
    let gaps = find_gaps(shapes, max_gap);
    let Some(closed) = with_gap_lines(shapes, &gaps) else {
        return match try_live_paint(shapes) {
            Ok((faces, edges)) => (Ok(faces), Ok(edges), gaps),
            Err(e) => (Err(e), Err(e), gaps),
        };
    };
    let faces = try_live_paint(&closed).map(|(faces, _)| faces);
    let edges = try_live_paint(shapes).map(|(_, edges)| edges);
    (faces, edges, gaps)
}

/// `shapes` with a line across each of `gaps`, or `None` when there are none.
fn with_gap_lines(shapes: &[Shape], gaps: &[[Point; 2]]) -> Option<Vec<Shape>> {
    if gaps.is_empty() {
        return None;
    }
    let mut closed = shapes.to_vec();
    let lines = PathData::new(gaps.iter().map(|g| SubPath::polyline(g, false)).collect());
    closed.push(Shape::new(lines, FillRule::NonZero, u64::MAX));
    Some(closed)
}

/// How many times longer than a gap the way between its two ends along the paths must be for it to
/// count: a loose end that crosses a path just before it (an overshoot), or a path that curls back
/// close to its own end (a hook), leaves no gap there.
const GAP_DETOUR: f64 = 8.0;

/// How exactly [`find_gaps`] measures lengths along the paths.
const GAP_ARC_ACCURACY: f64 = 1e-4;

/// How many points along a loose end's own segment [`find_gaps`] tries.
const GAP_SAMPLES: u32 = 64;

/// A place on a subpath for [`find_gaps`]: a segment and a parameter on it.
type Place = (usize, f64);

/// A place with the lengths of its segment before and after it ([`Track::mark`]).
type Mark = (Place, f64, f64);

/// The order of places along a subpath.
fn place_order(a: &Place, b: &Place) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
}

/// A place where an open subpath passes a point ([`contacts`]), and the lengths of its [`Mark`]
/// from the first time a way from it is measured.
struct Contact {
    place: Place,
    lengths: std::cell::OnceCell<(f64, f64)>,
}

impl Contact {
    fn new(place: Place) -> Self {
        Self { place, lengths: std::cell::OnceCell::new() }
    }

    /// The [`Track::mark`] of this place on `track`, the subpath it is on.
    fn mark(&self, track: &Track) -> Mark {
        let &(before, after) = self.lengths.get_or_init(|| {
            let (_, before, after) = track.mark(self.place);
            (before, after)
        });
        (self.place, before, after)
    }

    /// The order of contacts along a subpath.
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        place_order(&self.place, &other.place)
    }
}

#[cfg(test)]
thread_local! {
    /// How many places [`Track::mark`] has measured on this thread.
    static MARKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One subpath's segments for [`find_gaps`], with the length of each.
struct Track {
    segs: Vec<PathSeg>,
    /// The lengths of the segments as a sum tree: segment `k`'s at `n + k` for `n` segments, and
    /// at each `i` from 1 to `n - 1` the sum of those at `2i` and `2i + 1`.
    sums: Vec<f64>,
    closed: bool,
    bounds: kurbo::Rect,
}

impl Track {
    fn new(sp: &SubPath) -> Option<Self> {
        if sp.anchors.len() < 2 || !sp.anchors.iter().all(|a| a.p.is_finite() && a.h_in.is_finite() && a.h_out.is_finite()) {
            return None;
        }
        let mut bp = BezPath::new();
        sp.to_bezpath_into(&mut bp);
        let segs: Vec<PathSeg> = bp.segments().collect();
        let n = segs.len();
        let mut sums = vec![0.0; n];
        sums.extend(segs.iter().map(|s| s.arclen(GAP_ARC_ACCURACY)));
        for i in (1..n).rev() {
            let sum = sums.get(2 * i).copied().unwrap_or(0.0) + sums.get(2 * i + 1).copied().unwrap_or(0.0);
            if let Some(at) = sums.get_mut(i) {
                *at = sum;
            }
        }
        (!segs.is_empty()).then(|| Self { bounds: bp.bounding_box(), segs, sums, closed: sp.closed })
    }

    /// The length of segment `k`.
    fn seg_len(&self, k: usize) -> f64 {
        self.sums.get(self.segs.len() + k).copied().unwrap_or(0.0)
    }

    /// The summed length of segments `k0..k1`, added from sums of runs of segments that lie within
    /// that range, so a short range keeps the precision of its own lengths however far along the
    /// subpath it is.
    fn lengths(&self, k0: usize, k1: usize) -> f64 {
        let n = self.segs.len();
        let (mut l, mut r, mut sum) = (k0.min(n) + n, k1.min(n) + n, 0.0);
        while l < r {
            if l % 2 == 1 {
                sum += self.sums.get(l).copied().unwrap_or(0.0);
                l += 1;
            }
            if r % 2 == 1 {
                r -= 1;
                sum += self.sums.get(r).copied().unwrap_or(0.0);
            }
            l /= 2;
            r /= 2;
        }
        sum
    }

    /// The length of segment `k` from parameter `t0` to `t1`.
    fn part(&self, k: usize, t0: f64, t1: f64) -> f64 {
        match self.segs.get(k) {
            Some(_) if t0 <= 0.0 && t1 >= 1.0 => self.seg_len(k),
            Some(s) if t0 < t1 => s.subsegment(t0..t1).arclen(GAP_ARC_ACCURACY),
            _ => 0.0,
        }
    }

    /// The place `p` with the lengths of its segment before and after it.
    fn mark(&self, p: Place) -> Mark {
        #[cfg(test)]
        MARKS.set(MARKS.get() + 1);
        (p, self.part(p.0, 0.0, p.1), self.part(p.0, p.1, 1.0))
    }

    /// The length along the subpath between two places on it (the shorter way round a closed one),
    /// from the lengths of the segments between ([`Self::lengths`]), or infinity when that is more
    /// than `limit`. Costs a unit of `left`.
    fn along(&self, a: Mark, b: Mark, limit: f64, left: &mut usize) -> Result<f64, TooManyPieces> {
        gap_work(left, 1)?;
        let (lo, hi) = if place_order(&a.0, &b.0).is_le() { (a, b) } else { (b, a) };
        let (k0, k1) = (lo.0.0, hi.0.0);
        // On one segment, the way is the difference of the lengths before each place on it.
        let mut way = if k0 == k1 { (hi.1 - lo.1).abs() } else { lo.2 + self.lengths(k0 + 1, k1) + hi.1 };
        if self.closed {
            // The other way round: from `hi` to the end, then from the start to `lo`.
            way = way.min(hi.2 + self.lengths(k1 + 1, self.segs.len()) + self.lengths(0, k0) + lo.1);
        }
        Ok(if way > limit { f64::INFINITY } else { way })
    }
}

/// Do two boxes (lines' boxes included, which have no area) touch or overlap?
pub(super) fn boxes_meet(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// Calls `found` with each place where track `o`, within `reach` along it of `from`, crosses the
/// segments `near` of track `q`: the place on `o`, the place on `q` and `left`. The crossings are
/// not listed here, so a caller that keeps something for each holds no second list of them. The
/// segments tried are those that start or end within `reach` of `from`, found by summing the
/// lengths of the segments between. `eps` is the distance within which two points count as one.
/// Each segment of `o` tried costs one unit of `left`, and each chord of it one unit for each
/// segment of `near`.
fn crossings(
    o: &Track,
    from: Place,
    (reach, eps): (f64, f64),
    q: &Track,
    near: impl Iterator<Item = usize>,
    left: &mut usize,
    mut found: impl FnMut(Place, Place, &mut usize) -> Result<(), TooManyPieces>,
) -> Result<(), TooManyPieces> {
    let near: Vec<(usize, &PathSeg)> = near.filter_map(|j| Some((j, q.segs.get(j)?))).collect();
    // `first` is the first segment that ends within reach, `last` the last that starts within it;
    // each segment is charged as the range takes it in.
    gap_work(left, 1)?;
    let (mut first, mut way) = (from.0, o.part(from.0, 0.0, from.1));
    while first > 0 && way <= reach {
        gap_work(left, 1)?;
        first -= 1;
        way += o.seg_len(first);
    }
    let (mut last, mut way) = (from.0, o.part(from.0, from.1, 1.0));
    while last + 1 < o.segs.len() && way <= reach {
        gap_work(left, 1)?;
        last += 1;
        way += o.seg_len(last);
    }
    for (k, s) in o.segs.iter().enumerate().take(last + 1).skip(first) {
        if !boxes_meet(s.bounding_box(), q.bounds) {
            continue;
        }
        // A curve is tried as 16 chords.
        let n = if matches!(s, PathSeg::Line(_)) { 1 } else { 16 };
        let mut prev = s.start();
        for i in 1..=n {
            let (t0, t1) = (f64::from(i - 1) / f64::from(n), f64::from(i) / f64::from(n));
            let p = s.eval(t1);
            let chord = kurbo::Line::new(prev, p);
            let cb = chord.bounding_box();
            gap_work(left, near.len())?;
            for &(j, qs) in &near {
                if !boxes_meet(qs.bounding_box(), cb) {
                    continue;
                }
                // kurbo also reports crossings just past the ends of either piece: one counts, at
                // the end, only when that end lies within `eps` of where it reports the crossing.
                for x in qs.intersect_line(chord) {
                    let (st, lt) = (x.segment_t.clamp(0.0, 1.0), x.line_t.clamp(0.0, 1.0));
                    if !(st.is_finite() && lt.is_finite()) || ((st, lt) != (x.segment_t, x.line_t) && qs.eval(st).distance(chord.eval(lt)) > eps) {
                        continue;
                    }
                    found((k, t0 + lt * (t1 - t0)), (j, st), left)?;
                }
            }
            prev = p;
        }
    }
    Ok(())
}

/// Most pieces about a cell long that [`SegGrid`] cuts a segment into at first; a longer segment
/// is listed in the cells of a coarser level of the grid.
const GAP_GRID_PIECES: f64 = 1024.0;

/// The farthest cell from the grid's origin, on each axis, that [`SegGrid`] numbers a point in.
const GAP_GRID_LIMIT: f64 = 1_048_576.0;

/// Most cell listings [`SegGrid`] holds, or four for each segment where that is more.
const GAP_GRID_ENTRIES: usize = 1 << 20;

/// How many cell listings the gap searches read for a unit of work. A line crosses fewer cells than
/// this of the widest square [`gap_from`] looks at, about 20 cells wide, so reading a line within
/// range costs no more than the unit for finding it. A search reads at most this many times its
/// work budget.
const GAP_GRID_READS: usize = 64;

/// A listing of [`SegGrid`]: (level, column, row) of a cell, and (track, segment) of a segment it
/// holds.
type Listing = ((usize, i64, i64), (usize, usize));

/// A segment as [`SegGrid::new`] lists it: (track, segment), the segment, and its bounds widened
/// by [`rounding`].
type GridSeg<'a> = ((usize, usize), &'a PathSeg, kurbo::Rect);

/// How far rounding can move a point computed on the segment `s` with bounds `b`, on each axis. A
/// curve takes 16 float steps at the largest coordinate of `b` on both axes. A line computes each
/// coordinate from its ends' coordinates on that axis alone, so it takes 16 float steps at the
/// largest of those, and none on an axis where its ends have the same coordinate.
fn rounding(s: &PathSeg, b: kurbo::Rect) -> kurbo::Vec2 {
    let steps = |v: f64| 16.0 * f64::EPSILON * v;
    match s {
        PathSeg::Line(l) => {
            let axis = |a: f64, z: f64| if a == z { 0.0 } else { steps(a.abs().max(z.abs())) };
            kurbo::Vec2::new(axis(l.p0.x, l.p1.x), axis(l.p0.y, l.p1.y))
        }
        _ => {
            let m = steps(b.x0.abs().max(b.x1.abs()).max(b.y0.abs()).max(b.y1.abs()));
            kurbo::Vec2::new(m, m)
        }
    }
}

/// The segments of [`find_gaps`]' tracks by the cells of square grids that they cross. Level `l`
/// of the grid has cells `2^l` times as wide as level 0's. Each segment is listed in the finest
/// level where it is at most a set number of that level's cells long, under the cells of its
/// pieces about a cell long ([`segment_footprint`]), each widened by [`rounding`].
struct SegGrid {
    origin: Point,
    cell: f64,
    /// Every listing, in order.
    listings: Vec<Listing>,
    /// Where the listings of each level start in `listings`, then their number.
    levels: Vec<usize>,
    /// The bounds of each segment of each track, widened by [`rounding`].
    bounds: Vec<Vec<kurbo::Rect>>,
    /// Segments whose widened bounds are not finite, or that would take the grid past its cap,
    /// near every point.
    wide: Vec<(usize, usize)>,
}

impl SegGrid {
    /// The grid of the segments of `tracks` with level-0 cells `cell` wide, counted from `origin`,
    /// holding at most `entries` cell listings, or four for each segment where that is more. Each
    /// segment is listed in the finest level where its bounds are at most [`GAP_GRID_PIECES`] cells
    /// wide and high; while that takes more listings than allowed, the number of cells allowed is
    /// divided by 4, down to 1/4. A segment no wider or higher than a quarter of a cell lies within
    /// at most two cells on each axis, rounding included, so at 1/4 the listings fit unless the
    /// widths of coarser levels overflow.
    fn new(tracks: &[Track], origin: Point, cell: f64, entries: usize) -> Self {
        let mut grid = Self { origin, cell, listings: vec![], levels: vec![0], bounds: vec![], wide: vec![] };
        let mut segs: Vec<GridSeg> = vec![];
        for (j, t) in tracks.iter().enumerate() {
            let widened = |s: &PathSeg| {
                let b = s.bounding_box();
                let m = rounding(s, b);
                b.inflate(m.x, m.y)
            };
            let bounds: Vec<kurbo::Rect> = t.segs.iter().map(widened).collect();
            for (k, (s, &b)) in t.segs.iter().zip(&bounds).enumerate() {
                if [b.x0, b.y0, b.x1, b.y1, b.width(), b.height()].iter().all(|v| v.is_finite()) {
                    segs.push(((j, k), s, b));
                } else {
                    grid.wide.push((j, k));
                }
            }
            grid.bounds.push(bounds);
        }
        let cap = entries.max(segs.len().saturating_mul(4));
        // Each try counts the listings without storing any, and stops counting past the cap.
        let mut most = GAP_GRID_PIECES;
        while most > 0.25 && grid.count(&segs, most, cap) > cap {
            most /= 4.0;
        }
        for &(at, s, b) in &segs {
            let level = grid.level(b, most);
            // Where the coarsest level is not wide enough, a segment that would take the grid past
            // the cap is near every point instead.
            let Some(cells) = grid.cells_under(s, b, level, cap.saturating_sub(grid.listings.len())) else {
                grid.wide.push(at);
                continue;
            };
            grid.listings.extend(cells.into_iter().map(|(x, y)| ((level, x, y), at)));
        }
        grid.listings.sort_unstable();
        let top = grid.listings.last().map_or(0, |l| l.0.0 + 1);
        grid.levels = (0..=top).map(|level| grid.listings.partition_point(|l| l.0.0 < level)).collect();
        grid
    }

    /// How many cell listings `segs` take when each is listed at [`Self::level`] for `most`, or a
    /// number past `cap` once the count passes it.
    fn count(&self, segs: &[GridSeg], most: f64, cap: usize) -> usize {
        let mut n = 0usize;
        for &(_, s, b) in segs {
            match self.cells_under(s, b, self.level(b, most), cap - n) {
                Some(cells) => n += cells.len(),
                None => return cap.saturating_add(1),
            }
        }
        n
    }

    /// The finest level where the bounds `b` are at most `most` cells wide and high.
    fn level(&self, b: kurbo::Rect, most: f64) -> usize {
        let size = b.width().max(b.height());
        let mut level = 0;
        // A size that is not a number goes to the coarsest level.
        while (size.is_nan() || size > most * self.width(level)) && self.width(level + 1).is_finite() {
            level += 1;
        }
        level
    }

    /// The cells of `level` that the pieces of the segment `s`, with bounds `b` widened by
    /// [`rounding`], cover, each once. Each piece is widened by the same amounts and kept within
    /// `b`. When a piece's bounds are not finite, or a cell is no wider than twice the larger
    /// amount, the segment takes the cells of `b` alone. `None` when the pieces would list more than
    /// `limit` cells, counted before any is listed.
    fn cells_under(&self, s: &PathSeg, b: kurbo::Rect, level: usize, limit: usize) -> Option<Vec<(i64, i64)>> {
        let (w, m) = (self.width(level), rounding(s, b));
        let finite = |r: &kurbo::Rect| [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite());
        let mut pieces = if 2.0 * m.x.max(m.y) >= w { vec![b] } else { segment_footprint(&b, s, w) };
        if pieces.iter().all(finite) {
            for r in &mut pieces {
                *r = r.inflate(m.x, m.y).intersect(b);
            }
        } else {
            pieces = vec![b];
        }
        let mut out = vec![];
        for r in pieces {
            let ((x0, y0), (x1, y1)) = (self.cell_at(Point::new(r.x0, r.y0), level), self.cell_at(Point::new(r.x1, r.y1), level));
            let cells = usize::try_from(x1 - x0 + 1).unwrap_or(0).saturating_mul(usize::try_from(y1 - y0 + 1).unwrap_or(0));
            if out.len().saturating_add(cells) > limit {
                return None;
            }
            out.extend((x0..=x1).flat_map(|x| (y0..=y1).map(move |y| (x, y))));
        }
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    /// The width of a cell of `level`.
    fn width(&self, level: usize) -> f64 {
        self.cell * 2f64.powi(i32::try_from(level).unwrap_or(i32::MAX))
    }

    /// How many cell listings the grid holds.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.listings.len()
    }

    /// The level-0 cell `p` is in, counted from the origin (at most [`GAP_GRID_LIMIT`] cells away on
    /// each axis).
    fn cell_of(&self, p: Point) -> (i64, i64) {
        self.cell_at(p, 0)
    }

    /// The cell of `level` that `p` is in, counted from the origin (at most [`GAP_GRID_LIMIT`] cells
    /// away on each axis).
    fn cell_at(&self, p: Point, level: usize) -> (i64, i64) {
        let w = self.width(level);
        let at = |v: f64, o: f64| ((v - o) / w).floor().clamp(-GAP_GRID_LIMIT, GAP_GRID_LIMIT) as i64;
        (at(p.x, self.origin.x), at(p.y, self.origin.y))
    }

    /// The listings of the cells that `window` meets, a column of cells of one level at a time.
    fn listed_in(&self, window: kurbo::Rect) -> impl Iterator<Item = &[Listing]> {
        self.levels.windows(2).enumerate().filter(|(_, at)| at[0] < at[1]).flat_map(move |(level, at)| {
            let of_level = self.listings.get(at[0]..at[1]).unwrap_or_default();
            let ((x0, y0), (x1, y1)) = (self.cell_at(window.origin(), level), self.cell_at(Point::new(window.x1, window.y1), level));
            (x0..=x1).map(move |x| {
                let start = of_level.partition_point(|l| l.0 < (level, x, y0));
                let end = of_level.partition_point(|l| l.0 <= (level, x, y1));
                of_level.get(start..end).unwrap_or_default()
            })
        })
    }

    /// The bounds of segment `k` of track `j`, widened by [`rounding`].
    fn bounds_of(&self, (j, k): (usize, usize)) -> Option<kurbo::Rect> {
        self.bounds.get(j)?.get(k).copied()
    }

    /// The segments whose widened bounds come within `r` of `p` on both axes: each once, in track
    /// order. Costs a unit of `left` for each of them, or for every [`GAP_GRID_READS`] listings read
    /// where that is more, charged before they are read. A cell can be much wider than `r` and list
    /// many segments farther from `p`, which cost no more than their reading.
    fn near_charged(&self, p: Point, r: f64, left: &mut usize) -> Result<Vec<(usize, usize)>, TooManyPieces> {
        let window = kurbo::Rect::from_points(p, p).inflate(r, r);
        let read = self.listed_in(window).fold(self.wide.len(), |n, run| n.saturating_add(run.len())).div_ceil(GAP_GRID_READS);
        gap_work(left, read)?;
        // The same differences as in the distance from `p` to a line along an axis, so one measured
        // at exactly `r` is within it.
        let far = |b: kurbo::Rect| b.x0 - p.x > r || p.x - b.x1 > r || b.y0 - p.y > r || p.y - b.y1 > r;
        let within = |&at: &(usize, usize)| self.bounds_of(at).is_some_and(|b| !far(b));
        let mut out: Vec<_> = self.wide.iter().copied().filter(within).collect();
        out.extend(self.listed_in(window).flatten().map(|l| l.1).filter(within));
        out.sort_unstable();
        out.dedup();
        gap_work(left, out.len().saturating_sub(read))?;
        Ok(out)
    }
}

/// The point a gap from the loose end `e` of track `own` (at the place `from` on it) closes to: the
/// nearest point of any path within `max_gap` of it, leaving out points the paths already join to
/// `e` along a way less than [`GAP_DETOUR`] times as long as the gap. None when there is no such
/// point, or when `e` lies on a path (it is no loose end). `max_gap` comes with `eps`, the distance
/// within which two points count as one. The segments looked up near `e`
/// ([`SegGrid::near_charged`]), each sample of its own segment, each crossing compared and the work
/// of [`crossings`] and [`Track::along`] cost units of `left`.
fn gap_from(
    tracks: &[Track],
    grid: &SegGrid,
    own: usize,
    (e, from): (Point, Place),
    (max_gap, eps): (f64, f64),
    left: &mut usize,
) -> Result<Option<Point>, TooManyPieces> {
    let Some(o) = tracks.get(own) else { return Ok(None) };
    let reach = GAP_DETOUR * max_gap;
    // Every way below is compared with at most `limit`; a longer one counts as infinite.
    let limit = reach.max(4.0 * eps.max(GAP_ARC_ACCURACY));
    let mut best: Option<(f64, Point)> = None;
    // `around` holds the segments a way of up to `reach` from `e` can cross, by track (grouped
    // once: filtering the whole list again for each track near `e` made clusters of parallel
    // paths cubic), and `crossed` the crossings with each track.
    let mut around: Option<HashMap<usize, Vec<usize>>> = None;
    let mut crossed: HashMap<usize, Vec<(f64, Mark)>> = HashMap::new();
    let from = o.mark(from);
    for (j, k) in grid.near_charged(e, max_gap, left)? {
        let Some(q) = tracks.get(j) else { continue };
        let Some(s) = q.segs.get(k) else { continue };
        let b = s.bounding_box();
        if e.x < b.x0 - max_gap || e.x > b.x1 + max_gap || e.y < b.y0 - max_gap || e.y > b.y1 + max_gap {
            continue;
        }
        let near = nearest_for(s, e, eps);
        let d = near.distance_sq.sqrt();
        if d > max_gap {
            continue;
        }
        if d <= eps && j != own {
            // On another path: the end is joined there.
            return Ok(None);
        }
        // The place `e` is nearest on segment `k`, measured only when a way to it is needed.
        let at = (k, near.t);
        let way = if j == own {
            o.along(from, q.mark(at), limit, left)?
        } else {
            let xs = match crossed.entry(j) {
                std::collections::hash_map::Entry::Occupied(xs) => xs.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    if around.is_none() {
                        let mut by_track: HashMap<usize, Vec<usize>> = HashMap::new();
                        for (t, k) in grid.near_charged(e, reach + max_gap, left)? {
                            by_track.entry(t).or_default().push(k);
                        }
                        around = Some(by_track);
                    }
                    let segs = around.as_ref().and_then(|a| a.get(&j)).map(Vec::as_slice).unwrap_or_default();
                    // Each crossing within `limit` along `o` keeps the way to it, measured once.
                    let mut xs = vec![];
                    crossings(o, from.0, (reach, eps), q, segs.iter().copied(), left, |a, b, left| {
                        let to_x = o.along(from, o.mark(a), limit, left)?;
                        if to_x.is_finite() {
                            xs.push((to_x, q.mark(b)));
                        }
                        Ok(())
                    })?;
                    slot.insert(xs)
                }
            };
            let mut way = f64::INFINITY;
            if !xs.is_empty() {
                let at = q.mark(at);
                for &(to_x, b) in xs.iter() {
                    way = way.min(to_x + q.along(b, at, limit, left)?);
                }
            }
            way
        };
        if d <= eps {
            // On its own path away from the end: the end is joined there.
            if way > 4.0 * eps.max(GAP_ARC_ACCURACY) {
                return Ok(None);
            }
            // The end's own segment: a curve that comes back round can still pass near it.
            for i in 0..=GAP_SAMPLES {
                gap_work(left, 1)?;
                let t = f64::from(i) / f64::from(GAP_SAMPLES);
                let p = s.eval(t);
                let d = p.distance(e);
                if d > eps && d <= max_gap && best.is_none_or(|b| d < b.0) && o.along(from, o.mark((k, t)), limit, left)? > GAP_DETOUR * d {
                    best = Some((d, p));
                }
            }
            continue;
        }
        if way > GAP_DETOUR * d && best.is_none_or(|b| d < b.0) {
            best = Some((d, s.eval(near.t)));
        }
    }
    Ok(best.map(|b| b.1))
}

/// The gaps Live Paint's Gap Detection closes in `shapes`: from each loose end of an open subpath
/// (an end that lies on no path) to the nearest point of any path, its own included, at most
/// `max_gap` away, unless the paths already join the two along a way less than `GAP_DETOUR` times
/// the gap's length. Each gap is a pair of points: the loose end, then where it closes to. A gap
/// between two loose ends that close to each other is listed once. Closed
/// contours are also joined at a near approach found by sampling and refinement
/// of their curves, at most one bridge per pair. For contours that touch, a bridge
/// requires the channel at the approach to widen past `max_gap` in both directions
/// before reaching a touch or an open subpath that already crosses the channel.
/// An open subpath that spans the approach itself also takes the place of a bridge.
/// If the closed-contour search exceeds its work budget, this returns only loose-end
/// gaps, and if the loose-end search exceeds
/// its own, only closed-contour gaps; [`try_find_gaps`] and
/// [`try_live_paint_with_gaps`] report either limit.
pub fn find_gaps(shapes: &[Shape], max_gap: f64) -> Vec<[Point; 2]> {
    find_gaps_with_report(shapes, max_gap).gaps
}

/// The complete results of each gap search that stayed within its work budget.
/// A limited search contributes no gaps, even if it found some before reaching its limit.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct GapSearchReport {
    /// Whether gap detection ran for the requested inputs and distance.
    pub searched: bool,
    /// Bridges from the searches that completed.
    pub gaps: Vec<[Point; 2]>,
    /// The closed-contour search exceeded its work budget.
    pub closed_limited: bool,
    /// The loose-end search exceeded its work budget.
    pub loose_limited: bool,
}

impl GapSearchReport {
    /// Whether either search exceeded its work budget.
    pub fn is_limited(&self) -> bool {
        self.closed_limited || self.loose_limited
    }
}

/// [`find_gaps`] with the outcome of each search, without searching again to discover limits.
pub fn find_gaps_with_report(shapes: &[Shape], max_gap: f64) -> GapSearchReport {
    find_gaps_with_limit(shapes, max_gap, false).unwrap_or_default()
}

/// [`find_gaps`], or [`TooManyPieces`] when the closed-contour search or the loose-end
/// search exceeds its work budget, instead of the other search's gaps alone.
pub fn try_find_gaps(shapes: &[Shape], max_gap: f64) -> Result<Vec<[Point; 2]>, TooManyPieces> {
    find_gaps_with_limit(shapes, max_gap, true).map(|report| report.gaps)
}

fn find_gaps_with_limit(shapes: &[Shape], max_gap: f64, checked: bool) -> Result<GapSearchReport, TooManyPieces> {
    find_gaps_with_work(shapes, max_gap, checked, &mut [CLOSED_GAP_WORK, LOOSE_GAP_WORK], GAP_GRID_ENTRIES)
}

/// [`find_gaps_with_limit`] with the work budgets of the closed-contour search and the loose-end
/// search in `left`, which keeps what each search leaves of its own, and a grid of at most
/// `entries` cell listings.
fn find_gaps_with_work(
    shapes: &[Shape],
    max_gap: f64,
    checked: bool,
    left: &mut [usize; 2],
    entries: usize,
) -> Result<GapSearchReport, TooManyPieces> {
    let mut report = GapSearchReport::default();
    if !(max_gap.is_finite() && max_gap > 0.0) {
        return Ok(report);
    }
    report.searched = true;
    let (tracks, grid, eps) = gap_tracks(shapes, max_gap, entries);
    let [closed_left, loose_left] = left;
    match closed_gaps(&tracks, grid.as_ref(), max_gap, closed_contact(eps), closed_left) {
        Ok(gaps) => report.gaps = gaps,
        Err(e) if checked => return Err(e),
        Err(TooManyPieces) => report.closed_limited = true,
    }
    let Some(grid) = grid else {
        return Ok(report);
    };
    let closed = report.gaps.len();
    match loose_gaps(&tracks, &grid, max_gap, eps, &mut report.gaps, loose_left) {
        Ok(()) => Ok(report),
        Err(e) if checked => Err(e),
        Err(TooManyPieces) => {
            report.gaps.truncate(closed);
            report.loose_limited = true;
            Ok(report)
        }
    }
}

#[test]
fn gap_report_marks_both_limits_and_checked_stops_before_loose_search() {
    let square = |x, key| {
        let points = [Point::new(x, 0.0), Point::new(x + 1.0, 0.0), Point::new(x + 1.0, 1.0), Point::new(x, 1.0)];
        Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, key)
    };
    let open = Shape::new(PathData::single(SubPath::polyline(&[Point::new(4.0, 0.0), Point::new(5.0, 0.0)], false)), FillRule::NonZero, 2);
    let shapes = [square(0.0, 0), square(1.1, 1), open];
    let limited = find_gaps_with_work(&shapes, 0.2, false, &mut [0, 0], GAP_GRID_ENTRIES);
    assert_eq!(limited, Ok(GapSearchReport { searched: true, gaps: vec![], closed_limited: true, loose_limited: true }));
    let mut checked = [0, 8];
    assert_eq!(find_gaps_with_work(&shapes, 0.2, true, &mut checked, GAP_GRID_ENTRIES), Err(TooManyPieces));
    assert_eq!(checked[1], 8);
    assert_eq!(find_gaps_with_report(&shapes, 0.0), GapSearchReport::default());
}

#[test]
fn repeated_closed_segments_can_match_after_a_different_start() {
    let square = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)];
    let mut points: Vec<_> = square.into_iter().cycle().take(80).collect();
    points.extend([Point::new(0.0, 0.0), Point::new(25.0, 25.0)]);
    let copies: Vec<_> = (0..16)
        .map(|key| {
            points.rotate_left(4);
            Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, key)
        })
        .collect();
    let report = find_gaps_with_work(&copies, 3.0, true, &mut [32, 0], GAP_GRID_ENTRIES).unwrap();
    assert!(report.gaps.is_empty());
}

/// The subpaths of `shapes` as [`find_gaps`] searches them, a grid of their segments when any of
/// them is open (holding at most `entries` cell listings), and the distance within which two points
/// count as one, for a loose end. Closed contours count as one within [`closed_contact`] of it.
fn gap_tracks(shapes: &[Shape], max_gap: f64, entries: usize) -> (Vec<Track>, Option<SegGrid>, f64) {
    let tracks: Vec<Track> = shapes.iter().flat_map(|s| &s.path.subpaths).filter_map(Track::new).collect();
    let eps = (max_gap * 1e-4).max(1e-6);
    // The finest grid cells are as wide as the gap, or 1/4096 of the art where that is wider.
    let grid = tracks.iter().any(|t| !t.closed).then(|| {
        let bounds = tracks.iter().map(|t| t.bounds).reduce(|a, b| a.union(b)).unwrap_or_default();
        SegGrid::new(&tracks, bounds.origin(), max_gap.max(bounds.width().max(bounds.height()) / 4096.0), entries)
    });
    (tracks, grid, eps)
}

/// The distance within which two closed contours count as touching, where a loose end counts as
/// joined within `eps`: at least [`gap_contact`] of the finest sweep, as the map joins contours
/// nearer than that. A loose end that near a path still gets a bridge: callers match the ends of
/// paths themselves, and the map does not move the ends of short segments.
fn closed_contact(eps: f64) -> f64 {
    eps.max(gap_contact(1e-6))
}

/// The gap search of [`gap_search_work`] with a grid of at most `entries` cell listings, and the
/// number of cell listings and of levels of that grid and the work of looking up the segments
/// within `max_gap` of `p` in it.
#[cfg(test)]
pub(super) fn gap_grid(shapes: &[Shape], max_gap: f64, entries: usize, p: Point) -> (Result<Vec<[Point; 2]>, TooManyPieces>, [usize; 4]) {
    let mut left = [CLOSED_GAP_WORK, LOOSE_GAP_WORK];
    let gaps = find_gaps_with_work(shapes, max_gap, true, &mut left, entries).map(|report| report.gaps);
    let (_, grid, _) = gap_tracks(shapes, max_gap, entries);
    let Some(grid) = grid else { return (gaps, [0; 4]) };
    let mut near = LOOSE_GAP_WORK;
    let read = grid.near_charged(p, max_gap, &mut near).map_or(usize::MAX, |_| LOOSE_GAP_WORK - near);
    (gaps, [grid.len(), grid.levels.len().saturating_sub(1), LOOSE_GAP_WORK - left[1], read])
}

/// The segments that the grid [`find_gaps`] builds for `max_gap` finds within `r` of `p`.
#[cfg(test)]
pub(super) fn gap_grid_near(shapes: &[Shape], max_gap: f64, p: Point, r: f64) -> Vec<(usize, usize)> {
    let (_, grid, _) = gap_tracks(shapes, max_gap, GAP_GRID_ENTRIES);
    let mut left = LOOSE_GAP_WORK;
    grid.and_then(|g| g.near_charged(p, r, &mut left).ok()).unwrap_or_default()
}

/// Adds the loose-end gaps of `tracks` to `gaps`, which holds the closed-contour gaps. Each
/// subpath and each gap compared with a new one costs a unit of `left`, as does the work of
/// [`gap_from`].
fn loose_gaps(tracks: &[Track], grid: &SegGrid, max_gap: f64, eps: f64, gaps: &mut Vec<[Point; 2]>, left: &mut usize) -> Result<(), TooManyPieces> {
    // `by_end` lists the gaps by the cell of their loose end.
    let mut by_end: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, o) in tracks.iter().enumerate() {
        gap_work(left, 1)?;
        let (Some(first), Some(last)) = (o.segs.first(), o.segs.last()) else { continue };
        // An open subpath that ends where it starts encloses its area already.
        if o.closed || first.start().distance(last.end()) <= eps {
            continue;
        }
        for (e, from) in [(first.start(), (0, 0.0)), (last.end(), (o.segs.len() - 1, 1.0))] {
            let Some(to) = gap_from(tracks, grid, i, (e, from), (max_gap, eps), left)? else { continue };
            let (cx, cy) = grid.cell_of(to);
            let mut listed = false;
            for &g in (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))).filter_map(|c| by_end.get(&c)).flatten() {
                gap_work(left, 1)?;
                if gaps.get(g).is_some_and(|g| g[0].distance(to) <= eps && g[1].distance(e) <= eps) {
                    listed = true;
                    break;
                }
            }
            if !listed {
                by_end.entry(grid.cell_of(e)).or_default().push(gaps.len());
                gaps.push([e, to]);
            }
        }
    }
    Ok(())
}

/// [`try_find_gaps`], with the work the closed-contour search and the loose-end search used.
#[cfg(test)]
pub(super) fn gap_search_work(shapes: &[Shape], max_gap: f64) -> (Result<Vec<[Point; 2]>, TooManyPieces>, [usize; 2]) {
    let mut left = [CLOSED_GAP_WORK, LOOSE_GAP_WORK];
    let gaps = find_gaps_with_work(shapes, max_gap, true, &mut left, GAP_GRID_ENTRIES).map(|report| report.gaps);
    (gaps, [CLOSED_GAP_WORK - left[0], LOOSE_GAP_WORK - left[1]])
}

/// How many places [`contacts`] finds where the open subpaths of `shapes` pass `p`, and the work
/// it charges, with the grid and tolerance [`find_gaps`] uses for `max_gap`.
#[cfg(test)]
pub(super) fn contact_work(shapes: &[Shape], p: Point, max_gap: f64) -> Result<(usize, usize), TooManyPieces> {
    let (tracks, grid, eps) = gap_tracks(shapes, max_gap, GAP_GRID_ENTRIES);
    let Some(grid) = grid else { return Ok((0, 0)) };
    let mut left = CLOSED_GAP_WORK;
    let places = contacts(&tracks, &grid, p, closed_contact(eps), &mut left)?;
    Ok((places.len(), CLOSED_GAP_WORK - left))
}

/// Whether an open subpath of `shapes` spans `gap` ([`spanned`]), how many places the open subpaths
/// pass its two ends at, and how many places are measured to tell, with the grid and tolerance
/// [`find_gaps`] uses for `max_gap`.
#[cfg(test)]
pub(super) fn spanned_marks(shapes: &[Shape], gap: [Point; 2], max_gap: f64) -> Result<(bool, usize, usize), TooManyPieces> {
    let mut places = 0;
    for p in gap {
        places += contact_work(shapes, p, max_gap)?.0;
    }
    let (tracks, grid, eps) = gap_tracks(shapes, max_gap, GAP_GRID_ENTRIES);
    let (before, mut left) = (MARKS.get(), CLOSED_GAP_WORK);
    let spans = spanned(&tracks, grid.as_ref(), gap, closed_contact(eps), &mut left)?;
    Ok((spans, places, MARKS.get() - before))
}

/// The first `most` crossings that [`crossings`] finds between the first two subpaths of `shapes`,
/// at any distance along the first from its start, with points within `eps` counting as one, and
/// the work charged when it stops there.
#[cfg(test)]
pub(super) fn first_crossings(shapes: &[Shape], eps: f64, most: usize) -> (Vec<(Place, Place)>, usize) {
    let (tracks, _, _) = gap_tracks(shapes, 1.0, GAP_GRID_ENTRIES);
    let [o, q, ..] = tracks.as_slice() else { return (vec![], 0) };
    let (mut out, mut left) = (vec![], LOOSE_GAP_WORK);
    // Stopping early is this caller's own error, not a limit reached.
    let _ = crossings(o, (0, 0.0), (f64::INFINITY, eps), q, 0..q.segs.len(), &mut left, |a, b, _| {
        out.push((a, b));
        if out.len() < most { Ok(()) } else { Err(TooManyPieces) }
    });
    (out, LOOSE_GAP_WORK - left)
}

/// Bound both cheap pair visits and the more expensive curve-distance searches.
/// Checked callers report the normal map limit rather than returning half a search.
const CLOSED_GAP_WORK: usize = 1 << 20;

/// Bounds additional work on narrow-bank probes that continue to the full search.
const FAILED_NARROW_BANK_PROBE_WORK: usize = CLOSED_GAP_WORK / 16;

/// The loose-end search's work budget, mostly a unit for each segment found near a loose end.
/// Without it, the ends of thousands of coincident open paths are each compared with every path.
const LOOSE_GAP_WORK: usize = 1 << 24;

fn gap_work(left: &mut usize, amount: usize) -> Result<(), TooManyPieces> {
    *left = left.checked_sub(amount).ok_or(TooManyPieces)?;
    Ok(())
}

/// Conservatively rule out crossings before treating two contours as disjoint.
/// Curve distance refinement alone is not an intersection test: shallow crossings
/// can look like positive gaps. Subdivision keeps true curve bounds, and unresolved
/// contacts within `eps` count as joined. The shared work limit bounds this search.
fn segments_touch(a: PathSeg, b: PathSeg, eps: f64, left: &mut usize) -> Result<bool, TooManyPieces> {
    if let (PathSeg::Line(a), PathSeg::Line(b)) = (a, b) {
        gap_work(left, 1)?;
        let (u, v, offset) = (a.p1 - a.p0, b.p1 - b.p0, b.p0 - a.p0);
        let det = u.cross(v);
        if det != 0.0 && det.is_finite() {
            let (s, t) = (offset.cross(v) / det, offset.cross(u) / det);
            if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
                return Ok(true);
            }
        }
        if det.is_finite() {
            let [p, q] = nearest_of_lines(a, b);
            return Ok(p.distance(q) <= eps);
        }
    }
    let mut pending = vec![(a, b)];
    while let Some((a, b)) = pending.pop() {
        gap_work(left, 1)?;
        let (aa, bb) = (a.bounding_box(), b.bounding_box());
        if !boxes_meet(aa.inflate(eps, eps), bb) {
            continue;
        }
        let (sa, sb) = (aa.width().max(aa.height()), bb.width().max(bb.height()));
        if apart_across(a, b, eps) {
            continue;
        }
        if sa <= eps && sb <= eps {
            return Ok(true);
        }
        if sa >= sb {
            pending.push((a.subsegment(0.0..0.5), b));
            pending.push((a.subsegment(0.5..1.0), b));
        } else {
            pending.push((a, b.subsegment(0.0..0.5)));
            pending.push((a, b.subsegment(0.5..1.0)));
        }
    }
    Ok(false)
}

/// Does a strip along the chord of `a` or of `b` show the two to be more than `distance` apart?
/// Each curve stays within the reach of its control points across the chord. Upright boxes round
/// two curves that run side by side at a slant overlap until they are as small as the space
/// between the curves; the strips are apart as soon as the curves bend less than that.
fn apart_across(a: PathSeg, b: PathSeg, distance: f64) -> bool {
    let points = |s: PathSeg| {
        let c = s.to_cubic();
        [c.p0, c.p1, c.p2, c.p3]
    };
    let (pa, pb) = (points(a), points(b));
    // Offsets from the start of a chord are rounded in proportion to the largest coordinate.
    let rounding = 16.0 * f64::EPSILON * pa.iter().chain(&pb).fold(0.0, |most: f64, p| most.max(p.x.abs()).max(p.y.abs()));
    [(pa, pb), (pb, pa)].into_iter().any(|(s, t)| {
        let chord = s[3] - s[0];
        // `Vec2::hypot` squares the components, which loses digits of a very short chord.
        let length = chord.x.hypot(chord.y);
        if length <= 0.0 || !length.is_finite() {
            return false;
        }
        let along = chord / length;
        let [of_s, of_t] = [s, t].map(|points| points.map(|p| along.cross(p - s[0])));
        if of_s.iter().chain(&of_t).any(|d| !d.is_finite()) {
            return false;
        }
        let reach = |offsets: [f64; 4]| offsets.into_iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| (lo.min(d), hi.max(d)));
        let (s, t) = (reach(of_s), reach(of_t));
        (t.0 - s.1).max(s.0 - t.1) > distance + rounding
    })
}

/// A diagonal that starts 1e12 pt away ends on a short line. Offsets from its far end round by more
/// than the contact distance, which rules out no contact.
#[test]
fn a_far_away_start_does_not_hide_a_contact_of_curves() {
    let d = 2.0_f64.powi(-16);
    let long = kurbo::CubicBez::new((-1e12, -1e12), (-6e11, -6e11), (-3e11, -3e11), (0.0, d));
    let short = kurbo::Line::new((-5.0 * d, -4.0 * d), (11.0 * d, 12.0 * d));
    let (long, short) = (PathSeg::Cubic(long), PathSeg::Line(short));
    assert!(!apart_across(long, short, 1.4e-5));
    assert!(!apart_across(short, long, 1.4e-5));
}

/// A curve on a longer line, at coordinates whose products overflow, and a line that crosses a curve
/// from a point beside it to one whose difference from the start of the curve overflows.
#[test]
fn coordinates_that_overflow_do_not_part_a_curve_from_a_line_that_meets_it() {
    let on = |v: f64| Point::new(v, v);
    let curve = |start: f64, end: f64| PathSeg::Cubic(kurbo::CubicBez::new(on(start), on(start), on(end), on(end)));
    let along = kurbo::Line::new(on(-1e156), on(1e156));
    let through = kurbo::Line::new((-9.765e307, -9.76e307), (1.7e308, 1.65e308));
    for (curve, line) in [(curve(0.0, 1e153), along), (curve(-1e308, -9e307), through)] {
        let line = PathSeg::Line(line);
        assert!(!apart_across(curve, line, 1.0), "{line:?}");
        assert!(!apart_across(line, curve, 1.0), "{line:?}");
    }
}

/// The line supplies the axis beside the round loop. For the two flat curves, only the short
/// chord supplies an axis. Squaring its length rounds enough to overstate the gap.
#[test]
fn a_loop_and_the_line_beside_it_are_as_far_apart_as_the_line_shows() {
    let line = PathSeg::Line(kurbo::Line::new((-1.0, 1.0), (19.0, 21.0)));
    let round = PathSeg::Cubic(kurbo::CubicBez::new((0.0, 0.0), (20.0, 10.0), (10.0, 0.0), (0.0, 0.0)));
    let flat = PathSeg::Cubic(kurbo::CubicBez::new((0.0, 0.9), (1.0, 0.9), (-1.0, 0.9), (0.0, 0.9)));
    let nearly_round = PathSeg::Cubic(kurbo::CubicBez::new((0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (2.6e-162, 0.0)));
    for (first, second, below, above) in [(line, round, 1.4, 1.5), (flat, nearly_round, 0.8, 1.0)] {
        for (a, b) in [(first, second), (second, first)] {
            assert!(apart_across(a, b, below) && !apart_across(a, b, above), "{above}");
        }
    }
}

/// Two nearly flat curves end in corners 0.8 pt apart both ways, 1.13 pt in all. The way from one
/// corner to the other curve is not square to it, so only a reach that joins the corners counts.
#[test]
fn corners_out_of_reach_of_each_other_hold_no_nearest_place() {
    let track = |p: [(f64, f64); 5]| {
        let mut path = BezPath::new();
        path.move_to(p[0]);
        path.curve_to(p[1], p[2], p[3]);
        path.line_to(p[4]);
        path.close_path();
        Track::new(&PathData::from_bezpath(&path).subpaths[0]).unwrap()
    };
    let a = track([(0.0, 0.0), (3.0, -0.1), (7.0, -0.1), (10.0, 0.0), (5.0, -20.0)]);
    let b = track([(10.8, 0.8), (13.8, 0.9), (17.8, 0.9), (20.8, 0.8), (15.8, 20.8)]);
    let pieces = (a.segs[0], b.segs[0], (0, 0.0, 1.0), (0, 0.0, 1.0));
    assert!(!can_stay_nearest((&a, &b), &pieces, 1.0));
    assert!(can_stay_nearest((&a, &b), &pieces, 1.2));
}

/// A curve runs beside a slanted bank at gaps on both sides of the contact tolerance.
#[test]
fn a_curve_beside_a_bank_costs_the_contact_search_little() {
    // The full chord strips overlap, but splitting one cubic lets the strips show the gap.
    let beside = |d: f64| PathSeg::Cubic(kurbo::CubicBez::new((d, -d), (d + 33.0, 33.022 - d), (d + 67.0, 67.022 - d), (d + 100.0, 100.0 - d)));
    let slope = |d: f64| PathSeg::Line(kurbo::Line::new((d, -d), (d + 100.0, 100.0 - d)));
    let bent = PathSeg::Quad(kurbo::QuadBez::new((0.0, 0.0), (49.0, 51.0), (100.0, 100.0)));
    for (bank, open) in [(beside(0.0), beside(0.01)), (slope(0.01), bent), (bent, slope(0.01))] {
        assert_eq!(bank_contacts(bank, open, 0.001, &mut 64), Ok(vec![]));
        assert_eq!(bank_contacts(bank, open, 0.001, &mut 1), Err(TooManyPieces));
    }
    // The pairs stay disjoint but come close enough for the nearest-point search.
    for (bank, open) in [(beside(0.0), beside(0.0005)), (slope(0.0005), bent), (bent, slope(0.0005))] {
        assert_eq!(bank_contacts(bank, open, 0.001, &mut 511), Err(TooManyPieces));
        let contacts = bank_contacts(bank, open, 0.001, &mut 513).unwrap();
        assert_eq!(contacts.len(), 1);
        let [on_bank, on_open] = contacts[0];
        assert!(point_distance(bank, on_bank) < 1e-6 && point_distance(open, on_open) < 1e-6);
    }
}

/// Curves that bend side by side take more pairs to tell apart the nearer they are, up to the limit.
#[test]
fn telling_curves_apart_stops_at_its_limit() {
    let bent = |d: f64| PathSeg::Cubic(kurbo::CubicBez::new((d, -d), (d + 30.0, 40.0 - d), (d + 60.0, 50.0 - d), (d + 100.0, 100.0 - d)));
    let looked: Vec<_> = (1..=400).map(|i| stay_apart(bent(0.0), bent(f64::from(i) * 0.01), 0.001)).collect();
    assert_eq!(looked[0], None);
    assert!(looked.iter().flatten().all(|&n| n <= 32), "{looked:?}");
    assert!(looked.iter().flatten().any(|&n| n > 16), "{looked:?}");
}

/// Far from the origin, the box round a curve can lie farther from a line than the curve does.
#[test]
fn boxes_that_round_do_not_part_a_curve_from_a_line() {
    let (far, ulp) = (2.0_f64.powi(43), 2.0_f64.powi(-9));
    let up = |n: f64| far + n * ulp;
    let curve = PathSeg::Cubic(kurbo::CubicBez::new((0.0, up(1.0)), (30.0, up(-2.0)), (70.0, up(3.0)), (100.0, up(5.0))));
    let line = PathSeg::Line(kurbo::Line::new((-10.0, far), (110.0, far)));
    assert_eq!(stay_apart(curve, line, 0.0012), None);
}

/// Refine a nearby stationary distance. Alternating projections converge very
/// slowly at a shallow gap; a damped Newton step handles that case without an
/// unbounded subdivision. Only finite steps that reduce the distance are kept.
fn refine_approach(a: PathSeg, b: PathSeg, mut s: f64, mut t: f64) -> [Point; 2] {
    use kurbo::ParamCurveDeriv;
    let (a, b) = (a.to_cubic(), b.to_cubic());
    let (da, db) = (a.deriv(), b.deriv());
    let (dda, ddb) = (da.deriv(), db.deriv());
    for _ in 0..8 {
        let delta = a.eval(s) - b.eval(t);
        let (u, v) = (da.eval(s).to_vec2(), db.eval(t).to_vec2());
        let (gs, gt) = (delta.dot(u), -delta.dot(v));
        let aa = u.hypot2() + delta.dot(dda.eval(s).to_vec2());
        let bb = v.hypot2() - delta.dot(ddb.eval(t).to_vec2());
        let ab = -u.dot(v);
        let det = aa * bb - ab * ab;
        if aa <= 0.0 || bb <= 0.0 || det <= 1e-14 * aa * bb {
            break;
        }
        let (ds, dt) = ((ab * gt - bb * gs) / det, (ab * gs - aa * gt) / det);
        if !ds.is_finite() || !dt.is_finite() {
            break;
        }
        let mut step = 1.0;
        let mut advanced = false;
        for _ in 0..8 {
            let next = ((s + step * ds).clamp(0.0, 1.0), (t + step * dt).clamp(0.0, 1.0));
            if a.eval(next.0).distance_squared(b.eval(next.1)) < delta.hypot2() {
                (s, t) = next;
                advanced = true;
                break;
            }
            step *= 0.5;
        }
        if !advanced {
            break;
        }
    }
    [a.eval(s), b.eval(t)]
}

/// Find a near approach with bounded sampling and nearest-point refinement from
/// both curves. All reported distances are measured on the actual curves; the
/// sampling may miss an approach but cannot bridge farther than the threshold.
/// A fixed amount of refinement avoids an unbounded curve-pair minimization at
/// nearly coincident curves, which is especially costly for tangent circles.
fn nearest_pair(a: PathSeg, b: PathSeg) -> (f64, [Point; 2]) {
    use kurbo::ParamCurveNearest;
    let mut best = (f64::INFINITY, [a.start(), b.start()]);
    for reverse in [false, true] {
        let (first, second) = if reverse { (b, a) } else { (a, b) };
        for i in 0..=8 {
            let mut p = first.eval(f64::from(i) / 8.0);
            let mut q = second.eval(second.nearest(p, 1e-9).t);
            for _ in 0..16 {
                let previous = [p, q];
                p = first.eval(first.nearest(q, 1e-9).t);
                q = second.eval(second.nearest(p, 1e-9).t);
                let distance = p.distance(q);
                if distance < best.0 {
                    best = (distance, if reverse { [q, p] } else { [p, q] });
                }
                if p.distance_squared(previous[0]) + q.distance_squared(previous[1]) < 1e-18 {
                    break;
                }
            }
            let pair = refine_approach(first, second, first.nearest(p, 1e-9).t, second.nearest(q, 1e-9).t);
            let distance = pair[0].distance(pair[1]);
            if distance < best.0 {
                best = (distance, if reverse { [pair[1], pair[0]] } else { pair });
            }
        }
    }
    best
}

/// Part of a contour for [`closed_gaps`]: a segment and the range of its parameter.
type Span = (usize, f64, f64);

/// What [`near_approach`] finds between two pieces of segments.
enum Near {
    /// They touch.
    Touch,
    /// They come within the gap: the distance and the two nearest points.
    Gap(f64, [Point; 2]),
    /// They stay farther apart than the gap.
    Far,
}

/// How near two pieces of segments that do not cross come, as [`nearest_pair`] measures it (512
/// units of `left`, or the few that [`stay_apart`] takes to rule it out), or exactly for two lines when
/// `exact_lines` is set (1 unit).
fn near_approach(s: PathSeg, t: PathSeg, (max_gap, eps): (f64, f64), exact_lines: bool, left: &mut usize) -> Result<Near, TooManyPieces> {
    let (reported, pair) = if let (true, PathSeg::Line(a), PathSeg::Line(b)) = (exact_lines, s, t) {
        gap_work(left, 1)?;
        let pair = nearest_of_lines(a, b);
        (pair[0].distance(pair[1]), pair)
    } else {
        if let Some(work) = stay_apart(s, t, max_gap) {
            gap_work(left, work)?;
            return Ok(Near::Far);
        }
        gap_work(left, 512)?;
        nearest_pair(s, t)
    };
    let distance = pair[0].distance(pair[1]);
    Ok(if reported <= eps || distance <= eps {
        Near::Touch
    } else if distance <= max_gap {
        Near::Gap(distance, pair)
    } else {
        Near::Far
    })
}

/// How many pairs of pieces it takes to show `s` and `t` to be farther apart than `max_gap`, by the
/// boxes round each pair or by strips along it ([`apart_across`]). The first pair is `s` and `t`
/// whole, and the others are halves. `None` when it would take more than 32.
fn stay_apart(s: PathSeg, t: PathSeg, max_gap: f64) -> Option<usize> {
    let [a, b] = [s, t].map(|s| s.bounding_box());
    // The boxes are rounded in proportion to the largest coordinate.
    let rounding = 16.0 * f64::EPSILON * [a.x0, a.y0, a.x1, a.y1, b.x0, b.y0, b.x1, b.y1].into_iter().map(f64::abs).fold(0.0, f64::max);
    let mut pending = vec![(s, t)];
    let mut looked = 0;
    while let Some((s, t)) = pending.pop() {
        looked += 1;
        let (a, b) = (s.bounding_box(), t.bounding_box());
        let across = kurbo::Vec2::new((a.x0 - b.x1).max(b.x0 - a.x1).max(0.0), (a.y0 - b.y1).max(b.y0 - a.y1).max(0.0));
        if across.hypot() > max_gap + rounding || apart_across(s, t, max_gap) {
            continue;
        }
        if looked + pending.len() + 2 > 32 {
            return None;
        }
        if a.width().max(a.height()) >= b.width().max(b.height()) {
            pending.extend([(s.subsegment(0.0..0.5), t), (s.subsegment(0.5..1.0), t)]);
        } else {
            pending.extend([(s, t.subsegment(0.0..0.5)), (s, t.subsegment(0.5..1.0))]);
        }
    }
    Some(looked)
}

/// Can the nearest points of two pieces of the closed contours `a` and `b`, which touch each other,
/// be a place where [`stays_nearest`] holds? The way across is square to both contours there, so
/// the pieces run parallel somewhere and lie side by side, or one of them ends in a corner of its
/// contour within `max_gap` of a corner of the other, or of a place the way across is square to.
/// Halves of a piece that can't hold such a place can't either.
fn can_stay_nearest((a, b): (&Track, &Track), &(s, t, sa, sb): &Apart, max_gap: f64) -> bool {
    // As wide as the angles that `ends_in_corner` takes for smooth, on both contours.
    let slack = 4.0 * SMOOTH_ANGLE;
    let (along_s, along_t) = (Turning::of(&s), Turning::of(&t));
    let square = Turning::across(s.bounding_box(), t.bounding_box());
    if can_be_parallel(along_s, along_t, slack) && can_be_parallel(square, along_s, slack) && can_be_parallel(square, along_t, slack) {
        return true;
    }
    let corners = |o: &Track, piece: PathSeg, (k, from, to): Span, other: PathSeg| {
        let near = other.bounding_box().inflate(max_gap, max_gap);
        [(from, piece.start()), (to, piece.end())]
            .map(|(at, p)| Some(p).filter(|&p| boxes_meet(near, kurbo::Rect::from_points(p, p)) && ends_in_corner(o, k, at)))
    };
    let (of_s, of_t) = (corners(a, s, sa, t), corners(b, t, sb, s));
    if of_s.iter().flatten().any(|p| of_t.iter().flatten().any(|q| p.distance(*q) <= max_gap)) {
        return true;
    }
    // The way from a corner to a point that is no corner is square to the piece there.
    let square_from = |p: Point, along: Option<Turning>, other: PathSeg| {
        can_be_parallel(Turning::across(kurbo::Rect::from_points(p, p), other.bounding_box()), along, slack)
    };
    of_s.into_iter().flatten().any(|p| square_from(p, along_t, t)) || of_t.into_iter().flatten().any(|q| square_from(q, along_s, s))
}

/// The widest angle, in radians, between two segments that join smoothly.
const SMOOTH_ANGLE: f64 = 1e-3;

/// Does closed contour `o` turn at parameter `t` of its segment `k`: at a joint of two segments, or
/// where the segment has no direction of its own?
fn ends_in_corner(o: &Track, k: usize, t: f64) -> bool {
    use kurbo::ParamCurveDeriv;
    let n = o.segs.len();
    let Some(s) = o.segs.get(k) else { return false };
    if t > 0.0 && t < 1.0 {
        let c = s.to_cubic();
        let handles = (c.p1 - c.p0).hypot() + (c.p2 - c.p1).hypot() + (c.p3 - c.p2).hypot();
        return c.deriv().eval(t).to_vec2().hypot() <= 1e-6 * handles;
    }
    let (before, after) = if t <= 0.0 { (o.segs.get((k + n - 1) % n), Some(s)) } else { (Some(s), o.segs.get((k + 1) % n)) };
    // The way in or out of the joint, past handles that lie on it.
    let way = |s: &PathSeg, out: bool| {
        let c = s.to_cubic();
        let ways = if out { [c.p1 - c.p0, c.p2 - c.p0, c.p3 - c.p0] } else { [c.p3 - c.p2, c.p3 - c.p1, c.p3 - c.p0] };
        ways.into_iter().find(|v| v.hypot() > 1e-9 * (c.p3 - c.p0).hypot())
    };
    let (Some(u), Some(v)) = (before.and_then(|s| way(s, false)), after.and_then(|s| way(s, true))) else { return true };
    u.cross(v).abs().atan2(u.dot(v)) > SMOOTH_ANGLE
}

/// The nearest points of two lines that do not cross: an end of one and its nearest point on the
/// other, the first of `a`'s start, `a`'s end, `b`'s start and `b`'s end where several are as near,
/// as for two parallel lines.
fn nearest_of_lines(a: kurbo::Line, b: kurbo::Line) -> [Point; 2] {
    use kurbo::ParamCurveNearest;
    let on = |l: kurbo::Line, p: Point| l.eval(l.nearest(p, 1e-12).t);
    let pairs = [[a.p0, on(b, a.p0)], [a.p1, on(b, a.p1)], [on(a, b.p0), b.p0], [on(a, b.p1), b.p1]];
    let mut best = pairs[0];
    for pair in pairs {
        if pair[0].distance(pair[1]) < best[0].distance(best[1]) {
            best = pair;
        }
    }
    best
}

/// The maximum number of halvings of two touching segments when separating the touch from the
/// pieces that do not touch.
const TOUCH_DEPTH: u32 = 6;

/// The maximum number of halvings of a pair of pieces, not both lines, whose nearest approach was
/// rejected, when looking for another approach of the same pieces. Each halving measures up to
/// four pairs again.
const RETRY_DEPTH: u32 = 3;

/// One temporary bridge at a near approach of each pair of closed contours. Disjoint
/// contours are bridged at their nearest approach unless an open subpath spans it.
/// For contours that touch, the search considers local minima in distance order and
/// takes the first unspanned approach whose channel widens on both sides of the gap.
/// The work budget bounds both the subdivision and the channel walks.
fn closed_gaps(tracks: &[Track], grid: Option<&SegGrid>, max_gap: f64, eps: f64, left: &mut usize) -> Result<Vec<[Point; 2]>, TooManyPieces> {
    let mut closed: Vec<_> = tracks.iter().filter(|t| t.closed).collect();
    closed.sort_by(|a, b| a.bounds.x0.total_cmp(&b.bounds.x0));
    let contour_ids = closed_contour_ids(&closed);
    let mut contour_run_ends = vec![closed.len(); closed.len()];
    for i in (1..closed.len()).rev() {
        contour_run_ends[i - 1] = if contour_ids[i - 1] == contour_ids[i] { contour_run_ends[i] } else { i };
    }
    let mut segment_boxes = vec![None; closed.len()];
    let search = ChannelSearch { tracks, grid, limits: (max_gap, eps) };
    let mut failed_probe_left = FAILED_NARROW_BANK_PROBE_WORK;
    let mut gaps = vec![];
    for (i, a) in closed.iter().enumerate() {
        let mut next = i + 1;
        while let Some(b) = closed.get(next) {
            if b.bounds.x0 > a.bounds.x1 + max_gap {
                break;
            }
            let j = next;
            next += 1;
            if contour_ids[i] == contour_ids[j] {
                next = contour_run_ends[j];
                continue;
            }
            gap_work(left, 1)?;
            if !boxes_meet(a.bounds.inflate(max_gap, max_gap), b.bounds) {
                continue;
            }
            let count = a.segs.len();
            if count == b.segs.len() && count <= failed_probe_left && count <= *left {
                if touching_banks_stay_narrow(&a.segs, &b.segs, max_gap - eps) {
                    gap_work(left, count)?;
                    continue;
                }
                failed_probe_left -= count;
            }
            let (earlier, later) = segment_boxes.split_at_mut(j);
            let a_boxes = earlier[i].get_or_insert_with(|| sorted_boxes(a));
            let b_boxes = later[0].get_or_insert_with(|| sorted_boxes(b));
            if let Some(pair) = pair_gap((a, a_boxes), (b, b_boxes), &search, left)? {
                gaps.push(pair);
            }
        }
    }
    Ok(gaps)
}

/// Gives closed contours with the same cyclic segment sequence the same ID.
fn closed_contour_ids(closed: &[&Track]) -> Vec<usize> {
    let mut candidates = std::collections::HashMap::<_, Vec<usize>>::new();
    for (i, track) in closed.iter().enumerate() {
        let bounds = track.bounds;
        let bounds = [bounds.x0, bounds.y0, bounds.x1, bounds.y1].map(coordinate_bits);
        candidates.entry((bounds, track.segs.len())).or_default().push(i);
    }
    let mut segment_orders = std::collections::HashMap::new();
    let mut ids: Vec<_> = (0..closed.len()).collect();
    for group in candidates.values().filter(|group| group.len() > 1) {
        for &i in group {
            let segments = &closed[i].segs;
            let start = canonical_contour_start(segments);
            ids[i] = *segment_orders.entry(SegmentOrder { segments, start }).or_insert(i);
        }
    }
    ids
}

struct SegmentOrder<'a> {
    segments: &'a [PathSeg],
    start: usize,
}

impl SegmentOrder<'_> {
    fn cycle(&self) -> impl Iterator<Item = &PathSeg> {
        self.segments[self.start..].iter().chain(&self.segments[..self.start])
    }
}

impl PartialEq for SegmentOrder<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cycle().eq(other.cycle())
    }
}

// Tracks contain only finite control points.
impl Eq for SegmentOrder<'_> {}

impl Hash for SegmentOrder<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.segments.len().hash(state);
        for segment in self.cycle() {
            segment_key(segment).hash(state);
        }
    }
}

pub(super) fn coordinate_bits(value: f64) -> u64 {
    if value == 0.0 { 0 } else { value.to_bits() }
}

pub(super) fn segment_key(segment: &PathSeg) -> (usize, [u64; 8]) {
    let points: &[Point] = match segment {
        PathSeg::Line(line) => &[line.p0, line.p1],
        PathSeg::Quad(quad) => &[quad.p0, quad.p1, quad.p2],
        PathSeg::Cubic(cubic) => &[cubic.p0, cubic.p1, cubic.p2, cubic.p3],
    };
    let mut coordinates = [0; 8];
    for (xy, point) in coordinates.as_chunks_mut::<2>().0.iter_mut().zip(points) {
        *xy = [coordinate_bits(point.x), coordinate_bits(point.y)];
    }
    (points.len(), coordinates)
}

/// Finds the lexicographically first rotation in linear work.
fn canonical_contour_start(segments: &[PathSeg]) -> usize {
    use std::cmp::Ordering;

    let count = segments.len();
    let (mut a, mut b, mut matched) = (0, 1, 0);
    while a < count && b < count && matched < count {
        let first = segment_key(&segments[(a + matched) % count]);
        let second = segment_key(&segments[(b + matched) % count]);
        match first.cmp(&second) {
            Ordering::Equal => matched += 1,
            Ordering::Less => {
                b += matched + 1;
                if b == a {
                    b += 1;
                }
                matched = 0;
            }
            Ordering::Greater => {
                a += matched + 1;
                if a == b {
                    a += 1;
                }
                matched = 0;
            }
        }
    }
    a.min(b)
}

/// A contour's segments for [`closed_gaps`]: (segment, box) by the left edge of the box, and the
/// width of the widest box.
type SortedBoxes = (Vec<(usize, kurbo::Rect)>, f64);

/// The [`SortedBoxes`] of contour `o`.
fn sorted_boxes(o: &Track) -> SortedBoxes {
    let mut boxes: Vec<_> = o.segs.iter().enumerate().map(|(k, s)| (k, s.bounding_box())).collect();
    boxes.sort_unstable_by(|a, b| a.1.x0.total_cmp(&b.1.x0));
    // Round outward so a box that reaches the window's left edge stays in the search.
    let widest = boxes.iter().map(|(_, bounds)| bounds.width()).fold(0.0, f64::max).next_up();
    (boxes, widest)
}

/// Two nearby pieces of segments and their spans.
type Apart = (PathSeg, PathSeg, Span, Span);

/// Pending approaches ordered by distance, segment indices, and the starts of their spans.
type Approaches = std::collections::BTreeMap<(u64, usize, usize, u64, u64), ([Point; 2], Apart, u32)>;

/// The bridge [`closed_gaps`] puts between closed contours `a` and `b`, if any.
fn pair_gap(
    a_bank @ (a, _): Bank<'_>,
    b_bank @ (b, b_boxes): Bank<'_>,
    search: &ChannelSearch<'_>,
    left: &mut usize,
) -> Result<Option<[Point; 2]>, TooManyPieces> {
    let ChannelSearch { tracks, grid, limits: limits @ (_, eps) } = *search;
    let (mut touch, apart) = touching_pieces((a, b, b_boxes), limits, left)?;
    // Contours whose segments touch measure line pairs exactly, since shared edges give many of
    // them; contours apart measure every pair with `nearest_pair`, which picks their bridge.
    let exact_lines = touch;
    let mut approaches = Approaches::new();
    for pieces in apart {
        gap_work(left, 1)?;
        touch |= queue_approach((a, b), pieces, 0, (limits, exact_lines), &mut approaches, left)?;
    }
    while let Some((_, (pair, pieces, depth))) = approaches.pop_first() {
        gap_work(left, 1)?;
        if !touch {
            return Ok((!spanned(tracks, grid, pair, eps, left)?).then_some(pair));
        }
        let (s, t, sa, sb) = pieces;
        if stays_nearest((a, sa.0, pair[0]), (b, sb.0, pair[1]))
            && stays_nearest((b, sb.0, pair[1]), (a, sa.0, pair[0]))
            && !spanned(tracks, grid, pair, eps, left)?
            && channel_opens(a_bank, b_bank, [sa.0, sb.0], pair, search, left)?
        {
            return Ok(Some(pair));
        }
        if depth < RETRY_DEPTH && !matches!((s, t), (PathSeg::Line(_), PathSeg::Line(_))) {
            retry_approach((a, b), pieces, depth + 1, (limits, exact_lines), &mut approaches, left)?;
        }
    }
    Ok(None)
}

/// A shared segment establishes contact between aligned contours of the same segment count. If
/// corresponding control points stay within the limit, Bézier weights bound the separation along both contours.
fn touching_banks_stay_narrow(a: &[PathSeg], b: &[PathSeg], limit: f64) -> bool {
    let mut shared = false;
    for (&a, &b) in a.iter().zip(b) {
        if a == b {
            shared = true;
            continue;
        }
        let close = |p: Point, q: Point| p.distance(q) <= limit;
        let within_limit = match (a, b) {
            (PathSeg::Line(a), PathSeg::Line(b)) => close(a.p0, b.p0) && close(a.p1, b.p1),
            (PathSeg::Quad(a), PathSeg::Quad(b)) => close(a.p0, b.p0) && close(a.p1, b.p1) && close(a.p2, b.p2),
            (PathSeg::Cubic(a), PathSeg::Cubic(b)) => close(a.p0, b.p0) && close(a.p1, b.p1) && close(a.p2, b.p2) && close(a.p3, b.p3),
            _ => false,
        };
        if !within_limit {
            return false;
        }
    }
    shared
}

/// Measures a pair of pieces of `contours` and queues its gap, or reports that the pieces touch.
/// With `exact_lines`, which is set for contours that touch elsewhere, a pair that
/// [`can_stay_nearest`] rules out is not measured.
fn queue_approach(
    contours: (&Track, &Track),
    pieces @ (s, t, (ks, s0, _), (kt, t0, _)): Apart,
    depth: u32,
    (limits, exact_lines): ((f64, f64), bool),
    approaches: &mut Approaches,
    left: &mut usize,
) -> Result<bool, TooManyPieces> {
    if exact_lines && !matches!((s, t), (PathSeg::Line(_), PathSeg::Line(_))) && !can_stay_nearest(contours, &pieces, limits.0) {
        return Ok(false);
    }
    match near_approach(s, t, limits, exact_lines, left)? {
        Near::Touch => Ok(true),
        Near::Gap(distance, pair) => {
            approaches.insert((distance.to_bits(), ks, kt, s0.to_bits(), t0.to_bits()), (pair, pieces, depth));
            Ok(false)
        }
        Near::Far => Ok(false),
    }
}

/// Queues the approaches of the nearby half pairs of a rejected pair.
fn retry_approach(
    contours: (&Track, &Track),
    (s, t, sa, sb): Apart,
    depth: u32,
    measure @ ((max_gap, _), _): ((f64, f64), bool),
    approaches: &mut Approaches,
    left: &mut usize,
) -> Result<(), TooManyPieces> {
    for (sp, sa) in halve_piece(s, sa) {
        gap_work(left, 1)?;
        let window = sp.bounding_box().inflate(max_gap, max_gap);
        for (tp, sb) in halve_piece(t, sb) {
            gap_work(left, 1)?;
            if boxes_meet(window, tp.bounding_box()) {
                queue_approach(contours, (sp, tp, sa, sb), depth, measure, approaches, left)?;
            }
        }
    }
    Ok(())
}

/// Segments whose boxes can meet the window, using the greatest box width to bound the x search.
fn boxes_in_window((boxes, widest): &SortedBoxes, window: kurbo::Rect) -> &[(usize, kurbo::Rect)] {
    let lo = (window.x0 - *widest).next_down();
    let end = boxes.partition_point(|(_, bounds)| bounds.x0 <= window.x1);
    let start = boxes[..end].partition_point(|(_, bounds)| bounds.x0 < lo);
    &boxes[start..end]
}

/// Reports whether the contours touch and collects nearby pieces that do not touch.
fn touching_pieces(
    (a, b, b_boxes): (&Track, &Track, &SortedBoxes),
    limits @ (max_gap, eps): (f64, f64),
    left: &mut usize,
) -> Result<(bool, Vec<Apart>), TooManyPieces> {
    let mut touch = false;
    let mut apart = vec![];
    for (ks, &s) in a.segs.iter().enumerate() {
        gap_work(left, 1)?;
        let window = s.bounding_box().inflate(max_gap, max_gap);
        for &(kt, bounds) in boxes_in_window(b_boxes, window) {
            gap_work(left, 1)?;
            if !boxes_meet(window, bounds) {
                continue;
            }
            let t = b.segs[kt];
            let pieces = (s, t, (ks, 0.0, 1.0), (kt, 0.0, 1.0));
            if segments_touch(s, t, eps, left)? {
                touch = true;
                touching_pieces_of(pieces, limits, TOUCH_DEPTH, &mut apart, left)?;
            } else {
                apart.push(pieces);
            }
        }
    }
    Ok((touch, apart))
}

/// Subdivides touching pairs to collect nearby pieces that do not touch. Stops at
/// the depth limit or when one piece lies along the other.
fn touching_pieces_of(
    (s, t, sa, sb): Apart,
    limits @ (max_gap, eps): (f64, f64),
    remaining: u32,
    apart: &mut Vec<Apart>,
    left: &mut usize,
) -> Result<(), TooManyPieces> {
    if remaining == 0 {
        return Ok(());
    }
    // Straight pieces can be checked before splitting. For curves, check the halves
    // so three isolated contacts on the original piece do not stop the first split.
    let check_overlap = remaining < TOUCH_DEPTH || matches!((s, t), (PathSeg::Line(_), PathSeg::Line(_)));
    if check_overlap && (lies_along(s, t, eps) || lies_along(t, s, eps)) {
        return Ok(());
    }
    for (sp, sa) in halve_piece(s, sa) {
        gap_work(left, 1)?;
        let window = sp.bounding_box().inflate(max_gap, max_gap);
        for (tp, sb) in halve_piece(t, sb) {
            gap_work(left, 1)?;
            if boxes_meet(window, tp.bounding_box()) {
                let pieces = (sp, tp, sa, sb);
                if segments_touch(sp, tp, eps, left)? {
                    touching_pieces_of(pieces, limits, remaining - 1, apart, left)?;
                } else {
                    apart.push(pieces);
                }
            }
        }
    }
    Ok(())
}

/// Halves a piece and retains the two halves' parameter ranges on the original segment.
fn halve_piece(s: PathSeg, span: Span) -> [(PathSeg, Span); 2] {
    let [first, second] = halve_span(span);
    [(s.subsegment(0.0..0.5), first), (s.subsegment(0.5..1.0), second)]
}

/// Splits a span at the midpoint of its parameter range.
fn halve_span((k, start, end): Span) -> [Span; 2] {
    let mid = start.midpoint(end);
    [(k, start, mid), (k, mid, end)]
}

/// Checks whether both ends and the midpoint of `s` are within `eps` of `t`.
pub(super) fn lies_along(s: PathSeg, t: PathSeg, eps: f64) -> bool {
    [s.start(), s.end(), s.eval(0.5)].into_iter().all(|p| nearest_for(&t, p, eps).distance_sq <= eps * eps)
}

/// Does the distance from closed contour `o` to the other contour stop falling at `p` (on segment
/// `k` of `o`), both ways along `o`? `q` is the nearest point of the other contour, on its segment
/// `j`. A way falls when `o` leaves `p` heading towards `q`, or when a short step along it comes
/// nearer segment `j` or one of its neighbors, which finds shallow slopes. On the slope beside a
/// place where two contours touch, the nearest point of a piece is the end towards the touch, and
/// the way towards the touch falls.
fn stays_nearest((o, k, p): (&Track, usize, Point), (other, j, q): (&Track, usize, Point)) -> bool {
    use kurbo::ParamCurveNearest;
    let n = o.segs.len();
    let Some(s) = o.segs.get(k) else { return false };
    let t = s.nearest(p, 1e-9).t;
    let back = if t > 1e-9 { (*s, t, false) } else { (o.segs[(k + n - 1) % n], 1.0, false) };
    let on = if t < 1.0 - 1e-9 { (*s, t, true) } else { (o.segs[(k + 1) % n], 0.0, true) };
    let away = p - q;
    let distance = away.hypot();
    // Allow for coordinate rounding in the direction of the gap, where it affects distance
    // to first order.
    let scale = (p.x.abs() + q.x.abs()) * (away.x / distance).abs() + (p.y.abs() + q.y.abs()) * (away.y / distance).abs();
    let lower = (distance - 8.0 * f64::EPSILON * (distance + scale)).max(0.0);
    let m = other.segs.len();
    let nearby = [j, (j + m - 1) % m, (j + 1) % m];
    [back, on].into_iter().all(|(s, t, forward)| {
        let Some(dir) = leaving(s, t, forward) else { return true };
        let speed = dir.hypot();
        if dir.dot(away) < -1e-6 * speed * distance {
            return false;
        }
        let step = (distance / speed).min(1e-3);
        let next = if forward { t + step } else { t - step };
        let sample = s.eval(next.clamp(0.0, 1.0));
        nearby.iter().all(|&j| other.segs[j].nearest(sample, 1e-9).distance_sq >= lower * lower)
    })
}

/// The direction segment `s` leaves the point at `t` by, going `forward` or back: its tangent
/// there, or, where that has no length (a handle on its anchor), the way to a point a thousandth
/// of the segment on. None for a segment of no length.
fn leaving(s: PathSeg, t: f64, forward: bool) -> Option<kurbo::Vec2> {
    use kurbo::ParamCurveDeriv;
    let sign = if forward { 1.0 } else { -1.0 };
    let tangent = s.to_cubic().deriv().eval(t).to_vec2() * sign;
    if tangent.hypot() > 1e-12 {
        return Some(tangent);
    }
    let chord = s.eval((t + sign * 1e-3).clamp(0.0, 1.0)) - s.eval(t);
    (chord.hypot() > 0.0).then_some(chord)
}

type Bank<'a> = (&'a Track, &'a SortedBoxes);

struct ChannelSearch<'a> {
    tracks: &'a [Track],
    grid: Option<&'a SegGrid>,
    limits: (f64, f64),
}

/// Checks whether either bank reaches a widening before a closure on each side of the approach.
fn channel_opens(
    a: Bank<'_>,
    b: Bank<'_>,
    [ka, kb]: [usize; 2],
    [p, q]: [Point; 2],
    search: &ChannelSearch<'_>,
    left: &mut usize,
) -> Result<bool, TooManyPieces> {
    use kurbo::ParamCurveNearest;
    let ta = a.0.segs[ka].nearest(p, 1e-9).t;
    let tb = b.0.segs[kb].nearest(q, 1e-9).t;
    let same_order = channel_directions((a.0, ka, ta), (b.0, kb, tb), q - p);
    for forward in [false, true] {
        gap_work(left, 1)?;
        if !walk_channel(a.0, ka, ta, forward, b, search, left)? && !walk_channel(b.0, kb, tb, forward == same_order, a, search, left)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Pairs the two directions on each bank by preferring more positively aligned directions,
/// then stronger alignment. Each pairing uses the tangents or the side of the gap line.
fn channel_directions(a: (&Track, usize, f64), b: (&Track, usize, f64), gap: kurbo::Vec2) -> bool {
    let [ab, af] = [departure(a, false), departure(a, true)];
    let [bb, bf] = [departure(b, false), departure(b, true)];
    let same = [direction_score(ab, bb, gap), direction_score(af, bf, gap)];
    let opposite = [direction_score(ab, bf, gap), direction_score(af, bb, gap)];
    let rank = |[a, b]: [f64; 2]| (u8::from(a > 0.0) + u8::from(b > 0.0), a + b);
    rank(same) >= rank(opposite)
}

/// Scores a pairing by tangent alignment. When both tangents are perpendicular to the gap line,
/// either tangent has zero length, or their dot product is zero, short steps determine alignment.
fn direction_score((a, a_step): (kurbo::Vec2, kurbo::Vec2), (b, b_step): (kurbo::Vec2, kurbo::Vec2), gap: kurbo::Vec2) -> f64 {
    let dot = a.dot(b);
    if dot.abs() > 1e-12 && gap.dot(a).abs().max(gap.dot(b).abs()) > 1e-12 * gap.hypot() {
        return dot;
    }
    let (a_side, b_side) = (gap.cross(a_step), gap.cross(b_step));
    if a_side == 0.0 || b_side == 0.0 {
        0.0
    } else if a_side.is_sign_positive() == b_side.is_sign_positive() {
        1.0
    } else {
        -1.0
    }
}

/// Gets the unit tangent and a short step in one direction, using the neighboring segment
/// when the approach is at the end of the current segment in that direction.
fn departure((bank, k, t): (&Track, usize, f64), forward: bool) -> (kurbo::Vec2, kurbo::Vec2) {
    use kurbo::ParamCurveDeriv;
    let count = bank.segs.len();
    let (k, t) = if forward && t >= 1.0 - 1e-9 {
        ((k + 1) % count, 0.0)
    } else if !forward && t <= 1e-9 {
        ((k + count - 1) % count, 1.0)
    } else {
        (k, t)
    };
    let seg = bank.segs[k];
    let sign = if forward { 1.0 } else { -1.0 };
    let tangent = seg.to_cubic().deriv().eval(t).to_vec2() * sign;
    let length = tangent.hypot();
    let unit = if length > 1e-12 { tangent / length } else { kurbo::Vec2::ZERO };
    let step = seg.eval((t + sign * 1e-3).clamp(0.0, 1.0)) - seg.eval(t);
    (unit, step)
}

/// Visits the directed pieces of one circuit of `a` from the approach.
fn walk_channel(
    a: &Track,
    k: usize,
    t: f64,
    forward: bool,
    other: Bank<'_>,
    search: &ChannelSearch<'_>,
    left: &mut usize,
) -> Result<bool, TooManyPieces> {
    let count = a.segs.len();
    for offset in 0..=count {
        gap_work(left, 1)?;
        let (index, start, end) = if forward {
            ((k + offset) % count, if offset == 0 { t } else { 0.0 }, if offset == count { t } else { 1.0 })
        } else {
            ((k + count - offset) % count, if offset == count { t } else { 0.0 }, if offset == 0 { t } else { 1.0 })
        };
        if start < end {
            let piece = a.segs[index].subsegment(start..end);
            let directed = if forward { piece } else { piece.reverse() };
            if let Some(open) = walk_piece(directed, other, search, left)? {
                return Ok(open);
            }
        }
    }
    Ok(false)
}

/// What a directed piece of a channel shows about the walk.
enum ChannelStep {
    Narrow,
    Open,
    Touch,
    Split,
}

/// Finds the first widening or closure along a directed piece, subdividing in walk order.
fn walk_piece(piece: PathSeg, other: Bank<'_>, search: &ChannelSearch<'_>, left: &mut usize) -> Result<Option<bool>, TooManyPieces> {
    let mut pending = vec![piece];
    while let Some(piece) = pending.pop() {
        gap_work(left, 1)?;
        match channel_step(piece, other, search, left)? {
            ChannelStep::Narrow => {}
            ChannelStep::Open => return Ok(Some(true)),
            ChannelStep::Touch => return Ok(Some(false)),
            ChannelStep::Split => {
                let right = piece.subsegment(0.5..1.0);
                let left_half = piece.subsegment(0.0..0.5);
                if right == piece || left_half == piece {
                    return Err(TooManyPieces);
                }
                pending.push(right);
                pending.push(left_half);
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
#[test]
fn narrow_channel_split_stops_when_the_midpoint_rounds_to_an_endpoint() {
    let x = (1_u64 << 50) as f64;
    let piece = PathSeg::Line(kurbo::Line::new((x, 0.0), (x + 0.25, 0.0)));
    let search = ChannelSearch { tracks: &[], grid: None, limits: (3.0, 1e-6) };
    for (height, expected) in [(2.997, None), (2.999, Some(true))] {
        let bank = SubPath::polyline(
            &[
                Point::new(x - 1.0, height),
                Point::new(x, height),
                Point::new(x, 10.0),
                Point::new(x + 0.25, 10.0),
                Point::new(x + 0.25, height),
                Point::new(x + 1.0, height),
            ],
            false,
        );
        let track = Track::new(&bank).expect("the bank has segments");
        let boxes = sorted_boxes(&track);
        assert_eq!(walk_piece(piece, (&track, &boxes), &search, &mut 100), Ok(expected));
    }
}

/// Checks a piece for widening and closure. The midpoint distance plus the radius bounds
/// distance throughout. The chords and their deviations bound the distance to the opposite
/// segment ([`chord_covers_piece`]). A sample beyond `max_gap` witnesses a widening. Pieces
/// whose samples are narrow but whose bound allows a widening are subdivided. Contacts and
/// open paths across the piece close the channel.
fn channel_step(
    piece: PathSeg,
    other_bank @ (b, boxes): Bank<'_>,
    search: &ChannelSearch<'_>,
    left: &mut usize,
) -> Result<ChannelStep, TooManyPieces> {
    use kurbo::ParamCurveNearest;

    let (max_gap, eps) = search.limits;
    let bounds = piece.bounding_box();
    let mid = piece.eval(0.5);
    let local_mid = match piece {
        PathSeg::Line(line) if mid == line.p0 || mid == line.p1 => Some((line.p0, Point::ORIGIN + (line.p1 - line.p0) * 0.5)),
        _ => None,
    };
    let radius = (mid.x - bounds.x0).max(bounds.x1 - mid.x).hypot((mid.y - bounds.y0).max(bounds.y1 - mid.y));
    let window = bounds.inflate(max_gap, max_gap);
    let touch_window = bounds.inflate(eps, eps);
    let mut near = f64::INFINITY;
    let mut ends = [f64::INFINITY; 2];
    let mut covered_by_chord = false;
    let mut covered_halves = [false; 2];
    let mut touch = false;
    for &(k, bounds) in boxes_in_window(boxes, window) {
        gap_work(left, 1)?;
        if !boxes_meet(window, bounds) {
            continue;
        }
        let other = b.segs[k];
        let measured = if let Some((origin, midpoint)) = local_mid {
            let shifted = kurbo::Affine::translate(-origin.to_vec2()) * other;
            let distance = point_distance(shifted, midpoint);
            if matches!(shifted, PathSeg::Line(_)) && distance <= max_gap {
                covered_halves[0] |= point_distance(other, piece.start()) <= max_gap;
                covered_halves[1] |= point_distance(other, piece.end()) <= max_gap;
            } else if distance <= max_gap {
                let ends = [(Point::ORIGIN, midpoint), (midpoint, Point::ORIGIN + (piece.end() - origin))];
                for (covered, (a, b)) in covered_halves.iter_mut().zip(ends) {
                    let nearest = shifted.eval(shifted.nearest(a.midpoint(b), 1e-9).t);
                    *covered |= nearest.distance(a).max(nearest.distance(b)) <= max_gap;
                }
            }
            distance
        } else {
            point_distance(other, mid)
        };
        near = near.min(measured);
        let from = other.nearest(piece.start(), 1e-9);
        let to = other.nearest(piece.end(), 1e-9);
        let distances = [from.distance_sq.sqrt(), to.distance_sq.sqrt()];
        ends = [ends[0].min(distances[0]), ends[1].min(distances[1])];
        if !covered_by_chord && distances.into_iter().all(|distance| distance <= max_gap) {
            covered_by_chord = chord_covers_piece(piece, other, max_gap);
            if !covered_by_chord {
                let nearby = other.subsegment(from.t.min(to.t)..from.t.max(to.t));
                covered_by_chord = chord_covers_piece(piece, nearby, max_gap);
            }
        }
        if !touch && boxes_meet(touch_window, bounds) {
            touch = segments_touch(piece, other, eps, left)?;
        }
    }
    let narrow = covered_by_chord || covered_halves.into_iter().all(|covered| covered) || near + radius <= max_gap;
    let small = radius <= max_gap / 8.0;
    if !narrow && !small && near <= max_gap {
        return Ok(ChannelStep::Split);
    }
    let blocked = touch || near <= eps || (near.is_finite() && piece_spanned(piece, other_bank, search, left)?);
    let wide = near.max(ends[0]).max(ends[1]) > max_gap && !narrow;
    Ok(match (blocked, narrow || small, wide) {
        (true, true, _) => ChannelStep::Touch,
        (true, false, _) => ChannelStep::Split,
        (false, _, true) => ChannelStep::Open,
        (false, _, false) if narrow => ChannelStep::Narrow,
        (false, _, false) => ChannelStep::Split,
    })
}

/// Checks for an open subpath that crosses from the walked piece to the other bank.
fn piece_spanned(piece: PathSeg, other: Bank<'_>, search: &ChannelSearch<'_>, left: &mut usize) -> Result<bool, TooManyPieces> {
    let Some(grid) = search.grid else { return Ok(false) };
    let window = piece.bounding_box().inflate(search.limits.1, search.limits.1);
    for (j, k) in open_segments_in(window, search.tracks, grid, left)? {
        let open = search.tracks[j].segs[k];
        if !boxes_meet(window, open.bounding_box()) {
            continue;
        }
        for [p, _] in bank_contacts(piece, open, search.limits.1, left)? {
            gap_work(left, 1)?;
            if crosses_to_bank(p, other, grid, search, left)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The segments of open paths whose widened bounds meet `window`, in track order. Costs a unit of
/// `left` for each of them, or for the reading where that is more: a unit for every
/// [`GAP_GRID_READS`] listings of a column of cells, and at least one for each column, as a window
/// can be many cells wide.
fn open_segments_in(
    window: kurbo::Rect,
    tracks: &[Track],
    grid: &SegGrid,
    left: &mut usize,
) -> Result<std::collections::BTreeSet<(usize, usize)>, TooManyPieces> {
    let mut found = std::collections::BTreeSet::new();
    let meets = |&at: &(usize, usize)| !tracks[at.0].closed && grid.bounds_of(at).is_some_and(|b| boxes_meet(window, b));
    let mut paid = 0usize;
    let mut pay = |units: usize| {
        let due = units.saturating_sub(paid);
        paid += due;
        gap_work(left, due)
    };
    let mut read = grid.wide.len().div_ceil(GAP_GRID_READS);
    pay(read)?;
    for at in grid.wide.iter().copied().filter(meets) {
        found.insert(at);
        pay(found.len())?;
    }
    for run in grid.listed_in(window) {
        read = read.saturating_add(run.len().div_ceil(GAP_GRID_READS).max(1));
        pay(read)?;
        for at in run.iter().map(|l| l.1).filter(meets) {
            found.insert(at);
            pay(found.len())?;
        }
    }
    Ok(found)
}

#[cfg(test)]
#[test]
fn open_segments_cost_the_greater_of_their_number_and_the_columns_read() {
    // Each line lies in the cell between (0, 0) and (1, 1).
    let line = |i: u32| SubPath::polyline(&[Point::new(0.2, 0.2 + 0.1 * f64::from(i)), Point::new(0.5, 0.2 + 0.1 * f64::from(i))], false);
    for (lines, right, units) in [(1, 0.8, 1), (3, 0.8, 3), (1, 3.5, 4), (3, 3.5, 4), (5, 3.5, 5)] {
        let tracks: Vec<Track> = (0..lines).filter_map(|i| Track::new(&line(i))).collect();
        let grid = SegGrid::new(&tracks, Point::ORIGIN, 1.0, GAP_GRID_ENTRIES);
        let mut left = 100;
        let found = open_segments_in(kurbo::Rect::new(0.1, 0.1, right, 0.9), &tracks, &grid, &mut left).expect("within the budget");
        assert_eq!((found.len(), 100 - left), (tracks.len(), units), "{lines} lines, columns up to {right}");
    }
}

/// Finds a short open path from `p` to the other bank near the channel. Looks for contacts
/// along that bank as well as at its closest point so an oblique crossing can close the channel.
fn crosses_to_bank(p: Point, (bank, boxes): Bank<'_>, grid: &SegGrid, search: &ChannelSearch<'_>, left: &mut usize) -> Result<bool, TooManyPieces> {
    let (max_gap, eps) = search.limits;
    let window = kurbo::Rect::from_points(p, p).inflate(max_gap, max_gap);
    let mut width = f64::INFINITY;
    for &(k, bounds) in boxes_in_window(boxes, window) {
        gap_work(left, 1)?;
        if boxes_meet(window, bounds) {
            width = width.min(point_distance(bank.segs[k], p));
        }
    }
    if width > max_gap {
        return Ok(false);
    }
    let reach = GAP_DETOUR * width + 2.0 * eps;
    let from = contacts(search.tracks, grid, p, eps, left)?;
    // A segment within `eps` of the reach can still meet the bank inside it.
    let near = grid.near_charged(p, reach + eps, left)?;
    for (j, k) in near {
        gap_work(left, 1)?;
        let on = &from[from.partition_point(|&(track, _)| track < j)..from.partition_point(|&(track, _)| track <= j)];
        if !on.is_empty() && reaches_bank((j, k), (p, reach), (bank, boxes), on, search, left)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Checks an open segment for a nearby contact on the opposite bank and measures the route to it.
fn reaches_bank(
    (j, k): (usize, usize),
    (p, reach): (Point, f64),
    (bank, boxes): Bank<'_>,
    from: &[(usize, Contact)],
    search: &ChannelSearch<'_>,
    left: &mut usize,
) -> Result<bool, TooManyPieces> {
    use kurbo::ParamCurveNearest;
    let eps = search.limits.1;
    let track = &search.tracks[j];
    let open = track.segs[k];
    let reach_box = kurbo::Rect::from_points(p, p).inflate(reach, reach);
    let open_box = open.bounding_box().inflate(eps, eps);
    if !boxes_meet(reach_box, open_box) {
        return Ok(false);
    }
    let window = reach_box.intersect(open_box);
    for &(i, bounds) in boxes_in_window(boxes, window) {
        gap_work(left, 1)?;
        if !boxes_meet(window, bounds) {
            continue;
        }
        for [q, on_open] in bank_contacts(bank.segs[i], open, eps, left)? {
            gap_work(left, 1)?;
            if p.distance(q) > reach {
                continue;
            }
            let mut to = [(j, Contact::new((k, open.nearest(on_open, 1e-9).t)))];
            let way = |_: usize, a: &Contact, b: &Contact, left: &mut usize| track.along(a.mark(track), b.mark(track), reach, left);
            if joined(from, &mut to, reach, Contact::order, way, left)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Finds contacts between a bank piece and an open segment. Line intersections give
/// interior contacts directly. If none are found, nearest points can find contacts within the
/// joining tolerance. For pairs that include a curve, [`stay_apart`] can rule out a contact
/// before the nearest-point search.
fn bank_contacts(bank: PathSeg, open: PathSeg, eps: f64, left: &mut usize) -> Result<Vec<[Point; 2]>, TooManyPieces> {
    let (line, seg, reverse) = match (bank, open) {
        (PathSeg::Line(line), _) => (line, open, false),
        (_, PathSeg::Line(line)) => (line, bank, true),
        _ => {
            return Ok(bank_nearest_pair(bank, open, eps, left)?
                .filter(|(distance, _)| *distance <= eps)
                .map(|(_, pair)| pair)
                .into_iter()
                .collect());
        }
    };
    let order = |a, b| if reverse { [b, a] } else { [a, b] };
    let mut contacts = Vec::new();
    gap_work(left, 1)?;
    for hit in seg.intersect_line(line) {
        gap_work(left, 1)?;
        let a = line.eval(hit.line_t.clamp(0.0, 1.0));
        let b = seg.eval(hit.segment_t.clamp(0.0, 1.0));
        if a.distance(b) <= eps {
            contacts.push(order(a, b));
        }
    }
    if contacts.is_empty() {
        let [a, b] = if let PathSeg::Line(other) = seg {
            nearest_of_lines(line, other)
        } else {
            let Some((_, pair)) = bank_nearest_pair(PathSeg::Line(line), seg, eps, left)? else {
                return Ok(contacts);
            };
            pair
        };
        if a.distance(b) <= eps {
            contacts.push(order(a, b));
        }
    }
    Ok(contacts)
}

/// Charges for ruling out a contact due to distance or for measuring the nearest pair.
fn bank_nearest_pair(a: PathSeg, b: PathSeg, eps: f64, left: &mut usize) -> Result<Option<(f64, [Point; 2])>, TooManyPieces> {
    if let Some(work) = stay_apart(a, b, eps) {
        gap_work(left, work)?;
        return Ok(None);
    }
    gap_work(left, 512)?;
    Ok(Some(nearest_pair(a, b)))
}

/// The distance from `p` to its nearest point on `s`.
fn point_distance(s: PathSeg, p: Point) -> f64 {
    use kurbo::ParamCurveNearest;
    s.nearest(p, 1e-9).distance_sq.sqrt()
}

/// The distance between chords is greatest at an end of the walked chord. Adding both
/// deviations bounds the distance from every point on the piece to the opposite segment.
fn chord_covers_piece(piece: PathSeg, other: PathSeg, max_gap: f64) -> bool {
    let (piece, piece_deviation) = chord_deviation(piece);
    let (other, other_deviation) = chord_deviation(other);
    let margin = piece_deviation + other_deviation;
    let other = PathSeg::Line(other);
    point_distance(other, piece.p0) + margin <= max_gap && point_distance(other, piece.p1) + margin <= max_gap
}

/// Control-point distances bound the curve's distance from its chord. The curve's continuous
/// projection covers the chord, so the same bound holds from the chord to the curve.
fn chord_deviation(s: PathSeg) -> (kurbo::Line, f64) {
    let (chord, inner) = match s {
        PathSeg::Line(line) => return (line, 0.0),
        PathSeg::Quad(q) => (kurbo::Line::new(q.p0, q.p2), [q.p1, q.p1]),
        PathSeg::Cubic(c) => (kurbo::Line::new(c.p0, c.p3), [c.p1, c.p2]),
    };
    let [a, b] = inner.map(|p| point_distance(PathSeg::Line(chord), p));
    (chord, a.max(b))
}

/// Does an open subpath pass within `eps` of both ends of `gap`, along a way less than
/// [`GAP_DETOUR`] times the gap's length between them? Such a path, as a line drawn across the
/// gap, already joins the two contours there; one that only takes a long way round leaves the gap
/// open, as it does for a loose end. `grid` indexes the segments of `tracks`; without one there is
/// no open subpath.
fn spanned(tracks: &[Track], grid: Option<&SegGrid>, gap: [Point; 2], eps: f64, left: &mut usize) -> Result<bool, TooManyPieces> {
    let Some(grid) = grid else { return Ok(false) };
    let reach = GAP_DETOUR * gap[0].distance(gap[1]) + 2.0 * eps;
    let from = contacts(tracks, grid, gap[0], eps, left)?;
    if from.is_empty() {
        return Ok(false);
    }
    let mut to = contacts(tracks, grid, gap[1], eps, left)?;
    let way = |j: usize, a: &Contact, b: &Contact, left: &mut usize| {
        tracks.get(j).map_or(Ok(f64::INFINITY), |t| t.along(a.mark(t), b.mark(t), reach, left))
    };
    joined(&from, &mut to, reach, Contact::order, way, left)
}

/// Is a place in `from` within `reach` of a place in `to` on the same open subpath? Each place is
/// (track, place on it); `order` orders places along a subpath, and `way` measures the way along
/// track `j` between two of its places. Each place in `from` whose track has places in `to` costs
/// one unit of `left`, as does the work of `way`; the places in `to` are sorted in place by track
/// and order, and a binary search finds the nearest ones.
pub(super) fn joined<P>(
    from: &[(usize, P)],
    to: &mut [(usize, P)],
    reach: f64,
    order: impl Fn(&P, &P) -> std::cmp::Ordering,
    mut way: impl FnMut(usize, &P, &P, &mut usize) -> Result<f64, TooManyPieces>,
    left: &mut usize,
) -> Result<bool, TooManyPieces> {
    to.sort_by(|a, b| a.0.cmp(&b.0).then(order(&a.1, &b.1)));
    for (j, a) in from {
        let on = &to[to.partition_point(|(i, _)| i < j)..to.partition_point(|(i, _)| i <= j)];
        if on.is_empty() {
            continue;
        }
        gap_work(left, 1)?;
        // Along an open subpath, the nearest places on either side are the nearest along it.
        let next = on.partition_point(|(_, b)| order(b, a).is_lt());
        for (_, b) in [next.checked_sub(1), Some(next)].into_iter().flatten().filter_map(|i| on.get(i)) {
            if way(*j, a, b, left)? <= reach {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Every place where an open subpath passes within `eps` of `p`: (track, place on it). A curve
/// that passes `p` more than once, as a loop can, gives a place for each pass.
fn contacts(tracks: &[Track], grid: &SegGrid, p: Point, eps: f64, left: &mut usize) -> Result<Vec<(usize, Contact)>, TooManyPieces> {
    use kurbo::ParamCurveNearest;
    let at = kurbo::Rect::from_points(p, p);
    let mut out = vec![];
    for (j, k) in grid.near_charged(p, eps, left)? {
        let Some(s) = tracks.get(j).filter(|o| !o.closed).and_then(|o| o.segs.get(k)) else {
            continue;
        };
        if !boxes_meet(s.bounding_box().inflate(eps, eps), at) {
            continue;
        }
        if let PathSeg::Line(_) = s {
            // A line comes near `p` once.
            let near = s.nearest(p, 1e-9);
            if near.distance_sq <= eps * eps {
                gap_work(left, 16)?;
                out.push((j, Contact::new((k, near.t))));
            }
            continue;
        }
        // A curve is halved until each piece that comes within `eps` of `p` turns by less than a
        // right angle, so that it passes `p` once, or within a few `eps` along it. Most curves
        // need no split. Each split costs two units of `left`.
        let c = s.to_cubic();
        let mut pending = vec![(0.0, 1.0, 0)];
        while let Some((t0, t1, depth)) = pending.pop() {
            let piece = c.subsegment(t0..t1);
            if depth > 0 && !boxes_meet(piece.bounding_box().inflate(eps, eps), at) {
                continue;
            }
            let mid = 0.5 * (t0 + t1);
            if depth < CONTACT_SPLITS && !gently_turning(piece) && t0 < mid && mid < t1 {
                gap_work(left, 2)?;
                pending.push((mid, t1, depth + 1));
                pending.push((t0, mid, depth + 1));
                continue;
            }
            let near = nearest_for(&PathSeg::Cubic(piece), p, eps);
            if near.distance_sq <= eps * eps {
                gap_work(left, 16)?;
                out.push((j, Contact::new((k, t0 + near.t * (t1 - t0)))));
            }
        }
    }
    Ok(out)
}

/// How many times [`contacts`] halves a curve at most.
const CONTACT_SPLITS: u32 = 16;

/// Does the direction of `c` stay within 45 degrees of one direction from end to end? The
/// directions of a cubic lie among those of the differences of its control points.
fn gently_turning(c: kurbo::CubicBez) -> bool {
    let d = [c.p1 - c.p0, c.p2 - c.p1, c.p3 - c.p2];
    let unit: Vec<kurbo::Vec2> = d.iter().filter(|v| v.hypot2() > 0.0).map(|v| *v / v.hypot()).collect();
    let mean = unit.iter().fold(kurbo::Vec2::ZERO, |a, &v| a + v);
    if mean.hypot2() == 0.0 {
        return unit.is_empty();
    }
    let mean = mean / mean.hypot();
    unit.iter().all(|v| v.dot(mean) >= std::f64::consts::FRAC_1_SQRT_2)
}
