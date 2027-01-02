use super::graph::{
    Edge, Fill, InputAnchors, Outlines, Places, cycle_bezpath, far_end, find, half_segs, leaving_angle, nearest_for, origin, pin_ends,
    there_and_back, twin, unshear, without_spurs,
};
use super::index::{Crossings, RectIndex, SHEAR, UNSHEAR, copy_mid, mid};
use super::touch::join_within;
use super::*;
use crate::offset::close_all;
use crate::scanline::crossings;
use crate::weld::stub_limits;

/// What is left of input `shape` when the faces that hold `merged` merge on their own, with the
/// inputs that cover them marked in `cover` ([`Map::merge`]).
/// If any point in `merged` has no face, the separate merge takes no slivers.
pub(crate) struct Rest {
    pub(crate) shape: usize,
    pub(crate) merged: Vec<Point>,
    pub(crate) cover: Vec<bool>,
}

/// The planar graph of `shapes` (in the sweep's frame) with its faces walked: what [`build`] makes
/// Live Paint faces and edges from, and what [`Map::merge`] merges faces in.
pub(crate) struct Map {
    pub(super) edges: Vec<Edge>,
    around: Vec<Vec<usize>>,
    slot_of: Vec<usize>,
    /// Bounded faces: their cycle of half-edges, path and area; and, by their bounds, which can
    /// hold a point, so finding the face around one tests only those.
    pub(super) faces: Vec<(Vec<usize>, BezPath, f64)>,
    face_index: RectIndex<usize>,
    /// Bounded faces left out as slivers ([`is_sliver`]): their cycle of half-edges and the inputs
    /// whose fill covers them (none for a gap, such as a thin cutout).
    pub(super) slivers: Vec<(Vec<usize>, Vec<usize>)>,
    /// Outer boundaries of connected pieces, and the face each one is a hole in.
    pub(super) holes: Vec<(Vec<usize>, BezPath)>,
    pub(super) face_holes: Vec<Vec<usize>>,
    pub(super) tidy: Tidy,
    /// The inputs' anchors and straight edges, which results go back onto.
    pub(super) places: Places,
}

/// With `cover`, also finds which inputs cover each sliver, which only [`Map::merge`] reads;
/// without it the slivers' lists of inputs stay empty.
pub(crate) fn map(shapes: &[Shape], cover: bool) -> Option<Map> {
    map_with(shapes, cover, DEFAULT_PRECISION)
}

/// [`map`] with the inputs that cover each sliver, of only the edges that can bound a region one of
/// `shapes` (all closed) fills: the map the regions of [`filled_faces`] are faces of.
pub(crate) fn filled_map(shapes: &[Shape]) -> Option<Map> {
    map_capped(shapes, true, DEFAULT_PRECISION, usize::MAX, true, &mut false)
}

/// [`map`] whose faces and pieces are refit to `precision`, and whose slivers thinner than it are dropped.
pub(super) fn map_with(shapes: &[Shape], cover: bool, precision: f64) -> Option<Map> {
    map_within(shapes, cover, precision, usize::MAX).ok().flatten()
}

/// [`map_with`], or [`TooManyPieces`] when the sweep cuts the paths into more than `max_edges` pieces
/// or the inputs exceed the sweep's work budget.
pub(super) fn map_within(shapes: &[Shape], cover: bool, precision: f64, max_edges: usize) -> Result<Option<Map>, TooManyPieces> {
    let mut capped = false;
    let map = map_capped(shapes, cover, precision, max_edges, false, &mut capped);
    if capped { Err(TooManyPieces) } else { Ok(map) }
}

