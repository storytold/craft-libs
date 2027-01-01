//! A cut along a straight edge lies exactly on that edge, whatever curves it cuts.

use craft_geom::{Anchor, FillRule, PathData, SubPath, shapes};
use craft_pathops::*;
use kurbo::{Affine, Point, Rect, Vec2};

struct Rng(u64);

impl Rng {
    fn within(&mut self, lo: f64, hi: f64) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        lo + (hi - lo) * ((self.0 >> 11) as f64 / (1_u64 << 53) as f64)
    }
}

/// A circle of radius `r` around `c` with a round hole.
fn ring(c: Point, r: f64) -> Shape {
    let circle = |r: f64| shapes::ellipse(Rect::from_center_size(c, (2.0 * r, 2.0 * r))).subpaths;
    Shape::new(PathData::new([circle(r), circle(0.6 * r)].concat()), FillRule::EvenOdd, 1)
}

/// A rectangle whose left side runs along `line`, from its start to its end.
fn rect_beside((a, b): (Point, Point)) -> Shape {
    let out = Vec2::new(b.y - a.y, a.x - b.x);
    Shape::new(PathData::single(SubPath::polyline(&[a, b, b + out, a + out], true)), FillRule::NonZero, 2)
}

/// The segments of `path` that run along the line, as their ends.
fn along(path: &PathData, (a, b): (Point, Point)) -> Vec<[Anchor; 2]> {
    let d = (b - a).normalize();
    let near = |p: Point| (p - a).cross(d).abs() < 0.01;
    let segments = path.subpaths.iter().flat_map(|sp| (0..sp.segment_count()).map(|i| [sp.anchors[i], sp.anchors[(i + 1) % sp.anchors.len()]]));
    // Longer than a stretch of a curve that touches the line.
    segments
        .filter(|[p, q]| near(p.p) && near(q.p) && (q.p - p.p).dot(d).abs() > 0.5 && p.h_out.distance(p.p) + q.h_in.distance(q.p) < 1e-9)
        .collect()
}

/// Is `p` on the line: to the bit for an upright or level one, and else to the rounding of its coordinates?
fn is_on(p: Point, (a, b): (Point, Point)) -> bool {
    if a.x == b.x {
        p.x == a.x
    } else if a.y == b.y {
        p.y == a.y
    } else {
        let reach = [a, b].iter().flat_map(|q| [q.x.abs(), q.y.abs()]).fold(1.0, f64::max);
        (p - a).cross((b - a).normalize()).abs() <= 8.0 * f64::EPSILON * reach
    }
}

/// Rings cut by one side of a rectangle: the ring, the rectangle and the line of that side. `rings` gives how
/// far the center of each ring of radius 1 is across the side and along it.
fn cuts(rings: impl Fn(&mut Rng) -> (f64, f64)) -> Vec<(Shape, Shape, (Point, Point))> {
    let mut rng = Rng(41);
    let mut out = vec![];
    for (from, across) in [((882.7196, 931.8041), 5.4), ((-318.313, 77.77), 180.0), ((14_250.1, -9_020.7), 31.0)] {
        for side in [Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.6, 0.77), Vec2::new(-0.13, 0.98)] {
            for _ in 0..15 {
                let a = Point::from(from);
                let line = (a, a + side * across * 6.0);
                let (x, y) = rings(&mut rng);
                let c = a + side * across * (3.0 + y) + Vec2::new(side.y, -side.x) * x * across / side.hypot();
                out.push((ring(c, across), rect_beside(line), line));
            }
        }
    }
    out
}

/// Rings with the side anywhere across them.
fn anywhere() -> Vec<(Shape, Shape, (Point, Point))> {
    cuts(|rng| (rng.within(-0.95, 0.95), rng.within(-1.5, 1.5)))
}

