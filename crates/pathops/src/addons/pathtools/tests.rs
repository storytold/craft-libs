use std::collections::BTreeSet;

use craft_geom::{Anchor, AnchorKind, PathData, SubPath};
use kurbo::{ParamCurve, ParamCurveArclen, Point, Vec2};

use super::*;
use crate::addons::simplify_anchors_keep_shape;

fn pt(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn line(pts: &[(f64, f64)], closed: bool) -> SubPath {
    SubPath::polyline(&pts.iter().map(|&(x, y)| pt(x, y)).collect::<Vec<_>>(), closed)
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn length(sp: &SubPath) -> f64 {
    (0..sp.segment_count()).map(|i| sp.segment(i).arclen(1e-6)).sum()
}

/// The farthest any sampled point of `sp` lies off the circle about `c` of radius `r`.
fn off_circle(sp: &SubPath, c: Point, r: f64) -> f64 {
    (0..sp.segment_count())
        .flat_map(|i| (0..=16).map(move |k| (i, k as f64 / 16.0)))
        .map(|(i, t)| (sp.segment(i).eval(t).distance(c) - r).abs())
        .fold(0.0, f64::max)
}

#[test]
fn auto_smooth_turns_a_square_into_a_circle() {
    let mut sq = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    for i in 0..4 {
        assert!(auto_smooth(&mut sq, i, SMOOTH_RATIO));
    }
    let a = sq.anchors[1];
    assert_eq!(a.kind, AnchorKind::Smooth);
    // Each handle is the ratio × the side long, at right angles to the corner's bisector.
    assert!(near((a.h_out - a.p).hypot(), 39.05, 1e-9) && near((a.h_in - a.p).hypot(), 39.05, 1e-9));
    assert!(near((a.h_out - a.p).dot(Vec2::new(-1.0, 1.0)), 0.0, 1e-9));
    // The four corners make a circle through them, to within its cubic approximation.
    assert!(off_circle(&sq, pt(50.0, 50.0), 50f64.hypot(50.0)) < 0.2, "{}", off_circle(&sq, pt(50.0, 50.0), 50f64.hypot(50.0)));
    // A smooth anchor stays as it is.
    assert!(!auto_smooth(&mut sq, 1, SMOOTH_RATIO));
}

#[test]
fn auto_smooth_mirrors_a_lone_handle_and_aims_open_ends() {
    let mut sp = SubPath::new(
        vec![Anchor::corner(pt(0.0, 0.0)), Anchor::with_handles(pt(50.0, 0.0), pt(40.0, -10.0), pt(50.0, 0.0)), Anchor::corner(pt(100.0, 0.0))],
        false,
    );
    assert!(auto_smooth(&mut sp, 1, SMOOTH_RATIO));
    assert_eq!(sp.anchors[1].h_out, pt(60.0, 10.0));
    // An open end with no handle aims at its neighbour's facing handle.
    assert!(auto_smooth(&mut sp, 0, SMOOTH_RATIO));
    let h = sp.anchors[0].h_out;
    assert!(near(h.distance(pt(0.0, 0.0)), 50.0 * SMOOTH_RATIO, 1e-9));
    assert!(near((h - pt(0.0, 0.0)).cross(pt(40.0, -10.0) - pt(0.0, 0.0)), 0.0, 1e-9), "{h:?}");
    // Two handles out of line are brought into line, keeping their lengths.
    let mut bent = SubPath::new(
        vec![Anchor::corner(pt(0.0, 0.0)), Anchor::with_handles(pt(50.0, 0.0), pt(40.0, 0.0), pt(50.0, 20.0)), Anchor::corner(pt(100.0, 0.0))],
        false,
    );
    assert!(auto_smooth(&mut bent, 1, SMOOTH_RATIO));
    let a = bent.anchors[1];
    assert!(
        near((a.h_in - a.p).cross(a.h_out - a.p), 0.0, 1e-9) && near((a.h_out - a.p).hypot(), 20.0, 1e-9) && near((a.h_in - a.p).hypot(), 10.0, 1e-9)
    );
}

#[test]
fn equalise_averages_lengths_and_makes_a_missing_handle() {
    let mut sp = SubPath::new(
        vec![Anchor::corner(pt(0.0, 0.0)), Anchor::with_handles(pt(50.0, 0.0), pt(40.0, 0.0), pt(80.0, 0.0)), Anchor::corner(pt(100.0, 0.0))],
        false,
    );
    assert!(equalize_handles(&mut sp, 1));
    assert_eq!((sp.anchors[1].h_in, sp.anchors[1].h_out), (pt(30.0, 0.0), pt(70.0, 0.0)));
    assert!(!equalize_handles(&mut sp, 1), "already equal");
    let mut one = SubPath::new(
        vec![Anchor::corner(pt(0.0, 0.0)), Anchor::with_handles(pt(50.0, 0.0), pt(50.0, 0.0), pt(50.0, 20.0)), Anchor::corner(pt(100.0, 0.0))],
        false,
    );
    assert!(equalize_handles(&mut one, 1));
    assert_eq!(one.anchors[1].h_in, pt(50.0, -20.0));
    assert!(!equalize_handles(&mut one, 0), "no handles to equalise");
}

#[test]
fn make_corner_retracts_or_keeps_handles() {
    let a = Anchor::smooth(pt(50.0, 0.0), pt(60.0, 0.0));
    let mut sp = SubPath::new(vec![Anchor::corner(pt(0.0, 0.0)), a, Anchor::corner(pt(100.0, 0.0))], false);
    assert!(make_corner(&mut sp, 1, false));
    assert_eq!((sp.anchors[1].kind, sp.anchors[1].h_out), (AnchorKind::Corner, pt(60.0, 0.0)));
    assert!(make_corner(&mut sp, 1, true));
    assert!(!sp.anchors[1].has_in() && !sp.anchors[1].has_out());
}

#[test]
fn add_points_splits_segments_into_equal_lengths() {
    let sp = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 40.0)], false);
    let (out, added) = add_points(&sp, Some(&BTreeSet::from([0])), 3);
    let xs: Vec<f64> = out.anchors.iter().map(|a| a.p.x).collect();
    for (x, want) in xs.iter().zip([0.0, 25.0, 50.0, 75.0, 100.0, 100.0]) {
        assert!(near(*x, want, 1e-4), "{xs:?}");
    }
    assert_eq!((xs.len(), added), (6, BTreeSet::from([1, 2, 3])));
    // On a curve the pieces have the same length and the shape stays.
    let mut sq = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    for i in 0..4 {
        auto_smooth(&mut sq, i, SMOOTH_RATIO);
    }
    let (out, added) = add_points(&sq, None, 2);
    assert_eq!((out.anchors.len(), added.len()), (12, 8));
    let lens: Vec<f64> = (0..3).map(|i| out.segment(i).arclen(1e-6)).collect();
    assert!(near(lens[0], lens[1], 1e-3) && near(lens[1], lens[2], 1e-3), "{lens:?}");
    assert!(near(length(&out), length(&sq), 1e-4));
}

#[test]
fn close_joins_ends_three_ways() {
    let open = SubPath::new(
        vec![Anchor::with_handles(pt(0.0, 0.0), pt(-10.0, 10.0), pt(10.0, -10.0)), Anchor::corner(pt(100.0, 0.0)), Anchor::corner(pt(50.0, 80.0))],
        false,
    );
    let mut kept = open.clone();
    assert!(close(&mut kept, CloseMode::Handles, SMOOTH_RATIO));
    assert!(kept.closed && kept.anchors[0].h_in == pt(-10.0, 10.0));
    let mut straight = open.clone();
    assert!(close(&mut straight, CloseMode::Straight, SMOOTH_RATIO));
    assert!(straight.closed && straight.segment_is_line(2));
    let mut smooth = open.clone();
    assert!(close(&mut smooth, CloseMode::Smooth, SMOOTH_RATIO));
    assert!(smooth.anchors[2].has_in() && smooth.anchors[2].has_out(), "the last anchor is made smooth");
    assert!(!close(&mut smooth, CloseMode::Smooth, SMOOTH_RATIO), "closed already");
    assert_eq!(CloseMode::parse("straight"), Some(CloseMode::Straight));
}

#[test]
fn extend_straight_lengthens_and_shortens_either_end() {
    let sp = line(&[(0.0, 0.0), (100.0, 0.0)], false);
    let end = extend_open(&sp, false, 50.0, ExtendMode::Straight).unwrap();
    assert_eq!(end.anchors.last().unwrap().p, pt(150.0, 0.0));
    let start = extend_open(&sp, true, 20.0, ExtendMode::Straight).unwrap();
    assert_eq!(start.anchors.first().unwrap().p, pt(-20.0, 0.0));
    let short = extend_open(&sp, false, -30.0, ExtendMode::Straight).unwrap();
    assert_eq!(short.anchors.len(), 2);
    assert!(near(short.anchors[1].p.x, 70.0, 1e-6));
    // Shortening past an anchor drops it.
    let bent = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 10.0)], false);
    let cut = extend_open(&bent, false, -40.0, ExtendMode::Straight).unwrap();
    assert_eq!(cut.anchors.len(), 2);
    assert!(near(cut.anchors[1].p.x, 70.0, 1e-6));
    // Nothing is left of a path shortened by its whole length; closed paths have no ends.
    assert!(extend_open(&sp, false, -100.0, ExtendMode::Straight).is_none());
    assert!(extend_open(&line(&[(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)], true), false, 5.0, ExtendMode::Straight).is_none());
    assert!(extend_open(&sp, false, f64::NAN, ExtendMode::Arc).is_none());
}