/// With `fills_only`, which needs closed shapes, the map has only the edges that can bound a region
/// one of them fills ([`Crossings::bounds_fill`]).
fn map_capped(shapes: &[Shape], cover: bool, precision: f64, max_edges: usize, fills_only: bool, capped: &mut bool) -> Option<Map> {
    let mut inputs: Vec<(BezPath, usize)> = Vec::new();
    for (i, s) in shapes.iter().enumerate() {
        let mut bp = BezPath::new();
        for sp in s.path.subpaths.iter().filter(|sp| sp.anchors.len() >= 2) {
            if sp.closed {
                sp.to_bezpath_into(&mut bp);
            } else {
                let mut open = BezPath::new();
                sp.to_bezpath_into(&mut open);
                there_and_back(&open, &mut bp);
            }
        }
        if !bp.elements().is_empty() {
            bp.apply_affine(SHEAR);
            inputs.push((bp, i));
        }
    }
    if inputs.is_empty() {
        return None;
    }
    let eps = eps_for(inputs.iter().map(|p| &p.0)).ok()?;
    snap_horizontals(&mut inputs.iter_mut().map(|p| &mut p.0).collect::<Vec<_>>(), eps);
    // Counted on the snapped geometry, which is what the sweep sees: snapping can bring boxes into contact.
    if !crate::budget::sweep_fits(inputs.iter().map(|p| &p.0)) {
        *capped = true;
        return None;
    }
    let tidy = Tidy::keeping(precision, inputs.iter().map(|p| &p.0));
    join_within(&mut inputs, eps, crate::budget::MAX_SEGMENT_PAIRS);
    let (points, edges) = sweep_graph(&inputs, eps, precision, max_edges, fills_only.then_some(shapes), capped)?;
    let nv = points.len();

    // Half-edges leaving each vertex, sorted by direction; walking a face, the next half-edge is
    // the one just clockwise of the way back, so bounded faces come out with positive area and
    // the outer boundary of each connected piece with negative area.
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for h in 0..2 * edges.len() {
        if let Some(list) = origin(&edges, h).and_then(|v| around.get_mut(v)) {
            list.push(h);
        }
    }
    let mut slot_of = vec![0usize; 2 * edges.len()];
    for (v, list) in around.iter_mut().enumerate() {
        let Some(&at) = points.get(v) else { continue };
        // Half the shortest chord of the edges here: every one of them gets that far from it.
        let r = 0.5 * list.iter().filter_map(|&h| far_end(&edges, h).map(|p| p.distance(at))).fold(f64::INFINITY, f64::min);
        let mut keyed: Vec<(f64, usize)> = list.iter().map(|&h| (leaving_angle(&edges, h, at, r), h)).collect();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        *list = keyed.into_iter().map(|(_, h)| h).collect();
        for (k, &h) in list.iter().enumerate() {
            if let Some(s) = slot_of.get_mut(h) {
                *s = k;
            }
        }
    }
    let next = |h: usize| -> Option<usize> {
        let back = twin(h);
        let list = around.get(origin(&edges, back)?)?;
        let k = *slot_of.get(back)?;
        list.get((k + list.len() - 1) % list.len()).copied()
    };

    // Connected pieces of the graph.
    let mut parent: Vec<usize> = (0..nv).collect();
    for e in &edges {
        let (a, b) = (find(&mut parent, e.ends[0]), find(&mut parent, e.ends[1]));
        if let Some(p) = parent.get_mut(a) {
            *p = b;
        }
    }
    let piece: Vec<usize> = (0..nv).map(|v| find(&mut parent, v)).collect();
    let piece_of = |cycle: &[usize]| cycle.first().and_then(|&h| origin(&edges, h)).and_then(|v| piece.get(v)).copied();

    // Walk every cycle: positive ones are faces, negative ones outer boundaries (holes in the
    // face around them, if any).
    let mut seen = vec![false; 2 * edges.len()];
    let mut faces: Vec<(Vec<usize>, BezPath, f64)> = Vec::new();
    let mut slivers: Vec<(Vec<usize>, BezPath)> = Vec::new();
    let mut holes: Vec<(Vec<usize>, BezPath)> = Vec::new();
    for start in 0..2 * edges.len() {
        if seen.get(start).copied().unwrap_or(true) {
            continue;
        }
        let mut cycle = vec![];
        let mut h = start;
        while let Some(s) = seen.get_mut(h).filter(|s| !**s) {
            *s = true;
            cycle.push(h);
            match next(h) {
                Some(n) => h = n,
                None => break,
            }
        }
        let cycle = without_spurs(&cycle);
        if cycle.is_empty() {
            continue;
        }
        let bp = cycle_bezpath(&edges, &cycle);
        let area = signed_area(&bp);
        if area > 0.0 && !is_sliver(&bp, tidy.precision) {
            faces.push((cycle, bp, area));
        } else if area > 0.0 {
            slivers.push((cycle, bp));
        } else if area < -(tidy.precision * tidy.precision) {
            holes.push((cycle, bp));
        }
    }

    // Each hole goes in the smallest face of another piece around it.
    let face_index = RectIndex::new(faces.iter().enumerate().map(|(i, (_, bp, _))| (bp.bounding_box(), i)).collect());
    let mut face_holes: Vec<Vec<usize>> = vec![Vec::new(); faces.len()];
    for (k, (cycle, _)) in holes.iter().enumerate() {
        let Some(p) = cycle.first().and_then(|&h| origin(&edges, h)).and_then(|v| points.get(v)).copied() else { continue };
        let own = piece_of(cycle);
        let around_it = face_index
            .at(p, 0.0)
            .filter_map(|&i| faces.get(i).map(|f| (i, f)))
            .filter(|(_, (fc, bp, _))| piece_of(fc) != own && bp.winding(p) != 0)
            .min_by(|a, b| a.1.2.total_cmp(&b.1.2))
            .map(|(i, _)| i);
        if let Some(list) = around_it.and_then(|i| face_holes.get_mut(i)) {
            list.push(k);
        }
    }

    // The inputs that cover each sliver, tested at a point inside it.
    let fills: Vec<Fill> = if slivers.is_empty() || !cover { Vec::new() } else { shapes.iter().map(Fill::new).collect() };
    let slivers: Vec<(Vec<usize>, Vec<usize>)> = slivers
        .into_iter()
        .map(|(cycle, mut bp)| {
            if !cover {
                return (cycle, Vec::new());
            }
            bp.apply_affine(UNSHEAR);
            let sources = interior_point(&PathData::from_bezpath(&bp))
                .map(|p| fills.iter().enumerate().filter(|(_, f)| f.contains(p)).map(|(i, _)| i).collect())
                .unwrap_or_default();
            (cycle, sources)
        })
        .collect();

    let places = Places::new(shapes, &edges, eps, precision);
    Some(Map { edges, around, slot_of, faces, face_index, slivers, holes, face_holes, tidy, places })
}