/// Rings with the side a hair beside their middle, where their top and bottom anchors are, or beside where it
/// would touch the hole.
fn beside_anchors() -> Vec<(Shape, Shape, (Point, Point))> {
    cuts(|rng| {
        let hair = 10.0_f64.powf(rng.within(-9.0, -3.0)) * rng.within(-1.0, 1.0).signum();
        let at = if rng.within(0.0, 1.0) < 0.6 { 0.0 } else { 0.6 };
        (at + hair, rng.within(-1.5, 1.5))
    })
}

fn total_area(shapes: &[Shape]) -> f64 {
    shapes.iter().map(|s| area(&s.path, s.rule)).sum()
}

#[test]
fn every_operation_cuts_exactly_on_the_edge() {
    use PathfinderOp::*;
    for (ring, rect, line) in anywhere().into_iter().chain(beside_anchors()) {
        for op in [MinusFront, MinusBack, Intersect, Exclude, Divide, Trim, Merge, Crop, Outline] {
            let out = pathfinder(op, &[ring.clone(), rect.clone()]);
            let cut: Vec<[Anchor; 2]> = out.iter().flat_map(|s| along(&s.path, line)).collect();
            assert!(!cut.is_empty(), "{op:?} {line:?}");
            for a in cut.iter().flatten() {
                assert!(is_on(a.p, line), "{op:?}: {:?} is off {line:?}", a.p);
                // The far anchors carry no handle on the side of the edge.
                assert!(a.h_in == a.p || a.h_out == a.p, "{op:?}: {a:?}");
            }
        }
    }
}

#[test]
fn the_pieces_of_a_cut_share_their_points_and_unite_again() {
    for (ring, rect, line) in anywhere() {
        let whole = area(&ring.path, ring.rule);
        let inside = pathfinder(PathfinderOp::Intersect, &[ring.clone(), rect.clone()]);
        let outside = pathfinder(PathfinderOp::MinusFront, &[ring.clone(), rect.clone()]);
        assert!((total_area(&inside) + total_area(&outside) - whole).abs() <= 1e-6 * whole, "{line:?}");
        let faces = pathfinder(PathfinderOp::Divide, &[ring.clone(), rect]);
        let faces: Vec<Shape> = faces.into_iter().filter(|f| area(&f.path, f.rule) < 1.5 * whole).collect();
        let ends = |shapes: &[Shape]| {
            let mut ends: Vec<_> = shapes.iter().flat_map(|s| along(&s.path, line)).flatten().map(|a| (a.p.x.to_bits(), a.p.y.to_bits())).collect();
            ends.sort_unstable();
            ends.dedup();
            ends
        };
        assert_eq!(ends(&inside), ends(&outside), "{line:?}");
        let on =
            |f: &&Shape| (f.path.subpaths.iter().flat_map(|sp| &sp.anchors)).all(|a| (ring.path.bounds().unwrap().inflate(1e-3, 1e-3)).contains(a.p));
        assert_eq!(ends(&faces.iter().filter(on).cloned().collect::<Vec<_>>()), ends(&inside), "{line:?}");
        let halves: Vec<(&PathData, FillRule)> = inside.iter().chain(&outside).map(|s| (&s.path, s.rule)).collect();
        let united = try_unite_all(&halves).unwrap();
        assert_eq!(united.subpaths.len(), 2, "a ring and its hole again, {line:?}");
        assert!((area(&united, FillRule::EvenOdd) - whole).abs() <= 1e-6 * whole, "{line:?}");
    }
}

#[test]
fn a_second_cut_keeps_the_first_one_exact() {
    // The first cut leaves a solid cap, so the second cut crosses its straight edge in the middle.
    for (ring, rect, line) in cuts(|rng| (rng.within(0.7, 0.8), 0.0)) {
        let out = pathfinder(PathfinderOp::MinusFront, &[ring, rect]);
        // Across the first cut, through the middle of it.
        let across = Affine::rotate_about(0.4, line.0.midpoint(line.1));
        let second = (across * line.1, across * line.0);
        let again = pathfinder(PathfinderOp::MinusFront, &[out[0].clone(), rect_beside(second)]);
        let lines = [line, second];
        let edges = lines.map(|l| again.iter().flat_map(|s| along(&s.path, l)).collect::<Vec<_>>());
        assert!(edges.iter().all(|e| !e.is_empty()), "missing a cut along {lines:?}: {edges:?}");
        for (l, edges) in lines.into_iter().zip(edges) {
            for a in edges.iter().flatten() {
                assert!(is_on(a.p, l), "{:?} is off {l:?}", a.p);
            }
        }
    }
}

