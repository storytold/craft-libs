use craft_geom::{Point, SubPath, shapes};
use proptest::prelude::*;

use super::*;
use crate::{PathfinderOp as Op, area, pathfinder_with, regions_with, regions_within};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> PathData {
    shapes::rectangle(Rect::new(x0, y0, x1, y1))
}

fn shape(path: PathData, key: u64) -> Shape {
    Shape::new(path, FillRule::NonZero, key)
}

fn raised(part: usize, area: PathData) -> Raised {
    Raised { part, area, rule: FillRule::NonZero }
}

/// Each of `n` shapes from `start` a part of its own.
fn weave(start: usize, n: usize, raised: Vec<Raised>) -> Weave {
    Weave { parts: (start..start + n).map(|i| i..i + 1).collect(), raised }
}

/// The key and area of each result, sorted.
fn areas(results: &[Shape]) -> Vec<(u64, f64)> {
    let mut v: Vec<(u64, f64)> = results.iter().map(|s| (s.key, (area(&s.path, s.rule) * 1e3).round() / 1e3)).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    v
}

/// Two 10 by 10 squares that overlap from x 5 to 10. In the upper half of the overlap, the lower one is
/// raised, in an area that reaches past both.
fn two() -> (Vec<Shape>, Vec<Weave>) {
    let shapes = vec![shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(5.0, 0.0, 15.0, 10.0), 2)];
    (shapes, vec![weave(0, 2, vec![raised(0, rect(2.0, -5.0, 20.0, 5.0))])])
}

const EVERY_OP: [Op; 12] = [
    Op::Unite,
    Op::MinusFront,
    Op::Intersect,
    Op::Exclude,
    Op::Divide,
    Op::Trim,
    Op::Merge,
    Op::Crop,
    Op::Outline,
    Op::MinusBack,
    Op::HardMix,
    Op::SoftMix,
];

#[test]
fn a_raised_part_is_in_front_in_its_area() {
    let (shapes, weaves) = two();
    let run = |op| areas(&pathfinder_woven(op, &shapes, &weaves, 0.01));
    // The edges of the area split neither square outside the overlap.
    let faces = [(1, 25.0), (1, 50.0), (2, 25.0), (2, 50.0)];
    assert_eq!(run(Op::Divide), faces);
    assert_eq!(run(Op::HardMix), faces);
    assert_eq!(run(Op::Trim), [(1, 75.0), (2, 75.0)]);
    assert_eq!(run(Op::Merge), [(1, 75.0), (2, 75.0)]);
    let divided = pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01);
    assert_eq!(divided.iter().map(|s| s.path.anchor_count()).collect::<Vec<_>>(), [4; 4], "rectangles: {divided:?}");
}

#[test]
fn the_other_operations_and_stacks_without_areas_are_the_plain_ones() {
    let (shapes, weaves) = two();
    let empty = [weave(0, 2, vec![]), weave(0, 2, vec![raised(0, PathData::default())]), weave(0, 2, vec![raised(7, rect(0.0, 0.0, 9.0, 9.0))])];
    for op in EVERY_OP {
        let plain = pathfinder_with(op, &shapes, 0.01);
        assert!(!plain.is_empty(), "{op:?}");
        assert_eq!(pathfinder_woven(op, &shapes, &empty, 0.01), plain, "{op:?}");
        if matches!(op, Op::Unite | Op::MinusFront | Op::MinusBack | Op::Intersect | Op::Exclude | Op::Outline) {
            assert_eq!(pathfinder_woven(op, &shapes, &weaves, 0.01), plain, "{op:?}");
        }
    }
    for split in [WovenSplit::Front, WovenSplit::Order] {
        assert_eq!(regions_woven(&shapes, &empty, 0.01, split), regions_with(&shapes, 0.01));
    }
}

/// 1,100 bars across or down a square with its first corner at (`x`, 0) and sides of 550.
fn bars(across: bool, x: f64) -> PathData {
    let bar = |i: u32| {
        let at = f64::from(i) * 0.5;
        let bar = if across { rect(x, at, x + 550.0, at + 0.25) } else { rect(x + at, 0.0, x + at + 0.25, 550.0) };
        bar.subpaths
    };
    PathData::new((0..1100).flat_map(bar).collect())
}

/// An area of 1,100 bars across and 1,100 down is more than one sweep takes. The shapes are then combined in
/// their plain order, which the outcome tells. Where the area reaches over no shape, nothing is left out.
#[test]
fn raised_areas_that_are_left_out_are_reported() {
    let shapes = [shape(rect(0.0, 0.0, 300.0, 300.0), 1), shape(rect(100.0, 100.0, 400.0, 400.0), 2)];
    let grid = |x: f64| [weave(0, 2, vec![raised(0, PathData::new([bars(true, x), bars(false, x)].map(|p| p.subpaths).concat()))])];
    let (over, beside) = (grid(0.0), grid(1000.0));
    let simple = [weave(0, 2, vec![raised(0, rect(0.0, 0.0, 200.0, 550.0))])];
    for op in [Op::Divide, Op::Trim, Op::Merge, Op::Crop, Op::HardMix, Op::SoftMix] {
        let plain = pathfinder_with(op, &shapes, 0.01);
        assert!(!plain.is_empty(), "{op:?}");
        assert_eq!(pathfinder_woven_outcome(op, &shapes, &over, 0.01), (plain.clone(), Err(PathOpsError::TooComplex)), "{op:?}");
        assert_eq!(pathfinder_woven(op, &shapes, &over, 0.01), plain, "{op:?}");
        assert_eq!(try_pathfinder_woven(op, &shapes, &over, 0.01), Ok(plain.clone()), "{op:?}");
        assert_eq!(pathfinder_woven_outcome(op, &shapes, &beside, 0.01), (plain.clone(), Ok(())), "{op:?}");
        let (pieces, outcome) = pathfinder_woven_outcome(op, &shapes, &simple, 0.01);
        assert_eq!(outcome, Ok(()), "{op:?}");
        // Crop crops to the last shape, and shows the first one whether it is raised or not.
        assert_eq!(areas(&pieces) == areas(&plain), op == Op::Crop, "{op:?}");
    }
    // The other operations take each shape as a whole, so no area is missing from them.
    assert_eq!(pathfinder_woven_outcome(Op::Unite, &shapes, &over, 0.01), (pathfinder_with(Op::Unite, &shapes, 0.01), Ok(())));
    for split in [WovenSplit::Front, WovenSplit::Order] {
        let plain = regions_woven(&shapes, &[], 0.01, split);
        assert_eq!(plain.len(), 3);
        assert_eq!(regions_woven_outcome(&shapes, &over, 0.01, split), (plain.clone(), Err(PathOpsError::TooComplex)), "{split:?}");
        assert_eq!(try_regions_woven(&shapes, &over, 0.01, split), Ok(plain.clone()), "{split:?}");
        assert_eq!(regions_woven_outcome(&shapes, &beside, 0.01, split), (plain, Ok(())), "{split:?}");
        let (faces, outcome) = regions_woven_outcome(&shapes, &simple, 0.01, split);
        assert_eq!((faces.len(), outcome), (4, Ok(())), "{split:?}");
    }
}

