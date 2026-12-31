use std::f64::consts::PI;

use craft_geom::{Anchor, AnchorKind, FillRule, PathData, SubPath};
use craft_pathops::*;
use kurbo::{ParamCurve, Point, Rect, Shape as _};

const NZ: FillRule = FillRule::NonZero;

fn rect(x: f64, y: f64, w: f64, h: f64) -> PathData {
    PathData::from_bezpath(&Rect::new(x, y, x + w, y + h).to_path(1e-6))
}

fn circle(cx: f64, cy: f64, r: f64) -> PathData {
    PathData::from_bezpath(&kurbo::Circle::new((cx, cy), r).to_path(1e-4))
}

fn ar(p: &PathData) -> f64 {
    area(p, NZ)
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1.0)
}

fn shape(p: PathData, key: u64) -> Shape {
    Shape::new(p, NZ, key)
}

fn has_curves(p: &PathData) -> bool {
    p.anchors().any(|(_, _, a)| a.has_in() || a.has_out())
}

#[test]
fn union_of_rects() {
    let u = boolean(&rect(0.0, 0.0, 10.0, 10.0), NZ, &rect(5.0, 5.0, 10.0, 10.0), NZ, BoolOp::Union);
    assert!(close(ar(&u), 175.0, 1e-9));
    assert_eq!(u.subpaths.len(), 1);
    assert_eq!(u.anchor_count(), 8);
}

#[test]
fn intersect_of_rects() {
    let i = boolean(&rect(0.0, 0.0, 10.0, 10.0), NZ, &rect(5.0, 5.0, 10.0, 10.0), NZ, BoolOp::Intersect);
    assert!(close(ar(&i), 25.0, 1e-9));
    assert_eq!(i.anchor_count(), 4);
}

#[test]
fn difference_of_rects() {
    let d = boolean(&rect(0.0, 0.0, 10.0, 10.0), NZ, &rect(5.0, 5.0, 10.0, 10.0), NZ, BoolOp::Difference);
    assert!(close(ar(&d), 75.0, 1e-9));
    assert_eq!(d.anchor_count(), 6);
}

#[test]
fn xor_of_rects() {
    let x = boolean(&rect(0.0, 0.0, 10.0, 10.0), NZ, &rect(5.0, 5.0, 10.0, 10.0), NZ, BoolOp::Xor);
    assert!(close(ar(&x), 150.0, 1e-9));
}

#[test]
fn disjoint_union_keeps_both() {
    let u = boolean(&rect(0.0, 0.0, 1.0, 1.0), NZ, &rect(5.0, 5.0, 1.0, 1.0), NZ, BoolOp::Union);
    assert_eq!(u.subpaths.len(), 2);
    assert!(close(ar(&u), 2.0, 1e-9));
}

#[test]
fn a_minus_a_is_empty() {
    let c = circle(3.0, 4.0, 7.0);
    assert!(boolean(&c, NZ, &c, NZ, BoolOp::Difference).is_empty());
}

#[test]
fn union_idempotent_rect() {
    let r = rect(1.0, 2.0, 3.0, 4.0);
    let u = boolean(&r, NZ, &r, NZ, BoolOp::Union);
    assert_eq!(u.anchor_count(), 4);
    assert!(close(ar(&u), 12.0, 1e-9));
}

#[test]
fn circle_union_is_curve_preserving_and_compact() {
    let u = boolean(&circle(0.0, 0.0, 10.0), NZ, &circle(10.0, 0.0, 10.0), NZ, BoolOp::Union);
    assert!(has_curves(&u));
    assert!(u.anchor_count() <= 12, "anchors: {}", u.anchor_count());
    // Lens area: 2 r² acos(d/2r) − (d/2)√(4r² − d²)
    let (r, d): (f64, f64) = (10.0, 10.0);
    let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    assert!(close(ar(&u), 2.0 * PI * r * r - lens, 1e-3));
}

#[test]
fn circle_intersect_rect_keeps_curve() {
    let i = boolean(&circle(0.0, 0.0, 10.0), NZ, &rect(0.0, -20.0, 20.0, 40.0), NZ, BoolOp::Intersect);
    assert!(has_curves(&i));
    assert!(close(ar(&i), PI * 50.0, 1e-3));
    assert!(i.anchor_count() <= 5, "anchors: {}", i.anchor_count());
}

#[test]
fn hole_from_difference() {
    let d = boolean(&rect(0.0, 0.0, 10.0, 10.0), NZ, &rect(3.0, 3.0, 4.0, 4.0), NZ, BoolOp::Difference);
    assert_eq!(d.subpaths.len(), 2);
    assert!(close(ar(&d), 84.0, 1e-9));
    // Consistently oriented: works with both fill rules.
    assert!(close(area(&d, FillRule::EvenOdd), 84.0, 1e-9));
}

#[test]
fn fill_rules_differ_for_nested_same_direction() {
    let mut p = rect(0.0, 0.0, 10.0, 10.0);
    p.subpaths.extend(rect(3.0, 3.0, 4.0, 4.0).subpaths);
    assert!(close(area(&p, FillRule::NonZero), 100.0, 1e-9));
    assert!(close(area(&p, FillRule::EvenOdd), 84.0, 1e-9));
    let u = boolean(&p, FillRule::EvenOdd, &rect(20.0, 0.0, 1.0, 1.0), NZ, BoolOp::Union);
    assert!(close(ar(&u), 85.0, 1e-9));
}

#[test]
fn open_paths_are_closed_for_fill() {
    let tri = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(0.0, 10.0)], false));
    assert!(close(ar(&tri), 50.0, 1e-9));
}

#[test]
fn non_finite_input_errors() {
    let bad = PathData::single(SubPath::polyline(&[Point::new(f64::NAN, 0.0), Point::new(1.0, 0.0), Point::new(0.0, 1.0)], true));
    let r = try_boolean(&bad, NZ, &rect(0.0, 0.0, 1.0, 1.0), NZ, BoolOp::Union, DEFAULT_PRECISION);
    assert_eq!(r, Err(PathOpsError::NonFinite));
}

#[test]
fn normalize_figure_eight() {
    let p = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 10.0), Point::new(10.0, 0.0), Point::new(0.0, 10.0)], true));
    let n = normalize(&p, NZ);
    assert_eq!(n.subpaths.len(), 2);
    assert!(close(ar(&n), 50.0, 1e-9));
}

fn stack() -> Vec<Shape> {
    vec![shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(5.0, 5.0, 10.0, 10.0), 2)]
}

#[test]
fn pf_unite_takes_front_key() {
    let r = pathfinder(PathfinderOp::Unite, &stack());
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].key, 2);
    assert!(close(ar(&r[0].path), 175.0, 1e-9));
}

#[test]
fn pf_minus_front_and_back() {
    let r = pathfinder(PathfinderOp::MinusFront, &stack());
    assert_eq!(r[0].key, 1);
    assert!(close(ar(&r[0].path), 75.0, 1e-9));
    let r = pathfinder(PathfinderOp::MinusBack, &stack());
    assert_eq!(r[0].key, 2);
    assert!(close(ar(&r[0].path), 75.0, 1e-9));
}

#[test]
fn pf_intersect_and_exclude_three() {
    let s = vec![shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(5.0, 0.0, 10.0, 10.0), 2), shape(rect(8.0, 0.0, 10.0, 10.0), 3)];
    let i = pathfinder(PathfinderOp::Intersect, &s);
    assert!(close(ar(&i[0].path), 20.0, 1e-9));
    // Odd coverage: [0,5)=1, [5,8)=2, [8,10)=3, [10,15)=2, [15,18)=1 → 5+2+3 = 10 wide.
    let x = pathfinder(PathfinderOp::Exclude, &s);
    assert!(close(ar(&x[0].path), 100.0, 1e-9));
}

#[test]
fn pf_divide_faces() {
    let r = pathfinder(PathfinderOp::Divide, &stack());
    assert_eq!(r.len(), 3);
    let total: f64 = r.iter().map(|s| ar(&s.path)).sum();
    assert!(close(total, 175.0, 1e-9));
    let overlap = r.iter().find(|s| close(ar(&s.path), 25.0, 1e-9)).unwrap();
    assert_eq!(overlap.key, 2);
}

#[test]
fn pf_trim_removes_hidden() {
    let r = pathfinder(PathfinderOp::Trim, &stack());
    assert_eq!(r.len(), 2);
    assert!(close(ar(&r[0].path), 75.0, 1e-9));
    assert!(close(ar(&r[1].path), 100.0, 1e-9));
}

#[test]
fn pf_merge_same_key() {
    let mut s = stack();
    s[1].key = 1;
    let r = pathfinder(PathfinderOp::Merge, &s);
    assert_eq!(r.len(), 1);
    assert!(close(ar(&r[0].path), 175.0, 1e-9));
    let r = pathfinder(PathfinderOp::Merge, &stack());
    assert_eq!(r.len(), 2);
}

#[test]
fn pf_crop() {
    let s = vec![shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(10.0, 0.0, 10.0, 10.0), 2), shape(rect(5.0, 0.0, 10.0, 5.0), 3)];
    let r = pathfinder(PathfinderOp::Crop, &s);
    assert_eq!(r.len(), 2);
    assert!(r.iter().all(|x| close(ar(&x.path), 25.0, 1e-9)));
    assert_eq!(r[0].key, 1);
}

