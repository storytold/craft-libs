use super::*;
use craft_geom::{Rect, shapes};
use proptest::prelude::*;

/// Sparse crossings add, compare and read like the dense counts they stand for.
#[test]
fn crossings_are_sparse_counts() {
    let mut c = Crossings::single(7, true);
    c += Crossings::single(2, false);
    c += Crossings::single(7, true);
    assert_eq!((c.get(14), c.get(5), c.get(15), c.get(0)), (2, 1, 0, 0));
    assert_eq!(c.0.len(), 2, "only the slots that aren't 0");
    assert_eq!(*c.of_tag(7).0, [(14, 2)]);
    // Copies share one list until one of them changes.
    let before = c.clone();
    assert!(std::rc::Rc::ptr_eq(&before.0, &c.0));
    c += Crossings::single(3, true);
    assert_eq!((*before.0).as_slice(), [(5, 1), (14, 2)]);
    assert_eq!((*c.0).as_slice(), [(5, 1), (6, 1), (14, 2)]);
    let c = before;
    assert_eq!(Crossings::single(2, false) + Crossings::single(7, true) + Crossings::single(7, true), c);
    assert_eq!(Crossings::default() + Crossings::default(), Crossings::default());
}

#[test]
fn polar_grid_spokes_divide_the_outer_ring_without_gap_detection() {
    for (width, height, skew) in [(890.82, 890.82, 0.0), (890.82, 500.0, 12.0)] {
        let grid = shapes::polar_grid(Rect::new(0.0, 0.0, width, height), (0, 0.0), (30, skew), false);
        let shapes: Vec<_> = grid.into_iter().enumerate().map(|(i, path)| Shape::new(path, FillRule::NonZero, i as u64)).collect();
        let (regions, _) = live_paint(&shapes);
        assert_eq!(regions.len(), 30, "{width} × {height}, skew {skew}");
    }
}

fn line(a: (f64, f64), b: (f64, f64), key: u64) -> Shape {
    Shape::new(PathData::single(SubPath::polyline(&[Point::new(a.0, a.1), Point::new(b.0, b.1)], false)), FillRule::NonZero, key)
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64, key: u64) -> Shape {
    Shape::new(shapes::rectangle(Rect::new(x0, y0, x1, y1)), FillRule::NonZero, key)
}

#[test]
fn overlapping_thin_trapezoids_stay_within_the_closed_gap_work_limit() {
    let shapes: Vec<_> = (0_u32..450)
        .map(|i| {
            let height = 1.0 + f64::from(i) / 449.0;
            let outline = poly(&[(100.0, 0.0), (101.0, height), (0.0, height), (0.0, 0.0)], true);
            Shape::new(PathData::single(outline), FillRule::NonZero, u64::from(i))
        })
        .collect();
    assert_eq!(try_find_gaps(&shapes, 3.0), Ok(vec![]));
}

fn area(r: &Region) -> f64 {
    signed_area(&r.path.to_bezpath())
}

fn at(faces: &[Region], x: f64, y: f64) -> Vec<&Region> {
    faces.iter().filter(|f| f.contains(Point::new(x, y))).collect()
}

#[test]
fn crossing_lines_enclose_a_face() {
    // Three lines crossing pairwise, their ends sticking out: one triangle.
    let s = [line((0.0, 0.0), (100.0, 100.0), 0), line((100.0, 0.0), (0.0, 100.0), 1), line((-10.0, 80.0), (110.0, 80.0), 2)];
    let (faces, edges) = live_paint(&s);
    assert_eq!(faces.len(), 1, "{faces:?}");
    let f = &faces[0];
    assert!((area(f) - 900.0).abs() < 1e-6, "triangle (20,80) (50,50) (80,80): {}", area(f));
    assert!(f.sources.is_empty(), "nothing fills it yet");
    assert_eq!(f.path.subpaths.len(), 1);
    assert_eq!(f.path.subpaths[0].anchors.len(), 3, "the loose ends are not part of it");
    // Each line is cut where the others cross it: 3 + 3 + 3 pieces.
    assert_eq!(edges.len(), 9);
    assert_eq!(edges.iter().filter(|e| e.key == 2).count(), 3);
}

fn open(points: &[(f64, f64)], key: u64) -> Shape {
    let pts: Vec<Point> = points.iter().map(|&(x, y)| Point::new(x, y)).collect();
    Shape::new(PathData::single(SubPath::polyline(&pts, false)), FillRule::NonZero, key)
}

#[test]
fn gap_detection_closes_a_square_drawn_with_a_gap() {
    // One open path round a square, its end 2 pt short of its start.
    let s = [open(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (0.0, 2.0)], 0)];
    assert!(live_paint(&s).0.is_empty(), "paint leaks through the gap");
    let (faces, edges, gaps) = live_paint_with_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let g = gaps[0];
    assert!(g[0].distance(Point::new(0.0, 0.0)) < 1e-9 && g[1].distance(Point::new(0.0, 2.0)) < 1e-6, "{g:?}");
    assert_eq!(faces.len(), 1, "{faces:?}");
    assert!((area(&faces[0]) - 10000.0).abs() < 1e-6, "{}", area(&faces[0]));
    assert_eq!(edges, live_paint(&s).1, "the gap adds no edge");
    // A gap wider than the size stays open.
    let (faces, _, gaps) = live_paint_with_gaps(&s, 1.5);
    assert!(faces.is_empty() && gaps.is_empty());
}

#[test]
fn gaps_close_to_curves_and_between_paths() {
    // A line across a circle, each end 2 pt short of it: the circle splits in two.
    let circle = Shape::new(shapes::ellipse(Rect::new(50.0, 0.0, 150.0, 100.0)), FillRule::NonZero, 0);
    let s = [circle, line((52.0, 50.0), (148.0, 50.0), 1)];
    assert_eq!(live_paint(&s).0.len(), 1);
    let (faces, _, gaps) = live_paint_with_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 2, "{gaps:?}");
    for g in &gaps {
        assert!((g[0].distance(g[1]) - 2.0).abs() < 1e-6, "{g:?}");
    }
    assert_eq!(faces.len(), 2, "{faces:?}");
    assert_eq!(at(&faces, 100.0, 25.0).len(), 1);
    assert_eq!(at(&faces, 100.0, 75.0).len(), 1);
    // Four lines round a square whose corners miss by 1 pt: the gaps are listed once each.
    let s = [
        line((0.0, 0.0), (99.0, 0.0), 0),
        line((100.0, 1.0), (100.0, 99.0), 1),
        line((99.0, 100.0), (1.0, 100.0), 2),
        line((0.0, 99.0), (0.0, 1.0), 3),
    ];
    let (faces, _, gaps) = live_paint_with_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 4, "{gaps:?}");
    assert_eq!(faces.len(), 1, "{faces:?}");
    // One curve that comes back round to 2 pt from its start.
    let mut bp = BezPath::new();
    bp.move_to((0.0, 0.0));
    bp.curve_to((100.0, 0.0), (100.0, 100.0), (0.0, 2.0));
    let s = [Shape::new(PathData::from_bezpath(&bp), FillRule::NonZero, 0)];
    let (faces, _, gaps) = live_paint_with_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!((gaps[0][0].distance(gaps[0][1]) - 2.0).abs() < 1e-9, "{gaps:?}");
    assert_eq!(faces.len(), 1, "{faces:?}");
    // A line far longer than the gap, and many lines far from each other.
    let mut s = vec![line((0.0, 0.0), (100000.0, 0.0), 0), line((50000.0, 2.0), (50000.0, 100.0), 1)];
    s.extend((0..2000).map(|k| {
        let (x, y) = (f64::from(k % 50) * 40.0, 1000.0 + f64::from(k / 50) * 40.0);
        line((x, y), (x + 10.0, y), 2)
    }));
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0][0].distance(Point::new(50000.0, 2.0)) < 1e-9 && gaps[0][1].distance(Point::new(50000.0, 0.0)) < 1e-9, "{gaps:?}");
    // Paths far from the origin: one gap between two loose ends, listed once.
    let s = [line((1e20, 0.0), (1e20, 100.0), 0), line((1e20, 102.0), (1e20, 200.0), 1)];
    assert_eq!(find_gaps(&s, 3.0).len(), 1, "{:?}", find_gaps(&s, 3.0));
    // 3,200 vertical lines at x = 1e20, 2 pt apart end to end: each keeps its own cells, so every
    // gap is found within the work budget.
    let s: Vec<Shape> = (0..3200u32).map(|i| line((1e20, 100.0 * f64::from(i)), (1e20, 100.0 * f64::from(i) + 98.0), u64::from(i))).collect();
    assert_eq!(try_find_gaps(&s, 3.0).map(|g| g.len()), Ok(3199));
}

#[test]
fn overshoots_and_joined_ends_are_no_gaps() {
    // Ends that cross a line just before they stop, square to it and at 30 degrees.
    let t = 30f64.to_radians();
    let s = [
        line((-10.0, 0.0), (110.0, 0.0), 0),
        line((20.0, 100.0), (20.0, -1.0), 1),
        line((80.0 + 100.0 * t.cos(), 100.0 * t.sin()), (80.0 - t.cos(), -t.sin()), 2),
    ];
    assert!(find_gaps(&s, 3.0).is_empty(), "{:?}", find_gaps(&s, 3.0));
    // An end on another path, or on its own, is joined there.
    let s = [line((0.0, 0.0), (100.0, 0.0), 0), line((50.0, 0.0), (50.0, 100.0), 1)];
    assert!(find_gaps(&s, 3.0).is_empty(), "{:?}", find_gaps(&s, 3.0));
    // Another path 2 pt away does not make a gap from the joined end.
    let s = [line((0.0, 0.0), (100.0, 0.0), 0), line((50.0, 0.0), (50.0, 100.0), 1), line((40.0, -2.0), (60.0, -2.0), 2)];
    let gaps = find_gaps(&s, 3.0);
    assert!(!gaps.is_empty() && gaps.iter().all(|g| g[0].distance(Point::new(50.0, 0.0)) > 1e-9), "{gaps:?}");
    let six = [open(&[(0.0, 0.0), (0.0, 100.0), (50.0, 100.0), (50.0, 50.0), (0.0, 50.0)], 0)];
    assert!(find_gaps(&six, 3.0).is_empty(), "{:?}", find_gaps(&six, 3.0));
    // Sizes that are not a length find nothing.
    let square = [open(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (0.0, 2.0)], 0)];
    for size in [0.0, -3.0, f64::NAN, f64::INFINITY] {
        assert!(find_gaps(&square, size).is_empty(), "{size}");
    }
}

#[test]
fn a_grid_of_lines_makes_its_cells() {
    let mut s = vec![];
    for k in 0..4 {
        let v = f64::from(k) * 10.0;
        s.push(line((v, -5.0), (v, 35.0), 0));
        s.push(line((-5.0, v), (35.0, v), 1));
    }
    let (faces, _) = live_paint(&s);
    assert_eq!(faces.len(), 9);
    assert!(faces.iter().all(|f| (area(f) - 100.0).abs() < 1e-6));
    assert_eq!(at(&faces, 15.0, 15.0).len(), 1);
}

#[test]
fn a_line_across_a_shape_splits_it() {
    let s = [rect(0.0, 0.0, 100.0, 50.0, 7), line((40.0, -20.0), (60.0, 70.0), 8)];
    let (faces, edges) = live_paint(&s);
    assert_eq!(faces.len(), 2);
    assert!(faces.iter().all(|f| f.sources == [0]), "both halves keep the rectangle's fill");
    assert!((faces.iter().map(area).sum::<f64>() - 5000.0).abs() < 1e-6);
    assert_eq!(at(&faces, 10.0, 25.0).len(), 1);
    assert_eq!(at(&faces, 90.0, 25.0).len(), 1);
    // The rectangle's outline in two pieces, the line in three.
    assert_eq!(edges.iter().filter(|e| e.key == 7).count(), 2);
    assert_eq!(edges.iter().filter(|e| e.key == 8).count(), 3);
}

#[test]
fn overlapping_shapes_keep_their_coverage() {
    let s = [rect(0.0, 0.0, 100.0, 100.0, 0), rect(50.0, 0.0, 150.0, 100.0, 1)];
    let (faces, _) = live_paint(&s);
    assert_eq!(faces.len(), 3);
    assert_eq!(at(&faces, 25.0, 50.0)[0].sources, [0]);
    assert_eq!(at(&faces, 75.0, 50.0)[0].sources, [0, 1]);
    assert_eq!(at(&faces, 125.0, 50.0)[0].sources, [1]);
    // Same faces as the Pathfinder regions.
    let regions = crate::regions(&s);
    assert_eq!(regions.len(), 3);
    for f in &faces {
        assert!(regions.iter().any(|r| r.sources == f.sources && (area(r).abs() - area(f)).abs() < 1e-6));
    }
}

#[test]
fn a_closed_loop_of_lines_inside_a_shape_is_a_hole_and_a_face() {
    let mut s = vec![rect(0.0, 0.0, 100.0, 100.0, 0)];
    let sq = [(40.0, 40.0), (60.0, 40.0), (60.0, 60.0), (40.0, 60.0), (40.0, 40.0)];
    for w in sq.windows(2) {
        s.push(line(w[0], w[1], 1));
    }
    // A loose line inside: no face of its own, no hole.
    s.push(line((10.0, 10.0), (20.0, 20.0), 2));
    let (faces, _) = live_paint(&s);
    assert_eq!(faces.len(), 2, "{faces:?}");
    let outer = at(&faces, 5.0, 5.0);
    assert_eq!(outer.len(), 1);
    assert_eq!(outer[0].path.subpaths.len(), 2, "the inner square is a hole in it");
    assert!((area(outer[0]) - 9600.0).abs() < 1e-6);
    let inner = at(&faces, 50.0, 50.0);
    assert_eq!(inner.len(), 1, "the hole doesn't count as the outer face");
    assert_eq!(inner[0].sources, [0], "the rectangle fills it");
    assert!((area(inner[0]) - 400.0).abs() < 1e-6);
}

#[test]
fn an_area_enclosed_by_shapes_is_an_unfilled_face() {
    // A frame of four bars around a 50 × 50 gap.
    let s = [rect(0.0, 0.0, 70.0, 10.0, 0), rect(0.0, 60.0, 70.0, 70.0, 0), rect(0.0, 0.0, 10.0, 70.0, 0), rect(60.0, 0.0, 70.0, 70.0, 0)];
    let (faces, _) = live_paint(&s);
    let gap = at(&faces, 35.0, 35.0);
    assert_eq!(gap.len(), 1);
    assert!(gap[0].sources.is_empty());
    assert!((area(gap[0]) - 2500.0).abs() < 1e-6);
}

#[test]
fn curves_and_a_circle_crossed_by_a_line() {
    let circle = Shape::new(shapes::ellipse(Rect::new(0.0, 0.0, 100.0, 100.0)), FillRule::NonZero, 0);
    let (faces, edges) = live_paint(&[circle, line((-10.0, 50.0), (110.0, 50.0), 1)]);
    assert_eq!(faces.len(), 2);
    for f in &faces {
        assert!((area(f) - std::f64::consts::PI * 2500.0 / 2.0).abs() < 2.0, "{}", area(f));
        assert!(f.path.subpaths[0].anchors.len() <= 4, "no extra anchors from the sweep's splits");
    }
    assert_eq!(edges.iter().filter(|e| e.key == 0).count(), 2, "two arcs");
}

/// Two copies of one circle are one filled face.
#[test]
fn two_copies_of_a_circle_are_one_filled_face() {
    let mut a = circle(25.0, 65.0, 15.0, 0);
    a.rule = FillRule::EvenOdd;
    let (faces, _) = live_paint(&[a.clone(), a]);
    let filled: f64 = faces.iter().filter(|f| !f.sources.is_empty()).map(area).sum();
    assert!((filled - std::f64::consts::PI * 225.0).abs() < 1.0, "{filled}: {faces:?}");
}

/// Coincident curved boundaries retain the fill coverage of the regions they separate.
#[test]
fn coincident_curves_keep_their_source_faces() {
    fn check(diameter: f64, offset: f64, rule: FillRule, reverse: bool, swap: bool) {
        let mut ring = circle(0.5 * diameter, 0.5 * diameter, 0.5 * diameter, 0);
        let mut hole = circle(0.5 * diameter, 0.5 * diameter, 0.3 * diameter, 1).path;
        hole.reverse();
        ring.path.subpaths.extend(hole.subpaths);
        ring.rule = rule;
        let mut disk = circle(0.5 * diameter + offset, 0.5 * diameter, 0.3 * diameter, 1);
        disk.rule = rule;
        if reverse {
            ring.path.reverse();
            disk.path.reverse();
        }
        let shapes = if swap { vec![disk, ring] } else { vec![ring, disk] };
        let (faces, _) = live_paint(&shapes);
        let label = format!("diameter={diameter}, offset={offset}, rule={rule:?}, reverse={reverse}, swap={swap}");
        for (x, source) in [(0.1 * diameter, usize::from(swap)), (0.5 * diameter, usize::from(!swap))] {
            let covering = at(&faces, x, 0.5 * diameter);
            assert_eq!(covering.len(), 1, "{label}: {covering:?}");
            assert_eq!(covering[0].sources, [source], "{label}");
        }
        if offset == 0.0 {
            assert_eq!(faces.len(), 2, "{label}");
            let ring_face = at(&faces, 0.1 * diameter, 0.5 * diameter)[0];
            assert_eq!(ring_face.path.subpaths.len(), 2, "{label}: the ring keeps its hole");
        }
    }
    for diameter in [1.0, 0.5, 2.0, 100.0] {
        for offset in [0.0, 0.025, -0.025] {
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                for reverse in [false, true] {
                    for swap in [false, true] {
                        check(diameter, offset, rule, reverse, swap);
                    }
                }
            }
        }
    }
}

#[test]
fn a_line_ending_on_an_edge_splits_the_shape() {
    let s = [line((90.0, 20.0), (70.0, 10.0), 0), rect(80.0, 10.0, 90.0, 50.0, 1)];
    let (faces, _) = live_paint(&s);
    assert_eq!(faces.len(), 2);
    assert!((area(&faces[0]) + area(&faces[1]) - 400.0).abs() < 1e-6);
    for f in &faces {
        let p = crate::interior_point(&f.path).unwrap();
        assert_eq!(at(&faces, p.x, p.y).len(), 1, "{p:?}");
        assert_eq!(f.sources, [1]);
    }
}

/// A circle of radius `r` about the origin, its first anchor turned by `turn`.
fn turned_circle(r: f64, turn: f64) -> BezPath {
    Affine::rotate(turn) * kurbo::Circle::new((0.0, 0.0), r).to_path(1e-6)
}

/// A ring of outer radius `size` whose wall is `wall` thick. The counter's anchors sit between those
/// of the outline, so a coarse flattening bends the two curves differently.
fn thin_ring(size: f64, wall: f64) -> PathData {
    let mut ring = turned_circle(size, 0.1);
    ring.extend(turned_circle(size - wall, 0.13).reverse_subpaths());
    PathData::from_bezpath(&ring)
}

/// The larger of two squares too far apart for the lines across both has the point.
#[test]
fn the_interior_point_is_in_the_largest_of_small_pieces_far_apart() {
    let mut path = shapes::rectangle(Rect::new(0.0, 0.0, 4.0, 4.0));
    path.subpaths.extend(shapes::rectangle(Rect::new(1e9, 1e9, 1e9 + 5.0, 1e9 + 5.0)).subpaths);
    let p = interior_point(&path).expect("a point in a square");
    assert!((1e9..1e9 + 5.0).contains(&p.x) && (1e9..1e9 + 5.0).contains(&p.y), "{p:?}");
}

/// A curved wall much thinner than the shape is large has a point inside it.
#[test]
fn a_thin_curved_ring_has_an_interior_point() {
    for (size, wall) in [(1000.0, 1.0), (1000.0, 0.05), (1000.0, 0.005), (10.0, 0.001)] {
        let p = interior_point(&thin_ring(size, wall)).unwrap_or_else(|| panic!("no point in the {wall} wall of a ring of {size}"));
        let r = p.to_vec2().hypot();
        assert!(size - wall < r && r < size, "{p:?} is {r} from the middle of a ring of {size} with a wall of {wall}");
    }
}

/// The wall of a thin ring is a face its shape covers, and merges back as itself.
#[test]
fn a_thin_curved_ring_is_a_face_its_shape_covers() {
    let s = [Shape::new(thin_ring(1000.0, 0.05), FillRule::NonZero, 0)];
    let (faces, _) = live_paint(&s);
    assert_eq!(faces.len(), 2, "the wall and the counter");
    let [wall] = at(&faces, 999.975, 0.0)[..] else { panic!("one face holds the middle of the wall") };
    assert_eq!(wall.sources, [0]);
    let [counter] = at(&faces, 0.0, 0.0)[..] else { panic!("one face holds the middle of the ring") };
    assert!(counter.sources.is_empty(), "{:?}", counter.sources);
    let p = interior_point(&wall.path).expect("a point in the wall");
    let merged = map(&s, true).unwrap().merge(&[p], &crate::pathfinder::cover(&[wall], s.len()), None).expect("the wall found again");
    let [got, want] = [&merged, &s[0].path].map(|p| crate::area(p, FillRule::NonZero));
    assert!((got - want).abs() < 0.01 * want, "{got}, not {want}");
}

/// The side that an open subpath leaves out closes it, on whichever side of the shape it is.
#[test]
fn an_open_path_has_an_interior_point() {
    for mirror in [1.0, -1.0] {
        let triangle = open(&[(0.0, 0.0), (100.0 * mirror, 50.0), (0.0, 100.0)], 0).path;
        let p = interior_point(&triangle).unwrap_or_else(|| panic!("no point, mirrored by {mirror}"));
        let x = p.x * mirror;
        assert!(0.0 < x && x < 2.0 * p.y.min(100.0 - p.y), "{p:?}");
    }
}

/// Pieces so small and so far apart that the lines across the whole path all pass between them: the
/// point is in the largest that is filled.
#[test]
fn small_pieces_far_apart_have_an_interior_point() {
    let piece = |y: f64, size: f64| rect(0.0, y, size, y + size, 0).path.subpaths;
    let two = PathData::new([piece(0.0, 1.0), piece(100.0, 2.0)].concat());
    let p = interior_point(&two).expect("a point in a piece");
    assert!(0.0 < p.x && p.x < 2.0 && 100.0 < p.y && p.y < 102.0, "{p:?}");
    // A larger square is there many times, as often in one direction as in the other, so nothing is
    // filled in it.
    let mut back = piece(0.0, 3.0);
    for sp in &mut back {
        sp.reverse();
    }
    let pair = [piece(0.0, 3.0), back].concat();
    let hollow = PathData::new([vec![pair; 40].concat(), piece(100.0, 2.0)].concat());
    let p = interior_point(&hollow).expect("a point in the filled piece");
    assert!(0.0 < p.x && p.x < 2.0 && 100.0 < p.y && p.y < 102.0, "{p:?}");
}

/// Teeth 99 high on a bar 1 high, `n` of them. Tooth `i` is `tooth(i)` wide, and the gap after it `gap(i)`.
fn comb(n: usize, tooth: impl Fn(f64) -> f64, gap: impl Fn(f64) -> f64) -> PathData {
    let mut points = vec![];
    let mut x = 0.0;
    for i in 1..=n {
        let (from, to) = (x, x + tooth(i as f64));
        points.extend([(from, 99.0), (from, 0.0), (to, 0.0), (to, 99.0)].map(|(x, y)| Point::new(x, y)));
        x = to + gap(i as f64);
    }
    points.extend([Point::new(x, 99.0), Point::new(x, 100.0), Point::new(0.0, 100.0)]);
    PathData::single(SubPath::polyline(&points, true))
}

/// However many runs of a line are wider than the ones before, inside the path or outside, one point is
/// tested against the whole path.
#[test]
fn a_comb_has_its_interior_point_tested_once() {
    const TEETH: usize = 500;
    let same = |_| 1.0;
    let wider = |i: f64| i;
    let much_wider = |i: f64| 4.0 * i;
    let combs = [
        ("wider teeth", comb(TEETH, wider, same), 500.0),
        ("wider teeth and much wider gaps", comb(TEETH, wider, much_wider), 500.0),
        ("wider gaps", comb(TEETH, same, wider), 1.0),
    ];
    for (name, path, width) in combs {
        map::POINTS_TESTED.with(|n| n.set(0));
        let p = interior_point(&path).unwrap_or_else(|| panic!("{name}: no point"));
        assert_eq!(map::POINTS_TESTED.with(std::cell::Cell::get), 1, "{name}");
        // The tooth around the point is the widest.
        let corners: Vec<f64> = path.subpaths[0].anchors.iter().filter(|a| a.p.y == 0.0).map(|a| a.p.x).collect();
        let from = corners.iter().copied().filter(|&x| x < p.x).fold(f64::NEG_INFINITY, f64::max);
        let to = corners.iter().copied().filter(|&x| x > p.x).fold(f64::INFINITY, f64::min);
        assert_eq!((to - from, (from + to) / 2.0), (width, p.x), "{name}");
    }
}

/// The point is the middle of the widest run whose own winding number, counted over the whole path, is not 0,
/// and the first such run on the lines when several are as wide.
#[test]
fn the_interior_point_is_in_the_widest_run_that_the_path_winds_around() {
    let square = |x: f64, y: f64, size: f64| rect(x, y, x + size, y + size, 0).path.subpaths;
    let reversed = |mut subpaths: Vec<SubPath>| {
        subpaths.iter_mut().for_each(SubPath::reverse);
        subpaths
    };
    let polygon = |points: &[(f64, f64)]| PathData::single(SubPath::polyline(&points.iter().map(|&p| p.into()).collect::<Vec<Point>>(), true));
    let star: Vec<(f64, f64)> = (0..5).map(|i| f64::from(i) * 0.8 * std::f64::consts::PI).map(|a| (50.0 * a.sin(), -50.0 * a.cos())).collect();
    let paths = [
        ("square", PathData::new(square(0.0, 0.0, 10.0))),
        ("square the other way round", PathData::new(reversed(square(0.0, 0.0, 10.0)))),
        ("squares as wide as each other", PathData::new([square(0.0, 0.0, 10.0), square(20.0, 0.0, 10.0)].concat())),
        ("overlap in one direction", PathData::new([square(0.0, 0.0, 10.0), square(4.0, 3.0, 10.0)].concat())),
        ("overlap in opposite directions", PathData::new([square(0.0, 0.0, 10.0), reversed(square(4.0, 3.0, 10.0))].concat())),
        ("hole", PathData::new([square(0.0, 0.0, 10.0), reversed(square(1.0, 1.0, 7.0))].concat())),
        ("no hole", PathData::new([square(0.0, 0.0, 10.0), square(1.0, 1.0, 7.0)].concat())),
        ("figure eight", polygon(&[(0.0, 0.0), (30.0, 20.0), (30.0, 0.0), (0.0, 20.0)])),
        ("star over its own middle", polygon(&star)),
        ("open triangle", open(&[(0.0, 0.0), (100.0, 50.0), (0.0, 100.0)], 0).path),
        ("thin ring", thin_ring(1000.0, 0.05)),
        ("circle", PathData::from_bezpath(&turned_circle(50.0, 0.3))),
    ];
    for (name, path) in paths {
        let bp = crate::offset::close_all(&path.to_bezpath());
        let bb = path.bounds().unwrap();
        let heights = [0.5, 0.25, 0.75, 0.125, 0.375, 0.625, 0.875, 0.0625, 0.9375].map(|f| bb.y0 + bb.height() * (f + 0.0061803));
        let mut widest: Option<(f64, Point)> = None;
        for (y, xs) in heights.into_iter().zip(crate::scanline::crossings(&bp, heights)) {
            for w in xs.windows(2) {
                let (from, to) = (w[0].0, w[1].0);
                let p = Point::new((from + to) / 2.0, y);
                if to - from > widest.map_or(0.0, |(width, _)| width) && bp.winding(p) != 0 {
                    widest = Some((to - from, p));
                }
            }
        }
        assert!(widest.is_some(), "{name}");
        assert_eq!(interior_point(&path), widest.map(|(_, p)| p), "{name}");
    }
}

/// The middle of the wider bar rounds to its right edge, as no number lies between its two edges. The point
/// is then in the narrower bar.
#[test]
fn a_run_without_a_number_inside_does_not_hide_a_narrower_one() {
    let unit = 2f64.powi(-12);
    let far = 2f64.powi(40) + unit;
    assert_eq!((far + (far + unit)) / 2.0, far + unit);
    let bars = [rect(0.0, 0.0, unit / 2.0, 10.0, 0), rect(far, 0.0, far + unit, 10.0, 0)];
    let p = interior_point(&PathData::new(bars.into_iter().flat_map(|b| b.path.subpaths).collect())).unwrap();
    assert!(0.0 < p.x && p.x < unit / 2.0 && 0.0 < p.y && p.y < 10.0, "{p:?}");
}

