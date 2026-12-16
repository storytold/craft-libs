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
/// exceeds its work budget, only loose-end gaps are used.
pub fn live_paint_with_gaps(shapes: &[Shape], max_gap: f64) -> (Vec<Region>, Vec<Shape>, Vec<[Point; 2]>) {
    let (faces, edges, gaps) = faces_and_edges_with_gaps(shapes, max_gap);
    (faces.unwrap_or_default(), edges.unwrap_or_default(), gaps)
}

/// [`live_paint_with_gaps`], or [`TooManyPieces`] when the sweep cuts the paths, or the paths with
/// the lines across their gaps, into more than [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces, or either
/// set of paths exceeds the sweep's work budget. This also returns [`TooManyPieces`] if the
/// closed-contour gap search exceeds its work budget, before building any faces or edges.
pub fn try_live_paint_with_gaps(shapes: &[Shape], max_gap: f64) -> Result<WithGaps, TooManyPieces> {
    let gaps = find_gaps_with_limit(shapes, max_gap, true)?;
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

/// One subpath's segments for [`find_gaps`], with the length along it where each starts.
struct Track {
    segs: Vec<PathSeg>,
    /// The length at the start of each segment, then the whole length.
    at: Vec<f64>,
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
        let mut at = Vec::with_capacity(segs.len() + 1);
        let mut len = 0.0;
        for s in &segs {
            at.push(len);
            len += s.arclen(GAP_ARC_ACCURACY);
        }
        at.push(len);
        (!segs.is_empty()).then(|| Self { bounds: bp.bounding_box(), segs, at, closed: sp.closed })
    }

    fn len(&self) -> f64 {
        self.at.last().copied().unwrap_or(0.0)
    }

    /// The length along the subpath to parameter `t` of segment `k`.
    fn pos(&self, k: usize, t: f64) -> f64 {
        let Some(s) = self.segs.get(k) else { return self.len() };
        self.at.get(k).copied().unwrap_or(0.0) + s.subsegment(0.0..t).arclen(GAP_ARC_ACCURACY)
    }

    /// The length along the subpath between two places on it (the shorter way round a closed one).
    fn along(&self, a: f64, b: f64) -> f64 {
        let d = (a - b).abs();
        if self.closed { d.min(self.len() - d) } else { d }
    }
}