#[test]
fn pf_outline_edges() {
    let r = pathfinder(PathfinderOp::Outline, &stack());
    assert_eq!(r.len(), 4, "{r:?}");
    assert!(r.iter().all(|s| s.path.subpaths.iter().all(|sp| !sp.closed)));
    let len: f64 = r.iter().map(|s| s.path.length()).sum();
    assert!(close(len, 80.0, 1e-9));
}

/// #3870: a circle whose anchors sit on the square's edge it crosses gives the four edges of the
/// arrangement, meeting at those anchors, and no sliver between an anchor and the crossing
/// computed a hair from it.
#[test]
fn pf_outline_has_no_sliver_where_an_anchor_is_the_crossing() {
    let s = vec![shape(rect(0.0, 0.0, 100.0, 100.0), 1), shape(circle(100.0, 100.0, 50.0), 2)];
    let r = pathfinder(PathfinderOp::Outline, &s);
    assert_eq!(r.len(), 4, "{r:?}");
    assert!(r.iter().all(|s| s.path.length() > 1.0), "no sliver: {r:?}");
}

/// The segments of a path that nothing crosses come out of Outline as they are, to the bit.
#[test]
fn pf_outline_keeps_the_segments_it_does_not_cut() {
    let p = Point::new;
    let blob = SubPath::new(
        vec![
            Anchor::with_handles(p(0.1, 0.7), p(5.3, -7.1), p(3.3, 19.1)),
            Anchor::with_handles(p(20.3, 21.7), p(11.9, 21.7), p(27.7, 25.3)),
            Anchor::with_handles(p(41.9, 3.1), p(37.3, 13.9), p(29.7, -11.3)),
        ],
        true,
    );
    let segments = |sp: &SubPath| (0..sp.segment_count()).map(|i| sp.segment(i)).collect::<Vec<_>>();
    let out = pathfinder(PathfinderOp::Outline, &[shape(PathData::single(blob.clone()), 1)]);
    let got: Vec<_> = out.iter().flat_map(|s| &s.path.subpaths).flat_map(segments).collect();
    assert_eq!(got, segments(&blob));
}

#[test]
fn pf_outline_dedups_shared_edges() {
    // Two squares sharing an edge exactly.
    let s = vec![shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(10.0, 0.0, 10.0, 10.0), 2)];
    let r = pathfinder(PathfinderOp::Outline, &s);
    let len: f64 = r.iter().map(|s| s.path.length()).sum();
    assert!(close(len, 70.0, 1e-9), "len {len}");
}

/// Outline follows Precision: two bars whose left edges cross a square's top edge 0.00005 pt apart
/// leave a piece of that length between the crossings at the default precision, and none at 10 pt,
/// where the two crossings are one junction.
#[test]
fn pf_outline_joins_junctions_closer_than_the_precision() {
    let s = vec![shape(rect(0.0, 0.0, 100.0, 100.0), 1), shape(rect(50.0, 90.0, 10.0, 20.0), 2), shape(rect(50.00005, 95.0, 4.99995, 10.0), 3)];
    let shortest = |r: &[Shape]| r.iter().map(|s| s.path.length()).fold(f64::INFINITY, f64::min);
    let length = |r: &[Shape]| r.iter().map(|s| s.path.length()).sum::<f64>();
    let at_default = pathfinder_with(PathfinderOp::Outline, &s, DEFAULT_PRECISION);
    assert_eq!(at_default, pathfinder(PathfinderOp::Outline, &s));
    assert!(shortest(&at_default) < 1e-4, "{at_default:?}");
    let coarse = pathfinder_with(PathfinderOp::Outline, &s, 10.0);
    assert!(shortest(&coarse) > 1e-3, "{coarse:?}");
    assert!(coarse.len() < at_default.len(), "{} pieces at 10 pt, {} at the default", coarse.len(), at_default.len());
    assert!(close(length(&coarse), length(&at_default), 1e-6), "{} against {}", length(&coarse), length(&at_default));
}

/// Outline at a tenth of the size and a tenth of the precision gives the same pieces at a tenth of
/// the length: crossings 0.05 pt apart on a 1,000 pt square at 10 pt, and 0.005 pt apart on a 100 pt
/// square at 1 pt, stay two junctions in both.
#[test]
fn pf_outline_scales_with_the_art_and_the_precision_together() {
    let art = |k: f64| {
        vec![
            shape(rect(0.0, 0.0, 1000.0 * k, 1000.0 * k), 1),
            shape(rect(500.0 * k, 900.0 * k, 100.0 * k, 200.0 * k), 2),
            shape(rect(500.05 * k, 950.0 * k, 49.95 * k, 100.0 * k), 3),
        ]
    };
    let length = |r: &[Shape]| r.iter().map(|s| s.path.length()).sum::<f64>();
    let large = pathfinder_with(PathfinderOp::Outline, &art(1.0), 10.0);
    let small = pathfinder_with(PathfinderOp::Outline, &art(0.1), 1.0);
    assert_eq!(large.len(), small.len(), "{large:?}\n{small:?}");
    assert!(close(length(&large) / 10.0, length(&small), 1e-6), "{} against {}", length(&large), length(&small));
    let pieces = |r: &[Shape], k: f64| {
        let mut l: Vec<f64> = r.iter().map(|s| s.path.length() / k).collect();
        l.sort_by(f64::total_cmp);
        l
    };
    let (a, b) = (pieces(&large, 1.0), pieces(&small, 0.1));
    assert!(a.iter().zip(&b).all(|(x, y)| close(*x, *y, 1e-6)), "{a:?} against {b:?}");
}

/// Two boundaries that are close only at their start, end and middle stay two edges at 10 pt: an
/// ellipse 0.005 pt inside a circle at its rightmost and leftmost points, and 30 pt inside it at
/// the top and bottom. Two copies of one boundary are still one edge at that precision.
#[test]
fn pf_outline_keeps_boundaries_that_differ_between_their_ends_at_coarse_precision() {
    let ellipse = |rx: f64, ry: f64| PathData::from_bezpath(&kurbo::Ellipse::new((100.0, 100.0), (rx, ry), 0.0).to_path(1e-4));
    let s = vec![shape(ellipse(50.0, 50.0), 1), shape(ellipse(49.995, 20.0), 2)];
    let length = |r: &[Shape]| r.iter().map(|s| s.path.length()).sum::<f64>();
    let expected = s[0].path.length() + s[1].path.length();
    for precision in [DEFAULT_PRECISION, 10.0] {
        let r = pathfinder_with(PathfinderOp::Outline, &s, precision);
        assert_eq!(r.len(), 2, "{precision} pt: {r:?}");
        assert!(close(length(&r), expected, 1e-6), "{precision} pt: {} against {expected}", length(&r));
    }
    let copies = vec![shape(ellipse(50.0, 50.0), 1), shape(ellipse(50.0, 50.0), 2)];
    let r = pathfinder_with(PathfinderOp::Outline, &copies, 10.0);
    assert!(close(length(&r), copies[0].path.length(), 1e-6), "{r:?}");
}

#[test]
fn regions_and_region_at() {
    let s = stack();
    let rs = regions(&s);
    assert_eq!(rs.len(), 3);
    let hit = region_at(&s, Point::new(7.0, 7.0)).unwrap();
    assert_eq!(hit.sources, vec![0, 1]);
    assert!(close(ar(&hit.path), 25.0, 1e-9));
    assert!(region_at(&s, Point::new(100.0, 100.0)).is_none());
    let refs: Vec<&Region> = rs.iter().collect();
    assert!(close(ar(&merge_regions(&refs)), 175.0, 1e-9));
}

#[test]
fn regions_split_an_island_inside_a_hole_from_the_frame_around_it() {
    // A frame (0..200 minus 50..150) with an island (80..120) in its hole, as Minus Front leaves
    // a rectangle behind a ring (#3132): the frame and the island are separate faces.
    let mut p = rect(0.0, 0.0, 200.0, 200.0);
    p.subpaths.extend(rect(50.0, 50.0, 100.0, 100.0).subpaths);
    p.subpaths.extend(rect(80.0, 80.0, 40.0, 40.0).subpaths);
    let s = vec![Shape::new(p, FillRule::EvenOdd, 1)];
    let rs = regions(&s);
    let mut filled: Vec<(f64, Rect)> = rs.iter().filter(|r| r.sources == vec![0]).map(|r| (ar(&r.path).abs(), r.path.bounds().unwrap())).collect();
    filled.sort_by(|a, b| b.0.total_cmp(&a.0));
    assert_eq!(filled.len(), 2, "{filled:?}");
    assert!(close(filled[0].0, 30000.0, 1e-9), "{filled:?}");
    assert_eq!(filled[0].1, Rect::new(0.0, 0.0, 200.0, 200.0));
    assert!(close(filled[1].0, 1600.0, 1e-9), "{filled:?}");
    assert_eq!(filled[1].1, Rect::new(80.0, 80.0, 120.0, 120.0));
    let frame = region_at(&s, Point::new(10.0, 10.0)).unwrap();
    assert!(!frame.contains(Point::new(100.0, 100.0)));
}

