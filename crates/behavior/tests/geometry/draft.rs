//! The outline draft: closing by clicking its start.

use craft_behavior::geometry::{DraftEvent, DraftKind, DraftPoint, DraftReach, OutlineDraft};
use craft_keymap::Mods;
use kurbo::Point;

const REACH: DraftReach = DraftReach::new(8.0, 3.0);

fn at(x: f64, y: f64, zoom: f64) -> DraftPoint {
    DraftPoint::new(Point::new(x, y), Mods::NONE, zoom)
}

#[test]
fn a_polygon_closes_by_clicking_near_its_start_at_any_zoom() {
    for zoom in [1.0, 4.0] {
        let unit = 1.0 / zoom;
        let build = || {
            let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
            for (x, y) in [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)] {
                draft.press(at(x, y, zoom), true);
                draft.release(at(x, y, zoom));
            }
            draft
        };
        assert!(matches!(build().press(at(7.0 * unit, 0.0, zoom), true), Some(DraftEvent::Closed { .. })));
        assert_eq!(build().press(at(9.0 * unit, 0.0, zoom), true), Some(DraftEvent::Changed));
    }
}

#[test]
fn a_square_reach_closes_on_both_axes_up_to_the_reach() {
    for zoom in [0.5, 1.0, 2.0] {
        let unit = 1.0 / zoom;
        let mut draft = OutlineDraft::new(DraftKind::Polygonal, DraftReach::new(3.0, 1.0).square());
        for (x, y) in [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)] {
            draft.press(at(x * unit, y * unit, zoom), true);
            draft.release(at(x * unit, y * unit, zoom));
        }
        for (x, y) in [(3.0, 0.0), (0.0, 3.0), (3.0, 3.0), (-3.0, -3.0)] {
            assert!(draft.near_start(at(x * unit, y * unit, zoom)), "({x}, {y}) points off at zoom {zoom}");
            assert!(matches!(draft.clone().press(at(x * unit, y * unit, zoom), true), Some(DraftEvent::Closed { .. })));
        }
        for (x, y) in [(4.0, 0.0), (0.0, -4.0), (3.0, 4.0), (4.0, 3.0)] {
            assert!(!draft.near_start(at(x * unit, y * unit, zoom)), "({x}, {y}) points off at zoom {zoom}");
            assert_eq!(draft.clone().press(at(x * unit, y * unit, zoom), true), Some(DraftEvent::Changed));
        }
    }
}

#[test]
fn a_small_polygon_does_not_close_at_its_last_corner() {
    // A square 4 points wide on screen at either zoom: its corners are nearer the start than the 8-point reach.
    for zoom in [1.0, 2.0] {
        let unit = 1.0 / zoom;
        let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
        for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)] {
            draft.press(at(x * unit, y * unit, zoom), true);
            draft.release(at(x * unit, y * unit, zoom));
        }
        assert_eq!(draft.press(at(0.0, 4.0 * unit, zoom), true), Some(DraftEvent::Changed), "the last corner is a vertex");
        draft.release(at(0.0, 4.0 * unit, zoom));
        assert_eq!(draft.points().len(), 4);
        // A quarter of the narrow side is 1 point.
        assert_eq!(draft.clone().press(at(1.5 * unit, 0.0, zoom), true), Some(DraftEvent::Changed));
        assert!(matches!(draft.press(at(0.5 * unit, 0.0, zoom), true), Some(DraftEvent::Closed { points, .. }) if points.len() == 4));
    }
}

#[test]
fn shift_steps_keep_the_shorter_diagonal_offset() {
    let shift = |x: f64, y: f64| DraftPoint::new(Point::new(x, y), Mods::SHIFT, 1.0);
    let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
    draft.press(at(0.0, 0.0, 1.0), true);
    draft.release(at(0.0, 0.0, 1.0));
    let mut click = |point: DraftPoint| {
        assert_eq!(draft.press(point, true), Some(DraftEvent::Changed));
        draft.release(point);
        *draft.points().last().expect("a vertex")
    };
    // Near the diagonal: both offsets become the shorter one (7), not the 45° turn of the whole length.
    assert_eq!(click(shift(10.0, 7.0)), Point::new(7.0, 7.0));
    // Near an axis: the vertex keeps the pointer's coordinate along it, not the segment's length.
    assert_eq!(click(shift(27.0, 9.0)), Point::new(27.0, 7.0));
    // The signs of the offset are kept.
    assert_eq!(click(shift(18.0, 1.0)), Point::new(21.0, 1.0));
}

