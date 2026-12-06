//! The edit lifecycle of a drag on a value control: a gesture ends once whatever pass sees its press end, and a new
//! press starts a new one.

use super::{FIELD, START};
use craft_behavior::{CancelReason, EditEvent};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Frames, pointer, trial};
use craft_ui::text::NumberField;
use craft_ui::value_drag::Slider;
use egui::{Ui, Vec2};
use std::cell::{Cell, RefCell};

/// Where a gesture starts or ends.
#[derive(Debug, PartialEq)]
enum Bound {
    Begin,
    Commit,
    Cancel(CancelReason),
}

/// The begins, commits and cancels among `events`, in order.
fn bounds<T>(events: &[EditEvent<T>]) -> Vec<Bound> {
    events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Begin { .. } => Some(Bound::Begin),
            EditEvent::Commit { .. } => Some(Bound::Commit),
            EditEvent::Cancel { reason, .. } => Some(Bound::Cancel(*reason)),
            _ => None,
        })
        .collect()
}

/// A slider held in a drag whose release lands in a frame that does not show it lost its press with the pass it
/// missed: the gesture ends once, as a removal, when the slider is shown again, and the next press on it starts a
/// gesture of its own.
#[trial]
fn a_release_in_a_pass_the_slider_did_not_run_ends_its_gesture() {
    let value = RefCell::new(START);
    let shown = Cell::new(true);
    let events = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        if shown.get() {
            let out = Slider::new(Bind::bound(&mut *value.borrow_mut()), 0.0..=100.0).label("Opacity").show_at(ui, FIELD);
            events.borrow_mut().extend(out.events);
        }
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let from = FIELD.center();
    let to = from + Vec2::new(20.0, 0.0);
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    frames.frame(vec![pointer::moved(from + Vec2::new(10.0, 0.0))], &mut show);
    frames.frame(vec![pointer::moved(to)], &mut show);
    assert!(*value.borrow() > START, "the drag moved the value: {}", value.borrow());
    shown.set(false);
    frames.frame(vec![pointer::release(to)], &mut show);
    shown.set(true);
    frames.idle(3, &mut show);
    assert_eq!(
        bounds(&events.borrow()),
        [Bound::Begin, Bound::Cancel(CancelReason::Removed)],
        "the slider shown again ended the gesture once, as a removal"
    );

    // A new press at `to` and a drag start their own gesture, whether the press grabs the thumb or jumps it there.
    frames.frame(vec![pointer::press(to)], &mut show);
    frames.frame(vec![pointer::moved(to - Vec2::new(10.0, 0.0))], &mut show);
    frames.frame(vec![pointer::moved(to - Vec2::new(20.0, 0.0))], &mut show);
    frames.frame(vec![pointer::release(to - Vec2::new(20.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    assert_eq!(
        bounds(&events.borrow()),
        [Bound::Begin, Bound::Cancel(CancelReason::Removed), Bound::Begin, Bound::Commit],
        "the next press started a new gesture"
    );
}

/// A pass of another viewport between two frames of a held drag (a floating panel in its own window) leaves the drag
/// one gesture.
#[trial]
fn a_drag_stays_one_gesture_while_another_viewport_ends_a_pass() {
    let value = RefCell::new(START);
    let events = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = Slider::new(Bind::bound(&mut *value.borrow_mut()), 0.0..=100.0).label("Opacity").show_at(ui, FIELD);
        events.borrow_mut().extend(out.events);
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let from = FIELD.center();
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    frames.frame(vec![pointer::moved(from + Vec2::new(10.0, 0.0))], &mut show);
    frames.frame_in_viewport(egui::ViewportId::from_hash_of("floating panel"), Vec::new(), |_: &mut Ui| {});
    frames.frame(vec![pointer::moved(from + Vec2::new(20.0, 0.0))], &mut show);
    frames.frame(vec![pointer::release(from + Vec2::new(20.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    assert!(*value.borrow() > START, "the drag moved the value: {}", value.borrow());
    assert_eq!(bounds(&events.borrow()), [Bound::Begin, Bound::Commit], "the drag stayed one gesture across the other viewport's pass");
}

/// A number field's scrub released and pressed again in one frame gives two gestures, not one merged edit.
#[trial]
fn a_release_and_a_new_press_in_one_frame_give_two_gestures() {
    let value = RefCell::new(Some(START));
    let events = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = NumberField::new("Position X", Bind::bound(&mut *value.borrow_mut())).show_at(ui, FIELD);
        events.borrow_mut().extend(out.edit.events);
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let from = FIELD.center();
    let restart = from + Vec2::new(20.0, 0.0);
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    frames.frame(vec![pointer::moved(from + Vec2::new(10.0, 0.0))], &mut show);
    frames.frame(vec![pointer::moved(restart)], &mut show);
    let before_restart = value.borrow().expect("a value");
    assert!(before_restart > START, "the first scrub moved the value: {before_restart}");
    eprintln!("DIAG a_release_and_a_new_press_in_one_frame_give_two_gestures: before restart {before_restart} {:?}", bounds(&events.borrow()));
    frames.frame(vec![pointer::release(restart), pointer::press(restart)], &mut show);
    eprintln!("DIAG a_release_and_a_new_press_in_one_frame_give_two_gestures: release+press {:?} {:?}", value.borrow(), bounds(&events.borrow()));
    frames.frame(vec![pointer::moved(restart + Vec2::new(10.0, 0.0))], &mut show);
    eprintln!("DIAG a_release_and_a_new_press_in_one_frame_give_two_gestures: move 10 {:?} {:?}", value.borrow(), bounds(&events.borrow()));
    frames.frame(vec![pointer::moved(restart + Vec2::new(20.0, 0.0))], &mut show);
    eprintln!("DIAG a_release_and_a_new_press_in_one_frame_give_two_gestures: move 20 {:?} {:?}", value.borrow(), bounds(&events.borrow()));
    frames.frame(vec![pointer::release(restart + Vec2::new(20.0, 0.0))], &mut show);
    eprintln!("DIAG a_release_and_a_new_press_in_one_frame_give_two_gestures: release {:?} {:?}", value.borrow(), bounds(&events.borrow()));
    frames.idle(2, &mut show);
    assert!(value.borrow().expect("a value") > before_restart, "the second scrub moved the value on");
    assert_eq!(
        bounds(&events.borrow()),
        [Bound::Begin, Bound::Commit, Bound::Begin, Bound::Commit],
        "the new press started its own gesture"
    );
}