#[test]
fn offset_circle_grows() {
    let o = offset_path(&circle(0.0, 0.0, 10.0), 3.0, Join::Round, 4.0);
    assert!(close(ar(&o), PI * 169.0, 2e-3), "{}", ar(&o));
    assert!(o.anchor_count() <= 16, "anchors {}", o.anchor_count());
}

#[test]
fn offset_circle_insets() {
    let o = offset_path(&circle(0.0, 0.0, 10.0), -4.0, Join::Round, 4.0);
    assert!(close(ar(&o), PI * 36.0, 2e-3), "{}", ar(&o));
}

#[test]
fn offset_rect_joins() {
    let r = rect(0.0, 0.0, 20.0, 10.0);
    assert!(close(ar(&offset_path(&r, 2.0, Join::Miter, 4.0)), 24.0 * 14.0, 1e-6));
    assert_eq!(offset_path(&r, 2.0, Join::Miter, 4.0).anchor_count(), 4);
    assert!(close(ar(&offset_path(&r, 2.0, Join::Bevel, 4.0)), 24.0 * 14.0 - 4.0 * 2.0, 1e-6));
    assert!(close(ar(&offset_path(&r, 2.0, Join::Round, 4.0)), 200.0 + 2.0 * 2.0 * 30.0 + PI * 4.0, 1e-3));
    assert!(close(ar(&offset_path(&r, -2.0, Join::Miter, 4.0)), 16.0 * 6.0, 1e-6));
    assert!(offset_path(&r, -6.0, Join::Miter, 4.0).is_empty());
}

/// The area of the polygon `corners` that is left when a strip `d` wide along each side and the
/// triangle of a bevel join at each corner are cut from it.
fn area_inset_by_strips(corners: &[Point], d: f64) -> f64 {
    let polygon = |points: &[Point]| PathData::single(SubPath::polyline(points, true));
    let side = |i: usize| (corners[i % corners.len()], corners[(i + 1) % corners.len()]);
    let across = |(a, b): (Point, Point)| {
        let along = (b - a).normalize() * d;
        kurbo::Vec2::new(-along.y, along.x)
    };
    let mut parts = vec![polygon(corners)];
    for i in 0..corners.len() {
        let (this, next) = (side(i), side(i + 1));
        let (n, m, (a, b)) = (across(this), across(next), this);
        parts.push(polygon(&[a + n, b + n, b - n, a - n]));
        parts.push(polygon(&[b, b + n, b + m]));
        parts.push(polygon(&[b, b - n, b - m]));
    }
    let fills: Vec<_> = parts.iter().map(|p| (p, NZ)).collect();
    ar(&boolean_n(&fills, |inside| inside == [0]))
}

/// An "M" whose top notch ends at the height `tip`.
fn letter_m(tip: f64) -> Vec<Point> {
    [
        (0.0, 0.0),
        (50.0, 0.0),
        (100.0, tip),
        (150.0, 0.0),
        (200.0, 0.0),
        (200.0, 200.0),
        (150.0, 200.0),
        (150.0, 130.0),
        (100.0, 190.0),
        (50.0, 130.0),
        (50.0, 200.0),
        (0.0, 200.0),
    ]
    .map(Point::from)
    .to_vec()
}

/// A block with a narrow notch, whose corner is past a miter limit of 4.
fn notched_block() -> Vec<Point> {
    [(0.0, 0.0), (90.0, 0.0), (100.0, 90.0), (110.0, 0.0), (200.0, 0.0), (170.0, 200.0), (30.0, 200.0)].map(Point::from).to_vec()
}

/// vectorcraft#14834: a bevel leaves points at an inward corner that are closer to it than the
/// inset, and the whole shape went when its middle fell there.
#[test]
fn an_inset_with_bevels_at_inward_corners_keeps_what_they_leave() {
    let arms = [(0.0, 0.0), (100.0, 0.0), (100.0, 20.0), (20.0, 20.0), (20.0, 100.0), (0.0, 100.0)].map(Point::from).to_vec();
    let cases = [
        ("M", letter_m(97.0), Join::Bevel, vec![1.0, 4.0, 6.0]),
        ("M", letter_m(90.0), Join::Bevel, vec![11.0, 15.0, 20.0, 23.0]),
        // Past half the width of its arms only the piece at the corner is left.
        ("L", arms, Join::Bevel, vec![5.0, 11.0, 12.0, 13.0]),
        ("notched block", notched_block(), Join::Bevel, vec![12.0, 30.0, 50.0]),
        ("notched block", notched_block(), Join::Miter, vec![12.0, 30.0, 50.0]),
    ];
    for (name, corners, join, insets) in cases {
        let shape = PathData::single(SubPath::polyline(&corners, true));
        for d in insets {
            let (got, want) = (ar(&offset_path(&shape, -d, join, 4.0)), area_inset_by_strips(&corners, d));
            assert!(want > 0.0 && close(got, want, 1e-3), "{name} inset by {d} with {join:?}: {got}, not {want}");
        }
    }
}

/// The same corners in a hole that a growing shape closes in on.
#[test]
fn a_grown_hole_keeps_what_bevels_at_its_corners_leave() {
    let corners = letter_m(90.0);
    let frame = rect(-100.0, -100.0, 400.0, 400.0);
    let mut holed = frame.clone();
    holed.subpaths.push(SubPath::polyline(&corners.iter().rev().copied().collect::<Vec<_>>(), true));
    for d in [11.0, 20.0] {
        let hole = ar(&offset_path(&frame, d, Join::Bevel, 4.0)) - ar(&offset_path(&holed, d, Join::Bevel, 4.0));
        let want = area_inset_by_strips(&corners, d);
        assert!(close(hole, want, 1e-3), "grown by {d}: a hole of {hole}, not {want}");
    }
}

#[test]
fn a_curved_inset_with_bevels_keeps_all_that_rounds_leave() {
    let heart = PathData::from_bezpath(
        &kurbo::BezPath::from_svg("M100,60 C100,0 0,0 0,70 C0,130 70,160 100,200 C130,160 200,130 200,70 C200,0 100,0 100,60 Z").unwrap(),
    );
    for d in [10.0, 20.0, 30.0, 40.0] {
        let round = offset_path(&heart, -d, Join::Round, 4.0);
        let bevel = offset_path(&heart, -d, Join::Bevel, 4.0);
        let lost = ar(&boolean(&round, NZ, &bevel, NZ, BoolOp::Difference));
        assert!(!round.is_empty() && lost < 1e-3 * ar(&round), "inset by {d}: {lost} of {} lost", ar(&round));
    }
}

/// Past the radius the stroker's inner side turns inside out and leaves an island in the middle,
/// which the strokes of the sides do cover.
#[test]
fn an_inset_past_the_radius_leaves_nothing_with_any_join() {
    let sides: Vec<Point> = (0..24).map(|i| Point::ZERO + kurbo::Vec2::from_angle(f64::from(i) * PI / 12.0) * 10.0).collect();
    for shape in [circle(0.0, 0.0, 10.0), PathData::single(SubPath::polyline(&sides, true))] {
        for (join, miter_limit) in [(Join::Round, 4.0), (Join::Bevel, 4.0), (Join::Miter, 1.0)] {
            let left = offset_path(&shape, -15.0, join, miter_limit);
            assert!(left.is_empty(), "{join:?} left {} of {shape:?}", ar(&left));
        }
    }
}

/// The hole inside a line that turns back on itself stays open past the line's butt end.
#[test]
fn a_line_that_ends_inside_its_own_loop_keeps_the_loop_open() {
    let corners = [(50.0, 28.0), (50.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0), (0.0, 0.0), (45.0, 0.0)].map(Point::from);
    let line = PathData::single(SubPath::polyline(&corners, false));
    for join in [Join::Round, Join::Miter, Join::Bevel] {
        let outline = offset_path(&line, 6.0, join, 4.0).to_bezpath();
        assert_ne!(outline.winding(Point::new(50.0, 27.0)), 0, "{join:?} lost the end of the line");
        assert_eq!(outline.winding(Point::new(50.0, 31.0)), 0, "{join:?} filled the loop");
    }
}

#[test]
fn offset_of_an_open_path_whose_ends_meet_is_the_closed_shape_offset() {
    // Issue #3773: an open path whose last anchor sits on its first offsets like the closed shape,
    // not as a ring around its outline.
    let corners = [Point::new(0.0, 0.0), Point::new(20.0, 0.0), Point::new(20.0, 10.0), Point::new(0.0, 10.0), Point::new(0.0, 0.0)];
    let r = PathData::single(SubPath::polyline(&corners, false));
    let grown = offset_path(&r, 2.0, Join::Miter, 4.0);
    assert!(close(ar(&grown), 24.0 * 14.0, 1e-6), "{}", ar(&grown));
    assert_eq!(grown.subpaths.len(), 1);
    assert_eq!(grown.anchor_count(), 4);
    assert!(close(ar(&offset_path(&r, -2.0, Join::Miter, 4.0)), 16.0 * 6.0, 1e-6));
    // A curved outline: the last anchor's in-handle shapes the closing curve.
    let mut sp = circle(0.0, 0.0, 10.0).subpaths.remove(0);
    let first = sp.anchors[0];
    sp.anchors.push(craft_geom::Anchor::with_handles(first.p, first.h_in, first.p));
    sp.anchors[0].h_in = first.p;
    sp.closed = false;
    let o = offset_path(&PathData::single(sp), 3.0, Join::Round, 4.0);
    assert!(close(ar(&o), PI * 169.0, 2e-3), "{}", ar(&o));
    assert_eq!(o.subpaths.len(), 1);
}