#[test]
fn shortening_a_level_line_keeps_its_height() {
    let sp = line(&[(0.0, 0.3), (100.0, 0.3)], false);
    let c = sp.segment(0);
    let len = c.arclen(ACCURACY);
    let mut rounded = false;
    for i in 1..50 {
        let cut = 2.0 * f64::from(i);
        let plain = c.eval(inv_arclen(&c, len - cut, len));
        rounded |= plain.y != 0.3;
        let short = extend_open(&sp, false, -cut, ExtendMode::Straight).unwrap();
        assert_eq!(short.anchors[1], Anchor::corner(pt(plain.x, 0.3)));
    }
    assert!(rounded, "the cubic formula alone kept every height");
}

/// A quarter of the circle of radius 100 about the origin, from (100, 0) to (0, 100).
fn quarter() -> SubPath {
    let k = 4.0 / 3.0 * (std::f64::consts::FRAC_PI_8).tan() * 100.0;
    SubPath::new(
        vec![Anchor::with_handles(pt(100.0, 0.0), pt(100.0, 0.0), pt(100.0, k)), Anchor::with_handles(pt(0.0, 100.0), pt(k, 100.0), pt(0.0, 100.0))],
        false,
    )
}

#[test]
fn extend_arc_follows_the_circle_the_end_curves_along() {
    let sp = quarter();
    let len = std::f64::consts::FRAC_PI_2 * 100.0;
    let out = extend_open(&sp, false, len, ExtendMode::Arc).unwrap();
    // The circle matches the curvature the (cubic) quarter ends with, within a percent or so of
    // the true circle's.
    assert!(off_circle(&out, Point::ORIGIN, 100.0) < 3.0, "{}", off_circle(&out, Point::ORIGIN, 100.0));
    let end = out.anchors.last().unwrap().p;
    assert!(end.distance(pt(-100.0, 0.0)) < 5.0, "{end:?}");
    assert!(near(length(&out), 2.0 * len, 0.2));
    // At most half way round.
    let long = extend_open(&sp, false, 10.0 * len, ExtendMode::Arc).unwrap();
    assert!(near(length(&long) - len, std::f64::consts::PI * 100.0, 6.0), "{}", length(&long) - len);
    // A straight end carries on straight.
    let straight = extend_open(&line(&[(0.0, 0.0), (10.0, 0.0)], false), false, 5.0, ExtendMode::Arc).unwrap();
    assert_eq!(straight.anchors.last().unwrap().p, pt(15.0, 0.0));
}

#[test]
fn extend_bezier_stretches_the_last_curve_without_new_anchors() {
    let sp = quarter();
    let before = length(&sp);
    let out = extend_open(&sp, false, 30.0, ExtendMode::Bezier).unwrap();
    assert_eq!(out.anchors.len(), 2);
    assert!(near(length(&out), before + 30.0, 1e-3), "{}", length(&out));
    let p = out.segment(0).eval(0.5);
    assert!((p.to_vec2().hypot() - 100.0).abs() < 15.0);
}

#[test]
fn the_length_a_drag_asks_for() {
    let sp = line(&[(0.0, 0.0), (100.0, 0.0)], false);
    assert!(near(extend_length_to(&sp, false, pt(130.0, 10.0), ExtendMode::Straight).unwrap(), 30.0, 1e-6));
    assert!(near(extend_length_to(&sp, false, pt(40.0, 5.0), ExtendMode::Straight).unwrap(), -60.0, 1e-6));
    assert!(near(extend_length_to(&sp, true, pt(-25.0, 3.0), ExtendMode::Straight).unwrap(), 25.0, 1e-6));
    // Never the whole path: a drag past the other end shortens to the least that is left.
    assert!(extend_length_to(&sp, false, pt(-50.0, 0.0), ExtendMode::Straight).unwrap() > -100.0);
    let bent = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 10.0)], false);
    for (path, at_start, to, mode) in [
        (&sp, false, pt(-50.0, 0.0), ExtendMode::Straight),
        (&sp, true, pt(150.0, 0.0), ExtendMode::Bezier),
        (&bent, false, pt(-50.0, 0.0), ExtendMode::Straight),
        (&quarter(), true, pt(0.0, 150.0), ExtendMode::Arc),
    ] {
        let len = extend_length_to(path, at_start, to, mode).unwrap();
        let left = extend_open(path, at_start, len, mode).expect("extend_open takes the length a drag asks for");
        assert!(length(&left) < 1.0, "{}", length(&left));
    }
    let arc = extend_length_to(&quarter(), false, pt(-100.0, 0.0), ExtendMode::Arc).unwrap();
    assert!(near(arc, std::f64::consts::FRAC_PI_2 * 100.0, 3.0), "{arc}");
    assert!(extend_length_to(&sp, false, pt(f64::NAN, 0.0), ExtendMode::Straight).is_none());
}

#[test]
fn crossings_are_found_on_both_paths() {
    let a = PathData::single(line(&[(0.0, 0.0), (100.0, 100.0)], false));
    let b = PathData::single(line(&[(0.0, 100.0), (100.0, 0.0)], false));
    let hits = crossings(&[&a, &b], false).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].len(), 1);
    assert!(near(hits[0][0].2, 0.5, 1e-6) && near(hits[1][0].2, 0.5, 1e-6));
    // A circle crossed by a line: twice.
    let mut circle = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    for i in 0..4 {
        auto_smooth(&mut circle, i, SMOOTH_RATIO);
    }
    let across = PathData::single(line(&[(-40.0, 50.0), (140.0, 50.0)], false));
    let circle = PathData::single(circle);
    let hits = crossings(&[&circle, &across], false).unwrap();
    assert_eq!((hits[0].len(), hits[1].len()), (2, 2), "{hits:?}");
    // A path doesn't cross itself where its segments meet, and only crosses itself when asked.
    let bow = PathData::single(line(&[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)], false));
    assert!(crossings(&[&bow], false).unwrap()[0].is_empty());
    assert_eq!(crossings(&[&bow], true).unwrap()[0].len(), 2, "one crossing, on two of its segments");
    // Two identical paths lying on each other don't tangle the search.
    let sq = PathData::single(circle.subpaths[0].clone());
    assert!(crossings(&[&sq, &circle], false).is_some());
    // A path ending on another meets it there: at its end anchor, and part way along the other.
    let t = PathData::single(line(&[(50.0, 50.0), (50.0, 150.0)], false));
    let hits = crossings(&[&b, &t], false).unwrap();
    assert_eq!((hits[0].len(), hits[1].len()), (1, 1), "{hits:?}");
    assert!(near(hits[1][0].2, 0.0, 1e-6) && near(b.subpaths[0].segment(0).eval(hits[0][0].2).x, 50.0, 1e-6));
}

#[test]
fn a_curve_that_doubles_back_crosses_at_each_visit() {
    let folded = PathData::single(SubPath::new(
        vec![Anchor { h_out: pt(12.0, 0.0), ..Anchor::corner(pt(0.0, 0.0)) }, Anchor { h_in: pt(12.0, 0.0), ..Anchor::corner(pt(4.0, 0.0)) }],
        false,
    ));
    let across = PathData::single(line(&[(8.0, -4.0), (8.0, 4.0)], false));
    let hits = crossings(&[&folded, &across], false).unwrap();
    assert_eq!((hits[0].len(), hits[1].len()), (2, 1), "{hits:?}");
    let c = folded.subpaths[0].segment(0);
    for (_, _, t) in &hits[0] {
        assert!(c.eval(*t).distance(pt(8.0, 0.0)) < 1e-6);
    }
    assert!(hits[0][0].2 < hits[0][1].2);
    assert_eq!(crossings_on(&folded, &[&across]).unwrap(), hits[0]);
}