/// An area between two shapes of one part raises neither, however many edges it has.
#[test]
fn an_area_between_the_shapes_of_its_part_is_no_error() {
    let shapes = [shape(rect(0.0, 0.0, 300.0, 300.0), 1), shape(rect(2000.0, 0.0, 2300.0, 300.0), 1), shape(rect(100.0, 100.0, 2200.0, 400.0), 2)];
    let grid = PathData::new([bars(true, 1000.0), bars(false, 1000.0)].map(|p| p.subpaths).concat());
    let weaves = [Weave { parts: vec![0..2, 2..3], raised: vec![raised(0, grid)] }];
    for op in [Op::Divide, Op::Trim, Op::Merge, Op::Crop, Op::HardMix, Op::SoftMix] {
        assert_eq!(pathfinder_woven_outcome(op, &shapes, &weaves, 0.01), (pathfinder_with(op, &shapes, 0.01), Ok(())), "{op:?}");
    }
    for split in [WovenSplit::Front, WovenSplit::Order] {
        assert_eq!(regions_woven_outcome(&shapes, &weaves, 0.01, split), (regions_woven(&shapes, &[], 0.01, split), Ok(())), "{split:?}");
    }
}

/// Unite leaves a shape that is refused out of the union, and the outcome tells why.
#[test]
fn the_outcome_of_unite_keeps_the_shapes_that_are_not_refused() {
    let square = shape(rect(0.0, 0.0, 10.0, 10.0), 1);
    let broken = SubPath::polyline(&[Point::ZERO, Point::new(f64::NAN, 0.0), Point::new(9.0, 9.0)], true);
    let broken = shape(PathData::single(broken), 2);
    let (pieces, outcome) = pathfinder_woven_outcome(Op::Unite, &[square, broken], &[], 0.01);
    assert_eq!((areas(&pieces), outcome), (vec![(2, 100.0)], Err(PathOpsError::NonFinite)));
}

/// Shapes of 1,100 bars across and 1,100 down have more pairs of edges that meet than one sweep takes.
/// The operations then report that instead of giving nothing, with and without a raised area.
#[test]
fn shapes_too_complex_to_combine_are_reported() {
    let bars = |across: bool| bars(across, 0.0);
    let shapes = [shape(bars(true), 1), shape(bars(false), 2)];
    for weaves in [vec![], vec![weave(0, 2, vec![raised(0, rect(0.0, 0.0, 100.0, 100.0))])]] {
        for op in EVERY_OP {
            assert_eq!(try_pathfinder_woven(op, &shapes, &weaves, 0.01), Err(PathOpsError::TooComplex), "{op:?}");
        }
        for split in [WovenSplit::Front, WovenSplit::Order] {
            assert_eq!(try_regions_woven(&shapes, &weaves, 0.01, split), Err(PathOpsError::TooComplex), "{split:?}");
        }
        // An open path that cuts nothing leaves the filled areas to divide, which are refused too.
        let line = PathData::single(SubPath::polyline(&[Point::new(600.0, 0.0), Point::new(600.0, 9.0)], false));
        let cut = [shapes[0].clone(), shapes[1].clone(), shape(line, 3)];
        assert_eq!(try_pathfinder_woven(Op::Divide, &cut, &weaves, 0.01), Err(PathOpsError::TooComplex));
    }
}

/// Shapes that can be combined give what the operations without a report give, also when that is nothing.
#[test]
fn shapes_that_can_be_combined_report_no_error() {
    let (shapes, weaves) = two();
    for op in EVERY_OP {
        let pieces = pathfinder_woven(op, &shapes, &weaves, 0.01);
        assert!(!pieces.is_empty(), "{op:?}");
        assert_eq!(pathfinder_woven_outcome(op, &shapes, &weaves, 0.01), (pieces.clone(), Ok(())), "{op:?}");
        assert_eq!(try_pathfinder_woven(op, &shapes, &weaves, 0.01), Ok(pieces), "{op:?}");
    }
    for (split, faces) in [(WovenSplit::Front, 4), (WovenSplit::Order, 4)] {
        assert_eq!(try_regions_woven(&shapes, &weaves, 0.01, split).map(|r| r.len()), Ok(faces), "{split:?}");
    }
    let apart = [shape(rect(0.0, 0.0, 1.0, 1.0), 1), shape(rect(5.0, 0.0, 6.0, 1.0), 2)];
    assert_eq!(try_pathfinder_woven(Op::Intersect, &apart, &[], 0.01), Ok(vec![]));
    // Two lines enclose nothing for Divide.
    let line = |x: f64| SubPath::polyline(&[Point::new(x, 0.0), Point::new(x, 9.0)], false);
    let lines = [shape(PathData::single(line(0.0)), 1), shape(PathData::single(line(5.0)), 2)];
    assert_eq!(try_pathfinder_woven(Op::Divide, &lines, &[], 0.01), Ok(vec![]));
    // Lines farther out than the map can hold are refused.
    let far = shape(PathData::single(SubPath::polyline(&[Point::new(1e300, 0.0), Point::new(1e300, 1e299)], false)), 1);
    assert_eq!(try_pathfinder_woven(Op::Divide, &[far], &[], 0.01), Err(PathOpsError::Degenerate));
    // A path as often traced as this one is too much for one sweep.
    let retraced: Vec<_> = [Point::new(0.0, 0.0), Point::new(9.0, 9.0)].into_iter().cycle().take(1_501).collect();
    let retraced = shape(PathData::single(SubPath::polyline(&retraced, false)), 1);
    assert_eq!(try_pathfinder_woven(Op::Divide, &[retraced], &[], 0.01), Err(PathOpsError::TooComplex));
    assert_eq!(try_pathfinder_woven(Op::Divide, &[], &[], 0.01), Ok(vec![]));
}

/// The operations that give one shape report a sweep whose windings contradict each other, which
/// leaves them without contours.
#[test]
fn contradicting_windings_are_reported() {
    use crate::boolean::with_failing_passes;
    let shapes = two().0;
    for op in [Op::Unite, Op::MinusFront, Op::MinusBack, Op::Intersect, Op::Exclude] {
        assert_eq!(with_failing_passes(0..1, || try_pathfinder_woven(op, &shapes, &[], 0.01)), Err(PathOpsError::Degenerate), "{op:?}");
    }
}

