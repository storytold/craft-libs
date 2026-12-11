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
