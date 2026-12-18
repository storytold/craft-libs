//! [`try_split_at_crossings`]: every edge cut where paths cross or meet, an open path kept open.

use craft_geom::{Anchor, FillRule, PathData, Point, SubPath};
use craft_pathops::*;
use kurbo::Shape as _;

const EO: FillRule = FillRule::EvenOdd;

fn poly(pts: &[(f64, f64)], closed: bool) -> PathData {
    PathData::single(SubPath::polyline(&pts.iter().map(|&(x, y)| Point::new(x, y)).collect::<Vec<_>>(), closed))
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> PathData {
    poly(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], true)
}

fn shapes(paths: &[PathData]) -> Vec<Shape> {
    paths.iter().enumerate().map(|(i, p)| Shape::new(p.clone(), EO, i as u64)).collect()
}

fn split(paths: &[PathData]) -> Vec<Shape> {
    try_split_at_crossings(&shapes(paths), DEFAULT_PRECISION).unwrap()
}

/// The pieces, each an open path of one subpath.
fn pieces(made: &[Shape]) -> Vec<&SubPath> {
    let all: Vec<&SubPath> = made.iter().flat_map(|s| &s.path.subpaths).collect();
    assert!(all.iter().all(|sp| !sp.closed), "a piece of an edge is open: {made:?}");
    all
}

fn length(made: &[Shape]) -> f64 {
    made.iter().map(|s| s.path.to_bezpath().perimeter(1e-9)).sum()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// A star of 2,001 points whose every edge crosses most of the others.
fn star() -> PathData {
    let n = 2001_u32;
    let pts: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from((1000 * i) % n) / f64::from(n);
            (5.0 + 5.0 * a.cos(), 5.0 + 5.0 * a.sin())
        })
        .collect();
    poly(&pts, true)
}

/// Two lines that cross are cut where they cross, into four pieces as long as they are; neither
/// gains a closing edge back to its start.
#[test]
fn open_paths_that_cross_are_cut_at_the_crossing_and_keep_no_closing_edge() {
    let made = split(&[poly(&[(-1.0, 0.0), (1.0, 0.0)], false), poly(&[(0.0, -1.0), (0.0, 1.0)], false)]);
    assert_eq!(pieces(&made).len(), 4, "{made:?}");
    assert!(close(length(&made), 4.0), "{}", length(&made));
}

/// A line across a square cuts it at both sides and is cut there itself: the square in two, the line
/// in three.
#[test]
fn a_line_across_a_closed_path_cuts_it_and_is_cut() {
    let made = split(&[rect(0.0, 0.0, 2.0, 2.0), poly(&[(-1.0, 1.0), (3.0, 1.0)], false)]);
    assert_eq!(pieces(&made).len(), 5, "{made:?}");
    assert!(close(length(&made), 8.0 + 4.0), "{}", length(&made));
}

/// A line that ends on the middle of another cuts it there: three pieces.
#[test]
fn a_line_that_ends_on_another_cuts_it() {
    let made = split(&[poly(&[(0.0, 0.0), (4.0, 0.0)], false), poly(&[(2.0, 0.0), (2.0, 2.0)], false)]);
    assert_eq!(pieces(&made).len(), 3, "{made:?}");
    assert!(close(length(&made), 6.0), "{}", length(&made));
}

/// Closed paths are cut where they cross: two overlapping squares into four pieces, as long as both.
#[test]
fn closed_paths_are_cut_where_they_cross() {
    let made = split(&[rect(0.0, 0.0, 2.0, 2.0), rect(1.0, 1.0, 3.0, 3.0)]);
    assert_eq!(pieces(&made).len(), 4, "{made:?}");
    assert!(close(length(&made), 16.0), "{}", length(&made));
}

/// No shapes, no pieces; a coordinate that is not a number is an error, not an empty result.
#[test]
fn nothing_gives_no_pieces_and_a_coordinate_that_is_not_a_number_is_an_error() {
    assert_eq!(try_split_at_crossings(&[], DEFAULT_PRECISION), Ok(Vec::new()));
    let mut bad = poly(&[(0.0, 0.0), (1.0, 1.0)], false);
    bad.subpaths[0].anchors[1].p.x = f64::NAN;
    let inputs = shapes(&[rect(0.0, 0.0, 2.0, 2.0), bad]);
    assert_eq!(try_split_at_crossings(&inputs, DEFAULT_PRECISION), Err(PathOpsError::NonFinite));
}

/// Paths past the limits are refused.
#[test]
fn paths_past_the_limits_are_refused() {
    let inputs = shapes(&[star(), poly(&[(-1.0, 5.0), (11.0, 5.0)], false)]);
    let low = Limits::default().with_sweep_work(2_000_000);
    assert_eq!(with_limits(low, || try_split_at_crossings(&inputs, DEFAULT_PRECISION)), Err(PathOpsError::TooComplex));
}

/// A circle drawn as two open halves, crossed by a line: each half is cut only where the line crosses
/// it, not where it runs level at its top, where the planar map of an open path has a junction of its
/// own (its way out and its way back part a hair there).
#[test]
fn an_open_arc_is_cut_only_where_another_path_meets_it() {
    let k = 0.552_284_749_830_793_6;
    let anchor = |x: f64, y: f64, hin: (f64, f64), hout: (f64, f64)| {
        Anchor::with_handles(Point::new(x, y), Point::new(hin.0, hin.1), Point::new(hout.0, hout.1))
    };
    let lower = PathData::single(SubPath::new(
        vec![anchor(1.0, 0.0, (1.0, 0.0), (1.0, k)), anchor(0.0, 1.0, (k, 1.0), (-k, 1.0)), anchor(-1.0, 0.0, (-1.0, k), (-1.0, 0.0))],
        false,
    ));
    let upper = PathData::single(SubPath::new(
        vec![anchor(-1.0, 0.0, (-1.0, 0.0), (-1.0, -k)), anchor(0.0, -1.0, (-k, -1.0), (k, -1.0)), anchor(1.0, 0.0, (1.0, -k), (1.0, 0.0))],
        false,
    ));
    let made = split(&[lower, upper, poly(&[(-2.0, 0.25), (2.0, 0.25)], false)]);
    // The lower half in three, the upper half whole, the line in three.
    assert_eq!(pieces(&made).len(), 7, "{made:?}");
}
