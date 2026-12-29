//! The voxel skyline. The interlocking-L case is the one stencilcraft#199 tested through
//! StencilCraft's page nesting.

use craft_nest::Skyline;
use craft_nest::voxel::{Options, Part, PreparedParts, pack};
use kurbo::{BezPath, Rect, Shape};

/// An L 60 × 60 with 20-wide arms: along the top and down the left side.
fn l_piece() -> BezPath {
    let mut l = BezPath::new();
    l.move_to((0.0, 0.0));
    l.line_to((60.0, 0.0));
    l.line_to((60.0, 20.0));
    l.line_to((20.0, 20.0));
    l.line_to((20.0, 60.0));
    l.line_to((0.0, 60.0));
    l.close_path();
    l
}

#[test]
fn concave_pieces_share_a_gap_their_boxes_cannot() {
    let paths = [l_piece()];
    let bounds = paths[0].bounding_box();
    let parts = [Part::new(&paths, bounds), Part::new(&paths, bounds)];
    let area = Rect::new(0.0, 0.0, 80.0, 100.0);

    let mut sky = Skyline::new(area.width(), area.height());
    let boxes_fit = (0..2).all(|_| sky.find(60.0, 60.0).map(|(x, y)| sky.place(x, y, 60.0, 60.0)).is_some());
    assert!(!boxes_fit, "two 60 × 60 boxes do not fit 80 × 100");

    let out = pack(&parts, area, &Options::new(1.0)).expect("an 80 × 100 grid of 1 mm cells is within the limits");
    assert!(out.unplaced.is_empty(), "both Ls are placed");
    assert_eq!(out.placed.len(), 2);
    for p in &out.placed {
        assert!(p.x >= 0.0 && p.y >= 0.0, "{}, {}", p.x, p.y);
        assert!(p.x + 60.0 <= area.width() + 1e-6 && p.y + 60.0 <= area.height() + 1e-6, "{}, {}", p.x, p.y);
    }

    // The Ls are disjoint: no cell of the 1-unit grid is inside both. Both parts are the same L
    // with bounds at the origin, so a placement's x and y are its offset.
    let in_l = |i: i64, j: i64| (0..60).contains(&i) && (0..60).contains(&j) && (i < 20 || j < 20);
    let (a, b) = (&out.placed[0], &out.placed[1]);
    let (dx, dy) = ((b.x - a.x).round() as i64, (b.y - a.y).round() as i64);
    let overlap = (0..60).any(|i| (0..60).any(|j| in_l(i, j) && in_l(i - dx, j - dy)));
    assert!(!overlap, "the Ls overlap: offset {dx}, {dy}");
}

#[test]
fn a_grid_past_the_cell_limit_is_declined() {
    let paths = [l_piece()];
    let parts = [Part::new(&paths, paths[0].bounding_box())];
    // 10 000 × 10 000 cells is far past the limit: the caller falls back instead of waiting.
    assert!(pack(&parts, Rect::new(0.0, 0.0, 10_000.0, 10_000.0), &Options::new(1.0)).is_none());
    // So is a cell that is not a size. Without the guard a NaN cell would go on to place the
    // part, and a negative cell on a negative-sized area would give a grid of 80 × 100 cells.
    assert!(pack(&parts, Rect::new(0.0, 0.0, 80.0, 100.0), &Options::new(f64::NAN)).is_none());
    assert!(pack(&parts, Rect::new(0.0, 0.0, -80.0, -100.0), &Options::new(-1.0)).is_none());
    // An area that is not a size is declined too, instead of leaving every part unplaced.
    assert!(pack(&parts, Rect::new(0.0, 0.0, f64::NAN, 100.0), &Options::new(1.0)).is_none());
}

#[test]
fn parts_past_the_preparation_budget_are_declined_not_dropped() {
    let paths = [Rect::new(0.0, 0.0, 80.0, 80.0).to_path(0.1)];
    let parts: Vec<Part<'_>> = (0..40).map(|_| Part::new(&paths, paths[0].bounding_box())).collect();
    // 40 masks of 800 × 800 cells pass the budget, although a few of the squares would fit.
    assert!(pack(&parts, Rect::new(0.0, 0.0, 280.0, 200.0), &Options::new(0.1)).is_none());
}