#[test]
fn a_negative_offset_outlines_an_open_path_as_a_positive_one_does() {
    // Issue #6427 (A4): an inset of an open path was empty. Open subpaths are outlined with a
    // stroke of width 2|delta| whichever way the offset goes.
    let line = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0)], false));
    for delta in [2.0, -2.0] {
        let o = offset_path(&line, delta, Join::Miter, 4.0);
        assert!(close(ar(&o), 400.0, 1e-6), "delta {delta}: {}", ar(&o));
        assert_eq!(o.subpaths.len(), 1, "delta {delta}");
    }
    // With a closed shape beside it, the shape is inset and the line still outlined.
    let mut both = rect(0.0, 0.0, 20.0, 10.0);
    both.subpaths.push(SubPath::polyline(&[Point::new(100.0, 0.0), Point::new(150.0, 0.0)], false));
    let o = offset_path(&both, -2.0, Join::Miter, 4.0);
    assert!(close(ar(&o), 16.0 * 6.0 + 50.0 * 4.0, 1e-6), "{}", ar(&o));
    assert_eq!(o.subpaths.len(), 2);
}

#[test]
fn outline_stroke_of_line() {
    let l = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(30.0, 40.0)], false));
    let o = outline_stroke(&l, 4.0, Cap::Butt, Join::Miter, 4.0);
    assert!(close(ar(&o), 200.0, 1e-6));
    let o = outline_stroke(&l, 4.0, Cap::Square, Join::Miter, 4.0);
    assert!(close(ar(&o), 216.0, 1e-6));
}

#[test]
fn outline_stroke_of_straight_line_with_round_caps_is_compact() {
    let l = PathData::single(SubPath::polyline(&[Point::new(0.0, 50.0), Point::new(100.0, 50.0)], false));
    let o = outline_stroke(&l, 10.0, Cap::Round, Join::Round, 4.0);
    assert!(close(ar(&o), 100.0 * 10.0 + PI * 5.0 * 5.0, 1e-3), "{}", ar(&o));
    let anchors = o.subpaths.iter().map(|s| s.anchors.len()).sum::<usize>();
    assert!(anchors <= 8, "round-cap expand should stay compact, got {anchors} anchors");
    let dense: Vec<Point> = (0..=20).map(|i| Point::new(i as f64 * 5.0, 50.0)).collect();
    let dense_path = PathData::single(SubPath::polyline(&dense, false));
    let dense_o = outline_stroke(&dense_path, 10.0, Cap::Round, Join::Round, 4.0);
    let dense_anchors = dense_o.subpaths.iter().map(|s| s.anchors.len()).sum::<usize>();
    assert_eq!(dense_anchors, anchors, "colinear spine points should not add outline anchors");
}

#[test]
fn outline_stroke_of_square_is_ring() {
    let o = outline_stroke(&rect(0.0, 0.0, 10.0, 10.0), 2.0, Cap::Butt, Join::Miter, 10.0);
    assert_eq!(o.subpaths.len(), 2);
    assert!(close(ar(&o), 144.0 - 64.0, 1e-6));
}

#[test]
fn outline_stroke_self_overlap_is_cleaned() {
    // A zig-zag whose stroke overlaps itself at the joins.
    let z = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(0.0, 1.0), Point::new(10.0, 2.0)], false));
    let o = outline_stroke(&z, 3.0, Cap::Round, Join::Round, 4.0);
    assert!(!o.is_empty());
    // Normalised output: its signed area equals its fill area.
    let signed: f64 = o.subpaths.iter().map(|s| s.area()).sum::<f64>().abs();
    assert!(close(signed, ar(&o), 1e-6));
}

fn dense_circle(r: f64, n: usize) -> PathData {
    let pts: Vec<Point> =
        (0..n).map(|i| Point::new(r * (i as f64 / n as f64 * 2.0 * PI).cos(), r * (i as f64 / n as f64 * 2.0 * PI).sin())).collect();
    PathData::single(SubPath::polyline(&pts, true))
}

fn max_deviation(orig: &PathData, simp: &PathData) -> f64 {
    let bp = orig.to_bezpath();
    let mut worst: f64 = 0.0;
    for seg in bp.segments() {
        for i in 0..=8 {
            let p = seg.eval(i as f64 / 8.0);
            worst = worst.max(simp.nearest(p).unwrap().4);
        }
    }
    worst
}

#[test]
fn simplify_dense_circle() {
    let c = dense_circle(50.0, 200);
    let s = simplify(&c, 0.5);
    assert!(s.anchor_count() <= 12, "anchors {}", s.anchor_count());
    assert!(max_deviation(&c, &s) <= 0.5 + 1e-6);
    assert!(s.subpaths[0].closed);
}

