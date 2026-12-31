//! The marquee gesture: square and centre count only after a release and a new press.

use craft_behavior::geometry::{Constraint, MarqueeGesture};
use craft_keymap::Mods;
use emath::pos2;
use kurbo::Point;

fn corners(gesture: &mut MarqueeGesture, to: Point) -> (Point, Point) {
    let rect = gesture.size_to(to, false, Constraint::Free);
    (rect.a, rect.b)
}

#[test]
fn shift_held_at_the_press_squares_only_after_a_release_and_press() {
    let origin = Point::new(0.0, 0.0);
    let mut gesture = MarqueeGesture::press(pos2(0.0, 0.0), origin, Mods::SHIFT);
    gesture.follow(Some(pos2(100.0, 50.0)), Mods::SHIFT);
    assert_eq!(corners(&mut gesture, Point::new(100.0, 50.0)), (origin, Point::new(100.0, 50.0)));
    gesture.follow(None, Mods::NONE);
    gesture.follow(None, Mods::SHIFT);
    // The square takes the drag's shorter side (photocraft#16790).
    assert_eq!(corners(&mut gesture, Point::new(100.0, 50.0)), (origin, Point::new(50.0, 50.0)));
}

/// `Constraint::corners` squares from the drag's longer side, as Crop, Perspective Crop and Slice
/// use it; the marquee gesture squares from the shorter side (photocraft#16790).
#[test]
fn corners_square_from_the_longer_side_and_the_marquee_from_the_shorter() {
    let (start, end) = (Point::new(10.0, 10.0), Point::new(210.0, 60.0));
    assert_eq!(Constraint::Free.corners(start, end, true, false), (start, Point::new(210.0, 210.0)));
    assert_eq!(Constraint::Free.corners(start, end, true, true), (Point::new(-190.0, -190.0), Point::new(210.0, 210.0)));
    assert_eq!(Constraint::Free.marquee_corners(start, end, true, false), (start, Point::new(60.0, 60.0)));
    assert_eq!(Constraint::Free.marquee_corners(start, end, true, true), (Point::new(-40.0, -40.0), Point::new(60.0, 60.0)));
    // Without ⇧, or with a ratio or a size, both agree.
    for c in [Constraint::Free, Constraint::Ratio(2.0, 1.0), Constraint::Size(30.0, 20.0)] {
        for centre in [false, true] {
            assert_eq!(c.corners(start, end, false, centre), c.marquee_corners(start, end, false, centre), "{c:?}");
        }
    }
}
