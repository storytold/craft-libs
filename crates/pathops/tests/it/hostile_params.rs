//! Absurd but finite or non-finite numeric parameters: no panic, hang or runaway allocation.

use craft_geom::{PathData, Point, SubPath, signed_area};
use craft_pathops::*;

const HOSTILE: [f64; 9] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.0, 1e-300, 1e300, -1e300, f64::MAX];

fn square() -> PathData {
    PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)], true))
}

fn zigzag() -> PathData {
    let pts: Vec<Point> = (0..40).map(|i| Point::new(i as f64 * 3.0, if i % 2 == 0 { 0.0 } else { 7.0 })).collect();
    PathData::single(SubPath::polyline(&pts, false))
}

#[test]
fn edit_functions_survive_hostile_numbers() {
    for paths in [square(), zigzag()] {
        for &v in &HOSTILE {
            let _ = simplify(&paths, v);
            let _ = simplify_with(&paths, &SimplifyOptions { tolerance: v, corner_angle_deg: v, straight_lines: false, ..Default::default() });
            let _ = simplify_with(&paths, &SimplifyOptions { tolerance: 0.5, corner_angle_deg: v, straight_lines: true, ..Default::default() });
            let _ = smooth(&paths, v);
            let _ = smooth_level(&paths, v);
            let _ = remove_redundant_points(&paths, v);
            let _ = join(&[paths.clone(), zigzag()], v);
            let _ = simplify_level_tolerance(v);
            let _ = auto_simplify_level(v);
        }
    }
}

/// A stroke width of 1e200 or more with round joins used to panic inside the sweep (`Left == Ish`).
#[test]
fn stroke_and_offset_survive_hostile_numbers() {
    for paths in [square(), zigzag()] {
        for &w in &HOSTILE {
            for &m in &[f64::NAN, 0.0, 1.0, 1e300] {
                for join in [Join::Miter, Join::Round, Join::Bevel] {
                    for cap in [Cap::Butt, Cap::Round] {
                        let _ = outline_stroke(&paths, w, cap, join, m);
                    }
                    let _ = offset_path(&paths, w, join, m);
                }
            }
        }
    }
}

#[test]
fn stroke_regions_survive_malformed_outlines() {
    use kurbo::PathEl::{ClosePath, CurveTo, LineTo, QuadTo};
    use kurbo::{BezPath, Rect, Shape as _};

    let square = square().to_bezpath();
    let elsewhere = Rect::new(20.0, 0.0, 30.0, 10.0).to_path(0.0);
    let leading_close = [&[ClosePath], square.elements()].concat();
    let trailing_line = [square.elements(), &[LineTo((12.0, 0.0).into())]].concat();
    // Each outline with the least area that its region has.
    let cases: &[(&[kurbo::PathEl], f64)] = &[
        (&[ClosePath], 0.0),
        (&leading_close, 100.0),
        (&[LineTo((1.0, 0.0).into())], 0.0),
        (&[QuadTo((0.0, 1.0).into(), (1.0, 0.0).into())], 0.0),
        (&[CurveTo((0.0, 1.0).into(), (1.0, 1.0).into(), (1.0, 0.0).into())], 0.0),
        (&trailing_line, 100.0),
    ];

    for &(elements, least) in cases {
        let mut outline = BezPath::new();
        outline.extend(elements.iter().copied());
        let outlines = [outline, elsewhere.clone()];
        for (inputs, least) in [(&outlines[..1], least), (&outlines[..], least + signed_area(&elsewhere))] {
            let region = stroke_region(inputs);
            assert_eq!(region, try_stroke_region(inputs).unwrap(), "{elements:?}");
            let area = signed_area(&region.to_bezpath()).abs();
            assert!(area >= least - 1e-6, "{elements:?}: {area}");
        }
    }
}

/// A segment this long put kurbo's arc-length solver past the precision of a float: with an absolute
/// accuracy it never returned. Each operation that finds a point by its distance along a curve.
#[test]
fn distances_along_very_long_segments_are_found() {
    use craft_pathops::addons::pathtools::{AnchorSpacing, DashSpec, ExtendMode, SegmentKind, add_anchors, add_points, divide_dashes, extend_open};
    let line = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(2e10, 0.0)], false);
    let (added, _) = add_points(&line, None, 3);
    assert_eq!(added.anchors.len(), 5);
    let spaced = add_anchors(&line, SegmentKind::All, AnchorSpacing::Count(3), 10, 10).unwrap();
    assert_eq!(spaced.anchors.len(), 5);
    let shorter = extend_open(&line, false, -5e9, ExtendMode::Straight).unwrap();
    assert!((shorter.anchors[1].p.x - 1.5e10).abs() < 1.0);
    let dashes = divide_dashes(&line, None, DashSpec { dash: 5e9, gap: 0.0, fit: false }, 100).unwrap();
    assert_eq!(dashes.len(), 4);
}

