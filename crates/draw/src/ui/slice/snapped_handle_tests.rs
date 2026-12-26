//! A resize handle at a guide that pulls within an extent of its line only (storytold/photocraft#27081).

use super::*;
use craft_behavior::geometry::{SnapKind, SnapKinds, SnapTarget, SnapTargets};
use craft_ui::testing::trial;

/// The snapping over `targets` with a reach of 4, as the canvas gives it to the slice and artboard drags.
pub(crate) fn over(targets: &SnapTargets) -> EdgeSnap<'_> {
    let at = |along, position, across| targets.nearest_at(along, position, across, 4.0, SnapKinds::ALL);
    EdgeSnap::new(
        move |along, position, across| at(along, position, across).map_or(position, |t| t.position),
        move |along, position, across, moved| {
            at(along, position, across).is_none_or(|t| targets.nearest_at(along, t.position, moved, 0.0, SnapKinds::ALL).is_some())
        },
    )
}

/// A side handle's edge meets the guide by the edge's own extent, a corner by the pointer.
#[trial]
fn a_side_handle_meets_a_guide_by_its_edge_and_a_corner_by_the_pointer() {
    // A vertical guide at x 200 over y 0 to 100, and the pointer 3 units right of it.
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 200.0, SnapKind::Guide).pulls_within((0.0, 100.0)));
    let snap = over(&targets);
    let x = |rect: Rect, handle: [i8; 2], y: f64| snapped_handle(rect, handle, Point::new(203.0, y), &snap).x;
    let on = Rect::new(50.0, 40.0, 150.0, 160.0);
    let below = Rect::new(50.0, 140.0, 150.0, 260.0);
    assert_eq!(x(on, [1, 0], 150.0), 200.0, "the edge reaches the guide though the pointer is below it");
    assert_eq!(x(below, [1, 0], 50.0), 203.0, "the edge lies below the guide though the pointer is beside it");
    assert_eq!(x(on, [1, 1], 150.0), 203.0);
    assert_eq!(x(below, [1, -1], 50.0), 200.0);
}

/// A corner near where two limited guides cross lands on the crossing: its y is queried from the snapped x.
#[trial]
fn a_corner_near_two_limited_guides_lands_on_where_they_cross() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide).pulls_within((0.0, 100.0)));
    targets.add(SnapTarget::new(Axis::X, 100.0, SnapKind::Guide).pulls_within((0.0, 100.0)));
    let snap = over(&targets);
    let rect = Rect::new(0.0, 0.0, 50.0, 50.0);
    let to = snapped_handle(rect, [1, 1], Point::new(102.0, 98.0), &snap);
    assert_eq!(to, Point::new(100.0, 100.0));
}

/// A corner or a moved rectangle that one axis's snap takes past a limited guide's end leaves that guide.
#[trial]
fn a_limited_guide_lets_go_of_what_the_other_axis_moves_past_its_end() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide).pulls_within((0.0, 100.0)));
    targets.add(SnapTarget::new(Axis::X, 102.0, SnapKind::Guide));
    let snap = over(&targets);
    let corner = snapped_handle(Rect::new(0.0, 0.0, 50.0, 50.0), [1, 1], Point::new(102.0, 99.0), &snap);
    assert_eq!(corner, Point::new(102.0, 102.0));
    // Both edges of the moved rectangle are in reach of a guide on each axis, so the nearer edge's snap is a real one.
    let moved = |top: f64| snapped_move(Rect::new(0.0, 0.0, 4.0, 4.0), Vec2::new(99.0, top), &snap);
    assert_eq!(moved(99.0).x, 100.0, "its top lands on the board");
    assert_eq!(moved(100.0), Vec2::new(99.0, 102.0), "its top lands below the board");
}

/// A resize moves its handle by whole pixels, so a guide is judged there and not at the pointer's rounded position.
#[trial]
fn a_corner_leaves_a_guide_the_whole_pixel_resize_stops_short_of() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide).pulls_within((51.0, 100.0)));
    let snap = over(&targets);
    // The bottom edge moves up by 49.5, which rounds to 50 and lands above the guide.
    let corner = snapped_handle(Rect::new(0.0, 0.0, 50.0, 100.0), [1, 1], Point::new(102.0, 50.5), &snap);
    assert_eq!(corner.x, 102.0);
}

