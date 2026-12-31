use craft_ui::testing::trial;
use egui::{Pos2, Rect, pos2, vec2};

use super::{WheelGeometry, WheelPart, triangle_corners, triangle_sv};

/// The pure hue is the right corner, white the top left and black the bottom left, and a press just inside the right
/// corner picks full saturation and brightness.
#[trial]
fn the_wheel_triangle_points_to_the_right() {
    let center = pos2(100.0, 100.0);
    let corners @ [pure, white, black] = triangle_corners(center, 60.0);
    assert!(pure.distance(center + vec2(60.0, 0.0)) < 1e-3, "pure hue at the right: {corners:?}");
    assert!(white.x < center.x && white.y < center.y, "white at the top left: {corners:?}");
    assert!(black.x < center.x && black.y > center.y, "black at the bottom left: {corners:?}");
    assert!((white.x - black.x).abs() < 1e-3, "white to black is vertical: {corners:?}");
    let (s, b) = triangle_sv(corners, pure - vec2(0.5, 0.0)).expect("inside the right corner");
    assert!(s > 0.98 && b > 0.98, "the right corner picked ({s}, {b})");

    let geometry = WheelGeometry::new(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0)), 4.0, (8.0, 24.0), 0.09, 1.0);
    let beyond = geometry.center + vec2(geometry.triangle + 2.0, 0.0);
    assert_eq!(geometry.part_at(beyond, 8.0, 8.0, 4.0), Some(WheelPart::Triangle), "the reach follows the right corner");
}
