//! Which points the stroke around a path covers. Offset Path grows by that stroke or cuts it away,
//! and its joins and caps do not reach every point closer than half its width to the path: a bevel
//! join cuts straight across a corner, a miter join does the same past its limit, and a butt cap
//! ends the stroke at the path's end.

use craft_geom::{PathData, SubPath};
use kurbo::{CubicBez, Join, ParamCurve, ParamCurveExtrema, PathSeg, Point, Rect, Vec2};

use super::{SegmentTree, box_may_reach};

/// Halvings of a stretch of a curve that find where a function changes sign on it.
const HALVINGS: u32 = 50;

/// A drawn segment of the path and how the stroke goes on from its end.
pub(super) struct Piece {
    seg: PathSeg,
    /// The unit directions of travel at the segment's start and end.
    dirs: [Vec2; 2],
    /// The unit direction in which the next segment sets off; `None` at the end of an open subpath.
    next: Option<Vec2>,
}

/// The stroke with butt caps around a path, for the test of whether it covers a point.
pub(super) struct Stroked {
    tree: SegmentTree<Piece>,
    join: Join,
    miter_limit: f64,
}

impl Stroked {
    /// The stroke around `subpaths`, which are the ones given to the stroker.
    pub(super) fn new<'a>(subpaths: impl IntoIterator<Item = &'a SubPath>, join: Join, miter_limit: f64) -> Self {
        let pieces = subpaths.into_iter().flat_map(pieces).map(|p| (p.seg.bounding_box(), p)).collect();
        Self { tree: SegmentTree::new(pieces), join, miter_limit: miter_limit.max(1.0) }
    }

    /// Whether `p`, a point closer than `r` to the path, is covered by the stroke that reaches `r`
    /// to each side of the path. What a miter adds past `r` from its corner is left out.
    pub(super) fn covers(&self, p: Point, r: f64) -> bool {
        r > 0.0 && self.tree.any_near(p, r, |(b, piece)| self.piece_covers(b, piece, p, r))
    }

    /// Whether the stroke of `piece`, whose segment has the bounding box `b`, or the join at its end
    /// covers `p`. The join at its start is left to the piece before it.
    fn piece_covers(&self, b: &Rect, piece: &Piece, p: Point, r: f64) -> bool {
        if !box_may_reach(b, p, r) {
            return false;
        }
        // Rounding leaves a point beside an anchor a little ahead of it or behind it.
        let slack = 1e-9 * r + 1e-15 * p.x.abs().max(p.y.abs());
        let from_end = p - piece.seg.end();
        beside(piece, p, r, slack) || piece.next.is_some_and(|next| from_end.hypot() < r && self.join_covers(piece.dirs[1], next, from_end, r))
    }

    /// Whether the join between a segment arriving in the unit direction `arrive` and one leaving in
    /// the unit direction `leave` covers the point `from_corner` away from their corner, which is
    /// closer than `r` to it.
    fn join_covers(&self, arrive: Vec2, leave: Vec2, from_corner: Vec2, r: f64) -> bool {
        if from_corner.dot(arrive) < 0.0 || from_corner.dot(leave) > 0.0 {
            // Not between the two segments' normals on the outer side of the corner.
            return false;
        }
        let cos = arrive.dot(leave);
        match self.join {
            Join::Round => return true,
            // The stroker's own test of the limit.
            Join::Miter if 2.0 < (1.0 + cos) * self.miter_limit * self.miter_limit => return true,
            Join::Miter | Join::Bevel => {}
        }
        // The bevel runs between the ends of those normals, which are `r` long: the points nearer
        // the corner than that line are covered.
        let outer = |dir: Vec2| if arrive.cross(leave) > 0.0 { Vec2::new(dir.y, -dir.x) } else { Vec2::new(-dir.y, dir.x) };
        from_corner.dot(outer(arrive) + outer(leave)) < r * (1.0 + cos)
    }
}

/// The segments of `sp` that the stroker draws, in path order.
fn pieces(sp: &SubPath) -> Vec<Piece> {
    let path = PathData::single(sp.clone()).to_bezpath();
    let mut pieces: Vec<Piece> = path.segments().filter_map(|seg| Some(Piece { seg, dirs: directions(&seg)?, next: None })).collect();
    let first = pieces.first().map(|p| p.dirs[0]);
    let starts: Vec<Vec2> = pieces.iter().skip(1).map(|p| p.dirs[0]).collect();
    let nexts = starts.into_iter().map(Some).chain([first.filter(|_| sp.closed)]);
    for (piece, next) in pieces.iter_mut().zip(nexts) {
        piece.next = next;
    }
    pieces
}

