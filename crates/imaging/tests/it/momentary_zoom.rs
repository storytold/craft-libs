//! A zoom rectangle of the momentary Zoom (Cmd+Space held), for the tests of the full-window workspaces.

use craft_ui::canvas::NavigationOptions;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer};
use egui::{Key, Modifiers, Pos2, Rect, Shape, Vec2};

/// Navigation options under which a Zoom drag draws a rectangle and a zoom takes one pass.
pub(crate) fn navigation() -> NavigationOptions {
    let mut navigation = NavigationOptions::default();
    navigation.animated_zoom = false;
    navigation.scrubby_zoom = false;
    navigation
}

/// Presses the momentary Zoom at `at` on the focused canvas and drags out a rectangle, with the button and the keys left
/// down. Returns the rectangle.
pub(crate) fn drag(fixture: &mut Fixture, at: Pos2) -> Rect {
    let to = at + Vec2::new(80.0, 50.0);
    let rect = Rect::from_two_pos(at, to);
    fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::COMMAND)]);
    fixture.frame_held(vec![pointer::press(at)]);
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(to)]);
    assert!(has_marquee(&shapes, rect), "the momentary Zoom's drag draws a marquee");
    rect
}

/// Whether `shapes` have a zoom marquee around `rect`.
pub(crate) fn has_marquee(shapes: &[Shape], rect: Rect) -> bool {
    shapes.iter().any(|shape| {
        let Shape::Mesh(mesh) = shape else { return false };
        let bounds = mesh.calc_bounds();
        rect.expand(2.0).contains_rect(bounds) && bounds.contains_rect(rect.shrink(2.0))
    })
}