/// Far from 0, rounding puts the middle of each run of the slanted bars on the wrong side of an edge. The point
/// is then in the narrower upright bar, also when the slanted bars have more runs than the search can test.
#[test]
fn runs_that_rounding_puts_outside_do_not_hide_a_narrower_one() {
    let (y, height) = (2f64.powi(40), 2f64.powi(-8));
    let (wide, narrow) = (2f64.powi(-10), 2f64.powi(-11));
    for slanted_bars in [8, 300] {
        let mut bars = rect(-1.0, y, -1.0 + narrow, y + height, 0).path.subpaths;
        for i in 0..slanted_bars {
            let offset = 2.0 * f64::from(i);
            let slanted = [(0.0, y), (1.0, y + height), (1.0 + wide, y + height), (wide, y)].map(|(x, y)| Point::new(x + offset, y));
            bars.push(SubPath::polyline(&slanted, true));
        }
        let path = PathData::new(bars);
        map::POINTS_TESTED.with(|n| n.set(0));
        let p = interior_point(&path).unwrap_or_else(|| panic!("{slanted_bars} slanted bars: no point"));
        assert!(-1.0 < p.x && p.x < -1.0 + narrow && y < p.y && p.y < y + height, "{slanted_bars} slanted bars: {p:?}");
        // Each of the nine lines crosses every slanted bar once, and those runs are wider than the upright bar's.
        let tested = map::POINTS_TESTED.with(std::cell::Cell::get);
        let wider = 9 * slanted_bars as usize;
        assert_eq!(tested > wider, slanted_bars == 8, "{slanted_bars} slanted bars: {tested} points tested");
        assert!(tested * path.to_bezpath().elements().len() <= 4_000_000, "{slanted_bars} slanted bars: {tested} points tested");
    }
}

/// A path that encloses nothing has no interior point.
#[test]
fn a_path_without_an_inside_has_no_interior_point() {
    assert_eq!(interior_point(&PathData::default()), None);
    assert_eq!(interior_point(&line((0.0, 0.0), (0.0, 100.0), 0).path), None);
    assert_eq!(interior_point(&line((0.0, 0.0), (100.0, 0.0), 0).path), None);
}

#[test]
fn nothing_or_garbage_gives_an_empty_map() {
    assert_eq!(live_paint(&[]), (vec![], vec![]));
    assert!(live_paint(&[line((0.0, 0.0), (f64::NAN, 1.0), 0)]).0.is_empty());
    let (faces, edges) = live_paint(&[line((0.0, 0.0), (10.0, 10.0), 0)]);
    assert!(faces.is_empty());
    assert_eq!(edges.len(), 1);
}

/// A strip merged across an axonometric grid of lines (#893, the reporter's file): faces meeting
/// at a vertex share its exact coordinates, so the merge is one outline with no edge left inside.
#[test]
fn faces_share_their_corners_exactly_so_merging_them_leaves_no_seam() {
    const LINES: &[[f64; 4]] = &[
        [416.57797027866155, 268.45362144397683, 416.5779702786616, 811.5463785560231],
        [243.12292300414873, 511.1134238473054, 713.4550472745127, 782.6598024033286],
        [836.8770769958512, 511.1134238473054, 366.5449527254871, 782.6598024033286],
        [457.718646852441, 268.45362144397683, 457.718646852441, 811.5463785560231],
        [263.6932612910385, 475.4845528055331, 734.0253855614023, 747.0309313615563],
        [816.3067387089613, 475.4845528055331, 345.9746144385975, 747.0309313615563],
        [498.85932342622044, 268.45362144397683, 498.85932342622044, 811.5463785560231],
        [284.26359957792823, 439.8556817637607, 754.5957238482922, 711.4020603197839],
        [795.7364004220717, 439.8556817637607, 325.40427615170773, 711.4020603197839],
        [539.9999999999998, 268.45362144397683, 539.9999999999998, 811.5463785560231],
        [304.83393786481787, 404.22681072198844, 775.1660621351818, 675.7731892780117],
        [775.1660621351821, 404.22681072198844, 304.833937864818, 675.7731892780117],
        [581.1406765737793, 268.45362144397683, 581.1406765737793, 811.5463785560231],
        [325.4042761517076, 368.59793968021614, 795.7364004220715, 640.1443182362394],
        [754.5957238482922, 368.59793968021614, 284.26359957792835, 640.1443182362394],
        [622.2813531475588, 268.45362144397683, 622.2813531475588, 811.5463785560231],
        [345.97461443859737, 332.9690686384438, 816.3067387089613, 604.515447194467],
        [734.0253855614026, 332.9690686384438, 263.6932612910385, 604.515447194467],
        [663.422029721338, 268.45362144397683, 663.422029721338, 811.5463785560231],
        [366.54495272548706, 297.3401975966715, 836.877076995851, 568.8865761526947],
        [713.4550472745128, 297.3401975966715, 243.12292300414884, 568.8865761526947],
    ];
    let s: Vec<Shape> = LINES.iter().enumerate().map(|(i, &[x0, y0, x1, y1])| line((x0, y0), (x1, y1), i as u64)).collect();
    let (faces, _) = live_paint(&s);
    let corners: Vec<Point> = faces.iter().flat_map(|f| f.path.subpaths.iter().flat_map(|sp| sp.anchors.iter().map(|a| a.p))).collect();
    for p in &corners {
        for q in &corners {
            assert!(p == q || p.distance(*q) > 1e-6, "one corner, two positions: {p:?} {q:?}");
        }
    }
    // Down the strip between the lines x ≈ 498.9 and x = 540: 11 triangles, one outline.
    let mut strip: Vec<&Region> = vec![];
    for k in 0..=240 {
        if let Some(f) = faces.iter().find(|f| f.contains(Point::new(519.43, 420.0 + f64::from(k))))
            && !strip.iter().any(|g| std::ptr::eq(*g, f))
        {
            strip.push(f);
        }
    }
    assert_eq!(strip.len(), 11);
    // As the Shape Builder merges them: in the map, so no sweep can round the corners apart.
    let merged = crate::FaceMerger::new(&s).merge(&strip);
    assert_eq!(merged.subpaths.len(), 1, "{merged:?}");
    let want: f64 = strip.iter().map(|f| area(f)).sum();
    assert!((crate::area(&merged, FillRule::NonZero) - want).abs() < 1e-6 * want);
}

/// Merging faces of a grid of lines in the map: a ring keeps its hole, cells that only touch at
/// a corner stay two outlines, a line's loose end inside the merge leaves no spur.
#[test]
fn faces_merge_in_the_map_with_holes_corners_and_loose_ends() {
    let mut s = vec![];
    for k in 0..4 {
        let v = f64::from(k) * 10.0;
        s.push(line((v, -5.0), (v, 35.0), 0));
        s.push(line((-5.0, v), (35.0, v), 1));
    }
    // A loose end poking into the middle cell.
    s.push(line((15.0, 10.0), (15.0, 15.0), 2));
    let (faces, _) = live_paint(&s);
    let cell = |x: f64, y: f64| at(&faces, x, y)[0];
    let merger = crate::FaceMerger::new(&s);
    let m = map(&s, true).unwrap();
    let check = |picked: &[&Region], subpaths: usize, area_want: f64| {
        // Merged in the map itself, not by the fallback union.
        let inside: Vec<Point> = picked.iter().map(|f| interior_point(&f.path).unwrap()).collect();
        assert_eq!(m.merge(&inside, &crate::pathfinder::cover(picked, s.len()), None).as_ref(), Some(&merger.merge(picked)));
        let m = merger.merge(picked);
        assert_eq!(m.subpaths.len(), subpaths, "{m:?}");
        assert!((crate::area(&m, FillRule::NonZero) - area_want).abs() < 1e-6, "{}", crate::area(&m, FillRule::NonZero));
        m
    };
    let all: Vec<&Region> = faces.iter().collect();
    let whole = check(&all, 1, 900.0);
    assert_eq!(whole.subpaths[0].anchors.len(), 4, "one square, no anchors left from the inner lines or the loose end");
    let ring: Vec<&Region> =
        [(5., 5.), (15., 5.), (25., 5.), (5., 15.), (25., 15.), (5., 25.), (15., 25.), (25., 25.)].iter().map(|&(x, y)| cell(x, y)).collect();
    check(&ring, 2, 800.0);
    check(&[cell(5.0, 5.0), cell(15.0, 15.0)], 2, 200.0);
}

/// Merging in the map takes in a sliver next to the merged faces that only their shapes fill,
/// such as the overlap of two squares that overlap by 0.001, and leaves a thin cutout that
/// nothing fills as it is.
#[test]
fn faces_merge_in_the_map_with_the_slivers_their_shapes_fill() {
    let far = line((400.0, 400.0), (450.0, 450.0), 2);
    let s = [rect(100.0, 100.0, 200.0, 200.0, 0), rect(199.999, 100.0, 299.999, 200.0, 1), far.clone()];
    let regions = shape_builder(&s, false).regions;
    assert_eq!(regions.len(), 2, "the overlap is a sliver: {regions:?}");
    let both: Vec<&Region> = regions.iter().collect();
    let merged = crate::FaceMerger::new(&s).merge(&both);
    assert_eq!(merged.subpaths.len(), 1, "{merged:?}");
    assert!((crate::area(&merged, FillRule::NonZero) - 19999.9).abs() < 1e-6, "{}", crate::area(&merged, FillRule::NonZero));
    // Live Paint's map does not test which inputs cover the sliver.
    let covered = |cover: bool| map(&s, cover).unwrap().slivers.into_iter().map(|(_, sources)| sources).collect::<Vec<_>>();
    assert_eq!(covered(true), [vec![0, 1]]);
    assert_eq!(covered(false), [Vec::<usize>::new()]);
    // A square with a cutout 0.005 wide.
    let mut frame = shapes::rectangle(Rect::new(0.0, 0.0, 100.0, 100.0));
    frame.subpaths.extend(shapes::rectangle(Rect::new(50.0, 10.0, 50.005, 90.0)).subpaths);
    let s = [Shape::new(frame, FillRule::EvenOdd, 0), far];
    let regions = shape_builder(&s, false).regions;
    assert_eq!(regions.len(), 1, "{regions:?}");
    let merged = crate::FaceMerger::new(&s).merge(&[&regions[0]]);
    assert_eq!(merged.subpaths.len(), 2, "the cutout stays: {merged:?}");
    assert!((crate::area(&merged, FillRule::EvenOdd) - 9999.6).abs() < 1e-6, "{}", crate::area(&merged, FillRule::EvenOdd));
}

#[test]
fn shape_builder_lines_cut_regions() {
    // A line across a rectangle: two regions, the line in three pieces keyed by its index.
    let s = [rect(0.0, 0.0, 100.0, 50.0, 7), line((40.0, -20.0), (60.0, 70.0), 8)];
    let BuilderArrangement { regions, lines, .. } = shape_builder(&s, false);
    assert_eq!(regions.len(), 2);
    assert!(regions.iter().all(|r| r.sources == [0]));
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|l| l.key == 1 && !l.path.is_closed()));
    // Lines alone enclose a region nothing fills.
    let s = [line((0.0, 0.0), (100.0, 100.0), 0), line((100.0, 0.0), (0.0, 100.0), 0), line((-10.0, 80.0), (110.0, 80.0), 0)];
    let BuilderArrangement { regions, lines, .. } = shape_builder(&s, false);
    assert_eq!(regions.len(), 1);
    assert!(regions[0].sources.is_empty() && regions[0].top().is_none());
    assert_eq!(lines.len(), 9);
}

#[test]
fn shape_builder_can_identify_lines_from_a_mixed_input() {
    let mut shape = rect(0.0, 0.0, 100.0, 50.0, 7);
    shape.path.subpaths.extend(line((40.0, -20.0), (60.0, 70.0), 8).path.subpaths);
    let shapes = [shape];
    assert!(shape_builder(&shapes, true).lines.is_empty());
    let (arrangement, _) = shape_builder_with_mixed_lines(&shapes, true, 0.0);
    assert_eq!(arrangement.regions.len(), 2);
    assert!(arrangement.regions.iter().all(|r| r.sources == [0]));
    assert_eq!(arrangement.lines.len(), 3);
    assert!(arrangement.lines.iter().all(|piece| piece.key == 0 && !piece.path.is_closed()));
    assert!(!arrangement.edges.is_empty());
    assert!(arrangement.edges.iter().all(|piece| piece.key == 0));
}

#[test]
fn shape_builder_keeps_the_pieces_of_a_line_under_an_outline_in_front() {
    // A line whose left half lies under the bottom edge of a rectangle in front of it.
    let s = [line((0.0, 50.0), (200.0, 50.0), 0), rect(0.0, 0.0, 100.0, 50.0, 1)];
    let BuilderArrangement { lines, edges, lines_under, .. } = shape_builder(&s, true);
    let span = |l: &Shape| l.path.bounds().map(|b| (b.x0, b.x1));
    assert_eq!(lines.iter().map(span).collect::<Vec<_>>(), [Some((100.0, 200.0))], "{lines:?}");
    assert_eq!(lines_under.iter().map(span).collect::<Vec<_>>(), [Some((0.0, 100.0))], "{lines_under:?}");
    assert!(lines.iter().chain(&lines_under).all(|l| l.key == 0));
    // The rectangle's outline keeps its edge there.
    assert!(!edges.is_empty() && edges.iter().all(|e| e.key == 1 && e.path.bounds() == Some(Rect::new(0.0, 0.0, 100.0, 50.0))), "{edges:?}");
    // Live Paint keeps one edge there, the front-most input's.
    let (_, pieces) = live_paint(&s);
    assert!(!pieces.iter().any(|p| p.key == 0 && p.path.bounds().is_some_and(|b| b.x1 <= 100.0)), "{pieces:?}");
    // A line in front of the outline has no pieces under it.
    let s = [rect(0.0, 0.0, 100.0, 50.0, 0), line((0.0, 50.0), (200.0, 50.0), 1)];
    assert!(shape_builder(&s, true).lines_under.is_empty());
}

#[test]
fn shape_builder_gives_each_coincident_line_its_pieces() {
    // Two lines along the same stretch, whose left half lies under the bottom edge of a rectangle
    // in front of them: each has its own pieces, under the edge and beyond it. Beyond the edge the
    // front line's piece is the edge, and the back line's lies under it.
    let s = [line((0.0, 50.0), (200.0, 50.0), 0), line((0.0, 50.0), (200.0, 50.0), 1), rect(0.0, 0.0, 100.0, 50.0, 2)];
    let BuilderArrangement { lines, lines_under, .. } = shape_builder(&s, false);
    let spans = |pieces: &[Shape], key: u64| {
        let mut v: Vec<_> = pieces.iter().filter(|l| l.key == key).filter_map(|l| l.path.bounds().map(|b| (b.x0, b.x1))).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    };
    assert_eq!(spans(&lines, 1), [(100.0, 200.0)], "{lines:?}");
    assert_eq!(spans(&lines_under, 1), [(0.0, 100.0)], "{lines_under:?}");
    assert_eq!(spans(&lines, 0), [], "{lines:?}");
    assert_eq!(spans(&lines_under, 0), [(0.0, 100.0), (100.0, 200.0)], "{lines_under:?}");
    // Without the rectangle, both lines are cut where the line across them crosses.
    let s = [line((0.0, 50.0), (200.0, 50.0), 0), line((0.0, 50.0), (200.0, 50.0), 1), line((100.0, 0.0), (100.0, 100.0), 2)];
    let BuilderArrangement { lines, lines_under, .. } = shape_builder(&s, false);
    assert_eq!(spans(&lines, 1), [(0.0, 100.0), (100.0, 200.0)], "{lines:?}");
    assert_eq!(spans(&lines_under, 0), [(0.0, 100.0), (100.0, 200.0)], "{lines_under:?}");
    // Live Paint's edges stay one per stretch, the front line's.
    assert_eq!(live_paint(&s).1.iter().filter(|e| e.key == 0).count(), 0);
}

#[test]
fn shape_builder_merges_adjacent_gap_closed_faces_without_keeping_bridges() {
    let outline = Shape::new(
        PathData::single(SubPath::polyline(
            &[Point::new(0.0, 4.0), Point::new(0.0, 100.0), Point::new(100.0, 100.0), Point::new(100.0, 0.0), Point::new(0.0, 0.0)],
            false,
        )),
        FillRule::NonZero,
        0,
    );
    let shapes = [outline, line((50.0, 0.0), (50.0, 100.0), 1)];
    let (arr, report) = shape_builder_with_gap_report(&shapes, true, 6.0);
    assert_eq!(arr, shape_builder_with_gap(&shapes, true, 6.0));
    assert_eq!(try_shape_builder_with_gap_report(&shapes, true, 6.0), Ok((arr.clone(), report.clone())));
    assert_eq!(report.gaps.len(), 1);
    assert!(report.searched && !report.is_limited());
    assert_eq!(arr.regions.len(), 2);
    let faces: Vec<_> = arr.regions.iter().collect();
    let merged = crate::FaceMerger::with_gap(&shapes, 6.0).merge(&faces);
    assert_eq!(crate::FaceMerger::with_gap_report(&shapes, &report).merge(&faces), merged);
    assert!((crate::area(&merged, FillRule::NonZero).abs() - 10000.0).abs() < 1e-6);
    assert_eq!(merged.subpaths.len(), 1, "the shared edge disappears");
    assert!(arr.lines.iter().chain(&arr.edges).all(|p| p.key < 2), "bridges are not art");
    // A request over 72 pt cannot close a gap of 80 pt.
    let large = [Shape::new(
        PathData::single(SubPath::polyline(
            &[Point::new(0.0, 80.0), Point::new(0.0, 200.0), Point::new(200.0, 200.0), Point::new(200.0, 0.0), Point::new(0.0, 0.0)],
            false,
        )),
        FillRule::NonZero,
        0,
    )];
    assert!(shape_builder_with_gap(&large, false, 1000.0).regions.is_empty());
}

#[test]
fn shape_builder_gap_detection_closes_small_gaps() {
    // Three sides of a 100 x 100 square, the fourth open by 4: no region without Gap Detection.
    let open = |gap: f64| {
        let pts = [(0.0, gap), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0), (0.0, 0.0)];
        let pts: Vec<Point> = pts.iter().map(|&(x, y)| Point::new(x, y)).collect();
        vec![Shape::new(PathData::single(SubPath::polyline(&pts, false)), FillRule::NonZero, 0)]
    };
    let s = open(4.0);
    assert!(shape_builder(&s, false).regions.is_empty());
    assert!(shape_builder_with_gap(&s, false, 3.0).regions.is_empty(), "a gap longer than the length stays open");
    let arr = shape_builder_with_gap(&s, true, 6.0);
    assert_eq!(arr.regions.len(), 1);
    assert!((area(&arr.regions[0]) - 10000.0).abs() < 1e-6);
    // The bridge is no art: the path comes back as it was, in its own pieces only.
    assert!(arr.lines.iter().chain(&arr.edges).all(|p| p.key == 0));
    let len: f64 = arr.lines.iter().map(|p| p.path.to_bezpath().perimeter(1e-6)).sum();
    assert!((len - 396.0).abs() < 1e-6, "{len}");
    // Two paths whose ends miss each other: a U and a lid 3 above it.
    let u = Shape::new(
        PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(0.0, 100.0), Point::new(100.0, 100.0), Point::new(100.0, 0.0)], false)),
        FillRule::NonZero,
        0,
    );
    let s = [u, line((0.0, -3.0), (100.0, -3.0), 1)];
    assert!(shape_builder_with_gap(&s, false, 2.0).regions.is_empty());
    let arr = shape_builder_with_gap(&s, false, 3.5);
    assert_eq!(arr.regions.len(), 1);
    assert!((area(&arr.regions[0]) - 10300.0).abs() < 1e-6);
    // An end close to the side of another path bridges to the nearest point on it.
    let s = [rect(0.0, 0.0, 100.0, 100.0, 0), line((50.0, 140.0), (50.0, 104.0), 1)];
    assert_eq!(shape_builder_with_gap(&s, false, 5.0).regions.len(), 1, "nothing is enclosed, nothing breaks");
    // Bad gaps are no gap.
    let s = open(4.0);
    for gap in [f64::NAN, f64::INFINITY, -3.0] {
        assert!(shape_builder_with_gap(&s, false, gap).regions.is_empty());
    }
}

#[test]
fn shape_builder_closed_only_or_degenerate_is_the_filled_arrangement() {
    let s = [rect(0.0, 0.0, 100.0, 100.0, 0), rect(50.0, 0.0, 150.0, 100.0, 1)];
    assert_eq!(shape_builder(&s, false), BuilderArrangement { regions: crate::regions(&s), ..Default::default() });
    // A broken line can't be swept and fills nothing: the filled areas still give their regions.
    let s = [rect(0.0, 0.0, 100.0, 100.0, 0), line((0.0, 0.0), (f64::NAN, 1.0), 1)];
    assert_eq!(shape_builder(&s, false), BuilderArrangement { regions: crate::regions(&s[..1]), ..Default::default() });
    // Zero-length and doubled-back lines don't break it either.
    let s = [
        rect(0.0, 0.0, 100.0, 100.0, 0),
        line((50.0, 50.0), (50.0, 50.0), 1),
        line((0.0, 0.0), (100.0, 0.0), 2),
        line((50.0, 0.0), (50.0, 100.0), 3),
    ];
    let regions = shape_builder(&s, false).regions;
    assert_eq!(regions.len(), 2);
    assert!((regions.iter().map(area).sum::<f64>() - 10000.0).abs() < 1e-6);
}

fn circle(cx: f64, cy: f64, r: f64, key: u64) -> Shape {
    Shape::new(shapes::ellipse(Rect::new(cx - r, cy - r, cx + r, cy + r)), FillRule::NonZero, key)
}

#[test]
fn gap_detection_closes_between_closed_curves() {
    // Own synthetic fixture: three circles almost touch, leaving the pocket
    // between them connected to the outside until their small gaps are bridged.
    let side = 20.02;
    let height = side * 3f64.sqrt() / 2.0;
    let s = [circle(0.0, 0.0, 10.0, 11), circle(side, 0.0, 10.0, 12), circle(side / 2.0, height, 10.0, 13)];
    let middle = Point::new(side / 2.0, height / 3.0);
    assert!(shape_builder_with_gap(&s, false, 0.005).regions.iter().all(|f| !f.contains(middle)));
    let (arr, report, sweep) = try_shape_builder_with_sweep(&s, true, 0.05).expect("the gap search fits its budgets");
    assert_eq!(arr, shape_builder_with_gap(&s, true, 0.05));
    assert!(report.searched);
    assert!(sweep.arr.is_none());
    let pocket = arr.regions.iter().find(|f| f.contains(middle)).expect("the closed gaps bound the pocket");
    assert!(pocket.sources.is_empty(), "a temporary bridge adds no filled source");
    assert!(arr.edges.iter().all(|e| e.key < s.len() as u64), "bridges are not returned as artwork");
    let merged = crate::FaceMerger::with_gap(&s, 0.05).merge(&[pocket]);
    assert_ne!(merged.to_bezpath().winding(middle), 0);
    let (paint, _, gaps) = live_paint_with_gaps(&s, 0.05);
    assert!(!gaps.is_empty());
    assert_eq!(report.gaps, gaps);
    assert!(paint.iter().any(|f| f.contains(middle) && f.sources.is_empty()));
}

#[test]
fn gap_detection_separates_rotated_circles_in_a_ring() {
    // Own synthetic geometry: nominally tangent four-cubic circles. Rotating
    // the small circle puts its anchor against the outer circle off-anchor.
    let r = 14.173228346456693;
    let mut s = vec![circle(0.0, 0.0, 6.0 * r, 0), circle(0.0, 0.0, 8.0 * r, 1)];
    for i in 0..6 {
        let mut small = circle(7.0 * r, 0.0, r, (i + 2) as u64);
        small.path.transform(Affine::rotate(f64::from(i) * std::f64::consts::PI / 3.0));
        s.push(small);
    }
    let sample = |angle: f64| Point::new(7.0 * r * angle.to_radians().cos(), 7.0 * r * angle.to_radians().sin());
    let same_region = |faces: &[Region]| faces.iter().any(|f| f.contains(sample(30.0)) && f.contains(sample(90.0)));
    assert!(same_region(&shape_builder(&s, false).regions));
    let closed = shape_builder_with_gap(&s, true, 0.05);
    assert!(!same_region(&closed.regions), "the small circle divides the two ring wedges");
    assert!(closed.regions.iter().any(|f| f.contains(sample(30.0))));
    assert!(closed.regions.iter().any(|f| f.contains(sample(90.0))));
    let mut wedges = std::collections::BTreeSet::new();
    for i in 0..6 {
        let p = sample(30.0 + f64::from(i) * 60.0);
        let hits: Vec<_> = closed.regions.iter().enumerate().filter(|(_, f)| f.contains(p)).map(|(i, _)| i).collect();
        assert_eq!(hits.len(), 1, "one region at wedge {i}");
        wedges.insert(hits[0]);
    }
    assert_eq!(wedges.len(), 6, "all six ring wedges are separate");
}

#[test]
fn closed_gap_search_reports_its_limit_without_partial_results() {
    let mut shapes: Vec<_> = (0..80).map(|i| circle(0.0, 0.0, 10.0 + f64::from(i) * 0.0001, i as u64)).collect();
    let outer = 10.0 + 79.0 * 0.0001;
    shapes.push(line((outer + 0.04, 0.0), (20.0, 0.0), 80));
    let loose_gaps = find_gaps(&shapes[shapes.len() - 2..], 0.05);
    assert_eq!(loose_gaps.len(), 1);
    assert_eq!(try_live_paint_with_gaps(&shapes, 0.05), Err(TooManyPieces));
    assert_eq!(try_find_gaps(&shapes, 0.05), Err(TooManyPieces));
    let report = find_gaps_with_report(&shapes, 0.05);
    assert_eq!(report.gaps, loose_gaps);
    assert!(report.closed_limited && !report.loose_limited && report.is_limited());
    assert_eq!(try_shape_builder_with_gap_report(&shapes, true, 0.05), Err(TooManyPieces));
    assert!(matches!(try_shape_builder_with_sweep(&shapes, true, 0.05), Err(TooManyPieces)));
    assert_eq!(try_shape_builder_with_mixed_lines(&shapes, true, 0.05), Err(TooManyPieces));

    let mut bridged = shapes.clone();
    let [from, to] = loose_gaps[0];
    bridged.push(line((from.x, from.y), (to.x, to.y), u64::MAX));
    assert_eq!(gap_inputs(&shapes, 0.05), bridged);
    let mut expected = shape_builder(&bridged, true);
    expected.lines.retain(|p| p.key < shapes.len() as u64);
    let (arr, outcome, filled) = builder_capped(&shapes, true, 0.05, DEFAULT_PRECISION, false);
    assert_eq!((outcome, filled), (Ok(()), None));
    assert!(!arr.lines.is_empty() && !arr.edges.is_empty());
    assert_eq!(arr, expected);
    assert_eq!(shape_builder_with_gap_report(&shapes, true, 0.05), (expected, report));

    let (faces, edges, gaps) = live_paint_with_gaps(&shapes, 0.05);
    assert_eq!(gaps, loose_gaps);
    assert_eq!(faces, live_paint(&bridged).0);
    assert!(!edges.is_empty());
    assert_eq!(edges, live_paint(&shapes).1);
}

#[test]
fn shape_builder_keeps_a_line_that_coincides_with_a_gap_bridge() {
    let triangle = |tip, base, key| {
        let points = [Point::new(tip, 0.0), Point::new(base, -10.0), Point::new(base, 10.0)];
        Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, key)
    };
    let s = [triangle(0.0, -10.0, 0), triangle(0.02, 10.0, 1), line((0.0, 0.0), (0.02, 0.0), 2)];
    let gaps = find_gaps(&s, 0.05);
    let near = |a: Point, b: Point| a.distance(b) < 1e-9;
    assert!(
        matches!(find_gaps(&s[..2], 0.05).as_slice(), [[a, b]] if near(*a, Point::ZERO) && near(*b, Point::new(0.02, 0.0))),
        "without the line, the tips have a gap"
    );
    assert!(gaps.is_empty(), "the line runs across the gap already: {gaps:?}");
    let BuilderArrangement { lines, edges, lines_under, .. } = shape_builder_with_gap(&s, true, 0.05);
    let along_line =
        |p: &Shape| p.path.bounds().is_some_and(|b| near(Point::new(b.x0, b.y0), Point::ZERO) && near(Point::new(b.x1, b.y1), Point::new(0.02, 0.0)));
    assert!(lines.iter().any(|p| p.key == 2 && along_line(p)), "{lines:?}");
    assert!(lines_under.is_empty(), "{lines_under:?}");
    assert!(lines.iter().chain(&edges).chain(&lines_under).all(|p| p.key < s.len() as u64));
}

