use super::index::segment_footprint;
use super::map::build;
use super::*;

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
fn boxes_meet(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// Where track `o`, within `reach` along it of `from`, crosses the segments `near` of track `q`:
/// (place on `o`, place on `q`) of each crossing. The segments tried are those that start or end
/// within `reach` of `from`, found by summing the lengths of the segments between. `eps` is the
/// distance within which two points count as one.
/// Each segment of `o` tried costs one unit of `left`, and each chord of it one unit for each
/// segment of `near`.
fn crossings(
    o: &Track,
    from: Place,
    (reach, eps): (f64, f64),
    q: &Track,
    near: impl Iterator<Item = usize>,
    left: &mut usize,
) -> Result<Vec<(Place, Place)>, TooManyPieces> {
    let near: Vec<(usize, &PathSeg)> = near.filter_map(|j| Some((j, q.segs.get(j)?))).collect();
    let mut out = vec![];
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
                    out.push(((k, t0 + lt * (t1 - t0)), (j, st)));
                }
            }
            prev = p;
        }
    }
    Ok(out)
}

/// Most pieces about a cell long that [`SegGrid`] cuts a segment into at first; a longer segment
/// is listed in the cells of a coarser level of the grid.
const GAP_GRID_PIECES: f64 = 1024.0;

/// The farthest cell from the grid's origin, on each axis, that [`SegGrid`] numbers a point in.
const GAP_GRID_LIMIT: f64 = 1_048_576.0;

/// Most cell listings [`SegGrid`] holds, or four for each segment where that is more.
const GAP_GRID_ENTRIES: usize = 1 << 20;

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
        let mut grid = Self { origin, cell, listings: vec![], levels: vec![0], wide: vec![] };
        let mut segs: Vec<GridSeg> = vec![];
        for (j, t) in tracks.iter().enumerate() {
            for (k, s) in t.segs.iter().enumerate() {
                let b = s.bounding_box();
                let m = rounding(s, b);
                let b = b.inflate(m.x, m.y);
                if [b.x0, b.y0, b.x1, b.y1, b.width(), b.height()].iter().all(|v| v.is_finite()) {
                    segs.push(((j, k), s, b));
                } else {
                    grid.wide.push((j, k));
                }
            }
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

    /// The listings of the cells within `r` of `p`, a column of cells of one level at a time, with
    /// the number of cells in the column.
    fn listed(&self, p: Point, r: f64) -> impl Iterator<Item = (&[Listing], usize)> {
        self.levels.windows(2).enumerate().filter(|(_, at)| at[0] < at[1]).flat_map(move |(level, at)| {
            let of_level = self.listings.get(at[0]..at[1]).unwrap_or_default();
            let ((x0, y0), (x1, y1)) = (self.cell_at(Point::new(p.x - r, p.y - r), level), self.cell_at(Point::new(p.x + r, p.y + r), level));
            (x0..=x1).map(move |x| {
                let start = of_level.partition_point(|l| l.0 < (level, x, y0));
                let end = of_level.partition_point(|l| l.0 <= (level, x, y1));
                (of_level.get(start..end).unwrap_or_default(), usize::try_from(y1 - y0 + 1).unwrap_or(0))
            })
        })
    }

    /// The segments that come within `r` of `p` (and some farther ones), each once, in track order.
    fn near(&self, p: Point, r: f64) -> Vec<(usize, usize)> {
        let mut out = self.wide.clone();
        out.extend(self.listed(p, r).flat_map(|(run, _)| run.iter().map(|l| l.1)));
        out.sort_unstable();
        out.dedup();
        out
    }

    /// [`Self::near`], after charging a unit of `left` for each segment it finds, once however many
    /// of the cells it reads list that segment. A cell lists a segment at most once, so reading `n`
    /// listings of `c` cells finds at least `n / c` segments; when that is more than `left`, the
    /// lookup fails before it reads them. The callers' `r` is at most `GAP_DETOUR + 1` cells of
    /// level 0, so `c` is at most a fixed number for each level.
    fn near_charged(&self, p: Point, r: f64, left: &mut usize) -> Result<Vec<(usize, usize)>, TooManyPieces> {
        // `wide` counts as one more cell.
        let (n, c) = self.listed(p, r).fold((self.wide.len(), 1usize), |(n, c), (run, h)| (n.saturating_add(run.len()), c.saturating_add(h)));
        if n > left.saturating_mul(c) {
            return Err(TooManyPieces);
        }
        let out = self.near(p, r);
        gap_work(left, out.len())?;
        Ok(out)
    }
}