#[test]
fn a_shallow_crossing_is_placed_where_the_curves_meet() {
    // Lines square to the middle of a quarter circle of radius 100, just inside it: each crosses the
    // arc twice, at under a degree for the nearest one.
    let arc = PathData::single(quarter());
    let k = std::f64::consts::FRAC_1_SQRT_2;
    for gap in [0.5, 0.05, 0.005, 0.0005] {
        let mid = pt((100.0 - gap) * k, (100.0 - gap) * k);
        let (from, to) = (mid + Vec2::new(-k, k) * 60.0, mid + Vec2::new(k, -k) * 60.0);
        let across = PathData::single(line(&[(from.x, from.y), (to.x, to.y)], false));
        let exact: Vec<Point> = kurbo::PathSeg::Cubic(arc.subpaths[0].segment(0))
            .intersect_line(kurbo::Line::new(from, to))
            .iter()
            .map(|x| from.lerp(to, x.line_t))
            .collect();
        assert_eq!(exact.len(), 2, "{gap}");
        let on = |p: &PathData, other: &PathData| -> Vec<Point> {
            crossings_on(p, &[other]).unwrap().iter().map(|q| p.subpaths[0].segment(q.1).eval(q.2)).collect()
        };
        let both = crossings(&[&arc, &across], false).unwrap();
        let found = [
            on(&arc, &across),
            on(&across, &arc),
            both[0].iter().map(|q| arc.subpaths[0].segment(q.1).eval(q.2)).collect(),
            both[1].iter().map(|q| across.subpaths[0].segment(q.1).eval(q.2)).collect(),
        ];
        for places in found {
            assert_eq!(places.len(), 2, "{gap}: {places:?}");
            for x in &exact {
                let off = places.iter().map(|p| p.distance(*x)).fold(f64::INFINITY, f64::min);
                assert!(off < 1e-6, "{gap}: {off} pt from {x:?}");
            }
        }
    }
}

#[test]
fn insert_at_keeps_the_shape_and_names_the_new_anchors() {
    let sp = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)], false);
    let (out, marks) = insert_at(&sp, &[(1, 0.5), (0, 0.25), (0, 0.75), (1, 1.0), (7, 0.5)]);
    let pts: Vec<Point> = out.anchors.iter().map(|a| a.p).collect();
    let c = sp.segment(0);
    let want = [pt(0.0, 0.0), c.eval(0.25), c.eval(0.75), pt(100.0, 0.0), pt(100.0, 50.0), pt(100.0, 100.0)];
    assert_eq!(pts.len(), want.len());
    assert!(pts.iter().zip(want).all(|(p, w)| p.distance(w) < 1e-9), "{pts:?}");
    assert_eq!(marks, BTreeSet::from([1, 2, 4, 5]));
    // The closing segment of a closed path.
    let tri = line(&[(0.0, 0.0), (100.0, 0.0), (0.0, 100.0)], true);
    let (out, marks) = insert_at(&tri, &[(2, 0.5)]);
    assert_eq!((out.anchors.len(), out.anchors[3].p, marks), (4, pt(0.0, 50.0), BTreeSet::from([3])));
}

#[test]
fn insert_at_marks_both_endpoints_of_a_cubic_with_large_coordinates() {
    let x = 1e308;
    let mut sp = line(&[(x, 0.0), (x, 3.0)], false);
    sp.anchors[0].h_out = pt(x, 1.0);
    sp.anchors[1].h_in = pt(x, 2.0);
    for (t, anchor) in [(5e-7, 0), (1.0 - 5e-7, 1)] {
        let (out, marks) = insert_at(&sp, &[(0, t)]);
        assert_eq!(out, sp, "{t}");
        assert_eq!(marks, BTreeSet::from([anchor]), "{t}");
    }
}

#[test]
fn angles_follow_the_page_direction_and_wrap_at_the_left_axis() {
    for y in [0.0, -0.0] {
        assert_eq!(angle_of(Vec2::new(-1.0, y)), 180.0);
        assert_eq!(angle_of(Vec2::new(1.0, y)).to_bits(), 0.0_f64.to_bits());
    }

    let directions = [(0.0, -1.0, 90.0), (0.0, 1.0, -90.0), (1.0, -1.0, 45.0), (-1.0, -1.0, 135.0), (-1.0, 1.0, -135.0), (1.0, 1.0, -45.0)];
    for (x, y, expected) in directions {
        let angle = angle_of(Vec2::new(x, y));
        assert!(near(angle, expected, 1e-9), "({x}, {y}): {angle}");
    }

    let clockwise = angle_of(Vec2::new(-1.0, 1e-8));
    let counterclockwise = angle_of(Vec2::new(-1.0, -1e-8));
    assert!(clockwise > -180.0 && clockwise < -179.999_999, "{clockwise}");
    assert!(counterclockwise > 179.999_999 && counterclockwise < 180.0, "{counterclockwise}");
}

#[test]
fn inspect_reads_lengths_area_angles_and_curvature() {
    let rect = PathData::single(line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)], true));
    let i = inspect(&rect, pt(50.0, 1.0), 3.0).unwrap();
    assert_eq!((i.closed, i.anchors, i.segment), (true, 4, 0));
    assert!(near(i.length, 300.0, 1e-6) && near(i.area, 5000.0, 1e-6) && near(i.segment_length, 100.0, 1e-6));
    assert_eq!((i.radius, i.anchor.is_none()), (None, true));
    let far = PathData::single(line(&[(1e9, 1e9), (1e9 + 5.0, 1e9), (1e9 + 5.0, 1e9 + 5.0), (1e9, 1e9 + 5.0)], true));
    let area = inspect(&far, pt(1e9 + 2.0, 1e9), 3.0).unwrap().area;
    assert!(near(area, 25.0, 1e-6), "{area}");
    let corner = inspect(&rect, pt(99.0, 1.0), 3.0).unwrap().anchor.unwrap();
    assert_eq!(corner.index, 1);
    assert!(near(corner.angle.unwrap(), 90.0, 1e-9));
    let r = inspect(&PathData::single(quarter()), pt(71.0, 71.0), 1.0).unwrap();
    assert!(near(r.radius.unwrap(), 100.0, 1.0), "{:?}", r.radius);
    assert!(near(r.tangent, -135.0, 1.0), "{}", r.tangent);
    let open = inspect(&PathData::single(quarter()), pt(100.0, 0.0), 1.0).unwrap().anchor.unwrap();
    assert_eq!(open.angle, None, "an open end has no angle");
    assert!(inspect(&PathData::default(), pt(0.0, 0.0), 1.0).is_none());
    // Handle readouts: length and direction counter-clockwise on the page.
    assert_eq!(handle_polar(pt(0.0, 0.0), pt(0.0, -10.0)), Some((10.0, 90.0)));
    assert!(handle_at(pt(0.0, 0.0), 10.0, 90.0).distance(pt(0.0, -10.0)) < 1e-9);
}

#[test]
fn the_brush_kernel_removes_only_marked_anchors() {
    let pts: Vec<(f64, f64)> = (0..=10).map(|i| (i as f64 * 10.0, 0.0)).collect();
    let sp = line(&pts, false);
    let marked: Vec<bool> = (0..=10).map(|i| (3..=5).contains(&i)).collect();
    let out = simplify_anchors_keep_shape(&sp, 0.1, &marked);
    let xs: Vec<f64> = out.anchors.iter().map(|a| a.p.x).collect();
    assert_eq!(xs, [0.0, 10.0, 20.0, 60.0, 70.0, 80.0, 90.0, 100.0]);
    // Off the line, a removal within tolerance only.
    let bump = line(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (30.0, 5.0), (40.0, 0.0)], false);
    assert_eq!(simplify_anchors_keep_shape(&bump, 0.1, &[true; 5]).anchors.len(), 4, "only the anchor on the straight run goes");
    assert_eq!(simplify_anchors_keep_shape(&bump, f64::INFINITY, &[true; 5]).anchors.len(), 2, "unless tolerance is ignored");
}

/// A circle about (0, 0) of radius 100 with `n` smooth anchors, each arc a cubic.
fn circle(n: usize) -> SubPath {
    let step = std::f64::consts::TAU / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan() * 100.0;
    let anchors = (0..n).map(|i| {
        let a = i as f64 * step;
        let (p, tan) = (pt(a.cos() * 100.0, a.sin() * 100.0), Vec2::new(-a.sin(), a.cos()));
        Anchor { p, h_in: p - tan * k, h_out: p + tan * k, kind: AnchorKind::Smooth }
    });
    SubPath::new(anchors.collect(), true)
}

#[test]
fn a_slid_anchor_keeps_the_shape_its_count_and_its_index() {
    let sp = circle(8);
    for (index, t) in [(2, 0.5), (2, -0.5), (0, -0.25), (0, 0.25), (7, 0.9), (7, -0.9)] {
        let (out, strayed) = slide_anchor(&sp, index, t).unwrap();
        let seg = if t > 0.0 { sp.segment(index) } else { sp.segment((index + 7) % 8) };
        let want = seg.eval(if t > 0.0 { t } else { 1.0 + t });
        assert_eq!(out.anchors.len(), 8, "{index} {t}");
        assert!(out.anchors[index].p.distance(want) < 1e-9, "{index} {t}: the anchor is where it was sent");
        assert!(strayed < 0.05 && off_circle(&out, pt(0.0, 0.0), 100.0) < 0.05, "{index} {t}: {strayed}");
        // The other anchors stay.
        assert!((0..8).filter(|i| *i != index).all(|i| out.anchors[i].p == sp.anchors[i].p), "{index} {t}");
    }
}

