use super::index::{RectIndex, UNSHEAR, segment_footprint};
use super::*;
use crate::straight::{Held, Key, Straights, key_of};
use crate::weld::stub_limits;

/// The inputs' segments (in the sweep's frame), to tell which inputs an edge lies on.
pub(super) struct Outlines {
    segs: RectIndex<(PathSeg, usize)>,
    tol: f64,
}

impl Outlines {
    pub(super) fn new(inputs: &[(BezPath, usize)], eps: f64) -> Self {
        // A zero-length segment (a point) is the source of no edge, even one running through it.
        let segs = inputs
            .iter()
            .flat_map(|(bp, i)| bp.segments().map(move |s| (s.bounding_box(), (s, *i))))
            .filter(|(r, ..)| r.width() > 0.0 || r.height() > 0.0)
            .collect();
        // The sweep moves points by a few `eps` at most.
        Self { segs: RectIndex::with_footprint(segs, |r, (s, _), cell| segment_footprint(r, s, cell)), tol: 16.0 * eps }
    }

    /// The inputs whose outlines pass through `p`, back to front (none when no outline does).
    pub(super) fn sources_at(&self, p: Point) -> Vec<usize> {
        let tol = self.tol;
        let mut out: Vec<usize> = self.segs.at(p, tol).filter(|(s, _)| nearest_for(s, p, tol).distance_sq <= tol * tol).map(|(_, i)| *i).collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The point of `s` nearest `p`, found finely enough to compare its distance with `tol`.
///
/// kurbo takes the accuracy of a curve's nearest point in the curve's parameter, so the same accuracy
/// is a longer way along a longer curve: 1e-9 is up to 5e-5 on a curve 16000 long.
pub(crate) fn nearest_for(s: &PathSeg, p: Point, tol: f64) -> kurbo::Nearest {
    /// The part of `tol` that the point found can lie from the nearest one.
    const PART: f64 = 1.0 / 64.0;
    /// About the least step between two parameters near 1.
    const FINEST: f64 = 1e-15;
    /// The accuracy on a short curve, in its parameter.
    const COARSEST: f64 = 1e-9;
    let accuracy = match s {
        PathSeg::Cubic(c) => {
            // A cubic runs at most three times its longest control leg per unit of its parameter.
            let speed = 3.0 * (c.p1 - c.p0).hypot().max((c.p2 - c.p1).hypot()).max((c.p3 - c.p2).hypot());
            (PART * tol / speed).clamp(FINEST, COARSEST)
        }
        // kurbo solves for these directly and does not read the accuracy.
        PathSeg::Line(_) | PathSeg::Quad(_) => COARSEST,
    };
    kurbo::ParamCurveNearest::nearest(s, p, accuracy)
}

/// The area an input's fill covers: its closed subpaths (open ones bound no face).
#[cfg(test)]
pub(super) struct Fill {
    path: BezPath,
    bounds: kurbo::Rect,
    rule: FillRule,
}

#[cfg(test)]
impl Fill {
    pub(super) fn new(s: &Shape) -> Self {
        let mut path = BezPath::new();
        for sp in s.path.subpaths.iter().filter(|sp| sp.closed && sp.anchors.len() >= 2) {
            sp.to_bezpath_into(&mut path);
        }
        Self { bounds: path.bounding_box(), path, rule: s.rule }
    }

    pub(super) fn contains(&self, p: Point) -> bool {
        !self.path.elements().is_empty() && self.bounds.contains(p) && crate::boolean::inside(self.rule, self.path.winding(p))
    }
}

/// The most steps of winding numbers [`Fills::covering`] may take for one map: a step reads one element of a path.
pub(super) const MAX_FILL_WORK: usize = 1 << 27;

/// The areas the inputs fill, found by the point inside them. A face is asked about every input, and the inputs
/// whose bounds hold its point alone have their winding number taken.
pub(super) struct Fills {
    fills: Vec<(FillRule, RectIndex<BezPath>)>,
    bounds: RectIndex<usize>,
    /// What is left of [`MAX_FILL_WORK`].
    left: std::cell::Cell<usize>,
}

impl Fills {
    pub(super) fn new(shapes: &[Shape]) -> Self {
        Self::with_work(shapes, MAX_FILL_WORK)
    }

    pub(super) fn with_work(shapes: &[Shape], work: usize) -> Self {
        // Index closed subpaths separately. A face in one island of a compound path need
        // not pay for winding every unrelated island, but overlapping holes must all count.
        let mut fills = Vec::with_capacity(shapes.len());
        let mut bounds = Vec::new();
        for (i, shape) in shapes.iter().enumerate() {
            let mut parts = Vec::new();
            let mut extent: Option<kurbo::Rect> = None;
            for sp in shape.path.subpaths.iter().filter(|sp| sp.closed && sp.anchors.len() >= 2) {
                let mut path = BezPath::new();
                sp.to_bezpath_into(&mut path);
                let rect = path.bounding_box();
                extent = Some(extent.map_or(rect, |prev| prev.union(rect)));
                parts.push((rect, path));
            }
            if let Some(rect) = extent {
                bounds.push((rect, i));
            }
            fills.push((shape.rule, RectIndex::new(parts)));
        }
        let bounds = RectIndex::new(bounds);
        Self { fills, bounds, left: std::cell::Cell::new(work) }
    }

    /// The inputs that fill `p`, ascending; [`TooManyPieces`] once the winding numbers taken pass the work limit.
    pub(super) fn covering(&self, p: Point) -> Result<Vec<usize>, TooManyPieces> {
        let mut out = Vec::new();
        for &i in self.bounds.at(p, 0.0) {
            let Some((rule, paths)) = self.fills.get(i) else { continue };
            let mut left = self.left.get().checked_sub(1).ok_or(TooManyPieces)?;
            let mut winding = 0;
            for path in paths.at(p, 0.0) {
                left = left.checked_sub(path.elements().len()).ok_or(TooManyPieces)?;
                winding += path.winding(p);
            }
            self.left.set(left);
            if crate::boolean::inside(*rule, winding) {
                out.push(i);
            }
        }
        Ok(out)
    }
}

/// One output segment of the sweep: an edge of the planar graph between two vertices.
pub(super) struct Edge {
    pub(super) segs: Vec<Seg>,
    pub(super) ends: [usize; 2],
    /// Every input it lies on, back to front.
    pub(super) sources: Vec<usize>,
    /// How far [`pin_ends`] moved the start and the end of `segs` from where the sweep put them.
    pub(super) pinned: [kurbo::Vec2; 2],
}

/// `segs` (a chain) moved to start at `a` and end at `b`, the handles next to each moving with it.
pub(crate) fn pin_ends(segs: &mut [Seg], a: Point, b: Point) {
    if let Some(s) = segs.first_mut() {
        let d = a - s.c.p0;
        s.c.p0 = a;
        s.c.p1 += d;
    }
    if let Some(s) = segs.last_mut() {
        let d = b - s.c.p3;
        s.c.p3 = b;
        s.c.p2 += d;
    }
}

/// Half-edge `2e` runs along edge `e`, `2e + 1` back along it.
pub(super) fn twin(h: usize) -> usize {
    h ^ 1
}

/// The segments of half-edge `h`, in its direction.
pub(super) fn half_segs(edges: &[Edge], h: usize) -> Vec<Seg> {
    half_seg_iter(edges, h).collect()
}

/// The segments of half-edge `h` in its direction, without copying the edge first (an edge can
/// hold thousands of segments, and the angle it leaves a vertex at needs the first few).
fn half_seg_iter(edges: &[Edge], h: usize) -> impl Iterator<Item = Seg> + '_ {
    let segs = edges.get(h / 2).map(|e| e.segs.as_slice()).unwrap_or_default();
    let forward = h.is_multiple_of(2);
    (0..segs.len()).filter_map(move |k| {
        let s = segs.get(if forward { k } else { segs.len() - 1 - k })?;
        Some(if forward { *s } else { s.reversed() })
    })
}

/// Where half-edge `h` ends (the vertex at the other end of its edge).
pub(super) fn far_end(edges: &[Edge], h: usize) -> Option<Point> {
    let e = edges.get(h / 2)?;
    if h.is_multiple_of(2) { e.segs.last().map(|s| s.c.p3) } else { e.segs.first().map(|s| s.c.p0) }
}

/// The vertex half-edge `h` leaves from.
pub(super) fn origin(edges: &[Edge], h: usize) -> Option<usize> {
    edges.get(h / 2).map(|e| e.ends[h % 2])
}

/// The segments of half-edge `h` in its direction as the sweep placed them, before [`pin_ends`]
/// moved their ends onto the vertices.
fn swept_seg_iter(edges: &[Edge], h: usize) -> impl Iterator<Item = Seg> + '_ {
    let edge = edges.get(h / 2);
    let segs = edge.map(|e| e.segs.as_slice()).unwrap_or_default();
    let [d0, d3] = edge.map_or([kurbo::Vec2::ZERO; 2], |e| e.pinned);
    let forward = h.is_multiple_of(2);
    (0..segs.len()).filter_map(move |k| {
        let i = if forward { k } else { segs.len() - 1 - k };
        let mut s = *segs.get(i)?;
        if i == 0 {
            s.c.p0 -= d0;
            s.c.p1 -= d0;
        }
        if i + 1 == segs.len() {
            s.c.p3 -= d3;
            s.c.p2 -= d3;
        }
        Some(if forward { s } else { s.reversed() })
    })
}