fn sweep_graph(
    inputs: &[(BezPath, usize)],
    eps: f64,
    precision: f64,
    max_edges: usize,
    fills: Option<&[Shape]>,
    capped: &mut bool,
) -> Option<(Vec<Point>, Vec<Edge>)> {
    // The sweep can panic on rare near-degenerate input; that must never take the app down.
    let sweep =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Topology::<Crossings>::from_paths(inputs.iter().map(|(p, i)| (p, *i)), eps)));
    let top = sweep.ok()?.ok()?;
    // What is built from here on takes time and memory in proportion to the pieces the sweep cut
    // the paths into, and paths that cross many times are cut into far more pieces than they have
    // segments.
    if top.segment_indices().nth(max_edges).is_some() {
        *capped = true;
        return None;
    }
    // The planar graph: vertices are the sweep's points, edges its segments. Points closer than
    // the sweep's tolerance are one vertex (it can put a corner that lies on another path's edge
    // a rounding error away from where it cuts that edge).
    let positions = top.compute_positions();
    let cell = 4.0 * eps;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut points: Vec<Point> = Vec::new();
    let mut vertex_id = |p: Point| {
        let (cx, cy) = ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
        let near = (cx - 1..=cx + 1)
            .flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y)))
            .filter_map(|k| grid.get(&k))
            .flatten()
            .copied()
            .find(|&v| points.get(v).is_some_and(|q| q.distance(p) <= eps));
        near.unwrap_or_else(|| {
            points.push(p);
            grid.entry((cx, cy)).or_default().push(points.len() - 1);
            points.len() - 1
        })
    };
    let mut pieces: Vec<(Vec<Seg>, [usize; 2])> = Vec::new();
    for idx in top.segment_indices() {
        let half = idx.first_half();
        if fills.is_some_and(|shapes| !top.winding_clockwise(half).bounds_fill(top.winding_counter_clockwise(half), shapes)) {
            continue;
        }
        let segs: Vec<Seg> = positions[idx].path.segments().map(to_seg).collect();
        let ends = [vertex_id(top.point(idx.first_half()).to_kurbo()), vertex_id(top.point(idx.second_half()).to_kurbo())];
        if !segs.is_empty() && ends[0] != ends[1] {
            pieces.push((segs, ends));
        }
    }
    // The sweep can cut the paths through one crossing at points more than `eps` apart, so copies of
    // one edge (such as an open path's two passes) can end on different vertices. Pieces whose
    // middles and ends lie within `tol` of each other are such copies, and their ends are one vertex.
    let tol = 16.0 * eps;
    let cell_of = |p: Point| ((p.x / tol).floor() as i64, (p.y / tol).floor() as i64);
    let mids: Vec<Option<Point>> = pieces.iter().map(|(segs, _)| copy_mid(segs, tol)).collect();
    let mut by_mid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (k, m) in mids.iter().enumerate() {
        if let Some(m) = m {
            by_mid.entry(cell_of(*m)).or_default().push(k);
        }
    }
    let close = |a: usize, b: usize| matches!((points.get(a), points.get(b)), (Some(p), Some(q)) if p.distance(*q) <= tol);
    let mut joined: Vec<usize> = (0..points.len()).collect();
    // Where two passes of one path cross another (an open path's way there and back, coincident
    // outlines), the sweep can also join its two cuts, a rounding error apart, with a stub of that
    // length: a speck of a piece, and a vertex twice over. Such stubs are no edges: their ends are
    // one vertex. A vertex's cluster stays within the limits of a stub as a whole: a run of short,
    // nearly level segments (a finely flattened or traced path) is real geometry, not one stub after
    // another, and must not collapse into one vertex.
    let (stub_x, stub_y) = stub_limits(eps, precision);
    let outlines = Outlines::new(inputs, eps);
    let mut extent: Vec<kurbo::Rect> = points.iter().map(|&p| kurbo::Rect::from_points(p, p)).collect();
    // The pieces at each end of those that go out and back below, once one of them is found.
    let mut at_ends: Option<HashMap<usize, Vec<usize>>> = None;
    let stub_apart = |[v0, v1]: [usize; 2]| {
        let (Some(p), Some(q)) = (points.get(v0), points.get(v1)) else { return false };
        (p.y - q.y).abs() <= stub_y && (p.x - q.x).abs() <= stub_x
    };
    for (k, (segs, ends @ [v0, v1])) in pieces.iter().enumerate() {
        let Some(&p0) = points.get(*v0) else { continue };
        let level = segs.iter().flat_map(|s| [s.c.p1, s.c.p2, s.c.p3]).all(|p| (p.y - p0.y).abs() <= stub_y);
        if !level || !stub_apart(*ends) {
            continue;
        }
        // Where a path turns around in height, the sweep can also draw a stub that leaves along one
        // side of the turn and comes back, further out the wider the turn is. The path's piece on that
        // side covers it. A line that really runs out and back has only its own copies there.
        if segs.iter().flat_map(|s| [s.c.p1, s.c.p2]).any(|p| (p.x - p0.x).abs() > stub_x) {
            let at_ends = at_ends.get_or_insert_with(|| {
                let mut at: HashMap<usize, Vec<usize>> = HashMap::new();
                for (k, (_, ends)) in pieces.iter().enumerate() {
                    for v in ends {
                        at.entry(*v).or_default().push(k);
                    }
                }
                at
            });
            let sources = |segs: &[Seg]| mid(segs).map(|m| outlines.sources_at(m)).unwrap_or_default();
            let own = sources(segs);
            let covers = |j: usize| {
                j != k
                    && pieces.get(j).is_some_and(|(other, ends)| {
                        let same_paths = || {
                            let others = sources(other);
                            !own.is_empty() && own.iter().all(|i| others.contains(i))
                        };
                        !stub_apart(*ends) && follows(segs, other, tol) && same_paths()
                    })
            };
            if ![v0, v1].into_iter().filter_map(|v| at_ends.get(v)).flatten().any(|&j| covers(j)) {
                continue;
            }
        }
        let (a, b) = (find(&mut joined, *v0), find(&mut joined, *v1));
        let (Some(&ra), Some(&rb)) = (extent.get(a), extent.get(b)) else { continue };
        let both = ra.union(rb);
        if a == b || both.width() > stub_x || both.height() > stub_y {
            continue;
        }
        let (root, child) = (a.min(b), a.max(b));
        if let Some(p) = joined.get_mut(child) {
            *p = root;
        }
        if let Some(r) = extent.get_mut(root) {
            *r = both;
        }
    }
    for (k, (_, [a, b])) in pieces.iter().enumerate() {
        let Some(&Some(m)) = mids.get(k) else { continue };
        let (cx, cy) = cell_of(m);
        let others = (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))).filter_map(|c| by_mid.get(&c)).flatten();
        for &j in others.filter(|&&j| j > k) {
            let (Some((_, [c, d])), Some(&Some(n))) = (pieces.get(j), mids.get(j)) else { continue };
            if m.distance(n) > tol {
                continue;
            }
            let pairs = if close(*a, *c) && close(*b, *d) {
                [(*a, *c), (*b, *d)]
            } else if close(*a, *d) && close(*b, *c) {
                [(*a, *d), (*b, *c)]
            } else {
                continue;
            };
            for (x, y) in pairs {
                let (x, y) = (find(&mut joined, x), find(&mut joined, y));
                if let Some(r) = joined.get_mut(x.max(y)) {
                    *r = x.min(y);
                }
            }
        }
    }
    let mut edges: Vec<Edge> = Vec::new();
    let mut between: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (mut segs, ends) in pieces {
        let ends = ends.map(|v| find(&mut joined, v));
        let (Some(&p0), Some(&p1)) = (points.get(ends[0]), points.get(ends[1])) else { continue };
        if ends[0] == ends[1] {
            continue;
        }
        // Source attribution belongs to the sweep piece: pinning its endpoints can move the
        // middle off the original outlines even though it still separates the same faces.
        let mut sources = mid(&segs).map(|m| outlines.sources_at(m)).unwrap_or_default();
        // Every edge at a vertex starts or ends exactly on it, so faces meeting there share its
        // coordinates: merging them (a union) then cancels their common edge, which it can't when
        // each face carries its own rounding of the corner (#893).
        let pinned = [segs.first().map_or(kurbo::Vec2::ZERO, |s| p0 - s.c.p0), segs.last().map_or(kurbo::Vec2::ZERO, |s| p1 - s.c.p3)];
        pin_ends(&mut segs, p0, p1);
        if sources.is_empty() {
            sources = mid(&segs).map(|m| outlines.sources_at(m)).unwrap_or_default();
        }
        if sources.is_empty() {
            continue;
        }
        // Coincident pieces the sweep left apart are one edge lying on the inputs of both.
        let key = (ends[0].min(ends[1]), ends[0].max(ends[1]));
        // A curve further than `precision` from a line is an edge of its own beside it.
        let flat = tol.min(precision);
        let here = copy_mid(&segs, flat);
        let twin_of = between.get(&key).and_then(|v| {
            v.iter().copied().find(|&e| {
                let other = edges.get(e).and_then(|e| copy_mid(&e.segs, flat));
                matches!((here, other), (Some(a), Some(b)) if a.distance(b) < precision)
            })
        });
        if let Some(e) = twin_of {
            if let Some(e) = edges.get_mut(e) {
                e.sources.extend(sources);
                e.sources.sort_unstable();
                e.sources.dedup();
            }
            continue;
        }
        between.entry(key).or_default().push(edges.len());
        edges.push(Edge { segs, ends, sources, pinned });
    }
    // Honor finer precision down to stub_y (4 * eps), the most the sweep moves a point.
    let reach = stub_limits(eps, DEFAULT_PRECISION).0.min(precision).max(stub_y);
    join_turns(&mut edges, &points, inputs, stub_y, reach);
    Some((points, edges))
}