/// A line drawn across each closed-contour gap, as Close Gaps With Paths adds, closes it: the
/// gaps are not found again. A line that reaches only one end of a gap leaves it open.
#[test]
fn lines_across_closed_contour_gaps_close_them() {
    let s = vec![circle(0.0, 0.0, 10.0, 0), circle(20.03, 0.0, 10.0, 1)];
    let gaps = find_gaps(&s, 0.05);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(try_find_gaps(&s, 0.05), Ok(gaps.clone()));
    let [a, b] = gaps[0];
    let mut closed = s.clone();
    closed.push(line((a.x, a.y), (b.x, b.y), 2));
    assert!(find_gaps(&closed, 0.05).is_empty(), "the line closes the gap");
    assert_eq!(try_find_gaps(&closed, 0.05), Ok(vec![]));
    let mut short = s.clone();
    short.push(line((a.x, a.y), (a.x, a.y + 5.0), 2));
    assert_eq!(find_gaps(&short, 0.05), gaps, "a line from one end only");
    let detour = [a, Point::new(a.x, a.y - 20.0), Point::new(b.x, b.y - 20.0), b];
    let mut round = s.clone();
    round.push(Shape::new(PathData::single(SubPath::polyline(&detour, false)), FillRule::NonZero, 2));
    assert_eq!(find_gaps(&round, 0.05), gaps, "a path that joins the ends the long way round");
    for back in
        [[a, Point::new(a.x, a.y - 20.0), Point::new(b.x, b.y - 20.0), b, a], [b, Point::new(b.x, b.y - 20.0), Point::new(a.x, a.y - 20.0), a, b]]
    {
        let mut across = s.clone();
        across.push(Shape::new(PathData::single(SubPath::polyline(&back, false)), FillRule::NonZero, 2));
        assert!(find_gaps(&across, 0.05).is_empty(), "the way round, then straight back across the gap");
    }
}

/// Two rectangles face each other along parallel edges 1 pt apart: the gap is bridged at x = 96, an
/// end of the shorter edge, and a line across it there closes it.
#[test]
fn a_line_across_the_end_of_parallel_edges_closes_the_gap() {
    let s = vec![rect(0.0, -100.0, 128.0, 0.0, 0), rect(32.0, 1.0, 96.0, 101.0, 1)];
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0].iter().all(|p| (p.x - 96.0).abs() < 1e-6), "{gaps:?}");
    let mut closed = s.clone();
    closed.push(line((96.0, 0.0), (96.0, 1.0), 2));
    assert!(find_gaps(&closed, 3.0).is_empty());
}

/// A closed path touches the top of a square at (20, 0), rises to a sharp peak 3.01 pt below the top,
/// comes back to 1 pt below it at (30, 1) and falls away: the peak opens the channel between the
/// touch and the near approach, so the approach is bridged.
#[test]
fn a_sharp_peak_past_the_gap_opens_the_channel_to_a_touch() {
    let inset = poly(&[(20.0, 0.0), (25.0, 3.01), (30.0, 1.0), (50.0, 10.0), (50.0, 40.0), (20.0, 40.0)], true);
    let s = [rect(0.0, 0.0, 100.0, 100.0, 0), Shape::new(PathData::single(inset), FillRule::NonZero, 1)];
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0][0].distance(Point::new(30.0, 0.0)) < 1e-6 && gaps[0][1].distance(Point::new(30.0, 1.0)) < 1e-6, "{gaps:?}");
}

/// Bridging the parallel run closes it along its length and leaves a separate approach open.
#[test]
fn a_line_across_a_parallel_channel_closes_the_run() {
    let square = rect(0.0, 0.0, 200.0, 200.0, 0);
    let inset = |points: &[(f64, f64)]| Shape::new(PathData::single(poly(points, true)), FillRule::NonZero, 1);
    let mut points = vec![(100.0, 0.0), (1.0, 70.0), (1.0, 130.0), (100.0, 160.0)];
    let polygon = inset(&points);
    let gaps = find_gaps(&[square.clone(), polygon.clone()], 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let [a, b] = gaps[0];
    assert!(a.x.abs() < 1e-6 && (70.0..=130.0).contains(&a.y), "{gaps:?}");
    let bridge = line((a.x, a.y), (b.x, b.y), 2);
    assert_eq!(try_find_gaps(&[square.clone(), polygon, bridge.clone()], 3.0), Ok(vec![]));

    points.push((198.0, 100.0));
    let gaps = find_gaps(&[square, inset(&points), bridge], 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0][1].distance(Point::new(198.0, 100.0)) < 1e-6, "{gaps:?}");
}

#[test]
fn shape_builder_keeps_a_line_along_part_of_a_gap_bridge() {
    let triangle = |tip, base, key| {
        let points = [Point::new(tip, 0.0), Point::new(base, -10.0), Point::new(base, 10.0)];
        Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, key)
    };
    // The line runs along the first half of the bridge between the tips; the tips still need it.
    let s = [triangle(0.0, -10.0, 0), triangle(0.02, 10.0, 1), line((0.0, 0.0), (0.01, 0.0), 2)];
    let near = |a: Point, b: Point| a.distance(b) < 1e-9;
    let gaps = find_gaps(&s, 0.05);
    assert!(gaps.iter().any(|[a, b]| near(*a, Point::ZERO) && near(*b, Point::new(0.02, 0.0))), "{gaps:?}");
    let BuilderArrangement { lines, edges, lines_under, .. } = shape_builder_with_gap(&s, true, 0.05);
    let along_line =
        |p: &Shape| p.path.bounds().is_some_and(|b| near(Point::new(b.x0, b.y0), Point::ZERO) && near(Point::new(b.x1, b.y1), Point::new(0.01, 0.0)));
    assert!(lines.iter().any(|p| p.key == 2 && along_line(p)), "{lines:?}");
    assert!(lines_under.is_empty(), "{lines_under:?}");
    assert!(lines.iter().chain(&edges).chain(&lines_under).all(|p| p.key < s.len() as u64));
}

/// A curve that loops back past one end of a gap passes that end twice. The nearer pass reaches
/// the other end only round the loop, and the second pass runs straight across, so the gap is
/// closed.
#[test]
fn a_looping_curve_closes_a_gap_from_its_second_pass() {
    use craft_geom::Anchor;
    use kurbo::{ParamCurve, Vec2};
    // 10 (t² - t + 3/16) (1, t) runs through the origin at t = 1/4 and t = 3/4, with a loop between.
    let q = |t: f64| {
        let w = 10.0 * (t * t - t + 3.0 / 16.0);
        Point::new(w, w * t)
    };
    let (p0, p1, p2, p3) =
        (Point::new(1.875, 0.0), Point::new(-35.0 / 24.0, 0.625), Point::new(-35.0 / 24.0, -25.0 / 12.0), Point::new(1.875, 1.875));
    let curve = SubPath::new(vec![Anchor::with_handles(p0, p0, p1), Anchor::with_handles(p3, p2, p3)], false);
    let near = |x: Point, y: Point| x.distance(y) < 1e-9;
    assert!([0.0, 0.25, 0.5, 0.754, 1.0].iter().all(|&t| near(curve.segment(0).eval(t), q(t))), "the curve is q");
    let (a, b) = (Point::new(1e-6, 0.0), q(0.754));
    let along = (b - a).normalize();
    let across = along.turn_90();
    let triangle = |tip: Point, away: Vec2, key| {
        let base = tip + away;
        Shape::new(PathData::single(SubPath::polyline(&[tip, base + across * 0.3, base - across * 0.3], true)), FillRule::NonZero, key)
    };
    let tips = [triangle(a, -along, 0), triangle(b, along, 1)];
    let close = |x: Point, y: Point| x.distance(y) < 1e-7;
    let gaps = find_gaps(&tips, 0.05);
    assert!(matches!(gaps.as_slice(), [[x, y]] if close(*x, a) && close(*y, b)), "without the curve, the tips have a gap: {gaps:?}");
    let mut s = tips.to_vec();
    s.push(Shape::new(PathData::single(curve), FillRule::NonZero, 2));
    let gaps = find_gaps(&s, 0.05);
    assert!(gaps.is_empty(), "the pass at t = 3/4 runs across the gap: {gaps:?}");
}

/// Matching the places where open paths meet the two ends of a gap costs one unit of work for
/// each place at the first end whose path also meets the second end, however many places there
/// are.
#[test]
fn gap_end_matching_costs_one_unit_per_place_on_a_shared_path() {
    // Places here are lengths along their path, and the way between two is their difference.
    let joined = |from: &[(usize, f64)], to: &[(usize, f64)], reach: f64, left: &mut usize| {
        joined(from, &mut to.to_vec(), reach, f64::total_cmp, |_, a: &f64, b: &f64, _: &mut usize| Ok((a - b).abs()), left)
    };
    // 20,000 places at each end, each on a path of its own: no work and no match.
    let from: Vec<(usize, f64)> = (0..20_000).map(|j| (j, 0.0)).collect();
    let to: Vec<(usize, f64)> = (20_000..40_000).map(|j| (j, 0.0)).collect();
    let mut left = 0;
    assert_eq!(joined(&from, &to, 1.0, &mut left), Ok(false));
    // 20,000 places at each end of one path, every pair farther apart than the reach.
    let from: Vec<(usize, f64)> = (0..20_000u32).map(|k| (7, f64::from(k) * 10.0)).collect();
    let to: Vec<(usize, f64)> = (0..20_000u32).rev().map(|k| (7, f64::from(k) * 10.0 + 5.0)).collect();
    let mut left = 20_000;
    assert_eq!(joined(&from, &to, 1.0, &mut left), Ok(false));
    assert_eq!(left, 0, "one unit for each place at the first end");
    let mut left = 19_999;
    assert_eq!(joined(&from, &to, 1.0, &mut left), Err(TooManyPieces));
    // A place within reach, after or before one at the first end, on the same path only.
    for (to, found) in [((7, 12.5), true), ((7, 7.5), true), ((8, 10.0), false), ((7, 15.0), false)] {
        let mut left = 20_000;
        assert_eq!(joined(&from, &[to], 3.0, &mut left), Ok(found), "{to:?}");
    }
}

/// An open path traced 50 times round a tall loop passes both ends of a gap on each round, with a
/// way of 21 pt between them where 8 pt would close it. Each pass of one end is compared with the
/// passes of the other before and after it, and the lengths round each pass are measured once.
#[test]
fn gap_end_matching_measures_each_place_once() {
    let mut points = [(0.0, -10.0), (0.0, 10.0), (1.0, 10.0), (1.0, -10.0)].repeat(50);
    points.push((0.0, -10.0));
    let gap = [Point::ZERO, Point::new(1.0, 0.0)];
    let (spans, places, measured) = spanned_marks(&[open(&points, 0)], gap, 1.0).expect("within the work budget");
    assert!(!spans, "every way round the loop is too long");
    assert_eq!(places, 100, "the path passes each end 50 times");
    assert_eq!(measured, places);
}

/// The crossings of a zigzag with a line are handed over one at a time as they are found, so the
/// search keeps no list of them: when the caller stops at the first, only the walk along the 1,000
/// segments and one comparison have been charged.
#[test]
fn gap_search_hands_over_each_crossing_as_it_is_found() {
    let zigzag: Vec<(f64, f64)> = (0..=1_000).map(|i| (f64::from(i), if i % 2 == 0 { -1.0 } else { 1.0 })).collect();
    let s = [open(&zigzag, 0), line((-1.0, 0.0), (1_001.0, 0.0), 1)];
    let (all, whole) = first_crossings(&s, 1e-6, usize::MAX);
    assert_eq!(all.len(), 1_000, "each segment crosses the line once");
    let (first, stopped) = first_crossings(&s, 1e-6, 1);
    assert_eq!(first, all[..1]);
    assert_eq!(whole - stopped, 999, "the other comparisons have not been made");
}

/// A line crosses the diagonal of another line 7e-10 pt beyond its end. That crossing counts, at
/// the end, when points that far apart are one, and does not count when they are not.
#[test]
fn gap_search_keeps_a_crossing_just_past_an_end_within_the_tolerance() {
    let far = 2.0 * (1.0 + 5e-10);
    let s = [line((0.0, far), (far, 0.0), 0), line((0.0, 0.0), (1.0, 1.0), 1)];
    let (kept, _) = first_crossings(&s, 1e-6, usize::MAX);
    assert!(matches!(kept.as_slice(), [((0, t), (0, u))] if (t - 0.5).abs() < 1e-9 && *u == 1.0), "{kept:?}");
    let (kept, _) = first_crossings(&s, 1e-10, usize::MAX);
    assert!(kept.is_empty(), "{kept:?}");
}

/// An open path that starts 1e16 pt away, where a float steps by 2, and then runs from one end of
/// a gap to the other the long way round (2.02 pt for a 0.02 pt gap). Lengths summed from the
/// start would put both ends at the same place; the way between them is measured from the
/// lengths of the segments between, so the path leaves the gap between the closed tips open, and
/// a hook at its own end still has a gap.
#[test]
fn gap_search_measures_ways_far_along_a_path_from_the_segments_between() {
    let triangle = |tip, base, key| {
        let points = [Point::new(tip, 0.0), Point::new(base, -10.0), Point::new(base, 10.0)];
        Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, key)
    };
    let points = [(0.0, 1e16), (0.0, 0.0), (0.0, 1.0), (0.02, 1.0), (0.02, 0.0)].map(|(x, y)| Point::new(x, y));
    let hook = Shape::new(PathData::single(SubPath::polyline(&points, false)), FillRule::NonZero, 2);
    let near = |a: Point, b: Point| a.distance(b) < 1e-6;
    let (a, b) = (Point::ZERO, Point::new(0.02, 0.0));
    let s = [triangle(0.0, -10.0, 0), triangle(0.02, 10.0, 1), hook.clone()];
    let gaps = find_gaps(&s, 0.05);
    assert!(gaps.iter().any(|[x, y]| (near(*x, a) && near(*y, b)) || (near(*x, b) && near(*y, a))), "the tips' gap: {gaps:?}");
    let gaps = find_gaps(&[hook], 0.05);
    assert!(matches!(gaps.as_slice(), [[x, y]] if near(*x, b) && y.distance(a) < 0.01), "the hook's gap: {gaps:?}");
}

/// An open line passes the end of a long edge of a triangle without crossing it, where the edge's
/// extension would cross. The way from the line's loose end to the nearest point of the triangle
/// does not run through that place, so the gap stays.
#[test]
fn gap_search_ignores_crossings_past_the_end_of_a_segment() {
    let points = [(-1.27, -0.73), (0.0, 0.2), (0.0, 1e9)].map(|(x, y)| Point::new(x, y));
    let triangle = Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, 0);
    let s = [triangle, line((2.0, 2.0), (-1.0, -1.0), 1)];
    let a = Point::new(-1.0, -1.0);
    let gaps = find_gaps(&s, 0.45);
    assert!(matches!(gaps.as_slice(), [[x, y]] if x.distance(a) < 1e-6 && y.distance(a) <= 0.45), "{gaps:?}");
}

/// A straight open path of 6,000 segments, shorter than the gap: every segment lies within reach
/// of each end, and measuring the way to each one costs a unit, not one for each segment
/// between. The gap between two lines elsewhere is still found.
#[test]
fn gap_search_measures_each_way_along_a_dense_path_for_one_unit() {
    let points: Vec<Point> = (0..=6_000u32).map(|i| Point::new(0.04 * f64::from(i) / 6_000.0, 0.0)).collect();
    let dense = Shape::new(PathData::single(SubPath::polyline(&points, false)), FillRule::NonZero, 0);
    let s = [dense, line((100.0, 0.0), (101.0, 0.0), 1), line((101.03, 0.0), (102.0, 0.0), 2)];
    let gaps = try_find_gaps(&s, 0.05).expect("within the work budgets");
    let near = |a: Point, b: Point| a.distance(b) < 1e-6;
    let (a, b) = (Point::new(101.0, 0.0), Point::new(101.03, 0.0));
    assert!(gaps.iter().any(|[x, y]| (near(*x, a) && near(*y, b)) || (near(*x, b) && near(*y, a))), "{gaps:?}");
}

/// Open curves through one end of a closed-contour gap. Each costs the closed-contour search the
/// same work, a few halvings where it turns, so 20,000 of them fit its budget. Their ends lie on
/// each other, and the loose-end search reads every curve for each end; with 3,000 curves it
/// reports its work limit instead of reading them all.
#[test]
fn gap_search_work_grows_by_the_same_amount_for_each_curve_through_a_gap_end() {
    use craft_geom::Anchor;
    // From (-1, -1) round through the origin, heading up there, to (-1, 1): a half turn.
    let curve = |key| {
        let (p0, p1, p2, p3) = (Point::new(-1.0, -1.0), Point::new(1.0 / 3.0, -1.0), Point::new(1.0 / 3.0, 1.0), Point::new(-1.0, 1.0));
        Shape::new(
            PathData::single(SubPath::new(vec![Anchor::with_handles(p0, p0, p1), Anchor::with_handles(p3, p2, p3)], false)),
            FillRule::NonZero,
            key,
        )
    };
    let triangle = |tip: Point, away: f64, key| {
        let points = [tip, Point::new(tip.x + away, 0.3), Point::new(tip.x + away, -0.3)];
        Shape::new(PathData::single(SubPath::polyline(&points, true)), FillRule::NonZero, key)
    };
    let (a, b) = (Point::ZERO, Point::new(0.03, 0.0));
    let with = |n: usize| {
        let mut s = vec![triangle(a, -1.0, 0), triangle(b, 1.0, 1)];
        s.extend((0..n).map(|i| curve(2 + i as u64)));
        s
    };
    let close = |x: Point, y: Point| x.distance(y) < 1e-7;
    let (gaps, [_, loose_0]) = gap_search_work(&with(0), 0.05);
    let gaps = gaps.expect("two triangles");
    assert!(matches!(gaps.as_slice(), [[x, y]] if close(*x, a) && close(*y, b)), "{gaps:?}");
    assert_eq!(loose_0, 0, "no open path");

    // One curve: one unit for the segment, two for each halving, 16 for each place it passes `a`.
    let (places, units) = contact_work(&[curve(0)], a, 0.05).expect("one curve");
    let halvings = (units - 1 - 16 * places) / 2;
    assert!(places >= 1 && halvings >= 1, "the curve passes `a` and is halved where it turns: {places} places, {halvings} halvings");

    let (found, [closed_200, loose]) = gap_search_work(&with(200), 0.05);
    assert_eq!(found, Ok(gaps.clone()), "200 curves leave the gap open");
    assert!(loose >= 2 * 200 * 200, "each of the 400 ends reads every curve: {loose}");
    let shapes = with(3_000);
    let (found, [closed_3000, _]) = gap_search_work(&shapes, 0.05);
    // Each curve adds its own work at `a`, and the far end of the gap, which no curve comes near,
    // a fraction of a unit for reading the cells that list it.
    let added = closed_3000 - closed_200;
    assert!((2_800 * units..2_800 * units + 2_800 / 8).contains(&added), "the same work for each curve: {added}, {units} each");
    assert!(closed_200 + 19_800 * (units + 1) < 1 << 20, "20,000 curves fit the closed-contour budget");
    assert_eq!(found, Err(TooManyPieces), "the loose-end search reports its limit");
    assert_eq!(try_find_gaps(&shapes, 0.05), Err(TooManyPieces));
    let report = find_gaps_with_report(&shapes, 0.05);
    assert_eq!(report.gaps, gaps, "the closed-contour gap alone");
    assert!(!report.closed_limited && report.loose_limited && report.is_limited());
}

/// 2,048 open diamonds 2 pt apart, each drawn with a 0.5 pt gap at its top. With cells as wide as
/// the 1 pt gap, each side of a diamond crosses about 31 cells, and the gap search's grid lists the
/// sides in those cells. Allowed fewer listings than that takes, the grid lists the sides in wider
/// cells: the diamonds stay in cells of their own, and every gap is found within the loose-end
/// search's work budget. Short lines elsewhere stay in the finest cells: looking up the segments
/// near one of them costs the same with the diamonds as without.
#[test]
fn gap_search_grid_lists_long_segments_in_wider_cells_when_the_art_needs_too_many_listings() {
    use kurbo::Vec2;
    let (r, step) = (31.0, 64.0);
    let mut shapes = vec![];
    let mut tops = vec![];
    for i in 0..64 {
        for j in 0..32 {
            let c = Point::new(r + step * f64::from(i), r + step * f64::from(j));
            let (top, left) = (c - Vec2::new(0.0, r), c - Vec2::new(r, 0.0));
            let end = top + (left - top).normalize() * 0.5;
            let points = [top, c + Vec2::new(r, 0.0), c + Vec2::new(0.0, r), left, end];
            shapes.push(Shape::new(PathData::single(SubPath::polyline(&points, false)), FillRule::NonZero, shapes.len() as u64));
            tops.push((top, end));
        }
    }
    let (found, [_, levels, _, _]) = gap_grid(&shapes, 1.0, 1 << 20, Point::ZERO);
    assert_eq!(levels, 1, "the sides fit the full grid in the finest cells");
    assert_eq!(found.map(|g| g.len()), Ok(tops.len()));
    let most = 200_000;
    let (found, [listings, levels, loose, _]) = gap_grid(&shapes, 1.0, most, Point::ZERO);
    assert!(listings <= most, "{listings} listings, at most {most}");
    assert!(levels > 1, "the sides are listed in wider cells");
    let gaps = found.expect("within the work budgets");
    assert_eq!(gaps.len(), tops.len(), "one gap for each diamond: {loose} units of loose-end work");
    let close = |x: Point, y: Point| x.distance(y) < 1e-9;
    for (top, end) in tops {
        assert!(gaps.iter().any(|[a, b]| (close(*a, top) && close(*b, end)) || (close(*a, end) && close(*b, top))), "{top:?}");
    }
    // Short lines 0.25 pt apart, and two that keep the art's bounds the same without the diamonds.
    let mut lines = vec![line((0.0, 0.0), (0.1, 0.0), 0), line((4094.0, 2200.0), (4094.1, 2200.0), 0)];
    for i in 0..30 {
        for j in 0..30 {
            let (x, y) = (100.0 + 0.25 * f64::from(i), 2100.0 + 0.25 * f64::from(j));
            lines.push(line((x, y), (x + 0.1, y), 0));
        }
    }
    let p = Point::new(103.7, 2103.7);
    let (_, [_, levels, _, alone]) = gap_grid(&lines, 1.0, most, p);
    assert_eq!(levels, 1, "short lines alone take the finest cells");
    shapes.extend(lines);
    let (_, [listings, levels, _, read]) = gap_grid(&shapes, 1.0, most, p);
    assert!(listings <= most && levels > 1, "{listings} listings in {levels} levels");
    assert_eq!(read, alone, "the lines near `p` are read as without the diamonds");
}

/// 50 coincident open lines more than 1,024 gap lengths long are listed in wider cells. Looking up
/// the segments near an end that lies on the border of two of those cells costs one unit for each
/// line, not one for each cell that lists it.
#[test]
fn gap_search_grid_charges_each_segment_of_wider_cells_once() {
    let lines: Vec<Shape> = (0..50).map(|i| line((0.0, 0.0), (1504.0, 0.0), i)).collect();
    let (_, [listings, levels, _, read]) = gap_grid(&lines, 1.0, 1 << 20, Point::new(1504.0, 0.0));
    assert!(levels > 1, "{listings} listings in {levels} levels");
    assert_eq!(read, 50);
}

/// 200 coincident open diagonals 128 gap lengths long are listed in the finest cells, each under
/// the cells of its pieces. Looking up the segments near their start, where four of those cells
/// list every diagonal, costs one unit for each diagonal.
#[test]
fn gap_search_grid_charges_each_segment_of_the_finest_cells_once() {
    let lines: Vec<Shape> = (0..200).map(|i| line((0.0, 0.0), (128.0, 128.0), i)).collect();
    let (_, [listings, levels, _, read]) = gap_grid(&lines, 1.0, 1 << 20, Point::ZERO);
    assert_eq!(levels, 1, "{listings} listings in {levels} levels");
    assert_eq!(read, 200);
}

/// An open path that runs 1,000 times along a 250 pt line takes cells 4 pt wide when the grid may
/// hold 70,000 listings, so the cells near a row of short lines above it list all of its segments
/// though none is within range. A lookup there costs a small part of a unit for each one it reads,
/// and so does the whole search, which finds the 99 gaps along the row.
#[test]
fn gap_search_grid_charges_little_for_segments_of_wider_cells_out_of_range() {
    let retraced: Vec<(f64, f64)> = (0..=1_000).map(|i| (if i % 2 == 0 { 0.0 } else { 250.0 }, 0.0)).collect();
    let mut shapes = vec![open(&retraced, 0)];
    shapes.extend((0..100u32).map(|i| line((1.0 + 2.0 * f64::from(i), 9.5), (2.5 + 2.0 * f64::from(i), 9.5), 1)));
    let (found, [listings, levels, loose, read]) = gap_grid(&shapes, 1.0, 70_000, Point::new(100.0, 3.0));
    assert!(listings <= 70_000 && levels > 1, "{listings} listings in {levels} levels");
    assert_eq!(found.map(|g| g.len()), Ok(99), "{loose} units of loose-end work");
    assert!((1_000 / 64..1_000 / 8).contains(&read), "{read} units to read 1,000 segments 3 pt away");
    assert!(loose < 200 * 1_000 / 4, "{loose} units for 200 ends and 1,000 segments");
}

/// 100 open diagonals from just under (1, 1) to (2, 2) measure one cell wide and high after
/// rounding, yet each one's bounds cross three cells on each axis. The grid still holds at most
/// four listings for each segment.
#[test]
fn gap_search_grid_keeps_the_listing_cap_when_rounding_widens_a_segment() {
    let a = 1.0 - f64::EPSILON / 2.0;
    let mut shapes: Vec<Shape> = (0..100).map(|i| line((a, a), (2.0, 2.0), i)).collect();
    shapes.push(line((0.0, 0.0), (0.1, 0.0), 100));
    let (_, [listings, levels, _, _]) = gap_grid(&shapes, 1.0, 0, Point::ZERO);
    assert!(listings <= 4 * shapes.len(), "{listings} listings in {levels} levels for {} segments", shapes.len());
}

/// A straight vertical cubic at x = 2e16, where a float steps by 4, split into pieces 3 pt long:
/// rounding moves some pieces off x = 2e16. The grid still lists the cubic in the cells within
/// 0.1 pt of a point on it.
#[test]
fn gap_search_grid_lists_a_far_out_curve_where_its_pieces_round_away() {
    use craft_geom::Anchor;
    let x = 2e16;
    let [p0, p1, p2, p3] = [0.0, 52.0, 104.0, 156.0].map(|y| Point::new(x, y));
    let cubic = SubPath::new(vec![Anchor::with_handles(p0, p0, p1), Anchor::with_handles(p3, p2, p3)], false);
    let shapes = [Shape::new(PathData::single(cubic), FillRule::NonZero, 0)];
    for y in [0.5, 60.5, 124.5, 155.5] {
        assert_eq!(gap_grid_near(&shapes, 3.0, Point::new(x, y), 0.1), vec![(0, 0)], "at y = {y}");
    }
}

#[test]
fn closed_gap_detection_preserves_intersections_and_rejects_far_paths() {
    for shapes in [vec![circle(0.0, 0.0, 10.0, 0), circle(15.0, 0.0, 10.0, 1)], vec![circle(0.0, 0.0, 10.0, 0), circle(25.0, 0.0, 10.0, 1)]] {
        assert!(find_gaps(&shapes, 0.05).is_empty());
        assert_eq!(shape_builder_with_gap(&shapes, true, 0.05), shape_builder(&shapes, true));
    }
}

/// A triangle touches the top of a square at (100, 0) and comes within 1 pt of its left side at
/// (1, 150), far along both from the touch: the touch leaves that gap open, so a bridge closes it
/// and parts the pocket left of the triangle from the rest of the square. 9 pt from the side, the
/// approach is past the gap and nothing is bridged.
#[test]
fn closed_contours_that_touch_are_bridged_at_a_gap_away_from_the_touch() {
    let triangle = |x: f64| Shape::new(PathData::single(poly(&[(100.0, 0.0), (x, 150.0), (100.0, 150.0)], true)), FillRule::NonZero, 1);
    let s = [rect(0.0, 0.0, 200.0, 200.0, 0), triangle(1.0)];
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let [on_square, on_triangle] = gaps[0];
    assert!(on_square.distance(Point::new(0.0, 150.0)) < 1e-6 && on_triangle.distance(Point::new(1.0, 150.0)) < 1e-6, "{gaps:?}");
    let square_only = |s: &[Shape], gap: f64| shape_builder_with_gap(s, false, gap).regions.iter().filter(|r| r.sources == [0]).count();
    assert_eq!(square_only(&s, 0.0), 1, "without gap detection the square around the triangle is one region");
    assert_eq!(square_only(&s, 3.0), 2, "the bridge parts the pocket left of the triangle");
    let far = [rect(0.0, 0.0, 200.0, 200.0, 0), triangle(9.0)];
    assert!(find_gaps(&far, 3.0).is_empty());
}