/// Whether `step` is too short to give a direction: the square of 1e-6, as in the stroker.
fn is_tiny(step: Vec2) -> bool {
    step.hypot2() <= 1e-12
}

/// `seg` as a cubic, with a handle that sits a hair off its anchor put on it: such a handle can
/// point back past the anchor, and the curve would seem to turn there.
fn curve(seg: &PathSeg) -> CubicBez {
    let mut c = seg.to_cubic();
    if is_tiny(c.p1 - c.p0) {
        c.p1 = c.p0;
    }
    if is_tiny(c.p3 - c.p2) {
        c.p2 = c.p3;
    }
    c
}

/// The unit directions of travel at the start and end of `seg`, taken past a handle that sits on
/// its anchor, as the stroker takes them; `None` for a segment that it leaves out for having none.
fn directions(seg: &PathSeg) -> Option<[Vec2; 2]> {
    let c = curve(seg);
    let chord = c.p3 - c.p0;
    let direction = |handles: [Vec2; 2]| {
        let step = handles.into_iter().find(|v| !is_tiny(*v)).unwrap_or(chord);
        (step != Vec2::ZERO).then(|| step.normalize())
    };
    Some([direction([c.p1 - c.p0, c.p2 - c.p0])?, direction([c.p3 - c.p2, c.p3 - c.p1])?])
}

/// Whether `p` lies closer than `r` to a place on the segment of `piece`, square to its run there:
/// a strip that reaches `r` to each side of the segment covers these points. A point up to `slack`
/// past an end of the segment is beside that end.
fn beside(piece: &Piece, p: Point, r: f64, slack: f64) -> bool {
    let (from_start, from_end) = (p - piece.seg.start(), p - piece.seg.end());
    let (past_start, past_end) = (from_start.dot(piece.dirs[0]), from_end.dot(piece.dirs[1]));
    if matches!(piece.seg, PathSeg::Line(_)) {
        return past_start >= -slack && past_end <= slack && from_start.cross(piece.dirs[0]).abs() < r;
    }
    if past_start.abs() <= slack && from_start.hypot() < r || past_end.abs() <= slack && from_end.hypot() < r {
        return true;
    }
    // The curve less `p` as a0 + a1·t + a2·t² + a3·t³, and its dot product with its derivative: above
    // 0 where the curve moves away from `p`, below 0 where it comes closer.
    let c = curve(&piece.seg);
    let a0 = c.p0 - p;
    let a1 = 3.0 * (c.p1 - c.p0);
    let a2 = 3.0 * ((c.p2 - c.p1) - (c.p1 - c.p0));
    let a3 = (c.p3 - c.p0) - 3.0 * (c.p2 - c.p1);
    let leaving = [
        a0.dot(a1),
        2.0 * a0.dot(a2) + a1.dot(a1),
        3.0 * (a0.dot(a3) + a1.dot(a2)),
        4.0 * a1.dot(a3) + 2.0 * a2.dot(a2),
        5.0 * a2.dot(a3),
        3.0 * a3.dot(a3),
    ];
    // Taken from the handle, the value at the end is exactly 0 when the handle sits on the anchor.
    let at_end = -3.0 * from_end.dot(c.p3 - c.p2);
    sign_changes(&leaving, at_end).into_iter().any(|t| c.eval(t).distance(p) < r)
}