/// Joins the edges that the sweep cut where a path turns around in height, and then merges the
/// copies of one edge.
///
/// Near such a turn, a path's copies (such as an open path's two passes) are too close to tell
/// apart, and the sweep can cut each copy at a place of its own along the nearly level curve. At
/// each end of a nearly level edge that is no input's anchor, the two edges become one when no other
/// edge ends there and both lie on the same inputs. Two edges that make a loop stay two. The copies
/// then have the same ends, and one of them goes.
///
/// `level` is the height up to which an edge is nearly level, and the distance within which an
/// anchor holds a cut. Copies lie within `apart` of each other.
pub(super) fn join_turns(edges: &mut Vec<Edge>, points: &[Point], inputs: &[(BezPath, usize)], level: f64, apart: f64) {
    let is_level = |e: &Edge| {
        let start = e.segs.first().map_or(Point::ZERO, |s| s.c.p0);
        e.segs.iter().flat_map(|s| [s.c.p1, s.c.p2, s.c.p3]).all(|p| (p.y - start.y).abs() <= level)
    };
    let mut marked = vec![false; points.len()];
    let mut queue = Vec::new();
    for e in edges.iter().filter(|e| is_level(e)) {
        for v in e.ends {
            if let Some(mark @ false) = marked.get_mut(v) {
                *mark = true;
                queue.push(v);
            }
        }
    }
    if queue.is_empty() {
        return;
    }
    let anchors = InputAnchors::new(inputs.iter().flat_map(|(p, _)| p.elements().iter().filter_map(kurbo::PathEl::end_point)), level);
    // The edges at each vertex.
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for (k, e) in edges.iter().enumerate() {
        for v in e.ends {
            if let Some(list) = at.get_mut(v) {
                list.push(k);
            }
        }
    }
    let mut gone = vec![false; edges.len()];
    while let Some(v) = queue.pop() {
        let Some(&[e, f]) = at.get(v).map(Vec::as_slice) else { continue };
        if e == f || points.get(v).is_none_or(|&p| anchors.near(p).is_some()) {
            continue;
        }
        // Grow the longer segment list when several cuts lie along one chain.
        let (e, f) = if edges[e].segs.len() >= edges[f].segs.len() { (e, f) } else { (f, e) };
        let Ok([a, b]) = edges.get_disjoint_mut([e, f]) else { continue };
        let start = usize::from(a.ends[0] == v);
        let end = usize::from(b.ends[0] == v);
        let (near, far) = (a.ends[start], b.ends[end]);
        if near == far || a.sources != b.sources {
            continue;
        }
        let pinned = [a.pinned[start], b.pinned[end]];
        let mut segs = std::mem::take(&mut a.segs);
        if start == 1 {
            segs.reverse();
            segs.iter_mut().for_each(|s| *s = s.reversed());
        }
        if end == 1 {
            segs.append(&mut b.segs);
        } else {
            segs.extend(b.segs.drain(..).rev().map(|s| s.reversed()));
        }
        b.segs = segs;
        b.ends = [near, far];
        b.pinned = pinned;
        gone[e] = true;
        at[v].clear();
        if let Some(k) = at.get_mut(near).into_iter().flatten().find(|k| **k == e) {
            *k = f;
        }
        let copy = at.get(near).into_iter().flatten().copied().find(|&g| {
            g != f && matches!((edges.get(g), edges.get(f)), (Some(a), Some(b)) if (a.ends == b.ends || a.ends == [far, near]) && same_course(&a.segs, &b.segs, apart))
        });
        if let Some(copy) = copy {
            let sources = std::mem::take(&mut edges[f].sources);
            let sources_of_copy = &mut edges[copy].sources;
            sources_of_copy.extend(sources);
            sources_of_copy.sort_unstable();
            sources_of_copy.dedup();
            gone[f] = true;
            for v in [near, far] {
                if let Some(list) = at.get_mut(v) {
                    list.retain(|&k| k != f);
                }
            }
            queue.extend([near, far].into_iter().filter(|&v| marked.get(v) == Some(&true)));
        }
    }
    let mut gone = gone.into_iter();
    edges.retain(|_| gone.next() != Some(true));
}