/// Do two boxes (lines' boxes included, which have no area) touch or overlap?
fn boxes_meet(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// Where track `o`, within `reach` along it of `from`, crosses the segments `near` of track `q`:
/// (length along `o`, length along `q`) of each crossing.
fn crossings(o: &Track, from: f64, reach: f64, q: &Track, near: impl Iterator<Item = usize>) -> Vec<(f64, f64)> {
    let near: Vec<(usize, &PathSeg)> = near.filter_map(|j| Some((j, q.segs.get(j)?))).collect();
    let mut out = vec![];
    // `first` is the first segment that ends within reach.
    let first = o.at.partition_point(|&a| a < from - reach).saturating_sub(1);
    for (k, s) in o.segs.iter().enumerate().skip(first) {
        let (Some(&a0), Some(&a1)) = (o.at.get(k), o.at.get(k + 1)) else { continue };
        if a0 > from + reach {
            break;
        }
        if a1 < from - reach || !boxes_meet(s.bounding_box(), q.bounds) {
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
            for &(j, qs) in &near {
                if !boxes_meet(qs.bounding_box(), cb) {
                    continue;
                }
                for x in qs.intersect_line(chord) {
                    out.push((o.pos(k, t0 + x.line_t * (t1 - t0)), q.pos(j, x.segment_t)));
                }
            }
            prev = p;
        }
    }
    out
}

/// Most grid cells one segment is listed in by [`SegGrid`]; a longer one is tried for every point.
const GAP_GRID_SPAN: i64 = 1024;

/// The farthest cell from the grid's origin, on each axis, that [`SegGrid`] numbers a point in.
const GAP_GRID_LIMIT: f64 = 1_048_576.0;

/// The segments of [`find_gaps`]' tracks by the cells of a square grid that their bounds cover.
struct SegGrid {
    origin: Point,
    cell: f64,
    /// (track, segment) by cell.
    cells: HashMap<(i64, i64), Vec<(usize, usize)>>,
    /// Segments whose bounds cover more than [`GAP_GRID_SPAN`] cells, near every point.
    wide: Vec<(usize, usize)>,
}

impl SegGrid {
    fn new(tracks: &[Track], origin: Point, cell: f64) -> Self {
        let mut grid = Self { origin, cell, cells: HashMap::new(), wide: vec![] };
        for (j, t) in tracks.iter().enumerate() {
            for (k, s) in t.segs.iter().enumerate() {
                let b = s.bounding_box();
                let ((x0, y0), (x1, y1)) = (grid.cell_of(Point::new(b.x0, b.y0)), grid.cell_of(Point::new(b.x1, b.y1)));
                if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) > GAP_GRID_SPAN {
                    grid.wide.push((j, k));
                    continue;
                }
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        grid.cells.entry((x, y)).or_default().push((j, k));
                    }
                }
            }
        }
        grid
    }

    /// The cell `p` is in, counted from the origin (at most [`GAP_GRID_LIMIT`] cells away on each
    /// axis).
    fn cell_of(&self, p: Point) -> (i64, i64) {
        let at = |v: f64, o: f64| ((v - o) / self.cell).floor().clamp(-GAP_GRID_LIMIT, GAP_GRID_LIMIT) as i64;
        (at(p.x, self.origin.x), at(p.y, self.origin.y))
    }

    /// The segments whose bounds come within `r` of `p` (and some farther ones), each once, in
    /// track order.
    fn near(&self, p: Point, r: f64) -> Vec<(usize, usize)> {
        let mut out = self.wide.clone();
        let ((x0, y0), (x1, y1)) = (self.cell_of(Point::new(p.x - r, p.y - r)), self.cell_of(Point::new(p.x + r, p.y + r)));
        for x in x0..=x1 {
            for y in y0..=y1 {
                out.extend(self.cells.get(&(x, y)).into_iter().flatten());
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The point a gap from the loose end `e` of track `own` (at `from` along it) closes to: the
/// nearest point of any path within `max_gap` of it, leaving out points the paths already join to
/// `e` along a way less than [`GAP_DETOUR`] times as long as the gap. None when there is no such
/// point, or when `e` lies on a path (it is no loose end).
fn gap_from(tracks: &[Track], grid: &SegGrid, own: usize, e: Point, from: f64, max_gap: f64, eps: f64) -> Option<Point> {
    use kurbo::ParamCurveNearest;
    let o = tracks.get(own)?;
    let reach = GAP_DETOUR * max_gap;
    let mut best: Option<(f64, Point)> = None;
    // `around` holds the segments a way of up to `reach` from `e` can cross, by track (grouped
    // once: filtering the whole list again for each track near `e` made clusters of parallel
    // paths cubic), and `crossed` the crossings with each track.
    let mut around: Option<HashMap<usize, Vec<usize>>> = None;
    let mut crossed: HashMap<usize, Vec<(f64, f64)>> = HashMap::new();
    for (j, k) in grid.near(e, max_gap) {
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
        let at = q.pos(k, near.t);
        let way = if j == own {
            o.along(from, at)
        } else {
            let xs = crossed.entry(j).or_insert_with(|| {
                let by_track = around.get_or_insert_with(|| {
                    let mut by_track: HashMap<usize, Vec<usize>> = HashMap::new();
                    for (t, k) in grid.near(e, reach + max_gap) {
                        by_track.entry(t).or_default().push(k);
                    }
                    by_track
                });
                crossings(o, from, reach, q, by_track.get(&j).into_iter().flatten().copied())
            });
            xs.iter().map(|&(a, b)| o.along(from, a) + q.along(b, at)).fold(f64::INFINITY, f64::min)
        };
        if d <= eps {
            // On another path, or on its own away from the end: the end is joined there.
            if j != own || way > 4.0 * eps.max(GAP_ARC_ACCURACY) {
                return None;
            }
            // The end's own segment: a curve that comes back round can still pass near it.
            for i in 0..=GAP_SAMPLES {
                let t = f64::from(i) / f64::from(GAP_SAMPLES);
                let p = s.eval(t);
                let d = p.distance(e);
                if d > eps && d <= max_gap && o.along(from, q.pos(k, t)) > GAP_DETOUR * d && best.is_none_or(|b| d < b.0) {
                    best = Some((d, p));
                }
            }
            continue;
        }
        if way > GAP_DETOUR * d && best.is_none_or(|b| d < b.0) {
            best = Some((d, s.eval(near.t)));
        }
    }
    best.map(|b| b.1)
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
/// work budget, this returns only loose-end gaps; [`try_find_gaps`] and
/// [`try_live_paint_with_gaps`] report that limit.
pub fn find_gaps(shapes: &[Shape], max_gap: f64) -> Vec<[Point; 2]> {
    find_gaps_with_limit(shapes, max_gap, false).unwrap_or_default()
}

/// [`find_gaps`], or [`TooManyPieces`] when the closed-contour search exceeds its
/// work budget, instead of the loose-end gaps alone.
pub fn try_find_gaps(shapes: &[Shape], max_gap: f64) -> Result<Vec<[Point; 2]>, TooManyPieces> {
    find_gaps_with_limit(shapes, max_gap, true)
}

fn find_gaps_with_limit(shapes: &[Shape], max_gap: f64, checked: bool) -> Result<Vec<[Point; 2]>, TooManyPieces> {
    if !(max_gap.is_finite() && max_gap > 0.0) {
        return Ok(vec![]);
    }
    let tracks: Vec<Track> = shapes.iter().flat_map(|s| &s.path.subpaths).filter_map(Track::new).collect();
    let eps = (max_gap * 1e-4).max(1e-6);
    // The grid cells are as wide as the gap, or 1/4096 of the art where that is wider.
    let grid = tracks.iter().any(|t| !t.closed).then(|| {
        let bounds = tracks.iter().map(|t| t.bounds).reduce(|a, b| a.union(b)).unwrap_or_default();
        SegGrid::new(&tracks, bounds.origin(), max_gap.max(bounds.width().max(bounds.height()) / 4096.0))
    });
    let mut gaps = match closed_gaps(&tracks, grid.as_ref(), max_gap, eps) {
        Ok(gaps) => gaps,
        Err(e) if checked => return Err(e),
        Err(TooManyPieces) => Vec::new(),
    };
    let Some(grid) = grid else {
        return Ok(gaps);
    };
    // `by_end` lists the gaps by the cell of their loose end.
    let mut by_end: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, o) in tracks.iter().enumerate() {
        let (Some(first), Some(last)) = (o.segs.first(), o.segs.last()) else { continue };
        // An open subpath that ends where it starts encloses its area already.
        if o.closed || first.start().distance(last.end()) <= eps {
            continue;
        }
        for (e, from) in [(first.start(), 0.0), (last.end(), o.len())] {
            let Some(to) = gap_from(&tracks, &grid, i, e, from, max_gap, eps) else { continue };
            let (cx, cy) = grid.cell_of(to);
            let listed = (cx - 1..=cx + 1)
                .flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y)))
                .filter_map(|c| by_end.get(&c))
                .flatten()
                .filter_map(|&g| gaps.get(g))
                .any(|g| g[0].distance(to) <= eps && g[1].distance(e) <= eps);
            if !listed {
                by_end.entry(grid.cell_of(e)).or_default().push(gaps.len());
                gaps.push([e, to]);
            }
        }
    }
    Ok(gaps)
}