/// Checks one operation whose contour passes fail: `find` gives the faces it finds, and `report` the same
/// or an error.
fn check_failing_passes<T: Clone + PartialEq + std::fmt::Debug>(
    what: &str,
    find: &dyn Fn() -> Vec<T>,
    report: &dyn Fn() -> Result<Vec<T>, PathOpsError>,
) {
    use crate::boolean::with_failing_passes;
    let whole = find();
    // A batch that fails is found again in halves.
    assert_eq!(with_failing_passes(0..1, find), whole, "{what}");
    assert_eq!(with_failing_passes(0..1, report), Ok(whole.clone()), "{what}");
    // The passes of its first half fail too, down to one of the two to four classes.
    let found = with_failing_passes(0..3, find);
    assert!(!found.is_empty() && found.len() < whole.len(), "{what}: {} of {}", found.len(), whole.len());
    assert!(found.iter().all(|f| whole.contains(f)), "{what}");
    assert_eq!(with_failing_passes(0..3, report), Err(PathOpsError::Degenerate), "{what}");
    assert_eq!(with_failing_passes(0..usize::MAX, find), Vec::new(), "{what}");
    assert_eq!(with_failing_passes(0..usize::MAX, report), Err(PathOpsError::Degenerate), "{what}");
}

/// The operations that give several shapes report the one that a failed contour pass leaves out, and
/// without a report they give the others.
#[test]
fn a_contour_pass_that_fails_loses_no_other_faces() {
    // Two pairs of squares apart from each other, whose classes share the contour passes.
    let (mut shapes, mut weaves) = two();
    shapes.extend([shape(rect(40.0, 0.0, 50.0, 10.0), 3), shape(rect(45.0, 0.0, 55.0, 10.0), 4)]);
    weaves.push(weave(2, 2, vec![raised(0, rect(42.0, -5.0, 60.0, 5.0))]));
    let mut cropped = shapes.clone();
    cropped.push(shape(rect(2.0, 2.0, 53.0, 8.0), 5));
    for weaves in [&weaves[..0], &weaves[..]] {
        for op in [Op::Divide, Op::Trim, Op::Merge, Op::Crop, Op::HardMix, Op::SoftMix] {
            let what = format!("{op:?} with {} weaves", weaves.len());
            let shapes = if op == Op::Crop { &cropped } else { &shapes };
            check_failing_passes(&what, &|| pathfinder_woven(op, shapes, weaves, 0.01), &|| try_pathfinder_woven(op, shapes, weaves, 0.01));
        }
        for split in [WovenSplit::Front, WovenSplit::Order] {
            let what = format!("{split:?} with {} weaves", weaves.len());
            check_failing_passes(&what, &|| regions_woven(&shapes, weaves, 0.01, split), &|| try_regions_woven(&shapes, weaves, 0.01, split));
        }
    }
}

#[test]
fn a_fully_covered_shape_adds_no_crop_pass_or_error() {
    use crate::boolean::{CONTOUR_PASSES, with_failing_passes};
    let shapes = [shape(rect(2.0, 2.0, 8.0, 8.0), 1), shape(rect(0.0, 0.0, 10.0, 10.0), 2), shape(rect(20.0, 0.0, 30.0, 10.0), 3)];
    CONTOUR_PASSES.with(|n| n.set(0));
    assert_eq!(with_failing_passes(0..usize::MAX, || try_pathfinder_woven(Op::Crop, &shapes, &[], 0.01)), Ok(vec![]));
    assert_eq!(CONTOUR_PASSES.with(std::cell::Cell::get), 0);
}

/// One face whose contours cannot be found costs a few more passes, however many others share its pass.
#[test]
fn one_failing_face_among_many_costs_few_passes() {
    use crate::boolean::{CONTOUR_PASSES, with_failing_passes};
    let shapes: Vec<Shape> = (0..64).map(|i| 20.0 * f64::from(i)).map(|x| shape(rect(x, 0.0, x + 10.0, 10.0), 1)).collect();
    let arr = arrangement_of(outlines(&shapes), 0.01).unwrap();
    CONTOUR_PASSES.with(|n| n.set(0));
    // The passes of 64, 32, 16, 8, 4, 2 and 1 of the faces fail, and the other half of each does not.
    let (faces, outcome) = with_failing_passes(0..7, || regions_found(&arr));
    assert_eq!((faces.len(), outcome), (63, Err(PathOpsError::Degenerate)));
    assert_eq!(CONTOUR_PASSES.with(std::cell::Cell::get), 13);
}

#[test]
fn regions_within_counts_only_faces_it_finds() {
    use crate::boolean::with_failing_passes;
    let shapes = [shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(20.0, 0.0, 30.0, 10.0), 2), shape(rect(40.0, 0.0, 50.0, 10.0), 3)];
    let found = with_failing_passes(0..2, || regions_within(&shapes, 2)).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(with_failing_passes(0..2, || regions_within(&shapes, 1)), None);
}

/// When every pass fails, the passes over parts of a batch stop at their limit.
#[test]
fn many_failing_faces_stop_at_the_limit_of_passes() {
    use crate::boolean::{CONTOUR_PASSES, with_failing_passes};
    let count = 2_500;
    let shapes: Vec<Shape> = (0..count)
        .map(|i| 20.0 * f64::from(i))
        .map(|x| {
            let mut path = rect(x, x, x + 10.0, x + 10.0);
            path.subpaths.extend_from_within(..);
            shape(path, 1)
        })
        .collect();
    let arr = arrangement_of(outlines(&shapes), 0.01).unwrap();
    let limit = super::super::repeat_pass_limit(&arr);
    assert!(limit < super::super::MAX_EDGES_WALKED_AGAIN / arr.top.segment_indices().count());
    assert!(limit < 2 * shapes.len() - 2, "{limit}");
    CONTOUR_PASSES.with(|n| n.set(0));
    let (faces, outcome) = with_failing_passes(0..usize::MAX, || regions_found(&arr));
    assert_eq!((faces.len(), outcome), (0, Err(PathOpsError::Degenerate)));
    assert_eq!(CONTOUR_PASSES.with(std::cell::Cell::get), 1 + limit);
}

/// When the contour passes that split a piece by the raised areas fail, the pieces stay whole and the
/// error is reported.
#[test]
fn a_piece_that_cannot_be_split_stays_whole() {
    use crate::boolean::with_failing_passes;
    let (mut shapes, weaves) = two();
    shapes.push(shape(PathData::single(SubPath::polyline(&[Point::new(-1.0, 2.0), Point::new(16.0, 2.0)], false)), 3));
    let divide = |weaves: &[Weave]| pathfinder_woven(Op::Divide, &shapes, weaves, 0.01);
    let plain = areas(&divide(&[]));
    assert_ne!(areas(&divide(&weaves)), plain);
    let unsplit = with_failing_passes(0..usize::MAX, || divide(&weaves));
    assert_eq!(areas(&unsplit), plain);
    let report = || try_pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01);
    assert_eq!(report().map(|pieces| areas(&pieces)), Ok(areas(&divide(&weaves))));
    assert_eq!(with_failing_passes(0..usize::MAX, report), Err(PathOpsError::Degenerate));
}

