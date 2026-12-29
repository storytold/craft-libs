//! Where a Scrubby Zoom drag starts: at the first move 12 points from the press on either axis, which zooms nothing;
//! later moves count from its horizontal offset (photocraft#18681). A child of the view tools' tests, for their rig.

use super::{FRAME, Rig, options};
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, ZoomScheme};
use craft_ui::canvas::{ZoomDrag, ZoomTool};
use craft_ui::testing::{pointer, trial};
use egui::{Pos2, Rect, Vec2, vec2};

const SCHEME: ZoomScheme = ZoomScheme::PHOTOSHOP;
const SIZE: Size = Size::new(800.0, 600.0);
const ANCHOR: Pos2 = Pos2::new(309.0, 273.0);

/// The zoom factor a scrub pressed at `zoom` ends at after moving to each of `moves` (offsets from the press).
fn scrub(zoom: f64, moves: &[Vec2]) -> f64 {
    let mut view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)), Point::new(400.0, 300.0), zoom);
    let mut drag = ZoomDrag::begin(&view, ANCHOR, true, 1.0);
    for by in moves {
        drag.drag(&mut view, ANCHOR + *by, SIZE, 1.0, &SCHEME);
    }
    view.zoom / zoom
}

/// Horizontal moves to each of `xs`.
fn along(xs: &[f32]) -> Vec<Vec2> {
    xs.iter().map(|x| vec2(*x, 0.0)).collect()
}

/// Horizontal moves of `step` points up to `to`, then back down to `back` when given.
fn steps(step: f32, to: f32, back: Option<f32>) -> Vec<Vec2> {
    let mut xs: Vec<f32> = (1..).map(|i| i as f32 * step).take_while(|x| *x <= to).collect();
    if let Some(back) = back {
        xs.extend((1..).map(|i| to - i as f32 * step).take_while(|x| *x >= back));
    }
    along(&xs)
}

#[trial]
fn a_scrub_starts_twelve_points_out_on_either_axis_and_counts_from_there() {
    // The reference application's measured ends, from 100 % unless named.
    let cases: [(&str, f64, Vec<Vec2>, f64); 15] = [
        ("+100 in one move", 1.0, along(&[100.0]), 1.0),
        ("50 then 100", 1.0, along(&[50.0, 100.0]), 2.0),
        ("+100 in moves of 20", 1.0, steps(20.0, 100.0, None), 3.03143),
        ("+100 in moves of 5", 1.0, steps(5.0, 100.0, None), 3.24901),
        ("+100 in moves of 1", 1.0, steps(1.0, 100.0, None), 3.38698),
        ("11 then 100", 1.0, along(&[11.0, 100.0]), 1.0),
        ("12 then 100", 1.0, along(&[12.0, 100.0]), 3.38698),
        ("-12 then -100", 1.0, along(&[-12.0, -100.0]), 0.29525),
        ("(0, 11) then (100, 11)", 1.0, vec![vec2(0.0, 11.0), vec2(100.0, 11.0)], 1.0),
        ("(0, 12) then (100, 12)", 1.0, vec![vec2(0.0, 12.0), vec2(100.0, 12.0)], 4.0),
        ("(8, 10) then (100, 10)", 1.0, vec![vec2(8.0, 10.0), vec2(100.0, 10.0)], 1.0),
        ("12, 100, back to 50", 1.0, along(&[12.0, 100.0, 50.0]), 1.69349),
        ("30, 130, back to 30", 1.0, along(&[30.0, 130.0, 30.0]), 1.0),
        ("from 400 %: 11 then 100", 4.0, along(&[11.0, 100.0]), 1.0),
        ("from 400 %: 12 then 100", 4.0, along(&[12.0, 100.0]), 3.38698),
    ];
    for (label, zoom, moves, want) in cases {
        let got = scrub(zoom, &moves);
        assert!((got / want - 1.0).abs() < 0.005, "{label}: {got} against the measured {want}");
    }
    // The start move zooms nothing even from a zoom past the document's range.
    let past = SCHEME.max_device() * 2.0;
    assert_eq!(scrub(past, &along(&[12.0])), 1.0, "the start move from {past} leaves the zoom");
    // Out and back in 5 point moves ends below where it began: the start move's offset is not undone.
    let there_and_back = scrub(1.0, &steps(5.0, 100.0, Some(0.0)));
    assert!(there_and_back < 1.0, "+100 then -100 in 5 point moves ends below 100 %: {there_and_back}");
}

#[trial]
fn moves_short_of_the_start_leave_the_zoom_and_the_press_still_clicks_or_holds() {
    let hundred = |room: egui::Rect| CanvasView::new(room, Point::new(600.0, 450.0), 1.0);
    // A press at the centre that moves 11 points right in 10 moves over `secs`, then lets go there.
    let small = |animated: bool, secs: f64, moves: bool| {
        let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (animated, true))), hundred);
        let (at, device) = (rig.centre(), rig.device());
        let to = at + vec2(if moves { 11.0 } else { 0.0 }, 0.0);
        rig.press(at);
        for step in 1..=10 {
            rig.tick(secs / 10.0, vec![pointer::moved(at + (to - at) * (step as f32 / 10.0))]);
        }
        let held = rig.device() / device;
        rig.release(to, FRAME);
        (held, rig.device() / device)
    };
    // A quick small drag with Animated Zoom off is a click step.
    let (during, after) = small(false, 0.25, true);
    let (_, click) = small(false, 0.25, false);
    assert_eq!(during, 1.0, "moves short of the start zoom nothing");
    assert!(click > 1.0 && (after / click - 1.0).abs() < 1e-9, "a quick 11 point drag is a click step: {after} against {click}");
    // A slow small drag with Animated Zoom on is the press-and-hold zoom, as a press held still for as long.
    let (moved, _) = small(true, 1.2, true);
    let (still, _) = small(true, 1.2, false);
    assert!(still > 1.0, "the hold zooms: {still}");
    assert!((moved / still - 1.0).abs() < 1e-9, "small moves leave the hold zoom: {moved} against {still}");
    // A release that reaches the start in the frame of its last move, after a drag short of it, is no click step.
    let mut rig = Rig::new(ZoomTool::new(options(|o| (o.animated_zoom, o.scrubby_zoom) = (false, true))), hundred);
    let (at, device) = (rig.centre(), rig.device());
    rig.press(at);
    rig.tick(FRAME, vec![pointer::moved(at + vec2(5.0, 0.0))]);
    let to = at + vec2(13.0, 0.0);
    rig.tick(FRAME, vec![pointer::moved(to), pointer::release(to)]);
    rig.tick(FRAME, Vec::new());
    assert_eq!(rig.device(), device, "a release that starts the scrub zooms nothing");
}