#[test]
fn sliding_along_straight_runs_stays_straight_and_ends_do_not_slide() {
    let sp = line(&[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0), (200.0, 100.0)], false);
    let (out, strayed) = slide_anchor(&sp, 1, 0.5).unwrap();
    assert_eq!(out.anchors[1].p, pt(150.0, 0.0));
    assert!(strayed < 1e-9 && out.segment_is_line(0) && out.segment_is_line(1));
    assert_eq!(slide_anchor(&sp, 1, 0.0).unwrap().0, sp, "no move");
    assert_eq!(slide_anchor(&sp, 1, 1e-9).unwrap().0, sp, "too small a move");
    for (i, t) in [(0, 0.5), (3, -0.5), (9, 0.5), (1, 0.99), (1, -1.0), (1, f64::NAN), (1, f64::INFINITY)] {
        assert!(slide_anchor(&sp, i, t).is_none(), "{i} {t}");
    }
    let mut bad = sp.clone();
    bad.anchors[1].h_out = pt(f64::NAN, 0.0);
    assert!(slide_anchor(&bad, 1, 0.5).is_none());
}

#[test]
fn the_slide_a_pointer_asks_for_and_where_the_tangent_stops() {
    let sp = line(&[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)], false);
    assert!(near(slide_t_at(&sp, 1, pt(150.0, 30.0)).unwrap(), 0.5, 1e-6));
    let back = slide_t_at(&sp, 1, pt(75.0, -30.0)).unwrap();
    assert!(back < 0.0 && sp.segment(0).eval(1.0 + back).distance(pt(75.0, 0.0)) < 1e-3, "{back}");
    assert!(near(slide_t_at(&sp, 1, pt(900.0, 0.0)).unwrap(), MAX_SLIDE, 1e-9), "held short of the next anchor");
    assert!(slide_t_at(&sp, 0, pt(50.0, 0.0)).is_none());
    assert!(slide_stops(&sp, 1, 0.0).is_empty(), "a straight run has no tangent to reach");
    let slanted = line(&[(0.0, 0.0), (100.0, 100.0), (250.0, 250.0)], false);
    assert!(slide_stops(&slanted, 1, 0.0).is_empty(), "nor one that lies on a multiple of 45°");
    // Round a circle of 4 anchors the tangent is at a multiple of 45° at each anchor and half way.
    let round = circle(4);
    let stops = slide_stops(&round, 0, 0.0);
    assert_eq!(stops.len(), 2, "{stops:?}");
    assert!(near(stops[0], -0.5, 1e-6) && near(stops[1], 0.5, 1e-6), "{stops:?}");
    // From a constrain angle of 22.5°, between those.
    let stops = slide_stops(&round, 0, 22.5);
    assert_eq!(stops.len(), 4, "{stops:?}");
    assert!(stops.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn add_anchors_spaces_them_by_count_or_distance() {
    let sq = line(&[(0.0, 0.0), (90.0, 0.0), (90.0, 90.0), (0.0, 90.0)], true);
    let out = add_anchors(&sq, SegmentKind::All, AnchorSpacing::Count(2), 100, 100).unwrap();
    assert_eq!(out.anchors.len(), 12);
    assert!(near(out.anchors[1].p.x, 30.0, 1e-6) && near(out.anchors[2].p.x, 60.0, 1e-6));
    assert!(out.closed);
    let out = add_anchors(&sq, SegmentKind::All, AnchorSpacing::Distance(40.0), 100, 100).unwrap();
    assert_eq!(out.anchors.len(), 12, "at 40 and 80, none past the segment");
    assert!(near(out.anchors[2].p.x, 80.0, 1e-6));
    let capped = add_anchors(&sq, SegmentKind::All, AnchorSpacing::Distance(1.0), 3, 100).unwrap();
    assert_eq!(capped.anchors.len(), 16, "the cap");
    for (anchor, x) in capped.anchors.iter().skip(1).take(3).zip([1.0, 2.0, 3.0]) {
        assert!(near(anchor.p.x, x, 1e-6), "capped Distance spacing: {anchor:?}");
    }
    assert_eq!(add_anchors(&sq, SegmentKind::All, AnchorSpacing::Distance(0.0), 3, 100).unwrap(), sq);
    assert_eq!(add_anchors(&sq, SegmentKind::Curved, AnchorSpacing::Count(1), 3, 100).unwrap(), sq, "no curves");
    assert_eq!(add_anchors(&sq, SegmentKind::All, AnchorSpacing::Count(3), 9, 12).unwrap().anchors.len(), 16, "room for all of them");
    assert!(add_anchors(&sq, SegmentKind::All, AnchorSpacing::Count(3), 9, 11).is_none(), "no room");
    // A curve keeps its shape, and a zero-length segment gets nothing.
    let bent = SubPath::new(
        vec![
            Anchor { h_out: pt(0.0, 50.0), ..Anchor::corner(pt(0.0, 0.0)) },
            Anchor { h_in: pt(100.0, 50.0), ..Anchor::corner(pt(100.0, 0.0)) },
            Anchor::corner(pt(100.0, 0.0)),
        ],
        false,
    );
    let out = add_anchors(&bent, SegmentKind::Curved, AnchorSpacing::Count(3), 9, 9).unwrap();
    assert_eq!(out.anchors.len(), 6);
    assert!(near(length(&out), length(&bent), 1e-4));
    assert_eq!(add_anchors(&bent, SegmentKind::Straight, AnchorSpacing::Count(3), 9, 9).unwrap(), bent);
}

#[test]
fn capped_anchor_counts_are_evenly_spaced_across_the_segment() {
    for sp in [line(&[(0.0, 0.0), (90.0, 0.0)], false), quarter()] {
        let step = length(&sp) / 4.0;
        for count in [3, 9, usize::MAX] {
            let out = add_anchors(&sp, SegmentKind::All, AnchorSpacing::Count(count), 3, 3).unwrap();
            assert_eq!(out.segment_count(), 4, "requested count: {count}");
            for i in 0..out.segment_count() {
                let len = out.segment(i).arclen(ACCURACY);
                assert!(near(len, step, 1e-4), "requested count {count}, segment {i}: {len} vs {step}");
            }
        }
    }
}

#[test]
fn smoothing_every_anchor_reads_the_same_either_way_along_the_path() {
    let zig = line(&[(0.0, 0.0), (30.0, 40.0), (70.0, 0.0), (100.0, 50.0)], false);
    let mut there = zig.clone();
    smooth_anchors(&mut there, SMOOTH_RATIO);
    let mut back = zig.clone();
    back.reverse();
    smooth_anchors(&mut back, SMOOTH_RATIO);
    back.reverse();
    for (a, b) in there.anchors.iter().zip(&back.anchors) {
        assert!(a.h_in.distance(b.h_in) < 1e-9 && a.h_out.distance(b.h_out) < 1e-9, "{a:?} {b:?}");
    }
    assert!(there.anchors[1].kind == AnchorKind::Smooth && there.anchors[0].has_out() && there.anchors[3].has_in());
    // Nothing to smooth.
    for mut sp in [SubPath::default(), line(&[(1.0, 1.0)], false), line(&[(1.0, 1.0)], true)] {
        let before = sp.clone();
        smooth_anchors(&mut sp, SMOOTH_RATIO);
        assert_eq!(sp, before);
    }
}

#[test]
fn splitting_reads_an_anchors_kind_from_its_handles() {
    // Smooth by its handles though it is called a corner, as a path read back from an outline is.
    let run = SubPath::new(
        vec![
            Anchor::corner(pt(0.0, 0.0)),
            Anchor { h_in: pt(40.0, 0.0), h_out: pt(60.0, 0.0), ..Anchor::corner(pt(50.0, 0.0)) },
            Anchor::corner(pt(100.0, 0.0)),
            Anchor::corner(pt(100.0, 50.0)),
        ],
        false,
    );
    assert_eq!(split_at_anchors(&run, false, true).len(), 2);
    assert_eq!(split_at_anchors(&run, true, false).len(), 2);
    assert_eq!(split_at_anchors(&run, true, true).len(), 3);
    assert_eq!(split_at_anchors(&run, false, false), std::slice::from_ref(&run));
    let pieces = split_at_anchors(&run, true, true);
    assert!(near(pieces.iter().map(length).sum::<f64>(), length(&run), 1e-6), "the shape stays");
    // A closed subpath opens at its first cut.
    let sq = line(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], true);
    assert_eq!(split_at_anchors(&sq, true, false).len(), 3);
    assert!(split_at_anchors(&sq, true, false).iter().all(|p| !p.closed));
}