#[test]
fn a_piece_that_stays_whole_leaves_the_next_piece_to_split() {
    use crate::boolean::with_failing_passes;
    let square = rect(0.0, 0.0, 10.0, 10.0);
    let cut = PathData::single(SubPath::polyline(&[Point::new(-1.0, 5.0), Point::new(11.0, 5.0)], false));
    let shapes = [shape(square.clone(), 1), shape(square, 2), shape(cut, 3)];
    let weaves = [weave(0, 2, vec![raised(0, rect(-1.0, -1.0, 4.0, 11.0))])];
    // The first piece gets one face before its second pass fails.
    let divided = with_failing_passes(1..2, || pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01));
    assert_eq!(areas(&divided), [(1, 20.0), (2, 30.0), (2, 50.0)]);
    assert_eq!(with_failing_passes(1..2, || try_pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01)), Err(PathOpsError::Degenerate));
}

#[test]
fn divide_with_open_paths_reports_refusals_and_keeps_the_complexity_fallback() {
    let square = shape(rect(0.0, 0.0, 10.0, 10.0), 1);
    let line = SubPath::polyline(&[Point::new(0.0, 5.0), Point::new(f64::INFINITY, 5.0)], false);
    let line = shape(PathData::single(line), 3);
    let shapes = [square.clone(), line.clone()];
    let divide = || try_pathfinder_woven(Op::Divide, &shapes, &[], 0.01);
    assert_eq!(divide(), Err(PathOpsError::NonFinite));
    assert_eq!(crate::boolean::with_failing_passes(0..usize::MAX, divide), Err(PathOpsError::NonFinite));
    // The operation without a report still divides the filled areas, also with a raised one.
    let (mut shapes, weaves) = two();
    let divided = areas(&pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01));
    shapes.push(line);
    assert_eq!(try_pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01), Err(PathOpsError::NonFinite));
    assert_eq!(areas(&pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01)), divided);
    let (pieces, outcome) = pathfinder_woven_outcome(Op::Divide, &shapes, &weaves, 0.01);
    assert_eq!((areas(&pieces), outcome), (divided, Err(PathOpsError::NonFinite)));

    let retraced: Vec<_> = [Point::new(0.0, 0.0), Point::new(9.0, 9.0)].into_iter().cycle().take(1_501).collect();
    let line = SubPath::polyline(&retraced, false);
    let shapes = [square, shape(PathData::single(line), 2)];
    let divide = || try_pathfinder_woven(Op::Divide, &shapes, &[], 0.01).map(|pieces| pieces.len());
    assert_eq!(divide(), Ok(1));
    let (pieces, outcome) = pathfinder_woven_outcome(Op::Divide, &shapes, &[], 0.01);
    assert_eq!((areas(&pieces), outcome), (vec![(1, 100.0)], Err(PathOpsError::TooComplex)));
    // The filled area is missing when its contour passes fail, which is an error.
    assert_eq!(crate::boolean::with_failing_passes(0..usize::MAX, divide), Err(PathOpsError::Degenerate));
}

#[test]
fn divide_checks_coordinates_past_the_segment_limit_when_the_filled_area_is_missing() {
    use crate::boolean::with_failing_passes;
    let square = shape(rect(0.0, 0.0, 10.0, 10.0), 1);
    let segments = crate::SHAPE_BUILDER_MAX_SEGMENTS + 1;
    let mut points: Vec<_> = (0..=segments).map(|i| Point::new(i as f64, 20.0)).collect();
    for (x, error, line_error) in
        [(f64::INFINITY, PathOpsError::NonFinite, PathOpsError::NonFinite), (segments as f64, PathOpsError::Degenerate, PathOpsError::TooComplex)]
    {
        points[segments].x = x;
        let line = PathData::single(SubPath::polyline(&points, false));
        let shapes = [square.clone(), shape(line, 2)];
        assert_eq!(with_failing_passes(0..usize::MAX, || try_pathfinder_woven(Op::Divide, &shapes, &[], 0.01)), Err(error));
        assert_eq!(try_pathfinder_woven(Op::Divide, &shapes[1..], &[], 0.01), Err(line_error));
    }
}

#[test]
fn capped_divide_keeps_the_filled_piece_it_finds() {
    use crate::boolean::with_failing_passes;
    let segments = crate::SHAPE_BUILDER_MAX_SEGMENTS + 1;
    let points: Vec<_> = (0..=segments).map(|i| Point::new(i as f64, 20.0)).collect();
    let line = PathData::single(SubPath::polyline(&points, false));
    let shapes = [shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(20.0, 0.0, 30.0, 10.0), 2), shape(line, 3)];
    assert_eq!(with_failing_passes(0..2, || pathfinder_woven(Op::Divide, &shapes, &[], 0.01)).len(), 1);
    assert_eq!(with_failing_passes(0..2, || try_pathfinder_woven(Op::Divide, &shapes, &[], 0.01)), Err(PathOpsError::Degenerate));
}

/// An area that raises nothing over another shape changes no result.
#[test]
fn an_area_that_changes_no_order_splits_nothing() {
    let shapes = two().0;
    let one_over = weave(0, 2, vec![raised(1, rect(2.0, -5.0, 20.0, 5.0)), raised(0, rect(0.0, 0.0, 4.0, 10.0))]);
    for op in [Op::Divide, Op::Trim, Op::Merge, Op::HardMix] {
        let woven = areas(&pathfinder_woven(op, &shapes, std::slice::from_ref(&one_over), 0.01));
        assert_eq!(woven, areas(&pathfinder_with(op, &shapes, 0.01)), "{op:?}");
    }
}

/// Crop crops to the last shape, also where another part is raised over it, and shows the raised part
/// of the others.
#[test]
fn crop_shows_raised_parts_inside_the_last_shape() {
    let (mut shapes, mut weaves) = two();
    shapes.push(shape(rect(2.0, 2.0, 13.0, 8.0), 3));
    assert_eq!(areas(&pathfinder_woven(Op::Crop, &shapes, &weaves, 0.01)), [(1, 3.0 * 6.0 + 5.0 * 3.0), (2, 3.0 * 6.0 + 5.0 * 3.0)]);
    let all = weave(0, 3, vec![raised(0, rect(-5.0, -5.0, 20.0, 20.0))]);
    weaves = vec![all];
    assert_eq!(areas(&pathfinder_woven(Op::Crop, &shapes, &weaves, 0.01)), [(1, 8.0 * 6.0), (2, 3.0 * 6.0)]);
    assert_eq!(pathfinder_woven(Op::Crop, &shapes[..1], &weaves, 0.01), []);
}

