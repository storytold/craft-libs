//! Snapping to targets within a tolerance.

use craft_behavior::Axis;
use craft_behavior::geometry::{SNAP_PX, SnapAnchor, SnapKind, SnapKinds, SnapTarget, SnapTargets, snap_both};
use kurbo::{Point, Rect, Vec2};

fn guide(along: Axis, position: f64) -> SnapTarget {
    SnapTarget::new(along, position, SnapKind::Guide)
}

#[test]
fn a_moving_rect_snaps_its_nearest_edge_or_centre() {
    let mut targets = SnapTargets::new();
    targets.add(guide(Axis::Y, 100.0));
    targets.add(guide(Axis::X, 50.0));
    let (offset, _) = targets.snap_rect(Rect::new(76.0, 53.0, 120.0, 90.0), 4.0);
    assert_eq!(offset, Vec2::new(2.0, -3.0));
    let (offset, lines) = targets.snap_rect(Rect::new(10.0, 10.0, 20.0, 20.0), 4.0);
    assert_eq!(offset, Vec2::ZERO);
    assert!(lines.is_empty());
}

#[test]
fn a_moving_rect_skips_the_kinds_left_out() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Selection));
    let rect = Rect::new(76.0, 53.0, 98.0, 90.0);
    let (offset, lines) = targets.snap_rect(rect, 4.0);
    assert_eq!(offset.x, 2.0, "the selection's edge snaps by default");
    assert_eq!(lines.len(), 1);
    let (offset, lines) = targets.snap_rect_of(rect, 4.0, SnapKinds::ALL.without(SnapKind::Selection));
    assert_eq!((offset, lines.len()), (Vec2::ZERO, 0), "a moved selection ignores the selection's edges");
}

/// A target that leaves out the moved box's bottom: the bottom neither snaps to it nor draws its line, the top and the
/// centre still do, and another target at the same place still takes the bottom.
#[test]
fn a_target_leaves_the_excepted_part_of_a_moved_box_alone() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::X, 500.0, SnapKind::LayerEdge).except(SnapAnchor::HighEdge));
    let at_top = |top: f64| Rect::new(0.0, top, 150.0, top + 80.0);
    for top in [417.0, 420.0, 423.0] {
        let (offset, lines) = targets.snap_rect(at_top(top), SNAP_PX);
        assert_eq!((offset, lines.len()), (Vec2::ZERO, 0), "bottom at {}", top + 80.0);
    }
    for (top, lands) in [(503.0, 500.0), (463.0, 460.0)] {
        let (offset, lines) = targets.snap_rect(at_top(top), SNAP_PX);
        assert_eq!((top + offset.y, lines.len()), (lands, 1), "top at {top}");
    }
    assert_eq!(targets.snap_point(Point::new(0.0, 503.0), SNAP_PX).0.y, 500.0, "a point has no edges");
    targets.add(guide(Axis::X, 500.0));
    let (offset, lines) = targets.snap_rect(at_top(423.0), SNAP_PX);
    assert_eq!((offset.y, lines.len()), (-3.0, 1), "the guide at the same place takes the bottom");
}

/// Another target pulls the box so its bottom lands on a target that leaves the bottom out: only the pull draws a line.
#[test]
fn an_excepted_part_that_lands_on_the_target_draws_no_line() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::X, 500.0, SnapKind::LayerEdge).except(SnapAnchor::HighEdge));
    targets.add(guide(Axis::X, 420.0));
    let (offset, lines) = targets.snap_rect(Rect::new(0.0, 423.0, 150.0, 503.0), SNAP_PX);
    assert_eq!(offset, Vec2::new(0.0, -3.0), "the guide takes the top");
    assert_eq!(lines.iter().map(|l| l.position).collect::<Vec<_>>(), [420.0]);
}