#[test]
fn crossings_on_finds_one_paths_places_among_many() {
    // A horizontal line crossed by two uprights, with a self-crossing bow far away.
    let across = PathData::single(line(&[(0.0, 50.0), (300.0, 50.0)], false));
    let up1 = PathData::single(line(&[(100.0, 0.0), (100.0, 100.0)], false));
    let up2 = PathData::single(line(&[(200.0, 0.0), (200.0, 100.0)], false));
    let far = PathData::single(line(&[(1000.0, 0.0), (1100.0, 100.0), (1100.0, 0.0), (1000.0, 100.0)], false));
    let places = crossings_on(&across, &[&up1, &up2, &far]).unwrap();
    assert_eq!(places.len(), 2, "{places:?}");
    let x = |p: &Place| across.subpaths[p.0].segment(p.1).eval(p.2).x;
    assert!(near(x(&places[0]), 100.0, 1e-6) && near(x(&places[1]), 200.0, 1e-6));
    // A path's crossings with itself count, once on each of the two segments.
    let own = crossings_on(&far, &[&across]).unwrap();
    assert_eq!(own.iter().map(|p| p.1).collect::<Vec<_>>(), [0, 2], "{own:?}");
    // A path that ends on another marks the other there, and its own end.
    let stub = PathData::single(line(&[(150.0, 50.0), (150.0, 90.0)], false));
    assert_eq!(crossings_on(&across, &[&stub]).unwrap().len(), 1);
    assert!(near(crossings_on(&stub, &[&across]).unwrap()[0].2, 0.0, 1e-6));
    // Lines lying along each other don't cross, and a path with a coordinate that isn't finite is refused.
    let along = PathData::single(line(&[(50.0, 50.0), (250.0, 50.0)], false));
    assert!(crossings_on(&across, &[&along]).unwrap().is_empty());
    let broken = PathData::single(line(&[(0.0, f64::NAN), (10.0, 10.0)], false));
    assert!(crossings_on(&broken, &[&across]).is_none());
    assert_eq!(crossings_on(&across, &[&broken, &up1]).unwrap().len(), 1, "a broken path beside it is left out");
    assert!(crossings_on(&PathData::default(), &[&across]).unwrap().is_empty());
}

#[test]
fn segments_that_share_an_anchor_still_cross_elsewhere() {
    // A straight segment, then a curve from its end that swings back across it near x = 17.4.
    let hook = SubPath::new(
        vec![Anchor::corner(pt(0.0, 0.0)), Anchor { h_out: pt(-50.0, 50.0), ..Anchor::corner(pt(100.0, 0.0)) }, Anchor::corner(pt(50.0, -50.0))],
        false,
    );
    let path = PathData::single(hook.clone());
    let places = crossings_on(&path, &[]).unwrap();
    assert_eq!(places.iter().map(|p| p.1).collect::<Vec<_>>(), [0, 1], "{places:?}");
    let x = hook.segment(0).eval(places[0].2).x;
    assert!(near(x, 17.4, 0.01), "{x}");
    assert!(hook.segment(1).eval(places[1].2).distance(pt(x, 0.0)) < 1e-3);
    // Split at Crossings finds it too, and neither counts the anchor the segments share.
    assert_eq!(crossings(&[&path], true).unwrap()[0], places);
    // The two segments of a closed subpath share both ends: a lens has no crossing.
    let lens = SubPath::new(
        vec![
            Anchor { h_out: pt(30.0, -40.0), h_in: pt(30.0, 40.0), ..Anchor::corner(pt(0.0, 0.0)) },
            Anchor { h_in: pt(70.0, -40.0), h_out: pt(70.0, 40.0), ..Anchor::corner(pt(100.0, 0.0)) },
        ],
        true,
    );
    assert!(crossings_on(&PathData::single(lens.clone()), &[]).unwrap().is_empty());
    assert!(crossings(&[&PathData::single(lens)], true).unwrap()[0].is_empty());
}

#[test]
fn segments_with_no_length_between_them_still_share_their_anchor() {
    // An open path with its middle anchor doubled, and a closed one whose last anchor sits on its
    // first: the segments either side of the one with no length meet there and don't cross.
    let doubled = PathData::single(line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 0.0), (100.0, 100.0)], false));
    let ring = PathData::single(line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (0.0, 0.0)], true));
    for p in [&doubled, &ring] {
        assert!(crossings_on(p, &[]).unwrap().is_empty(), "{:?}", crossings_on(p, &[]));
        assert!(crossings(&[p], true).unwrap()[0].is_empty(), "{:?}", crossings(&[p], true));
    }
    // A segment that crosses them elsewhere still does.
    let bow = PathData::single(line(&[(0.0, 0.0), (100.0, 100.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)], false));
    assert_eq!(crossings_on(&bow, &[]).unwrap().iter().map(|p| p.1).collect::<Vec<_>>(), [0, 3]);
}

#[test]
fn one_work_budget_bounds_several_calls_together() {
    // 1,000 segments in a straight row: 500,000 pairs a call, so 120 calls spend 60,000,000.
    let row: Vec<(f64, f64)> = (0..=1000).map(|i| (i as f64, 0.0)).collect();
    let path = PathData::single(line(&row, false));
    let mut work = Work::default();
    let calls = (0..200).take_while(|_| crossings_on_within(&path, &[], &mut work).is_some()).count();
    assert_eq!(calls, 120);
    assert!(crossings_on(&path, &[]).is_some(), "a call of its own has its own budget");
}

#[test]
fn work_done_once_can_be_drawn_again_from_another_budget() {
    let row: Vec<(f64, f64)> = (0..=1000).map(|i| (i as f64, 0.0)).collect();
    let path = PathData::single(line(&row, false));
    let start = Work::default();
    let mut work = start;
    crossings_on_within(&path, &[], &mut work).unwrap();
    let cost = work.spent_since(start);
    // Drawing a call's cost leaves what the call itself leaves, 120 times and no more.
    let mut again = Work::default();
    assert_eq!(again.draw(cost), Some(()));
    assert_eq!(again, work);
    let draws = (1..200).take_while(|_| again.draw(cost).is_some()).count();
    assert_eq!(draws, 119);
    let left = again;
    assert_eq!(again.draw(cost), None);
    assert_eq!(again, left, "a draw that fails takes nothing");
    // A twentieth of the budget pays for the call 6 times.
    assert_eq!((Work::share(0), Work::share(1)), (Work::default(), Work::default()));
    let mut part = Work::share(20);
    assert_eq!((0..200).take_while(|_| part.draw(cost).is_some()).count(), 6);
}

#[test]
fn a_segment_that_loops_over_itself_crosses_itself() {
    // One cubic that meets itself at t = 0.25 and t = 0.75.
    let looped = PathData::single(SubPath::new(
        vec![Anchor { h_out: pt(13.0 / 9.0, 1.0), ..Anchor::corner(pt(0.0, 0.0)) }, Anchor { h_in: pt(0.0, 1.0), ..Anchor::corner(pt(1.0, 0.0)) }],
        false,
    ));
    let places = crossings_on(&looped, &[]).unwrap();
    assert_eq!(places.len(), 2, "{places:?}");
    assert!(near(places[0].2, 0.25, 1e-9) && near(places[1].2, 0.75, 1e-9), "{places:?}");
    assert_eq!(crossings(&[&looped], true).unwrap()[0], places);
    assert!(crossings(&[&looped], false).unwrap()[0].is_empty());
    // Its two visits to that point divide it into three stretches, and the loop can go alone.
    let sp = &looped.subpaths[0];
    let three = spans(sp, &places.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>());
    assert_eq!(three.len(), 3, "{three:?}");
    let left = without_spans(sp, &three, &[false, true, false]).unwrap();
    assert_eq!(left.len(), 2);
    let x = sp.segment(0).eval(0.25);
    assert_eq!((left[0].anchors[0].p, left[1].anchors.last().unwrap().p), (pt(0.0, 0.0), pt(1.0, 0.0)));
    assert!(left[0].anchors.last().unwrap().p.distance(x) < 1e-3 && left[1].anchors[0].p.distance(x) < 1e-3);
    // The same loop squashed to a 10⁻¹² of its height.
    let flat = PathData::single(SubPath::new(
        vec![
            Anchor { h_out: pt(13.0 / 9.0, 1e-12), ..Anchor::corner(pt(0.0, 0.0)) },
            Anchor { h_in: pt(0.0, 1e-12), ..Anchor::corner(pt(1.0, 0.0)) },
        ],
        false,
    ));
    assert_eq!(crossings_on(&flat, &[]).unwrap().iter().map(|p| (p.2 * 4.0).round()).collect::<Vec<_>>(), [1.0, 3.0]);
    // An arch, an S and a cusp don't cross themselves.
    for (h1, h2) in [((0.0, 1.0), (1.0, 1.0)), ((0.3, 1.0), (0.7, -1.0)), ((1.0, 1.0), (0.0, 1.0))] {
        let c = PathData::single(SubPath::new(
            vec![Anchor { h_out: pt(h1.0, h1.1), ..Anchor::corner(pt(0.0, 0.0)) }, Anchor { h_in: pt(h2.0, h2.1), ..Anchor::corner(pt(1.0, 0.0)) }],
            false,
        ));
        assert!(crossings_on(&c, &[]).unwrap().is_empty(), "{h1:?} {h2:?}");
    }
    // Nor does a straight curve that doubles back along itself, at a slant.
    let back = PathData::single(SubPath::new(
        vec![Anchor { h_out: pt(1.6, 1.2), ..Anchor::corner(pt(0.0, 0.0)) }, Anchor { h_in: pt(-0.8, -0.6), ..Anchor::corner(pt(0.8, 0.6)) }],
        false,
    ));
    assert!(crossings_on(&back, &[]).unwrap().is_empty());
}