/// The square's corner is over 3 pt from the diagonal even though the diagonal
/// stays within 3 pt of the square. A touch farther down the left edge gives both
/// contours the same left bound, so reversing the inputs swaps the banks.
#[test]
fn a_channel_can_open_along_either_bank_in_both_input_orders() {
    let square = rect(0.0, 0.0, 200.0, 200.0, 0);
    let points = [(5.0, 1.0), (40.0, 2.0), (70.0, 30.0), (20.0, 65.0), (0.0, 50.0), (1.0, 5.0)];
    let inset = Shape::new(PathData::single(poly(&points, true)), FillRule::NonZero, 1);
    let gaps = find_gaps(&[square.clone(), inset.clone()], 3.0);
    let reversed = find_gaps(&[inset, square], 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(reversed.len(), 1, "{reversed:?}");
    let matches_bridge = |[a, b]: [Point; 2]| {
        let at_approach = |a: Point, b: Point| a.distance(Point::new(5.0, 0.0)) < 1e-6 && b.distance(Point::new(5.0, 1.0)) < 1e-6;
        at_approach(a, b) || at_approach(b, a)
    };
    assert!(matches_bridge(gaps[0]), "{gaps:?}");
    assert!(matches_bridge(reversed[0]), "{reversed:?}");
}

/// The inset's cubics run just inside the gap threshold for 1,000,000 pt.
#[test]
fn a_long_channel_next_to_a_cubic_stays_within_the_work_limit() {
    let square = rect(0.0, 0.0, 1e6 + 100.0, 1e6 + 100.0, 0);
    for (height, rise) in [(2.999_999_9, 0.0), (2.999, 0.0005), (2.999, 0.0012)] {
        let mut path = kurbo::BezPath::new();
        path.move_to((0.0, height));
        path.curve_to((1e6 / 3.0, height + rise), (2e6 / 3.0, height + rise), (1e6, height));
        path.line_to((1e6, 100.0));
        path.line_to((100.0, 100.0));
        path.close_path();
        let inset = Shape::new(PathData::from_bezpath(&path), FillRule::NonZero, 1);
        let gaps = try_find_gaps(&[square.clone(), inset], 3.0);
        assert!(gaps.is_ok(), "height {height}, rise {rise}: {gaps:?}");
    }
    let straight = poly(&[(0.0, 3.0), (1e6, 3.0), (1e6, 100.0), (100.0, 100.0)], true);
    let gaps = try_find_gaps(&[square, Shape::new(PathData::single(straight), FillRule::NonZero, 1)], 3.0);
    assert!(gaps.is_ok(), "a straight edge exactly the gap away: {gaps:?}");
}

/// The narrow channel along the square's edge is already closed at both touches.
#[test]
fn a_parallel_run_between_touches_is_no_gap() {
    let inset = poly(&[(49.0, 0.0), (50.0, 1.0), (150.0, 1.0), (151.0, 0.0), (180.0, 50.0), (20.0, 50.0)], true);
    let s = [rect(0.0, 0.0, 200.0, 200.0, 0), Shape::new(PathData::single(inset), FillRule::NonZero, 1)];
    let gaps = find_gaps(&s, 3.0);
    assert!(gaps.is_empty(), "{gaps:?}");
}

/// Two closed polylines of 1,100 segments share their first edge and extend in opposite directions.
#[test]
fn long_closed_polylines_with_a_shared_edge_stay_within_the_closed_gap_work_limit() {
    let outline = |side: f64, key| {
        let mut points = vec![(0.0, 0.0), (1.0, 0.0)];
        points.extend((1..=549).map(|i| (side * 10.0 * f64::from(i), side * 20.0)));
        points.extend((1..=549).rev().map(|i| (side * 10.0 * f64::from(i), side * 40.0)));
        Shape::new(PathData::single(poly(&points, true)), FillRule::NonZero, key)
    };
    let gaps = try_find_gaps(&[outline(-1.0, 0), outline(1.0, 1)], 3.0);
    assert!(gaps.is_ok(), "{gaps:?}");
}

/// A closed path leaves the top of a square from a corner at (100, 0) along a parabola, rising
/// 1 pt in its first 10 pt, or along a straight edge rising 1 pt in 100 pt. The channel
/// stays narrow all the way back to the touch, even when the parabola has many segments.
#[test]
fn the_slope_beside_a_touch_of_closed_contours_is_no_gap() {
    let mut parabola: Vec<(f64, f64)> = (0..=17).map(|i| (100.0 + f64::from(i), f64::from(i * i) / 100.0)).collect();
    parabola.push((100.0, 50.0));
    let edge = vec![(100.0, 0.0), (200.0, 1.0), (200.0, 50.0), (100.0, 50.0)];
    for (name, pts) in [("parabola", parabola), ("edge", edge)] {
        let s = [rect(0.0, 0.0, 300.0, 300.0, 0), Shape::new(PathData::single(poly(&pts, true)), FillRule::NonZero, 1)];
        assert!(find_gaps(&s, 3.0).is_empty(), "{name}: {:?}", find_gaps(&s, 3.0));
        assert_eq!(shape_builder_with_gap(&s, false, 3.0), shape_builder(&s, false), "{name}");
    }
}

/// A curve leaves the top of a square at (20, 0), bows down and comes back to 1 pt below the top at
/// (120, 1): the same two segments touch at one end and nearly touch at the other, and that gap is
/// bridged. Cutting the curve in two at its middle bridges the same gap.
#[test]
fn a_gap_on_the_segments_of_a_touch_is_bridged_however_the_curve_is_cut() {
    use kurbo::{BezPath, CubicBez, ParamCurve};
    let curve = CubicBez::new((20.0, 0.0), (50.0, 60.0), (90.0, 1.0), (120.0, 1.0));
    let mut whole = BezPath::new();
    whole.move_to(curve.p0);
    whole.curve_to(curve.p1, curve.p2, curve.p3);
    let mut halves = BezPath::new();
    halves.move_to(curve.p0);
    for half in [curve.subsegment(0.0..0.5), curve.subsegment(0.5..1.0)] {
        halves.curve_to(half.p1, half.p2, half.p3);
    }
    for (name, mut bp) in [("whole", whole), ("halves", halves)] {
        bp.line_to((120.0, 80.0));
        bp.line_to((20.0, 80.0));
        bp.close_path();
        let s = [rect(0.0, 0.0, 200.0, 200.0, 0), Shape::new(PathData::from_bezpath(&bp), FillRule::NonZero, 1)];
        let gaps = find_gaps(&s, 3.0);
        assert_eq!(gaps.len(), 1, "{name}: {gaps:?}");
        assert!(gaps[0][0].distance(Point::new(120.0, 0.0)) < 1e-3 && gaps[0][1].distance(Point::new(120.0, 1.0)) < 1e-3, "{name}: {gaps:?}");
    }
}

/// A cubic touches the top edge at its start and comes within 1 pt of the same edge
/// 600 pt later. The second placement puts the touch at the midpoint of the edge's
/// first half to exercise subdivision past an isolated midpoint contact.
#[test]
fn a_gap_in_the_same_quarter_as_a_touch_is_bridged() {
    use kurbo::{BezPath, CubicBez, ParamCurve};
    // y(t) = 1 + (t - 0.2)^2 (4000t - 25), with a rise past 3 pt on both sides of the minimum.
    for (x, split) in [(100.0, false), (100.0, true), (2500.0, false), (2500.0, true)] {
        let curve = CubicBez::new((x, 0.0), (x + 1000.0, 170.0 / 3.0), (x + 2000.0, -1285.0 / 3.0), (x + 3000.0, 2545.0));
        let mut path = BezPath::new();
        path.move_to(curve.p0);
        if split {
            for piece in [curve.subsegment(0.0..0.1), curve.subsegment(0.1..1.0)] {
                path.curve_to(piece.p1, piece.p2, piece.p3);
            }
        } else {
            path.curve_to(curve.p1, curve.p2, curve.p3);
        }
        path.line_to((x + 3000.0, 3000.0));
        path.line_to((x, 3000.0));
        path.close_path();
        let s = [rect(0.0, 0.0, 10000.0, 10000.0, 0), Shape::new(PathData::from_bezpath(&path), FillRule::NonZero, 1)];
        let gaps = find_gaps(&s, 3.0);
        assert_eq!(gaps.len(), 1, "x={x}, split={split}: {gaps:?}");
        let [on_square, on_curve] = gaps[0];
        assert!(
            on_square.distance(Point::new(x + 600.0, 0.0)) < 1e-3 && on_curve.distance(Point::new(x + 600.0, 1.0)) < 1e-3,
            "x={x}, split={split}: {gaps:?}"
        );
    }
}

/// The cubic starts beside the touch, rises past the gap, and then dips to a
/// separate minimum. The minimum is bridged even when the cubic is one segment.
#[test]
fn a_rejected_curve_approach_leaves_an_interior_gap() {
    use kurbo::BezPath;
    // y(t) = 1 + (t - 0.7)^2 (100t - 50/49), starting at 0.5 pt.
    let (c1, c2) = (49.0 + 10.0 / 7.0, -140.0 - 50.0 / 49.0);
    let mut path = BezPath::new();
    path.move_to((80.0, 0.0));
    path.line_to((100.0, 0.5));
    path.curve_to((200.0, 0.5 + c1 / 3.0), (300.0, 0.5 + (2.0 * c1 + c2) / 3.0), (400.0, 100.5 + c1 + c2));
    path.line_to((400.0, 80.0));
    path.line_to((80.0, 80.0));
    path.close_path();
    let s = [rect(0.0, 0.0, 500.0, 500.0, 0), Shape::new(PathData::from_bezpath(&path), FillRule::NonZero, 1)];
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let [on_square, on_curve] = gaps[0];
    assert!(on_square.distance(Point::new(310.0, 0.0)) < 1e-3 && on_curve.distance(Point::new(310.0, 1.0)) < 1e-3, "{gaps:?}");
}

#[test]
fn short_cubic_widening_opens_the_channel() {
    let mut path = kurbo::BezPath::new();
    path.move_to((20.0, 0.0));
    path.line_to((25.0, 2.989));
    path.curve_to((25.0 + 0.1 / 3.0, 2.989 + 0.08 / 3.0), (25.0 + 0.2 / 3.0, 2.989), (25.1, 2.989));
    path.line_to((30.0, 1.0));
    path.line_to((50.0, 10.0));
    path.line_to((50.0, 40.0));
    path.line_to((20.0, 40.0));
    path.close_path();
    let s = [rect(0.0, 0.0, 100.0, 100.0, 0), Shape::new(PathData::from_bezpath(&path), FillRule::NonZero, 1)];
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    let [on_square, on_curve] = gaps[0];
    assert!(on_square.distance(Point::new(30.0, 0.0)) < 1e-3 && on_curve.distance(Point::new(30.0, 1.0)) < 1e-3, "{gaps:?}");
}

/// A closed path touches the top of a square at (100, 0) and comes within 1 pt of its left side
/// and 2 pt of its right side; a line already runs across the nearer gap, so the farther one is
/// bridged.
#[test]
fn touching_contours_are_bridged_at_the_nearest_gap_no_line_runs_across() {
    let kite = Shape::new(PathData::single(poly(&[(100.0, 0.0), (198.0, 100.0), (100.0, 150.0), (1.0, 100.0)], true)), FillRule::NonZero, 1);
    let s = [rect(0.0, 0.0, 200.0, 200.0, 0), kite.clone()];
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0][1].distance(Point::new(1.0, 100.0)) < 1e-6, "the nearer gap: {gaps:?}");
    let s = [rect(0.0, 0.0, 200.0, 200.0, 0), kite, line((0.0, 100.0), (1.0, 100.0), 2)];
    let gaps = find_gaps(&s, 3.0);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0][1].distance(Point::new(198.0, 100.0)) < 1e-6, "the farther gap: {gaps:?}");
}

/// Fifty rectangles share their top edge and are 1 to 2 pt tall: their bottom edges come within the
/// 3 pt gap of each other and of the shared top all through the row, and the search stays within its
/// work limit.
#[test]
fn rectangles_sharing_an_edge_stay_within_the_closed_gap_work_limit() {
    let s: Vec<Shape> = (0..50).map(|i| rect(0.0, 0.0, 100.0, 1.0 + f64::from(i) / 49.0, i as u64)).collect();
    assert_eq!(try_find_gaps(&s, 3.0), Ok(vec![]));
}

#[test]
fn curved_contours_sharing_a_base_stay_within_the_closed_gap_work_limit() {
    let mut shapes: Vec<_> = (0_u32..70)
        .map(|i| {
            let top = 10.0 + f64::from(i) * 0.01;
            let mut path = kurbo::BezPath::new();
            path.move_to((0.0, 0.0));
            path.line_to((100.0, 0.0));
            path.line_to((100.0, top));
            path.curve_to((75.0, top + 15.0), (25.0, top + 15.0), (0.0, top));
            path.close_path();
            Shape::new(PathData::from_bezpath(&path), FillRule::NonZero, u64::from(i))
        })
        .collect();
    let separate = [rect(150.0, 0.0, 200.0, 100.0, 70), rect(150.25, 0.25, 199.75, 99.75, 71)];
    let gaps = try_find_gaps(&separate, 1.0).unwrap();
    assert_eq!(gaps.len(), 1);
    shapes.extend(separate);
    assert_eq!(try_find_gaps(&shapes, 1.0), Ok(gaps));
}

#[test]
fn separate_contours_keep_the_gap_search_work_budget() {
    let mut shapes: Vec<_> = (0_u32..290)
        .flat_map(|i| {
            let x = f64::from(i) * 150.0;
            let key = u64::from(i) * 2;
            [rect(x, 0.0, x + 50.0, 100.0, key), rect(x + 50.5, 0.0, x + 100.5, 100.0, key + 1)]
        })
        .collect();
    shapes.extend((0_u32..33).map(|i| {
        let y = f64::from(i) * 200.0;
        rect(50_000.0, y, 50_050.0, y + 100.0, 580 + u64::from(i))
    }));
    assert_eq!(try_find_gaps(&shapes, 1.0).unwrap().len(), 290);
}

#[test]
fn coincident_closed_contours_with_different_starts_use_no_gap_bridges() {
    let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
    let mut rotated = square;
    rotated.rotate_left(1);
    let mut shapes: Vec<_> = (0..1500)
        .map(|i| {
            let points = if i % 2 == 0 { &square } else { &rotated };
            Shape::new(PathData::single(poly(points, true)), FillRule::NonZero, i)
        })
        .collect();
    assert_eq!(try_find_gaps(&shapes, 3.0), Ok(vec![]));

    let separate = [rect(1000.0, 0.0, 1100.0, 100.0, 1500), rect(1102.0, 0.0, 1202.0, 100.0, 1501)];
    let gaps = try_find_gaps(&separate, 3.0).unwrap();
    assert_eq!(gaps.len(), 1);
    shapes.extend(separate);
    assert_eq!(try_find_gaps(&shapes, 3.0), Ok(gaps));
}

#[test]
fn shallow_crossings_are_not_closed_contour_gaps() {
    let tilted = SubPath::polyline(
        &[Point::new(-100_000.0, -0.004), Point::new(1_100_000.0, 0.008), Point::new(1_100_000.0, 0.0082), Point::new(-100_000.0, -0.0038)],
        true,
    );
    let s = [rect(0.0, 0.0, 1_000_000.0, 0.001, 0), Shape::new(PathData::single(tilted), FillRule::NonZero, 1)];
    assert!(find_gaps(&s, 0.05).is_empty(), "the contours cross at a shallow angle");
    assert_eq!(shape_builder_with_gap(&s, true, 0.05), shape_builder(&s, true));
}

#[test]
fn shape_builder_offers_the_gaps_closed_shapes_enclose() {
    // Four circles in a 2×2 grid, each touching its neighbours (#1691): the four circles and
    // the diamond between them, which nothing fills.
    let s = [circle(50.0, 50.0, 50.0, 0), circle(150.0, 50.0, 50.0, 1), circle(50.0, 150.0, 50.0, 2), circle(150.0, 150.0, 50.0, 3)];
    let regions = shape_builder(&s, false).regions;
    assert_eq!(regions.len(), 5, "{regions:?}");
    let gaps: Vec<&Region> = regions.iter().filter(|r| r.sources.is_empty()).collect();
    assert_eq!(gaps.len(), 1);
    assert!(gaps[0].contains(Point::new(100.0, 100.0)) && !gaps[0].contains(Point::new(50.0, 50.0)));
    let diamond = 10000.0 - std::f64::consts::PI * 2500.0;
    assert!((area(gaps[0]).abs() - diamond).abs() < 0.01 * diamond, "{}", area(gaps[0]));
    assert_eq!(shape_builder(&s, true).regions, regions, "the outline edges don't change them");
    // A ring of four bars that overlap at the corners: the eight pieces of the bars and the
    // square they enclose.
    let s = [rect(0.0, 0.0, 300.0, 100.0, 0), rect(200.0, 0.0, 300.0, 300.0, 1), rect(0.0, 200.0, 300.0, 300.0, 2), rect(0.0, 0.0, 100.0, 300.0, 3)];
    let regions = shape_builder(&s, false).regions;
    assert_eq!(regions.len(), 9, "{regions:?}");
    let gaps: Vec<&Region> = regions.iter().filter(|r| r.sources.is_empty()).collect();
    assert_eq!(gaps.len(), 1);
    assert!((area(gaps[0]).abs() - 10000.0).abs() < 1e-6 && gaps[0].contains(Point::new(150.0, 150.0)));
    // The gap merges with a bar in the planar map: the bar's piece and the square, no seam.
    let merger = crate::FaceMerger::new(&s);
    let bar = regions.iter().find(|r| r.sources == [0] && r.contains(Point::new(150.0, 50.0))).unwrap();
    let merged = merger.merge(&[bar, gaps[0]]);
    assert_eq!(merged.subpaths.len(), 1, "{merged:?}");
    assert!((crate::area(&merged, FillRule::NonZero) - 20000.0).abs() < 1e-6);
    // Shapes apart or overlapping without a hole enclose no gap.
    let s = [circle(50.0, 50.0, 50.0, 0), circle(250.0, 50.0, 50.0, 1), rect(80.0, 0.0, 220.0, 60.0, 2)];
    assert!(shape_builder(&s, false).regions.iter().all(|r| !r.sources.is_empty()));
}

/// `n` horizontal and `n` vertical lines across one square, every one crossing every other.
fn line_grid(n: usize) -> Vec<Shape> {
    let at = |k: usize| 10.0 + k as f64 * 980.0 / n as f64;
    let across = (0..n).map(|k| line((0.0, at(k)), (1000.0, at(k)), k as u64));
    let down = (0..n).map(|k| line((at(k), 0.0), (at(k), 1000.0), (n + k) as u64));
    across.chain(down).collect()
}

/// `n` horizontal and `n` vertical bars across one square, every one crossing every other.
fn bar_grid(n: usize) -> Vec<Shape> {
    let at = |k: usize| 10.0 + k as f64 * 980.0 / n as f64;
    let across = (0..n).map(|k| rect(0.0, at(k), 1000.0, at(k) + 1.0, k as u64));
    let down = (0..n).map(|k| rect(at(k), 0.0, at(k) + 1.0, 1000.0, (n + k) as u64));
    across.chain(down).collect()
}

#[test]
fn a_map_past_its_edge_cap_is_not_built() {
    // 20 lines each way: each line is cut into 21 pieces, 840 in all.
    let s = line_grid(20);
    assert!(map::map_within(&s, false, DEFAULT_PRECISION, 1000).is_ok_and(|m| m.is_some()));
    assert!(map::map_within(&s, false, DEFAULT_PRECISION, 500).is_err());
    let bars = bar_grid(20);
    assert!(crate::pathfinder::regions_capped(&bars, DEFAULT_PRECISION, 100_000).is_some_and(|(r, outcome)| r.len() > 400 && outcome.is_ok()));
    assert!(crate::pathfinder::regions_capped(&bars, DEFAULT_PRECISION, 1000).is_none());
}

/// Filled areas cut into more pieces than the limit are given up before the points of the pieces
/// are gathered, and those cut into as many as the limit are not given up.
#[test]
fn filled_areas_past_their_edge_cap_are_not_welded() {
    use crate::pathfinder::{regions_capped, regions_with, undivided_regions};
    let bars = bar_grid(20);
    let welded = |run: &dyn Fn() -> Option<Vec<crate::Region>>| {
        crate::weld::WELDED_PIECES.with(|n| n.set(0));
        let regions = run();
        (regions, crate::weld::WELDED_PIECES.with(std::cell::Cell::get))
    };
    let (all, pieces) = welded(&|| Some(regions_with(&bars, DEFAULT_PRECISION)));
    assert!(pieces > 1000, "{pieces} pieces");
    let capped = |max_edges: usize| regions_capped(&bars, DEFAULT_PRECISION, max_edges).map(|(regions, _)| regions);
    assert_eq!(welded(&|| capped(pieces)), (all.clone(), pieces));
    assert_eq!(welded(&|| undivided_regions(&bars, DEFAULT_PRECISION, pieces, None)), (all, pieces));
    assert_eq!(welded(&|| capped(pieces - 1)), (None, 0));
    assert_eq!(welded(&|| undivided_regions(&bars, DEFAULT_PRECISION, pieces - 1, None)), (None, 0));
}

#[test]
fn divide_and_live_paint_report_the_edge_cap() {
    // A filled square under 300 lines each way crosses the production edge cap.
    // Exercise it once through Live Paint with Gap Detection.
    let mut s = vec![rect(100.0, 100.0, 900.0, 900.0, 7)];
    s.extend(line_grid(300).into_iter().map(|l| Shape::new(l.path, l.rule, l.key + 1)));
    assert_eq!(try_live_paint_with_gaps(&s, 10.0), Err(TooManyPieces));
    // The work budget reports the same cap error before the sweep. A retraced line
    // with 1,500 segments trips it, and gap detection has no loose ends to compare.
    let retraced: Vec<_> = [(0.0, 0.0), (1000.0, 1000.0)].into_iter().cycle().take(1_501).collect();
    let overlapping = [rect(100.0, 100.0, 900.0, 900.0, 7), open(&retraced, 8)];
    assert_eq!(crate::try_pathfinder_with(crate::PathfinderOp::Divide, &overlapping, DEFAULT_PRECISION), Err(TooManyPieces));
    // Without the report, Divide gives back the square alone, uncut.
    assert_eq!(crate::pathfinder_with(crate::PathfinderOp::Divide, &overlapping, DEFAULT_PRECISION).len(), 1);
    assert_eq!(try_live_paint(&overlapping), Err(TooManyPieces));
    assert_eq!(try_live_paint_with_gaps(&overlapping, 10.0), Err(TooManyPieces));
    let (faces, edges) = live_paint(&overlapping);
    assert!(faces.is_empty() && edges.is_empty());
    // Under the cap, both build as before.
    let mut small = vec![rect(100.0, 100.0, 900.0, 900.0, 7)];
    small.extend(line_grid(20).into_iter().map(|l| Shape::new(l.path, l.rule, l.key + 1)));
    assert!(crate::try_pathfinder_with(crate::PathfinderOp::Divide, &small, DEFAULT_PRECISION).is_ok_and(|f| f.len() > 1));
    assert!(try_live_paint(&small).is_ok_and(|(faces, _)| faces.len() > 1));
}

#[test]
fn shape_builder_builds_no_regions_past_its_edge_cap() {
    // 300 lines each way cross 90,000 times with 600 segments: the sweep cuts them into about
    // 180,000 pieces, past the cap, and nothing is built from them.
    let s = line_grid(300);
    let started = work_done();
    let BuilderArrangement { regions, lines, edges, lines_under } = shape_builder(&s, true);
    assert!(regions.is_empty() && lines.is_empty() && edges.is_empty() && lines_under.is_empty(), "{} regions", regions.len());
    assert_eq!(work_done() - started, 0, "no face or edge was looked up");
    // Bars, closed paths only, each edge crossing 300 others: their filled areas are not built
    // either.
    assert!(shape_builder(&bar_grid(150), true).regions.is_empty());
    // Under the cap, the same grid is built.
    assert_eq!(shape_builder(&line_grid(20), false).regions.len(), 19 * 19);
}

#[test]
fn shape_builder_stays_quick_up_to_its_cap() {
    // A wavy ring of nearly the most segments the map takes, crossed by a few lines.
    let n = SHAPE_BUILDER_MAX_SEGMENTS - 8;
    let ring: Vec<Point> = (0..n)
        .map(|k| {
            let t = k as f64 / n as f64 * std::f64::consts::TAU;
            let r = 100.0 + 5.0 * (t * 200.0).sin();
            Point::new(r * t.cos(), r * t.sin())
        })
        .collect();
    let mut s = vec![Shape::new(PathData::single(SubPath::polyline(&ring, true)), FillRule::NonZero, 0)];
    // Closed paths alone are swept for the gaps they enclose.
    let started = work_done();
    assert_eq!(shape_builder(&s, false).regions.len(), 1, "the ring encloses no gap");
    // Reads of indexed items stay in proportion to the ring. Scanning the ring for each edge's
    // source would read about `n` items per edge.
    let most = 64 * n as u64;
    let work = work_done() - started;
    assert!(work <= most, "{work} reads");
    for k in 0..4 {
        let y = -60.0 + 40.0 * f64::from(k);
        s.push(line((-150.0, y), (150.0, y + 7.0), 1));
    }
    let started = work_done();
    let BuilderArrangement { regions, lines, .. } = shape_builder(&s, false);
    assert!(regions.len() >= 5, "the ring cut in five bands at least (the waves make pockets)");
    assert!(lines.len() >= 12, "{}", lines.len());
    let work = work_done() - started;
    assert!(work <= most, "{work} reads");
    // Past the cap, only the filled areas count.
    s.push(line((0.0, 0.0), (1.0, 1.0), 2));
    s[0].path.subpaths[0].anchors.extend((0..16).map(|k| craft_geom::Anchor::corner(Point::new(100.0, f64::from(k)))));
    assert!(shape_builder(&s, false).lines.is_empty());
}

#[test]
fn a_traced_outline_of_many_segments_is_cut_by_lines() {
    // #937: art traced to thousands of segments was past the old cap (4096), so lines stopped
    // cutting it and the Shape Builder offered the whole shapes. A blob of 20 000 segments
    // crossed by two long lines (far wider than any of its segments: the index of the
    // outlines keeps those apart) splits into four regions, each line in four pieces.
    let n = 20_000;
    let blob: Vec<Point> = (0..n)
        .map(|k| {
            let t = k as f64 / n as f64 * std::f64::consts::TAU;
            let r = 100.0 + 5.0 * (t * 37.0).sin();
            Point::new(r * t.cos(), r * t.sin())
        })
        .collect();
    let s = [
        Shape::new(PathData::single(SubPath::polyline(&blob, true)), FillRule::NonZero, 0),
        line((-150.0, 0.0), (150.0, 3.0), 1),
        line((0.0, -150.0), (3.0, 150.0), 2),
    ];
    let BuilderArrangement { regions, lines, .. } = shape_builder(&s, false);
    assert_eq!(regions.len(), 4, "{}", regions.len());
    assert!(regions.iter().all(|r| r.sources == [0]));
    let whole = crate::area(&s[0].path, FillRule::NonZero);
    assert!((regions.iter().map(area).sum::<f64>() - whole).abs() < 1e-6 * whole);
    assert_eq!(lines.iter().filter(|l| l.key == 1).count(), 4, "cut twice by the blob and once by the other line");
    assert_eq!(lines.iter().filter(|l| l.key == 2).count(), 4);
}