fn placed(paths: &[BezPath], area: Rect) -> usize {
    let bounds = paths.iter().filter(|p| p.segments().next().is_some()).map(Shape::bounding_box).reduce(|a, b| a.union(b));
    let parts = [Part::new(paths, bounds.unwrap_or_default())];
    pack(&parts, area, &Options::new(1.0)).map_or(0, |o| o.placed.len())
}

#[test]
fn a_straight_open_line_is_placed() {
    let mut line = BezPath::new();
    line.move_to((0.0, 0.0));
    line.line_to((50.0, 0.0));
    assert_eq!(placed(&[line], Rect::new(0.0, 0.0, 100.0, 100.0)), 1);
}

#[test]
fn an_empty_path_does_not_grow_the_part() {
    // A 10 × 10 square at (50, 50) fits a 15 × 15 area; an empty path beside it adds nothing.
    let square = Rect::new(50.0, 50.0, 60.0, 60.0).to_path(0.1);
    assert_eq!(placed(&[square, BezPath::new()], Rect::new(0.0, 0.0, 15.0, 15.0)), 1);
}

#[test]
fn a_segment_after_a_close_is_kept() {
    // A triangle, closed, then a line from its start down to (0, 30) with no new MoveTo.
    let mut tail = BezPath::new();
    tail.move_to((0.0, 0.0));
    tail.line_to((10.0, 0.0));
    tail.line_to((10.0, 10.0));
    tail.close_path();
    tail.line_to((0.0, 30.0));
    let paths = [tail];
    let bounds = paths[0].bounding_box();
    let parts = [Part::new(&paths, bounds), Part::new(&paths, bounds)];
    let out = pack(&parts, Rect::new(0.0, 0.0, 10.0, 80.0), &Options::new(1.0)).expect("within the limits");
    assert_eq!(out.placed.len(), 2);
    let (a, b) = (&out.placed[0], &out.placed[1]);
    // The area is one part wide, so they stack, and the second must clear the first's 30-deep tail.
    assert!((b.y - a.y).abs() >= 29.0, "the second part overlaps the first's tail: {} and {}", a.y, b.y);
}

/// An L 60 × 60 turned half a turn: the arm along the bottom, the side up the right.
fn j_piece() -> BezPath {
    let mut j = BezPath::new();
    j.move_to((40.0, 0.0));
    j.line_to((60.0, 0.0));
    j.line_to((60.0, 60.0));
    j.line_to((0.0, 60.0));
    j.line_to((0.0, 40.0));
    j.line_to((40.0, 40.0));
    j.close_path();
    j
}

#[test]
fn a_part_drops_into_the_gap_under_another() {
    // The L fills the top-left; the J's arm slides under the L's top arm, so both fit 80 × 60.
    // Packing by the top of each column instead of its shape would put the J 20 lower, past the
    // area's bottom.
    let (l, j) = ([l_piece()], [j_piece()]);
    let parts = [Part::new(&l, l[0].bounding_box()), Part::new(&j, j[0].bounding_box())];
    let out = pack(&parts, Rect::new(0.0, 0.0, 80.0, 60.0), &Options::new(1.0)).expect("within the limits");
    assert!(out.unplaced.is_empty(), "unplaced: {:?}", out.unplaced);
    let jp = out.placed.iter().find(|p| p.index == 1).expect("the J is placed");
    assert_eq!((jp.x, jp.y), (20.0, 0.0));
}

#[test]
fn spacing_keeps_parts_apart_and_off_the_edges() {
    let paths = [Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1)];
    let bounds = paths[0].bounding_box();
    let parts = [Part::new(&paths, bounds), Part::new(&paths, bounds)];
    // Spacing 2 at cell 1 grows each square by one cell all round: 12 × 12, two to a 30 × 12 row.
    let out = pack(&parts, Rect::new(0.0, 0.0, 30.0, 12.0), &Options::new(1.0).with_spacing(2.0)).expect("within the limits");
    assert_eq!(out.placed.len(), 2);
    let (a, b) = (&out.placed[0], &out.placed[1]);
    assert_eq!((a.x, a.y, b.y), (1.0, 1.0, 1.0), "one cell clear of the edges");
    assert!((b.x - a.x).abs() >= 12.0, "the squares are 2 apart: {} and {}", a.x, b.x);
}

