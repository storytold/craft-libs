//! Escape in a number field's popup slider with `popup_slider_escape_undoes_step`: it closes the slider and puts back
//! only the value from before the last drag or arrow step (storytold/photocraft#19645).

use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// An Opacity field over 1 to 100 % that starts at `start`, its slider popup closed.
fn opacity(start: f64, undoes_step: bool) -> (Fixture, Rc<Cell<Option<f64>>>) {
    opacity_from(Some(start), undoes_step)
}

/// An Opacity field over 1 to 100 % that starts at `start`, which may be blank, its slider popup closed.
fn opacity_from(start: Option<f64>, undoes_step: bool) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(start));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let field = NumberField::new("Opacity", Bind::bound(&mut now)).range(1.0..=100.0).step(1.0).unit("%").popup_slider(1.0..=100.0);
        let field = if undoes_step { field.popup_slider_escape_undoes_step() } else { field };
        field.show(ui);
        held.set(now);
    });
    fixture.settle();
    (fixture, value)
}

/// Opens the slider with a click on the field's chevron.
fn open(fixture: &mut Fixture) {
    click_chevron(fixture);
    assert!(slider_open(fixture), "the chevron opened the slider");
}

fn click_chevron(fixture: &mut Fixture) {
    let chevron = fixture.by_role(Role::BUTTON).into_iter().next().unwrap_or_else(|| panic!("the field shows its chevron"));
    fixture.click(&chevron).settle();
}

fn slider_open(fixture: &Fixture) -> bool {
    !fixture.by_role(Role::SLIDER).is_empty()
}

/// Drags on the open slider from its centre by `share` of its width: one gesture.
fn drag(fixture: &mut Fixture, share: f32) {
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().unwrap_or_else(|| panic!("the slider is open"));
    fixture.drag_at(slider.rect.center(), Vec2::new(slider.rect.width() * share, 0.0)).settle();
}

fn escape(fixture: &mut Fixture) {
    fixture.key(Key::Escape, Modifiers::NONE).settle();
}

fn now(value: &Cell<Option<f64>>) -> f64 {
    value.get().unwrap_or_else(|| panic!("the field holds a number"))
}

/// Two drags, then Escape: the slider closes and the value is the first drag's, not the second's nor the start.
#[trial]
fn escape_after_two_drags_puts_back_the_first_drags_value() {
    let (mut fixture, value) = opacity(41.0, true);
    open(&mut fixture);
    drag(&mut fixture, 0.1);
    let first = now(&value);
    assert!(first != 41.0, "the first drag moved the value: {first}");
    drag(&mut fixture, 0.38);
    let second = now(&value);
    assert!(second > first, "the second drag moved the value on: {first} then {second}");
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(now(&value), first, "Escape undid only the second drag");
}

/// One drag, then Escape: the value from when the slider opened comes back.
#[trial]
fn escape_after_one_drag_puts_back_the_opening_value() {
    let (mut fixture, value) = opacity(27.0, true);
    open(&mut fixture);
    drag(&mut fixture, 0.37);
    assert!(now(&value) > 27.0, "the drag moved the value");
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(now(&value), 27.0, "Escape undid the drag");
}

/// A drag then an arrow step, then Escape: only the arrow step is undone. Two arrow steps, then Escape: only the
/// second is undone.
#[trial]
fn escape_undoes_only_the_last_arrow_step() {
    let (mut fixture, value) = opacity(60.0, true);
    open(&mut fixture);
    drag(&mut fixture, 0.1);
    let dragged = now(&value);
    assert!(dragged > 60.0, "the drag moved the value");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(now(&value) > dragged, "Right stepped the value up");
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(now(&value), dragged, "Escape undid the step and kept the drag");

    let (mut fixture, value) = opacity(60.0, true);
    open(&mut fixture);
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let once = now(&value);
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let twice = now(&value);
    assert!(60.0 < once && once < twice, "each Right stepped the value up: {once} then {twice}");
    escape(&mut fixture);
    assert_eq!(now(&value), once, "Escape undid the second step only");
}