/// Bound both cheap pair visits and the more expensive curve-distance searches.
/// Checked callers report the normal map limit rather than returning half a search.
const CLOSED_GAP_WORK: usize = 1 << 20;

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
fn closed_gaps(tracks: &[Track], grid: Option<&SegGrid>, max_gap: f64, eps: f64) -> Result<Vec<[Point; 2]>, TooManyPieces> {
    let mut closed: Vec<_> = tracks.iter().filter(|t| t.closed).collect();
    closed.sort_by(|a, b| a.bounds.x0.total_cmp(&b.bounds.x0));
    let mut left = CLOSED_GAP_WORK;
    let mut gaps = vec![];
    for (i, a) in closed.iter().enumerate() {
        for b in closed.iter().skip(i + 1) {
            if b.bounds.x0 > a.bounds.x1 + max_gap {
                break;
            }
            gap_work(&mut left, 1)?;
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
                    gap_work(&mut left, 1)?;
                    if !boxes_meet(s.bounding_box().inflate(max_gap, max_gap), t.bounding_box()) {
                        continue;
                    }
                    if segments_touch(s, t, eps, &mut left)? {
                        joined = true;
                        break 'segments;
                    }
                    gap_work(&mut left, 512)?;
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
                && !spanned(tracks, grid, pair, eps, &mut left)?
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
    joined(&from, &to, reach, left)
}

/// Is a place in `from` within `reach` of a place in `to` on the same open subpath? Each place is
/// (track, length along it). Each place in `from` whose track has places in `to` costs one unit of
/// `left`; the places in `to` are sorted by track and length, and a binary search finds the
/// nearest ones.
pub(super) fn joined(from: &[(usize, f64)], to: &[(usize, f64)], reach: f64, left: &mut usize) -> Result<bool, TooManyPieces> {
    let mut to = to.to_vec();
    to.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    for &(j, a) in from {
        let on = &to[to.partition_point(|&(i, _)| i < j)..to.partition_point(|&(i, _)| i <= j)];
        if on.is_empty() {
            continue;
        }
        gap_work(left, 1)?;
        // Along an open subpath, the way between two places is the difference of their lengths.
        let next = on.partition_point(|&(_, b)| b < a);
        if [next.checked_sub(1), Some(next)].into_iter().flatten().filter_map(|i| on.get(i)).any(|&(_, b)| (a - b).abs() <= reach) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every place where an open subpath passes within `eps` of `p`: (track, length along it). A
/// curve that passes `p` more than once, as a loop can, gives a place for each pass.
fn contacts(tracks: &[Track], grid: &SegGrid, p: Point, eps: f64, left: &mut usize) -> Result<Vec<(usize, f64)>, TooManyPieces> {
    use kurbo::ParamCurveNearest;
    let at = kurbo::Rect::from_points(p, p);
    let mut out = vec![];
    for (j, k) in grid.near(p, eps) {
        gap_work(left, 1)?;
        let Some((o, s)) = tracks.get(j).filter(|o| !o.closed).and_then(|o| o.segs.get(k).map(|s| (o, s))) else {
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
                out.push((j, o.pos(k, near.t)));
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
                out.push((j, o.pos(k, t0 + near.t * (t1 - t0))));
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