/// The tools that merge the faces of a cut sweep them again.
#[test]
fn merged_faces_stay_on_the_edge() {
    for (ring, rect, line) in anywhere() {
        let stack = [ring, rect];
        let built = shape_builder(&stack, false).regions;
        let divided = regions(&stack);
        let merger = FaceMerger::new(&stack);
        // The part of the ring inside the rectangle, merged with the rest of the rectangle.
        let of_rect: Vec<&Region> = divided.iter().filter(|r| r.sources.contains(&1)).collect();
        let of_ring: Vec<&Region> = divided.iter().filter(|r| r.sources.contains(&0)).collect();
        let merged = [merger.merge(&of_rect), merge_regions(&of_ring)];
        for path in built.iter().map(|r| &r.path).chain(&merged) {
            for a in along(path, line).iter().flatten() {
                assert!(is_on(a.p, line), "{:?} is off {line:?}", a.p);
            }
        }
        assert!(built.iter().any(|r| !along(&r.path, line).is_empty()));
        assert_eq!(merged[1].subpaths.len(), 2, "a ring and its hole again, {line:?}");
    }
}

/// The straight sides of an outlined stroke are edges of the outline that is swept.
#[test]
fn an_outlined_stroke_keeps_upright_sides_upright() {
    let mut rng = Rng(5);
    for _ in 0..40 {
        let x = rng.within(-900.0, 900.0);
        let mut path = ring(Point::new(x + rng.within(-20.0, 20.0), 40.0), 30.0).path;
        path.subpaths.push(SubPath::polyline(&[Point::new(x, -70.0), Point::new(x, 150.0)], false));
        let out = outline_stroke(&path, 6.0, Cap::Butt, Join::Miter, 4.0);
        for side in [x - 3.0, x + 3.0] {
            let cut = along(&out, (Point::new(side, 0.0), Point::new(side, 1.0)));
            assert!(!cut.is_empty());
            assert!(cut.iter().all(|[p, q]| p.p.x == q.p.x), "{cut:?}");
        }
    }
}

/// An edge that runs beside another one, further away than the sweep's tolerance, keeps its own place.
#[test]
fn edges_beside_each_other_stay_apart() {
    let line = |x: f64| (Point::new(x, 0.0), Point::new(x, 60.0));
    let (near, far) = (line(100.0), line(100.000_05));
    let mut taller = far;
    taller.1.y = 80.0;
    let stack = [ring(Point::new(103.0, 30.0), 20.0), rect_beside(near), rect_beside(taller)];
    let out = pathfinder(PathfinderOp::Divide, &stack);
    let bounds = stack[0].path.bounds().unwrap();
    let middle = near.0.x.midpoint(far.0.x);
    let (near_cuts, far_cuts): (Vec<_>, Vec<_>) = out
        .iter()
        .flat_map(|s| along(&s.path, near))
        .filter(|[p, q]| bounds.contains(p.p) && bounds.contains(q.p))
        .partition(|[p, q]| p.p.x.midpoint(q.p.x) < middle);
    for (cuts, line) in [(near_cuts, near), (far_cuts, far)] {
        assert!(!cuts.is_empty(), "{line:?}");
        assert!(cuts.iter().flatten().all(|a| a.p.x == line.0.x), "{cuts:?}");
    }
    let out = pathfinder(PathfinderOp::Unite, &stack[1..]);
    let xs: Vec<f64> = out[0].path.anchors().map(|(_, _, a)| a.p.x).filter(|x| (x - 100.0).abs() < 0.01).collect();
    assert!(xs.contains(&near.0.x) && xs.contains(&far.0.x) && xs.iter().all(|x| *x == near.0.x || *x == far.0.x), "{xs:?}");
}