/// The point a gap from the loose end `e` of track `own` (at the place `from` on it) closes to: the
/// nearest point of any path within `max_gap` of it, leaving out points the paths already join to
/// `e` along a way less than [`GAP_DETOUR`] times as long as the gap. None when there is no such
/// point, or when `e` lies on a path (it is no loose end). `max_gap` comes with `eps`, the distance
/// within which two points count as one. The grid listings read near `e`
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
    use kurbo::ParamCurveNearest;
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
        let near = s.nearest(e, 1e-9);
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
                    for (a, b) in crossings(o, from.0, (reach, eps), q, segs.iter().copied(), left)? {
                        let to_x = o.along(from, o.mark(a), limit, left)?;
                        if to_x.is_finite() {
                            xs.push((to_x, q.mark(b)));
                        }
                    }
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
/// between two loose ends that close to each other is listed once. Disjoint closed
/// contours are also joined at a near approach found by sampling and refinement
/// of their curves, at most one bridge per pair. Already touching contours need
/// no bridge, and neither does a near approach that an open subpath already runs
/// across from end to end of the bridge. If the closed-contour search exceeds its
/// work budget, this returns only loose-end gaps, and if the loose-end search exceeds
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
    match closed_gaps(&tracks, grid.as_ref(), max_gap, eps, closed_left) {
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

/// The subpaths of `shapes` as [`find_gaps`] searches them, a grid of their segments when any of
/// them is open (holding at most `entries` cell listings), and the distance within which two points
/// count as one.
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

/// The segments that the grid [`find_gaps`] builds for `max_gap` lists within `r` of `p`.
#[cfg(test)]
pub(super) fn gap_grid_near(shapes: &[Shape], max_gap: f64, p: Point, r: f64) -> Vec<(usize, usize)> {
    let (_, grid, _) = gap_tracks(shapes, max_gap, GAP_GRID_ENTRIES);
    grid.map(|g| g.near(p, r)).unwrap_or_default()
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
    let places = contacts(&tracks, &grid, p, eps, &mut left)?;
    Ok((places.len(), CLOSED_GAP_WORK - left))
}

/// Bound both cheap pair visits and the more expensive curve-distance searches.
/// Checked callers report the normal map limit rather than returning half a search.
const CLOSED_GAP_WORK: usize = 1 << 20;

/// The loose-end search's work budget, mostly a unit for each grid listing read near a loose end.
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
        let (u, v, offset) = (a.p1 - a.p0, b.p1 - b.p0, b.p0 - a.p0);
        let det = u.cross(v);
        if det != 0.0 && det.is_finite() {
            let (s, t) = (offset.cross(v) / det, offset.cross(u) / det);
            return Ok((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t));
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

/// One temporary bridge at a near approach of each pair of disjoint closed
/// contours. Intersecting or already touching contours need no bridge, nor a near
/// approach that an open subpath already runs across ([`spanned`]). In x order
/// distant contours are skipped; the work cap bounds nested/dense artwork too.
fn closed_gaps(tracks: &[Track], grid: Option<&SegGrid>, max_gap: f64, eps: f64, left: &mut usize) -> Result<Vec<[Point; 2]>, TooManyPieces> {
    let mut closed: Vec<_> = tracks.iter().filter(|t| t.closed).collect();
    closed.sort_by(|a, b| a.bounds.x0.total_cmp(&b.bounds.x0));
    let mut gaps = vec![];
    for (i, a) in closed.iter().enumerate() {
        for b in closed.iter().skip(i + 1) {
            if b.bounds.x0 > a.bounds.x1 + max_gap {
                break;
            }
            gap_work(left, 1)?;
            if a.segs == b.segs {
                continue;
            }
            if !boxes_meet(a.bounds.inflate(max_gap, max_gap), b.bounds) {
                continue;
            }
            let mut best: Option<(f64, [Point; 2])> = None;
            let mut joined = false;
            'segments: for &s in &a.segs {
                for &t in &b.segs {
                    gap_work(left, 1)?;
                    if !boxes_meet(s.bounding_box().inflate(max_gap, max_gap), t.bounding_box()) {
                        continue;
                    }
                    if segments_touch(s, t, eps, left)? {
                        joined = true;
                        break 'segments;
                    }
                    gap_work(left, 512)?;
                    let (reported, pair) = nearest_pair(s, t);
                    if reported <= eps {
                        joined = true;
                        break 'segments;
                    }
                    let distance = pair[0].distance(pair[1]);
                    if distance.is_finite() && best.as_ref().is_none_or(|(d, _)| distance < *d) {
                        best = Some((distance, pair));
                    }
                    if distance <= eps {
                        break 'segments;
                    }
                }
            }
            if !joined
                && let Some((distance, pair)) = best
                && distance > eps
                && distance <= max_gap
                && !spanned(tracks, grid, pair, eps, left)?
            {
                gaps.push(pair);
            }
        }
    }
    Ok(gaps)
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
    let to = contacts(tracks, grid, gap[1], eps, left)?;
    let way =
        |j: usize, a: Place, b: Place, left: &mut usize| tracks.get(j).map_or(Ok(f64::INFINITY), |t| t.along(t.mark(a), t.mark(b), reach, left));
    joined(&from, &to, reach, place_order, way, left)
}

/// Is a place in `from` within `reach` of a place in `to` on the same open subpath? Each place is
/// (track, place on it); `order` orders places along a subpath, and `way` measures the way along
/// track `j` between two of its places. Each place in `from` whose track has places in `to` costs
/// one unit of `left`, as does the work of `way`; the places in `to` are sorted by track and order,
/// and a binary search finds the nearest ones.
pub(super) fn joined<P: Copy>(
    from: &[(usize, P)],
    to: &[(usize, P)],
    reach: f64,
    order: impl Fn(&P, &P) -> std::cmp::Ordering,
    mut way: impl FnMut(usize, P, P, &mut usize) -> Result<f64, TooManyPieces>,
    left: &mut usize,
) -> Result<bool, TooManyPieces> {
    let mut to = to.to_vec();
    to.sort_by(|a, b| a.0.cmp(&b.0).then(order(&a.1, &b.1)));
    for &(j, a) in from {
        let on = &to[to.partition_point(|&(i, _)| i < j)..to.partition_point(|&(i, _)| i <= j)];
        if on.is_empty() {
            continue;
        }
        gap_work(left, 1)?;
        // Along an open subpath, the nearest places on either side are the nearest along it.
        let next = on.partition_point(|(_, b)| order(b, &a).is_lt());
        for &(_, b) in [next.checked_sub(1), Some(next)].into_iter().flatten().filter_map(|i| on.get(i)) {
            if way(j, a, b, left)? <= reach {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Every place where an open subpath passes within `eps` of `p`: (track, place on it). A curve
/// that passes `p` more than once, as a loop can, gives a place for each pass.
fn contacts(tracks: &[Track], grid: &SegGrid, p: Point, eps: f64, left: &mut usize) -> Result<Vec<(usize, Place)>, TooManyPieces> {
    use kurbo::ParamCurveNearest;
    let at = kurbo::Rect::from_points(p, p);
    let mut out = vec![];
    for (j, k) in grid.near(p, eps) {
        gap_work(left, 1)?;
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
                out.push((j, (k, near.t)));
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
            let near = piece.nearest(p, 1e-9);
            if near.distance_sq <= eps * eps {
                gap_work(left, 16)?;
                out.push((j, (k, t0 + near.t * (t1 - t0))));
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