// A ⇧ freehand drag locks the nearest of eight directions once it has travelled a few screen points and stays on that
// line while the pointer wanders; the first point and the drag's earlier points are untouched.
#[test]
fn shift_holds_a_freehand_drag_to_one_line() {
    let shift = |x: f64, y: f64| DraftPoint::new(Point::new(x, y), Mods::SHIFT, 1.0);
    let mut draft = OutlineDraft::new(DraftKind::Mixed, REACH).locking_shift_drags();
    draft.press(at(10.0, 60.0, 1.0), true);
    for (x, y) in [(30.0, 63.0), (50.0, 55.0), (80.0, 68.0), (100.0, 52.0)] {
        draft.drag(shift(x, y));
    }
    let points = draft.points();
    assert_eq!(points[0], Point::new(10.0, 60.0));
    assert!(points.len() >= 3, "{points:?}");
    assert!(points.iter().all(|p| p.y == 60.0), "the drag stays on the horizontal line through its start: {points:?}");
    assert_eq!(points.last().map(|p| p.x), Some(100.0), "and follows the pointer along it");

    // A selection Lasso's ⇧ at the press adds to the selection: its drag keeps the pointer's path.
    let mut lasso = OutlineDraft::new(DraftKind::Mixed, REACH);
    lasso.press(at(10.0, 60.0, 1.0), true);
    for (x, y) in [(30.0, 63.0), (50.0, 55.0)] {
        lasso.drag(shift(x, y));
    }
    assert_eq!(lasso.points().last(), Some(&Point::new(50.0, 55.0)));
}

#[test]
fn moving_a_freehand_outline_shifts_every_point_by_the_pointers_step() {
    let mut draft = OutlineDraft::new(DraftKind::Freehand, REACH);
    draft.press(at(50.0, 50.0, 1.0), true);
    draft.drag(at(120.0, 50.0, 1.0));
    draft.drag(at(120.0, 100.0, 1.0));
    assert_eq!(draft.move_to(at(170.0, 130.0, 1.0)), Some(DraftEvent::Changed));
    assert_eq!(draft.points(), [Point::new(100.0, 80.0), Point::new(170.0, 80.0), Point::new(170.0, 130.0)]);
    // Drawing goes on from the moved end.
    draft.drag(at(180.0, 130.0, 1.0));
    assert_eq!(draft.points().len(), 4);
    // With the button up nothing moves.
    draft.release(at(180.0, 130.0, 1.0));
    assert_eq!(draft.move_to(at(0.0, 0.0, 1.0)), None);
}

#[test]
fn a_closed_polygon_reopens_with_its_points_and_straight_segments() {
    let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
    for (x, y) in [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)] {
        draft.press(at(x, y, 1.0), true);
        draft.release(at(x, y, 1.0));
    }
    let Some(DraftEvent::Closed { points, straight }) = draft.close() else { panic!("three points close") };
    assert_eq!(draft.reopen(Vec::new(), Vec::new()), None, "nothing to reopen");
    let past_the_end = straight.iter().copied().chain([points.len() + 4]).collect();
    assert_eq!(draft.reopen(points.clone(), past_the_end), Some(DraftEvent::Changed));
    assert_eq!(draft.points(), points.as_slice());
    assert_eq!(draft.straight(), straight.as_slice(), "indices past the end go");
    assert!(draft.takes_retract(), "the outline waits for the next click");
    assert_eq!(draft.rubber_band(), Some([points[2], points[2]]));
    assert_eq!(draft.reopen(points.clone(), Vec::new()), None, "an open outline stays as it is");
    // It carries on as if never closed: a click adds a vertex, a click on the start closes.
    assert_eq!(draft.press(at(0.0, 100.0, 1.0), true), Some(DraftEvent::Changed));
    draft.release(at(0.0, 100.0, 1.0));
    assert!(
        matches!(draft.press(at(1.0, 1.0, 1.0), true), Some(DraftEvent::Closed { points, straight }) if points.len() == 4 && straight == [1, 2, 3])
    );

    let mut lasso = OutlineDraft::new(DraftKind::Mixed, REACH);
    assert_eq!(lasso.reopen(points, Vec::new()), None, "only a Polygonal draft reopens");
    assert!(!lasso.is_open());
}