/// Where half-edge `h` (leaving `v`) first gets `r` away from it, as an angle around `v`.
///
/// Edges that only meet at `v` cross a circle around it in the order they leave `v` in, however
/// they start out (tangent curves, or the sweep's short straight stubs at a vertex).
///
/// The edge is measured where the sweep placed it, before [`pin_ends`] moved its ends onto the
/// vertices, so two copies of one curve that the sweep set a few `eps` apart keep the sweep's
/// order around `v`. The point at distance `r` is found on the curve itself by bisection: a
/// flattened curve can be off by more than the gap between the two copies.
pub(super) fn leaving_angle(edges: &[Edge], h: usize, v: Point, r: f64) -> f64 {
    /// Parameter steps per segment in the search for the first point at distance `r`.
    const STEPS: u32 = 32;
    let first = half_seg_iter(edges, h).next();
    let mut hit: Option<Point> = None;
    // One segment at a time, stopping at the first that gets r away: an edge can run on for
    // thousands of segments (a traced outline between two crossings).
    'segs: for s in swept_seg_iter(edges, h) {
        let mut lo = 0.0;
        for k in 0..=STEPS {
            let t = f64::from(k) / f64::from(STEPS);
            if s.c.eval(t).distance(v) < r {
                lo = t;
                continue;
            }
            let mut hi = t;
            #[expect(clippy::while_float, reason = "each turn halves the stretch, and it ends when no number lies between its ends")]
            while hi > 0.0 {
                let mid = 0.5 * (lo + hi);
                if mid <= lo || mid >= hi {
                    break;
                }
                if s.c.eval(mid).distance(v) < r {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            hit = Some(s.c.eval(hi));
            break 'segs;
        }
    }
    // An edge too short to reach r (it can't, r is at most half of every chord) leaves along its
    // tangent.
    let far = hit.unwrap_or_else(|| first.map_or(v, |s| [s.c.p1, s.c.p2, s.c.p3].into_iter().find(|p| p.distance(s.c.p0) > 0.0).unwrap_or(s.c.p3)));
    (far - v).atan2()
}

/// Path of a closed run of half-edges, tidied (split pieces of one input curve joined again).
pub(super) fn cycle_bezpath(edges: &[Edge], cycle: &[usize]) -> BezPath {
    let mut bp = BezPath::new();
    for (k, s) in cycle.iter().flat_map(|&h| half_segs(edges, h)).enumerate() {
        if k == 0 {
            bp.move_to(s.c.p0);
        }
        if s.line {
            bp.line_to(s.c.p3);
        } else {
            bp.curve_to(s.c.p1, s.c.p2, s.c.p3);
        }
    }
    bp.close_path();
    bp
}

/// `cycle` without the spurs it runs out and back along (edges with the same face on both sides,
/// such as a line's loose end).
pub(super) fn without_spurs(cycle: &[usize]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(cycle.len());
    for &h in cycle {
        if out.last() == Some(&twin(h)) {
            out.pop();
        } else {
            out.push(h);
        }
    }
    // A spur where the walk started wraps around the ends.
    while out.len() >= 2 && out.first().map(|&h| twin(h)) == out.last().copied() {
        out.pop();
        out.remove(0);
    }
    out
}

/// Append `open` traced there and back (a closed, zero-area path along it) to `out`.
pub(super) fn there_and_back(open: &BezPath, out: &mut BezPath) {
    let segs: Vec<PathSeg> = open.segments().collect();
    let Some(first) = segs.first() else { return };
    out.move_to(first.start());
    for s in &segs {
        out.push(s.as_path_el());
    }
    for s in segs.iter().rev() {
        out.push(s.reverse().as_path_el());
    }
    out.close_path();
}

/// The inputs' anchors, which results land on again when they come within a tolerance of them.
pub(super) struct InputAnchors {
    /// Each distinct anchor after the column and row of its cell in a grid of cells `2 * tol` wide,
    /// sorted by the cell and then by x and y. Many anchors can share one x, as on an upright line,
    /// so an order by x alone would leave them all to be read.
    cells: Vec<((f64, f64), Point)>,
    tol: f64,
}

impl InputAnchors {
    pub(super) fn new(anchors: impl IntoIterator<Item = Point>, tol: f64) -> Self {
        let mut cells: Vec<((f64, f64), Point)> =
            anchors.into_iter().filter(|p| p.is_finite()).map(|p| ((cell_at(p.x, tol), cell_at(p.y, tol)), p)).collect();
        cells.sort_by(|(c, p), (d, q)| c.0.total_cmp(&d.0).then(c.1.total_cmp(&d.1)).then_with(|| left_first(*p, *q)));
        cells.dedup();
        Self { cells, tol }
    }

    /// Of the anchors within the tolerance of `p` both across and down, the leftmost, and the one
    /// with the least y of those.
    pub(super) fn near(&self, p: Point) -> Option<Point> {
        let tol = self.tol;
        let (left, right) = (p.x - tol, p.x + tol);
        let last_column = cell_at(right, tol);
        // Wider than the tolerance: the distance down is rounded once more than these two are.
        let (first_row, last_row) = (cell_at(p.y - 1.5 * tol, tol), cell_at(p.y + 1.5 * tol, tol));
        // What each cell around `p` holds from `left` on, by x and then y.
        let mut runs = Vec::new();
        let mut i = self.cells.partition_point(|(c, _)| *c < (cell_at(left, tol), first_row));
        while let Some(&(cell, _)) = self.cells.get(i)
            && cell.0 <= last_column
        {
            #[cfg(test)]
            super::index::note_work(1);
            i = if cell.1 < first_row {
                self.cells.partition_point(|(c, _)| *c < (cell.0, first_row))
            } else if cell.1 > last_row {
                self.cells.partition_point(|(c, _)| c.0 <= cell.0)
            } else {
                let start = self.cells.partition_point(|(c, q)| *c < cell || *c == cell && q.x < left);
                let end = self.cells.partition_point(|(c, _)| *c <= cell);
                runs.push(self.cells.get(start..end).unwrap_or_default());
                end
            };
        }
        // Read the runs as one, from the left, up to the first anchor in reach.
        loop {
            #[cfg(test)]
            super::index::note_work(1);
            let (q, rest, run) = runs
                .iter_mut()
                .filter_map(|run| {
                    let all = *run;
                    all.split_first().map(|(&(_, q), rest)| (q, rest, run))
                })
                .min_by(|a, b| left_first(a.0, b.0))?;
            if q.x > right {
                return None;
            }
            if (q.y - p.y).abs() <= tol {
                return Some(q);
            }
            // Past the others at this x that are out of reach too: they are in order of y. (-0 and 0
            // are two values here, as in the order.)
            *run = past_leading(rest, |(_, r)| r.x.total_cmp(&q.x).is_eq() && (q.y > p.y || p.y - r.y > tol));
        }
    }
}

/// `items` from the first that `skip` does not hold for. `skip` holds for none after that one. The
/// first item is looked at alone, so that a list with nothing to skip is not searched.
pub(super) fn past_leading<T>(items: &[T], skip: impl Fn(&T) -> bool) -> &[T] {
    if !items.first().is_some_and(&skip) {
        return items;
    }
    items.get(items.partition_point(skip)..).unwrap_or_default()
}

/// The order of two points by x and then by y.
fn left_first(p: Point, q: Point) -> std::cmp::Ordering {
    p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y))
}