/// Three shapes over each other: a later area is above an earlier one, and a shape in front of both
/// parts is not split where they change places.
#[test]
fn later_areas_are_above_earlier_ones() {
    let square = || rect(0.0, 0.0, 10.0, 10.0);
    let shapes = [shape(square(), 1), shape(square(), 2), shape(square(), 3)];
    let left = || rect(-1.0, -1.0, 5.0, 11.0);
    let top = || rect(-1.0, -1.0, 11.0, 5.0);
    let both = weave(0, 3, vec![raised(1, left()), raised(0, top())]);
    assert_eq!(areas(&pathfinder_woven(Op::Trim, &shapes, &[both], 0.01)), [(1, 50.0), (2, 25.0), (3, 25.0)]);
    let below = [weave(0, 2, vec![raised(0, left())])];
    assert_eq!(areas(&pathfinder_woven(Op::Divide, &shapes, &below, 0.01)), [(3, 100.0)]);
    let front = regions_woven(&shapes, &below, 0.01, WovenSplit::Front);
    assert_eq!(front.iter().map(|r| r.sources.clone()).collect::<Vec<_>>(), [vec![0, 1, 2]]);
    let mut orders: Vec<_> = regions_woven(&shapes, &below, 0.01, WovenSplit::Order).into_iter().map(|r| r.sources).collect();
    orders.sort();
    assert_eq!(orders, [[0, 1, 2], [1, 0, 2]]);
}

/// Of two weaves of the same shapes, the later one raises its part over the shape that is in front of
/// what the earlier one raises.
#[test]
fn a_later_weave_of_the_same_shapes_is_above() {
    let square = || rect(0.0, 0.0, 10.0, 10.0);
    let shapes = [shape(square(), 1), shape(square(), 2), shape(square(), 3)];
    let below = weave(0, 2, vec![raised(0, rect(-1.0, -1.0, 11.0, 11.0))]);
    let above = weave(0, 3, vec![raised(1, rect(-1.0, -1.0, 5.0, 11.0))]);
    let regions = regions_woven(&shapes, &[below, above], 0.01, WovenSplit::Order);
    let mut orders: Vec<_> = regions.into_iter().map(|r| r.sources).collect();
    orders.sort();
    assert_eq!(orders, [[0, 2, 1], [1, 0, 2]]);
}

/// The shapes of a part move together, and those of a weave inside a part keep their own order.
#[test]
fn a_weave_in_a_part_of_another_keeps_its_order() {
    let square = || rect(0.0, 0.0, 10.0, 10.0);
    let shapes = [shape(square(), 1), shape(square(), 2), shape(square(), 3), shape(square(), 4)];
    let inner = weave(0, 2, vec![raised(0, rect(-1.0, -1.0, 5.0, 11.0))]);
    let outer = Weave { parts: vec![0..2, 2..3], raised: vec![raised(0, rect(-1.0, -1.0, 11.0, 5.0))] };
    let orders = |weaves: &[Weave]| {
        let mut v: Vec<_> = regions_woven(&shapes, weaves, 0.01, WovenSplit::Order).into_iter().map(|r| r.sources).collect();
        v.sort();
        v
    };
    assert_eq!(orders(&[inner, outer]), [[0, 1, 2, 3], [1, 0, 2, 3], [2, 0, 1, 3], [2, 1, 0, 3]]);
}

/// Merge joins the raised part with the shapes of its key around it.
#[test]
fn merge_joins_a_raised_part_with_its_key() {
    let shapes = [shape(rect(0.0, 0.0, 10.0, 10.0), 1), shape(rect(4.0, -5.0, 6.0, 15.0), 2), shape(rect(20.0, 0.0, 30.0, 10.0), 1)];
    let over = [weave(0, 2, vec![raised(0, rect(0.0, 0.0, 10.0, 5.0))])];
    assert_eq!(areas(&pathfinder_woven(Op::Merge, &shapes, &[], 0.01)), [(1, 40.0), (1, 40.0), (1, 100.0), (2, 40.0)]);
    assert_eq!(areas(&pathfinder_woven(Op::Merge, &shapes, &over, 0.01)), [(1, 90.0), (1, 100.0), (2, 10.0), (2, 20.0)]);
}

/// An open path still cuts the shapes, and its pieces take the raised part.
#[test]
fn divide_with_an_open_path_takes_raised_parts() {
    let (mut shapes, weaves) = two();
    shapes.push(shape(PathData::single(SubPath::polyline(&[Point::new(-5.0, 2.0), Point::new(20.0, 2.0)], false)), 9));
    let plain = areas(&pathfinder_with(Op::Divide, &shapes, 0.01));
    assert_eq!(plain, [(1, 10.0), (1, 40.0), (2, 10.0), (2, 10.0), (2, 40.0), (2, 40.0)]);
    let cut = areas(&pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01));
    assert_eq!(cut, [(1, 10.0), (1, 10.0), (1, 15.0), (1, 40.0), (2, 10.0), (2, 25.0), (2, 40.0)]);
}

/// Open paths with too many segments cut nothing, and then nothing is raised either.
#[test]
fn divide_with_too_many_open_segments_is_the_plain_one() {
    let (shapes, weaves) = two();
    let with_line = |segments: usize| {
        let points: Vec<Point> = (0..=segments).map(|i| Point::new(i as f64, 1000.0)).collect();
        [shapes.as_slice(), &[shape(PathData::single(SubPath::polyline(&points, false)), 9)]].concat()
    };
    let few = with_line(1);
    assert_eq!(areas(&pathfinder_woven(Op::Divide, &few, &weaves, 0.01)), [(1, 25.0), (1, 50.0), (2, 25.0), (2, 50.0)]);
    let many = with_line(crate::SHAPE_BUILDER_MAX_SEGMENTS);
    let plain = pathfinder_with(Op::Divide, &many, 0.01);
    assert_eq!(areas(&plain), [(1, 50.0), (2, 50.0), (2, 50.0)]);
    assert_eq!(pathfinder_woven(Op::Divide, &many, &weaves, 0.01), plain);
}