// A Polygonal Lasso vertex is set where the button goes up: a drag without ⌥ carries the pressed vertex to the
// release (the first one too) and leaves nothing at the press; a click without movement keeps its vertex.
#[test]
fn a_polygon_vertex_lands_where_the_button_goes_up() {
    let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
    draft.press(at(100.0, 100.0, 1.0), true);
    draft.drag(at(130.0, 140.0, 1.0));
    draft.release(at(150.0, 150.0, 1.0));
    draft.press(at(300.0, 150.0, 1.0), true);
    draft.release(at(300.0, 150.0, 1.0));
    draft.press(at(300.0, 100.0, 1.0), true);
    draft.drag(at(450.0, 200.0, 1.0));
    assert_eq!(draft.points().last(), Some(&Point::new(450.0, 200.0)), "the vertex follows the pointer");
    draft.release(at(400.0, 300.0, 1.0));
    let points = [Point::new(150.0, 150.0), Point::new(300.0, 150.0), Point::new(400.0, 300.0)];
    assert_eq!(draft.points(), points);
    assert_eq!(draft.straight(), [1, 2]);
}

// After an ⌥ freehand part whose ⌥ was let go during the drag, the rest of the drag is a rubber band and the release
// sets the next vertex; the freehand points stay.
#[test]
fn a_polygon_release_after_a_freehand_part_sets_the_next_vertex() {
    let alt = |x: f64, y: f64| DraftPoint::new(Point::new(x, y), Mods::ALT, 1.0);
    let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
    for (x, y) in [(100.0, 100.0), (300.0, 100.0)] {
        draft.press(at(x, y, 1.0), true);
        draft.release(at(x, y, 1.0));
    }
    draft.press(alt(300.0, 100.0), true);
    draft.drag(alt(350.0, 150.0));
    draft.drag(alt(400.0, 200.0));
    draft.drag(at(350.0, 250.0, 1.0));
    draft.release(at(300.0, 300.0, 1.0));
    let drawn = [(100.0, 100.0), (300.0, 100.0), (350.0, 150.0), (400.0, 200.0), (300.0, 300.0)];
    assert_eq!(draft.points(), drawn.map(|(x, y)| Point::new(x, y)));
    // An ⌥ drag released with ⌥ still held ends at its last freehand point.
    draft.press(alt(280.0, 310.0), true);
    draft.drag(alt(250.0, 320.0));
    draft.release(alt(200.0, 330.0));
    assert_eq!(draft.points().last(), Some(&Point::new(250.0, 320.0)));
}

// Closing a polygon of two vertices reports the line (photocraft#18113: the Polygonal Lasso makes an empty selection
// of it); a freehand outline of two points still cancels.
#[test]
fn only_a_polygon_of_two_vertices_closes_into_a_line() {
    let mut polygon = OutlineDraft::new(DraftKind::Polygonal, REACH);
    for x in [0.0, 100.0] {
        polygon.press(at(x, 0.0, 1.0), true);
        polygon.release(at(x, 0.0, 1.0));
    }
    let line = vec![Point::new(0.0, 0.0), Point::new(100.0, 0.0)];
    assert!(matches!(polygon.close(), Some(DraftEvent::ClosedLine { points, .. }) if points == line));
    assert!(!polygon.is_open(), "the draft is empty again");

    let mut freehand = OutlineDraft::new(DraftKind::Freehand, REACH);
    freehand.press(at(0.0, 0.0, 1.0), true);
    freehand.drag(at(100.0, 0.0, 1.0));
    assert_eq!(freehand.points().len(), 2);
    assert_eq!(freehand.close(), Some(DraftEvent::Cancelled));
}