/// An open subpath of one segment with these control points.
fn cubic(p: [(f64, f64); 4]) -> SubPath {
    let [p0, p1, p2, p3] = p.map(|(x, y)| pt(x, y));
    SubPath::new(vec![Anchor { h_out: p1, ..Anchor::corner(p0) }, Anchor { h_in: p2, ..Anchor::corner(p3) }], false)
}

/// With handles 1e5 long, a loop's two visits to its crossing are 0.1 pt from the anchors, though their
/// parameters are less than 1e-6 from the ends.
#[test]
fn a_loop_that_crosses_itself_near_its_anchors_is_found_and_cut() {
    let sp = cubic([(-0.1, 0.0), (1e5, 1e5), (-1e5, 1e5), (0.1, 0.0)]);
    let path = PathData::single(sp.clone());
    let places = crossings_on(&path, &[]).unwrap();
    assert_eq!(crossings(&[&path], true).unwrap(), std::slice::from_ref(&places));
    // x is 0 where t (1 - t) = q with 3e5 q = 0.1 (1 - q), and y is 3e5 q there.
    let q = 0.1 / 300_000.1;
    let [(0, 0, s), (0, 0, t)] = places[..] else { panic!("two visits: {places:?}") };
    for (u, v) in [(s, 1.0 - s), (1.0 - t, t)] {
        assert!(near(u * v, q, 1e-12) && u < 1e-6, "{places:?}");
    }
    let x = pt(0.0, 3e5 * q);
    let at: Vec<(usize, f64)> = places.iter().map(|p| (p.1, p.2)).collect();
    let (cut, marks) = insert_at(&sp, &at);
    assert_eq!((cut.anchors.len(), marks), (4, BTreeSet::from([1, 2])));
    assert!([1, 2].iter().map(|&i| cut.anchors[i]).all(|a| a.p.distance(x) < 1e-6), "{cut:?}");
    let stretches = spans(&sp, &at);
    assert_eq!(stretches, [(0.0, s), (s, t), (t, 1.0)]);
    let ends = without_spans(&sp, &stretches, &[false, true, false]).unwrap();
    assert_eq!(ends.iter().map(|e| e.anchors.len()).collect::<Vec<_>>(), [2, 2]);
    assert!(ends[0].anchors[1].p.distance(x) < 1e-6 && ends[1].anchors[0].p.distance(x) < 1e-6, "{ends:?}");
}

/// A loop from a point back to it meets itself only at its ends, however long its handles are.
#[test]
fn a_loop_that_starts_and_ends_at_one_point_does_not_cross_itself() {
    for reach in [1.0, 1e5, 1e9] {
        for slant in [1.0, 1e-6, 1e-9] {
            let sp = cubic([(3.0, 7.0), (3.0 + reach, 7.0 + reach * slant), (3.0 - reach, 7.0 + reach), (3.0, 7.0)]);
            let thin = cubic([(3.0, 7.0), (3.0 + reach, 7.0 + reach * slant), (3.0 + reach, 7.0), (3.0, 7.0)]);
            for path in [sp, thin].map(PathData::single) {
                assert_eq!(crossings_on(&path, &[]), Some(vec![]), "{reach} {slant}");
                assert_eq!(crossings(&[&path], true), Some(vec![vec![]]), "{reach} {slant}");
            }
        }
    }
}

/// Places whose parameters are less than 1e-6 apart are one where the segment hardly moves between
/// them, and several where it goes on.
#[test]
fn places_close_in_parameter_are_one_only_where_they_are_one_point() {
    // x runs evenly from 0 to three times `reach`.
    let level = |reach: f64| cubic([(0.0, 0.0), (reach, 0.0), (2.0 * reach, 0.0), (3.0 * reach, 0.0)]);
    let at = [(0, 4e-7), (0, 0.5), (0, 0.5 + 4e-7), (0, 1.0 - 4e-7)];
    for (reach, anchors, marked, stretches) in [(1e6, 6, 4, 5), (100.0, 3, 3, 2), (1e-4, 3, 3, 1)] {
        let sp = level(reach);
        let (out, marks) = insert_at(&sp, &at);
        assert_eq!((out.anchors.len(), marks.len()), (anchors, marked), "{reach}");
        assert_eq!(spans(&sp, &at).len(), stretches, "{reach}");
    }
    // No length at all: the ends and one place between them.
    let point = cubic([(5.0, 5.0); 4]);
    assert_eq!(insert_at(&point, &at).0.anchors.len(), 3);
    assert_eq!(spans(&point, &at).len(), 1);
    // Lines across the long segment 0.6 pt from its ends, and two that are 0.6 pt apart.
    let long = PathData::single(level(1e6));
    let across = |x: f64| PathData::single(line(&[(x, -10.0), (x, 10.0)], false));
    let xs = [0.6, 1e6, 1e6 + 0.6, 3e6 - 0.6];
    let lines = xs.map(across);
    let places = crossings_on(&long, &lines.each_ref()).unwrap();
    assert_eq!(places.len(), 4, "{places:?}");
    for (place, x) in places.iter().zip(xs) {
        assert!(near(place.2 * 3e6, x, 1e-3), "{places:?}");
    }
    let all: Vec<&PathData> = std::iter::once(&long).chain(&lines).collect();
    assert_eq!(crossings(&all, false).unwrap()[0], places);
    // The same line twice is one place.
    assert_eq!(crossings_on(&long, &[&lines[1], &lines[1]]).unwrap().len(), 1);
}

/// Far from 0, where coordinates are rounded to 0.002 pt, a place on a short segment is still at its anchor.
#[test]
fn a_place_at_an_anchor_far_from_the_origin_adds_no_anchor() {
    for x in [0.0, 1e13] {
        let sp = cubic([(x, 0.0), (x, 3.0), (x, 7.0), (x, 10.0)]);
        let (out, marks) = insert_at(&sp, &[(0, 5e-7), (0, 1.0 - 5e-7)]);
        assert_eq!((out.anchors.len(), marks), (2, BTreeSet::from([0, 1])), "{x}");
    }
    // The segment starts far away and hardly moves beside its end.
    let mut sp = cubic([(1e13, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)]);
    for (t, anchor) in [(1.0 - 5e-7, 1), (5e-7, 0)] {
        let (out, marks) = insert_at(&sp, &[(0, t)]);
        assert_eq!((out.anchors.len(), marks), (2, BTreeSet::from([anchor])), "{t}");
        sp.reverse();
    }
}

/// A slide by less than 1e-6 of a long segment moves the anchor, and one on a short segment does not.
#[test]
fn a_small_slide_on_a_long_segment_moves_the_anchor() {
    for (reach, moved) in [(1e6, 1.2), (100.0, 0.0)] {
        // x runs evenly along the long segment, which comes after the anchor or before it.
        let mut after = line(&[(-100.0, 0.0), (0.0, 0.0), (3.0 * reach, 0.0)], false);
        after.anchors[1].h_out = pt(reach, 0.0);
        after.anchors[2].h_in = pt(2.0 * reach, 0.0);
        let mut before = after.clone();
        before.reverse();
        for (sp, t) in [(after, 4e-7), (before, -4e-7)] {
            let (out, _) = slide_anchor(&sp, 1, t).unwrap();
            assert_eq!(out.anchors.len(), 3, "{reach} {t}");
            assert!(out.anchors[1].p.distance(pt(moved, 0.0)) < 1e-6, "{reach} {t}: {:?}", out.anchors[1]);
            assert!([0, 2].iter().all(|&i| out.anchors[i].p == sp.anchors[i].p), "{reach} {t}");
        }
    }
}

/// The tangent is at 45° at the parameter 5e-7. That is a stop where it is 0.2 pt from the anchor, and it is the
/// anchor itself where it is 0.0002 pt away.
#[test]
fn a_stop_close_to_an_anchor_counts_where_the_anchor_can_slide_to_it() {
    for (size, stops_there) in [(1.0, true), (1e-3, false)] {
        let far = 1e5 * size;
        let mut after = line(&[(-far, 0.0), (0.0, 0.0), (-far, 2.0 * far)], false);
        after.anchors[1].h_out = pt(far, far - 0.2 * size);
        after.anchors[2].h_in = pt(0.0, 2.0 * far);
        let mut before = after.clone();
        before.reverse();
        for (sp, t) in [(after, 5e-7), (before, -5e-7)] {
            let stops = slide_stops(&sp, 1, 0.0);
            assert_eq!(stops.iter().any(|&s| near(s, t, 1e-9)), stops_there, "{size} {t}: {stops:?}");
            let (out, _) = slide_anchor(&sp, 1, t).unwrap();
            assert_eq!(out.anchors[1].p != sp.anchors[1].p, stops_there, "{size} {t}");
        }
    }
}

#[test]
fn a_nearly_level_endpoint_keeps_a_nearby_horizontal_tangent_stop() {
    let mut sp = line(&[(-10_000.0, 0.0), (0.0, 0.0), (30_000.0, -2.0)], false);
    sp.anchors[1].h_out = pt(10_000.0, 1e-6);
    sp.anchors[2].h_in = pt(20_000.0, -1.0);
    let stops = slide_stops(&sp, 1, 0.0);
    assert!(stops.iter().any(|&t| near(t, 5e-7, 1e-9)), "{stops:?}");
}