#[test]
fn a_quarter_turn_fits_exactly_and_its_affine_places_it() {
    // A 1 × 6 bar turned a quarter turn is 6 × 1, and must fit a 6 × 1 area exactly, although the
    // rotation leaves rounding noise in its bounds.
    let paths = [Rect::new(10.0, 10.0, 11.0, 16.0).to_path(0.1)];
    let parts = [Part::new(&paths, paths[0].bounding_box())];
    let area = Rect::new(100.0, 200.0, 106.0, 201.0);
    let out = pack(&parts, area, &Options::new(1.0).with_angles([90.0])).expect("within the limits");
    assert_eq!(out.placed.len(), 1, "unplaced: {:?}", out.unplaced);
    let p = &out.placed[0];
    assert_eq!(p.deg, 90.0);
    let placed = (p.affine * paths[0].clone()).bounding_box();
    let want = Rect::new(area.x0 + p.x, area.y0 + p.y, area.x0 + p.x + 6.0, area.y0 + p.y + 1.0);
    assert!(placed.x0 >= area.x0 - 1e-9 && placed.y0 >= area.y0 - 1e-9, "{placed:?}");
    for (got, want) in [(placed.x0, want.x0), (placed.y0, want.y0), (placed.x1, want.x1), (placed.y1, want.y1)] {
        assert!((got - want).abs() < 1e-9, "{placed:?} is not {want:?}");
    }
}

#[test]
fn parts_are_placed_in_the_callers_order_not_largest_first() {
    // A 2 × 2 and a 10 × 10 for a 10 × 10 area: only one fits. The caller put the small one first,
    // so it gets the room and the large one is left unplaced.
    let small = [Rect::new(0.0, 0.0, 2.0, 2.0).to_path(0.1)];
    let large = [Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1)];
    let parts = [Part::new(&small, small[0].bounding_box()), Part::new(&large, large[0].bounding_box())];
    let out = pack(&parts, Rect::new(0.0, 0.0, 10.0, 10.0), &Options::new(1.0)).expect("within the limits");
    assert_eq!(out.placed.iter().map(|p| p.index).collect::<Vec<_>>(), [0]);
    assert_eq!(out.unplaced, [1]);
}

#[test]
fn a_thin_arm_keeps_its_cells() {
    // A 0.1-high arm along the top of a 10 × 10 body, then a 10 × 10 square, on 1 mm cells: the
    // arm is a tenth of a cell, so a mask that counts covered area loses it and the square lands
    // across it. Every cell a part touches must count.
    let mut arm = BezPath::new();
    for (i, p) in [(0.0, 10.0), (30.0, 10.0), (30.0, 10.1), (10.0, 10.1), (10.0, 20.0), (0.0, 20.0)].into_iter().enumerate() {
        if i == 0 { arm.move_to(p) } else { arm.line_to(p) }
    }
    arm.close_path();
    let arm = [arm];
    let square = [Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1)];
    let parts = [Part::new(&arm, arm[0].bounding_box()), Part::new(&square, square[0].bounding_box())];
    let out = pack(&parts, Rect::new(0.0, 0.0, 30.0, 30.0), &Options::new(1.0)).expect("within the limits");
    let at = |i: usize| out.placed.iter().find(|p| p.index == i).map(|p| p.affine);
    let (Some(a), Some(s)) = (at(0), at(1)) else { panic!("both placed: unplaced {:?}", out.unplaced) };
    let arm_box = (a * Rect::new(10.0, 10.0, 30.0, 10.1).to_path(0.1)).bounding_box();
    let square_box = (s * square[0].clone()).bounding_box();
    let cross = arm_box.intersect(square_box);
    assert!(cross.width() <= 1e-9 || cross.height() <= 1e-9, "the square {square_box:?} is across the arm {arm_box:?}");
}

#[test]
fn a_curve_with_a_huge_control_point_does_not_panic() {
    // The control points are far outside the part, or not finite: the outline marking leaves such
    // a path to the fill instead of flattening it.
    for far in [1e300, f64::INFINITY, f64::NAN] {
        let mut curve = BezPath::new();
        curve.move_to((0.0, 0.0));
        curve.curve_to((far, 0.0), (10.0, far), (10.0, 10.0));
        curve.close_path();
        let paths = [curve];
        let parts = [Part::new(&paths, Rect::new(0.0, 0.0, 10.0, 10.0))];
        let _ = pack(&parts, Rect::new(0.0, 0.0, 30.0, 30.0), &Options::new(1.0));
    }
}

