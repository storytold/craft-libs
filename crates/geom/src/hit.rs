//! Hit testing primitives.

use std::borrow::Cow;

use kurbo::{BezPath, ParamCurveNearest, PathEl, PathSeg, Point, Rect, Shape};

use crate::path::{FillRule, PathData};

/// Does the filled area of `path` cover all of `r` shrunk by `tol` on every side? Answered for one
/// convex polygon (a single subpath of straight segments), which covers the rect when it contains
/// its four corners; any other path gives `false`, so a caller treats it as not covering.
pub fn polygon_covers_rect(path: &BezPath, r: Rect, tol: f64) -> bool {
    let mut pts: Vec<Point> = Vec::new();
    for (i, el) in path.elements().iter().enumerate() {
        match *el {
            PathEl::MoveTo(p) if i == 0 => pts.push(p),
            PathEl::LineTo(p) if i > 0 => pts.push(p),
            PathEl::ClosePath if i > 0 => {}
            _ => return false,
        }
    }
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 {
        return false;
    }
    // Convex: every turn goes the same way (straight runs allowed).
    let n = pts.len();
    let mut sign = 0.0f64;
    let mut turning = 0.0f64;
    for i in 0..n {
        let (a, b, c) = (pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        let cross = (b - a).cross(c - b);
        turning += cross.atan2((b - a).dot(c - b));
        if cross.abs() <= 1e-9 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    // A simple convex polygon turns through exactly one full revolution; a star winds more.
    if (turning.abs() - std::f64::consts::TAU).abs() > 1e-6 {
        return false;
    }
    if sign == 0.0 {
        return false;
    }
    let inner = r.inflate(-tol, -tol);
    let path = closed(path);
    [Point::new(inner.x0, inner.y0), Point::new(inner.x1, inner.y0), Point::new(inner.x1, inner.y1), Point::new(inner.x0, inner.y1)]
        .into_iter()
        .all(|c| path.winding(c) != 0)
}

/// Is `p` inside the filled area of `path` under `rule`? Open subpaths are implicitly closed (as when filled).
pub fn fill_contains(path: &BezPath, rule: FillRule, p: Point) -> bool {
    let w = closed(path).winding(p);
    match rule {
        FillRule::NonZero => w != 0,
        FillRule::EvenOdd => w % 2 != 0,
    }
}

/// `path` with each open subpath closed by a straight line back to its start, the edge its fill
/// has. kurbo's winding leaves that edge out, so a point beside it counted as outside the fill:
/// an open path lost its fill clicks on that side (a reflection moved the edge to the other one).
fn closed(path: &BezPath) -> Cow<'_, BezPath> {
    // A drawing command straight after a ClosePath starts a subpath of its own: write its move out.
    let path = crate::bez::explicit_moves(path);
    let mut open = false;
    let mut needs = false;
    for el in path.elements() {
        match el {
            PathEl::MoveTo(_) => {
                needs |= open;
                open = true;
            }
            PathEl::ClosePath => open = false,
            _ => {}
        }
    }
    if !(needs || open) {
        return path;
    }
    let mut out = BezPath::new();
    let mut open = false;
    for &el in path.elements() {
        match el {
            PathEl::MoveTo(_) => {
                if open {
                    out.close_path();
                }
                open = true;
            }
            PathEl::ClosePath => open = false,
            _ => {}
        }
        out.push(el);
    }
    if open {
        out.close_path();
    }
    Cow::Owned(out)
}

/// Distance from `p` to the nearest point on the path outline.
pub fn distance_to_outline(path: &BezPath, p: Point) -> f64 {
    path.segments().map(|s| nearest_distance_sq(s, p)).fold(f64::INFINITY, f64::min).sqrt()
}

/// Is `p` within `tol` of the path's stroke of width `width`?
pub fn stroke_contains(path: &BezPath, width: f64, tol: f64, p: Point) -> bool {
    let radius = width / 2.0 + tol;
    if !path.bounding_box().inflate(radius, radius).contains(p) {
        return false;
    }
    if !radius.is_finite() {
        return distance_to_outline(path, p) <= radius;
    }

    // Keep candidates whose squared distance could underflow near a zero radius.
    let search_radius = radius.max(f64::MIN_POSITIVE.sqrt());
    path.segments().any(|segment| !curve_outside_reach(segment, p, search_radius) && nearest_distance_sq(segment, p).sqrt() <= radius)
}

// A Bézier stays inside the bounds of its control points. A line projection is
// already cheap, so only check the bounds before running a curve solver.
fn curve_outside_reach(segment: PathSeg, p: Point, radius: f64) -> bool {
    let bounds = match segment {
        PathSeg::Line(_) => return false,
        PathSeg::Quad(q) => Rect::from_points(q.p0, q.p1).union_pt(q.p2),
        PathSeg::Cubic(c) => Rect::from_points(c.p0, c.p1).union_pt(c.p2).union_pt(c.p3),
    };
    outside_axis(p.x, radius, bounds.x0, bounds.x1) || outside_axis(p.y, radius, bounds.y0, bounds.y1)
}

fn outside_axis(p: f64, radius: f64, low: f64, high: f64) -> bool {
    // Leave room for rounding in the curve evaluation and the distance comparison.
    let scale = p.abs().max(low.abs()).max(high.abs()).max(radius);
    let padded = radius + 8.0 * f64::EPSILON * scale;
    p < low - padded || p > high + padded
}

fn nearest_distance_sq(segment: PathSeg, p: Point) -> f64 {
    #[cfg(test)]
    OUTLINE_NEAREST_CALLS.with(|count| count.set(count.get() + 1));
    segment.nearest(p, 1e-9).distance_sq
}

#[cfg(test)]
thread_local! {
    static OUTLINE_NEAREST_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Does the path touch the rect: an anchor inside it, or a segment crossing its edges? Used for
/// marquee selection, which (as in Illustrator) needs the path itself: a rect wholly inside a
/// filled shape doesn't touch it, so a marquee drawn over a background picks only what is on it
/// (#1103).
pub fn intersects_rect(path: &PathData, r: Rect) -> bool {
    // The control box holds every anchor and segment, and the path keeps it measured, so a path
    // whose control box lies wholly apart from the rect misses it without measuring its segments.
    // The test is strict: a control box that only touches the rect, or has no area, goes on to the
    // exact checks below.
    let Some(c) = path.control_bounds() else { return false };
    let r = r.abs();
    if c.x1 < r.x0 || r.x1 < c.x0 || c.y1 < r.y0 || r.y1 < c.y0 {
        return false;
    }
    let Some(b) = path.bounds() else { return false };
    let degenerate = |x: Rect| x.width() == 0.0 || x.height() == 0.0;
    if b.intersect(r).area() <= 0.0 && !degenerate(b) && !degenerate(r) {
        return false;
    }
    // Any anchor inside?
    if path.anchors().any(|(_, _, a)| r.contains(a.p)) {
        return true;
    }
    // Any segment crossing the rect edges?
    let edges = [
        kurbo::Line::new((r.x0, r.y0), (r.x1, r.y0)),
        kurbo::Line::new((r.x1, r.y0), (r.x1, r.y1)),
        kurbo::Line::new((r.x1, r.y1), (r.x0, r.y1)),
        kurbo::Line::new((r.x0, r.y1), (r.x0, r.y0)),
    ];
    path.path_segments().any(|seg| edges.iter().any(|e| !seg.intersect_line(*e).is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    #[test]
    fn polygon_covers_rect_only_for_convex_polygons_around_it() {
        let page = Rect::new(0.0, 0.0, 100.0, 100.0);
        let poly = |pts: &[(f64, f64)]| {
            let mut b = BezPath::new();
            b.move_to(pts[0]);
            for &p in &pts[1..] {
                b.line_to(p);
            }
            b.close_path();
            b
        };
        assert!(polygon_covers_rect(&poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]), page, 0.01));
        let mut open = poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
        assert_eq!(open.pop(), Some(PathEl::ClosePath));
        assert!(polygon_covers_rect(&open, page, 0.01), "an open polygon covers the same area as its implicitly closed fill");
        assert!(polygon_covers_rect(&poly(&[(50.0, -60.0), (160.0, 50.0), (50.0, 160.0), (-60.0, 50.0)]), page, 0.01), "turned, around it");
        // The page's bounding box, but its corners are cut away.
        assert!(!polygon_covers_rect(&poly(&[(50.0, 0.0), (100.0, 50.0), (50.0, 100.0), (0.0, 50.0)]), page, 0.01));
        // Contains the corners but notches into the page: not convex.
        assert!(!polygon_covers_rect(&poly(&[(-1.0, -1.0), (101.0, -1.0), (101.0, 101.0), (50.0, 40.0), (-1.0, 101.0)]), page, 0.01));
        // Curves and several subpaths aren't judged.
        assert!(!polygon_covers_rect(&kurbo::Circle::new((50.0, 50.0), 200.0).to_path(0.1), page, 0.01));
        let mut two = poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
        two.extend(poly(&[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)]));
        assert!(!polygon_covers_rect(&two, page, 0.01));
        assert!(!polygon_covers_rect(&BezPath::new(), page, 0.01));
    }

    #[test]
    fn fill_and_stroke() {
        let p = shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0)).to_bezpath();
        assert!(fill_contains(&p, FillRule::NonZero, Point::new(5.0, 5.0)));
        assert!(!fill_contains(&p, FillRule::NonZero, Point::new(15.0, 5.0)));
        assert!(stroke_contains(&p, 2.0, 0.0, Point::new(10.5, 5.0)));
        assert!(!stroke_contains(&p, 2.0, 0.0, Point::new(12.0, 5.0)));
    }

    #[test]
    fn stroke_hit_skips_distant_curves_without_changing_results() {
        let mut path = BezPath::new();
        for i in 0..96 {
            let x = f64::from(i) * 16.0;
            path.move_to((x, 0.0));
            path.curve_to((x + 1.0, 4.0), (x + 2.0, -4.0), (x + 3.0, 0.0));
        }
        path.move_to((512.0, 0.0));
        path.quad_to((513.0, 4.0), (514.0, 0.0));

        for (point, expected_hit, expected_calls) in [(Point::new(512.0, 0.0), true, 1), (Point::new(520.0, 0.0), false, 0)] {
            assert_eq!(distance_to_outline(&path, point) <= 0.5, expected_hit);
            assert!(path.bounding_box().contains(point));
            OUTLINE_NEAREST_CALLS.with(|count| count.set(0));
            assert_eq!(stroke_contains(&path, 0.0, 0.5, point), expected_hit);
            assert_eq!(OUTLINE_NEAREST_CALLS.with(std::cell::Cell::get), expected_calls);
        }

        assert_stroke_hits_at_cutoff();
    }

    fn assert_stroke_hits_at_cutoff() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((0.0, 0.0));
        path.quad_to((4.0, 8.0), (8.0, 0.0));
        path.curve_to((12.0, 8.0), (16.0, -4.0), (20.0, 0.0));
        path.close_path();
        path.move_to((2.0, -3.0));
        path.line_to((2.0, -3.0));

        for transform in [kurbo::Affine::IDENTITY, kurbo::Affine::new([-2.0, 1.0, 0.0, 1.0, 10.0, 1e8])] {
            let transformed = transform * path.clone();
            for x in -2..23 {
                for y in -5..9 {
                    let point = transform * Point::new(f64::from(x), f64::from(y));
                    let distance = distance_to_outline(&transformed, point);
                    for radius in [distance.next_down(), distance, distance.next_up(), 0.0, 1.5] {
                        let inside = transformed.bounding_box().inflate(radius, radius).contains(point);
                        assert_eq!(stroke_contains(&transformed, 0.0, radius, point), inside && distance <= radius, "{point:?}, {radius}");
                    }
                }
            }
        }
    }

    #[test]
    fn evenodd_hole() {
        let mut outer = shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0));
        outer.subpaths.extend(shapes::rectangle(Rect::new(3.0, 3.0, 7.0, 7.0)).subpaths);
        let bp = outer.to_bezpath();
        assert!(!fill_contains(&bp, FillRule::EvenOdd, Point::new(5.0, 5.0)));
        assert!(fill_contains(&bp, FillRule::NonZero, Point::new(5.0, 5.0)));
        assert!(fill_contains(&bp, FillRule::EvenOdd, Point::new(1.0, 5.0)));
    }

    /// An open path fills as if closed by a straight line back to its start, and is hit there,
    /// whichever side that line falls on (a reflected open path lost its fill clicks).
    #[test]
    fn open_paths_fill_as_closed_on_either_side() {
        // A filled sliver left open by a deleted anchor; its closing line runs down its left side.
        let open = BezPath::from_svg(
            "M86.311 69.612C100.544 78.261 110.506 88.64 110.506 100.748C110.506 111.127 100.544 118.046 86.311 118.046C93.214 102.045 91.407 102.403 91.407 97.61",
        )
        .unwrap();
        let mut closed = open.clone();
        closed.close_path();
        for p in [Point::new(100.0, 100.0), Point::new(95.0, 85.0), Point::new(92.0, 112.0)] {
            assert!(closed.winding(p) != 0, "{p:?} is inside the closed sliver");
            assert!(fill_contains(&open, FillRule::NonZero, p), "{p:?}: the open sliver's fill");
            assert!(fill_contains(&open, FillRule::EvenOdd, p), "{p:?}: even-odd too");
        }
        assert!(!fill_contains(&open, FillRule::NonZero, Point::new(80.0, 100.0)), "left of the closing line");
        // Mirrored, the closing line is on the other side: still filled.
        let flipped = kurbo::Affine::new([-1.0, 0.0, 0.0, 1.0, 200.0, 0.0]) * open.clone();
        assert!(fill_contains(&flipped, FillRule::NonZero, Point::new(100.0, 100.0)));
        // Two open subpaths: each closes on its own.
        let mut two = open.clone();
        two.extend(kurbo::Affine::translate((0.0, 100.0)) * open.clone());
        assert!(fill_contains(&two, FillRule::NonZero, Point::new(100.0, 100.0)) && fill_contains(&two, FillRule::NonZero, Point::new(100.0, 200.0)));
    }

    #[test]
    fn subpath_continuing_after_close_path_fills_as_closed() {
        // A square closed with Z, then lines straight on: they start a subpath at the square's start
        // (0, 0), left open. Its fill is the triangle (0, 0), (-10, 0), (-10, 10).
        let mut bp = BezPath::new();
        bp.move_to((0.0, 0.0));
        bp.line_to((10.0, 0.0));
        bp.line_to((10.0, 10.0));
        bp.line_to((0.0, 10.0));
        bp.close_path();
        bp.line_to((-10.0, 0.0));
        bp.line_to((-10.0, 10.0));
        for rule in [FillRule::NonZero, FillRule::EvenOdd] {
            assert!(fill_contains(&bp, rule, Point::new(5.0, 5.0)), "{rule:?}: the square");
            assert!(fill_contains(&bp, rule, Point::new(-8.0, 2.0)), "{rule:?}: the continuation's fill");
            assert!(!fill_contains(&bp, rule, Point::new(-2.0, 8.0)), "{rule:?}: beyond its closing edge");
        }
    }

    #[test]
    fn marquee() {
        let p = shapes::ellipse(Rect::new(0.0, 0.0, 10.0, 10.0));
        assert!(intersects_rect(&p, Rect::new(-1.0, 4.0, 1.0, 6.0)));
        assert!(!intersects_rect(&p, Rect::new(20.0, 20.0, 30.0, 30.0)));
        // corner region of the bbox that misses the ellipse outline
        assert!(!intersects_rect(&p, Rect::new(0.0, 0.0, 0.5, 0.5)));
        // Wholly inside the shape, touching neither its anchors nor its outline (#1103).
        assert!(!intersects_rect(&p, Rect::new(4.0, 4.0, 6.0, 6.0)));
        // Around the whole shape.
        assert!(intersects_rect(&p, Rect::new(-1.0, -1.0, 11.0, 11.0)));
        // crossing a line
        let l = shapes::line(Point::new(0.0, 0.0), Point::new(10.0, 10.0));
        assert!(intersects_rect(&l, Rect::new(4.0, 0.0, 6.0, 10.0)));
    }

    #[test]
    fn marquee_hit_is_independent_of_corner_order() {
        let crossing = shapes::line(Point::new(-2.0, 2.0), Point::new(12.0, 8.0));
        let inside = shapes::rectangle(Rect::new(2.0, 2.0, 8.0, 8.0));
        let outside = shapes::rectangle(Rect::new(12.0, 2.0, 14.0, 8.0));
        let touching = shapes::line(Point::new(-2.0, 5.0), Point::new(0.0, 5.0));
        let edge_only = shapes::rectangle(Rect::new(-4.0, 2.0, 0.0, 8.0));
        for r in [Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(10.0, 0.0, 0.0, 10.0), Rect::new(0.0, 10.0, 10.0, 0.0), Rect::new(10.0, 10.0, 0.0, 0.0)]
        {
            assert!(intersects_rect(&crossing, r), "crossing: {r:?}");
            assert!(intersects_rect(&inside, r), "inside: {r:?}");
            assert!(!intersects_rect(&outside, r), "outside: {r:?}");
            assert!(intersects_rect(&touching, r), "line endpoint on edge: {r:?}");
            assert!(!intersects_rect(&edge_only, r), "nondegenerate bounds only share an edge: {r:?}");
        }
    }

    #[test]
    fn marquee_degenerate_rect() {
        let p = shapes::rectangle(Rect::new(0.0, 0.0, 10.0, 10.0));
        // zero-height / zero-width marquee crossing the shape
        for r in [Rect::new(-5.0, 5.0, 15.0, 5.0), Rect::new(15.0, 5.0, -5.0, 5.0), Rect::new(5.0, -5.0, 5.0, 15.0), Rect::new(5.0, 15.0, 5.0, -5.0)]
        {
            assert!(intersects_rect(&p, r), "crossing: {r:?}");
        }
        // zero-height marquee missing it
        assert!(!intersects_rect(&p, Rect::new(20.0, 5.0, 30.0, 5.0)));
    }

    /// A marquee that lies apart from a path's control box misses it without measuring the path's
    /// segments. One that reaches the control box but not the curve is still judged on the curve.
    #[test]
    fn marquee_apart_from_the_control_box_measures_no_segment() {
        let p = shapes::ellipse(Rect::new(0.0, 0.0, 10.0, 10.0));
        let measured = crate::path::measured_segments;
        let before = measured();
        assert!(!intersects_rect(&p, Rect::new(20.0, 20.0, 30.0, 30.0)));
        assert!(!intersects_rect(&p, Rect::new(-30.0, 4.0, -20.0, 6.0)));
        assert_eq!(measured(), before, "a marquee apart from the control box measures nothing");
        // A curve whose handle reaches into the marquee while the curve stays below it.
        use crate::path::{Anchor, SubPath};
        let arch = PathData::new(vec![SubPath::new(
            vec![
                Anchor::with_handles(Point::new(0.0, 0.0), Point::new(0.0, 0.0), Point::new(0.0, 40.0)),
                Anchor::with_handles(Point::new(10.0, 0.0), Point::new(10.0, 40.0), Point::new(10.0, 0.0)),
            ],
            false,
        )]);
        assert!(!intersects_rect(&arch, Rect::new(-1.0, 35.0, 11.0, 39.0)), "the curve peaks at y 30");
        assert!(measured() > before, "a marquee inside the control box measures the curve");
        assert!(intersects_rect(&arch, Rect::new(4.0, 25.0, 6.0, 35.0)), "a marquee across the peak");
    }
}