/// Two paths that cross a hair beside an upright edge do not pull the edge to their crossing.
#[test]
fn an_outlined_edge_beside_a_crossing_stays_upright() {
    let beside = 100.0 + 1e-6;
    let quad = |c: [(f64, f64); 4], key| Shape::new(PathData::single(SubPath::polyline(&c.map(Point::from), true)), FillRule::NonZero, key);
    let edge = quad([(60.0, 0.0), (100.0, 0.0), (100.0, 80.0), (60.0, 80.0)], 1);
    // Corners that point at each other from the right and share only the tip.
    let up = quad([(beside, 40.0), (150.0, 10.0), (150.0, 30.0), (140.0, 35.0)], 2);
    let down = quad([(beside, 40.0), (150.0, 70.0), (150.0, 50.0), (140.0, 45.0)], 3);
    let out = pathfinder(PathfinderOp::Outline, &[edge, up, down]);
    let line = (Point::new(100.0, 0.0), Point::new(100.0, 80.0));
    let cut: Vec<[Anchor; 2]> = out.iter().flat_map(|s| along(&s.path, line)).collect();
    assert!(!cut.is_empty() && cut.iter().flatten().all(|a| a.p.x == 100.0), "{cut:?}");
}

/// An open line divides what it crosses, and each region and edge along it lies on it.
#[test]
fn an_open_line_divides_exactly_along_itself() {
    for (ring, _, line) in anywhere() {
        let whole = area(&ring.path, ring.rule);
        let open = Shape::new(PathData::single(SubPath::polyline(&[line.0, line.1], false)), FillRule::NonZero, 2);
        let stack = [ring, open];
        let (painted, _) = live_paint(&stack);
        let mapped = adjacency(&stack, DEFAULT_PRECISION).unwrap();
        let edges: Vec<&PathData> = mapped.edges.iter().filter(|e| e.sources.contains(&1)).map(|e| &e.path).collect();
        assert!(edges.len() >= 3, "{line:?}");
        let faces: Vec<&PathData> = painted.iter().map(|f| &f.path).collect();
        assert!(faces.iter().any(|f| !along(f, line).is_empty()));
        for a in faces.iter().chain(&edges).flat_map(|p| along(p, line)).flatten() {
            assert!(is_on(a.p, line), "{:?} is off {line:?}", a.p);
        }
        let divided = pathfinder(PathfinderOp::Divide, &stack);
        assert!((total_area(&divided) - whole).abs() <= 1e-6 * whole, "{line:?}");
        for a in divided.iter().flat_map(|s| along(&s.path, line)).flatten() {
            assert!(is_on(a.p, line), "Divide: {:?} is off {line:?}", a.p);
        }
    }
}

/// Points put on an upright or level line by its parameter are on it to the bit.
#[test]
fn points_and_stretches_of_a_line_stay_on_it() {
    use craft_pathops::addons::pathtools::{insert_at, slice};
    let corners = [(0.1, 0.7), (0.1, 90.3), (70.9, 90.3), (70.9, 0.7)].map(Point::from);
    let sp = SubPath::polyline(&corners, true);
    let on_side = |p: Point| corners.iter().any(|c| c.x == p.x || c.y == p.y);
    for t in (1..50).map(|k| f64::from(k) / 50.0) {
        let (cut, _) = insert_at(&sp, &[(0, t), (1, t), (2, t), (3, t)]);
        assert_eq!(cut.anchors.len(), 8);
        let pieces = (0..4).map(|seg| slice(&sp, (f64::from(seg) + 0.5 * t, f64::from(seg) + t)));
        for a in pieces.flat_map(|p| p.anchors.iter().copied().collect::<Vec<_>>()).chain(cut.anchors.iter().copied()) {
            assert!(on_side(a.p) && a.h_in == a.p && a.h_out == a.p, "{t}: {a:?}");
        }
    }
}

