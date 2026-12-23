//! Side handles in Distort and Perspective: a side moves with its two corners.

use craft_behavior::geometry::{BoxAllow, BoxDrag, BoxPart, BoxRules, BoxState, TransformMode, drag};
use craft_keymap::Mods;
use kurbo::{Point, Rect, Vec2};

const MODES: [TransformMode; 2] = [TransformMode::Distort, TransformMode::Perspective];

fn upright() -> BoxState {
    BoxState::from_rect(Rect::new(10.0, 20.0, 90.0, 80.0))
}

/// Drags side `edge` of `start` from its middle by `by` with no keys held.
fn side_drag(rules: BoxRules, start: BoxState, edge: u8, by: Vec2) -> [Point; 4] {
    let i = usize::from(edge);
    let from = start.quad[i].midpoint(start.quad[(i + 1) % 4]);
    drag(&start, &start, BoxPart::Edge(edge), from, from + by, Mods::NONE, &rules).quad
}

/// The corners in `moved` went by `by` and the others stayed.
fn assert_moved(start: BoxState, got: [Point; 4], moved: &[usize], by: Vec2) {
    for (k, (g, s)) in got.iter().zip(start.quad).enumerate() {
        let want = if moved.contains(&k) { s + by } else { s };
        assert!((*g - want).hypot() < 1e-6, "corner {k}: {got:?}");
    }
}

#[test]
fn a_distort_side_follows_the_pointer_with_its_two_corners() {
    let (rules, by) = (BoxRules::in_mode(TransformMode::Distort), Vec2::new(12.0, -7.0));
    assert_moved(upright(), side_drag(rules, upright(), 0, by), &[0, 1], by);
    assert_moved(upright(), side_drag(rules, upright(), 1, by), &[1, 2], by);
}

#[test]
fn a_perspective_side_slides_along_itself() {
    let (rules, by) = (BoxRules::in_mode(TransformMode::Perspective), Vec2::new(12.0, -7.0));
    assert_moved(upright(), side_drag(rules, upright(), 0, by), &[0, 1], Vec2::new(by.x, 0.0));
    assert_moved(upright(), side_drag(rules, upright(), 1, by), &[1, 2], Vec2::new(0.0, by.y));
}

#[test]
fn a_distort_side_stops_before_the_box_folds() {
    // The top side dragged far below the bottom side would flip the box.
    let start = upright();
    let quad = side_drag(BoxRules::in_mode(TransformMode::Distort), start, 0, Vec2::new(0.0, 300.0));
    let turns: Vec<f64> = (0..4).map(|k| (quad[(k + 1) % 4] - quad[k]).cross(quad[(k + 2) % 4] - quad[(k + 1) % 4])).collect();
    assert!(turns.iter().all(|t| *t > 0.0), "the box keeps its orientation: {quad:?}");
    assert_eq!([quad[2], quad[3]], [start.quad[2], start.quad[3]]);
}

#[test]
fn a_side_of_a_distorted_box_is_not_skewed() {
    let quad = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(80.0, 100.0), Point::new(0.0, 100.0)];
    let start = BoxState::new(quad, Point::new(45.0, 50.0));
    for mode in MODES {
        assert_moved(start, side_drag(BoxRules::in_mode(mode), start, 0, Vec2::new(20.0, 0.0)), &[], Vec2::ZERO);
    }
}

#[test]
fn content_that_refuses_skewing_has_no_side_skew() {
    for (mode, kind) in [(TransformMode::Distort, None), (TransformMode::Perspective, Some(BoxDrag::Scale))] {
        let rules = BoxRules::in_mode(mode).with_allow(BoxAllow::new(true, false, true));
        assert_moved(upright(), side_drag(rules, upright(), 0, Vec2::new(12.0, 0.0)), &[], Vec2::ZERO);
        assert_eq!(rules.drag_kind(BoxPart::Edge(0), Mods::NONE), kind, "{mode:?}");
    }
}