#[test]
fn a_hatch_of_parallel_lines_is_cut_line_by_line() {
    // Hundreds of long horizontal lines over a square, all alike in x (the weak axis of an index
    // by x alone), and one vertical line: every strip is cut in two.
    let n: u32 = 300;
    let mut s = vec![rect(0.0, 0.0, 100.0, 100.0, 0)];
    for k in 1..n {
        let y = 100.0 * f64::from(k) / f64::from(n);
        s.push(line((-10.0, y), (110.0, y), u64::from(k)));
    }
    s.push(line((50.0, -10.0), (50.0, 110.0), u64::from(n)));
    let BuilderArrangement { regions, lines, .. } = shape_builder(&s, false);
    assert_eq!(regions.len(), 2 * n as usize, "{}", regions.len());
    assert!(regions.iter().all(|r| r.sources == [0]));
    assert!((regions.iter().map(area).sum::<f64>() - 10000.0).abs() < 1e-6);
    // Each horizontal line: a loose end outside, two pieces inside, a loose end outside.
    assert_eq!(lines.iter().filter(|l| l.key == 1).count(), 4);
    // The vertical line: cut by the square's sides and every hatch line.
    assert_eq!(lines.iter().filter(|l| l.key == u64::from(n)).count(), n as usize + 2);
}

#[test]
fn rect_index_finds_every_rectangle_holding_a_point() {
    // Narrow in x, narrow in y only, and wide both ways: each lookup matches a scan of them all.
    let mut items = vec![(kurbo::Rect::new(0.0, 0.0, 100.0, 100.0), 0usize)];
    for k in 1..50 {
        let a = f64::from(k as u32) * 2.0;
        items.push((kurbo::Rect::new(a, 0.0, a + 1.0, 100.0), k));
        items.push((kurbo::Rect::new(0.0, a, 100.0, a + 1.0), 100 + k));
    }
    items.push((kurbo::Rect::new(f64::NAN, 0.0, 1.0, 1.0), 999));
    let index = RectIndex::new(items.clone());
    for p in [Point::new(4.5, 6.5), Point::new(50.0, 50.0), Point::new(-1.0, 3.0), Point::new(99.5, 0.5)] {
        let mut got: Vec<usize> = index.at(p, 0.1).copied().collect();
        got.sort_unstable();
        let mut want: Vec<usize> = items.iter().filter(|(r, _)| r.inflate(0.1, 0.1).contains(p)).map(|(_, k)| *k).collect();
        want.sort_unstable();
        assert_eq!(got, want, "{p:?}");
    }
    assert_eq!(RectIndex::<usize>::new(Vec::new()).at(Point::ZERO, 1.0).count(), 0);
}

#[test]
fn rect_index_reads_a_diagonal_hatch_only_near_the_point() {
    // 2,000 parallel diagonals a tenth of a point apart: the bounds of every line left of a
    // point hold it, so an index of the bounds alone handed half the hatch to each lookup
    // (quadratic in the hatch, #937). Filed by pieces, a lookup gets the lines of its
    // neighbourhood (a few cells' worth), among them every line through the point.
    let n = 2000;
    let items: Vec<_> = (0..n)
        .map(|k| {
            let d = f64::from(k) * 0.1;
            let s = PathSeg::Line(kurbo::Line::new((d, 0.0), (d + 200.0, 200.0)));
            (s.bounding_box(), (s, k))
        })
        .collect();
    let index = RectIndex::with_footprint(items.clone(), |r, (s, _), cell| segment_footprint(r, s, cell));
    for p in [Point::new(100.0, 100.0), Point::new(130.25, 60.0), Point::new(250.0, 150.0), Point::new(399.9, 200.0)] {
        let got: Vec<u32> = index.at(p, 0.1).map(|(_, k)| *k).collect();
        assert!(got.len() <= n as usize / 4, "{p:?}: {} candidates", got.len());
        let through: Vec<u32> =
            items.iter().filter(|(_, (s, _))| kurbo::ParamCurveNearest::nearest(s, p, 1e-9).distance_sq <= 0.01).map(|(_, (_, k))| *k).collect();
        assert!(!through.is_empty() && through.iter().all(|k| got.contains(k)), "{p:?}: {through:?} vs {got:?}");
    }
    // Faces a hatch cuts a square into: thin stripes across the whole grid, each filed under
    // its own column of cells, so a lookup reads a few of them, not the hatch.
    let stripes: Vec<_> = (0..n).map(|k| (kurbo::Rect::new(f64::from(k) * 0.1, 0.0, f64::from(k) * 0.1 + 0.1, 200.0), k)).collect();
    let index = RectIndex::new(stripes);
    let got: Vec<u32> = index.at(Point::new(100.05, 50.0), 0.0).copied().collect();
    assert_eq!(got, [1000]);
    assert!(index.rest.is_empty());
    // A footprint still finds a point on the item but off the grid's cells' edges, and a
    // degenerate grid (collinear items) is divided along its length.
    let line = PathSeg::Line(kurbo::Line::new((0.0, 0.0), (1000.0, 0.0)));
    let items: Vec<_> = (0..10).map(|k| (line.bounding_box(), (line, k))).collect();
    let index = RectIndex::with_footprint(items, |r, (s, _), cell| segment_footprint(r, s, cell));
    assert_eq!(index.at(Point::new(333.3, 0.0), 0.1).count(), 10);
    assert_eq!(index.at(Point::new(1000.0, 0.0), 0.1).count(), 10);
    assert_eq!(index.at(Point::new(-5.0, 0.0), 0.1).count(), 0);
}

#[test]
fn rect_index_counts_each_entry_it_reads() {
    // Ten collinear lines filed under each of the 10 cells along them: a lookup 300 pt either side
    // reads every line from each of the cells it spans, more than once per line.
    let line = PathSeg::Line(kurbo::Line::new((0.0, 0.0), (1000.0, 0.0)));
    let items: Vec<_> = (0..10).map(|k| (line.bounding_box(), (line, k))).collect();
    let index = RectIndex::with_footprint(items, |r, (s, _), cell| segment_footprint(r, s, cell));
    let started = work_done();
    assert_eq!(index.at(Point::new(500.0, 0.0), 300.0).count(), 10);
    let work = work_done() - started;
    assert!(work >= 50, "{work} reads");
}

/// Finding the input anchor each result anchor lands on reads a few anchors a lookup, however many
/// share one x or one place, and also where rounding has moved them off it.
#[test]
fn input_anchors_on_one_upright_line_or_at_one_point_are_not_all_read() {
    let n = 20_000usize;
    for (name, step, jitter) in [("one x", 0.01, 0.0), ("almost one x", 0.01, 1e-12), ("one point", 0.0, 0.0), ("almost one point", 0.0, 1e-12)] {
        let place = |k: usize| Point::new(100.0 + jitter * ((k * 7919) % n) as f64, step * k as f64);
        let anchors = InputAnchors::new((0..n).map(place), 1e-6);
        let started = work_done();
        for k in 0..n {
            let found = anchors.near(place(k) + kurbo::Vec2::new(3e-7, -3e-7)).expect("an anchor within the tolerance");
            assert_eq!(found.y, place(k).y, "{name}: anchor {k}");
        }
        let work = work_done() - started;
        assert!(work <= 8 * n as u64, "{name}: {work} reads for {n} lookups");
    }
    // Anchors in a cell the lookup reads, but all too far to its right or to its left.
    let anchors = InputAnchors::new((0..n).map(|k| Point::new(100.0 + 1e-7 + 1e-12 * k as f64, 0.0)), 1e-6);
    for x in [100.0 - 0.95e-6, 100.0 + 1.6e-6] {
        let started = work_done();
        assert_eq!(anchors.near(Point::new(x, 0.0)), None);
        let work = work_done() - started;
        assert!((1..=8).contains(&work), "at {x}: {work} reads");
    }
    // An anchor in reach, with many above, below and to the right of it that are not.
    let around = (0..n).flat_map(|k| [0.3, 2.6].map(|y| Point::new(0.25, y + 1e-6 * k as f64)));
    let anchors = InputAnchors::new(around.chain([Point::new(0.0, 1.5)]), 1.0);
    let started = work_done();
    assert_eq!(anchors.near(Point::new(0.0, 1.5)), Some(Point::new(0.0, 1.5)));
    let work = work_done() - started;
    assert!((1..=8).contains(&work), "{work} reads past the anchor");
    // The same with many at one x above and below, all to the left of the anchor in reach.
    let around = (0..n).flat_map(|k| [-1.2, 1.1].map(|y| Point::new(0.0, y + 5e-6 * k as f64)));
    let anchors = InputAnchors::new(around.chain([Point::new(0.5, 0.0)]), 1.0);
    let started = work_done();
    assert_eq!(anchors.near(Point::new(0.0, 0.0)), Some(Point::new(0.5, 0.0)));
    let work = work_done() - started;
    assert!((1..=8).contains(&work), "{work} reads up to the anchor");
}

/// A long list is not searched when its first item stays, as for a run of anchors that all have
/// their own x.
#[test]
fn past_leading_looks_at_one_item_when_it_skips_none() {
    let items: Vec<usize> = (0..20_000).collect();
    for (skipped, most) in [(0, 1), (1, 32), (12_345, 32), (items.len(), 32)] {
        let looks = std::cell::Cell::new(0);
        let left = past_leading(&items, |&k| {
            looks.set(looks.get() + 1);
            k < skipped
        });
        assert_eq!(left, &items[skipped..]);
        assert!((1..=most).contains(&looks.get()), "{} looks to skip {skipped}", looks.get());
    }
    assert!(past_leading(&items[..0], |_| true).is_empty());
}

/// The anchor found is the first by x and then by y of those within the tolerance, as a search
/// through all of them finds it, also for anchors on the tolerance's edge and at negative places.
#[test]
fn the_nearby_input_anchor_is_the_first_of_all_within_the_tolerance() {
    let mut seed = 11u64;
    let mut place = || {
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 40) % 81) as f64 * 0.25 - 10.0
        };
        Point::new(next(), next())
    };
    let mut inputs: Vec<Point> = (0..150).map(|_| place()).collect();
    inputs.extend([Point::new(f64::NAN, 0.0), Point::new(f64::INFINITY, 0.0)]);
    let anchors = InputAnchors::new(inputs.iter().copied(), 1.0);
    inputs.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    let mut missed = 0;
    for _ in 0..4000 {
        let p = place();
        let first = inputs.iter().copied().find(|q| (q.x - p.x).abs() <= 1.0 && (q.y - p.y).abs() <= 1.0);
        assert_eq!(anchors.near(p), first, "at {p:?}");
        missed += usize::from(first.is_none());
    }
    assert!((1..4000).contains(&missed), "lookups with and without an anchor nearby: {missed} without");
}

/// The grid's memory stays linear in the item count: pieces of one segment falling in the same
/// cell file it once, and coincident segments (each along every cell of a one-column grid) go
/// to the scanned list once the grid holds its budget of references, and are still all found.
#[test]
fn rect_index_holds_a_bounded_number_of_references() {
    // Ten collinear horizontal lines: a grid of 10 cells a hundred points wide and a hair tall,
    // so each line's 4096 pieces fall about 400 per cell; filed once per cell.
    let line = PathSeg::Line(kurbo::Line::new((0.0, 0.0), (1000.0, 0.0)));
    let items: Vec<_> = (0..10).map(|k| (line.bounding_box(), (line, k))).collect();
    let index = RectIndex::with_footprint(items, |r, (s, _), cell| segment_footprint(r, s, cell));
    assert!(index.rest.is_empty(), "every line is in the grid, {} scanned", index.rest.len());
    assert!(index.cells.iter().all(|c| c.len() <= 10), "{:?}", index.cells.iter().map(Vec::len).collect::<Vec<_>>());
    assert!(index.cells.iter().map(Vec::len).sum::<usize>() >= 10, "the lines are filed");
    assert_eq!(index.at(Point::new(500.0, 0.0), 0.1).count(), 10);
    // 4,096 coincident vertical segments: one column, a row per segment, every segment along
    // every row would be 16 million references; the budget keeps it to a few hundred per item.
    let n = 4096u32;
    let seg = PathSeg::Line(kurbo::Line::new((50.0, 0.0), (50.0, 200.0)));
    let items: Vec<_> = (0..n).map(|k| (seg.bounding_box(), (seg, k))).collect();
    let index = RectIndex::with_footprint(items, |r, (s, _), cell| segment_footprint(r, s, cell));
    let references: usize = index.cells.iter().map(Vec::len).sum();
    assert!(references <= reference_budget(n as usize, index.cells.len()), "{references} references");
    assert!(references < 2_000_000, "{references} references");
    assert!(!index.rest.is_empty() && index.rest.len() < n as usize, "{} scanned", index.rest.len());
    let mut got: Vec<u32> = index.at(Point::new(50.0, 100.0), 0.1).map(|(_, k)| *k).collect();
    got.sort_unstable();
    assert_eq!(got.len(), n as usize);
    assert_eq!(got, (0..n).collect::<Vec<_>>());
    assert_eq!(index.at(Point::new(60.0, 100.0), 0.1).count(), 0);
}

fn poly(pts: &[(f64, f64)], closed: bool) -> SubPath {
    SubPath::polyline(&pts.iter().map(|&(x, y)| Point::new(x, y)).collect::<Vec<_>>(), closed)
}

fn ends(sp: &SubPath) -> (Point, Point) {
    (sp.anchors[0].p, sp.anchors[sp.anchors.len() - 1].p)
}

/// Each piece cuts out of the input it is keyed by, losing just its own length (what erasing
/// it does), and none is a speck.
fn assert_pieces_cut_out(shapes: &[Shape], arr: &BuilderArrangement) {
    for e in arr.edges.iter().chain(&arr.lines) {
        let len = e.path.length();
        assert!(len > 1e-3, "a speck of a piece, keyed {}: {:?}", e.key, e.path);
        let s = &shapes[e.key as usize];
        let cut = cut_out(&s.path, &e.path.subpaths[0], false, 0.05).unwrap_or_else(|| panic!("{:?} not on input {}", e.path, e.key));
        let lost = s.path.length() - cut.length();
        assert!((lost - len).abs() <= 1e-6 * s.path.length(), "input {} lost {lost} for a piece {len} long", e.key);
    }
}

#[test]
fn a_line_crossed_where_its_two_passes_part_is_cut_once() {
    // The shrunk case of `pieces_cut_out_of_their_inputs`: the sweep cut the first line's way
    // there and its way back by the third line a rounding error (1.2e-6) apart, joined by a
    // stub. The line came back as a speck keyed by the third line and a piece running from
    // the crossing out to (10, 70) and back to the other cut, which erasing took twice over.
    let s = [line((10.0, 70.0), (80.0, 20.0), 0), line((10.0, 40.0), (70.0, 90.0), 0), line((20.0, 80.0), (20.0, 50.0), 0)];
    let arr = shape_builder(&s, true);
    assert_pieces_cut_out(&s, &arr);
    // The first line cut by both others, the other two once each.
    let count = |k: u64| arr.lines.iter().filter(|l| l.key == k).count();
    assert_eq!((count(0), count(1), count(2)), (3, 2, 2), "{:?}", arr.lines);
    let at = Point::new(20.0, 70.0 - 50.0 / 7.0);
    for k in [0, 2] {
        assert!(arr.lines.iter().filter(|l| l.key == k).all(|l| {
            let (a, b) = ends(&l.path.subpaths[0]);
            a.distance(b) > 1.0 && l.path.subpaths[0].anchors.len() == 2
        }));
        assert_eq!(
            arr.lines
                .iter()
                .filter(|l| l.key == k && [ends(&l.path.subpaths[0]).0, ends(&l.path.subpaths[0]).1].iter().any(|p| p.distance(at) < 1e-9))
                .count(),
            2
        );
    }
}

#[test]
fn a_run_of_tiny_level_segments_is_not_contracted_as_stubs() {
    // 2000 segments of 1e-4 (0.2 pt in all), nearly level: each one alone is as short as a
    // stub the sweep leaves between two cuts, but chained they are real geometry, and the
    // stub contraction must not pull them into one vertex.
    let pts: Vec<Point> = (0..=2000).map(|k| Point::new(f64::from(k) * 1e-4, f64::from(k) * 1e-8)).collect();
    let run = Shape::new(PathData::single(SubPath::polyline(&pts, false)), FillRule::NonZero, 0);
    let whole = run.path.length();
    let s = [run, line((0.1003, -1.0), (0.1003, 1.0), 0)];
    let arr = shape_builder(&s, false);
    let pieces: Vec<&Shape> = arr.lines.iter().filter(|l| l.key == 0).collect();
    assert_eq!(pieces.len(), 2, "cut once by the line: {}", pieces.len());
    let total: f64 = pieces.iter().map(|l| l.path.length()).sum();
    // Where the line crosses, one segment may be taken for a stub (it is as short as one),
    // moving the cut by less than a stub's reach; the rest of the run stays.
    assert!((total - whole).abs() <= DEFAULT_PRECISION / 16.0, "{total} of {whole}");
    for l in &pieces {
        let (a, b) = ends(&l.path.subpaths[0]);
        assert!(a.distance(b) > 0.09, "a piece collapsed: {a:?} {b:?}");
    }
    assert_eq!(arr.lines.iter().filter(|l| l.key == 1).count(), 2);
}

#[test]
fn a_dense_hatch_at_exact_binary_steps_cuts_each_line_once_per_crossing() {
    // Lines every 0.25 or 0.5 pt (exact in binary) cut a crossing line or a circle where two
    // passes of each line met it a rounding error apart, adding a speck and a piece there.
    let hatch = |n: i32, step: f64, f: &dyn Fn(f64) -> Shape| -> Vec<Shape> { (1..=n).map(|k| f(step * f64::from(k))).collect() };
    // Horizontal lines across a diagonal: each in two pieces, the diagonal in n + 1.
    let mut s = vec![line((-3.0, -2.0), (33.0, 31.0), 0)];
    s.extend(hatch(119, 0.25, &|y| line((-5.0, y), (35.0, y), 0)));
    let arr = shape_builder(&s, false);
    assert_pieces_cut_out(&s, &arr);
    assert_eq!(arr.lines.iter().filter(|l| l.key == 0).count(), 120);
    assert!((1..=119).all(|k| arr.lines.iter().filter(|l| l.key == k).count() == 2));
    assert_eq!(arr.lines.len(), 120 + 2 * 119);
    // Sloping lines across a 45° one.
    let mut s = vec![line((-3.0, -3.0), (33.0, 33.0), 0)];
    s.extend(hatch(59, 0.5, &|v| line((v - 40.0, -5.0), (v + 40.0, 35.0), 0)));
    let arr = shape_builder(&s, false);
    assert_pieces_cut_out(&s, &arr);
    assert_eq!(arr.lines.len(), 60 + 2 * 59, "{}", arr.lines.len());
    // Vertical lines across a circle: n + 1 strips, each line in three pieces, the circle's
    // outline in two per line.
    let mut s = vec![Shape::new(shapes::ellipse(Rect::new(0.0, 0.0, 30.0, 30.0)), FillRule::NonZero, 0)];
    s.extend(hatch(119, 0.25, &|x| line((x, -5.0), (x, 35.0), 0)));
    let arr = shape_builder(&s, true);
    assert_pieces_cut_out(&s, &arr);
    assert_eq!(arr.regions.len(), 120);
    assert!(arr.regions.iter().all(|r| r.sources == [0]));
    assert!((1..=119).all(|k| arr.lines.iter().filter(|l| l.key == k).count() == 3));
    assert_eq!(arr.lines.len(), 3 * 119);
    assert_eq!(arr.edges.len(), 2 * 119);
}

#[test]
fn shape_builder_edges_are_the_outlines_cut_where_paths_meet() {
    // Two overlapping squares: each outline in two pieces, cut where the other crosses it.
    let s = [rect(0.0, 0.0, 100.0, 100.0, 0), rect(50.0, 50.0, 150.0, 150.0, 1)];
    let with = shape_builder(&s, true);
    assert_eq!(with.regions, shape_builder(&s, false).regions, "the regions don't change");
    assert!(with.lines.is_empty() && shape_builder(&s, false).edges.is_empty());
    assert_eq!(with.edges.len(), 4);
    for key in [0, 1] {
        assert_eq!(with.edges.iter().filter(|e| e.key == key && !e.path.is_closed()).count(), 2);
    }
    let inner = with.edges.iter().find(|e| e.key == 0 && e.path.bounds() == Some(Rect::new(50.0, 50.0, 100.0, 100.0))).expect("A inside B");
    // Erasing it opens A there.
    let cut = cut_out(&s[0].path, &inner.path.subpaths[0], false, 1e-3).expect("on A");
    assert_eq!(cut.subpaths.len(), 1);
    let sp = &cut.subpaths[0];
    assert!(!sp.closed && sp.anchors.len() == 5, "{sp:?}");
    let (a, b) = ends(sp);
    assert!([a, b].contains(&Point::new(100.0, 50.0)) && [a, b].contains(&Point::new(50.0, 100.0)), "{a:?} {b:?}");
    assert!((cut.length() - 300.0).abs() < 1e-6, "{}", cut.length());
    // Not on B.
    assert_eq!(cut_out(&s[1].path, &inner.path.subpaths[0], false, 1e-3), None);
    // A lone square's edge is its whole outline: erasing it leaves nothing.
    let lone = shape_builder(&s[..1], true);
    assert_eq!(lone.edges.len(), 1);
    assert!(cut_out(&s[0].path, &lone.edges[0].path.subpaths[0], false, 1e-3).unwrap().is_empty());
}

#[test]
fn cut_out_splits_open_paths_and_keeps_closing_edges_invisible() {
    let open = PathData::single(poly(&[(0.0, 0.0), (100.0, 0.0)], false));
    let cut = cut_out(&open, &poly(&[(60.0, 0.0), (30.0, 0.0)], false), false, 1e-3).unwrap();
    let mut parts: Vec<(Point, Point)> = cut.subpaths.iter().map(ends).collect();
    parts.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    assert_eq!(parts, vec![(Point::new(0.0, 0.0), Point::new(30.0, 0.0)), (Point::new(60.0, 0.0), Point::new(100.0, 0.0))]);
    // An end piece only shortens it.
    let cut = cut_out(&open, &poly(&[(70.0, 0.0), (100.0, 0.0)], false), false, 1e-3).unwrap();
    assert_eq!(cut.subpaths.iter().map(ends).collect::<Vec<_>>(), vec![(Point::new(0.0, 0.0), Point::new(70.0, 0.0))]);

    // A filled open path runs on round its invisible closing edge (100,100) → (0,0).
    let corner = PathData::single(poly(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)], false));
    let piece = poly(&[(100.0, 50.0), (100.0, 100.0), (50.0, 50.0)], false);
    assert_eq!(cut_out(&corner, &piece, false, 1e-3), None, "without the fill it isn't on the path");
    let cut = cut_out(&corner, &piece, true, 1e-3).unwrap();
    assert_eq!(cut.subpaths.len(), 1);
    assert_eq!(cut.subpaths[0].anchors.iter().map(|a| a.p).collect::<Vec<_>>(), [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)].map(Point::from));
    // Cut elsewhere, the closing edge stays invisible: two open runs, not one through it.
    let cut = cut_out(&corner, &poly(&[(20.0, 0.0), (60.0, 0.0)], false), true, 1e-3).unwrap();
    assert_eq!(cut.subpaths.len(), 2);
    assert!(cut.subpaths.iter().all(|sp| !sp.closed));
    assert!((cut.length() - 160.0).abs() < 1e-6, "{}", cut.length());
}

/// The invisible closing edge of a bow tie passes the middle of a piece nearer than the line the piece is
/// of. The piece does not lie along that edge, so it is cut from the line.
#[test]
fn a_piece_is_cut_from_the_subpath_that_it_lies_on() {
    let line = poly(&[(-20.0, 50.0001), (20.0, 50.0001)], false);
    let bow_tie = poly(&[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)], false);
    let piece = poly(&[(-10.0, 50.0), (10.0, 50.0)], false);
    for (at, subpaths) in [(0, [line.clone(), bow_tie.clone()]), (1, [bow_tie.clone(), line])] {
        let cut = cut_out(&PathData::new(subpaths.to_vec()), &piece, true, 1e-3).expect("on the line");
        assert_eq!(cut.subpaths.len(), 3);
        assert_eq!(cut.subpaths[2 * (1 - at)], bow_tie);
        let ends: Vec<_> = cut.subpaths[at..at + 2].iter().map(ends).map(|(a, b)| [a.x, b.x]).collect();
        assert_eq!(ends, [[-20.0, -10.0], [10.0, 20.0]]);
    }
    assert_eq!(cut_out(&PathData::single(bow_tie), &piece, true, 1e-3), None);
    // A line that joins the same ends and is beside the piece on its way is another one.
    let piece = poly(&[(0.0, 0.0), (100.0, 0.0)], false);
    let short = poly(&[(45.0, 0.0), (55.0, 0.0)], false);
    for (off, is_cut) in [(1.5, false), (0.5, true)] {
        let beside = poly(&[(0.0, 0.0), (10.0, off), (30.0, off), (40.0, 0.0), (100.0, 0.0)], false);
        assert_eq!(cut_out(&PathData::new(vec![short.clone(), beside]), &piece, false, 1.0).is_some(), is_cut, "{off}");
    }
}

/// Fill closing leaves a straight open path open, even if its closing curve would overshoot.
#[test]
fn cut_out_keeps_open_paths_without_area_open() {
    use craft_geom::Anchor;

    let open = PathData::single(poly(&[(0.0, 0.0), (100.0, 0.0)], false));
    let middle = poly(&[(30.0, 0.0), (60.0, 0.0)], false);
    let cut = cut_out(&open, &middle, true, 1e-3).unwrap();
    assert_eq!(cut.subpaths.len(), 2);
    assert!(cut.subpaths.iter().all(|sp| !sp.closed));
    assert_eq!(Some(cut), cut_out(&open, &middle, false, 1e-3));

    let [from, to, beyond] = [(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)].map(Point::from);
    let open = PathData::single(SubPath::new(vec![Anchor::with_handles(from, beyond, from), Anchor::with_handles(to, to, beyond)], false));
    let cut = cut_out(&open, &middle, true, 1e-3).unwrap();
    assert_eq!(Some(cut), cut_out(&open, &middle, false, 1e-3));
    let overshoot = poly(&[(120.0, 0.0), (140.0, 0.0)], false);
    assert_eq!(cut_out(&open, &overshoot, true, 1e-3), None);

    // The piece lies on the line between the ends, which closes the fill of the higher triangle only:
    // the lower one encloses too little to count.
    let piece = poly(&[(3000.0, 0.0), (6000.0, 0.0)], false);
    for (height, on_it) in [(1e-5, false), (100.0, true)] {
        let triangle = PathData::single(poly(&[(0.0, 0.0), (5000.0, height), (10_000.0, 0.0)], false));
        assert_eq!(cut_out(&triangle, &piece, true, 1e-6).is_some(), on_it, "{height}");
    }
}

/// A path whose lobes have signed areas that cancel encloses them all the same. A path that retraces
/// itself encloses nothing.
#[test]
fn lobes_that_cancel_are_an_enclosed_area() {
    use craft_geom::Anchor;
    let bow_tie = poly(&[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)], false);
    // An S: one curve that crosses the straight line between its ends in the middle.
    let [from, to, down, up] = [(0.0, 0.0), (90.0, 0.0), (30.0, 60.0), (60.0, -60.0)].map(Point::from);
    let s_curve = SubPath::new(vec![Anchor::with_handles(from, from, down), Anchor::with_handles(to, up, to)], false);
    // The curve of an arch, there and back.
    let (left, right) = (Point::new(20.0, 50.0), Point::new(70.0, 50.0));
    let arch = SubPath::new(
        vec![Anchor::with_handles(from, from, left), Anchor::with_handles(to, right, right), Anchor::with_handles(from, left, from)],
        false,
    );
    let level = poly(&[(0.0, 5.0), (40.0, 5.0), (90.0, 5.0)], false);
    let slanted = poly(&[(0.0, 0.0), (90.0, 30.0)], false);
    // Enough passes along one line that a sweep of them would be refused.
    let hatched = poly(&(0..3001).map(|i| [(0.0, 0.0), (100.0, 100.0)][i % 2]).collect::<Vec<_>>(), false);
    let folded = poly(&[(0.0, 0.0), (90.0, 30.0), (60.0, 90.0), (90.0, 30.0)], false);
    for (what, sp, encloses) in [
        ("a bow tie", &bow_tie, true),
        ("an S curve", &s_curve, true),
        ("an arch there and back", &arch, false),
        ("a level line", &level, false),
        ("a slanted line", &slanted, false),
        ("a line retraced many times", &hatched, false),
        ("a fold", &folded, false),
        ("a point", &poly(&[(0.0, 0.0)], false), false),
        ("an empty subpath", &SubPath::new(vec![], false), false),
        ("a coordinate that is not a number", &poly(&[(0.0, 0.0), (100.0, 100.0), (100.0, f64::NAN), (0.0, 100.0)], false), false),
    ] {
        assert_eq!(encloses_area(sp), encloses, "{what}");
    }

    let tangle = open_tangle();
    let mut closed = BezPath::new();
    SubPath { closed: true, ..tangle.clone() }.to_bezpath_into(&mut closed);
    assert!(signed_area(&closed).abs() < 1e-3, "{}", signed_area(&closed));
    assert_eq!(crate::try_area(&PathData::single(tangle.clone()), FillRule::NonZero), Err(crate::PathOpsError::TooComplex));
    assert!(!encloses_area(&tangle), "a path too complex to measure");
}