/// Do the chains `a` and `b`, which have the same ends, run within `apart` of each other at the points
/// [`follows`] measures? The middles of two copies can lie far apart along their course when they are
/// cut into different segments.
fn same_course(a: &[Seg], b: &[Seg], apart: f64) -> bool {
    follows(a, b, apart) && follows(b, a, apart)
}

/// Checks the eighths, end, and x and y extremes of each segment in `a` against `b` within `apart`.
pub(super) fn follows(a: &[Seg], b: &[Seg], apart: f64) -> bool {
    /// How many stretches the measured points divide a segment into.
    const STRETCHES: u32 = 8;
    let near = |p: Point| {
        b.iter().any(|s| {
            let hull = kurbo::Rect::from_points(s.c.p0, s.c.p1).union(kurbo::Rect::from_points(s.c.p2, s.c.p3));
            hull.inflate(apart, apart).contains(p) && nearest_for(&PathSeg::Cubic(s.c), p, apart).distance_sq <= apart * apart
        })
    };
    a.iter().all(|s| {
        let samples = (1..=STRETCHES).map(|k| f64::from(k) / f64::from(STRETCHES));
        samples.chain(kurbo::ParamCurveExtrema::extrema(&s.c)).all(|t| near(s.c.eval(t)))
    })
}