#[test]
fn simplify_keeps_square_corners() {
    let mut pts = Vec::new();
    for (a, b) in [((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 10.0)), ((10.0, 10.0), (0.0, 10.0)), ((0.0, 10.0), (0.0, 0.0))] {
        for i in 0..5 {
            let t = i as f64 / 5.0;
            pts.push(Point::new(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    let sq = PathData::single(SubPath::polyline(&pts, true));
    let s = simplify(&sq, 0.1);
    assert_eq!(s.anchor_count(), 4);
    assert!(!has_curves(&s));
}

/// The largest turn, in degrees, at an anchor of `sp` that is not an end of an open subpath: the
/// angle between the direction a segment arrives along and the one the next leaves along.
fn largest_join_turn(sp: &SubPath) -> f64 {
    let dir = |v: kurbo::Vec2, w: kurbo::Vec2, chord: kurbo::Vec2| [v, w, chord].into_iter().find(|d| d.hypot() > 1e-9).unwrap_or(chord);
    let n = sp.segment_count();
    let first = usize::from(!sp.closed);
    (first..n)
        .map(|i| {
            let (prev, next) = (sp.segment((i + n - 1) % n), sp.segment(i));
            let arrive = dir(prev.p3 - prev.p2, prev.p3 - prev.p1, prev.p3 - prev.p0);
            let leave = dir(next.p1 - next.p0, next.p2 - next.p0, next.p3 - next.p0);
            arrive.cross(leave).atan2(arrive.dot(leave)).abs().to_degrees()
        })
        .fold(0.0, f64::max)
}

/// A refitted curve becomes a line only when the line keeps the smooth joins on both sides of it:
/// with no corners kept, the refit of a jagged line or of an arc running into a line turns by at most
/// 0.5° at every anchor. Points that all lie on one line still become one line.
#[test]
fn simplify_turns_a_curve_into_a_line_only_where_the_joins_stay_smooth() {
    let mut seed = 7u64;
    let mut noise = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    };
    let jagged: Vec<Point> = (0..=60).map(|i| Point::new(100.0 + f64::from(i) * 5.0, 200.0 + 6.0 * noise())).collect();
    let mut arc_into_line: Vec<Point> =
        (0..=40).map(|i| Point::new(50.0 * (f64::from(i) / 80.0 * PI).cos(), 50.0 * (f64::from(i) / 80.0 * PI).sin())).collect();
    arc_into_line.extend((1..=20).map(|i| Point::new(-f64::from(i) * 2.0, 50.0)));
    for pts in [&jagged, &arc_into_line] {
        let path = PathData::single(SubPath::polyline(pts, false));
        for tolerance in [1.0, 2.5, 5.0] {
            let s = simplify_with(&path, &SimplifyOptions { tolerance, corner_angle_deg: 179.0, ..Default::default() });
            let turn = largest_join_turn(&s.subpaths[0]);
            assert!(turn <= 0.5 + 1e-9, "{tolerance} pt: an anchor turns {turn}°: {s:?}");
            assert!(max_deviation(&path, &s) <= tolerance + 1e-6, "{tolerance} pt: {}", max_deviation(&path, &s));
        }
    }
    let in_line: Vec<Point> = [0.0, 3.0, 10.0, 11.0, 40.0, 41.5, 90.0, 100.0].map(|x| Point::new(x, 0.5 * x)).to_vec();
    let s = simplify_with(&PathData::single(SubPath::polyline(&in_line, false)), &SimplifyOptions { tolerance: 1.0, ..Default::default() });
    assert_eq!(s.anchor_count(), 2, "{s:?}");
    assert!(!has_curves(&s), "{s:?}");
}

/// A smoothed loop with no corner is fitted across its start, and the join there also turns by at
/// most 0.5°. Each loop is a flat side that bends by 0.6° at the loop's start, closed by an arc of
/// `n` lines `height` tall, with `inner` anchors along each half of the side.
#[test]
fn simplify_keeps_the_join_at_the_start_of_a_smoothed_loop_smooth() {
    for (half, height, n, inner, tolerance, smooth) in
        [(40.0, 20.0, 8, 3, 2.5, 2.0), (80.0, 60.0, 8, 3, 5.0, 0.5), (160.0, 200.0, 24, 3, 10.0, 2.0), (160.0, 20.0, 24, 8, 10.0, 5.0)]
    {
        let rise = half * 0.3f64.to_radians().tan();
        let along = |i: i32| Point::new(half * f64::from(i) / f64::from(inner), -rise * f64::from(i.abs()) / f64::from(inner));
        let mut pts: Vec<Point> = (0..=inner).map(along).collect();
        pts.extend((1..n).map(|i| {
            let a = f64::from(i) / f64::from(n) * PI;
            Point::new(half * a.cos(), -rise - height * a.sin())
        }));
        pts.extend((-inner..0).map(along));
        let path = PathData::single(SubPath::polyline(&pts, true));
        let s = simplify_with(&path, &SimplifyOptions { tolerance, corner_angle_deg: 179.0, smooth, ..Default::default() });
        let sp = &s.subpaths[0];
        assert!(sp.closed && sp.anchors.len() < pts.len(), "{tolerance} pt: {s:?}");
        assert!(sp.segment_is_line(0), "{tolerance} pt: the first segment is a curve: {s:?}");
        let turn = largest_join_turn(sp);
        assert!(turn <= 0.5 + 1e-9, "{tolerance} pt: an anchor turns {turn}°: {s:?}");
    }
}

/// The degrees between the x axis and the direction `sp` leaves its first anchor along.
fn start_angle(sp: &SubPath) -> f64 {
    let c = sp.segment(0);
    let d = [c.p1 - c.p0, c.p2 - c.p0, c.p3 - c.p0].into_iter().find(|d| d.hypot() > 1e-9).unwrap_or_default();
    d.y.atan2(d.x).to_degrees()
}

/// With `free_start` and `free_end`, a smoothed open subpath leaves its first anchor and arrives at
/// its last one along the smoothed path, not along a jagged first or last segment, and its end points
/// stay. Only a flagged end turns, and a closed subpath, Object › Path › Smooth's selected segments
/// (`simplify_part`) and a refit without smoothing give the same result with the flags as without.
#[test]
fn free_ends_turn_only_open_smoothed_ends() {
    let pts: Vec<Point> = (0..=40).map(|i| Point::new(5.0 * f64::from(i), if i == 1 || i == 39 { 1.5 } else { 0.0 })).collect();
    let path = PathData::single(SubPath::polyline(&pts, false));
    let base = SimplifyOptions { tolerance: 2.5, corner_angle_deg: 179.0, smooth: 4.0, smooth_moved_only: true, ..Default::default() };
    let both = SimplifyOptions { free_start: true, free_end: true, ..base };
    let s = simplify_with(&path, &both);
    let sp = &s.subpaths[0];
    assert_eq!((sp.anchors[0].p, sp.anchors[sp.anchors.len() - 1].p), (pts[0], pts[40]), "{s:?}");
    let mut back = sp.clone();
    back.reverse();
    assert!(start_angle(sp).abs() <= 5.0 && (start_angle(&back).abs() - 180.0).abs() <= 5.0, "{s:?}");
    let start_only = simplify_with(&path, &SimplifyOptions { free_start: true, ..base });
    let plain = simplify_with(&path, &base);
    assert!(start_angle(&start_only.subpaths[0]).abs() <= 5.0, "{start_only:?}");
    assert!(start_angle(&plain.subpaths[0]) > 16.0, "{plain:?}");
    let (mut a, mut b) = (start_only.subpaths[0].clone(), plain.subpaths[0].clone());
    a.reverse();
    b.reverse();
    assert!((start_angle(&a) - start_angle(&b)).abs() <= 1e-9, "the last anchor keeps its direction: {start_only:?}");
    // Flags that must have no effect.
    let ring = PathData::single(SubPath::polyline(&pts[..39], true));
    assert_eq!(simplify_with(&ring, &both), simplify_with(&ring, &base));
    let unsmoothed = SimplifyOptions { smooth: 0.0, ..base };
    assert_eq!(simplify_with(&path, &SimplifyOptions { free_start: true, free_end: true, ..unsmoothed }), simplify_with(&path, &unsmoothed));
    let picked: std::collections::BTreeSet<(usize, usize)> = (0..20).map(|i| (0, i)).collect();
    assert_eq!(simplify_part(&path, &picked, &both).path, simplify_part(&path, &picked, &base).path);
}

/// A free end whose smoothed path turns back by more than 90° from its first segment keeps that
/// segment's direction: a path that leaves its start along x for 2 pt, then turns by 170°.
#[test]
fn a_free_end_that_turns_back_keeps_its_first_direction() {
    let back = kurbo::Vec2::from_angle(170f64.to_radians());
    let mut pts = vec![Point::ORIGIN, Point::new(2.0, 0.0)];
    pts.extend((1..=10).map(|i| Point::new(2.0, 0.0) + back * (3.0 * f64::from(i))));
    let path = PathData::single(SubPath::polyline(&pts, false));
    let opts =
        SimplifyOptions { tolerance: 2.5, corner_angle_deg: 179.0, smooth: 4.0, smooth_moved_only: true, free_start: true, ..Default::default() };
    let s = simplify_with(&path, &opts);
    let angle = start_angle(&s.subpaths[0]);
    assert!(angle.abs() <= 1.0, "the path leaves its start at {angle}°: {s:?}");
}

#[test]
fn simplify_straight_lines_option() {
    let c = dense_circle(50.0, 200);
    let s = simplify_with(&c, &SimplifyOptions { tolerance: 1.0, straight_lines: true, ..Default::default() });
    assert!(!has_curves(&s));
    assert!(s.anchor_count() < 40);
    assert!(max_deviation(&c, &s) <= 1.0 + 1e-6);
}

/// A closed subpath whose refit is one curve stays a closed subpath that encloses an area, in a
/// compound path and on its own, with curves and with Convert to Straight Lines.
#[test]
fn simplify_keeps_a_closed_subpath_that_refits_to_one_curve() {
    let small = |cx: f64, cy: f64| circle(cx, cy, 2.0).subpaths.remove(0);
    let square = rect(0.0, 0.0, 1000.0, 1000.0).subpaths.remove(0);
    let compound = PathData::new(vec![square, small(500.0, 500.0)]);
    let lone = PathData::single(small(0.0, 0.0));
    // A straight edge and a curve that bows 2.25 pt from it.
    let bow = PathData::single(SubPath::new(
        vec![
            Anchor::with_handles(Point::new(0.0, 0.0), Point::new(0.0, 3.0), Point::new(0.0, 0.0)),
            Anchor::with_handles(Point::new(100.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 3.0)),
        ],
        true,
    ));
    // A straight edge and an S curve whose midpoints all lie on that edge.
    let s_curve = |h: f64, x: f64| {
        PathData::single(SubPath::new(
            vec![
                Anchor::with_handles(Point::new(0.0, 0.0), Point::new(0.0, 0.0), Point::new(0.0, h)),
                Anchor::with_handles(Point::new(100.0, 0.0), Point::new(x, -h), Point::new(100.0, 0.0)),
            ],
            true,
        ))
    };
    let (s_low, s_high) = (s_curve(3.0, 0.0), s_curve(13.5, 100.0));
    for straight_lines in [false, true] {
        for tolerance in [4.0, 10.0, 32.0] {
            let opts = SimplifyOptions { tolerance, straight_lines, ..Default::default() };
            for path in [&compound, &lone, &bow, &s_low] {
                let s = simplify_with(path, &opts);
                assert_eq!(s.subpaths.len(), path.subpaths.len(), "{tolerance} pt, straight lines {straight_lines}: {s:?}");
                assert!(s.subpaths.iter().all(|sp| sp.closed && sp.anchors.len() >= 2 && sp.area().abs() > 1.0), "{s:?}");
                assert!(max_deviation(path, &s) <= tolerance + 1e-6, "{tolerance} pt: {}", max_deviation(path, &s));
                let lines = s.subpaths.iter().all(|sp| (0..sp.segment_count()).all(|i| sp.segment_is_line(i)));
                assert!(lines || !straight_lines, "{tolerance} pt: {s:?}");
            }
        }
    }
    // Lobes on both sides of the edge, 3.9 pt from it, stay within the tolerance.
    for straight_lines in [false, true] {
        let s = simplify_with(&s_high, &SimplifyOptions { tolerance: 4.0, straight_lines, ..Default::default() });
        assert!(max_deviation(&s_high, &s) <= 4.0 + 1e-6, "straight lines {straight_lines}: {}", max_deviation(&s_high, &s));
    }
    // Curves whose handles lie on the line between their anchors become lines.
    let thin = PathData::single(SubPath::new(
        vec![
            Anchor::with_handles(Point::new(0.0, 0.0), Point::new(20.0, 0.0), Point::new(30.0, 0.0)),
            Anchor::with_handles(Point::new(100.0, 0.0), Point::new(70.0, 0.0), Point::new(80.0, 0.0)),
        ],
        true,
    ));
    let s = simplify_with(&thin, &SimplifyOptions { tolerance: 4.0, straight_lines: true, ..Default::default() });
    assert!(s.subpaths.iter().all(|sp| (0..sp.segment_count()).all(|i| sp.segment_is_line(i))), "{s:?}");
    // Anchors in line on a closed path are still removed.
    let in_line = PathData::single(SubPath::new([0.0, 25.0, 50.0, 100.0].map(|x| Anchor::corner(Point::new(x, 0.0))).to_vec(), true));
    let s = simplify_with(&in_line, &SimplifyOptions { tolerance: 4.0, ..Default::default() });
    assert!(s.subpaths[0].anchors.len() < 4, "{s:?}");
    let many = PathData::single(SubPath::new((0..5000).map(|i| Anchor::corner(Point::new(f64::from(i), 0.0))).collect(), true));
    for tolerance in [4.0, f64::INFINITY, f64::NAN] {
        for path in [&in_line, &thin, &many] {
            simplify_with(path, &SimplifyOptions { tolerance, straight_lines: true, ..Default::default() });
        }
    }
    // A long, thin rectangle keeps its corners.
    let long = rect(0.0, 0.0, 1e9, 0.5);
    let s = simplify_with(&long, &SimplifyOptions { tolerance: 0.1, straight_lines: true, ..Default::default() });
    assert!(max_deviation(&long, &s) <= 0.1 + 1e-6, "{s:?}");
}

/// An S curve closed by a straight edge of 20,000 anchors, whose curve shows only when it is split in
/// four, keeps its outline within the tolerance. With corner anchors on the edge, only the curve is
/// split. With smooth anchors whose handles lie along the edge, four pieces of every segment pass the
/// limit on pieces: the loop stays as it is, or with straight lines follows lines between samples.
#[test]
fn simplify_keeps_a_flat_loop_with_many_anchors_on_its_edge() {
    let n = 20_000;
    let step = 100.0 / f64::from(n);
    let curve_anchors = vec![
        Anchor::with_handles(Point::new(0.0, 0.0), Point::new(0.0, 0.0), Point::new(0.0, 3.0)),
        Anchor::with_handles(Point::new(100.0, 0.0), Point::new(0.0, -3.0), Point::new(100.0, 0.0)),
    ];
    let curve = PathData::single(SubPath::new(curve_anchors.clone(), false));
    for smooth_edge in [false, true] {
        let mut anchors = curve_anchors.clone();
        anchors.extend((1..n).map(|i| {
            let p = Point::new(100.0 - f64::from(i) * step, 0.0);
            if smooth_edge {
                Anchor::with_handles(p, Point::new(p.x + step / 3.0, 0.0), Point::new(p.x - step / 3.0, 0.0))
            } else {
                Anchor::corner(p)
            }
        }));
        let path = PathData::single(SubPath::new(anchors, true));
        for straight_lines in [false, true] {
            let s = simplify_with(&path, &SimplifyOptions { tolerance: 4.0, straight_lines, ..Default::default() });
            let at = format!("smooth edge {smooth_edge}, straight lines {straight_lines}");
            assert_eq!(s.subpaths.len(), 1, "{at}");
            let sp = &s.subpaths[0];
            assert!(sp.closed && sp.area().abs() > 1.0, "{at}: area {}", sp.area());
            assert!(max_deviation(&curve, &s) <= 4.0 + 1e-6, "{at}: {}", max_deviation(&curve, &s));
            assert!(!straight_lines || (0..sp.segment_count()).all(|i| sp.segment_is_line(i)), "{at}: a curve is left");
        }
    }
}

/// The Simplify slider's levels: 1 pt at 50, doubled for every 10 levels down and halved for every
/// 10 up; Auto-Simplify takes the lowest level whose tolerance is at most 1/400 of the size, and
/// level 100 for a size under 12.5 pt.
#[test]
fn simplify_levels_and_auto_simplify() {
    assert_eq!(simplify_level_tolerance(SIMPLIFY_LEVEL), 1.0);
    assert_eq!((simplify_level_tolerance(0.0), simplify_level_tolerance(100.0)), (32.0, 1.0 / 32.0));
    assert_eq!((simplify_level_tolerance(-5.0), simplify_level_tolerance(500.0), simplify_level_tolerance(f64::NAN)), (32.0, 1.0 / 32.0, 1.0));
    assert_eq!((auto_simplify_level(400.0), auto_simplify_level(100.0), auto_simplify_level(300.0)), (50.0, 70.0, 55.0));
    assert!(simplify_level_tolerance(auto_simplify_level(300.0)) <= 300.0 / 400.0);
    assert_eq!((auto_simplify_level(12.5), auto_simplify_level(10.0)), (100.0, 100.0));
    assert_eq!((auto_simplify_level(0.0), auto_simplify_level(f64::INFINITY), auto_simplify_level(1e9)), (100.0, 100.0, 0.0));
}

#[test]
fn smooth_rounds_corners() {
    let s = smooth(&rect(0.0, 0.0, 10.0, 10.0), 1.0);
    // The four corners stay, each made smooth.
    assert_eq!(s.anchor_count(), 4, "{s:?}");
    assert!(s.anchors().all(|(_, _, a)| a.has_in() && a.has_out()));
    let same = smooth(&rect(0.0, 0.0, 10.0, 10.0), 0.0);
    assert_eq!(same, rect(0.0, 0.0, 10.0, 10.0));
}

/// Object › Path › Smooth: a rectangle's corners turn by less than the path turning back, so it
/// stays as it is only at level 0 and rounds from the lowest level up, all the way to a closed curve
/// with no corner at maximum smoothing; a polygon of 16 sides becomes a closed curve smooth all round,
/// with fewer anchors at maximum smoothing.
#[test]
fn smooth_level_rounds_rectangles_and_curves_polygons() {
    use kurbo::ParamCurveNearest;

    let r = rect(0.0, 0.0, 100.0, 50.0);
    assert_eq!(smooth_level(&r, 0.0), r);
    let low = smooth_level(&r, 1.0);
    let outline = &low.subpaths[0];
    assert!(
        r.subpaths[0].anchors.iter().any(|a| (0..outline.segment_count()).all(|i| outline.segment(i).nearest(a.p, 1e-9).distance_sq > 1e-12)),
        "level 1 rounds the outline away from an original corner"
    );
    let round = smooth_level(&r, 100.0);
    assert!(round.subpaths.len() == 1 && round.subpaths[0].closed, "{round:?}");
    assert!(round.subpaths[0].anchors.iter().all(|a| a.kind == AnchorKind::Smooth), "no corner left: {round:?}");
    let pts: Vec<Point> = (0..16).map(|i| Point::new(50.0 * (f64::from(i) * PI / 8.0).cos(), 50.0 * (f64::from(i) * PI / 8.0).sin())).collect();
    let polygon = PathData::single(SubPath::polyline(&pts, true));
    let s = smooth_level(&polygon, SMOOTH_AUTO_LEVEL);
    assert!(s.subpaths.len() == 1 && s.subpaths[0].closed, "{s:?}");
    assert!(s.subpaths[0].anchors.iter().all(|a| a.kind == AnchorKind::Smooth), "no kink, its start included: {s:?}");
    let s = smooth_level(&polygon, 100.0);
    assert!(s.subpaths.len() == 1 && s.subpaths[0].closed && s.anchor_count() < 8, "{}", s.anchor_count());
    assert_eq!(smooth_level(&polygon, 0.0), polygon, "0.1 pt is less than the sagitta");
}

/// Object › Path › Smooth at maximum smoothing lowers a one-segment arch towards the line between
/// its ends, which stay put; an empty path and a one-anchor path come back as they were.
#[test]
fn smooth_level_lowers_a_one_segment_arch_and_leaves_paths_with_no_segment() {
    let arch = PathData::single(SubPath::new(
        vec![
            Anchor::with_handles(Point::new(0.0, 0.0), Point::new(0.0, 0.0), Point::new(50.0, -100.0)),
            Anchor::with_handles(Point::new(200.0, 0.0), Point::new(150.0, -100.0), Point::new(200.0, 0.0)),
        ],
        false,
    ));
    let height = |p: &PathData| {
        let sp = &p.subpaths[0];
        (0..sp.segment_count()).flat_map(|i| (0..=64).map(move |k| -sp.segment(i).eval(f64::from(k) / 64.0).y)).fold(0.0, f64::max)
    };
    let nearly_zero = smooth_level(&arch, 1e-300);
    assert!((height(&nearly_zero) - height(&arch)).abs() <= 0.2, "a level near zero preserves the arch");
    let low = smooth_level(&arch, 100.0);
    let ends = |p: &PathData| (p.subpaths[0].anchors[0].p, p.subpaths[0].anchors[p.subpaths[0].anchors.len() - 1].p);
    assert_eq!(ends(&low), ends(&arch));
    assert!(height(&low) < 0.92 * height(&arch), "{} pt high, from {}", height(&low), height(&arch));
    assert_eq!(smooth_level(&PathData::default(), 100.0), PathData::default());
    let dot = PathData::single(SubPath::new(vec![Anchor::corner(Point::new(5.0, 5.0))], false));
    assert_eq!(smooth_level(&dot, 100.0), dot);
}

#[test]
fn smoothing_keeps_runs_when_flow_integrals_overflow() {
    // The open run's y-offset integral is 2.64e308, even though its samples and length are finite.
    let points = [Point::ZERO, Point::new(0.0, 1.2e154), Point::new(1e154, 1.2e154), Point::new(1e154, 0.0)];
    let anchors: std::collections::BTreeMap<_, _> = (0..points.len()).map(|i| ((0, i), (0, i))).collect();
    for closed in [false, true] {
        let sp = SubPath::polyline(&points, closed);
        let picked = (0..sp.segment_count()).map(|i| (0, i)).collect();
        let path = PathData::single(sp);
        assert_eq!(smooth_level(&path, 100.0), path);
        let all = smooth_level_with_origin(&path, 100.0);
        assert_eq!(all.path, path);
        assert_eq!(all.anchors, anchors);
        assert_eq!(all.segments, picked);
        assert_eq!(smooth_part(&path, &picked, 100.0), all);

        if closed {
            // This run starts at segment 3 and crosses anchor 0, leaving segment 2 unselected.
            let picked = [(0, 3), (0, 0), (0, 1)].into_iter().collect();
            let part = smooth_part(&path, &picked, 100.0);
            assert_eq!(part.path, path);
            assert_eq!(part.anchors, anchors);
            assert_eq!(part.segments, picked);
        }
    }
}

#[test]
fn smoothing_a_selected_zero_length_subpath_keeps_its_anchors() {
    let dot = Anchor::corner(Point::new(5.0, 5.0));
    let zero_length = SubPath::new(vec![dot, dot], false);
    let other = SubPath::polyline(&[Point::ZERO, Point::new(50.0, 50.0)], false);
    let path = PathData::new(vec![zero_length, other]);
    let picked = [(0, 0)].into_iter().collect();
    for level in [0.0, 100.0] {
        let smoothed = smooth_part(&path, &picked, level);
        assert_eq!(smoothed.path, path);
        assert_eq!(smoothed.anchors.get(&(0, 1)), Some(&(0, 1)));
        assert!(smoothed.segments.contains(&(0, 0)));
    }
}

#[test]
fn smoothing_a_wrapped_coincident_run_preserves_the_original_start_identity() {
    let points = [Point::ZERO, Point::ZERO, Point::new(60.0, 0.0), Point::new(30.0, 40.0), Point::ZERO];
    let path = PathData::single(SubPath::polyline(&points, true));
    let picked = [(0, 4), (0, 0)].into_iter().collect();
    let smoothed = smooth_part(&path, &picked, 75.0);
    assert_eq!(smoothed.path, path);
    assert_eq!(smoothed.segments, picked);
    assert_eq!(smoothed.anchors, (0..points.len()).map(|i| ((0, i), (0, i))).collect());
}

#[test]
fn smoothing_a_standalone_coincident_pair_keeps_its_selected_segment() {
    let path = PathData::single(SubPath::polyline(&[Point::new(5.0, 5.0); 2], false));
    let picked = [(0, 0), (0, 1), (1, 0)].into_iter().collect();
    for level in [0.0, 100.0] {
        let smoothed = smooth_part(&path, &picked, level);
        assert_eq!(smoothed.path, path);
        assert_eq!(smoothed.segments, [(0, 0)].into_iter().collect());
        assert_eq!(smoothed.anchors, [((0, 0), (0, 0)), ((0, 1), (0, 1))].into_iter().collect());
    }
}

/// The largest distance from a point of `a` to `b` (sampled on `a`, exact on `b`).
fn one_way_distance(a: &PathData, b: &PathData) -> f64 {
    use kurbo::ParamCurveNearest;
    let mut worst = 0.0_f64;
    for sa in &a.subpaths {
        for i in 0..sa.segment_count() {
            let c = sa.segment(i);
            for k in 0..=64 {
                let q = c.eval(f64::from(k) / 64.0);
                let d = b
                    .subpaths
                    .iter()
                    .flat_map(|sb| (0..sb.segment_count()).map(move |j| sb.segment(j).nearest(q, 1e-9).distance_sq))
                    .fold(f64::INFINITY, f64::min);
                worst = worst.max(d.sqrt());
            }
        }
    }
    worst
}

/// Object › Path › Smooth at level 0 keeps a closed path within 0.1 % of its longer side, a sharp
/// corner where the path starts included (a drop with a 90° tip at its first anchor).
#[test]
fn smooth_level_0_keeps_a_closed_paths_start_corner_within_tolerance() {
    let n = 24;
    let step = 1.5 * PI / f64::from(n);
    let at = |t: f64| {
        let (r, dr) = (100.0 * (2.0 * t / 3.0).sin(), 200.0 / 3.0 * (2.0 * t / 3.0).cos());
        (Point::new(r * t.cos(), r * t.sin()), kurbo::Vec2::new(dr * t.cos() - r * t.sin(), dr * t.sin() + r * t.cos()))
    };
    let anchors = (0..n)
        .map(|i| {
            let (p, d_out) = at(f64::from(i) * step);
            let d_in = if i == 0 { at(1.5 * PI).1 } else { d_out };
            craft_geom::Anchor::with_handles(p, p - d_in * (step / 3.0), p + d_out * (step / 3.0))
        })
        .collect();
    let p = PathData::single(SubPath::new(anchors, true));
    let b = p.bounds().unwrap();
    let limit = 0.001 * b.width().max(b.height());
    let s = smooth_level(&p, 0.0);
    let moved = one_way_distance(&p, &s).max(one_way_distance(&s, &p));
    assert!(moved <= limit, "level 0 moved the path by {moved} pt, more than {limit} pt: {:?}", s.subpaths[0].anchors[0]);
    let picked = (0..p.subpaths[0].segment_count()).map(|i| (0, i)).collect();
    for level in [0.0, 8.0, 48.0, 100.0] {
        assert_eq!(smooth_part(&p, &picked, level), smooth_level_with_origin(&p, level), "closed seam at level {level}");
    }
}

/// Twice the area `sp` encloses, from 16 points along each segment: positive when it runs
/// counterclockwise in y-up terms.
fn signed_area(sp: &SubPath) -> f64 {
    let pts: Vec<Point> = (0..sp.segment_count()).flat_map(|i| (0..16).map(move |k| sp.segment(i).eval(f64::from(k) / 16.0))).collect();
    (0..pts.len()).map(|i| pts[i].to_vec2().cross(pts[(i + 1) % pts.len()].to_vec2())).sum()
}

/// A D of 41 corner points round (0, 0): the arc of radius 100 from (100, 0) up to (0, 100), the
/// straight side down to (0, -100), and the arc back. It starts in the middle of its arc, and its
/// first corner is at the top.
fn d_shape() -> SubPath {
    let at = |deg: f64| Point::new(100.0 * deg.to_radians().cos(), 100.0 * deg.to_radians().sin());
    let pts: Vec<Point> = (0..=20).map(|i| at(4.5 * f64::from(i))).chain((0..20).map(|i| at(-90.0 + 4.5 * f64::from(i)))).collect();
    SubPath::polyline(&pts, true)
}

/// Object › Path › Simplify starts a closed path where it started, though the refit runs from the
/// first corner: on the D, the refit starts within the tolerance of the old start, runs the same way
/// round, and has fewer anchors.
#[test]
fn simplify_keeps_a_closed_paths_start() {
    let sp = d_shape();
    let path = PathData::single(sp.clone());
    let s = simplify_with(&path, &SimplifyOptions { tolerance: 1.0, ..Default::default() });
    let out = &s.subpaths[0];
    assert!(out.closed && out.anchors.len() < sp.anchors.len(), "{out:?}");
    let moved = out.anchors[0].p.distance(sp.anchors[0].p);
    assert!(moved <= 1.0 + 1e-9, "the start moved {moved} pt, to {:?}", out.anchors[0].p);
    assert!(signed_area(out) * signed_area(&sp) > 0.0, "the direction stays");
    assert!(one_way_distance(&path, &s).max(one_way_distance(&s, &path)) <= 1.0 + 1e-6);
}

/// Object › Path › Smooth starts a closed path near where it started, though the refit runs from the
/// point where the path turns back: a round loop of radius 50 with a needle out to (250, 0), which
/// starts on the far side of the loop at (-50, 0).
#[test]
fn smooth_keeps_a_closed_paths_start() {
    let at = |deg: f64| Point::new(50.0 * deg.to_radians().cos(), 50.0 * deg.to_radians().sin());
    let pts: Vec<Point> = (0..=20)
        .map(|i| at(180.0 + 8.95 * f64::from(i)))
        .chain([Point::new(250.0, 0.0)])
        .chain((0..20).map(|i| at(1.0 + 8.95 * f64::from(i))))
        .collect();
    let sp = SubPath::polyline(&pts, true);
    let path = PathData::single(sp.clone());
    let s = smooth_level(&path, SMOOTH_AUTO_LEVEL);
    let out = &s.subpaths[0];
    assert!(out.closed && out.anchors.len() < sp.anchors.len(), "{out:?}");
    let moved = out.anchors[0].p.distance(sp.anchors[0].p);
    assert!(moved <= 5.0, "the start moved {moved} pt, to {:?}", out.anchors[0].p);
    assert!(signed_area(out) * signed_area(&sp) > 0.0, "the direction stays");
}

/// A refit with only one anchor fewer than the closed path gets no anchor split in to keep its
/// start: it starts at its anchor nearest the old start. A rectangle with a straight point at
/// (30, 0) simplifies to its four corners, starting at (0, 0).
#[test]
fn simplify_starts_at_the_nearest_anchor_rather_than_add_one_back() {
    let pts = [(30.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0), (0.0, 0.0)].map(|(x, y)| Point::new(x, y));
    let path = PathData::single(SubPath::polyline(&pts, true));
    let want = [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)].map(|(x, y)| Point::new(x, y));
    for straight_lines in [false, true] {
        let s = simplify_with(&path, &SimplifyOptions { tolerance: 1.0, straight_lines, ..Default::default() });
        let got: Vec<Point> = s.subpaths[0].anchors.iter().map(|a| a.p).collect();
        assert_eq!(got, want, "straight_lines {straight_lines}");
    }
}

#[test]
fn remove_redundant_collinear_and_curve() {
    let p = PathData::single(SubPath::polyline(
        &[Point::new(0.0, 0.0), Point::new(5.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)],
        true,
    ));
    assert_eq!(remove_redundant_points(&p, 1e-6).anchor_count(), 4);
    let c = add_anchor_points(&circle(0.0, 0.0, 10.0));
    let n0 = c.anchor_count();
    let r = remove_redundant_points(&c, 1e-3);
    assert!(r.anchor_count() < n0, "{} vs {}", r.anchor_count(), n0);
    assert!(close(ar(&r), ar(&c), 1e-4));
}

#[test]
fn remove_redundant_line_joints_share_the_original_tolerance() {
    use kurbo::ParamCurveNearest;

    let points = [(0.0, 0.0), (1.0, 1.2), (2.0, 0.8), (3.0, 0.0)].map(|(x, y)| Point::new(x, y));
    let path = PathData::single(SubPath::polyline(&points, false));
    let simplified = remove_redundant_points(&path, 1.0);
    assert_eq!(simplified.anchor_count(), 3);
    let outline = simplified.to_bezpath();
    for point in points {
        let distance_sq = outline.segments().map(|seg| seg.nearest(point, 1e-9).distance_sq).fold(f64::INFINITY, f64::min);
        assert!(distance_sq <= 1.0, "original anchor {point:?} is outside tolerance");
    }
}

#[test]
fn add_anchor_points_doubles() {
    let c = circle(0.0, 0.0, 10.0);
    let a = add_anchor_points(&c);
    assert_eq!(a.anchor_count(), 2 * c.anchor_count());
    assert!(close(ar(&a), ar(&c), 1e-9));
    let r = add_anchor_points(&rect(0.0, 0.0, 10.0, 10.0));
    assert!(r.anchors().any(|(_, _, a)| a.p == Point::new(5.0, 0.0)));
}

/// The one-pass build gives what inserting a midpoint into each segment (last first) gives, open or closed.
#[test]
fn add_anchor_points_matches_inserting() {
    let open = PathData::single(SubPath::new(circle(0.0, 0.0, 10.0).subpaths[0].anchors.to_vec(), false));
    for src in [circle(0.0, 0.0, 10.0), rect(0.0, 0.0, 10.0, 10.0), open] {
        let mut want = src.clone();
        for sp in &mut want.subpaths {
            for seg in (0..sp.segment_count()).rev() {
                sp.insert_anchor(seg, 0.5);
            }
        }
        assert_eq!(add_anchor_points(&src), want);
    }
}

#[test]
fn average_axes() {
    let p = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 4.0), Point::new(5.0, 8.0)], false));
    let h = average(&p, &[(0, 0), (0, 1)], AverageAxis::Horizontal);
    assert_eq!(h.subpaths[0].anchors[0].p, Point::new(0.0, 2.0));
    assert_eq!(h.subpaths[0].anchors[1].p, Point::new(10.0, 2.0));
    let b = average(&p, &[(0, 0), (0, 1), (0, 2)], AverageAxis::Both);
    assert!(b.subpaths[0].anchors.iter().all(|a| a.p.distance(Point::new(5.0, 4.0)) < 1e-12));
    let v = average(&p, &[(0, 0), (0, 1)], AverageAxis::Vertical);
    assert_eq!(v.subpaths[0].anchors[0].p.x, 5.0);
}