/// `points` as an open path whose end anchors have handles that point away from it, `before` at the
/// start and `after` at the end. A fill draws neither.
fn with_end_handles(points: &[(f64, f64)], before: (f64, f64), after: (f64, f64)) -> SubPath {
    let mut sp = poly(points, false);
    sp.anchors.first_mut().unwrap().h_in = before.into();
    sp.anchors.last_mut().unwrap().h_out = after.into();
    sp
}

/// A fill closes an open path with a straight line, whatever handles its end anchors have: a path
/// that would have an area only with that line bent encloses none, and the edge to cut is the line.
#[test]
fn end_handles_do_not_bend_the_edge_that_closes_a_fill() {
    let line = with_end_handles(&[(0.0, 0.0), (90.0, 0.0)], (0.0, 60.0), (90.0, 60.0));
    assert!(!encloses_area(&line));

    let corner = with_end_handles(&[(0.0, 0.0), (90.0, 0.0), (90.0, 90.0)], (-90.0, 90.0), (0.0, 180.0));
    assert!(encloses_area(&corner));
    let path = PathData::single(corner);
    let piece = poly(&[(60.0, 60.0), (0.0, 0.0), (40.0, 0.0)], false);
    let cut = cut_out(&path, &piece, true, 1e-3).expect("on the straight closing edge");
    let left: Vec<Vec<Point>> = cut.subpaths.iter().map(|sp| sp.anchors.iter().map(|a| a.p).collect()).collect();
    assert_eq!(left, [[(40.0, 0.0), (90.0, 0.0), (90.0, 90.0)].map(Point::from).to_vec()]);
}

#[test]
fn shape_builder_keeps_a_rectangle_beside_an_open_tangle() {
    let rectangle = rect(1000.0, 0.0, 1010.0, 10.0, 0);
    let bounds = rectangle.path.bounds();
    let mut tangle = open_tangle();
    tangle.closed = encloses_area(&tangle);
    let shapes = [rectangle, Shape::new(PathData::single(tangle), FillRule::NonZero, 1)];
    let regions = shape_builder(&shapes, false).regions;
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].sources, vec![0]);
    assert_eq!(regions[0].path.bounds(), bounds);
}

fn open_tangle() -> SubPath {
    // 2,200 lines across and 2,200 down in one path from (0, 0): 4,840,000 pairs of them can cross. The mirror image
    // that follows, also from (0, 0), has the opposite signed area.
    let (step, side) = (|i: u32| f64::from(i) * 0.25, |i: u32| 550.0 * f64::from(i % 2));
    let half = (0..=2200).map(|i| (side(i), step(i))).chain((0..=2200).map(|i| (step(i), side(i))));
    poly(&half.clone().chain(half.map(|(x, y)| (-x, y))).collect::<Vec<_>>(), false)
}

/// The edge that closes a filled bow tie is one that a piece can run over, and stays invisible.
#[test]
fn cut_out_runs_over_the_edge_that_closes_a_filled_bow_tie() {
    let bow_tie = PathData::single(poly(&[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)], false));
    let piece = poly(&[(25.0, 75.0), (0.0, 100.0), (0.0, 40.0)], false);
    assert_eq!(cut_out(&bow_tie, &piece, false, 1e-3), None, "without the fill it isn't on the path");
    let cut = cut_out(&bow_tie, &piece, true, 1e-3).expect("on the closing edge");
    let left: Vec<Vec<Point>> = cut.subpaths.iter().map(|sp| sp.anchors.iter().map(|a| a.p).collect()).collect();
    assert_eq!(left, [[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (25.0, 75.0)].map(Point::from).to_vec()]);
    assert!(cut.subpaths.iter().all(|sp| !sp.closed));
}

/// Cutting a long run out of an outline with many segments looks along the outline a fixed number of
/// times, however many segments the run has.
#[test]
fn cut_out_work_grows_with_the_outline_not_its_square() {
    let zigzag = |n: usize| (0..n).map(|i| (i as f64, (i % 2) as f64 * 5.0)).collect::<Vec<_>>();
    let work = |n: usize| {
        let path = PathData::single(poly(&zigzag(n), false));
        let piece = poly(&zigzag(n)[1..n - 1], false);
        let started = work_done();
        assert_eq!(cut_out(&path, &piece, false, 1e-3).expect("on the zigzag").subpaths.len(), 2);
        work_done() - started
    };
    let (small, large) = (work(401), work(1601));
    assert!(large <= small * 5, "{small} then {large} for four times the segments");
}

/// The long diagonals of a hatch drawn in one stroke have bounds that nearly all overlap. Each is
/// compared with the few others near it, not with every one whose bounds hold the point.
#[test]
fn cut_out_work_stays_below_the_square_of_a_diagonal_hatch() {
    let work = |n: usize| {
        let step = 1000.0 / n as f64;
        let hatch: Vec<_> = (0..n).map(|i| (i as f64 * step + (i % 2) as f64 * 1000.0, (i % 2) as f64 * 1000.0)).collect();
        let path = PathData::single(poly(&hatch, false));
        let started = work_done();
        let rest = cut_out(&path, &poly(&hatch[1..n - 1], false), false, 1e-3).expect("on the hatch");
        assert_eq!(rest.subpaths.len(), 2);
        work_done() - started
    };
    let (small, large) = (work(201), work(801));
    assert!(large <= small * 10, "{small} then {large} for four times the segments");
}

/// The segments of a level or nearly level line are not cut into thousands of pieces the size of the
/// lookup grid's cells, which have almost no height there.
#[test]
fn cut_out_splits_the_segments_of_a_nearly_level_line_into_few_pieces() {
    for height in [0.0, 0.002, 0.1] {
        let line: Vec<_> = (0..101).map(|i| (i as f64 * 10.0, (i % 2) as f64 * height)).collect();
        let path = PathData::single(poly(&line, false));
        let started = work_done();
        let rest = cut_out(&path, &poly(&line[1..100], false), false, 1e-3).expect("on the line");
        assert_eq!(rest.subpaths.len(), 2);
        let work = work_done() - started;
        // 64 pieces for each of the path and the piece, the cells those are filed under, and lookups.
        assert!(work < 100 * 400, "{height} high: {work} for 100 segments");
    }
}

#[test]
fn cut_out_work_is_bounded_when_the_outline_retraces_itself() {
    let work = |n: usize| {
        // The ends match, but every run between them includes the retraced line.
        let mut points = vec![(-10.0, 0.0)];
        points.extend((0..=n).map(|i| ((i % 2) as f64 * 100.0, 0.0)));
        points.push((110.0, 0.0));
        let path = PathData::single(poly(&points, false));
        let piece = poly(&[(-10.0, 0.0), (110.0, 0.0)], false);
        let started = work_done();
        assert_eq!(cut_out(&path, &piece, false, 1e-3), None);
        work_done() - started
    };
    let (small, large) = (work(401), work(1601));
    assert!(large <= small * 5, "{small} then {large} for four times the segments");
}

/// Every segment of a piece that runs back and forth over one level line crosses the whole lookup
/// grid. Neither filing them nor comparing the path with them takes each with every other.
#[test]
fn cut_out_work_stays_below_the_square_of_a_piece_that_retraces_itself() {
    let work = |n: usize| {
        let mut points = vec![(-10.0, 0.0)];
        points.extend((0..=n).map(|i| ((i % 2) as f64 * 100.0, 0.0)));
        points.push((110.0, 0.0));
        let line = poly(&points, false);
        let started = work_done();
        assert!(cut_out(&PathData::single(line.clone()), &line, false, 1e-3).expect("the whole line").is_empty());
        work_done() - started
    };
    let (small, large) = (work(401), work(1601));
    assert!(large <= small * 8, "{small} then {large} for four times the segments");
}

#[test]
fn rect_index_tests_an_item_once_and_stops_at_the_first_that_passes() {
    use std::cell::RefCell;
    // Three lines along the same 10 cells, and one past the end of what a lookup reaches.
    let line = |x0: f64, x1: f64| PathSeg::Line(kurbo::Line::new((x0, 0.0), (x1, 0.0)));
    let items: Vec<_> = [line(0.0, 1000.0), line(0.0, 1000.0), line(0.0, 1000.0), line(1000.0, 1010.0)]
        .into_iter()
        .enumerate()
        .map(|(k, s)| (s.bounding_box(), (s, k)))
        .collect();
    let index = RectIndex::with_footprint(items, |r, (s, _), cell| segment_footprint(r, s, cell));
    let tested = |pass: &[usize]| {
        let seen = RefCell::new(Vec::new());
        let found = index.any_at(Point::new(500.0, 0.0), 300.0, |(_, k)| {
            seen.borrow_mut().push(*k);
            pass.contains(k)
        });
        (found, seen.into_inner())
    };
    assert_eq!(tested(&[]), (false, vec![0, 1, 2]));
    assert_eq!(tested(&[1]), (true, vec![0, 1]));
    assert_eq!(tested(&[3]), (false, vec![0, 1, 2]), "the line out of reach is not tested");
}

/// The segments that a cut leaves whole keep their handles to the bit and the anchors between them their
/// kind, on both sides of an open path and round the start of a closed one.
#[test]
fn cut_out_keeps_the_whole_segments_it_leaves() {
    use craft_geom::{Anchor, AnchorKind};
    let p = |x: f64, y: f64| Point::new(x, y);
    let mut anchors = vec![
        Anchor::with_handles(p(0.1, 0.7), p(0.1, 0.7), p(3.3, 19.1)),
        Anchor::with_handles(p(20.3, 21.7), p(11.9, 21.7), p(27.7, 21.7)),
        Anchor::with_handles(p(41.9, 3.1), p(37.3, 13.9), p(41.9, 3.1)),
        Anchor::with_handles(p(141.9, 3.1), p(141.9, 3.1), p(147.7, 17.3)),
        Anchor::with_handles(p(170.9, 33.1), p(159.1, 29.9), p(181.3, 37.7)),
        Anchor::with_handles(p(199.3, 71.9), p(191.7, 51.1), p(199.3, 71.9)),
    ];
    // Its handles are in line, but it is not smooth.
    anchors[1].kind = AnchorKind::Corner;
    let on_the_line = poly(&[(70.0, 3.1), (90.0, 3.1)], false);
    let cut = |closed: bool| cut_out(&PathData::single(SubPath::new(anchors.clone(), closed)), &on_the_line, false, 1e-3).unwrap().subpaths;
    let parts = cut(false);
    let [before, after] = parts.as_slice() else { panic!("{parts:?}") };
    assert_eq!((&before.anchors.to_vec()[..3], &after.anchors.to_vec()[1..]), (&anchors[..3], &anchors[3..]));
    assert_eq!((before.anchors[3].p, after.anchors[0].p), (p(70.0, 3.1), p(90.0, 3.1)));
    let ring = cut(true);
    let [round] = ring.as_slice() else { panic!("{ring:?}") };
    // The run between two stops, round the start of the ring, is that piece too.
    let ring = SubPath::new(anchors.clone(), true);
    let run = run_around(&ring, &[p(70.0, 3.1), p(90.0, 3.1)], ring.segment(4).eval(0.5), 1e-3).unwrap();
    for round in [round.anchors.to_vec(), run.anchors.to_vec()] {
        assert_eq!((&round[1..4], &round[4..7]), (&anchors[3..], &anchors[..3]));
    }
}

/// A run leaves out the parts of segments that are only rounding, and one without a length is none. A run
/// that starts a real distance past an anchor starts there, however long the segment is.
#[test]
fn a_span_has_no_segments_of_only_rounding() {
    use super::shape_builder::span;
    let sp = poly(&[(0.1, 0.7), (9.3, 4.1), (7.7, 13.9), (3.1, 17.3)], false);
    let run = span(&sp, 1.0 - 1e-13, 2.0 + 1e-13).unwrap();
    assert_eq!(run.anchors, [sp.anchors[1], sp.anchors[2]]);
    let long = poly(&[(0.0, 0.0), (3e12, 0.0)], false);
    assert!(span(&long, 5e-13, 1.0).unwrap().anchors[0].p.x > 0.0);
    for (from, to) in [(1.0 - 1e-13, 1.0 + 1e-13), (2.0, 1.0), (f64::NAN, 1.0), (f64::NEG_INFINITY, 1.0), (0.0, f64::NAN), (0.0, f64::INFINITY)] {
        assert_eq!(span(&sp, from, to), None, "{from} {to}");
    }
}

#[test]
fn run_around_stops_at_the_stops_either_side() {
    // A lone square's edge is its whole outline; with its corners as stops, a point by any side
    // gives that side.
    let lone = shape_builder(&[rect(0.0, 0.0, 100.0, 100.0, 0)], true);
    let edge = &lone.edges[0].path.subpaths[0];
    let corners = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)].map(Point::from);
    let side = |at: (f64, f64)| {
        run_around(edge, &corners, Point::from(at), 1e-3).map(|sp| (sp.closed, PathData::single(sp.clone()).length(), PathData::single(sp).bounds()))
    };
    assert_eq!(side((50.0, 1.0)), Some((false, 100.0, Some(Rect::new(0.0, 0.0, 100.0, 0.0)))));
    for at in [(0.5, 50.0), (99.0, 50.0), (50.0, 100.0)] {
        let (closed, length, _) = side(at).expect("a side");
        assert!(!closed && (length - 100.0).abs() < 1e-6, "{at:?}: {length}");
    }
    // Without two stops on it, the run would be all of the outline.
    assert_eq!(run_around(edge, &corners[..1], Point::new(50.0, 0.0), 1e-3), None);
    // An open piece's run ends at the piece's own ends where no stop comes first; (40, 5) lies
    // off the line and does not stop the run.
    let line = poly(&[(0.0, 0.0), (100.0, 0.0)], false);
    let run = run_around(&line, &[Point::new(40.0, 0.0), Point::new(40.0, 5.0)], Point::new(70.0, 0.0), 1e-3).unwrap();
    assert_eq!(ends(&run), (Point::new(40.0, 0.0), Point::new(100.0, 0.0)));
    let run = run_around(&line, &[Point::new(40.0, 0.0)], Point::new(10.0, 0.0), 1e-3).unwrap();
    assert_eq!(ends(&run), (Point::new(0.0, 0.0), Point::new(40.0, 0.0)));
    // A stop counts only where it is nearest the piece: the folded line's last anchor lies
    // 0.02 from its first side and does not stop the run there.
    let folded = poly(&[(0.0, 0.0), (100.0, 0.0), (50.0, 0.02)], false);
    let stops = folded.anchors.iter().map(|a| a.p).collect::<Vec<_>>();
    let run = run_around(&folded, &stops, Point::new(25.0, 0.0), 0.05).unwrap();
    assert_eq!(ends(&run), (Point::new(0.0, 0.0), Point::new(100.0, 0.0)));
}

#[test]
fn run_around_a_ring_of_4000_sides_measures_only_the_stops_it_reaches() {
    // Every anchor of the ring is a stop, so each run is one side. Measuring every stop along
    // the whole ring would take 16 million nearest-point searches a call.
    let n = 4000;
    let pts: Vec<(f64, f64)> = (0..n)
        .map(|k| {
            let a = k as f64 * std::f64::consts::TAU / n as f64;
            (500.0 * a.cos(), 500.0 * a.sin())
        })
        .collect();
    let ring = poly(&pts, true);
    let stops: Vec<Point> = ring.anchors.iter().map(|a| a.p).collect();
    let started = work_done();
    for k in (0..n).step_by(200) {
        let run = run_around(&ring, &stops, ring.segment(k).eval(0.5), 1e-3).expect("a side");
        assert_eq!(ends(&run), (stops[k], stops[(k + 1) % n]), "side {k}");
    }
    let work = work_done() - started;
    assert!(work <= 1_000_000, "20 runs made {work} searches");
}

#[test]
fn run_around_a_folded_piece_measures_the_same_stop_only_once() {
    // Every segment passes within tolerance of the stop, but only the last segment actually
    // contains it. The hover is on the first segment, so the run crosses all the folds.
    let n = 500usize;
    let pts: Vec<_> = (0..=n).map(|k| (if k % 2 == 0 { 0.0 } else { 100.0 }, 0.02 * n.saturating_sub(k + 1) as f64 / n as f64)).collect();
    let piece = poly(&pts, false);
    let stop = Point::new(50.0, 0.0);
    let started = work_done();
    let run = run_around(&piece, &[stop], piece.segment(0).eval(0.5), 0.05).expect("a run through all the folds");
    assert_eq!(ends(&run), (Point::from(pts[0]), stop));
    assert_eq!(run.segment_count(), n);
    let work = work_done() - started;
    assert_eq!(work, 2 * n as u64, "one nearest-point search for the hover and one for the stop");
}

/// Proptest shrank a failure of `pieces_cut_out_of_their_inputs` to this input with linesweeper
/// 0.5. The sweep cuts lines 0 and 1 at points of their crossing up to 1.4 `eps` apart, and
/// `vertex_id` merges a point only into a vertex within `eps` of it. Line 0's loose end in the
/// square is still one piece, and erasing it shortens line 0 by its length only. No face or
/// merged outline runs out along it and back.
#[test]
fn a_loose_end_is_one_piece_when_the_sweep_cuts_its_passes_apart() {
    let s = [line((30.0, 20.0), (70.0, 0.0), 0), line((40.0, 0.0), (0.0, 90.0), 1), rect(10.0, 0.0, 40.0, 30.0, 2)];
    let arr = shape_builder(&s, true);
    for key in 0..3 {
        assert_eq!(arr.edges.iter().chain(&arr.lines).filter(|e| e.key == key).count(), 3, "pieces of {key}");
    }
    for e in arr.edges.iter().chain(&arr.lines) {
        let input = &s[e.key as usize].path;
        let cut = cut_out(input, &e.path.subpaths[0], false, 0.05).expect("on its input");
        assert!((input.length() - cut.length() - e.path.length()).abs() < 1e-6, "{:?}", e.path);
    }
    // From (30,20) to the crossing at (220/7, 135/7).
    let loose = arr.lines.iter().find(|l| l.path.subpaths[0].anchors.iter().any(|a| a.p == Point::new(30.0, 20.0))).expect("the loose end");
    assert_eq!(loose.path.subpaths[0].anchors.len(), 2, "{:?}", loose.path);
    assert!((loose.path.length() - 2000f64.sqrt() / 28.0).abs() < 1e-6, "{}", loose.path.length());
    let (faces, _) = live_paint(&s);
    let left = at(&faces, 15.0, 15.0);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].path.subpaths[0].anchors.len(), 4, "(10,0) (40,0) (26.67,30) (10,30): {:?}", left[0].path);
    let merged = crate::FaceMerger::new(&s).merge(&faces.iter().collect::<Vec<_>>());
    assert_eq!(merged.subpaths.len(), 1, "the square: {merged:?}");
    assert_eq!(merged.subpaths[0].anchors.len(), 4, "{merged:?}");
}