/// The areas that miss a piece count as work too: with too many of them for the pieces, Divide with an
/// open path is the plain one.
#[test]
fn divide_counts_the_areas_that_miss_every_piece() {
    const AREAS: usize = 4096;
    // The last piece to be looked at takes the work past the limit.
    let pieces = crate::SHAPE_BUILDER_MAX_SEGMENTS / (AREAS / 16) + 1;
    let x = |i: usize| 20.0 * i as f64;
    let row = || PathData::new((0..pieces).flat_map(|i| rect(x(i), 0.0, x(i) + 10.0, 10.0).subpaths).collect());
    let line = PathData::single(SubPath::polyline(&[Point::new(0.0, 1000.0), Point::new(10.0, 1000.0)], false));
    let shapes = [shape(row(), 1), shape(row(), 2), shape(line, 9)];
    let plain = pathfinder_with(Op::Divide, &shapes, 0.01);
    assert_eq!(plain.iter().map(|s| s.key).collect::<Vec<_>>(), vec![2; pieces]);
    // One area is over a piece: the first, a middle or the last one, whatever order they come in.
    for i in [0, pieces / 2, pieces - 1] {
        let near = raised(0, rect(x(i) - 1.0, -1.0, x(i) + 11.0, 11.0));
        let alone = pathfinder_woven(Op::Divide, &shapes, &[weave(0, 2, vec![near.clone()])], 0.01);
        assert_eq!(alone.iter().filter(|s| s.key == 1).count(), 1, "piece {i}");
        let gaps = (1..AREAS).map(|_| raised(0, rect(12.0, 0.0, 18.0, 10.0)));
        let weaves = [weave(0, 2, std::iter::once(near).chain(gaps).collect())];
        assert_eq!(pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01), plain, "piece {i}");
        if i == 0 {
            assert_eq!(pathfinder_woven_outcome(Op::Divide, &shapes, &weaves, 0.01), (plain.clone(), Err(PathOpsError::TooComplex)));
            assert_eq!(try_pathfinder_woven(Op::Divide, &shapes, &weaves, 0.01), Ok(plain.clone()));
        }
    }
}

/// A distant raised area leaves Divide, Trim, Merge, and regions unchanged and preserves a thin shape.
#[test]
fn a_distant_area_preserves_a_thin_shape() {
    let shapes = [shape(rect(0.0, 0.0, 10.0, 0.005), 1), shape(rect(2.0, -1.0, 8.0, 1.0), 2), shape(rect(4.0, -2.0, 12.0, 2.0), 3)];
    let near = raised(0, rect(1.0, -0.5, 6.0, 0.5));
    let far = raised(0, rect(1e12, 0.0, 1e12 + 10.0, 10.0));
    let local = [weave(0, 3, vec![near.clone()])];
    let both = [weave(0, 3, vec![near, far])];
    let precision = 0.0001;
    let point = Point::new(5.0, 0.0025);
    for op in [Op::Divide, Op::Trim, Op::Merge] {
        let result = pathfinder_woven(op, &shapes, &both, precision);
        assert_eq!(result, pathfinder_woven(op, &shapes, &local, precision), "{op:?}");
        assert_eq!(mislabeled(&keys(result), &[(point, Some(1))]), None, "{op:?}");
    }
    for split in [WovenSplit::Front, WovenSplit::Order] {
        let result = regions_woven(&shapes, &both, precision, split);
        assert_eq!(result, regions_woven(&shapes, &local, precision, split), "{split:?}");
        let labeled: Vec<_> = result.into_iter().map(|r| (r.path, r.sources)).collect();
        assert_eq!(mislabeled(&labeled, &[(point, Some(vec![1, 2, 0]))]), None, "{split:?}");
    }
}

/// An area that lies over the part it raises and reaches far past it keeps thin shapes, also in Divide
/// with an open path, and raises the part where it lies over it.
#[test]
fn an_area_that_reaches_far_keeps_a_thin_shape() {
    let thin = || rect(0.0, 0.0, 10.0, 0.005);
    let closed = vec![shape(thin(), 1), shape(thin(), 2)];
    let line = PathData::single(SubPath::polyline(&[Point::new(0.0, -10.0), Point::new(10.0, -10.0)], false));
    let open = [closed.as_slice(), &[shape(line, 9)]].concat();
    let r = 1e10;
    let round = || shapes::ellipse(Rect::new(-r, -r, r, r));
    let cases = [
        // The part in front is raised: nothing changes.
        (raised(1, rect(-1.0, -2.0, 1e12, 2.0)), vec![(2, 0.05)]),
        (raised(0, rect(-1.0, -2.0, 1e12, 2.0)), vec![(1, 0.05)]),
        (raised(0, rect(5.0, -1e12, 1e12, 1e12)), vec![(1, 0.025), (2, 0.025)]),
        (raised(0, round()), vec![(1, 0.05)]),
    ];
    for (area, expected) in cases {
        let weaves = [weave(0, 2, vec![area])];
        for shapes in [&closed, &open] {
            assert_eq!(areas(&pathfinder_woven(Op::Divide, shapes, &weaves, 0.0001)), expected, "{} shapes, {weaves:?}", shapes.len());
        }
        let regions = regions_woven(&closed, &weaves, 0.0001, WovenSplit::Front);
        assert_eq!(regions.len(), expected.len(), "{weaves:?}");
    }
}

/// An outline that is cut off covers the same points inside the limit, and its handles do not lie past
/// it.
#[test]
fn an_outline_cut_off_covers_the_same_points() {
    let limit = 100.0;
    let polygon = |points: &[(f64, f64)]| PathData::single(SubPath::polyline(&points.iter().map(|&p| p.into()).collect::<Vec<Point>>(), true));
    let parts = [shapes::ellipse(Rect::new(-500.0, -90.0, 80.0, 700.0)), rect(-60.0, -20.0, 40.0, 900.0), rect(200.0, 200.0, 300.0, 300.0)];
    let ring = PathData::new(parts.into_iter().flat_map(|p| p.subpaths).collect());
    // Loops around the limits and back through them, and a point on one.
    let folded = polygon(&[(-300.0, -50.0), (300.0, -30.0), (300.0, 300.0), (100.0, 40.0), (-20.0, 400.0), (-20.0, 10.0), (-400.0, 20.0)]);
    let around = polygon(&[(-1000.0, -900.0), (1100.0, -1000.0), (900.0, 1000.0), (-1000.0, 950.0)]);
    // A curve that rises to the limit and has a handle past it.
    let handle = PathData::from_bezpath(&BezPath::from_svg("M-50 0C-20 126 20 88 50 100L50 -50L-50 -50Z").unwrap());
    for area in [ring, folded, around, handle] {
        let (whole, cut) = (fill_bezpath(&area), held_within(&area, limit, limit));
        assert!(reach(&whole) > limit && reach(&cut) <= limit * (1.0 + 1e-12), "{cut:?}");
        for rule in [FillRule::NonZero, FillRule::EvenOdd] {
            // Off the straight edges.
            for p in (0..400).map(|i| Point::new(f64::from(i % 20) * 10.0 - 94.7, f64::from(i / 20) * 10.0 - 93.3)) {
                let over = |path| craft_geom::hit::fill_contains(path, rule, p);
                assert_eq!(over(&cut), over(&whole), "{rule:?} at {p:?} of {cut:?}");
            }
        }
    }
    let near = rect(-100.0, 5.0, 60.0, 100.0);
    assert_eq!(held_within(&near, limit, limit), fill_bezpath(&near));
}

