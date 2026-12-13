//! The Lasso's retract between ⌥ clicks: clicked corners go, newest first; the freehand part stays.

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

#[test]
fn retract_removes_the_clicked_corners_newest_first() {
    let mut draft = freehand_then_corners();
    let before = draft.points().to_vec();
    assert_eq!(before.last(), Some(&Point::new(300.0, 300.0)));

    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Changed));
    assert_eq!(draft.points(), &before[..before.len() - 1], "the newest corner goes first");
    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Changed));
    assert_eq!(draft.points(), &before[..before.len() - 2]);
    assert_eq!(draft.points().last(), Some(&Point::new(110.0, 100.0)), "the freehand part is left");
}

#[test]
fn retract_keeps_the_freehand_part_once_the_corners_are_gone() {
    let mut draft = freehand_then_corners();
    draft.retract_clicked();
    draft.retract_clicked();
    let freehand = draft.points().to_vec();
    for _ in 0..5 {
        assert_eq!(draft.retract_clicked(), None, "nothing left to retract");
    }
    assert!(draft.is_open(), "the start point stays");
    assert_eq!(draft.points(), freehand.as_slice());
    assert_eq!(draft.rubber_band().map(|[from, _]| from), Some(Point::new(110.0, 100.0)), "the band starts at the freehand end");
    // The outline still takes corners after the refused presses.
    draft.press(with(150.0, 300.0, Mods::ALT), true);
    draft.release(with(150.0, 300.0, Mods::ALT));
    assert!(draft.points().len() > freehand.len());
    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Changed));
    assert_eq!(draft.points(), freehand.as_slice());
}

#[test]
fn retract_takes_the_freehand_points_drawn_after_a_corner_with_it() {
    let mut draft = freehand_then_corners();
    let corners = draft.points().to_vec();
    // An ⌥ drag from a new corner draws freehand again.
    draft.press(with(150.0, 300.0, Mods::ALT), true);
    for x in [140.0, 130.0, 120.0] {
        draft.drag(with(x, 300.0, Mods::ALT));
    }
    draft.release(with(120.0, 300.0, Mods::ALT));
    assert!(draft.points().len() > corners.len() + 1);
    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Changed));
    assert_eq!(draft.points(), corners.as_slice());
}

#[test]
fn an_outline_begun_in_straight_segments_still_cancels_at_its_start() {
    // ⌥ at the press with nothing selected: straight segments from the start, no freehand part.
    let mut draft = OutlineDraft::new(DraftKind::Mixed, REACH);
    draft.press(with(0.0, 0.0, Mods::ALT), false);
    draft.release(with(0.0, 0.0, Mods::ALT));
    for (x, y) in [(100.0, 0.0), (100.0, 100.0)] {
        draft.press(with(x, y, Mods::ALT), false);
        draft.release(with(x, y, Mods::ALT));
    }
    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Changed));
    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Changed));
    assert_eq!(draft.points(), &[Point::ZERO]);
    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Cancelled));
    assert!(!draft.is_open());
}

#[test]
fn the_polygonal_lasso_retracts_every_vertex_down_to_a_cancel() {
    let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
    for (x, y) in [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)] {
        draft.press(with(x, y, Mods::NONE), true);
        draft.release(with(x, y, Mods::NONE));
    }
    // An ⌥ drag adds freehand points, which a retract removes one by one too.
    draft.press(with(80.0, 120.0, Mods::ALT), true);
    draft.drag(with(60.0, 120.0, Mods::ALT));
    draft.release(with(60.0, 120.0, Mods::ALT));
    let mut count = draft.points().len();
    while count > 1 {
        assert_eq!(draft.retract_clicked(), Some(DraftEvent::Changed));
        count -= 1;
        assert_eq!(draft.points().len(), count);
    }
    assert_eq!(draft.retract_clicked(), Some(DraftEvent::Cancelled));
}