/// Between its ends, each curve has a tangent at a multiple of 45° at the parameters beside it and nowhere else.
/// They are the same places when the path runs the other way.
#[test]
fn stops_are_the_same_places_in_both_directions_of_a_path() {
    type Curve = [(f64, f64); 4];
    let (fast, slow) = (2f64.powi(30), 2f64.powi(-14));
    let (short, tiny) = (2f64.powi(-12), 2f64.powi(-20));
    let curves: [(&str, Curve, &[f64]); 10] = [
        ("a slope that changes almost evenly", [(0.0, 0.0), (100.0, -1.0), (200.0, -1.0), (400.0, 1e-14)], &[0.5]),
        ("level twice on a nearly level curve", [(0.0, 0.0), (1e6, 0.24999996), (2e6, -8e-8), (3e6, 0.24999988)], &[0.4998, 0.5002]),
        // The tangent is 0.2° from level in the middle, where it is very short.
        (
            "a sharp turn that almost reaches level",
            [(0.0, 0.0), (short, fast + tiny), (2.0 * short, 2.0 * tiny), (3.0 * short, fast + 3.0 * tiny)],
            &[0.499_999_762, 0.500_000_238],
        ),
        ("level in the middle of a nearly level curve", [(0.0, 0.0), (1e6, 6.25e-8), (2e6, 6.25e-8), (3e6, 0.0)], &[0.5]),
        // The tangent turns from upright to 27° and back within 1e-6 of the middle, and is at 45° on the way.
        (
            "a sharp turn that does not reach level",
            [(0.0, 0.0), (2.0 * slow, fast + slow), (4.0 * slow, 2.0 * slow), (6.0 * slow, fast + 3.0 * slow)],
            &[0.499_999_880_8, 0.500_000_119_2],
        ),
        ("two close together half way along", [(0.0, 0.0), (100.0, 65.0), (200.0, 1.0), (300.0, 64.0)], &[0.5, 0.5078125]),
        ("level without a change of slope", [(0.0, 0.0), (100.0, 25.0), (200.0, 0.0), (300.0, 25.0)], &[0.5]),
        ("close to an anchor without a handle", [(0.0, 0.0), (0.0, 0.0), (1000.0, -1.0), (2000.0, 197.0)], &[0.01]),
        ("a cusp half way along", [(0.0, 0.0), (100.0, 100.0), (0.0, 100.0), (100.0, 0.0)], &[]),
        ("back and forth on a level line", [(0.0, 0.0), (300.0, 0.0), (-200.0, 0.0), (100.0, 0.0)], &[]),
    ];
    for (name, [from, h_out, h_in, to], expected) in curves {
        let mut after = line(&[(-100.0, 0.0), from, to], false);
        after.anchors[1].h_out = pt(h_out.0, h_out.1);
        after.anchors[2].h_in = pt(h_in.0, h_in.1);
        let mut before = after.clone();
        before.reverse();
        let back: Vec<f64> = expected.iter().rev().map(|t| -t).collect();
        for (sp, expected) in [(after, expected), (before, back.as_slice())] {
            for base in [-45.0, 0.0, 45.0] {
                let stops = slide_stops(&sp, 1, base);
                assert_eq!(stops.len(), expected.len(), "{name}, {base}°: {stops:?}");
                assert!(stops.iter().zip(expected).all(|(&s, &t)| near(s, t, 1e-9)), "{name}, {base}°: {stops:?}");
            }
        }
    }
}

/// Bases that are whole turns apart give the same stops.
#[test]
fn equivalent_base_angles_keep_the_same_tangent_stops() {
    let mut sp = line(&[(-10_000.0, 0.0), (0.0, 0.0), (30_000.0, 50_000.0)], false);
    sp.anchors[1].h_out = pt(10_000.0, 0.0);
    sp.anchors[2].h_in = pt(20_000.0, 0.0);

    let stops = slide_stops(&sp, 1, 0.0);
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert!(stops[0] > 1e-6, "{stops:?}");
    for base in [360.0, 360_000.0] {
        assert_eq!(slide_stops(&sp, 1, base), stops, "{base}°");
    }
}

/// The tangent is level at both ends of the curve and at no multiple of 45° between them, so there is no stop,
/// however far the curve goes beside the anchor.
#[test]
fn the_tangent_at_an_anchor_is_no_stop() {
    for far in [100.0, 1e11] {
        let mut after = line(&[(-far, 0.0), (0.0, 0.0), (3.0 * far, -far)], false);
        after.anchors[1].h_out = pt(far, 0.0);
        after.anchors[2].h_in = pt(2.0 * far, -far);
        let mut before = after.clone();
        before.reverse();
        for sp in [after, before] {
            assert_eq!(slide_stops(&sp, 1, 0.0), Vec::<f64>::new(), "{far}");
        }
    }
}

#[test]
fn spans_divide_a_subpath_at_its_places() {
    let open = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)], false);
    assert_eq!(spans(&open, &[]), [(0.0, 2.0)]);
    assert_eq!(spans(&open, &[(1, 0.5), (0, 0.25)]), [(0.0, 0.25), (0.25, 1.5), (1.5, 2.0)]);
    // Places at an open end, off the subpath, or twice at one point, add no stretch.
    assert_eq!(spans(&open, &[(0, 0.0), (1, 1.0), (7, 0.5), (0, 0.5), (0, 0.5 + 1e-9), (0, f64::NAN)]), [(0.0, 0.5), (0.5, 2.0)]);
    // A place at an anchor is the same from either segment.
    assert_eq!(spans(&open, &[(0, 1.0), (1, 0.0)]), [(0.0, 1.0), (1.0, 2.0)]);
    let ring = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    assert_eq!(spans(&ring, &[]), [(0.0, 4.0)]);
    assert_eq!(spans(&ring, &[(1, 0.5)]), [(1.5, 5.5)], "one place: from it round to it again");
    assert_eq!(spans(&ring, &[(3, 0.5), (0, 0.5)]), [(0.5, 3.5), (3.5, 4.5)]);
    // The closing segment's end is the first anchor.
    assert_eq!(spans(&ring, &[(3, 1.0), (0, 0.0), (2, 0.0)]), [(0.0, 2.0), (2.0, 4.0)]);
    assert!(spans(&SubPath::new(vec![Anchor::corner(pt(1.0, 1.0))], false), &[(0, 0.5)]).is_empty());
    // Which stretch a place is on: the one that starts there, the last one at an open end.
    let three = spans(&open, &[(1, 0.5), (0, 0.25)]);
    assert_eq!(span_at(&open, &three, 0, 0.1), Some(0));
    assert_eq!(span_at(&open, &three, 0, 0.25), Some(1));
    assert_eq!(span_at(&open, &three, 1, 1.0), Some(2));
    assert_eq!(span_at(&open, &three, 0, f64::NAN), None);
    let two = spans(&ring, &[(3, 0.5), (0, 0.5)]);
    assert_eq!((span_at(&ring, &two, 0, 0.25), span_at(&ring, &two, 3, 0.75), span_at(&ring, &two, 2, 0.0)), (Some(1), Some(1), Some(0)));
    // The closing segment's end is the first anchor: on the stretch that starts there, or runs through it.
    let at_first = spans(&ring, &[(0, 0.0), (2, 0.0)]);
    assert_eq!((span_at(&ring, &at_first, 3, 1.0), span_at(&ring, &at_first, 0, 0.0)), (Some(0), Some(0)));
    assert_eq!((span_at(&ring, &two, 3, 1.0), span_at(&ring, &spans(&ring, &[]), 3, 1.0)), (Some(1), Some(0)));
}