/// Where the polynomial with the coefficients `poly`, lowest power first, changes sign or touches 0
/// between 0 and 1, both left out. `at_one` is its value at 1.
fn sign_changes(poly: &[f64], at_one: f64) -> Vec<f64> {
    let [at_zero, higher @ ..] = poly else { return vec![] };
    if higher.is_empty() {
        return vec![];
    }
    let value = |t: f64| poly.iter().rev().fold(0.0, |sum, c| sum * t + c);
    // Between the places where its slope changes sign the polynomial only rises or only falls.
    let slope: Vec<f64> = (1u32..).zip(higher).map(|(power, c)| f64::from(power) * c).collect();
    let turns = sign_changes(&slope, slope.iter().sum());
    let mut found: Vec<f64> = turns.iter().copied().filter(|&t| value(t) == 0.0).collect();
    let stops: Vec<(f64, f64)> = [(0.0, *at_zero)].into_iter().chain(turns.iter().map(|&t| (t, value(t)))).chain([(1.0, at_one)]).collect();
    for run in stops.windows(2) {
        let ((mut lo, from), (mut hi, to)) = (run[0], run[1]);
        if from == 0.0 || to == 0.0 || (from > 0.0) == (to > 0.0) {
            continue;
        }
        for _ in 0..HALVINGS {
            let mid = (lo + hi) / 2.0;
            if (value(mid) > 0.0) == (from > 0.0) { lo = mid } else { hi = mid }
        }
        found.push((lo + hi) / 2.0);
    }
    found.sort_by(f64::total_cmp);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroked(svg: &str, join: Join, miter_limit: f64) -> Stroked {
        let path = PathData::from_bezpath(&kurbo::BezPath::from_svg(svg).unwrap());
        Stroked::new(&path.subpaths, join, miter_limit)
    }

    /// Points on the outer side of a right-angled corner at the origin, by how far they are along
    /// its middle: half way to the corner of a miter is where the bevel runs.
    #[test]
    fn a_bevel_and_a_miter_past_its_limit_stop_short_of_a_corners_round_reach() {
        const CORNER: &str = "M-50,0 L0,0 L0,50";
        let out = |by: f64| Point::new(by, -by);
        for (join, limit, reaches) in [(Join::Round, 4.0, true), (Join::Miter, 4.0, true), (Join::Miter, 1.2, false), (Join::Bevel, 4.0, false)] {
            let stroke = stroked(CORNER, join, limit);
            assert!(stroke.covers(out(4.9), 10.0), "{join:?} within the bevel");
            assert_eq!(stroke.covers(out(5.1), 10.0), reaches, "{join:?} with limit {limit} between the bevel and the round");
        }
    }

    #[test]
    fn the_corner_where_a_closed_path_starts_has_a_join_and_an_open_paths_ends_have_none() {
        const TRIANGLE: &str = "M0,0 L0,50 L-50,0";
        let (beside, outside) = (Point::new(3.0, 20.0), Point::new(3.0, -3.0));
        let open = stroked(TRIANGLE, Join::Round, 4.0);
        let closed = stroked(&format!("{TRIANGLE} Z"), Join::Round, 4.0);
        assert!(open.covers(beside, 10.0) && closed.covers(beside, 10.0));
        assert!(closed.covers(outside, 10.0) && !open.covers(outside, 10.0));
    }

    /// A loop of one curve starts and ends at its only corner.
    #[test]
    fn the_corner_of_a_loop_of_one_curve_has_a_join() {
        const LOOP: &str = "M0,0 C60,-60 60,60 0,0 Z";
        let outside = Point::new(-3.0, 0.0);
        assert!(stroked(LOOP, Join::Miter, 4.0).covers(outside, 10.0));
        assert!(!stroked(LOOP, Join::Miter, 1.0).covers(Point::new(-8.0, 0.0), 10.0));
    }

    /// The point is nearest the curve's end, past it, and beside the curve's other arm.
    #[test]
    fn a_curve_that_ends_near_a_point_covers_it_from_its_other_arm() {
        const HOOK: &str = "M0,0 C0,60 20,60 20,30";
        let p = Point::new(15.0, 25.0);
        let hook = stroked(HOOK, Join::Bevel, 4.0);
        assert!(hook.covers(p, 16.0));
        assert!(!hook.covers(p, 10.0));
    }

    /// A handle on its anchor, or a hair to its far side, is no turn of the curve beside a point.
    #[test]
    fn a_curve_with_a_handle_on_its_anchor_covers_nothing_past_that_end() {
        for svg in [
            "M0,0 C0,0 30,10 50,0",
            "M50,0 C30,10 0,0 0,0",
            "M0,0 C-0.0000001,0 30,10 50,0",
            "M50,0 C30,10 -0.0000001,0 0,0",
            "M0,0 C-0.0000000000001,0 30,10 50,0",
        ] {
            let curve = stroked(svg, Join::Bevel, 4.0);
            assert!(!curve.covers(Point::new(-3.0, 0.0), 10.0), "{svg}");
            assert!(curve.covers(Point::new(20.0, 0.0), 10.0), "{svg}");
        }
    }

    /// Beside a long side, a hair from an anchor that is no corner.
    #[test]
    fn a_point_almost_square_to_an_anchor_is_beside_the_side_it_is_on() {
        let side = stroked("M-1000,0 L0,0 L1000,0", Join::Bevel, 4.0);
        for x in [-1e-7, -1e-12, 0.0, 1e-12, 1e-7] {
            assert!(side.covers(Point::new(x, 0.5), 1.0), "{x} from the anchor");
        }
    }

    #[test]
    fn sign_changes_close_together_are_all_found() {
        // (t − 0.5)(t − 0.501)(t − 0.9)
        let poly = [-0.5 * 0.501 * 0.9, 0.5 * 0.501 + 0.5 * 0.9 + 0.501 * 0.9, -1.901, 1.0];
        let found = sign_changes(&poly, poly.iter().sum());
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.iter().zip([0.5, 0.501, 0.9]).all(|(t, want)| (t - want).abs() < 1e-9), "{found:?}");
    }
}
