//! Snapping to targets within a tolerance.

use craft_behavior::Axis;
use craft_behavior::geometry::{SnapKind, SnapKinds, SnapTarget, SnapTargets};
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
