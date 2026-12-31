//! A Zoom tool drag on a machine that draws a few frames a second: one pass brings many pointer moves, and it can be
//! the pass in which a held press would start zooming. A child of the view tools' tests, for their rig.

use super::{FRAME, Rig, options};
use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_ui::canvas::ZoomTool;
use craft_ui::testing::{pointer, trial};
use egui::{Event, Pos2, Vec2, vec2};

/// A view of the rig's document at 100 %.
fn hundred(room: egui::Rect) -> CanvasView {
    CanvasView::new(room, Point::new(600.0, 450.0), 1.0)
}

/// Moves from `at` toward `by`, one point apart along its longer axis.
fn moves(at: Pos2, by: Vec2) -> Vec<Event> {
    let steps = by.x.abs().max(by.y.abs()).ceil() as usize;
    (1..=steps).map(|step| pointer::moved(at + by * (step as f32 / steps as f32))).collect()
}

/// The zoom factor of a drag by `by` from the canvas centre, released where it ends. With `slow` its moves arrive in
/// one pass `wait` seconds after the press; otherwise one move per pass of [`FRAME`].
fn zoom_drag(animated: bool, scrubby: bool, by: Vec2, slow: Option<f64>) -> f64 {
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (animated, scrubby))), hundred);
    let (at, device) = (rig.centre(), rig.device());
    rig.press(at);
    let events = moves(at, by);
    match slow {
        Some(wait) => rig.tick(wait, events),
        None => events.into_iter().for_each(|event| rig.tick(FRAME, vec![event])),
    }
    rig.release(at + by, FRAME);
    rig.device() / device
}

#[trial]
fn a_scrub_whose_moves_arrive_in_one_slow_pass_zooms_as_when_each_has_its_own() {
    let by = vec2(100.0, 0.0);
    let each = zoom_drag(false, true, by, None);
    let slow = zoom_drag(false, true, by, Some(0.25));
    // From 100 %, a scrub that starts 12 points out and goes on to 100 doubles once every 50 points past the start.
    assert!(each > 3.0, "a 100 point scrub in 1 point moves zooms past 300 %: {each}");
    assert!((slow / each - 1.0).abs() < 1e-9, "the same moves in one slow pass: {slow} against {each}");
    // Leftward the same: out by as much.
    let out = zoom_drag(false, true, -by, Some(0.25));
    assert!((out * each - 1.0).abs() < 1e-9, "a leftward scrub in one slow pass zooms out by as much: {out}");
}

#[trial]
fn a_slow_pass_that_brings_a_drag_past_the_hold_delay_drags_instead_of_holding() {
    // With Animated Zoom on, a press held still zooms after its delay; a drag before then drops the hold. The pass that
    // brings the drag can come after the delay on a slow machine: the drag still wins.
    let by = vec2(100.0, 0.0);
    let scrub = zoom_drag(false, true, by, Some(0.25));
    let late = zoom_drag(true, true, by, Some(0.4));
    assert!((late / scrub - 1.0).abs() < 1e-9, "a scrub that arrives at 0.4 s scrubs: {late} against {scrub}");
    // The zoom rectangle too: the release zooms to fit it.
    let corner = vec2(150.0, 100.0);
    let rect = zoom_drag(false, false, corner, Some(0.25));
    let rect_late = zoom_drag(true, false, corner, Some(0.4));
    assert!(rect > 2.0, "a rectangle a sixth of the canvas zooms in: {rect}");
    assert!((rect_late / rect - 1.0).abs() < 1e-9, "a rectangle that arrives at 0.4 s zooms to fit it: {rect_late} against {rect}");
}

#[trial]
fn a_drag_out_and_back_in_one_slow_pass_past_the_hold_delay_still_drags() {
    // Out past the start and back near the press in the pass that comes after the delay: the pass ends near the press,
    // but its moves made the press a scrub.
    let there_and_back = |animated: bool| {
        let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (animated, true))), hundred);
        let (at, device) = (rig.centre(), rig.device());
        rig.press(at);
        let mut events = moves(at, vec2(60.0, 0.0));
        events.extend(moves(at + vec2(60.0, 0.0), vec2(-55.0, 0.0)));
        rig.tick(0.4, events);
        rig.release(at + vec2(5.0, 0.0), FRAME);
        rig.device() / device
    };
    let scrub = there_and_back(false);
    // The scrub started 12 points out and ended 7 points short of there: below 100 %.
    assert!(scrub < 1.0, "the scrub ends below where it began: {scrub}");
    let late = there_and_back(true);
    assert!((late / scrub - 1.0).abs() < 1e-9, "the same moves after the hold delay scrub: {late} against {scrub}");
}

