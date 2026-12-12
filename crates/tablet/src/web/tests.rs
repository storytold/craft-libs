//! Which pointer events bring pen pressure to the canvas.

use crate::web::Phase::{Down, End, Move};
use crate::web::{PenPressure, Phase};

/// The pressures a sequence of `(pointer type, phase, pressure)` events reports.
fn run(events: &[(&str, Phase, f32)]) -> Vec<Option<f32>> {
    let mut press = PenPressure::default();
    events.iter().map(|(t, phase, p)| press.event(t, *phase, *p)).collect()
}

/// What waits for the next frame after `events`.
fn pending(events: &[(&str, Phase, f32)]) -> Option<f32> {
    let mut press = PenPressure::default();
    for (t, phase, p) in events {
        press.event(t, *phase, *p);
    }
    press.take()
}

#[test]
fn a_pen_reports_its_pressure() {
    assert_eq!(run(&[("pen", Down, 0.3), ("pen", Move, 1.0), ("pen", Move, 0.01)]), [Some(0.3), Some(1.0), Some(0.01)]);
    assert_eq!(run(&[("pen", Down, 1.4)]), [Some(1.0)], "clamped to 1");
    assert_eq!(pending(&[("pen", Down, 0.3), ("pen", Move, 0.8)]), Some(0.8), "the latest waits for the frame");
}

#[test]
fn a_frame_takes_the_pressure_once() {
    let mut press = PenPressure::default();
    press.event("pen", Down, 0.4);
    assert_eq!(press.take(), Some(0.4));
    assert_eq!(press.take(), None);
}

#[test]
fn a_pressure_sensitive_pen_keeps_0_5_along_its_press() {
    let pressures = run(&[("pen", Down, 0.3), ("pen", Move, 0.4), ("pen", Move, 0.5), ("pen", Move, 0.6), ("pen", Move, 0.5)]);
    assert_eq!(pressures, [Some(0.3), Some(0.4), Some(0.5), Some(0.6), Some(0.5)]);
}

#[test]
fn a_pen_with_no_real_pressure_reports_none() {
    assert_eq!(run(&[("pen", Move, 0.0)]), [None], "in the air");
    assert_eq!(run(&[("pen", Down, 0.5), ("pen", Move, 0.5), ("pen", Move, 0.5)]), [None, None, None], "pressed, without a pressure sensor");
    assert_eq!(run(&[("pen", Down, 0.5), ("pen", Move, 0.0), ("pen", Move, 0.5)]), [None, None, None], "0 before any real pressure");
    assert_eq!(run(&[("pen", Down, -0.2), ("pen", Move, f32::NAN), ("pen", Move, f32::INFINITY)]), [None, None, None]);
}

#[test]
fn a_pressure_sensitive_pen_tapers_to_zero_while_pressed() {
    assert_eq!(run(&[("pen", Down, 0.6), ("pen", Move, 0.2), ("pen", Move, 0.0)]), [Some(0.6), Some(0.2), Some(0.0)]);
    assert_eq!(pending(&[("pen", Down, 0.6), ("pen", Move, 0.0)]), Some(0.0), "a real zero waits for the frame");
    // Once the pen lifts, 0 is the air again.
    assert_eq!(run(&[("pen", Down, 0.6), ("pen", End, 0.0), ("pen", Move, 0.0)]), [Some(0.6), None, None]);
}

#[test]
fn the_release_keeps_the_last_pressure_for_its_frame() {
    // A move and the release between two frames: the frame that ends the stroke takes the move's.
    assert_eq!(pending(&[("pen", Down, 0.2), ("pen", Move, 0.9), ("pen", End, 0.0)]), Some(0.9));
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", End, 0.0)]), Some(0.8), "cancelled or released");
}

#[test]
fn a_new_press_starts_afresh() {
    // A pressure-sensitive press, then a press of a pen reporting only 0.5.
    assert_eq!(run(&[("pen", Down, 0.7), ("pen", Move, 0.5), ("pen", Down, 0.5), ("pen", Move, 0.5)]), [Some(0.7), Some(0.5), None, None]);
    // A mouse in between ends the pen's press too.
    assert_eq!(run(&[("pen", Down, 0.7), ("mouse", Move, 0.0), ("pen", Move, 0.5)]), [Some(0.7), None, None]);
}

#[test]
fn pen_pressure_waiting_for_a_frame_never_reaches_a_mouse_press() {
    // A pen press, then a mouse press before the frame took the pen's pressure.
    assert_eq!(pending(&[("pen", Down, 0.8), ("mouse", Down, 0.5)]), None);
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", Move, 0.9), ("mouse", Down, 0.5), ("mouse", Move, 0.5)]), None);
    // Nor a press after the pen's press was cancelled or ended.
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", End, 0.0), ("mouse", Down, 0.5)]), None);
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", End, 0.0), ("pen", Down, 0.5)]), None, "a new pen press");
    // A finger's press clears it too: its force comes with its touch.
    assert_eq!(pending(&[("pen", Down, 0.8), ("touch", Down, 0.3)]), None);
}

#[test]
fn a_mouse_and_a_finger_report_none() {
    // A pressed mouse reports 0.5, a finger its touch's force, which the touch event brings itself.
    for p in [0.0, 0.3, 0.5, 1.0] {
        for phase in [Down, Move, End] {
            assert_eq!(run(&[("mouse", phase, p)]), [None]);
            assert_eq!(run(&[("touch", phase, p)]), [None]);
            assert_eq!(run(&[("", phase, p)]), [None], "an unknown pointer");
            assert_eq!(pending(&[("mouse", phase, p), ("touch", phase, p)]), None);
        }
    }
}

#[test]
fn each_canvas_consumes_only_the_pressure_from_its_own_contact() {
    let mut a = crate::web::CanvasPressure::default();
    let mut b = crate::web::CanvasPressure::default();
    a.event(1, "pen", Down, 0.25, true);
    b.event(2, "pen", Down, 0.65, true);
    for canvas in [&mut a, &mut b] {
        canvas.event(1, "pen", Move, 0.4, false);
        canvas.event(2, "pen", Move, 0.8, false);
        canvas.event(1, "pen", End, 0.0, false);
        canvas.event(1, "pen", Move, 0.0, false);
    }
    assert_eq!(b.take(), Some(0.8), "B repaints first without draining A");
    assert_eq!(a.take(), Some(0.4), "A receives its last pressure even after release outside it");
    assert_eq!(a.take(), None);
    assert_eq!(b.take(), None);
}

#[test]
fn only_canvas_local_takeover_clears_pressure_and_the_held_pen_can_resume() {
    let mut canvas = crate::web::CanvasPressure::default();
    canvas.event(1, "pen", Move, 0.8, false);
    assert_eq!(canvas.take(), None, "a pen starting elsewhere does not supply pressure");
    canvas.event(2, "pen", Down, 0.8, true);
    canvas.event(3, "mouse", Move, 0.0, false);
    assert_eq!(canvas.take(), Some(0.8), "a mouse elsewhere cannot drain this canvas");

    canvas.event(2, "pen", Move, 0.6, true);
    canvas.event(3, "mouse", Move, 0.0, true);
    assert_eq!(canvas.take(), None, "the mouse's frame cannot use stale pen pressure");

    canvas.event(2, "pen", Move, 0.7, true);
    canvas.event(4, "touch", Down, 0.25, true);
    assert_eq!(canvas.take(), None, "a touch uses its own force");
    canvas.event(2, "pen", Move, 0.4, false);
    assert_eq!(canvas.take(), Some(0.4), "the held pen resumes, also off-canvas");
}
