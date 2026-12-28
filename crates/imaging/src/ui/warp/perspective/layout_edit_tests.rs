//! Layout edits preserve the source-to-target displacement of a warped pin (photocraft#31100).

use super::super::session::{PerspectiveEdit, PerspectiveSession};
use super::{Plane, PlaneCorner, Point, place};
use craft_ui::testing::trial;
use kurbo::Rect;

#[trial]
fn nudging_linked_corners_of_one_plane_matches_dragging_the_pair() {
    let shared = Point::new(100.0, 100.0);
    let mut plane = Plane::identity([shared, shared, Point::new(300.0, 200.0), Point::new(100.0, 200.0)]);
    plane.target[0].y -= 45.0;
    plane.target[1] = plane.target[0];
    let pair = [PlaneCorner::new(0, 0), PlaneCorner::new(0, 1)];
    let mut dragged = [plane];
    let mut nudged = [plane];
    let at = Point::new(101.0, 100.0);
    place(&mut dragged, &pair, at, true);
    for corner in pair {
        place(&mut nudged, &[corner], at, true);
    }
    assert_eq!(nudged, dragged);
}

#[trial]
fn a_layout_correction_keeps_the_offset_and_undo_restores_both_positions() {
    let mut session = PerspectiveSession::new(Rect::new(0.0, 0.0, 640.0, 480.0));
    let mut plane = Plane::identity([Point::new(100.0, 100.0), Point::new(300.0, 100.0), Point::new(300.0, 200.0), Point::new(100.0, 200.0)]);
    plane.target[2].y -= 45.0;
    session.replace(vec![plane]);
    let mut corrected = session.planes().to_vec();
    place(&mut corrected, &[PlaneCorner::new(0, 2)], Point::new(280.0, 200.0), true);
    session.apply(PerspectiveEdit::replace(session.planes(), corrected, "Move corner"));
    let result = &session.planes()[0];
    assert_eq!(result.source[2], Point::new(280.0, 200.0));
    assert_eq!(result.target[2], Point::new(280.0, 155.0));
    assert_eq!(result.target[1], plane.target[1]);
    assert!(session.undo());
    assert_eq!(session.planes(), &[plane]);
}