// ⇧ or ⌥ held since a polygon's first press only set the operation: until the key is released and pressed again it
// neither snaps a vertex nor draws freehand (photocraft#18115).
#[test]
fn a_key_held_since_the_first_press_waits_for_a_new_press() {
    let with = |x: f64, y: f64, mods: Mods| DraftPoint::new(Point::new(x, y), mods, 1.0);
    let mut shift = OutlineDraft::new(DraftKind::Polygonal, REACH);
    assert!(matches!(shift.press(with(300.0, 350.0, Mods::SHIFT), true), Some(DraftEvent::Started { intent }) if intent.shift));
    shift.release(with(300.0, 350.0, Mods::SHIFT));
    shift.press(with(450.0, 380.0, Mods::SHIFT), true);
    shift.release(with(450.0, 380.0, Mods::SHIFT));
    assert_eq!(shift.points().last(), Some(&Point::new(450.0, 380.0)), "held since the first press: no snap");
    shift.hover(with(600.0, 395.0, Mods::SHIFT));
    assert_eq!(shift.rubber_band().map(|[_, end]| end), Some(Point::new(600.0, 395.0)), "nor does the rubber band");
    shift.mods_changed(Mods::NONE);
    shift.mods_changed(Mods::SHIFT);
    shift.press(with(600.0, 395.0, Mods::SHIFT), true);
    shift.release(with(600.0, 395.0, Mods::SHIFT));
    assert_eq!(shift.points().last(), Some(&Point::new(600.0, 380.0)), "pressed again: it snaps");

    let mut alt = OutlineDraft::new(DraftKind::Polygonal, REACH);
    alt.press(with(100.0, 100.0, Mods::ALT), true);
    alt.release(with(100.0, 100.0, Mods::ALT));
    alt.press(with(300.0, 100.0, Mods::ALT), true);
    alt.drag(with(400.0, 200.0, Mods::ALT));
    alt.release(with(300.0, 300.0, Mods::ALT));
    assert_eq!(alt.points(), [Point::new(100.0, 100.0), Point::new(300.0, 300.0)], "held since the first press: a straight segment");
    // A sample without ⌥ shows the release as well as a modifier call does.
    alt.hover(with(300.0, 300.0, Mods::NONE));
    alt.press(with(300.0, 300.0, Mods::ALT), true);
    alt.drag(with(350.0, 320.0, Mods::ALT));
    alt.drag(with(400.0, 330.0, Mods::ALT));
    assert!(alt.points().len() >= 4, "pressed again: the drag draws freehand {:?}", alt.points());
}

/// A retracted vertex put back with `restore` leaves the rest of the outline as it was: ⇧ held since the first press
/// still sets the operation, not a snap, on the next click.
#[test]
fn a_restored_vertex_keeps_the_keys_held_since_the_first_press() {
    let shift = |x: f64, y: f64| DraftPoint::new(Point::new(x, y), Mods::SHIFT, 1.0);
    let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
    for (x, y) in [(0.0, 0.0), (100.0, 0.0)] {
        draft.press(shift(x, y), true);
        draft.release(shift(x, y));
    }
    assert_eq!(draft.retract(), Some(DraftEvent::Changed));
    assert_eq!(draft.restore(Point::new(100.0, 0.0), true), Some(DraftEvent::Changed));
    assert_eq!(draft.straight(), [1]);
    draft.press(shift(160.0, 20.0), true);
    assert_eq!(draft.points().last(), Some(&Point::new(160.0, 20.0)), "the held ⇧ doesn't snap");
    assert_eq!(OutlineDraft::new(DraftKind::Freehand, REACH).restore(Point::ZERO, false), None, "Polygonal only");
}

/// Enter on a two-point Polygonal outline closes it as a line that carries its straight segment.
#[test]
fn a_closed_line_carries_its_straight_segment() {
    let mut draft = OutlineDraft::new(DraftKind::Polygonal, REACH);
    for (x, y) in [(0.0, 0.0), (100.0, 0.0)] {
        draft.press(at(x, y, 1.0), true);
        draft.release(at(x, y, 1.0));
    }
    assert!(matches!(draft.close(), Some(DraftEvent::ClosedLine { straight, .. }) if straight == [1]));
}