/// A guide that ends within a pixel of the rounded position still makes the crossing the pointer finds, for a corner and
/// a moved rectangle.
#[trial]
fn a_crossing_the_unrounded_drag_finds_holds_where_both_guides_reach_where_it_lands() {
    let crossing = |extent: (f64, f64)| {
        let mut targets = SnapTargets::new();
        targets.add(SnapTarget::new(Axis::Y, 12.0, SnapKind::Guide).pulls_within(extent));
        targets.add(SnapTarget::new(Axis::X, 7.0, SnapKind::Guide).pulls_within((11.0, 13.0)));
        targets
    };
    let targets = crossing((5.15, 7.1));
    let corner = snapped_handle(Rect::new(0.0, 0.0, 50.0, 50.0), [1, 1], Point::new(10.4, 5.2), &over(&targets));
    assert_eq!(corner, Point::new(12.0, 7.0));
    // The rectangle's bottom, at 9.2, reaches the guide that starts at 9.1; at 9 it would not.
    let targets = crossing((9.1, 9.3));
    let moved = snapped_move(Rect::new(0.0, 0.0, 4.0, 4.0), Vec2::new(10.4, 5.2), &over(&targets));
    assert_eq!(moved, Vec2::new(12.0, 7.0));
}

/// A Shift corner resize judges a limited guide where the proportions put the corner, not at each axis's rounded
/// pointer coordinate.
#[trial]
fn a_shift_corner_resize_judges_a_guide_where_it_lands() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let from = handle_point(rect, [1, 1]);
    let land = |p: Point| handle_point(crate::geometry::artboard::resized_keep_ratio(rect, [1, 1], p - from, false), [1, 1]);
    // Dragged to (110.4, 52.4), the corner lands at (110, 55).
    let at = Point::new(110.4, 52.4);
    assert_eq!(land(at), Point::new(110.0, 55.0));
    let snapping = |extent| {
        let mut targets = SnapTargets::new();
        targets.add(SnapTarget::new(Axis::Y, 110.0, SnapKind::Guide).pulls_within(extent));
        targets
    };
    let snap = snapping((52.2, 60.0));
    let to = snapped_handle_to(rect, [1, 1], at, &over(&snap), land);
    assert_eq!(to.x, 110.0, "the guide reaches the landed corner");
    // A guide that reaches the pointer's rounded y but not the landed corner lets go.
    let snap = snapping((51.0, 54.0));
    let to = snapped_handle_to(rect, [1, 1], at, &over(&snap), land);
    assert_eq!(to.x, at.x, "the guide stops short of the landed corner");
}

/// A shift corner resize whose guide lookup cycles between the raw corner and the guide's coordinate leaves the
/// corner unsnapped: the guide does not reach where the snapped corner would land.
#[trial]
fn a_cycling_guide_lookup_on_either_axis_leaves_the_corner_unsnapped() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let from = handle_point(rect, [1, 1]);
    let land = |p: Point| handle_point(crate::geometry::artboard::resized_keep_ratio(rect, [1, 1], p - from, false), [1, 1]);
    let at = Point::new(112.1, 52.4);
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 110.0, SnapKind::Guide).pulls_within((55.5, 56.5)));
    let to = snapped_handle_to(rect, [1, 1], at, &over(&targets), land);
    assert_eq!(to, at, "the guide does not reach the corner snapped to it");

    let rect = Rect::new(0.0, 0.0, 50.0, 100.0);
    let from = handle_point(rect, [1, 1]);
    let land = |p: Point| handle_point(crate::geometry::artboard::resized_keep_ratio(rect, [1, 1], p - from, false), [1, 1]);
    let at = Point::new(52.4, 112.1);
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::X, 110.0, SnapKind::Guide).pulls_within((55.5, 56.5)));
    let to = snapped_handle_to(rect, [1, 1], at, &over(&targets), land);
    assert_eq!(to, at, "the guide does not reach the corner snapped to it in y");
}