/// Opened and closed with Escape with no step on the slider: the value stays.
#[trial]
fn escape_with_no_step_keeps_the_value() {
    let (mut fixture, value) = opacity(41.0, true);
    open(&mut fixture);
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(now(&value), 41.0, "nothing to undo");
}

/// A field that does not ask for it keeps every step on Escape.
#[trial]
fn without_the_option_escape_keeps_the_last_step() {
    let (mut fixture, value) = opacity(41.0, false);
    open(&mut fixture);
    drag(&mut fixture, 0.1);
    let dragged = now(&value);
    assert!(dragged != 41.0, "the drag moved the value");
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(now(&value), dragged, "the drag stays");
}

/// A blank field, one arrow step on the slider, then Escape: the field is blank again, not the slider's middle.
#[trial]
fn escape_after_a_step_from_blank_puts_back_the_blank() {
    let (mut fixture, value) = opacity_from(None, true);
    open(&mut fixture);
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(value.get().is_some(), "Right gave the blank field a number");
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(value.get(), None, "Escape put the blank back");
}

/// A step, then the chevron closes the slider: Escape after reopening it has no step of its own to undo, so the value
/// from the earlier opening stays.
#[trial]
fn a_step_from_an_earlier_opening_is_not_undone() {
    let (mut fixture, value) = opacity(41.0, true);
    open(&mut fixture);
    drag(&mut fixture, 0.1);
    let dragged = now(&value);
    assert!(dragged != 41.0, "the drag moved the value");
    click_chevron(&mut fixture);
    assert!(!slider_open(&fixture), "the chevron closed the slider");
    open(&mut fixture);
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(now(&value), dragged, "Escape kept the step from the earlier opening");
}

/// A blank field whose binding gets a number while the slider is open, then one arrow step and Escape: the number the
/// step moved from comes back, not the blank from when the slider opened.
#[trial]
fn escape_puts_back_the_value_the_step_started_from() {
    let (mut fixture, value) = opacity_from(None, true);
    open(&mut fixture);
    value.set(Some(60.0));
    fixture.settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(now(&value) > 60.0, "Right stepped up from the new number");
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(value.get(), Some(60.0), "Escape put back the number the step started from");
}

/// A blank field, two Right presses that land in one pass, then Escape: only the second step is undone, so the value
/// is the first step's, not the blank.
#[trial]
fn escape_after_two_steps_from_blank_in_one_pass_undoes_only_the_second() {
    let (mut fixture, once) = opacity_from(None, true);
    open(&mut fixture);
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let once = now(&once);

    let (mut fixture, value) = opacity_from(None, true);
    open(&mut fixture);
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE), key_press(Key::ArrowRight, Modifiers::NONE)]).settle();
    assert!(now(&value) > once, "both presses stepped the value: {once} then {}", now(&value));
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(value.get(), Some(once), "Escape undid the second step only");
}

/// A field kept to 0 to 10 whose slider reaches 100, at its top, two Right presses in one pass, then Escape: the value
/// put back is the field's own value before the second step, inside the field's range, not the slider's number.
#[trial]
fn escape_puts_back_the_fields_settled_value_not_the_sliders() {
    let value = Rc::new(Cell::new(Some(10.0)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Level", Bind::bound(&mut now))
            .range(0.0..=10.0)
            .step(1.0)
            .popup_slider(0.0..=100.0)
            .popup_slider_escape_undoes_step()
            .show(ui);
        held.set(now);
    });
    fixture.settle();
    open(&mut fixture);
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE), key_press(Key::ArrowRight, Modifiers::NONE)]).settle();
    assert!(now(&value) <= 10.0, "the field kept the steps inside its range: {}", now(&value));
    let stepped = now(&value);
    escape(&mut fixture);
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert!(now(&value) <= 10.0, "Escape put back a value inside the field's range: {}", now(&value));
    assert_eq!(now(&value), stepped, "the second step changed nothing the field kept, so Escape changes nothing");
}

/// A Right press and Escape that land in one pass: the slider closes and the step is undone.
#[trial]
fn escape_in_the_same_pass_as_a_step_undoes_it() {
    let (mut fixture, value) = opacity(41.0, true);
    open(&mut fixture);
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE), key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(now(&value), 41.0, "Escape undid the step from its own pass");
}