fn arb_segment() -> impl Strategy<Value = Shape> {
    let c = || (0..10i32).prop_map(|v| f64::from(v) * 10.0);
    prop_oneof![
        (c(), c(), c(), c()).prop_map(|(a, b, x, y)| line((a, b), (x, y), 0)),
        (c(), c(), 1..5i32, 1..5i32).prop_map(|(x, y, w, h)| rect(x, y, x + f64::from(w) * 10.0, y + f64::from(h) * 10.0, 0)),
        (c(), c(), 1..5i32).prop_map(|(x, y, r)| {
            let r = f64::from(r) * 10.0;
            Shape::new(shapes::ellipse(Rect::new(x, y, x + r, y + r)), FillRule::EvenOdd, 0)
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Faces never overlap, and a face's sources are exactly the inputs whose fill holds a
    /// point inside it.
    #[test]
    fn faces_are_disjoint_and_know_what_covers_them(shapes in prop::collection::vec(arb_segment(), 1..7)) {
        let (faces, _) = live_paint(&shapes);
        for f in &faces {
            prop_assert!(area(f) > 0.0);
            let Some(p) = crate::interior_point(&f.path) else { continue };
            prop_assert_eq!(faces.iter().filter(|g| g.contains(p)).count(), 1, "{:?} in more than one face", p);
            let covering: Vec<usize> = shapes
                .iter()
                .enumerate()
                .filter(|(_, s)| s.path.is_closed() && craft_geom::hit::fill_contains(&s.path.to_bezpath(), s.rule, p))
                .map(|(i, _)| i)
                .collect();
            prop_assert_eq!(&f.sources, &covering, "at {:?}", p);
        }
    }

    /// Closed shapes alone: the filled faces cover exactly the Pathfinder regions.
    #[test]
    fn filled_faces_are_the_pathfinder_regions(shapes in prop::collection::vec(arb_segment(), 1..6)) {
        let closed: Vec<Shape> = shapes.into_iter().filter(|s| s.path.is_closed()).collect();
        let (faces, _) = live_paint(&closed);
        let filled: f64 = faces.iter().filter(|f| !f.sources.is_empty()).map(area).sum();
        let regions: f64 = crate::regions(&closed).iter().map(|r| area(r).abs()).sum();
        // Both refit split curves to [`DEFAULT_PRECISION`], so curved areas may differ by up
        // to that much along every outline.
        let outlines: f64 = closed.iter().map(|s| s.path.to_bezpath().perimeter(1e-6)).sum();
        prop_assert!((filled - regions).abs() <= 1e-9 + DEFAULT_PRECISION * outlines, "{} vs {}", filled, regions);
    }

    /// Every edge and line piece cuts out of the input it is keyed by, which loses its length
    /// and nothing else.
    #[test]
    fn pieces_cut_out_of_their_inputs(shapes in prop::collection::vec(arb_segment(), 1..6)) {
        let arr = shape_builder(&shapes, true);
        for e in arr.edges.iter().chain(&arr.lines) {
            let (Some(s), Some(piece)) = (shapes.get(e.key as usize), e.path.subpaths.first()) else { continue };
            let len = e.path.length();
            let cut = cut_out(&s.path, piece, false, 0.05);
            if len <= 0.05 {
                // A speck where two paths touch.
                prop_assert!(cut.is_none());
                continue;
            }
            prop_assert!(cut.is_some(), "{:?} not on {:?}", piece, s.path);
            let lost = s.path.length() - cut.map_or(0.0, |c| c.length());
            prop_assert!((lost - len).abs() <= 0.05 + 1e-3 * len, "lost {} for a piece {} long", lost, len);
        }
    }

    /// Lines anywhere (not on a grid): faces stay disjoint, and nothing panics.
    #[test]
    fn free_lines_make_disjoint_faces(pts in prop::collection::vec((-50.0..150.0f64, -50.0..150.0f64, -50.0..150.0f64, -50.0..150.0f64), 2..9)) {
        let lines: Vec<Shape> = pts.into_iter().map(|(a, b, x, y)| line((a, b), (x, y), 0)).collect();
        let (faces, edges) = live_paint(&lines);
        prop_assert!(edges.len() >= lines.len().min(1));
        for f in &faces {
            prop_assert!(f.sources.is_empty());
            if let Some(p) = crate::interior_point(&f.path) {
                prop_assert_eq!(faces.iter().filter(|g| g.contains(p)).count(), 1);
            }
        }
    }
}

#[test]
fn many_lines_stay_quick() {
    // 60 lines through a 100 pt square: about 900 crossings.
    let lines: Vec<Shape> = (0..60)
        .map(|k| {
            let t = f64::from(k) * 0.37;
            line((50.0 + 80.0 * t.cos(), 50.0 + 80.0 * t.sin()), (50.0 - 80.0 * (t + 1.1).cos(), 50.0 - 80.0 * (t + 1.1).sin()), 0)
        })
        .collect();
    let started = work_done();
    let (faces, _) = live_paint(&lines);
    assert!(faces.len() > 500, "{}", faces.len());
    let work = work_done() - started;
    assert!(work <= 150_000, "{work} reads");
}

/// Three circles of radius 37.3, each `apart` from the next, and the middle of the pocket they
/// enclose.
fn three_circles(apart: f64) -> (Vec<Shape>, Point) {
    let (r, side) = (37.3, 2.0 * 37.3 + apart);
    let height = side * 0.75_f64.sqrt();
    let (x, y) = (211.7, 198.4);
    let s = vec![circle(x, y, r, 0), circle(x + side, y, r, 1), circle(x + side / 2.0, y + height, r, 2)];
    (s, Point::new(x + side / 2.0, y + height / 3.0))
}

#[test]
fn circles_touching_at_points_enclose_a_region_at_every_gap() {
    // The triangle between the centers without a sixth of each circle.
    let pocket = 37.3_f64.powi(2) * (3.0_f64.sqrt() - std::f64::consts::FRAC_PI_2);
    for apart in [0.0, 2e-6, 1.2e-5] {
        let (s, middle) = three_circles(apart);
        for gap in [0.0, 0.05, 3.0, 6.0, 12.0] {
            let (built, report) = shape_builder_with_gap_report(&s, false, gap);
            assert!(!report.is_limited(), "{apart} apart, gap {gap}");
            assert!(report.gaps.is_empty(), "the shared anchors close the pocket: {:?}", report.gaps);
            for faces in [&built.regions, &live_paint_with_gaps(&s, gap).0] {
                assert_eq!(faces.len(), 4, "{apart} apart, gap {gap}");
                let hit = at(faces, middle.x, middle.y);
                assert_eq!(hit.len(), 1);
                assert!(hit[0].sources.is_empty());
                assert!((area(hit[0]).abs() - pocket).abs() < 1.0, "{} vs {pocket}", area(hit[0]));
            }
        }
    }
}

#[test]
fn circles_touching_inside_a_shape_part_the_area_between_them() {
    let (circles, middle) = three_circles(2e-6);
    let mut s = vec![rect(0.0, 0.0, 600.0, 600.0, 3)];
    s.extend(circles);
    let regions = shape_builder(&s, false).regions;
    assert_eq!(regions.len(), 5, "the circles, the pocket and what is left of the rectangle");
    let pocket = at(&regions, middle.x, middle.y);
    let circle = at(&regions, 211.7, 198.4);
    assert_eq!((pocket.len(), circle.len()), (1, 1));
    assert_eq!(pocket[0].sources, [0]);
    assert!(area(pocket[0]).abs() < 300.0, "{}", area(pocket[0]));
    // It merges as itself, without the rest of the rectangle.
    let merged = crate::FaceMerger::new(&s).merge(&[pocket[0], circle[0]]);
    let want = area(pocket[0]).abs() + area(circle[0]).abs();
    let got = signed_area(&merged.to_bezpath()).abs();
    assert!((got - want).abs() < 0.1, "{got} vs {want}");
}

#[test]
fn curves_touching_between_their_anchors_and_corners_on_an_edge_close_a_pocket() {
    // A wedge whose tip stands on the bar under it, and a disk on that bar, each with a post that
    // closes the pocket at its right. The bar's closing edge, which no element of its path draws,
    // and its first one take the contact.
    let posts = [rect(60.0, -40.0, 70.0, 10.0, 2), rect(30.0, -20.0, 70.0, 10.0, 2)];
    let corners = [(-100.0, 0.0), (-100.0, 50.0), (100.0, 50.0), (100.0, 0.0)];
    for first in [0, 3] {
        let mut corners = corners;
        corners.rotate_left(first);
        let bar = Shape::new(PathData::single(poly(&corners, true)), FillRule::NonZero, 0);
        for apart in [0.0, 2e-6, 1.2e-5] {
            let wedge = Shape::new(PathData::single(poly(&[(3.0, -apart), (80.0, -30.0), (-40.0, -60.0)], true)), FillRule::NonZero, 1);
            let mut disk = circle(0.0, 0.0, 40.0, 1);
            disk.path.transform(kurbo::Affine::translate((3.0, -40.0 - apart)) * kurbo::Affine::rotate(0.4));
            // The disk turned by 0.4 is lowest between two anchors.
            let low = disk.path.to_bezpath().segments().map(|s| s.bounding_box().y1).fold(f64::MIN, f64::max);
            disk.path.transform(kurbo::Affine::translate((0.0, -apart - low)));
            for (art, post, inside) in [(wedge, &posts[0], (50.0, -5.0)), (disk, &posts[1], (25.0, -3.0))] {
                let s = [bar.clone(), art, post.clone()];
                for gap in [0.0, 12.0] {
                    let (built, report) = shape_builder_with_gap_report(&s, false, gap);
                    assert!(!report.is_limited());
                    let hit = at(&built.regions, inside.0, inside.1);
                    assert_eq!(hit.len(), 1, "bar from corner {first}, {apart} apart, gap {gap}");
                    assert!(hit[0].sources.is_empty());
                }
            }
        }
    }
}

#[test]
fn gap_detection_bridges_the_shortest_gaps_a_shared_anchor_leaves() {
    // The wedge's tip is over the bar: too far for one anchor, or as far as one still reaches.
    for (over, joined) in [(2e-5, false), (2e-4, false), (1.55e-5, true)] {
        let bar = rect(-100.0, 0.0, 100.0, 50.0, 0);
        let wedge = Shape::new(PathData::single(poly(&[(3.0, -over), (80.0, -30.0), (-40.0, -60.0)], true)), FillRule::NonZero, 1);
        let s = [bar, wedge, rect(60.0, -40.0, 70.0, 10.0, 2)];
        assert_eq!(at(&shape_builder(&s, false).regions, 50.0, -5.0).len(), usize::from(joined), "{over}");
        assert_eq!(at(&shape_builder_with_gap(&s, false, 0.05).regions, 50.0, -5.0).len(), 1, "{over}");
    }
}

#[test]
fn gap_detection_bridges_loose_ends_the_map_would_join() {
    // A square open by less and by more than the 1.6e-5 within which the map gives outlines one
    // anchor, drawn as one path and as two.
    for side in [1.0, 100.0] {
        for apart in [1.1e-6, 5e-6, 1.3e-5, 1.55e-5, 2e-5] {
            let (from, to) = ((apart, 0.0), (0.0, 0.0));
            let one = vec![open(&[from, (side, 0.0), (side, side), (0.0, side), to], 0)];
            let two = vec![open(&[from, (side, 0.0), (side, side)], 0), open(&[(side, side), (0.0, side), to], 1)];
            for s in [one, two] {
                let bridge = [Point::new(from.0, from.1), Point::new(to.0, to.1)];
                let (faces, _, gaps) = live_paint_with_gaps(&s, 0.01);
                assert_eq!(gaps, [bridge], "side {side}, {apart} apart");
                assert_eq!(faces.len(), 1, "side {side}, {apart} apart: {faces:?}");
                assert!((area(&faces[0]).abs() - side * side).abs() < 1e-3 * side, "{}", area(&faces[0]));
                assert_eq!(try_find_gaps(&s, 1.1 * apart), Ok(vec![bridge]), "side {side}, {apart} apart");
            }
        }
        // Ends 0.000001 apart or less are one point.
        let shut = open(&[(9e-7, 0.0), (side, 0.0), (side, side), (0.0, side), (0.0, 0.0)], 0);
        assert_eq!(find_gaps(&[shut], 0.005), Vec::<[Point; 2]>::new());
    }
}

/// Four petals round the center of a circle, each with a round end of radius `r` that touches the
/// circle from inside. Their outlines are closed, or open with both ends at the center.
fn petals_in_circle(radius: f64, r: f64, closed: bool) -> Vec<kurbo::BezPath> {
    use kurbo::{Affine, BezPath};
    let c = (radius - r) / std::f64::consts::SQRT_2;
    let (side, k) = (c - r, r * 0.552_284_749_8);
    let mut petal = BezPath::new();
    petal.move_to((0.0, 0.0));
    petal.curve_to((-25.0, -25.0), (-side, 145.0 - c), (-side, 5.0 - c));
    petal.line_to((-side, -c));
    petal.curve_to((-side, -c - k), (k - c, -c - r), (-c, -c - r));
    petal.curve_to((-c - k, -c - r), (-c - r, -c - k), (-c - r, -c));
    petal.curve_to((-c - r, k - c), (-c - k, r - c), (-c, r - c));
    petal.line_to((5.0 - c, r - c));
    petal.curve_to((145.0 - c, r - c), (-25.0, -25.0), (0.0, 0.0));
    if closed {
        petal.close_path();
    }
    (0..4).map(|i| Affine::rotate(f64::from(i) * std::f64::consts::FRAC_PI_2) * petal.clone()).collect()
}

/// Merging the areas between a circle and the petals that touch it leaves an outline that runs along
/// every petal. The gap search passes over the curves that lie on each other within its budget.
#[test]
fn art_merged_round_petals_that_touch_a_circle_leaves_the_gap_search_its_budget() {
    let shape = |path: &kurbo::BezPath, key| Shape::new(PathData::from_bezpath(path), FillRule::NonZero, key);
    let mut drawn = vec![circle(0.0, 0.0, 583.75, 0)];
    drawn.extend(petals_in_circle(583.75, 208.7235, true).iter().zip(1..).map(|(p, key)| shape(p, key)));
    let regions = shape_builder(&drawn, false).regions;
    let between: Vec<&Region> =
        [(300.0, 0.0), (0.0, 300.0), (-300.0, 0.0), (0.0, -300.0)].into_iter().flat_map(|(x, y)| at(&regions, x, y)).collect();
    assert_eq!(between.len(), 4);
    let merged = crate::FaceMerger::new(&drawn).merge(&between);
    let petals: kurbo::BezPath = petals_in_circle(583.75, 208.7235, true).into_iter().flatten().collect();
    let mut s = vec![shape(&petals, 0), Shape::new(merged, FillRule::NonZero, 1)];
    s.extend(petals_in_circle(583.75, 208.7235, false).iter().zip(2..).map(|(p, key)| shape(p, key)));
    for gap in [0.01, 1.0, 3.0, 12.0] {
        let (gaps, [closed, _]) = gap_search_work(&s, gap);
        assert!(gaps.is_ok() && closed <= 400_000, "gap {gap}: {closed}");
    }
}

/// Two curves 0.014 pt apart that run at a slant: their upright boxes overlap until they are as small
/// as the space between the curves.
#[test]
fn curves_side_by_side_at_a_slant_cost_the_gap_search_little() {
    let blade = |side: f64, key| {
        let mut path = kurbo::BezPath::new();
        path.move_to((side, -side));
        path.curve_to((side + 30.0, 40.0 - side), (side + 60.0, 50.0 - side), (side + 100.0, 100.0 - side));
        path.line_to((side * 1e4 + 100.0, 100.0 - side * 1e4));
        path.line_to((side * 1e4, -side * 1e4));
        path.close_path();
        Shape::new(PathData::from_bezpath(&path), FillRule::NonZero, key)
    };
    let (gaps, [closed, _]) = gap_search_work(&[blade(0.005, 0), blade(-0.005, 1)], 1.0);
    assert_eq!(gaps.map(|g| g.len()), Ok(1));
    assert!(closed <= 10_000, "{closed}");
}

/// Two curved horns overlap at the top and end in tips 1 pt apart at the bottom, where the way across
/// runs along both horns. A curved claw ends in a tip 1 pt from the side of a circle that it crosses.
#[test]
fn a_gap_at_the_tip_of_a_curve_is_bridged_between_contours_that_touch() {
    let closed = |d: &str, key| Shape::new(PathData::from_bezpath(&kurbo::BezPath::from_svg(d).unwrap()), FillRule::NonZero, key);
    let horns = [closed("M5 -50C-65 -50 -65 50 -0.5 50C-45 40 -45 -40 5 -40Z", 0), closed("M-5 -50C65 -50 65 50.5 0.5 50.5C45 40 45 -40 -5 -40Z", 1)];
    let claw = [circle(0.0, 0.0, 40.0, 0), closed("M-30 0C-70 -20 -10 -60 0 -41C0 -90 -90 -40 -30 10Z", 1)];
    for (name, s, tip, side) in
        [("horns", horns, Point::new(-0.5, 50.0), Point::new(0.5, 50.5)), ("claw", claw, Point::new(0.0, -41.0), Point::new(0.0, -40.0))]
    {
        let gaps = find_gaps(&s, 3.0);
        let joins = |[p, q]: &[Point; 2]| p.distance(tip).min(q.distance(tip)) < 0.01 && p.distance(side).min(q.distance(side)) < 0.01;
        assert!(gaps.len() == 1 && gaps.iter().all(joins), "{name}: {gaps:?}");
    }
}

#[test]
fn nearly_equal_curves_leave_the_gap_search_its_budget() {
    let s = [circle(0.0, 0.0, 40.0, 0), circle(0.0, 0.0, 40.0002, 1), rect(60.0, 0.0, 70.0, 10.0, 2), rect(71.0, 0.0, 80.0, 10.0, 3)];
    let (gaps, [closed, _]) = gap_search_work(&s, 3.0);
    assert_eq!(gaps.map(|g| g.len()), Ok(1), "the gap between the rectangles");
    assert!(closed <= 100_000, "{closed}");
}

#[test]
fn merging_round_a_small_pocket_leaves_it_out() {
    let circles = [circle(100.0, 100.0, 10.0, 1), circle(120.0, 100.0, 10.0, 2), circle(110.0, 100.0 + 300.0_f64.sqrt(), 10.0, 3)];
    let mut s = vec![rect(0.0, 0.0, 600.0, 600.0, 0)];
    s.extend(circles);
    let regions = shape_builder(&s, false).regions;
    let rest = at(&regions, 300.0, 300.0);
    assert_eq!((regions.len(), rest.len()), (5, 1));
    // The pocket is 16 square points in 2,588 points of outline.
    let merged = crate::FaceMerger::new(&s).merge(&rest);
    let left = signed_area(&merged.to_bezpath()).abs() - area(rest[0]).abs();
    assert!(left.abs() < 0.1, "{left}");
}

#[test]
fn a_corner_on_an_edge_inside_a_shape_parts_the_area_there() {
    // An arch whose two tips stand on the bar, in front of a rectangle that covers both.
    let points = [(-5.0, 0.0), (-4.0, -3.0), (4.0, -3.0), (5.0, 0.0), (6.0, -6.0), (-6.0, -6.0)];
    let arch = Shape::new(PathData::single(poly(&points, true)), FillRule::NonZero, 2);
    let s = [rect(-300.0, -300.0, 300.0, 300.0, 0), rect(-100.0, 0.0, 100.0, 50.0, 1), arch];
    let regions = shape_builder(&s, false).regions;
    let (inside, rest) = (at(&regions, 0.0, -1.0), at(&regions, 0.0, -100.0));
    assert_eq!((inside.len(), rest.len(), regions.len()), (1, 1, 4));
    // The area between the tips and the rest of the rectangle merge each as itself.
    let merger = crate::FaceMerger::new(&s);
    for face in [inside, rest] {
        let merged = signed_area(&merger.merge(&face).to_bezpath()).abs();
        assert!((merged - area(face[0]).abs()).abs() < 0.1, "{merged} vs {}", area(face[0]));
    }
}

#[test]
fn a_loop_of_one_curve_touches_as_other_outlines_do() {
    let mut b = BezPath::new();
    b.move_to((0.0, -30.0));
    b.curve_to((40.0, 10.0), (-40.0, 10.0), (0.0, -30.0));
    b.close_path();
    let mut looped = Shape::new(PathData::from_bezpath(&b), FillRule::NonZero, 1);
    let low = b.bounding_box().y1;
    looped.path.transform(kurbo::Affine::translate((0.0, -1e-5 - low)));
    // The rectangle over the bar covers the top of the loop and closes the area at its right.
    let closer = Shape::new(
        PathData::single(poly(&[(-1.0, -28.0), (30.0, -28.0), (30.0, 5.0), (25.0, 5.0), (25.0, -25.0), (-1.0, -25.0)], true)),
        FillRule::NonZero,
        2,
    );
    let regions = shape_builder(&[rect(-100.0, 0.0, 100.0, 50.0, 0), looped, closer], false).regions;
    let pocket = at(&regions, 20.0, -1.0);
    assert_eq!(pocket.len(), 1);
    assert!(pocket[0].sources.is_empty());
}

#[test]
fn joining_touches_keeps_every_contact() {
    use super::touch::join_touches;
    let wedge = |x: f64, y: f64| {
        let mut b = BezPath::new();
        b.move_to((x, y));
        b.line_to((x + 5.0, y - 30.0));
        b.line_to((x - 5.0, y - 30.0));
        b.close_path();
        b
    };
    let anchor = |b: &BezPath, p: Point| b.segments().any(|s| s.start() == p);
    // Three tips in a row, the one in the middle last: all go to one point.
    let mut tips = [wedge(0.0, 0.0), wedge(2.4e-5, 0.0), wedge(1.2e-5, 0.0)];
    assert!(join_touches(tips.iter_mut(), 1e-6));
    let to = tips[0].segments().next().unwrap().start();
    assert!(tips.iter().all(|t| anchor(t, to)), "{tips:?}");
    // One tip stands on the bar and one dips into it: the bar goes to both.
    let bar = rect(-100.0, 0.0, 100.0, 50.0, 0).path.to_bezpath();
    let mut s = [bar.clone(), wedge(50.0, 0.0), wedge(70.0, 1.2e-5)];
    assert!(join_touches(s.iter_mut(), 1e-6));
    assert!(anchor(&s[0], Point::new(50.0, 0.0)) && anchor(&s[0], Point::new(70.0, 1.2e-5)), "{:?}", s[0]);
    // So it does where a segment too short to touch anything else ends on it.
    let mut short = BezPath::new();
    short.move_to((50.0, 0.0));
    short.line_to((50.0, -1e-4));
    let mut s = [bar.clone(), short, wedge(70.0, 1.2e-5)];
    assert!(join_touches(s.iter_mut(), 1e-6));
    assert!(anchor(&s[0], Point::new(50.0, 0.0)), "{:?}", s[0]);
    // The sweep joins the exact one itself.
    assert!(!join_touches([bar, wedge(50.0, 0.0)].iter_mut(), 1e-6));
}

#[test]
fn joining_a_touch_keeps_the_handle_at_the_other_end() {
    use super::touch::join_touches;
    let mut line = BezPath::new();
    line.move_to((-10.0, 0.0));
    line.line_to((0.0, 0.0));
    let (start, handle, end) = (Point::new(1e-5, 0.0), Point::new(12.0, 0.1), Point::new(20.0, 10.0));
    let mut curve = BezPath::new();
    curve.move_to(start);
    curve.curve_to(Point::new(5.0, 10.0), handle, end);

    assert!(join_touches([&mut line, &mut curve], 1e-6));
    let [kurbo::PathEl::MoveTo(moved), kurbo::PathEl::CurveTo(_, kept, fixed)] = curve.elements() else { panic!("{curve:?}") };
    assert_ne!(*moved, start);
    assert_eq!(*fixed, end);
    assert_eq!([kept.x.to_bits(), kept.y.to_bits()], [handle.x.to_bits(), handle.y.to_bits()]);
}

#[test]
fn joining_two_outlines_moves_no_anchor_past_the_tolerance() {
    use super::touch::join_touches;
    // The tip is 1.527e-5 from the slanted edge, and the edge's end as far along from there: the
    // two anchors are 2.16e-5 apart.
    let (tip, end) = (Point::ZERO, Point::new(2.16e-5, 0.0));
    let outline = |points: &[Point]| {
        let mut b = BezPath::new();
        b.move_to(points[0]);
        points[1..].iter().for_each(|&p| b.line_to(p));
        b.close_path();
        b
    };
    let wedge = outline(&[tip, Point::new(5.0, -30.0), Point::new(-5.0, -30.0)]);
    let mut s = [wedge.clone(), outline(&[end, Point::new(-30.0, 30.0), Point::new(30.0, 30.0)])];
    assert!(join_touches(s.iter_mut(), 1e-6));
    let anchor = |b: &BezPath, p: Point| b.segments().any(|s| s.start() == p);
    assert!(anchor(&s[1], end), "the end of the edge stays: {:?}", s[1]);
    assert!(anchor(&s[0], tip) && anchor(&s[1], tip), "the edge has an anchor at the tip: {s:?}");
    // The tip stands in a notch, beside both of its edges and more than the tolerance from its
    // corner. Cutting both edges there would leave a piece of outline that runs to the corner and
    // back. In the second notch the places beside the tip are 2.05e-5 along the edges from the
    // corner, in the third 1.53e-5 along one and 1.85e-5 along the other.
    for (down, right, left) in [(2.16e-5, 30.0, 30.0), (2.5e-5, 21.0, 21.0), (2.16e-5, 30.0, 18.0)] {
        let (corner, up) = (Point::new(0.0, down), down - 30.0);
        let notch = [corner, Point::new(right, up), Point::new(30.0, 30.0), Point::new(-30.0, 30.0), Point::new(-left, up)];
        let mut s = [wedge.clone(), outline(&notch)];
        assert!(join_touches(s.iter_mut(), 1e-6));
        assert!(anchor(&s[0], tip) && anchor(&s[1], tip) && !anchor(&s[1], corner), "{s:?}");
        assert_eq!(s[1].segments().count(), notch.len());
    }
}

#[test]
fn far_out_outlines_touch_where_the_map_joins_them() {
    use super::index::SHEAR;
    use super::touch::{join_touches, outlines_touch};
    // The curve stays well below its handles, which set the map's tolerance. The corner of the
    // square lies farther out in the sweep's frame than in the document.
    let mut arch = BezPath::new();
    arch.move_to((0.0, 0.0));
    arch.curve_to((0.0, 1e10), (1e9, 1e10), (1e9, 0.0));
    arch.close_path();
    let arch = Shape::new(PathData::from_bezpath(&arch), FillRule::NonZero, 0);
    for (art, apart) in [(arch, 2e-3), (rect(0.0, 0.0, 1e10, 1e10, 0), 2.33e-3)] {
        for (apart, touch) in [(apart, true), (3e-3, false)] {
            let wedge = poly(&[(3.0, -apart), (8.0, -30.0), (-2.0, -30.0)], true);
            let s = [art.clone(), Shape::new(PathData::single(wedge), FillRule::NonZero, 1)];
            let mut paths: Vec<BezPath> = s.iter().map(|s| SHEAR * s.path.to_bezpath()).collect();
            let eps = eps_for(&paths).unwrap();
            assert_eq!((join_touches(&mut paths, eps), outlines_touch(&s)), (touch, touch), "{apart} apart");
        }
    }
}

#[test]
fn outlines_touch_where_leveled_heights_bring_them_together() {
    use super::index::SHEAR;
    use super::touch::{join_touches, outlines_touch};
    // The tip is 1.65e-5 from the bar. The corner of a rectangle far off lies 9e-7 nearer to the
    // bar's height in the sweep's frame, and the tip goes to that height there.
    let tip = Shape::new(PathData::single(poly(&[(3.0, 1.65e-5), (80.0, 30.0), (-40.0, 60.0)], true)), FillRule::NonZero, 2);
    let mut s = vec![rect(-300.0, -300.0, 300.0, 300.0, 0), rect(-100.0, -50.0, 100.0, 0.0, 1), tip, rect(60.0, -10.0, 70.0, 40.0, 3)];
    let joined = |s: &[Shape]| {
        let mut paths: Vec<BezPath> = s.iter().map(|s| SHEAR * s.path.to_bezpath()).collect();
        let eps = eps_for(&paths).unwrap();
        snap_horizontals(&mut paths.iter_mut().collect::<Vec<_>>(), eps);
        join_touches(&mut paths, eps)
    };
    assert_eq!((joined(&s), outlines_touch(&s)), (false, false));
    s.push(rect(1000.0, 3.0 / 32.0 + 1.56e-5 - 1000.0 / 32.0, 1001.0, 10.0, 4));
    assert_eq!((joined(&s), outlines_touch(&s)), (true, true));
    // The pocket the tip closes merges as itself.
    let regions = shape_builder(&s, false).regions;
    let pocket = at(&regions, 50.0, 5.0);
    assert_eq!(pocket.len(), 1);
    let merged = signed_area(&crate::FaceMerger::new(&s).merge(&pocket).to_bezpath()).abs();
    let want = area(pocket[0]).abs();
    assert!(want < 1000.0 && (merged - want).abs() < 0.1, "{merged} vs {want}");
}

#[test]
fn the_gap_search_leaves_the_map_only_contacts_it_joins() {
    use super::index::SHEAR;
    use super::touch::{gap_contact, touch_tolerance};
    // The sweep's frame lengthens a distance, and leveling heights there adds up to a step.
    for degrees in 0..360 {
        let apart = kurbo::Vec2::from_angle(f64::from(degrees).to_radians()) * gap_contact(1.0);
        let there = (SHEAR * apart.to_point()).to_vec2();
        for step in [-1.0, 1.0] {
            let far = (there + kurbo::Vec2::new(0.0, step)).hypot();
            assert!(far <= touch_tolerance(1.0), "{far} at {degrees} degrees");
        }
    }
}

#[test]
fn straight_curves_along_each_other_cost_the_touch_search_little() {
    use super::touch::{Reach, contacts};
    let straight = |p: Point, q: Point| PathSeg::Cubic(CubicBez::new(p, p.lerp(q, 1.0 / 3.0), p.lerp(q, 2.0 / 3.0), q));
    let whole = straight(Point::ZERO, Point::new(100.0, 37.0));
    let part = straight(Point::new(10.0, 3.7), Point::new(90.0, 33.3));
    let search = |a: PathSeg, b: PathSeg| {
        let mut left = 1 << 20;
        let found = contacts(&[a, b], Reach { smooth: (-4e-6, 1.6e-5), corner: (1e-8, 1.6e-5) }, &mut left).unwrap();
        (found.iter().map(|c| c.held).collect::<Vec<_>>(), (1 << 20) - left)
    };
    let (held, work) = search(whole, part);
    assert_eq!(held, [true, true], "the ends of the short one");
    assert!(work <= 100, "{work}");
    // So does one beside a curve that touches it in the middle.
    let beside = |x: f64, off: f64| Point::new(x, x * 0.41 + off);
    let bow = PathSeg::Cubic(CubicBez::new(beside(20.0, 8.0), beside(40.0, -8.0 / 3.0), beside(60.0, -8.0 / 3.0), beside(80.0, 8.0)));
    let (held, work) = search(straight(Point::ZERO, Point::new(100.0, 41.0)), bow);
    assert_eq!(held, [false], "the place in the middle");
    assert!(work <= 400, "{work}");
}

#[test]
fn shared_anchors_leave_the_sweep_its_budget() {
    use super::touch::join_within;
    use crate::budget::sweep_fits_within;
    // The tip dips into the bar, which gets an anchor there: one more segment.
    let mut tip = BezPath::new();
    tip.move_to((70.0, 1.2e-5));
    tip.line_to((75.0, -30.0));
    tip.line_to((65.0, -30.0));
    tip.close_path();
    let inputs = [(rect(-100.0, 0.0, 100.0, 50.0, 0).path.to_bezpath(), 0), (tip, 1)];
    let pairs = (0..100).find(|&cap| sweep_fits_within(inputs.iter().map(|p| &p.0), cap)).unwrap();
    let mut over = inputs.clone();
    join_within(&mut over, 1e-6, pairs);
    assert_eq!(over, inputs, "the joined paths hold more than {pairs} pairs");
    let mut within = inputs.clone();
    join_within(&mut within, 1e-6, 100);
    assert_eq!(within[0].0.segments().count(), inputs[0].0.segments().count() + 1, "{:?}", within[0]);
}

#[test]
fn a_short_segment_that_ends_on_an_anchor_is_found_in_either_order() {
    use super::touch::{Reach, contacts};
    let long = PathSeg::Line(kurbo::Line::new((0.0, 0.0), (10.0, 0.0)));
    let short = PathSeg::Line(kurbo::Line::new((0.0, 1e-4), (0.0, 5e-9)));
    let reach = Reach { smooth: (-4e-6, 1.6e-5), corner: (1e-8, 1.6e-5) };
    for segs in [[long, short], [short, long]] {
        let found = contacts(&segs, reach, &mut 1000).unwrap();
        assert_eq!(found.iter().map(|c| c.held).collect::<Vec<_>>(), [true], "{segs:?}");
    }
}

#[test]
fn touching_outlines_elsewhere_leave_a_merge_over_a_sliver_in_one_piece() {
    // Two outlines whose 0.009 wide arms lie on each other between their squares. Both have that
    // part twice, and the slivers of the second one touch neither of the merged faces.
    let lower = [(0.0, 0.0), (10.0, 0.0), (10.0, 9.991), (1000.0, 9.991), (1000.0, 10.0), (0.0, 10.0)];
    let upper = [(0.0, 9.991), (1000.0, 9.991), (1000.0, 10.0), (10.0, 10.0), (10.0, 20.0), (0.0, 20.0)];
    let outline = |p: &[(f64, f64)], key| Shape::new(PathData::single(poly(p, true)), FillRule::NonZero, key);
    let twice = |p: &[(f64, f64)], key| {
        let lower_down = p.iter().map(|&(x, y)| (x, y + 100.0)).collect::<Vec<_>>();
        Shape::new(PathData::new(vec![poly(p, true), poly(&lower_down, true)]), FillRule::NonZero, key)
    };
    let mut s = vec![twice(&lower, 0), twice(&upper, 1)];
    let merged = |s: &[Shape]| {
        let regions = shape_builder(s, false).regions;
        let faces = [at(&regions, 5.0, 5.0), at(&regions, 5.0, 15.0)].concat();
        assert_eq!(faces.len(), 2);
        crate::FaceMerger::new(s).merge(&faces).subpaths.len()
    };
    assert_eq!(merged(&s), 1);
    // A tip on a bar far from them.
    s.push(rect(0.0, 500.0, 100.0, 550.0, 2));
    s.push(outline(&[(50.0, 499.99999), (60.0, 450.0), (40.0, 450.0)], 3));
    assert!(outlines_touch(&s));
    assert_eq!(merged(&s), 1);
}

#[test]
fn curves_that_go_on_from_each_other_cost_the_touch_search_little() {
    use super::touch::{Reach, contacts};
    let circles = |n: u32| {
        let s = (0..n)
            .flat_map(|k| circle(100.0 * f64::from(k % 20), 100.0 * f64::from(k / 20), 40.0, 0).path.to_bezpath().segments().collect::<Vec<_>>());
        s.collect::<Vec<PathSeg>>()
    };
    let segs = circles(400);
    let mut left = 1 << 24;
    let found = contacts(&segs, Reach { smooth: (-4e-6, 1.6e-5), corner: (1e-8, 1.6e-5) }, &mut left).unwrap();
    assert!(found.is_empty());
    let each = ((1 << 24) - left) / segs.len();
    assert!(each <= 128, "{each} for each segment");
}

#[test]
fn contacts_are_single_points_within_reach() {
    use super::touch::{Reach, contacts};
    const TOUCH_WORK: usize = 1 << 20;
    let reach = Reach { smooth: (-4e-6, 1.6e-5), corner: (1e-8, 1.6e-5) };
    let find = |s: &[Shape], mut left: usize| {
        let segs: Vec<PathSeg> = s.iter().flat_map(|s| s.path.to_bezpath().segments().collect::<Vec<_>>()).collect();
        contacts(&segs, reach, &mut left).map(|c| (c.len(), TOUCH_WORK - left))
    };
    let turned = |x: f64, r: f64| {
        let mut c = circle(0.0, 0.0, r, 0);
        c.path.transform(kurbo::Affine::translate((x, 0.0)) * kurbo::Affine::rotate(0.4));
        c
    };
    // A circle and its mirror image, their outermost points `gap` apart.
    let widest = turned(0.0, 40.0).path.to_bezpath().bounding_box().x1;
    let beside = |gap: f64| {
        let mut mirrored = turned(0.0, 40.0);
        mirrored.path.transform(kurbo::Affine::translate((2.0 * widest + gap, 0.0)) * kurbo::Affine::FLIP_X);
        [turned(0.0, 40.0), mirrored]
    };
    assert_eq!(find(&beside(1e-5), TOUCH_WORK).map(|f| f.0), Ok(1));
    assert_eq!(find(&beside(1e-4), TOUCH_WORK).map(|f| f.0), Ok(0), "too far apart");
    assert_eq!(find(&beside(-1e-3), TOUCH_WORK).map(|f| f.0), Ok(0), "they cross");
    // A shallow wave whose trough touches a line has a crest beside it too, which lies apart.
    let mut wave = BezPath::new();
    wave.move_to((0.0, -1.867));
    wave.curve_to((33.333, 4.667), (66.667, -2.217), (100.0, 0.817));
    let low = wave.segments().next().unwrap().subsegment(0.5..1.0).bounding_box().y0;
    let over = |gap: f64| {
        let mut w = Shape::new(PathData::from_bezpath(&wave), FillRule::NonZero, 0);
        w.path.transform(kurbo::Affine::translate((0.0, gap - low)));
        [w, line((-10.0, 0.0), (110.0, 0.0), 1)]
    };
    assert_eq!(find(&over(1e-5), TOUCH_WORK).map(|f| f.0), Ok(1));
    assert_eq!(find(&over(1e-3), TOUCH_WORK).map(|f| f.0), Ok(0));
    // Short pieces of large circles touch between their ends.
    let arc = |up: f64| {
        let mut b = BezPath::new();
        b.move_to((-0.5, up * 2.5e-5));
        b.quad_to((0.0, -up * 2.5e-5), (0.5, up * 2.5e-5));
        Shape::new(PathData::from_bezpath(&b), FillRule::NonZero, 0)
    };
    assert_eq!(find(&[arc(1.0), arc(-1.0)], TOUCH_WORK).map(|f| f.0), Ok(1));
    // So do shorter ones 1.4e-5 apart there, whose ends are 1.76e-5 apart.
    let shorter = |up: f64, end: f64, handle: f64| {
        let mut b = BezPath::new();
        b.move_to((-0.135, up * end));
        b.quad_to((0.0, up * handle), (0.135, up * end));
        Shape::new(PathData::from_bezpath(&b), FillRule::NonZero, 0)
    };
    let pair = |end: f64, handle: f64| [shorter(1.0, end, handle), shorter(-1.0, end, handle)];
    assert_eq!(find(&pair(8.8e-6, 5.2e-6), TOUCH_WORK).map(|f| f.0), Ok(1));
    // Ends 1.58e-5 apart are within reach, and the place between them is no contact of its own.
    assert_eq!(find(&pair(7.91125e-6, 6.08875e-6), TOUCH_WORK).map(|f| f.0), Ok(2), "the two ends");
    // Copies of one circle 1e-5 apart all the way round touch nowhere in particular.
    let rings = [turned(0.0, 40.0), turned(0.0, 40.00001)];
    let (_, work) = find(&rings, TOUCH_WORK).unwrap();
    assert!(work < 200_000, "{work}");
    assert_eq!(find(&rings, 100), Err(TooManyPieces));
}

/// A ring of twelve circles that overlap their neighbors, and two circles about its center: one
/// through the inner parts of the twelve, one through the outer.
fn ring_of_circles(scale: f64) -> Vec<Shape> {
    let mut s: Vec<Shape> = (0_u32..12)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::FRAC_PI_6;
            circle(200.0 + 60.0 * scale * a.cos(), 200.0 + 60.0 * scale * a.sin(), 25.0 * scale, u64::from(i))
        })
        .collect();
    s.push(circle(200.0, 200.0, 45.0 * scale, 12));
    s.push(circle(200.0, 200.0, 75.0 * scale, 13));
    s
}

#[test]
fn a_ring_of_overlapping_circles_merges_at_every_gap() {
    let s = ring_of_circles(1.0);
    for gap in [3.0, 6.0, 12.0] {
        let (built, report) = shape_builder_with_gap_report(&s, false, gap);
        assert!(!report.is_limited(), "gap {gap}");
        // Everything within the outer circle of the two.
        let inner: Vec<&Region> = built.regions.iter().filter(|r| r.sources.contains(&13)).collect();
        assert!(inner.len() > 12, "{}", inner.len());
        let merged = crate::FaceMerger::with_gap_report(&s, &report).merge(&inner);
        let [got, want] = [&merged, &s[13].path].map(|p| signed_area(&p.to_bezpath()).abs());
        assert!((got - want).abs() < 1.0, "gap {gap}: {got} vs {want}");
    }
}

#[test]
fn contours_that_cross_cleanly_cost_the_gap_search_little() {
    for (scale, gap) in [(1.0, 0.5), (1.0, 3.0), (1.0, 12.0), (0.5, 12.0)] {
        let (gaps, [closed, _]) = gap_search_work(&ring_of_circles(scale), gap);
        assert!(gaps.is_ok(), "scale {scale}, gap {gap}");
        // Each of the 91 pairs of circles measured whole, 16 pairs of quarters at 512, costs 750,000.
        assert!(closed <= 600_000, "scale {scale}, gap {gap}: {closed}");
    }
}

/// An open path of one curve from `p[0]` to `p[3]`.
fn curve(p: [(f64, f64); 4], key: u64) -> Shape {
    let [a, b, c, d] = p.map(Point::from);
    let mut bp = BezPath::new();
    bp.move_to(a);
    bp.curve_to(b, c, d);
    Shape::new(PathData::from_bezpath(&bp), FillRule::NonZero, key)
}

/// The areas of the pieces of a 20 x 80 rectangle that the open paths `cutters` cut, both turned by
/// `turn`: as Pathfinder Divide, Shape Builder and Live Paint find them, the smaller piece first,
/// in units of the rectangle before it is turned.
fn cut_areas(cutters: &[Shape], turn: Affine) -> [Vec<f64>; 3] {
    let turned = |s: &Shape| Shape::new(s.path.transformed(turn), s.rule, s.key);
    let mut s = vec![turned(&rect(40.0, 10.0, 60.0, 90.0, 0))];
    s.extend(cutters.iter().map(turned));
    let divided = crate::pathfinder(crate::PathfinderOp::Divide, &s);
    let sizes: [Vec<f64>; 3] = [
        divided.iter().map(|p| signed_area(&p.path.to_bezpath())).collect(),
        shape_builder(&s, false).regions.iter().map(area).collect(),
        live_paint(&s).0.iter().map(area).collect(),
    ];
    sizes.map(|v| {
        let mut v: Vec<f64> = v.iter().map(|a| a.abs() / turn.determinant().abs()).collect();
        v.sort_by(f64::total_cmp);
        v
    })
}

fn turn_edge(points: &[Point], ends: [usize; 2], source: usize) -> graph::Edge {
    graph::Edge { segs: vec![Seg::line(points[ends[0]], points[ends[1]])], ends, sources: vec![source], pinned: [kurbo::Vec2::ZERO; 2] }
}

#[test]
fn joining_turns_keeps_input_anchors() {
    let points = [Point::ZERO, Point::new(1.0, 0.0), Point::new(2.0, 1.0)];
    let mut edges = vec![turn_edge(&points, [0, 1], 0), turn_edge(&points, [1, 2], 0)];
    let mut input = BezPath::new();
    input.move_to(points[0]);
    input.line_to(points[1]);
    input.line_to(points[2]);
    map::join_turns(&mut edges, &points, &[(input, 0)], 0.1, 0.1);
    assert_eq!(edges.iter().map(|e| e.ends).collect::<Vec<_>>(), [[0, 1], [1, 2]]);
}

#[test]
fn joining_turns_keeps_a_junction() {
    let points = [Point::ZERO, Point::new(1.0, 0.0), Point::new(2.0, 1.0), Point::new(2.0, -1.0)];
    let ends = [[0, 1], [1, 2], [1, 3]];
    let mut edges = Vec::from(ends.map(|pair| turn_edge(&points, pair, 0)));
    map::join_turns(&mut edges, &points, &[], 0.1, 0.1);
    assert_eq!(edges.iter().map(|e| e.ends).collect::<Vec<_>>(), ends);
}

#[test]
fn joining_turns_keeps_different_sources_apart() {
    let points = [Point::ZERO, Point::new(1.0, 0.0), Point::new(2.0, 1.0)];
    let mut edges = vec![turn_edge(&points, [0, 1], 0), turn_edge(&points, [1, 2], 1)];
    map::join_turns(&mut edges, &points, &[], 0.1, 0.1);
    assert_eq!(edges.iter().map(|e| (e.ends, e.sources.as_slice())).collect::<Vec<_>>(), [([0, 1], &[0][..]), ([1, 2], &[1][..])]);
}

#[test]
fn joining_turns_clears_both_cuts_of_a_level_piece() {
    let points = [Point::ZERO, Point::new(1.0, 0.2), Point::new(2.0, 0.2), Point::new(3.0, 0.4)];
    // Only B-C is nearly level. D-A follows the chain within the copy tolerance.
    let mut edges = vec![turn_edge(&points, [0, 1], 0), turn_edge(&points, [1, 2], 0), turn_edge(&points, [2, 3], 0), turn_edge(&points, [3, 0], 1)];
    map::join_turns(&mut edges, &points, &[], 0.1, 0.1);
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].ends, [3, 0]);
    assert_eq!(edges[0].sources, [0, 1]);
}