#[test]
fn join_two_open_paths() {
    let a = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)], false));
    let b = PathData::single(SubPath::polyline(&[Point::new(20.0, 5.0), Point::new(10.0, 0.0)], false));
    let j = join(&[a.clone(), b], 1e-6);
    assert_eq!(j.subpaths.len(), 1);
    assert_eq!(j.anchor_count(), 3);
    assert!(!j.subpaths[0].closed);
    let c = PathData::single(SubPath::polyline(&[Point::new(12.0, 0.0), Point::new(20.0, 0.0)], false));
    let j = join(&[a, c], 1e-6);
    assert_eq!(j.anchor_count(), 4);
}

#[test]
fn join_single_path_closes() {
    let a = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(5.0, 5.0)], false));
    let j = join(&[a], 1e-6);
    assert!(j.subpaths[0].closed);
    assert_eq!(j.anchor_count(), 3);
    let b = PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(5.0, 5.0), Point::new(0.0, 0.0)], false));
    assert_eq!(join(&[b], 1e-6).anchor_count(), 3);
}

#[test]
fn grid_split() {
    let g = split_into_grid(Rect::new(0.0, 0.0, 100.0, 50.0), 2, 3, (7.0, 5.0));
    assert_eq!(g.len(), 6);
    let w = (100.0 - 10.0) / 3.0;
    let h = (50.0 - 7.0) / 2.0;
    assert!(g.iter().all(|c| close(ar(c), w * h, 1e-9)));
    assert_eq!(g[5].bounds().unwrap().x1, 100.0);
    assert!(split_into_grid(Rect::new(0.0, 0.0, 10.0, 10.0), 0, 3, (1.0, 1.0)).is_empty());
    assert!(split_into_grid(Rect::new(0.0, 0.0, 10.0, f64::NAN), 2, 3, (1.0, 1.0)).is_empty());
}