#[test]
fn outline_marking_is_bounded_by_the_preparation_budget() {
    // A zig-zag of many segments across a very wide, half-cell-high part: each segment walks every
    // column it crosses, so the work is declined instead of taking minutes.
    let mut zig = BezPath::new();
    zig.move_to((0.0, 0.0));
    for i in 0..400 {
        zig.line_to(((i + 1) as f64 * 250.0, if i % 2 == 0 { 0.5 } else { 0.0 }));
        zig.line_to((0.0, 0.25));
    }
    let paths = [zig];
    let parts = [Part::new(&paths, paths[0].bounding_box())];
    assert!(pack(&parts, Rect::new(0.0, 0.0, 100_000.0, 4.0), &Options::new(1.0)).is_none());
}

#[test]
fn a_curve_after_a_close_is_kept() {
    // A triangle, closed, then a thin curve from its start down to (0, 30) with no new MoveTo: the
    // curve is a hundredth of a cell wide, so only the outline marking keeps its cells.
    let mut tail = BezPath::new();
    tail.move_to((0.0, 0.0));
    tail.line_to((10.0, 0.0));
    tail.line_to((10.0, 10.0));
    tail.close_path();
    tail.curve_to((0.01, 10.0), (0.01, 20.0), (0.0, 30.0));
    let paths = [tail];
    let bounds = paths[0].bounding_box();
    let parts = [Part::new(&paths, bounds), Part::new(&paths, bounds)];
    let out = pack(&parts, Rect::new(0.0, 0.0, 10.0, 80.0), &Options::new(1.0)).expect("within the limits");
    assert_eq!(out.placed.len(), 2);
    let (a, b) = (&out.placed[0], &out.placed[1]);
    assert!((b.y - a.y).abs() >= 29.0, "the second part overlaps the first's curve: {} and {}", a.y, b.y);
}

#[test]
fn parts_prepared_once_fill_sheets_as_packing_the_rest_afresh_does() {
    // Ls and squares of different sizes, turned and spaced, over several sheets that do not start
    // at the origin: each sheet must come out as if only the parts left over had been passed.
    let shapes: Vec<[BezPath; 1]> = (0..12)
        .map(|i| {
            let side = 30.0 + f64::from(i);
            if i % 3 == 0 { [Rect::new(5.0, 5.0, 5.0 + side, 5.0 + side).to_path(0.1)] } else { [l_piece()] }
        })
        .collect();
    let part = |i: usize| Part::new(&shapes[i], shapes[i][0].bounding_box());
    let area = Rect::new(10.0, 20.0, 110.0, 130.0);
    let options = Options::new(1.0).with_angles([0.0, 90.0, 180.0, 270.0]).with_spacing(2.0);

    let all: Vec<Part<'_>> = (0..shapes.len()).map(part).collect();
    let prepared = PreparedParts::new(&all, &options).expect("within the limits");
    let mut left: Vec<usize> = (0..shapes.len()).collect();
    let mut sheets = 0;
    while !left.is_empty() {
        let rest: Vec<Part<'_>> = left.iter().map(|&i| part(i)).collect();
        let fresh = pack(&rest, area, &options).expect("within the limits");
        let out = prepared.pack(&left, area).expect("within the limits");
        assert!(!out.placed.is_empty(), "every part fits an empty sheet");
        let got: Vec<_> = out.placed.iter().map(|p| (p.index, p.deg, p.x, p.y, p.affine)).collect();
        let want: Vec<_> = fresh.placed.iter().map(|p| (left[p.index], p.deg, p.x, p.y, p.affine)).collect();
        assert_eq!(got, want, "sheet {sheets}");
        assert_eq!(out.unplaced, fresh.unplaced.iter().map(|&i| left[i]).collect::<Vec<_>>());
        left = out.unplaced;
        sheets += 1;
    }
    assert!(sheets > 1, "the parts need more than one sheet");
}

#[test]
fn an_index_with_no_part_is_left_unplaced() {
    let paths = [l_piece()];
    let parts = [Part::new(&paths, paths[0].bounding_box())];
    let prepared = PreparedParts::new(&parts, &Options::new(1.0)).expect("within the limits");
    let out = prepared.pack(&[7, 0], Rect::new(0.0, 0.0, 60.0, 60.0)).expect("within the limits");
    assert_eq!(out.placed.iter().map(|p| p.index).collect::<Vec<_>>(), [0]);
    assert_eq!(out.unplaced, [7]);
}