/// The column or row of `v` in a grid of cells `2 * tol` wide. Adding 0 turns -0 into 0, which sorts
/// as it compares.
fn cell_at(v: f64, tol: f64) -> f64 {
    (v / (2.0 * tol).max(f64::MIN_POSITIVE)).floor() + 0.0
}

/// Where the vertices of a map go outside the sweep's frame: onto the inputs' anchors beside them,
/// and onto the straight input edges that end there.
pub(super) struct Places {
    anchors: InputAnchors,
    /// Where the points on straight edges go from there, by their [`key_of`].
    held: HashMap<Key, Point>,
}

impl Places {
    /// The places for the vertices of `edges`, a map of `shapes` swept with tolerance `eps` and refit to
    /// `precision`. No vertex moves further than [`stub_limits`] for the two.
    pub(super) fn new(shapes: &[Shape], edges: &[Edge], eps: f64, precision: f64) -> Self {
        // The anchors that results land on again are up to the sweep's tolerance away.
        let own = shapes.iter().flat_map(|s| &s.path.subpaths).flat_map(|sp| sp.anchors.iter().map(|a| a.p));
        let anchors = InputAnchors::new(own, 2.0 * eps);
        let outlines: Vec<BezPath> = shapes.iter().map(|s| s.path.to_bezpath()).collect();
        let straights = Straights::of(&outlines);
        let limits = stub_limits(eps, precision);
        let pieces = edges.iter().flat_map(|e| &e.segs).filter(|s| s.line).map(|s| [UNSHEAR * s.c.p0, UNSHEAR * s.c.p3]);
        // Several pieces end at each point.
        let near = std::cell::RefCell::new(HashMap::new());
        let at = |p: Point| *near.borrow_mut().entry(key_of(p)).or_insert_with(|| anchors.near(p).unwrap_or(p));
        let held = Held::ends(pieces, at, &straights, limits).moved(limits);
        Self { anchors, held }
    }