#[test]
fn joining_turns_clears_a_cut_that_loses_its_third_edge() {
    // B-D-C is a copy of B-C. B is looked at first, while three edges meet there. C is an anchor.
    let points = [Point::ZERO, Point::new(1.0, 0.0), Point::new(3.0, 0.0), Point::new(2.0, 0.0)];
    let mut edges = Vec::from([[3, 2], [1, 3], [1, 2], [0, 1]].map(|pair| turn_edge(&points, pair, 0)));
    let mut anchor = BezPath::new();
    anchor.move_to(points[2]);
    map::join_turns(&mut edges, &points, &[(anchor, 0)], 0.1, 0.1);
    assert_eq!(edges.len(), 1);
    let mut ends = edges[0].ends;
    ends.sort_unstable();
    assert_eq!(ends, [0, 2]);
}

#[test]
fn joining_turns_keeps_pins_at_the_far_ends() {
    let points = [Point::ZERO, Point::new(1.0, 0.0), Point::new(2.0, 1.0)];
    let pins = points.map(|p| p.to_vec2());
    for a in [[0, 1], [1, 0]] {
        for b in [[1, 2], [2, 1]] {
            let mut edges = vec![turn_edge(&points, a, 0), turn_edge(&points, b, 0)];
            for e in &mut edges {
                e.pinned = e.ends.map(|v| pins[v]);
            }
            map::join_turns(&mut edges, &points, &[], 0.1, 0.1);
            assert_eq!(edges.len(), 1);
            let e = &edges[0];
            assert_eq!(e.ends, [0, 2]);
            assert_eq!(e.pinned, [pins[0], pins[2]]);
            assert_eq!(e.segs.iter().map(|s| (s.c.p0, s.c.p3)).collect::<Vec<_>>(), [(points[0], points[1]), (points[1], points[2])]);
        }
    }
}

#[test]
fn joining_turns_keeps_both_edges_of_a_loop() {
    let points = [Point::ZERO, Point::new(1.0, 0.0)];
    let ends = [[0, 1], [1, 0]];
    let mut edges = Vec::from(ends.map(|pair| turn_edge(&points, pair, 0)));
    edges[1].segs[0] = Seg { c: CubicBez::new(points[1], Point::new(1.0, 1.0), Point::new(0.0, 1.0), points[0]), line: false };
    map::join_turns(&mut edges, &points, &[], 0.1, 0.1);
    assert_eq!(edges.iter().map(|e| e.ends).collect::<Vec<_>>(), ends);
}

#[test]
fn follows_checks_an_extreme_between_samples() {
    // The cubic reaches x = 400/9 at t = 1/3.
    let cubic = [Seg { c: CubicBez::new(Point::ZERO, Point::new(100.0, 0.0), Point::ZERO, Point::ZERO), line: false }];
    let line_to = |x| [Seg::line(Point::ZERO, Point::new(x, 0.0))];
    assert!(!map::follows(&cubic, &line_to(44.0), 0.1));
    assert!(map::follows(&cubic, &line_to(45.0), 0.1));
}

#[test]
fn an_open_curve_that_turns_around_inside_a_shape_cuts_it() {
    let curves = [
        [(10.0, 90.0), (90.0, 10.0), (50.0, 40.0), (30.0, 45.0)],
        [(12.0, 88.0), (92.0, 10.0), (50.0, 41.0), (30.0, 46.0)],
        [(10.0, 90.0), (90.0, 10.0), (50.0, 40.0), (30.0, 50.0)],
        [(0.0, 80.0), (80.0, 0.0), (40.0, 30.0), (20.0, 40.0)],
        [(10.0, 90.0), (90.0, 10.0), (50.0, 40.0), (20.0, 35.5)],
        [(10.0, 90.0), (90.0, 10.0), (50.0, 40.0), (30.0, 46.0)],
    ];
    let inputs = [rect(40.0, 10.0, 60.0, 90.0, 0), curve(curves[0], 1)];
    let divided = crate::pathfinder_with(crate::PathfinderOp::Divide, &inputs, 1e-5);
    assert_eq!(divided.len(), 2);
    let total_area: f64 = divided.iter().map(|p| signed_area(&p.path.to_bezpath()).abs()).sum();
    assert!((total_area - 1600.0).abs() < 0.1, "{total_area}");

    let turns = [
        Affine::IDENTITY,
        Affine::FLIP_X,
        Affine::FLIP_Y,
        Affine::rotate(0.5),
        Affine::rotate(std::f64::consts::FRAC_PI_2),
        Affine::scale(0.05),
        Affine::scale(40.0),
    ];
    for c in curves {
        let there = curve(c, 1);
        let back = curve([c[3], c[2], c[1], c[0]], 1);
        // The same course drawn with short straight segments.
        let steps = there.path.to_bezpath().segments().next().unwrap();
        let points: Vec<(f64, f64)> = (0..=400).map(|k| steps.eval(f64::from(k) / 400.0)).map(|p| (p.x, p.y)).collect();
        let [flat, ..] = cut_areas(&[open(&points, 1)], Affine::IDENTITY);
        assert_eq!(flat.len(), 2, "{c:?}: {flat:?}");
        for turn in turns {
            for cutters in [vec![there.clone()], vec![back.clone()], vec![there.clone(), back.clone()]] {
                for areas in cut_areas(&cutters, turn) {
                    assert_eq!(areas.len(), 2, "{c:?} {turn:?}: {areas:?}");
                    assert!((areas[0] + areas[1] - 1600.0).abs() < 0.1, "{c:?} {turn:?}: {areas:?}");
                    // Results at a twentieth of the size are refit more coarsely for their size.
                    assert!((areas[0] - flat[0]).abs() < 4.0, "{c:?} {turn:?}: {areas:?} vs {flat:?}");
                }
            }
        }
    }
}

#[test]
fn an_open_path_that_turns_and_meets_nothing_keeps_its_loop() {
    // An ellipse drawn as an open path that ends where it starts, there twice.
    let mut path = shapes::ellipse(Rect::new(42.0, 20.0, 58.0, 50.0));
    let first = path.subpaths[0].anchors[0];
    path.subpaths[0].closed = false;
    path.subpaths[0].anchors.push(first);
    let loops = [Shape::new(path.clone(), FillRule::NonZero, 1), Shape::new(path, FillRule::NonZero, 2)];
    for areas in cut_areas(&loops, Affine::IDENTITY) {
        assert_eq!(areas.len(), 2, "{areas:?}");
        assert!((areas[0] - std::f64::consts::PI * 8.0 * 15.0).abs() < 0.5, "{areas:?}");
    }
}

#[test]
fn a_nearly_level_curve_that_runs_out_and_back_keeps_its_length() {
    // It ends 1e-4 from its start and rises 2e-6 in the sweep's frame: as short as a stub from end to
    // end, but 30 out at its middle.
    let out = [(0.0, 0.0), (40.0, 0.0), (40.0, 2e-6), (1e-4, 2e-6)].map(|(x, y)| (x, y - x / 32.0));
    // Another path's line that starts where the curve does and runs along it is not its copy.
    let along = line((0.0, 0.0), (100.0, -100.0 / 32.0), 1);
    for other in [line((100.0, -10.0), (100.0, 10.0), 1), along] {
        let (_, edges) = live_paint(&[other, curve(out, 0)]);
        let length: f64 = edges.iter().filter(|e| e.key == 0).map(|e| e.path.length()).sum();
        assert!(length > 50.0, "{length}: {edges:?}");
    }
}

#[test]
fn a_large_ellipse_over_a_rectangle_keeps_its_whole_outline() {
    for (x1, y1, scale) in [(66.7, 30.0, 400.0), (56.9, 36.3, 1000.0)] {
        let scaled = |x0, y0, x1, y1| Rect::new(x0 * scale, y0 * scale, x1 * scale, y1 * scale);
        let s = [
            Shape::new(shapes::rectangle(scaled(20.0, 15.0, 120.0, 130.0)), FillRule::NonZero, 0),
            Shape::new(shapes::ellipse(scaled(5.0, 7.0, x1, y1)), FillRule::NonZero, 1),
        ];
        let mut sources: Vec<_> = live_paint(&s).0.into_iter().map(|f| f.sources).collect();
        sources.sort();
        assert_eq!(sources, [vec![0], vec![0, 1], vec![1]], "Live Paint at {scale}");
        let mut sources: Vec<_> = shape_builder(&s, false).regions.into_iter().map(|r| r.sources).collect();
        sources.sort();
        assert_eq!(sources, [vec![0], vec![0, 1], vec![1]], "Shape Builder at {scale}");
    }
}

/// A quarter of an ellipse 197,440 wide, and points on it with their parameters. An accuracy of 1e-9
/// in the curve's parameter finds some of them about 1e-4 off the curve.
fn long_curve() -> (CubicBez, Vec<(f64, Point)>) {
    let c = shapes::ellipse(Rect::new(16_000.0, 22_400.0, 213_440.0, 96_000.0)).subpaths[0].segment(0);
    let on = (1..100).map(|k| f64::from(k) / 100.0).map(|t| (t, c.eval(t))).collect();
    (c, on)
}

#[test]
fn a_point_on_a_long_curve_is_found_on_it() {
    let (c, on) = long_curve();
    for (t, p) in on {
        for tol in [1e-6, 1.6e-5, 0.1] {
            let near = graph::nearest_for(&PathSeg::Cubic(c), p, tol);
            assert!(near.distance_sq.sqrt() <= tol / 16.0, "{} from the point at {t} for {tol}", near.distance_sq.sqrt());
        }
    }
    // A curve of no length has its one point nearest.
    let dot = PathSeg::Cubic(CubicBez::new((3.0, 4.0), (3.0, 4.0), (3.0, 4.0), (3.0, 4.0)));
    assert_eq!(graph::nearest_for(&dot, Point::ZERO, 1e-6).distance_sq, 25.0);
}

#[test]
fn a_quadratic_curve_is_measured_to_its_nearest_point() {
    let q = PathSeg::Quad(kurbo::QuadBez::new((0.0, 0.0), (10.0, 20.0), (20.0, 0.0)));
    // Its top is at (10, 10).
    let distance = |y: f64| graph::nearest_for(&q, Point::new(10.0, y), 1e-6).distance_sq.sqrt();
    assert!(distance(10.0 + 5e-7) <= 1e-6, "{}", distance(10.0 + 5e-7));
    assert!(distance(10.0 + 2e-6) > 1e-6, "{}", distance(10.0 + 2e-6));
}

#[test]
fn a_part_of_a_long_curve_follows_it() {
    let (c, on) = long_curve();
    for (t, _) in on {
        let part = Seg { c: c.subsegment(0.0..t), line: false };
        assert!(map::follows(&[part], &[Seg { c, line: false }], 1.6e-5), "the part up to {t}");
    }
}

#[test]
fn a_part_of_a_long_curve_lies_along_it() {
    let (c, on) = long_curve();
    for (t, _) in on {
        assert!(live_paint::lies_along(PathSeg::Cubic(c.subsegment(0.0..t)), PathSeg::Cubic(c), 1e-6), "the part up to {t}");
    }
}

#[test]
fn a_line_that_ends_on_a_long_curve_leaves_no_gap() {
    let (c, on) = long_curve();
    let long = curve([c.p0, c.p1, c.p2, c.p3].map(|p| (p.x, p.y)), 0);
    for (t, p) in on {
        let ends_on_it = line((p.x, p.y), (p.x + 500.0, p.y - 9000.0), 1);
        assert_eq!(find_gaps(&[long.clone(), ends_on_it], 0.01), Vec::<[Point; 2]>::new(), "the line that ends at {t}");
    }
}

#[test]
fn a_long_curve_passes_its_own_points() {
    let (c, on) = long_curve();
    let long = curve([c.p0, c.p1, c.p2, c.p3].map(|p| (p.x, p.y)), 0);
    for (t, p) in on {
        let (places, _) = contact_work(std::slice::from_ref(&long), p, 0.01).expect("one curve");
        assert!(places >= 1, "the curve passes its own point at {t}");
    }
}

#[test]
fn the_middle_of_a_straight_run_is_halfway_between_its_ends() {
    let cubic = |x: [f64; 4], bulge: f64| {
        let [a, b, c, d] = x;
        Seg { c: CubicBez::new((a, 0.0), (b, bulge), (c, bulge), (d, 0.0)), line: false }
    };
    let middle = |segs: &[Seg]| copy_mid(segs, 1e-3).expect("a run of segments");
    let halfway = |segs: &[Seg], x: f64| {
        let m = middle(segs);
        assert!((m.x - x).abs() < 1e-9, "{m:?} for {x}: {segs:?}");
    };
    // The end handles at any distance, also past the other end.
    for x in [[0.0, 0.0, 100.0, 100.0], [0.0, 50.0, 100.0, 100.0], [0.0, 0.0, 50.0, 100.0], [0.0, 120.0, 60.0, 100.0]] {
        for bulge in [0.0, 5e-4] {
            let s = cubic(x, bulge);
            halfway(&[s], 50.0);
            halfway(&[s.reversed()], 50.0);
        }
    }
    let line = |a: f64, b: f64| Seg::line((a, 0.0).into(), (b, 0.0).into());
    halfway(&[line(0.0, 10.0), line(10.0, 30.0), line(30.0, 100.0)], 50.0);
    // Half of the parameter: on a curve, on a run that comes back, and on one that ends where it starts.
    let curved = cubic([0.0, 50.0, 100.0, 100.0], 1.0);
    assert_eq!(middle(&[curved]), curved.c.eval(0.5));
    let back = cubic([0.0, 90.0, 90.0, 10.0], 0.0);
    assert_eq!(middle(&[back]), back.c.eval(0.5));
    let closed = cubic([0.0, 90.0, 90.0, 0.0], 0.0);
    assert_eq!(middle(&[closed]), closed.c.eval(0.5));
    assert_eq!(copy_mid(&[], 1e-3), None);
}

/// Three lines around one face of area 3200, and the point at `t` along the first.
fn triangle_of_lines() -> ([Shape; 3], impl Fn(f64) -> (f64, f64)) {
    let lines = [line((5.0, 0.0), (55.0, 100.0), 0), line((95.0, 0.0), (45.0, 100.0), 1), line((0.0, 10.0), (100.0, 10.0), 2)];
    (lines, |t| (5.0 + 50.0 * t, 100.0 * t))
}

/// How far the two handles of a straight cubic reach along it, as parts of its length.
const HANDLES: &[(f64, f64)] =
    &[(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.9, 0.0), (0.0, 0.9), (1.0 / 3.0, 1.0 / 3.0), (0.6, 0.6), (0.1, 0.2), (1.2, 0.5), (0.5, 1.2)];

#[test]
fn a_straight_cubic_over_a_line_keeps_the_face_beside_it() {
    let (lines, on) = triangle_of_lines();
    let map = |over: Shape| live_paint(&[lines.as_slice(), &[over]].concat());
    // Over the end, all and the start of the line, a part of it, and past both of its ends.
    for (a, b) in [(0.5, 1.0), (0.0, 1.0), (0.0, 0.5), (0.2, 0.7), (-0.2, 1.2)] {
        let (_, want) = map(line(on(a), on(b), 3));
        for &(out, back) in HANDLES {
            let cubic = [on(a), on(a + out * (b - a)), on(b - back * (b - a)), on(b)];
            let [p, q, r, s] = cubic;
            for points in [cubic, [s, r, q, p]] {
                let (faces, edges) = map(curve(points, 3));
                assert_eq!(faces.len(), 1, "{points:?}");
                assert!((area(&faces[0]) - 3200.0).abs() < 1e-3, "{points:?}: {}", area(&faces[0]));
                assert_eq!(edges.len(), want.len(), "{points:?}");
            }
        }
    }
}

#[test]
fn a_curve_close_to_a_line_keeps_its_own_edge() {
    let (lines, on) = triangle_of_lines();
    let middle = Point::from(on(0.5));
    for &(out, back) in HANDLES {
        // Both handles lie 0.7 off the line, so a thin face opens between the line and the curve.
        let off = |(x, y): (f64, f64)| (x + 0.6, y - 0.3);
        let points = [on(0.0), off(on(out)), off(on(1.0 - back)), on(1.0)];
        let (faces, _) = live_paint(&[lines.as_slice(), &[curve(points, 3)]].concat());
        // Where the curve is as far along as the middle of the line.
        let c = CubicBez::new(points[0], points[1], points[2], points[3]);
        let past = |t: &f64| (c.eval(*t) - middle).dot(kurbo::Vec2::new(1.0, 2.0)) >= 0.0;
        let t = (0..=1000).map(|k| f64::from(k) / 1000.0).find(past).expect("the curve passes the middle of the line");
        let areas = |p: Point| at(&faces, p.x, p.y).into_iter().map(area).collect::<Vec<_>>();
        let (thin, wide) = (areas(c.eval(t).midpoint(middle)), areas(Point::new(50.0, 40.0)));
        assert_eq!((thin.len(), wide.len()), (1, 1), "{points:?}");
        assert!(thin[0] < 50.0, "{points:?}: {thin:?}");
        assert!((thin[0] + wide[0] - 3200.0).abs() < 1e-2, "{points:?}: {thin:?} and {wide:?}");
    }
}

/// The precision decides whether a curve this close to a line is an edge of its own, also when it is
/// finer than what the sweep moves a point by.
#[test]
fn a_curve_closer_to_a_line_than_the_sweep_tolerance_is_measured_with_the_precision() {
    // At half of its parameter the curve is 5.6e-6 off the line, and halfway along it 1.5e-6.
    let shapes = [line((0.0, 0.0), (1.0, 100.0), 0), curve([(0.0, 0.0), (1.5e-5, 0.0), (0.0, 0.0), (1.0, 100.0)], 1)];
    for (precision, edges) in [(2e-6, 2), (DEFAULT_PRECISION, 1)] {
        assert_eq!(adjacency(&shapes, precision).expect("a map").edges.len(), edges, "{precision}");
    }
}

#[test]
fn closed_shapes_that_share_a_straight_cubic_side_keep_their_areas() {
    use crate::BoolOp;
    let left = PathData::single(SubPath::polyline(&[Point::ORIGIN, Point::new(60.0, 100.0), Point::new(-50.0, 70.0)], true));
    let on = |t: f64| Point::new(60.0 * t, 100.0 * t);
    for (a, b) in [(0.0, 1.0), (0.3, 1.0), (0.2, 0.7), (0.0, 0.6)] {
        for &(out, back) in HANDLES {
            let mut bp = BezPath::new();
            bp.move_to(on(a));
            bp.curve_to(on(a + out * (b - a)), on(b - back * (b - a)), on(b));
            bp.line_to((90.0, 20.0));
            bp.close_path();
            let right = PathData::from_bezpath(&bp);
            let label = format!("{a} to {b}, handles {out} and {back}");
            let want = [3900.0 * (b - a), 4600.0];
            let shapes = [Shape::new(left.clone(), FillRule::NonZero, 0), Shape::new(right.clone(), FillRule::NonZero, 1)];
            for found in [live_paint(&shapes).0, shape_builder(&shapes, false).regions, crate::regions(&shapes)] {
                let mut areas: Vec<f64> = found.iter().map(area).collect();
                areas.sort_by(f64::total_cmp);
                assert_eq!(areas.len(), want.len(), "{label}: {areas:?}");
                assert!((areas[0] - want[0]).abs() < 1e-2 && (areas[1] - want[1]).abs() < 1e-2, "{label}: {areas:?}");
            }
            let both = want[0] + want[1];
            for (op, want) in [(BoolOp::Union, both), (BoolOp::Intersect, 0.0), (BoolOp::Difference, want[1]), (BoolOp::Xor, both)] {
                let got = crate::area(&crate::boolean(&left, FillRule::NonZero, &right, FillRule::NonZero, op), FillRule::NonZero);
                assert!((got - want).abs() < 1e-2, "{label}: {op:?} {got}");
            }
        }
    }
}

#[test]
fn holes_touching_at_a_point_stay_holes() {
    // Two small circles inside a big one, touching each other at (30,85): the big circle's face
    // has both as holes, and every face and region is one of the three.
    let circle = |cx: f64, cy: f64, r: f64| Shape::new(shapes::ellipse(Rect::new(cx - r, cy - r, cx + r, cy + r)), FillRule::EvenOdd, 0);
    let closed = [circle(25.0, 85.0, 5.0), circle(30.0, 80.0, 20.0), circle(35.0, 85.0, 5.0)];
    let (big, small) = (400.0 * std::f64::consts::PI, 25.0 * std::f64::consts::PI);
    let (faces, _) = live_paint(&closed);
    let regions = crate::regions(&closed);
    for found in [&faces, &regions] {
        let mut sizes: Vec<(Vec<usize>, f64)> = found.iter().map(|r| (r.sources.clone(), area(r))).collect();
        sizes.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(sizes.iter().map(|s| s.0.clone()).collect::<Vec<_>>(), [vec![0, 1], vec![1], vec![1, 2]], "{sizes:?}");
        for ((_, a), want) in sizes.iter().zip([small, big - 2.0 * small, small]) {
            assert!((a - want).abs() < 0.5, "{a} vs {want}: {sizes:?}");
        }
    }
}
