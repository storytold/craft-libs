//! Side handles in Distort and Perspective: a side moves with its two corners.

use craft_behavior::geometry::{BoxPart, BoxRules, BoxState, TransformMode, drag};
use craft_keymap::Mods;
use kurbo::{Point, Rect};

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

/// Drags side `edge` of a 100 by 100 box at 200,50 from `from` to `to` with no keys held.
fn side_drag(mode: TransformMode, edge: u8, from: Point, to: Point) -> [Point; 4] {
    let start = BoxState::from_rect(Rect::new(200.0, 50.0, 300.0, 150.0));
    drag(&start, &start, BoxPart::Edge(edge), from, to, Mods::NONE, &BoxRules::in_mode(mode)).quad
}

fn assert_quad(got: [Point; 4], want: [(f64, f64); 4]) {
    for (g, w) in got.iter().zip(want) {
        assert!((*g - p(w.0, w.1)).hypot() < 1e-6, "got {got:?}, want {want:?}");
    }
}

#[test]
fn distort_top_side_moves_in_both_axes() {
    let quad = side_drag(TransformMode::Distort, 0, p(250.0, 50.0), p(280.0, 30.0));
    assert_quad(quad, [(230.0, 30.0), (330.0, 30.0), (300.0, 150.0), (200.0, 150.0)]);
}

#[test]
fn distort_right_side_moves_its_corners() {
    let quad = side_drag(TransformMode::Distort, 1, p(300.0, 100.0), p(330.0, 100.0));
    assert_quad(quad, [(200.0, 50.0), (330.0, 50.0), (330.0, 150.0), (200.0, 150.0)]);
}

#[test]
fn perspective_top_side_skews_along_itself() {
    let quad = side_drag(TransformMode::Perspective, 0, p(250.0, 50.0), p(280.0, 50.0));
    assert_quad(quad, [(230.0, 50.0), (330.0, 50.0), (300.0, 150.0), (200.0, 150.0)]);
}

#[test]
fn perspective_right_side_skews_along_itself() {
    let quad = side_drag(TransformMode::Perspective, 1, p(300.0, 100.0), p(300.0, 130.0));
    assert_quad(quad, [(200.0, 50.0), (300.0, 80.0), (300.0, 180.0), (200.0, 150.0)]);
}

#[test]
fn distort_side_stops_before_the_box_folds() {
    // The top side dragged far below the bottom side would flip the box.
    let quad = side_drag(TransformMode::Distort, 0, p(250.0, 50.0), p(250.0, 400.0));
    let turns: Vec<f64> = (0..4).map(|k| (quad[(k + 1) % 4] - quad[k]).cross(quad[(k + 2) % 4] - quad[(k + 1) % 4])).collect();
    assert!(turns.iter().all(|t| t * turns[0] > 0.0), "the box stays convex: {quad:?}");
}