impl Map {
    /// The union of the faces that hold `inside` (document points, one per face), traced along the
    /// map's own edges: those between two merged faces drop out exactly, where a boolean union of
    /// the faces' outlines can leave them in when its sweep rounds their shared corners apart
    /// (#893). A sliver next to a merged face that only inputs marked in `cover` fill merges with
    /// them, so it doesn't stay as a hairline gap between them. With `rest`, a sliver goes in only
    /// when its input covers it and the separate merge does not take it. That merge takes slivers
    /// only if every point in `rest.merged` is in a face. Outer outlines come out positive and holes
    /// negative. Returns `None` when a point in `inside` is in no face.
    pub(crate) fn merge(&self, inside: &[Point], cover: &[bool], rest: Option<&Rest>) -> Option<PathData> {
        let halves = 2 * self.edges.len();
        // The face on each half-edge's side; holes bound the face around them. Slivers come after
        // the faces.
        let mut face_of: Vec<Option<usize>> = vec![None; halves];
        for (i, (cycle, ..)) in self.faces.iter().enumerate() {
            let hole_cycles = self.face_holes.get(i)?.iter().filter_map(|&k| self.holes.get(k)).map(|(c, _)| c);
            for &h in std::iter::once(cycle).chain(hole_cycles).flatten() {
                *face_of.get_mut(h)? = Some(i);
            }
        }
        for (k, (cycle, _)) in self.slivers.iter().enumerate() {
            for &h in cycle {
                *face_of.get_mut(h)? = Some(self.faces.len() + k);
            }
        }
        // The smallest face around a point: faces of a piece inside a hole lie within the face around.
        let face_at = |p: Point| {
            let q = SHEAR * p;
            self.face_index
                .at(q, 0.0)
                .filter_map(|&i| self.faces.get(i).map(|f| (i, f)))
                .filter(|(_, (_, bp, _))| bp.winding(q) != 0)
                .min_by(|a, b| a.1.2.total_cmp(&b.1.2))
                .map(|(i, _)| i)
        };
        let mut picked = vec![false; self.faces.len() + self.slivers.len()];
        for &p in inside {
            *picked.get_mut(face_at(p)?)? = true;
        }
        let mut other = vec![false; self.faces.len()];
        for &p in rest.iter().flat_map(|r| &r.merged) {
            let Some(i) = face_at(p) else {
                other.fill(false);
                break;
            };
            if let Some(o) = other.get_mut(i) {
                *o = true;
            }
        }
        let next_to = |cycle: &[usize], marked: &[bool]| {
            cycle.iter().any(|&h| face_of.get(twin(h)).copied().flatten().is_some_and(|f| f < self.faces.len() && marked.get(f) == Some(&true)))
        };
        for (k, (cycle, sources)) in self.slivers.iter().enumerate() {
            let within = |c: &[bool]| !sources.is_empty() && sources.iter().all(|&i| c.get(i) == Some(&true));
            let ours = rest.is_none_or(|r| sources.contains(&r.shape) && !(within(&r.cover) && next_to(cycle, &other)));
            if within(cover) && ours && next_to(cycle, &picked) {
                *picked.get_mut(self.faces.len() + k)? = true;
            }
        }
        let merged = |h: usize| face_of.get(h).copied().flatten().is_some_and(|f| picked.get(f) == Some(&true));
        let boundary = |h: usize| merged(h) && !merged(twin(h));
        let mut used = vec![false; halves];
        let mut subpaths = Vec::new();
        for start in 0..halves {
            if !boundary(start) || used.get(start).copied().unwrap_or(true) {
                continue;
            }
            let mut cycle = vec![];
            let mut h = start;
            while !used.get(h).copied().unwrap_or(true) {
                if let Some(u) = used.get_mut(h) {
                    *u = true;
                }
                cycle.push(h);
                // Turn from the way back as a face walk does, past the edges inside the merged
                // faces (between two of them, or a line's loose end), to the next boundary edge.
                let back = twin(h);
                let list = self.around.get(origin(&self.edges, back)?)?;
                let k = *self.slot_of.get(back)?;
                let n = list.len();
                h = (1..=n).filter_map(|j| list.get((k + n * 2 - j) % n).copied()).find(|&g| boundary(g))?;
            }
            if h != start {
                return None;
            }
            let segs: Vec<Seg> = cycle.iter().flat_map(|&h| half_segs(&self.edges, h)).collect();
            subpaths.push(segs_to_subpath(&tidy_segments(segs, true, &self.tidy), true)?);
        }
        (!subpaths.is_empty()).then(|| unshear(PathData::new(subpaths), &self.places))
    }
}

/// Faces and edges of `shapes`, and the pieces of the open paths (those with no closed subpath)
/// that lie under another path in front of them, whose edges are that path's: under a closed
/// path's outline, or along an open path in front.
/// Only the first `art_count` inputs can contribute pieces.
/// This returns [`TooManyPieces`] when the sweep cuts the paths into more than
/// [`SHAPE_BUILDER_MAX_MAP_EDGES`] pieces or the inputs exceed the sweep's work budget.
pub(super) fn build(shapes: &[Shape], precision: f64, art_count: usize) -> Result<Option<Built>, TooManyPieces> {
    Ok(map_within(shapes, false, precision, SHAPE_BUILDER_MAX_MAP_EDGES)?.and_then(|m| build_from(&m, shapes, art_count)))
}