/// Cutting an outline off adds no joints to its curves that stay within the limit, though their handles lie past it.
#[test]
fn an_outline_cut_off_gains_no_joints_inside() {
    let at = |x: f64, y: f64| format!("{} {}", x / 100.0 * AREA_REACH, y / 100.0 * AREA_REACH);
    // One curve rises all the way to the limit, and the other one turns below it.
    for (h2, end) in [((20.0, 88.0), (50.0, 100.0)), ((20.0, 126.0), (50.0, 0.0))] {
        let curve = format!("M{}C{} {} {}", at(-50.0, 0.0), at(-20.0, 126.0), at(h2.0, h2.1), at(end.0, end.1));
        let svg = format!("{curve}L{}L{}Z", at(50.0, -50.0), at(-50.0, -50.0));
        let whole = BezPath::from_svg(&svg).unwrap();
        let cut = held_within(&PathData::from_bezpath(&whole), AREA_REACH, TOLERANCE_REACH);
        assert_eq!(cut.segments().count(), whole.segments().count(), "{cut:?}");
        assert_eq!(eps_for([&cut]), eps_for([&BezPath::new()]), "{cut:?}");
    }
}

/// Areas that cut the pieces of Divide with an open path into too many edges are left out, whether they cut one
/// piece or several.
#[test]
fn divide_counts_the_edges_that_areas_make() {
    let line = PathData::single(SubPath::polyline(&[Point::new(0.0, 1000.0), Point::new(10.0, 1000.0)], false));
    let strips = |x: f64, n: usize| {
        (0..n).map(|i| 2.0 * i as f64 + 1.0).flat_map(move |i| {
            let size = 2.0 * n as f64 + 1.0;
            [rect(x + i, -1.0, x + i + 1.0, size + 1.0), rect(x - 1.0, i, x + size + 1.0, i + 1.0)].map(|r| raised(0, r))
        })
    };
    // `n` strips each way have 2n lines each way, and each is cut into 2n + 1 edges or more over the piece.
    let edges = |n: usize| 4 * n * (2 * n + 1);
    for (pieces, n) in [(1, 128), (2, 91)] {
        assert!(pieces * edges(n) > crate::SHAPE_BUILDER_MAX_MAP_EDGES);
        let x = |i: usize| 1000.0 * i as f64;
        let row = || {
            let size = 2.0 * n as f64 + 1.0;
            PathData::new((0..pieces).flat_map(|i| rect(x(i), 0.0, x(i) + size, size).subpaths).collect())
        };
        let shapes = [shape(row(), 1), shape(row(), 2), shape(line.clone(), 9)];
        let plain = pathfinder_with(Op::Divide, &shapes, 0.01);
        assert_eq!(plain.len(), pieces);
        let few = [weave(0, 2, (0..pieces).flat_map(|i| strips(x(i), 2)).collect())];
        assert!(pathfinder_woven(Op::Divide, &shapes, &few, 0.01).iter().any(|s| s.key == 1), "{pieces} pieces");
        let many = [weave(0, 2, (0..pieces).flat_map(|i| strips(x(i), n)).collect())];
        crate::weld::WELDED_PIECES.with(|n| n.set(0));
        assert_eq!(pathfinder_woven(Op::Divide, &shapes, &many, 0.01), plain, "{pieces} pieces");
        // The points of a sweep past the limit are not gathered.
        let welded = crate::weld::WELDED_PIECES.with(std::cell::Cell::get);
        assert!(welded <= crate::SHAPE_BUILDER_MAX_MAP_EDGES, "{pieces} pieces: {welded} edges");
        let outcome = pathfinder_woven_outcome(Op::Divide, &shapes, &many, 0.01);
        assert_eq!(outcome, (plain, Err(PathOpsError::TooComplex)), "{pieces} pieces");
    }
}

/// An area that can't be swept leaves the shapes as they lie in the stack, which the outcome tells, also for
/// Divide with an open path. One with points that are not finite takes no other area with it and is no error.
#[test]
fn an_area_out_of_range_is_left_out() {
    let (shapes, good) = two();
    let line = PathData::single(SubPath::polyline(&[Point::new(-1.0, 7.0), Point::new(16.0, 7.0)], false));
    let cut = [shapes.as_slice(), &[shape(line, 3)]].concat();
    for far in [f64::NAN, f64::INFINITY, 1e15] {
        let triangle = SubPath::polyline(&[Point::ZERO, Point::new(far, 0.0), Point::new(9.0, far)], true);
        let weaves = [weave(0, 2, vec![raised(0, PathData::single(triangle))])];
        let outcome = if far.is_finite() { Err(PathOpsError::Degenerate) } else { Ok(()) };
        for shapes in [shapes.as_slice(), &cut] {
            let plain = pathfinder_with(Op::Divide, shapes, 0.01);
            assert_eq!(pathfinder_woven_outcome(Op::Divide, shapes, &weaves, 0.01), (plain, outcome), "{far} {} shapes", shapes.len());
        }
        for op in [Op::Divide, Op::Trim, Op::Merge, Op::Crop, Op::HardMix] {
            assert_eq!(pathfinder_woven(op, &shapes, &weaves, 0.01), pathfinder_with(op, &shapes, 0.01), "{far} {op:?}");
            if !far.is_finite() {
                let both = [weaves.as_slice(), &good].concat();
                assert_eq!(pathfinder_woven(op, &shapes, &both, 0.01), pathfinder_woven(op, &shapes, &good, 0.01), "{far} {op:?}");
            }
        }
    }
}

/// The order of the shapes over `p`, painted as a drawing would paint them.
fn painted(shapes: &[Shape], weave: &Weave, p: Point) -> Vec<usize> {
    let over = |path: &PathData, rule| craft_geom::hit::fill_contains(&path.to_bezpath(), rule, p);
    let mut order: Vec<usize> = (0..shapes.len()).collect();
    for r in weave.raised.iter().filter(|r| over(&r.area, r.rule)) {
        let of_part: Vec<usize> = order.iter().copied().filter(|i| weave.parts[r.part].contains(i)).collect();
        let place = order.iter().rposition(|i| weave.parts.iter().any(|p| p.contains(i))).unwrap() + 1;
        order.splice(place..place, of_part.iter().map(|i| i + shapes.len()));
        order.retain(|i| !of_part.contains(i));
        for i in &mut order {
            *i %= shapes.len();
        }
    }
    order.retain(|&i| over(&shapes[i].path, shapes[i].rule));
    order
}

