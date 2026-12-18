//! The limits an operation runs within ([`Limits`], [`with_limits`]): past them it is refused as
//! [`PathOpsError::TooComplex`], within them it gives what it gives without them.

use craft_geom::{FillRule, PathData, Point, SubPath};
use craft_pathops::*;

const EO: FillRule = FillRule::EvenOdd;

fn poly(pts: &[(f64, f64)], closed: bool) -> PathData {
    PathData::single(SubPath::polyline(&pts.iter().map(|&(x, y)| Point::new(x, y)).collect::<Vec<_>>(), closed))
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> PathData {
    poly(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], true)
}

/// `n` bars across and `n` down, every bar across crossing every bar down.
fn grid(n: u32) -> Vec<PathData> {
    let length = f64::from(n) * 0.2;
    (0..n)
        .flat_map(|i| {
            let at = f64::from(i) * 0.2;
            [rect(0.0, at, length, at + 0.1), rect(at, 0.0, at + 0.1, length)]
        })
        .collect()
}

/// A star of 2,001 points, each joined to the point 1,000 round from it, so that every edge crosses
/// most of the others: about two million crossings. Unbounded, its union swept for about half a
/// minute and took 3.4 GB.
fn star(closed: bool) -> PathData {
    let n = 2001_u32;
    let pts: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from((1000 * i) % n) / f64::from(n);
            (5.0 + 5.0 * a.cos(), 5.0 + 5.0 * a.sin())
        })
        .collect();
    poly(&pts, closed)
}

/// Limits a star of 2,001 points is far past and a grid of 30 by 30 bars is within.
fn low() -> Limits {
    Limits::default().with_sweep_work(2_000_000)
}

#[test]
fn a_union_past_the_sweep_work_limit_is_refused_and_within_it_is_made() {
    let bars = grid(30);
    let inputs: Vec<(&PathData, FillRule)> = bars.iter().map(|p| (p, EO)).collect();
    let made = try_unite_all_with(&inputs, DEFAULT_PRECISION).unwrap();
    assert_eq!(made.subpaths.len(), 29 * 29 + 1, "the outline and the holes between the bars");
    let starved = Limits::default().with_sweep_work(1_000);
    assert_eq!(with_limits(starved, || try_unite_all_with(&inputs, DEFAULT_PRECISION)), Err(PathOpsError::TooComplex));
    let again = with_limits(low(), || try_unite_all_with(&inputs, DEFAULT_PRECISION)).unwrap();
    assert_eq!(again.subpaths.len(), made.subpaths.len());
}

#[test]
fn a_union_past_the_sweep_output_limit_is_refused() {
    let bars = grid(30);
    let inputs: Vec<(&PathData, FillRule)> = bars.iter().map(|p| (p, EO)).collect();
    let small = Limits::default().with_sweep_output(100);
    assert_eq!(with_limits(small, || try_unite_all_with(&inputs, DEFAULT_PRECISION)), Err(PathOpsError::TooComplex));
}

#[test]
fn a_union_of_more_elements_than_the_limit_is_refused() {
    let bars = grid(30);
    let inputs: Vec<(&PathData, FillRule)> = bars.iter().map(|p| (p, EO)).collect();
    let few = Limits::default().with_elements(100);
    assert_eq!(with_limits(few, || try_unite_all_with(&inputs, DEFAULT_PRECISION)), Err(PathOpsError::TooComplex));
    assert!(try_unite_all_with(&inputs, DEFAULT_PRECISION).is_ok(), "the limits before are given back");
}

/// Every operation that sweeps is held to the limits: the star is refused by each, where unbounded
/// each swept for 20 to 30 seconds and took 2.7 to 4.5 GB.
#[test]
fn every_sweeping_operation_refuses_a_star_past_the_limits() {
    let star = star(true);
    let square = rect(4.0, 4.0, 6.0, 6.0);
    with_limits(low(), || {
        assert_eq!(try_area(&star, EO), Err(PathOpsError::TooComplex), "area");
        assert_eq!(try_normalize(&star, EO).err(), Some(PathOpsError::TooComplex), "normalize");
        assert_eq!(try_unite_all_with(&[(&star, EO), (&square, EO)], DEFAULT_PRECISION).err(), Some(PathOpsError::TooComplex), "union");
        assert_eq!(try_boolean(&star, EO, &square, EO, BoolOp::Intersect, DEFAULT_PRECISION).err(), Some(PathOpsError::TooComplex), "intersect");
        assert_eq!(try_offset_path(&star, 0.1, Join::Miter, 4.0).err(), Some(PathOpsError::TooComplex), "offset");
        let cut = poly(&[(0.0, 5.0), (10.0, 5.0)], false);
        let shapes = [Shape::new(star.clone(), EO, 0), Shape::new(cut, EO, 1)];
        assert_eq!(try_pathfinder_with(PathfinderOp::Divide, &shapes, DEFAULT_PRECISION).err(), Some(TooManyPieces), "divide with a cut");
    });
}