/// A stretch between anchors keeps their points and handles, even when the curve's formula overflows.
#[test]
fn a_stretch_between_anchors_keeps_their_points() {
    use craft_pathops::addons::pathtools::slice;
    let p = Point::new;
    let anchors = vec![
        Anchor::with_handles(p(0.0, 0.0), p(0.0, 0.0), p(0.0, 1e308)),
        Anchor::with_handles(p(1.0, 0.0), p(1.0, 1e308), p(1.0, 0.0)),
        Anchor::corner(p(9.0, 0.0)),
    ];
    let sp = SubPath::new(anchors, false);
    for (stretch, want) in [((0.0, 1.0), [p(0.0, 0.0), p(1.0, 0.0)]), ((1.0, 2.0), [p(1.0, 0.0), p(9.0, 0.0)])] {
        let piece = slice(&sp, stretch);
        let points: Vec<Point> = piece.anchors.iter().map(|a| a.p).collect();
        assert_eq!(points, want, "{stretch:?}");
        if stretch.0 == 0.0 {
            assert_eq!(piece.segment(0), sp.segment(0));
        }
    }
}

/// A path that fills nothing changes no union, also when one of its edges runs a hair beside an edge of another path.
#[test]
fn a_path_without_a_filled_area_leaves_the_union_of_the_others() {
    let quad = PathData::single(SubPath::polyline(&[(0.0, 0.0), (10.0, 9e-7), (10.0, 4.0), (0.0, 4.0)].map(Point::from), true));
    let rect = shapes::rectangle(Rect::new(-1.0, -4.0, 11.0, -3e-7)).subpaths;
    let twice = PathData::new([rect.clone(), rect].concat());
    let (alone, with) = ([(&quad, FillRule::NonZero)], [(&quad, FillRule::NonZero), (&twice, FillRule::EvenOdd)]);
    assert_eq!(unite_all(&with), unite_all(&alone));
    assert_eq!(try_unite_all(&with).unwrap(), try_unite_all(&alone).unwrap());
    assert!(try_unite_all(&with[1..]).unwrap().is_empty());
}

/// A curve that runs beside a line keeps its distance when the caller asks for a precision finer than that.
#[test]
fn a_fine_precision_keeps_a_curve_beside_a_line_apart() {
    let open = |bp: &str| Shape::new(PathData::from_bezpath(&kurbo::BezPath::from_svg(bp).unwrap()), FillRule::NonZero, 0);
    // Between the two level lines the curve is nearly straight and 0.0002 beside the upright one.
    let stack = [open("M0.0001,0 C0.000233,1 0.000233,2 0.0001,3"), open("M0,-1 L0,4"), open("M-1,1.499 L1,1.499"), open("M-1,1.501 L1,1.501")];
    let map = adjacency(&stack, 1e-6).unwrap();
    let curve = map.edges.iter().filter(|e| e.sources == [0]).flat_map(|e| e.path.anchors().map(|(_, _, a)| a.p)).collect::<Vec<_>>();
    let middle: Vec<Point> = curve.into_iter().filter(|p| (p.y - 1.5).abs() < 0.01).collect();
    assert!(middle.len() >= 4, "{middle:?}");
    assert!(middle.iter().all(|p| (p.x - 0.0002).abs() < 2e-5), "{middle:?}");
    // The ends of the upright line's own pieces are exactly on it at this precision too.
    let line = map.edges.iter().filter(|e| e.sources == [1]).flat_map(|e| e.path.anchors().map(|(_, _, a)| a.p.x)).collect::<Vec<_>>();
    assert!(line.len() >= 6 && line.iter().all(|x| *x == 0.0), "{line:?}");
}
