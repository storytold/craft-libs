//! The edit lifecycle of a drag on a value control: a gesture ends once whatever pass sees its press end, and a new
//! press starts a new one.

use super::{FIELD, START};
use craft_behavior::{CancelReason, EditEvent, Mixed};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Frames, pointer, trial};
use craft_ui::text::NumberField;
use craft_ui::value_drag::{AngleDial, RangeSlider, Slider, Thumb, ThumbRow, TrackPress};
use egui::{Pos2, Rect, Ui, Vec2};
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

/// Shows a control over the two values, which takes its place in `FIELD` under the id salt.
type Control = fn(&mut Ui, &mut [f64; 2], &'static str);

fn slider(ui: &mut Ui, values: &mut [f64; 2], salt: &'static str, press: TrackPress) {
    Slider::new(Bind::bound(&mut values[0]), 0.0..=100.0).track_press(press).label("Level").id_salt(salt).show_at(ui, FIELD);
}

/// A click off the thumb of a value control moves the value there, also right after a click on another control that stood in
/// the same place: that one is not the first click of a double click, whose second click moves nothing.
#[trial]
fn a_click_that_follows_one_on_another_control_moves_the_value() {
    let at = FIELD.left_center() + Vec2::new(FIELD.width() * 0.8, 0.0);
    let controls: [(&str, Pos2, Control); 5] = [
        ("a slider set at the release", at, |ui, values, salt| slider(ui, values, salt, TrackPress::OnRelease)),
        ("a slider set at the press", at, |ui, values, salt| slider(ui, values, salt, TrackPress::OnPress)),
        ("a range slider", at, |ui, values, salt| {
            let mut ends = (Mixed::Same(values[0]), Mixed::Same(values[1]));
            RangeSlider::new(Bind::bound(&mut ends), 0.0..=100.0).label("Level").id_salt(salt).show_at(ui, FIELD);
            if let (Mixed::Same(low), Mixed::Same(high)) = ends {
                *values = [low, high];
            }
        }),
        ("a row of thumbs", at, |ui, values, salt| {
            let mut row = Mixed::each(*values);
            let thumbs = [Thumb::new("low"), Thumb::new("high")];
            ThumbRow::new(Bind::bound(&mut row), 0.0..=100.0).thumbs(thumbs).label("Level").id_salt(salt).show_at(ui, FIELD);
            if let [Mixed::Same(low), Mixed::Same(high)] = row {
                *values = [low, high];
            }
        }),
        ("a dial", FIELD.min + Vec2::new(32.0, 20.0), |ui, values, salt| {
            let face = Rect::from_min_size(FIELD.min, Vec2::splat(40.0));
            AngleDial::new(Bind::bound(&mut values[0])).label("Level").id_salt(salt).show_at(ui, face);
        }),
    ];
    for (name, at, control) in controls {
        let (mut before, mut values) = ([START, START + 10.0], [START, START + 10.0]);
        let first = Cell::new(true);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| if first.get() { control(ui, &mut before, "first") } else { control(ui, &mut values, "second") };
        frames.idle(2, &mut show);
        pointer::click(&mut frames, at, &mut show);
        first.set(false);
        frames.idle(1, &mut show);
        pointer::click(&mut frames, at, &mut show);
        assert_ne!(values, [START, START + 10.0], "{name}: the click moves the value");
        assert_eq!(values, before, "{name}: it moves it where the click on the first control moved that one's");
    }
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
    frames.frame(vec![pointer::release(restart), pointer::press(restart)], &mut show);
    frames.frame(vec![pointer::moved(restart + Vec2::new(10.0, 0.0))], &mut show);
    frames.frame(vec![pointer::moved(restart + Vec2::new(20.0, 0.0))], &mut show);
    frames.frame(vec![pointer::release(restart + Vec2::new(20.0, 0.0))], &mut show);
    frames.idle(2, &mut show);
    assert!(value.borrow().expect("a value") > before_restart, "the second scrub moved the value on");
    assert_eq!(bounds(&events.borrow()), [Bound::Begin, Bound::Commit, Bound::Begin, Bound::Commit], "the new press started its own gesture");
}