    /// The place of an anchor at `p`.
    fn of(&self, p: Point) -> Point {
        let p = self.anchors.near(p).unwrap_or(p);
        self.held.get(&key_of(p)).copied().unwrap_or(p)
    }
}

/// `path` back from the sweep's frame, its anchors put exactly on their `places`, handles moving
/// with them.
pub(super) fn unshear(mut path: PathData, places: &Places) -> PathData {
    path.transform(UNSHEAR);
    for a in path.subpaths.iter_mut().flat_map(|sp| sp.anchors.iter_mut()) {
        let q = places.of(a.p);
        if q != a.p {
            // A handle on its anchor stays there: `h + d` can round to a point beside it.
            let (d, straight) = (q - a.p, [a.h_in == a.p, a.h_out == a.p]);
            a.p = q;
            a.h_in = if straight[0] { q } else { a.h_in + d };
            a.h_out = if straight[1] { q } else { a.h_out + d };
        }
    }
    path
}

/// The root of `v` in the union-find forest `parent`, halving the paths it walks.
pub(crate) fn find(parent: &mut [usize], mut v: usize) -> usize {
    while let Some(&p) = parent.get(v) {
        if p == v {
            break;
        }
        let gp = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(v) {
            *slot = gp;
        }
        v = p;
    }
    v
}