/// The zoom factor of a press held `first` seconds in one pass, then `second` seconds in a pass that brings `then`.
fn hold(first: f64, second: f64, then: impl Fn(Pos2) -> Vec<Event>) -> (f64, f64) {
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (true, true))), hundred);
    let (at, device) = (rig.centre(), rig.device());
    rig.press(at);
    rig.tick(first, Vec::new());
    let after_first = rig.device() / device;
    rig.tick(second, then(at));
    (after_first, rig.device() / device)
}

#[trial]
fn a_hold_zooms_by_the_pass_clock_whatever_moves_its_passes_bring() {
    let (first, still) = hold(0.6, 0.4, |_| Vec::new());
    assert!(first > 1.0, "a press held still through a slow pass zooms in: {first}");
    assert!(still > first, "the next slow pass zooms on: {still} after {first}");
    // Small moves in a pass of a hold that zooms: the hold goes on as if the pointer were still.
    let (_, jitter) = hold(0.6, 0.4, |at| moves(at, vec2(8.0, 0.0)));
    assert!((jitter / still - 1.0).abs() < 1e-9, "moves of 8 points leave the hold's pace: {jitter} against {still}");
    // A drag past the start once the hold zooms, in a later pass, leaves it a hold.
    let (_, far) = hold(0.6, 0.4, |at| moves(at, vec2(100.0, 0.0)));
    assert!((far / still - 1.0).abs() < 1e-9, "a drag after the hold started leaves the hold: {far} against {still}");
    // Small moves short of the start in the pass that starts the hold leave it a hold.
    let (small, _) = hold(0.6, FRAME, |_| Vec::new());
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (true, true))), hundred);
    let (at, device) = (rig.centre(), rig.device());
    rig.press(at);
    rig.tick(0.6, moves(at, vec2(8.0, 0.0)));
    let moved = rig.device() / device;
    assert!((moved / small - 1.0).abs() < 1e-9, "moves of 8 points in the pass that starts the hold: {moved} against {small}");
}

/// A slow release pass with an optional small move before its release position. `earlier_hold` starts the hold in
/// a previous pass, so crossing the start at release must leave it zooming.
fn release_pass(animated: bool, by: Vec2, small_move: bool, earlier_hold: bool) -> CanvasView {
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (animated, true))), hundred);
    let at = rig.centre();
    rig.press(at);
    // Report the host's drag start while still short of the scrub threshold, so the slow pass can deliver Release
    // immediately. Otherwise the arena reports DragStart first and defers Release to a later pass.
    rig.tick(FRAME, vec![pointer::moved(at + vec2(5.0, 0.0))]);
    if earlier_hold {
        rig.tick(0.4, Vec::new());
    }
    let mut events = Vec::new();
    if small_move {
        events.push(pointer::moved(at + vec2(1.0, 0.0)));
    }
    events.push(pointer::release(at + by));
    rig.tick(0.4, events);
    rig.tick(FRAME, Vec::new());
    rig.view()
}

#[trial]
fn a_release_that_first_reaches_the_scrub_start_drops_only_a_same_pass_hold() {
    for by in [vec2(12.0, 0.0), vec2(100.0, 0.0), vec2(-100.0, 0.0), vec2(0.0, 100.0)] {
        let scrub = release_pass(false, by, true, false);
        let plain_release = release_pass(true, by, false, false);
        let moved_release = release_pass(true, by, true, false);
        assert_eq!(moved_release, scrub, "release at {by:?} restores the entire press view before starting the scrub");
        assert_eq!(moved_release, plain_release, "a small move before release makes no difference at {by:?}");
    }
}

#[trial]
fn a_short_release_or_a_hold_from_an_earlier_pass_keeps_its_hold_zoom() {
    let still = release_pass(true, Vec2::ZERO, false, false);
    assert!(still.zoom > 1.0, "the same-pass hold zooms");
    assert_eq!(release_pass(true, vec2(11.0, 0.0), true, false), still, "a short release keeps the same-pass hold");
    let earlier = release_pass(true, Vec2::ZERO, false, true);
    assert!(earlier.zoom > still.zoom, "an earlier hold keeps advancing");
    assert_eq!(release_pass(true, vec2(100.0, 0.0), true, true), earlier, "a distant release preserves an earlier hold");
}

#[trial]
fn cancelling_a_same_pass_hold_restores_the_press_view_and_release_cannot_reapply_it() {
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (true, true))), hundred);
    let at = rig.centre();
    let start = rig.view();
    rig.press(at);
    rig.tick(0.4, vec![pointer::window_blurred()]);
    assert_eq!(rig.view(), start, "losing focus cancels the hold and restores the press view");
    rig.release(at + vec2(100.0, 0.0), FRAME);
    assert_eq!(rig.view(), start, "release after cancellation does not apply a hold, scrub or click");
}
