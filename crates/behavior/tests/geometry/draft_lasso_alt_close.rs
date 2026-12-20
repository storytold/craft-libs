//! The Lasso's close on releasing ⌥ after Backspace: it goes through the point of the last release, which Backspace
//! took off the drawn outline but not off the close.

use craft_behavior::geometry::{DraftEvent, DraftKind, DraftPoint, DraftReach, OutlineDraft};
use craft_keymap::Mods;
use kurbo::Point;

const REACH: DraftReach = DraftReach::new(8.0, 3.0);

fn with(x: f64, y: f64, mods: Mods) -> DraftPoint {
    DraftPoint::new(Point::new(x, y), mods, 1.0)
}

/// A freehand start from 100,100 to 110,100, ⌥ held before the release, then ⌥ clicks at 300,100 and 300,300.
fn freehand_then_corners() -> OutlineDraft {
    let mut draft = OutlineDraft::new(DraftKind::Mixed, REACH);
    draft.press(with(100.0, 100.0, Mods::NONE), true);
    for x in [103.0, 106.0, 110.0] {
        draft.drag(with(x, 100.0, Mods::NONE));
    }
    draft.mods_changed(Mods::ALT);
    draft.release(with(110.0, 100.0, Mods::ALT));
    for (x, y) in [(300.0, 100.0), (300.0, 300.0)] {
        draft.press(with(x, y, Mods::ALT), true);
        draft.release(with(x, y, Mods::ALT));
    }
    draft.hover(with(200.0, 250.0, Mods::ALT));
    draft
}

fn closed_points(event: Option<DraftEvent>) -> Vec<Point> {
    match event {
        Some(DraftEvent::Closed { points, straight }) => {
            assert!(straight.contains(&(points.len() - 1)), "the segment to the last release is straight");
            points
        }
        other => panic!("expected a closed outline, got {other:?}"),
    }
}

#[test]
fn releasing_alt_after_one_backspace_closes_through_the_last_release() {
    let mut draft = freehand_then_corners();
    draft.retract_clicked();
    assert_ne!(draft.points().last(), Some(&Point::new(300.0, 300.0)), "Backspace took the corner off the outline");

    let points = closed_points(draft.mods_changed(Mods::NONE));
    assert_eq!(points.last(), Some(&Point::new(300.0, 300.0)), "the close goes through the last release");
    assert!(points.contains(&Point::new(300.0, 100.0)), "the remaining corner stays");
    assert_eq!(points.iter().filter(|&&p| p == Point::new(300.0, 300.0)).count(), 1);
    assert!(!draft.is_open());
}

#[test]
fn releasing_alt_after_two_backspaces_closes_a_sliver_through_the_last_release() {
    let mut draft = freehand_then_corners();
    draft.retract_clicked();
    draft.retract_clicked();

    let points = closed_points(draft.mods_changed(Mods::NONE));
    assert_eq!(points.last(), Some(&Point::new(300.0, 300.0)), "the close goes through the last release");
    assert!(!points.contains(&Point::new(300.0, 100.0)), "the retracted corner stays gone");
    assert_eq!(points.first(), Some(&Point::new(100.0, 100.0)));
}

#[test]
fn releasing_alt_without_backspace_adds_nothing_to_the_close() {
    let mut draft = freehand_then_corners();
    let before = draft.points().to_vec();

    let points = closed_points(draft.mods_changed(Mods::NONE));
    assert_eq!(points, before, "neither the rubber band's end nor anything else joins the close");
}

#[test]
fn a_click_after_backspace_makes_the_close_plain_again() {
    let mut draft = freehand_then_corners();
    draft.retract_clicked();
    draft.press(with(150.0, 300.0, Mods::ALT), true);
    draft.release(with(150.0, 300.0, Mods::ALT));
    let before = draft.points().to_vec();

    let points = closed_points(draft.mods_changed(Mods::NONE));
    assert_eq!(points, before, "the retracted corner does not come back once a new click is the last release");
}