/// The first of `points` that is not in one result with the label it is given with, or that is in a
/// result when it is given with none.
fn mislabeled<T: PartialEq>(results: &[(PathData, T)], points: &[(Point, Option<T>)]) -> Option<Point> {
    let paths: Vec<_> = results.iter().map(|(path, label)| (path.to_bezpath(), label)).collect();
    let wrong = |(p, label): &&(Point, Option<T>)| {
        let over = paths.iter().filter(|(path, _)| craft_geom::hit::fill_contains(path, FillRule::NonZero, *p));
        !over.map(|(_, label)| *label).eq(label.iter())
    };
    points.iter().find(wrong).map(|&(p, _)| p)
}

fn keys(results: Vec<Shape>) -> Vec<(PathData, u64)> {
    results.into_iter().map(|s| (s.path, s.key)).collect()
}

/// A result that lies on both sides of an area's edge is wrong on one of them.
#[test]
fn a_piece_that_an_area_should_split_is_found() {
    let (shapes, weaves) = two();
    let points = [(3.0, 2.0), (7.5, 7.5), (7.5, 2.5), (12.0, 8.0), (18.0, 2.0)].map(|p| {
        let p = Point::from(p);
        (p, painted(&shapes, &weaves[0], p).last().map(|&i| shapes[i].key))
    });
    assert_eq!(points.map(|(_, key)| key), [Some(1), Some(2), Some(1), Some(2), None]);
    for op in [Op::Divide, Op::Trim, Op::Merge] {
        assert_eq!(mislabeled(&keys(pathfinder_with(op, &shapes, 0.01)), &points), Some(Point::new(7.5, 2.5)), "{op:?}");
        assert_eq!(mislabeled(&keys(pathfinder_woven(op, &shapes, &weaves, 0.01)), &points), None, "{op:?}");
    }
}

/// Trim leaves two small pieces of the first circle, above and below the others and 25 apart. The
/// point that the property below looks for in every result is in one of them.
#[test]
fn a_result_of_two_small_pieces_far_apart_has_an_interior_point() {
    let circle = |x: f64, y: f64, r: f64| shapes::ellipse(Rect::new(x - r, y - r, x + r, y + r));
    let circles = [
        (21.299887163445938, 10.397809542736665, 13.072586233904907),
        (8.911728274625236, 11.654170685513735, 15.703356217298833),
        (0.0, 0.0, 8.0),
        (36.802885918804, 9.60928402113886, 22.069889720592133),
        (0.0, 0.0, 8.0),
    ];
    let shapes: Vec<Shape> = circles.iter().zip(0..).map(|(&(x, y, r), key)| shape(circle(x, y, r), key)).collect();
    let weaves = [weave(1, 3, vec![raised(0, circle(0.0, 0.0, 5.0))])];
    for op in [Op::Divide, Op::Trim, Op::Merge] {
        let results = pathfinder_woven(op, &shapes, &weaves, 0.01);
        assert!(!results.is_empty(), "{op:?}");
        for s in &results {
            let p = crate::interior_point(&s.path).unwrap_or_else(|| panic!("{op:?}: no point in {}", s.path.to_bezpath().to_svg()));
            assert_eq!(Some(s.key), painted(&shapes, &weaves[0], p).last().map(|&i| i as u64), "{op:?} at {p:?}");
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Circles in a weave between two that are not in it, raised in circles: every result has the key
    /// of the shape that is painted last at a point in it and at points on both sides of every edge,
    /// the results fill what the shapes fill, and a face for each order lists the shapes as they are
    /// painted.
    #[test]
    fn results_take_what_is_painted_last(
        circles in proptest::collection::vec((0.0..60.0f64, 0.0..60.0f64, 8.0..25.0f64), 5),
        areas_of in proptest::collection::vec((0usize..3, 0.0..60.0f64, 0.0..60.0f64, 5.0..25.0f64), 1..5),
    ) {
        let circle = |x: f64, y: f64, r: f64| shapes::ellipse(Rect::new(x - r, y - r, x + r, y + r));
        let shapes: Vec<Shape> = circles.iter().enumerate().map(|(i, &(x, y, r))| shape(circle(x, y, r), i as u64)).collect();
        let raised: Vec<Raised> = areas_of.iter().map(|&(p, x, y, r)| raised(p, circle(x, y, r))).collect();
        let weaves = [weave(1, 3, raised)];
        let filled = area(&crate::unite_all(&shapes.iter().map(|s| (&s.path, s.rule)).collect::<Vec<_>>()), FillRule::NonZero);
        // Points just inside and outside each circle, away from the edges of the others.
        let edges: Vec<(Point, f64)> =
            circles.iter().copied().chain(areas_of.iter().map(|&(_, x, y, r)| (x, y, r))).map(|(x, y, r)| (Point::new(x, y), r)).collect();
        let around = |&(center, r): &(Point, f64)| {
            (0..16i32).map(move |i| {
                let side = if i % 2 == 0 { -0.2 } else { 0.2 };
                center + craft_geom::Vec2::from_angle(f64::from(i / 2) * std::f64::consts::FRAC_PI_4 + 0.1) * (r + side)
            })
        };
        let points: Vec<(Point, Vec<usize>)> = edges
            .iter()
            .flat_map(around)
            .filter(|p| edges.iter().all(|&(center, r)| (p.distance(center) - r).abs() > 0.15))
            .map(|p| (p, painted(&shapes, &weaves[0], p)))
            .collect();
        let fronts: Vec<(Point, Option<u64>)> = points.iter().map(|(p, order)| (*p, order.last().map(|&i| i as u64))).collect();
        for op in [Op::Divide, Op::Trim, Op::Merge] {
            let results = pathfinder_woven(op, &shapes, &weaves, 0.01);
            prop_assert_eq!(mislabeled(&keys(results.clone()), &fronts), None, "{:?}", op);
            let total: f64 = results.iter().map(|s| area(&s.path, s.rule)).sum();
            prop_assert!((total - filled).abs() < 0.5, "{op:?}: {total} of {filled}");
            for s in &results {
                let p = crate::interior_point(&s.path).unwrap();
                prop_assert_eq!(Some(s.key), painted(&shapes, &weaves[0], p).last().map(|&i| i as u64), "{:?} at {:?}", op, p);
            }
        }
        let regions = regions_woven(&shapes, &weaves, 0.01, WovenSplit::Order);
        let orders: Vec<_> = points.into_iter().map(|(p, order)| (p, (!order.is_empty()).then_some(order))).collect();
        prop_assert_eq!(mislabeled(&regions.iter().map(|r| (r.path.clone(), r.sources.clone())).collect::<Vec<_>>(), &orders), None);
        for r in regions {
            let p = crate::interior_point(&r.path).unwrap();
            prop_assert_eq!(r.sources, painted(&shapes, &weaves[0], p), "at {:?}", p);
        }
    }
}