#[test]
fn a_spanned_target_catches_only_a_box_that_overlaps_its_span_on_the_other_axis() {
    let mut targets = SnapTargets::new();
    // A layer on page 2: its left edge at x 100 spans y 1200 to 1300.
    targets.add_rect(Rect::new(100.0, 1200.0, 300.0, 1300.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add(guide(Axis::Y, 400.0));

    // Over page 1, 2 units right of the edge's line but far from its span: no snap.
    let (offset, lines) = targets.snap_rect(Rect::new(102.0, 50.0, 150.0, 90.0), 4.0);
    assert_eq!((offset, lines.len()), (Vec2::ZERO, 0), "a box over page 1 is not caught by page 2's layer");
    // Beside the layer on page 2: caught.
    let (offset, _) = targets.snap_rect(Rect::new(102.0, 1210.0, 150.0, 1240.0), 4.0);
    assert_eq!(offset.x, -2.0, "a box overlapping the span snaps to the edge");

    // A point the same way.
    let (at, lines) = targets.snap_point(Point::new(102.0, 60.0), 4.0);
    assert_eq!((at, lines.len()), (Point::new(102.0, 60.0), 0));
    let (at, _) = targets.snap_point(Point::new(102.0, 1250.0), 4.0);
    assert_eq!(at.x, 100.0);

    // A full-height guide catches a box anywhere along it.
    let (offset, _) = targets.snap_rect(Rect::new(402.0, 50.0, 450.0, 90.0), 4.0);
    assert_eq!(offset.x, -2.0, "an unspanned target is unchanged");
}

/// With `reach_past_spans` (Photoshop's layer edges), a spanned target catches a box anywhere along its line: boxes
/// side by side align their tops, and the snapped line still reaches from one box to the other.
#[test]
fn reach_past_spans_lets_a_box_beside_a_layer_snap_to_its_edge() {
    let mut targets = SnapTargets::new().reach_past_spans();
    // A layer at x 300..350, y 200..260.
    targets.add_rect(Rect::new(300.0, 200.0, 350.0, 260.0), SnapKind::LayerEdge, SnapKind::LayerCenter);

    // A box left of the layer, its top 3 units above the layer's top: no overlap in x, still caught.
    let (offset, lines) = targets.snap_rect(Rect::new(40.0, 197.0, 90.0, 237.0), 4.0);
    assert_eq!(offset.y, 3.0, "the box's top snaps to the layer's top");
    let line = lines.iter().find(|l| l.along == Axis::X).expect("a horizontal smart guide");
    assert_eq!(line.span, Some((40.0, 350.0)), "the guide runs from the box to the layer");

    // A point the same way.
    let (at, _) = targets.snap_point(Point::new(60.0, 202.0), 4.0);
    assert_eq!(at.y, 200.0);

    // The filtered copy keeps the reach.
    let (offset, _) = targets.filtered(|kind| kind == SnapKind::LayerEdge).snap_rect(Rect::new(40.0, 197.0, 90.0, 237.0), 4.0);
    assert_eq!(offset.y, 3.0, "Snap To with a kind off keeps the reach");
}

/// storytold/photocraft#27081: a guide drawn across one board only (y 0..100) pulls there and not beside it, also with
/// `reach_past_spans`, for a point, a box and a coordinate whose extent is known. A dragged guide, which gives no extent,
/// still meets it.
#[test]
fn a_target_with_a_pull_extent_leaves_alone_what_lies_outside_it() {
    let mut targets = SnapTargets::new().reach_past_spans();
    targets.add(guide(Axis::Y, 100.0).pulls_within((0.0, 100.0)));

    let boxed = |y: f64| targets.snap_rect(Rect::new(102.0, y, 140.0, y + 40.0), 4.0);
    assert_eq!(boxed(80.0).0.x, -2.0, "partly on the board");
    assert_eq!(boxed(110.0), (Vec2::ZERO, Vec::new()), "below the board");
    assert_eq!(targets.snap_point(Point::new(102.0, 50.0), 4.0).0.x, 100.0);
    assert_eq!(targets.snap_point(Point::new(102.0, 150.0), 4.0).0.x, 102.0);
    let at = |across: (f64, f64)| targets.nearest_at(Axis::Y, 102.0, across, 4.0, SnapKinds::ALL).is_some();
    assert!(at((80.0, 120.0)) && !at((110.0, 150.0)));
    assert!(targets.nearest(Axis::Y, 102.0, 4.0).is_some(), "no extent given");
}

/// storytold/photocraft#28864: the snap on one axis can move a box past the end of a limited guide that pulls it on the
/// other. That guide lets go, with its line, and the other axis keeps its snap.
#[test]
fn a_limited_guide_lets_go_of_a_box_the_other_axis_moves_past_its_end() {
    // A board of 400 x 400 with a guide of its own at x 350, and one across the whole canvas at y 442.
    let mut targets = SnapTargets::new().reach_past_spans();
    targets.add(guide(Axis::Y, 350.0).pulls_within((0.0, 400.0)));
    targets.add(guide(Axis::X, 442.0));
    let (offset, lines) = targets.snap_rect(Rect::new(353.0, 399.0, 403.0, 439.0), 4.0);
    assert_eq!(offset, Vec2::new(0.0, 3.0), "the box lands below the board");
    assert!(lines.iter().all(|l| l.along == Axis::X) && !lines.is_empty(), "{lines:?}");
    // Two units higher it still lies on the board where it lands.
    let (offset, lines) = targets.snap_rect(Rect::new(353.0, 396.0, 403.0, 439.0), 4.0);
    assert_eq!(offset, Vec2::new(-3.0, 3.0));
    assert!(lines.iter().any(|l| l.along == Axis::Y), "{lines:?}");
    // It lands touching the end of the guide's extent.
    let (offset, _) = targets.snap_rect(Rect::new(353.3, 399.1, 403.3, 441.1), 4.0);
    assert!((offset - Vec2::new(-3.3, 0.9)).hypot() < 1e-6, "{offset:?}");
}

/// Where each of two limited guides moves a box off the other, the nearer one alone holds.
#[test]
fn of_two_limited_guides_that_exclude_each_other_the_nearer_holds() {
    let mut targets = SnapTargets::new();
    targets.add(guide(Axis::Y, 100.0).pulls_within((0.0, 50.0)));
    targets.add(guide(Axis::X, 53.0).pulls_within((101.0, 200.0)));
    // The top left corner at (102, 50): x 100 lets the right edge leave 101.., y 53 lets the top leave ..50.
    let (offset, lines) = targets.snap_rect(Rect::new(102.0, 50.0, 102.5, 90.0), 4.0);
    assert_eq!(offset, Vec2::new(-2.0, 0.0));
    assert!(lines.iter().all(|l| l.along == Axis::Y) && !lines.is_empty(), "{lines:?}");
}

/// A box whose chosen guide lets go after the other axis's snap tries its next guide in reach.
#[test]
fn a_box_whose_guide_lets_go_snaps_to_the_next_guide_in_reach() {
    let mut targets = SnapTargets::new();
    targets.add(guide(Axis::Y, 100.0).pulls_within((0.0, 10.0)));
    targets.add(guide(Axis::Y, 101.0));
    targets.add(guide(Axis::X, 11.0));
    // The left edge is 0.5 from the limited guide and 1.5 from the unlimited one. The top snaps from 8 to 11,
    // moving the box past the end of the limited guide's extent.
    let (offset, lines) = targets.snap_rect(Rect::new(99.5, 8.0, 139.5, 40.0), 4.0);
    assert_eq!(offset, Vec2::new(1.5, 3.0));
    assert!(lines.iter().any(|l| l.along == Axis::Y && l.position == 101.0), "{lines:?}");
    assert!(lines.iter().any(|l| l.along == Axis::X && l.position == 11.0), "{lines:?}");
}

/// A point settles through the same rule as [`snap_both`], including the issue's crossing of limited guides.
#[test]
fn a_point_and_snap_both_settle_through_the_same_rule() {
    let mut targets = SnapTargets::new();
    targets.add(guide(Axis::Y, 100.0).pulls_within((0.0, 100.0)));
    targets.add(guide(Axis::X, 102.0).pulls_within((0.0, 100.0)));
    targets.add(guide(Axis::X, 98.0).pulls_within((101.0, 200.0)));
    let from = Point::new(102.0, 99.0);
    let (at, lines) = targets.snap_point(from, 4.0);
    assert_eq!(at, Point::new(100.0, 99.0));
    assert!(lines.iter().all(|l| l.along == Axis::Y) && !lines.is_empty(), "{lines:?}");
    let nearest =
        |along: Axis, value: f64, across: f64| targets.nearest_at(along, value, (across, across), 4.0, SnapKinds::ALL).map_or(value, |t| t.position);
    let settled = snap_both(
        from.y,
        |y| nearest(Axis::Y, from.x, y),
        |x| nearest(Axis::X, from.y, x),
        |y| {
            targets
                .nearest_at(Axis::Y, 100.0, (from.y, from.y), 4.0, SnapKinds::ALL)
                .is_some_and(|_| targets.nearest_at(Axis::Y, 100.0, (y, y), 0.0, SnapKinds::ALL).is_some())
        },
    );
    assert_eq!(at, settled, "point snapping and snap_both agree");
}

/// The same for a point: x snaps first, and a y that lands beside the x guide's extent holds alone, unless it is only
/// reached from the snapped x.
#[test]
fn a_limited_guide_lets_go_of_a_point_the_other_axis_moves_past_its_end() {
    let vertical = guide(Axis::Y, 100.0).pulls_within((0.0, 100.0));
    let landing = |horizontal: SnapTarget, from: Point| {
        let mut targets = SnapTargets::new();
        targets.add(vertical);
        targets.add(horizontal);
        let (at, lines) = targets.snap_point(from, 4.0);
        let on = |along: Axis| lines.iter().any(|l| l.along == along);
        assert_eq!((on(Axis::Y), on(Axis::X)), (at.x != from.x, at.y != from.y), "a line for each snap held");
        let nearest = |along: Axis, value: f64, across: f64| {
            targets.nearest_at(along, value, (across, across), 4.0, SnapKinds::ALL).map_or(value, |t| t.position)
        };
        let holds = |y: f64| {
            let first = targets.nearest_at(Axis::Y, from.x, (from.y, from.y), 4.0, SnapKinds::ALL);
            first.is_none_or(|t| targets.nearest_at(Axis::Y, t.position, (y, y), 0.0, SnapKinds::ALL).is_some())
        };
        let settled = snap_both(from.y, |y| nearest(Axis::Y, from.x, y), |x| nearest(Axis::X, from.y, x), holds);
        assert_eq!(settled, at, "a coordinate snapped on its own settles the same way");
        at
    };
    let from = Point::new(102.0, 99.0);
    assert_eq!(landing(guide(Axis::X, 102.0), from), Point::new(102.0, 102.0));
    assert_eq!(landing(guide(Axis::X, 98.0), from), Point::new(100.0, 98.0), "within the extent both hold");
    assert_eq!(landing(guide(Axis::X, 102.0).pulls_within((0.0, 100.0)), from), Point::new(100.0, 99.0));
}

/// storytold/photocraft#15155: a rect snapped by its edges does not move its centre onto a target, and snaps only on
/// the axes asked for.
#[test]
fn an_edges_only_rect_skips_its_centre_and_the_axes_left_out() {
    let mut targets = SnapTargets::new();
    targets.add(guide(Axis::Y, 100.0));
    targets.add(guide(Axis::X, 50.0));
    // The centre x (99) is 1 from the guide at 100, the edges (79, 119) are far from it.
    let rect = Rect::new(79.0, 52.0, 119.0, 90.0);
    let (all, _) = targets.snap_rect(rect, 4.0);
    assert_ne!(all.x, 0.0, "snap_rect moves the centre onto the guide");
    let (edges, _) = targets.snap_rect_edges_of(rect, 4.0, SnapKinds::ALL, &[Axis::Y, Axis::X]);
    assert_eq!(edges.x, 0.0, "the centre is no anchor");
    assert_ne!(edges.y, 0.0, "the top edge still snaps to the guide at y 50");
    let (x_only, lines) = targets.snap_rect_edges_of(rect, 4.0, SnapKinds::ALL, &[Axis::Y]);
    assert_eq!(x_only.y, 0.0, "no snap across y when only Axis::Y lines are asked for");
    assert!(lines.iter().all(|l| l.along == Axis::Y), "no line on the axis left out");
}

fn layers(rects: &[Rect]) -> SnapTargets {
    let mut targets = SnapTargets::new().reach_past_spans();
    for r in rects {
        targets.add_rect(*r, SnapKind::LayerEdge, SnapKind::LayerCenter);
    }
    targets
}

#[test]
fn equal_gaps_in_a_row_are_marked_at_the_mean_of_the_neighbours_centres() {
    // A 100,100 to 300,260 and C 400,100 to 500,200; B moved to 600,100 to 750,220: gaps of 100 and 100.
    let targets = layers(&[Rect::new(100.0, 100.0, 300.0, 260.0), Rect::new(400.0, 100.0, 500.0, 200.0)]);
    let gaps = targets.equal_gaps(Rect::new(600.0, 100.0, 750.0, 220.0));
    assert_eq!(gaps.len(), 2, "{gaps:?}");
    let ends: Vec<_> = gaps.iter().map(|g| g.ends()).collect();
    assert!(ends.contains(&(Point::new(300.0, 165.0), Point::new(400.0, 165.0))), "{ends:?}");
    assert!(ends.contains(&(Point::new(500.0, 155.0), Point::new(600.0, 155.0))), "{ends:?}");
    assert!(gaps.iter().all(|g| g.along == Axis::X && g.len() == 100.0));
}

#[test]
fn unequal_or_touching_gaps_are_not_marked() {
    let targets = layers(&[Rect::new(100.0, 100.0, 300.0, 260.0), Rect::new(400.0, 100.0, 500.0, 200.0)]);
    assert!(targets.equal_gaps(Rect::new(601.0, 100.0, 751.0, 220.0)).is_empty(), "gaps of 100 and 101");
    assert!(targets.equal_gaps(Rect::new(400.0, 300.0, 500.0, 400.0)).is_empty(), "nothing beside the moved box");
    let touching = layers(&[Rect::new(0.0, 0.0, 100.0, 100.0), Rect::new(100.0, 0.0, 200.0, 100.0)]);
    assert!(touching.equal_gaps(Rect::new(200.0, 0.0, 300.0, 100.0)).is_empty(), "gaps of 0");
}

#[test]
fn equal_gaps_in_a_column_follow_the_same_rule_turned() {
    // A 100,50 to 300,150 and C 120,250 to 220,310 (unequal sizes); B moved to 145,410 to 295,490.
    let targets = layers(&[Rect::new(100.0, 50.0, 300.0, 150.0), Rect::new(120.0, 250.0, 220.0, 310.0)]);
    let gaps = targets.equal_gaps(Rect::new(145.0, 410.0, 295.0, 490.0));
    let ends: Vec<_> = gaps.iter().map(|g| g.ends()).collect();
    assert_eq!(ends, [(Point::new(185.0, 150.0), Point::new(185.0, 250.0)), (Point::new(195.0, 310.0), Point::new(195.0, 410.0))]);
}

#[test]
fn each_neighbouring_pair_must_overlap_across_the_run() {
    let targets = layers(&[Rect::new(100.0, 50.0, 300.0, 150.0), Rect::new(120.0, 250.0, 220.0, 310.0)]);
    assert!(targets.equal_gaps(Rect::new(600.0, 410.0, 750.0, 490.0)).is_empty(), "overlaps neither");
    assert!(targets.equal_gaps(Rect::new(225.0, 410.0, 375.0, 490.0)).is_empty(), "overlaps A, not its neighbour C");
    let gaps = targets.equal_gaps(Rect::new(210.0, 410.0, 360.0, 490.0));
    assert!(gaps.iter().any(|g| g.position == 227.5), "10 px of overlap with C is enough: {gaps:?}");
}

#[test]
fn the_moved_object_in_the_middle_marks_both_gaps() {
    // A 100,50 to 300,150, C 120,450 to 220,510; B dropped at 160,260 to 310,340: gaps 110 and 110.
    let targets = layers(&[Rect::new(100.0, 50.0, 300.0, 150.0), Rect::new(120.0, 450.0, 220.0, 510.0)]);
    let gaps = targets.equal_gaps(Rect::new(160.0, 260.0, 310.0, 340.0));
    let at: Vec<_> = gaps.iter().map(|g| (g.position, g.len())).collect();
    assert_eq!(at, [(217.5, 110.0), (202.5, 110.0)]);
}

#[test]
fn the_moved_object_first_marks_both_gaps() {
    // C 40,0 to 60,20 and D 80,0 to 100,20; B moved to 0,0 to 20,20 before them: gaps of 20 and 20.
    let targets = layers(&[Rect::new(40.0, 0.0, 60.0, 20.0), Rect::new(80.0, 0.0, 100.0, 20.0)]);
    let gaps = targets.equal_gaps(Rect::new(0.0, 0.0, 20.0, 20.0));
    let ends: Vec<_> = gaps.iter().map(|g| g.ends()).collect();
    assert_eq!(ends, [(Point::new(20.0, 10.0), Point::new(40.0, 10.0)), (Point::new(60.0, 10.0), Point::new(80.0, 10.0))]);
    assert!(targets.equal_gaps(Rect::new(1.0, 0.0, 21.0, 20.0)).is_empty(), "gaps of 19 and 20");
}

#[test]
fn every_gap_of_a_longer_equal_run_is_marked() {
    // 20 wide objects with gaps of 20, then one 30 further on: along x, and turned along y.
    let at = |start: f64| Rect::new(start, 0.0, start + 20.0, 20.0);
    let turned = |r: Rect| Rect::new(r.y0, r.x0, r.y1, r.x1);
    let row = [0.0, 40.0, 80.0, 120.0, 170.0].map(at);
    for (along, objects) in [(Axis::X, row), (Axis::Y, row.map(turned))] {
        // Each object of the run in turn is the moved one: first, in between and last.
        for moved in 0..4 {
            let others: Vec<Rect> = objects.iter().enumerate().filter(|&(i, _)| i != moved).map(|(_, r)| *r).collect();
            let gaps = layers(&others).equal_gaps(objects[moved]);
            let spans: Vec<_> = gaps.iter().map(|g| (g.along, g.span)).collect();
            let run = [(along, (20.0, 40.0)), (along, (60.0, 80.0)), (along, (100.0, 120.0))];
            assert_eq!(spans, run, "object {moved} moved: the equal run whole, not the gap of 30");
        }
    }
}

#[test]
fn a_run_through_the_moved_object_does_not_drift() {
    // Gaps of 19.6 and 20, the moved box, then 20.4 and 20.8: each neighbouring pair is equal, the two ends are not.
    let at = |start: f64| Rect::new(start, 0.0, start + 20.0, 20.0);
    let gaps = layers(&[at(0.0), at(39.6), at(120.0), at(160.8)]).equal_gaps(at(79.6));
    assert!(gaps.len() >= 2, "the gaps beside the moved box: {gaps:?}");
    let mean = (20.0 + 20.4) / 2.0;
    assert!(gaps.iter().all(|g| (g.len() - mean).abs() < 0.5), "each gap equals the mean of those two: {gaps:?}");
}

#[test]
fn equal_gaps_ignore_other_kinds_of_rect() {
    let mut targets = SnapTargets::new();
    targets.add_rect(Rect::new(100.0, 100.0, 300.0, 260.0), SnapKind::Selection, SnapKind::Selection);
    targets.add_rect(Rect::new(400.0, 100.0, 500.0, 200.0), SnapKind::Bounds, SnapKind::Center);
    assert!(targets.equal_gaps(Rect::new(600.0, 100.0, 750.0, 220.0)).is_empty());
}

#[test]
fn an_object_without_lines_is_a_neighbour_but_no_target() {
    let mut targets = SnapTargets::new().reach_past_spans();
    targets.add_object(Rect::new(100.0, 100.0, 300.0, 260.0));
    targets.add_object(Rect::new(400.0, 100.0, 500.0, 200.0));
    assert!(targets.is_empty(), "no snap line of its own");
    assert_eq!(targets.equal_gaps(Rect::new(600.0, 100.0, 750.0, 220.0)).len(), 2);
}

/// The issue's column at 100 %: A 100,50 to 300,150 and C 120,250 to 220,310 in a 1000 x 800 document; B (150 x 80) makes
/// gaps of 100 and 100 with its top at 410.
fn column() -> SnapTargets {
    let mut targets = SnapTargets::new().reach_past_spans().pull_to_equal_gaps();
    targets.add_rect(Rect::new(0.0, 0.0, 1000.0, 800.0), SnapKind::Bounds, SnapKind::Center);
    targets.add_rect(Rect::new(100.0, 50.0, 300.0, 150.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add_rect(Rect::new(120.0, 250.0, 220.0, 310.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets
}

fn b_at_top(top: f64) -> Rect {
    Rect::new(145.0, top, 295.0, top + 80.0)
}

#[test]
fn a_moved_box_snaps_to_equal_spacing_a_pixel_further_than_to_an_edge() {
    let targets = column();
    for top in [412.0, 415.0, 418.0] {
        let (offset, _) = targets.snap_rect(b_at_top(top), SNAP_PX);
        assert_eq!(top + offset.y, 410.0, "top at {top}");
        assert_eq!(targets.equal_gaps(b_at_top(top) + offset).len(), 2, "top at {top} lands on equal gaps");
    }
    for top in [419.0, 425.0] {
        let (offset, _) = targets.snap_rect(b_at_top(top), SNAP_PX);
        assert_eq!(offset.y, 0.0, "top at {top} is out of reach");
    }
    let edges = targets.snap_rect_edges_of(b_at_top(416.0), SNAP_PX, SnapKinds::ALL, &[Axis::X]).0;
    assert_eq!(edges.y, -6.0, "an edges-only snap pulls too");
}

#[test]
fn equal_spacing_pulls_along_a_row_too() {
    // A 100,100 to 300,260 and C 400,100 to 500,200; B (150 x 120) makes gaps of 100 and 100 with its left edge at 600.
    let mut targets = SnapTargets::new().reach_past_spans().pull_to_equal_gaps();
    targets.add_rect(Rect::new(100.0, 100.0, 300.0, 260.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add_rect(Rect::new(400.0, 100.0, 500.0, 200.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    let b = |left: f64| Rect::new(left, 130.0, left + 150.0, 250.0);
    assert_eq!(targets.snap_rect(b(608.0), SNAP_PX).0.x, -8.0);
    assert_eq!(targets.snap_rect(b(609.0), SNAP_PX).0.x, 0.0);
}

#[test]
fn a_box_between_two_objects_snaps_to_the_middle() {
    // A 100,50 to 300,150 and C 120,450 to 220,510; B (80 tall) centred between them has its top at 260.
    let mut targets = SnapTargets::new().reach_past_spans().pull_to_equal_gaps();
    targets.add_rect(Rect::new(100.0, 50.0, 300.0, 150.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add_rect(Rect::new(120.0, 450.0, 220.0, 510.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    let (offset, _) = targets.snap_rect(Rect::new(160.0, 265.0, 310.0, 345.0), SNAP_PX);
    assert_eq!(offset.y, -5.0);
}

#[test]
fn an_equal_gap_the_other_axis_snaps_away_from_does_not_pull() {
    // B's left edge at 219 snaps to C's right edge 220, which leaves B beside the column instead of under C: the equal
    // gap at 410 no longer holds where B lands, so its top stays.
    let (offset, _) = column().snap_rect(Rect::new(219.0, 415.0, 369.0, 495.0), SNAP_PX);
    assert_eq!(offset, Vec2::new(1.0, 0.0));
    let landed = Rect::new(219.0, 415.0, 369.0, 495.0) + offset;
    assert!(column().equal_gaps(landed).is_empty());
}

#[test]
fn the_other_axis_snap_can_bring_a_box_level_with_a_row() {
    // A 0,0 to 100,100 and C 300,0 to 400,100, whose edges catch only what overlaps them; B (50 x 50) just below the
    // row. The guide at y 95 lifts B into the row, where x 175 centres it between A and C with gaps of 75.
    let mut targets = SnapTargets::new().pull_to_equal_gaps();
    targets.add_rect(Rect::new(0.0, 0.0, 100.0, 100.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add_rect(Rect::new(300.0, 0.0, 400.0, 100.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add(guide(Axis::X, 95.0));
    let (offset, _) = targets.snap_rect(Rect::new(178.0, 100.0, 228.0, 150.0), SNAP_PX);
    assert_eq!(offset, Vec2::new(-3.0, -5.0));
}

/// The equal gap moves the box past the end of the guide that brought it level with the row: the gap goes, not the
/// guide.
#[test]
fn a_guide_holds_where_the_equal_gap_that_moved_the_box_past_its_end_goes() {
    let mut targets = SnapTargets::new().pull_to_equal_gaps();
    targets.add_rect(Rect::new(0.0, 0.0, 100.0, 100.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add_rect(Rect::new(300.0, 0.0, 400.0, 100.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add(guide(Axis::X, 95.0).pulls_within((226.0, 400.0)));
    let (offset, lines) = targets.snap_rect(Rect::new(178.0, 100.0, 228.0, 150.0), SNAP_PX);
    assert_eq!(offset, Vec2::new(0.0, -5.0));
    assert!(lines.iter().any(|l| l.along == Axis::X && l.position == 95.0), "{lines:?}");
}

/// The other way round: a guide's snap moves the box off the row, then the other axis's edge snap moves it past that
/// guide's end. With the guide gone, the equal gap holds again.
#[test]
fn an_equal_gap_comes_back_where_the_guide_that_moved_the_box_off_it_lets_go() {
    let mut targets = SnapTargets::new().pull_to_equal_gaps();
    targets.add_rect(Rect::new(0.0, 0.0, 100.0, 100.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add_rect(Rect::new(300.0, 0.0, 400.0, 100.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    targets.add(guide(Axis::X, 101.0).pulls_within((100.0, 180.0)));
    targets.add(guide(Axis::Y, 232.0));
    let (offset, _) = targets.snap_rect(Rect::new(177.0, 97.0, 227.0, 147.0), SNAP_PX);
    assert_eq!(offset, Vec2::new(-2.0, 0.0));
}

#[test]
fn a_nearer_edge_or_centre_wins_over_equal_spacing() {
    // B's top at 404: the document's centre line 400 is 4 away, the equal gap 410 is 6 away.
    let (offset, lines) = column().snap_rect(b_at_top(404.0), SNAP_PX);
    assert_eq!(offset.y, -4.0);
    assert!(lines.iter().any(|l| l.kind == SnapKind::Center && l.position == 400.0), "{lines:?}");
}

#[test]
fn equal_spacing_pulls_only_when_asked_and_only_with_layers() {
    let mut plain = SnapTargets::new().reach_past_spans();
    plain.add_rect(Rect::new(100.0, 50.0, 300.0, 150.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    plain.add_rect(Rect::new(120.0, 250.0, 220.0, 310.0), SnapKind::LayerEdge, SnapKind::LayerCenter);
    assert_eq!(plain.snap_rect(b_at_top(415.0), SNAP_PX).0.y, 0.0, "without pull_to_equal_gaps");
    let no_layers = column().filtered(|k| k != SnapKind::LayerEdge);
    assert_eq!(no_layers.snap_rect(b_at_top(415.0), SNAP_PX).0.y, 0.0, "without layer edges");
    let kinds = SnapKinds::ALL.without(SnapKind::LayerEdge);
    assert_eq!(column().snap_rect_of(b_at_top(415.0), SNAP_PX, kinds).0.y, 0.0, "layer edges left out of the kinds");
}

/// A moved box's centre on another layer's centre draws the guide from one centre to the other, not across both boxes
/// (Photoshop); its edges on that layer's edges still run from the far end of one to the far end of the other, and an
/// overlapping box keeps the guide across both.
#[test]
fn a_centre_guide_runs_between_the_two_centres() {
    let mut targets = SnapTargets::new().reach_past_spans();
    let layer = Rect::new(400.0, 100.0, 500.0, 200.0);
    targets.add_rect(layer, SnapKind::LayerEdge, SnapKind::LayerCenter);

    // Below the layer, its centre 2 units right of the layer's centre.
    let moved = Rect::new(377.0, 500.0, 527.0, 620.0);
    let (offset, lines) = targets.snap_rect(moved, 4.0);
    assert_eq!(offset.x, layer.center().x - moved.center().x, "the centres line up");
    let line = lines.iter().find(|l| l.along == Axis::Y && l.kind == SnapKind::LayerCenter).expect("a centre guide");
    assert_eq!(line.span, Some((layer.center().y, moved.center().y)), "the guide runs from centre to centre");

    // The box's left edge on the layer's left edge: from the layer's top to the box's bottom.
    let moved = Rect::new(402.0, 500.0, 552.0, 620.0);
    let (_, lines) = targets.snap_rect(moved, 4.0);
    let line = lines.iter().find(|l| l.along == Axis::Y && l.kind == SnapKind::LayerEdge).expect("an edge guide");
    assert_eq!(line.span, Some((layer.y0, moved.y1)), "the edge guide spans both boxes");

    // A box overlapping the layer along the line keeps the guide across both.
    let moved = Rect::new(427.0, 150.0, 477.0, 300.0);
    let (_, lines) = targets.snap_rect(moved, 4.0);
    let line = lines.iter().find(|l| l.along == Axis::Y && l.kind == SnapKind::LayerCenter).expect("a centre guide");
    assert_eq!(line.span, Some((layer.y0, moved.y1)), "an overlapping box's centre guide spans both");
}

/// A box that snaps on both axes ends its centre guide at its centre where it lands, not where it was before the other
/// axis snapped.
#[test]
fn a_centre_guide_ends_at_the_landed_centre_when_both_axes_snap() {
    let mut targets = SnapTargets::new().reach_past_spans();
    let layer = Rect::new(400.0, 100.0, 500.0, 200.0);
    targets.add_rect(layer, SnapKind::LayerEdge, SnapKind::LayerCenter);
    // Another layer whose top the moved box's top snaps to.
    targets.add_rect(Rect::new(0.0, 500.0, 50.0, 560.0), SnapKind::LayerEdge, SnapKind::LayerCenter);

    // Its centre 2 units right of the layer's centre, its top 2 units above the other layer's top.
    let moved = Rect::new(377.0, 498.0, 527.0, 618.0);
    let (offset, lines) = targets.snap_rect(moved, 4.0);
    assert!(offset.x != 0.0 && offset.y != 0.0, "both axes snap: {offset:?}");
    let landed = moved + offset;
    let line = lines.iter().find(|l| l.along == Axis::Y && l.kind == SnapKind::LayerCenter).expect("a centre guide");
    assert_eq!(line.span, Some((layer.center().y, landed.center().y)), "the guide ends at the landed centre");
}