/// Faces, edges and the open paths' pieces under another path, as [`build`] gives them.
pub(super) type Built = (Vec<Region>, Vec<Shape>, Vec<Shape>);

/// The faces that one of `shapes` (all closed) fills, split where a path crosses itself but not
/// along edges that make no difference to any fill, such as a pair of subpaths on top of each other
/// in an even-odd path. `None` when the map can't be built within [`build`]'s limits.
pub(super) fn filled_faces(shapes: &[Shape], precision: f64) -> Option<Vec<Region>> {
    let m = map_capped(shapes, false, precision, SHAPE_BUILDER_MAX_MAP_EDGES, true, &mut false)?;
    let mut faces = face_regions(&m, shapes);
    faces.retain(|f| !f.sources.is_empty());
    Some(faces)
}

/// The faces of `m`, the map of `shapes`, each with the inputs whose fill covers it.
fn face_regions(m: &Map, shapes: &[Shape]) -> Vec<Region> {
    let Map { edges, faces, holes, face_holes, tidy, places, .. } = m;
    let fills: Vec<Fill> = shapes.iter().map(Fill::new).collect();
    let subpath = |cycle: &[usize]| {
        let segs: Vec<Seg> = cycle.iter().flat_map(|&h| half_segs(edges, h)).collect();
        segs_to_subpath(&tidy_segments(segs, true, tidy), true)
    };
    faces
        .iter()
        .zip(face_holes)
        .filter_map(|((cycle, _, _), hs)| {
            let mut subpaths = vec![subpath(cycle)?];
            subpaths.extend(hs.iter().filter_map(|&k| holes.get(k)).filter_map(|(c, _)| subpath(c)));
            let path = unshear(PathData::new(subpaths), places);
            let sources =
                interior_point(&path).map(|p| fills.iter().enumerate().filter(|(_, f)| f.contains(p)).map(|(i, _)| i).collect()).unwrap_or_default();
            Some(Region { path, sources })
        })
        .collect()
}

fn build_from(m: &Map, shapes: &[Shape], art_count: usize) -> Option<Built> {
    let Map { edges, around, tidy, places, .. } = m;
    let regions = face_regions(m, shapes);

    // Edges: chains of segments through vertices where nothing else meets.
    let to_shapes = |chains: Vec<(Vec<Seg>, bool, usize)>| -> Vec<Shape> {
        chains
            .into_iter()
            .filter_map(|(segs, closed, source)| {
                let sp = segs_to_subpath(&tidy_segments(segs, closed, tidy), closed)?;
                Some(Shape::new(unshear(PathData::new(vec![sp]), places), FillRule::NonZero, shapes.get(source)?.key))
            })
            .collect()
    };
    let is_line = |i: usize| shapes.get(i).is_some_and(|s| !s.path.subpaths.iter().any(|sp| sp.closed));
    // Bridges divide faces. The front-most original input gets the edge, and any other original
    // open path along it gets a piece underneath.
    let is_art = |&i: &usize| i < art_count;
    let edge_shapes = to_shapes(chains_by(edges, around, |e| e.sources.iter().rev().copied().filter(is_art).take(1).collect()));
    let under = to_shapes(chains_by(edges, around, |e| e.sources.iter().rev().copied().filter(is_art).skip(1).filter(|&i| is_line(i)).collect()));
    Some((regions, edge_shapes, under))
}

/// The edges that `keys` gives each input, joined into chains through the vertices where only two
/// edges of the same input meet, each with that input. An edge that several inputs share is in a
/// chain for each of them. A chain is closed when it comes back round to where it started.
fn chains_by(edges: &[Edge], around: &[Vec<usize>], keys: impl Fn(&Edge) -> Vec<usize>) -> Vec<(Vec<Seg>, bool, usize)> {
    let keys: Vec<Vec<usize>> = edges.iter().map(&keys).collect();
    // Where input `k` is among the inputs half-edge `h` gives.
    let slot = |h: usize, k: usize| keys.get(h / 2).and_then(|ks| ks.iter().position(|&x| x == k));
    let passes = |v: usize, k: usize| -> Option<(usize, usize)> {
        let list = around.get(v)?;
        let (&a, &b) = (list.first()?, list.get(1)?);
        (list.len() == 2 && slot(a, k).is_some() && slot(b, k).is_some()).then_some((a, b))
    };
    // Each edge's inputs, and whether its chain for each has been walked.
    let mut used: Vec<Vec<bool>> = keys.iter().map(|ks| vec![false; ks.len()]).collect();
    let mut chains: Vec<(Vec<Seg>, bool, usize)> = Vec::new();
    // A chain of input `k` from half-edge `h0` up to the next vertex where it doesn't pass straight through.
    let walk = |h0: usize, k: usize, used: &mut Vec<Vec<bool>>| -> Option<(Vec<Seg>, bool, usize)> {
        let mut segs = Vec::new();
        let mut h = h0;
        loop {
            let u = used.get_mut(h / 2)?.get_mut(slot(h, k)?)?;
            if *u {
                return Some((segs, true, k));
            }
            *u = true;
            segs.extend(half_segs(edges, h));
            let v = origin(edges, twin(h))?;
            let Some((a, b)) = passes(v, k) else { return Some((segs, origin(edges, h0) == Some(v), k)) };
            h = if a == twin(h) { b } else { a };
        }
    };
    let unwalked = |used: &[Vec<bool>], h: usize, k: usize| slot(h, k).is_some_and(|s| used.get(h / 2).and_then(|u| u.get(s)) == Some(&false));
    for v in 0..around.len() {
        for &h in around.get(v).map(Vec::as_slice).unwrap_or_default() {
            for &k in keys.get(h / 2).map(Vec::as_slice).unwrap_or_default() {
                if passes(v, k).is_none()
                    && unwalked(&used, h, k)
                    && let Some(c) = walk(h, k, &mut used)
                {
                    chains.push(c);
                }
            }
        }
    }
    // What's left are closed loops with no junction on them.
    for e in 0..edges.len() {
        for &k in keys.get(e).map(Vec::as_slice).unwrap_or_default() {
            if unwalked(&used, 2 * e, k)
                && let Some(c) = walk(2 * e, k, &mut used)
            {
                chains.push(c);
            }
        }
    }
    chains
}