#[test]
#[ignore = "benchmark: prints how long Unite takes on 1000 circles; run by hand with --ignored"]
fn timing_unite_1000_circles() {
    let mut seed = 0x1234_5678_u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 1_000_000) as f64 / 1_000_000.0
    };
    let circles: Vec<Shape> = (0..1000).map(|i| shape(circle(rnd() * 1000.0, rnd() * 1000.0, 5.0 + rnd() * 30.0), i)).collect();
    let t = std::time::Instant::now();
    let r = pathfinder(PathfinderOp::Unite, &circles);
    assert_eq!(r.len(), 1, "Unite gives one compound shape");
    println!("unite 1000 circles: {} ms, {} anchors", t.elapsed().as_millis(), r[0].path.anchor_count());
}

#[test]
fn remove_anchor_refits_the_curve_round_it() {
    use craft_geom::Anchor;
    let (p0, p3) = (Point::new(0.0, 0.0), Point::new(100.0, 0.0));
    let original =
        SubPath::new(vec![Anchor::with_handles(p0, p0, Point::new(30.0, 80.0)), Anchor::with_handles(p3, Point::new(70.0, 80.0), p3)], false);
    let mut sp = original.clone();
    let i = sp.insert_anchor(0, 0.4);
    assert!(remove_anchor(&mut sp, i));
    assert_eq!(sp.anchors.len(), 2);
    assert!(sp.anchors[0].h_out.distance(original.anchors[0].h_out) < 0.5, "{:?}", sp.anchors[0].h_out);
    assert!(sp.anchors[1].h_in.distance(original.anchors[1].h_in) < 0.5, "{:?}", sp.anchors[1].h_in);
    // A circle stays closed and round with one anchor fewer.
    let mut c = circle(0.0, 0.0, 50.0).subpaths.remove(0);
    let n = c.anchors.len();
    assert!(remove_anchor(&mut c, 1));
    assert!(c.closed && c.anchors.len() == n - 1);
    let a = ar(&PathData::single(c));
    assert!(close(a, PI * 2500.0, 0.03), "{a}");
}