#[test]
fn a_subpath_without_some_stretches_keeps_the_rest_as_it_was() {
    // An open line of three segments, crossed twice on its middle one: the middle stretch goes.
    let open = line(&[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0), (300.0, 0.0)], false);
    let three = spans(&open, &[(1, 0.25), (1, 0.75)]);
    let left = without_spans(&open, &three, &[false, true, false]).unwrap();
    let xs = |sp: &SubPath| sp.anchors.iter().map(|a| a.p.x).collect::<Vec<_>>();
    // A straight segment's parameter doesn't run evenly along it: the cuts are where it puts them.
    let (q1, q3) = (open.segment(1).eval(0.25).x, open.segment(1).eval(0.75).x);
    assert!(100.0 < q1 && q1 < q3 && q3 < 200.0);
    assert_eq!(left.iter().map(xs).collect::<Vec<_>>(), [vec![0.0, 100.0, q1], vec![q3, 200.0, 300.0]]);
    assert!(left.iter().all(|p| !p.closed && p.anchors.iter().all(|a| a.h_in == a.p && a.h_out == a.p)), "straight pieces have no handles");
    // Nothing marked: unchanged. All marked: nothing left. An end stretch: one piece.
    assert!(without_spans(&open, &three, &[false, false, false]).is_none());
    assert!(without_spans(&open, &three, &[]).is_none());
    assert_eq!(without_spans(&open, &three, &[true, true, true]), Some(vec![]));
    assert_eq!(without_spans(&open, &three, &[true, false, false]).unwrap().iter().map(xs).collect::<Vec<_>>(), [vec![q1, 200.0, 300.0]]);
    // Stretches left side by side stay one piece with no anchor where they meet.
    let four = spans(&open, &[(0, 0.5), (1, 0.5), (2, 0.5)]);
    assert_eq!(
        without_spans(&open, &four, &[false, false, false, true]).unwrap().iter().map(xs).collect::<Vec<_>>(),
        [vec![0.0, 100.0, 200.0, 250.0]]
    );
    // A closed square that loses a stretch opens, and its first anchor stays inside the piece.
    let ring = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    let two = spans(&ring, &[(1, 0.5), (2, 0.5)]);
    let open_ring = without_spans(&ring, &two, &[true, false]).unwrap();
    assert_eq!(open_ring.len(), 1);
    let pts: Vec<Point> = open_ring[0].anchors.iter().map(|a| a.p).collect();
    assert_eq!(pts, [pt(50.0, 100.0), pt(0.0, 100.0), pt(0.0, 0.0), pt(100.0, 0.0), pt(100.0, 50.0)]);
    assert!(!open_ring[0].closed);
    // The same when the removed stretch is the one through the first anchor.
    let through = without_spans(&ring, &two, &[false, true]).unwrap();
    assert_eq!(through[0].anchors.iter().map(|a| a.p).collect::<Vec<_>>(), [pt(100.0, 50.0), pt(100.0, 100.0), pt(50.0, 100.0)]);
    // Three places: the two stretches left on both sides of the first anchor are one piece through it.
    let three = spans(&ring, &[(0, 0.5), (1, 0.5), (2, 0.5)]);
    assert_eq!(three, [(0.5, 1.5), (1.5, 2.5), (2.5, 4.5)]);
    let around = without_spans(&ring, &three, &[false, true, false]).unwrap();
    assert_eq!(around.len(), 1, "{around:?}");
    let pts: Vec<Point> = around[0].anchors.iter().map(|a| a.p).collect();
    assert_eq!(pts, [pt(50.0, 100.0), pt(0.0, 100.0), pt(0.0, 0.0), pt(100.0, 0.0), pt(100.0, 50.0)]);
    // A closed subpath with one place loses all of itself.
    assert_eq!(without_spans(&ring, &spans(&ring, &[(0, 0.5)]), &[true]), Some(vec![]));
}

#[test]
fn a_slice_of_a_curve_keeps_its_shape_and_the_anchors_it_runs_through() {
    let mut circle = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    for i in 0..4 {
        auto_smooth(&mut circle, i, SMOOTH_RATIO);
    }
    let piece = slice(&circle, (0.5, 2.5));
    assert_eq!(piece.anchors.len(), 4);
    assert!(!piece.closed);
    // Its ends are corners with the handle off the piece retracted; the anchors between stay smooth, and
    // the whole segment between them keeps its handles.
    assert_eq!((piece.anchors[0].kind, piece.anchors[3].kind), (AnchorKind::Corner, AnchorKind::Corner));
    assert_eq!((piece.anchors[0].h_in, piece.anchors[3].h_out), (piece.anchors[0].p, piece.anchors[3].p));
    assert_eq!((piece.anchors[1].p, piece.anchors[2].p), (circle.anchors[1].p, circle.anchors[2].p));
    assert_eq!((piece.anchors[1].h_out, piece.anchors[2].h_in), (circle.anchors[1].h_out, circle.anchors[2].h_in));
    assert_eq!((piece.anchors[1].kind, piece.anchors[2].kind), (AnchorKind::Smooth, AnchorKind::Smooth));
    // Every point of the piece is on the circle's outline.
    for i in 0..piece.segment_count() {
        for k in 0..=8 {
            let p = piece.segment(i).eval(k as f64 / 8.0);
            let d = PathData::single(circle.clone()).nearest(p).unwrap().4;
            assert!(d < 1e-6, "{p:?} is {d} off");
        }
    }
    assert!(near(length(&piece), length(&circle) / 2.0, 1e-3));
    // No length, backwards or not finite: nothing.
    assert!(slice(&circle, (1.0, 1.0)).anchors.is_empty());
    assert!(slice(&circle, (2.0, 1.0)).anchors.is_empty());
    assert!(slice(&circle, (f64::NAN, 1.0)).anchors.is_empty());
}

#[test]
fn an_open_end_a_hair_off_another_path_still_meets_it() {
    // A bow from (0, 0) to (100, 100), and where a line across at y = 50 crosses it.
    let bow = PathData::single(SubPath::new(
        vec![Anchor { h_out: pt(0.0, 55.0), ..Anchor::corner(pt(0.0, 0.0)) }, Anchor { h_in: pt(45.0, 100.0), ..Anchor::corner(pt(100.0, 100.0)) }],
        false,
    ));
    let across = PathData::single(line(&[(-50.0, 50.0), (150.0, 50.0)], false));
    let at = crossings_on(&across, &[&bow]).unwrap();
    assert_eq!(at.len(), 1);
    let p = across.subpaths[0].segment(0).eval(at[0].2);
    // A line ending 0.00005 pt short of the bow, or past it, as a line cut where the bow crosses it
    // can: the bow is crossed there, on both searches.
    let on_bow = |l: &PathData| crossings_on(&bow, &[l]).unwrap().iter().map(|q| bow.subpaths[0].segment(q.1).eval(q.2)).collect::<Vec<_>>();
    for off in [-5e-5, 5e-5] {
        let stub = PathData::single(line(&[(-50.0, 50.0), (p.x + off, 50.0)], false));
        let found = on_bow(&stub);
        assert!(found.len() == 1 && found[0].distance(p) < 1e-3, "{off}: {found:?}");
        let both = crossings(&[&stub, &bow], false).unwrap();
        assert_eq!((both[0].len(), both[1].len()), (1, 1), "{off}: {both:?}");
    }
    // 0.01 pt short is not on it.
    assert!(on_bow(&PathData::single(line(&[(-50.0, 50.0), (p.x - 0.01, 50.0)], false))).is_empty());
    // The bow's own open end 0.00005 pt short of an upright meets it there.
    let upright = PathData::single(line(&[(100.00005, 50.0), (100.00005, 150.0)], false));
    let found = crossings_on(&upright, &[&bow]).unwrap();
    assert!(found.len() == 1 && near(upright.subpaths[0].segment(0).eval(found[0].2).y, 100.0, 1e-3), "{found:?}");
    // Two ends that each stop 0.0009 pt short of a corner lie 0.0013 pt apart: they don't meet.
    let flat = PathData::single(line(&[(0.0, 0.0), (99.9991, 0.0)], false));
    let post = PathData::single(line(&[(100.0, 0.0009), (100.0, 50.0)], false));
    assert!(crossings_on(&flat, &[&post]).unwrap().is_empty() && crossings_on(&post, &[&flat]).unwrap().is_empty());
    // Two ends that each stop 0.0004 pt short of a corner lie 0.0006 pt apart: they meet.
    let flat = PathData::single(line(&[(0.0, 0.0), (99.9996, 0.0)], false));
    let post = PathData::single(line(&[(100.0, 0.0004), (100.0, 50.0)], false));
    assert_eq!((crossings_on(&flat, &[&post]).unwrap().len(), crossings_on(&post, &[&flat]).unwrap().len()), (1, 1));
    // A level line that crosses a quarter circle near its top, where the two meet at under 3
    // degrees, cut 0.0015 pt short along its length: its end lies under 0.0001 pt from the arc and
    // meets it there.
    use kurbo::ParamCurveNearest;
    let arc = PathData::single(quarter());
    let level = PathData::single(line(&[(50.0, 99.9), (-50.0, 99.9)], false));
    let at = crossings_on(&level, &[&arc]).unwrap();
    assert_eq!(at.len(), 1);
    let end = level.subpaths[0].segment(0).eval(at[0].2) + Vec2::new(0.0015, 0.0);
    assert!(arc.subpaths[0].segment(0).nearest(end, 1e-12).distance_sq.sqrt() < 1e-4);
    let stub = PathData::single(line(&[(50.0, 99.9), (end.x, end.y)], false));
    let found = crossings_on(&arc, &[&stub]).unwrap();
    assert!(found.len() == 1 && arc.subpaths[0].segment(0).eval(found[0].2).distance(end) < 1e-3, "{found:?}");
    assert_eq!(crossings(&[&stub, &arc], false).unwrap().iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
    // A corner of a closed path as near a line is not an open end: it doesn't reach the line.
    let wedge = PathData::single(line(&[(180.0, 0.0), (220.0, 0.0), (200.0, 49.99995)], true));
    let floor = PathData::single(line(&[(150.0, 50.0), (250.0, 50.0)], false));
    assert!(crossings_on(&floor, &[&wedge]).unwrap().is_empty() && crossings_on(&wedge, &[&floor]).unwrap().is_empty());
}