/// A point strictly inside a filled path (non-zero rule, open subpaths closed with a straight line),
/// well away from its edges where it can be (for re-finding a Live Paint face after a rebuild).
/// `None` when no such point is found, as in a path that encloses nothing. In a path of many pieces far from 0,
/// where rounding moves edges, only some of the places that could be inside are tried.
pub fn interior_point(path: &PathData) -> Option<Point> {
    let bp = close_all(&path.to_bezpath());
    widest_inside(&bp, path.bounds()?).or_else(|| {
        // Small pieces far apart can all lie between the lines across the whole path: look across the
        // pieces themselves, the largest first.
        let mut pieces: Vec<(f64, kurbo::Rect)> = path
            .subpaths
            .iter()
            .filter_map(|sp| {
                let piece = PathData::single(sp.clone());
                Some((signed_area(&piece.to_bezpath()).abs(), piece.bounds()?))
            })
            .filter(|(_, bb)| bb.height() > 0.0)
            .collect();
        pieces.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Copies that cancel one another have the same lines.
        pieces.dedup_by_key(|(_, bb)| (bb.y0, bb.y1));
        pieces.into_iter().take(MAX_PIECES_SEARCHED).find_map(|(_, bb)| widest_inside(&bp, bb))
    })
}

/// Most subpaths of different heights [`interior_point`] looks across one by one. The first one has a
/// point unless others cancel it, and each costs as much as the look across the whole path.
const MAX_PIECES_SEARCHED: usize = 16;

/// Runs that [`widest_inside`] can test against a path of any size. The first one passes unless rounding far
/// from 0 moves the edges beside it.
const MIN_RUN_BUDGET: usize = 64;
/// Path elements that [`widest_inside`] can go through to test more runs than [`MIN_RUN_BUDGET`].
const RUN_ELEMENT_BUDGET: usize = 4_000_000;

#[cfg(test)]
thread_local! {
    /// The passes over a whole path that [`interior_point`] has made on this thread to test a point.
    pub(super) static POINTS_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the non-zero rule fills `p` in `bp`, in one pass over the whole path.
fn is_filled(bp: &BezPath, p: Point) -> bool {
    #[cfg(test)]
    POINTS_TESTED.with(|n| n.set(n.get() + 1));
    bp.winding(p) != 0
}

/// The middle of the widest run inside `bp`, whose subpaths are closed, on lines at nine heights of `bb`.
/// The directions in which `bp` passes a line tell which runs are inside. They are tested against the whole
/// path, the widest first, until one passes. When there are more runs than the budget of the search allows, half
/// of it goes to the widest runs and the other half to runs spread evenly over the rest, down to the narrowest.
fn widest_inside(bp: &BezPath, bb: kurbo::Rect) -> Option<Point> {
    // A little off the round fractions, which on art drawn to a grid fall on the height of some
    // corner, where testing the point against other paths is unreliable.
    let lines = [0.5, 0.25, 0.75, 0.125, 0.375, 0.625, 0.875, 0.0625, 0.9375].map(|f| bb.y0 + bb.height() * (f + 0.0061803));
    let mut runs: Vec<(f64, Point)> = vec![];
    for (y, xs) in lines.into_iter().zip(crossings(bp, lines)) {
        let mut winding = 0;
        for w in xs.windows(2) {
            let &[(from, turn), (to, _)] = w else { continue };
            winding += turn;
            let middle = (from + to) / 2.0;
            // Far from 0, a run can be too narrow for a number between its ends.
            if winding != 0 && from < middle && middle < to {
                runs.push((to - from, Point::new(middle, y)));
            }
        }
    }
    // Of runs as wide as each other, the first one on the first line stays first.
    runs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let limit = MIN_RUN_BUDGET.max(RUN_ELEMENT_BUDGET / bp.elements().len().max(1));
    let widest = if runs.len() <= limit { runs.len() } else { limit / 2 };
    let (rest, picks) = (runs.len() - widest, limit - widest);
    let spread = (1..=picks.min(rest)).map(|k| widest + k * rest / picks - 1);
    (0..widest).chain(spread).filter_map(|i| runs.get(i)).map(|&(_, p)| p).find(|&p| is_filled(bp, p))
}