#[test]
fn remove_anchor_between_straight_sides_draws_a_straight_one() {
    let mut sp = rect(0.0, 0.0, 100.0, 80.0).subpaths.remove(0);
    let n = sp.anchors.len();
    assert!(remove_anchor(&mut sp, 0));
    assert!(sp.closed && sp.anchors.len() == n - 1);
    assert!(!sp.anchors.iter().any(|a| a.has_in() || a.has_out()), "{sp:?}");
    let mut line = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(40.0, 30.0), Point::new(100.0, 0.0)], false);
    assert!(remove_anchor(&mut line, 1));
    assert!(line.anchors.len() == 2 && line.segment_is_line(0));
}

#[test]
fn remove_anchor_at_an_end_drops_its_segment_and_rejects_bad_input() {
    let mut sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(20.0, 5.0)], false);
    assert!(!remove_anchor(&mut sp, 3));
    assert!(remove_anchor(&mut sp, 0));
    assert_eq!(sp.anchors[0].p, Point::new(10.0, 0.0));
    // Non-finite points never panic.
    let mut bad = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(f64::NAN, 1.0), Point::new(f64::INFINITY, 0.0)], false);
    bad.anchors[0].h_out = Point::new(5.0, f64::NAN);
    assert!(remove_anchor(&mut bad, 1));
    assert_eq!(bad.anchors.len(), 2);
}