#[cfg(test)]
mod regress_tests {
    use super::*;
    use kurbo::{CubicBez, ParamCurve};

    /// A cubic whose handles sit on its anchors on one side (cusp-like): points on the curve are
    /// at distance ~0 (proptest regression).
    #[test]
    fn nearest_on_degenerate_cubic() {
        let c = CubicBez::new(
            (131.69052599341336, 172.64518298885875),
            (104.00879084385166, 172.64518298885875),
            (145.71215277397286, 141.82358989609716),
            (131.4188160942415, 162.38678549385997),
        );
        let mut bp = BezPath::new();
        bp.move_to(c.p0);
        bp.curve_to(c.p1, c.p2, c.p3);
        let worst = (0..=200).map(|i| distance_to_outline(&bp, c.eval(i as f64 / 200.0))).fold(0.0, f64::max);
        assert!(worst < 1e-6, "{worst}");
    }

    #[test]
    fn polygon_covers_rect_rejects_self_intersecting_star() {
        let mut b = BezPath::new();
        for k in 0..5 {
            let a = (-90.0 + 144.0 * k as f64).to_radians();
            let p = Point::new(100.0 * a.cos(), 100.0 * a.sin());
            if k == 0 {
                b.move_to(p);
            } else {
                b.line_to(p);
            }
        }
        b.close_path();
        assert!(!polygon_covers_rect(&b, Rect::new(-55.0, -20.0, 55.0, 78.0), 0.01));
    }
}