/// Outline cuts each piece at its middle by length; near the top of the sweep's range that is a
/// curve of about 1e11.
#[test]
fn outline_of_very_large_shapes_answers() {
    use craft_geom::{FillRule, Rect, shapes};
    let s = 1e11;
    let a = Shape::new(shapes::ellipse(Rect::new(0.0, 0.0, s, s)), FillRule::NonZero, 0);
    let b = Shape::new(shapes::ellipse(Rect::new(s / 2.0, s / 2.0, 1.5 * s, 1.5 * s)), FillRule::NonZero, 1);
    assert!(!pathfinder(PathfinderOp::Outline, &[a, b]).is_empty());
}

/// Counts whose product overflows, or that ask for more cells than anyone could use, give none.
#[test]
fn split_into_grid_refuses_absurd_counts() {
    let r = craft_geom::Rect::new(0.0, 0.0, 100.0, 100.0);
    for (rows, cols) in [(1 << 31, 1 << 31), (usize::MAX, 2), (1 << 33, 1 << 33), (MAX_GRID_CELLS, 2)] {
        assert!(split_into_grid(r, rows, cols, (0.0, 0.0)).is_empty(), "{rows} x {cols}");
    }
    assert_eq!(split_into_grid(r, 500, 500, (0.0, 0.0)).len(), MAX_GRID_CELLS);
}

/// Handles far enough out made kurbo size a buffer past what any machine has. A point found for such
/// a shape is a place in it.
#[test]
fn interior_point_of_a_far_out_shape_does_not_panic() {
    use craft_geom::{Affine, Rect, shapes};
    let mut path = shapes::ellipse(Rect::new(0.0, 0.0, 10.0, 10.0));
    path.transform(Affine::scale(1e154));
    let bounds = path.bounds().unwrap();
    assert!(interior_point(&path).is_none_or(|p| bounds.contains(p)));
}

/// A cubic whose control points lie near the largest float has finite bounds, but points on it
/// overflow; with a loose end elsewhere the gap search still answers.
#[test]
fn gap_search_over_a_cubic_near_the_largest_float_answers() {
    use craft_geom::{Anchor, FillRule};
    let big = f64::MAX / 2.0;
    let (p0, p1, p2, p3) = (Point::new(-big, -big), Point::new(big, big), Point::new(big, -big), Point::new(-big, big));
    let cubic = SubPath::new(vec![Anchor::with_handles(p0, p0, p1), Anchor::with_handles(p3, p2, p3)], false);
    let line = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(1.0, 0.0)], false);
    let shapes = [Shape::new(PathData::single(cubic), FillRule::NonZero, 0), Shape::new(PathData::single(line), FillRule::NonZero, 1)];
    let _ = find_gaps(&shapes, 1.0);
    let _ = try_find_gaps(&shapes, 1.0);
}

/// A gap far smaller than the rounding of a point far out: the grid's finest cells are so narrow
/// that no level is wide enough for the point.
#[test]
fn gap_search_with_a_gap_below_the_rounding_of_the_art_answers() {
    use craft_geom::FillRule;
    let p = Point::new(1e100, 1e100);
    let shapes = [Shape::new(PathData::single(SubPath::polyline(&[p, p], false)), FillRule::NonZero, 0)];
    let _ = find_gaps(&shapes, 1e-250);
    let _ = try_find_gaps(&shapes, 1e-250);
}

/// A stretch starting this far along counted segments one by one, past the end of `usize`.
#[test]
fn a_stretch_far_past_the_end_is_empty() {
    use craft_pathops::addons::pathtools::slice;
    let sp = craft_geom::shapes::ellipse(craft_geom::Rect::new(0.0, 0.0, 10.0, 10.0)).subpaths.remove(0);
    for span in [(1.9e19, 4e19), (1e15, 2e15)] {
        assert!(slice(&sp, span).anchors.is_empty(), "{span:?}");
    }
    assert!(!slice(&sp, (0.5, 1.5)).anchors.is_empty());
}
