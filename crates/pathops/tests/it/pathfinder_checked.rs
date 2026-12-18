//! [`try_pathfinder_checked`]: the Pathfinder, with a refusal told apart from an empty result.

use craft_geom::{FillRule, PathData, Point, SubPath};
use craft_pathops::*;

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

const OPS: [PathfinderOp; 9] = [
    PathfinderOp::Unite,
    PathfinderOp::MinusFront,
    PathfinderOp::MinusBack,
    PathfinderOp::Intersect,
    PathfinderOp::Exclude,
    PathfinderOp::Divide,
    PathfinderOp::Trim,
    PathfinderOp::Merge,
    PathfinderOp::Crop,
];

/// A coordinate that is not a number is an error of its own, where the Pathfinder gives nothing.
#[test]
fn a_coordinate_that_is_not_a_number_is_an_error_not_an_empty_result() {
    let square = rect(0.0, 0.0, 1.0, 1.0);
    let mut bad = rect(0.5, 0.5, 2.0, 2.0);
    bad.subpaths[0].anchors[1].p.x = f64::NAN;
    for op in [PathfinderOp::Intersect, PathfinderOp::MinusFront, PathfinderOp::Divide] {
        let inputs = shapes(&[square.clone(), bad.clone()]);
        assert!(pathfinder_with(op, &inputs, DEFAULT_PRECISION).is_empty(), "{op:?}");
        assert_eq!(try_pathfinder_checked(op, &inputs, DEFAULT_PRECISION).err(), Some(PathOpsError::NonFinite), "{op:?}");
    }
}

/// Shapes past the limits are refused, where the Pathfinder gives nothing.
#[test]
fn shapes_past_the_limits_are_refused_not_an_empty_result() {
    let inputs = shapes(&[star(), rect(4.0, 4.0, 6.0, 6.0)]);
    let low = Limits::default().with_sweep_work(2_000_000);
    for op in [PathfinderOp::Intersect, PathfinderOp::MinusFront, PathfinderOp::Divide] {
        let (plain, checked) =
            with_limits(low, || (pathfinder_with(op, &inputs, DEFAULT_PRECISION), try_pathfinder_checked(op, &inputs, DEFAULT_PRECISION)));
        assert!(plain.is_empty(), "{op:?}");
        assert_eq!(checked.err(), Some(PathOpsError::TooComplex), "{op:?}");
    }
}

/// Shapes apart have nothing in common: an empty result, not an error.
#[test]
fn shapes_with_nothing_in_common_give_an_empty_result() {
    let inputs = shapes(&[rect(0.0, 0.0, 1.0, 1.0), rect(2.0, 2.0, 3.0, 3.0)]);
    assert_eq!(try_pathfinder_checked(PathfinderOp::Intersect, &inputs, DEFAULT_PRECISION), Ok(Vec::new()));
    assert_eq!(try_pathfinder_checked(PathfinderOp::Unite, &[], DEFAULT_PRECISION), Ok(Vec::new()));
}

/// Within the limits every operation gives what the Pathfinder gives.
#[test]
fn within_the_limits_every_operation_gives_what_the_pathfinder_gives() {
    let inputs = shapes(&[rect(0.0, 0.0, 2.0, 2.0), rect(1.0, 1.0, 3.0, 3.0), rect(1.5, -1.0, 2.5, 4.0)]);
    let cut = Shape::new(poly(&[(-1.0, 0.5), (4.0, 0.5)], false), EO, 9);
    let with_cut: Vec<Shape> = inputs.iter().cloned().chain([cut]).collect();
    for op in OPS.into_iter().chain([PathfinderOp::Outline]) {
        assert_eq!(try_pathfinder_checked(op, &inputs, DEFAULT_PRECISION).unwrap(), pathfinder_with(op, &inputs, DEFAULT_PRECISION), "{op:?}");
    }
    assert_eq!(
        try_pathfinder_checked(PathfinderOp::Divide, &with_cut, DEFAULT_PRECISION).unwrap(),
        pathfinder_with(PathfinderOp::Divide, &with_cut, DEFAULT_PRECISION),
        "Divide with a cut"
    );
}
