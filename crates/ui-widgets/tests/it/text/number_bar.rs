//! An options bar's number field: arrow keys add steps to the value as it is (`bar_steps`), and only the side label
//! scrubs (`label_scrub_only`). Plain fields keep the grid steps and the body scrub.

use craft_host::target::Os;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberKeys};
use egui::{CursorIcon, Key, Modifiers, vec2};
use std::cell::Cell;
use std::ops::RangeInclusive;
use std::rc::Rc;

/// How the field under test is set up.
#[derive(Clone, Copy)]
struct Setup {
    step: f64,
    range: (f64, f64),
    bar_steps: bool,
    label_scrub_only: bool,
    /// The field ends an edit as an options bar's does (`NumberKeys::Bar`).
    bar_keys: bool,
    /// The field has a popup slider, whose close key is Alt+Up.
    popup_slider: bool,
}

/// An Opacity-like field: whole percents from 1 to 100.
const OPACITY: Setup = Setup { step: 1.0, range: (1.0, 100.0), bar_steps: true, label_scrub_only: false, bar_keys: false, popup_slider: false };
/// A Feather-like field: a tenth of a pixel from 0 to 1000.
const FEATHER: Setup = Setup { step: 0.1, range: (0.0, 1000.0), bar_steps: true, label_scrub_only: false, bar_keys: false, popup_slider: false };

/// A field named "Amount" with a scrubbing side label, at `start`.
fn field(setup: Setup, start: f64) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(Some(start)));
    let shown = Rc::clone(&value);
    let range: RangeInclusive<f64> = setup.range.0..=setup.range.1;
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Amount").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let mut current = shown.get();
            let mut field = NumberField::new("Amount", Bind::bound(&mut current)).step(setup.step).range(range.clone()).scrub_by_label();
            if setup.bar_steps {
                field = field.bar_steps();
            }
            if setup.label_scrub_only {
                field = field.label_scrub_only();
            }
            if setup.bar_keys {
                field = field.keys(NumberKeys::Bar);
            }
            if setup.popup_slider {
                field = field.popup_slider(range.clone());
            }
            field.show(ui);
            shown.set(current);
        });
    });
    fixture.settle();
    (fixture, value)
}

/// The value after a click on the field at `start` and `key` with `modifiers`.
fn after_key(setup: Setup, start: f64, key: Key, modifiers: Modifiers) -> Option<f64> {
    let (mut fixture, value) = field(setup, start);
    let target = fixture.by_label("Amount").expect("the Amount field");
    fixture.click(&target).settle();
    fixture.key(key, modifiers).settle();
    value.get()
}

/// storytold/photocraft#16807: Shift+arrows add ten steps without going to a multiple first, Alt is the plain step,
/// and the range still holds.
#[trial]
fn bar_steps_add_to_the_value_as_it_is() {
    assert_eq!(after_key(OPACITY, 53.0, Key::ArrowUp, Modifiers::SHIFT), Some(63.0), "53, Shift+Up");
    assert_eq!(after_key(OPACITY, 57.0, Key::ArrowDown, Modifiers::SHIFT), Some(47.0), "57, Shift+Down");
    assert_eq!(after_key(OPACITY, 53.0, Key::ArrowUp, Modifiers::NONE), Some(54.0), "53, Up");
    assert_eq!(after_key(OPACITY, 50.0, Key::ArrowUp, Modifiers::ALT), Some(51.0), "50, Alt+Up");
    assert_eq!(after_key(OPACITY, 50.0, Key::ArrowDown, Modifiers::ALT), Some(49.0), "50, Alt+Down");
    // Alt+Up is a popup's close key; with the slider closed, a bar's field steps instead.
    let slider = Setup { popup_slider: true, ..OPACITY };
    assert_eq!(after_key(slider, 50.0, Key::ArrowUp, Modifiers::ALT), Some(51.0), "50, Alt+Up on a field with a popup slider");
    assert_eq!(after_key(OPACITY, 98.0, Key::ArrowUp, Modifiers::SHIFT), Some(100.0), "98, Shift+Up clamps");
    assert_eq!(after_key(OPACITY, 3.0, Key::ArrowDown, Modifiers::SHIFT), Some(1.0), "3, Shift+Down clamps");
    assert_eq!(after_key(FEATHER, 10.0, Key::ArrowUp, Modifiers::NONE), Some(10.1), "Feather 10, Up");
    assert_eq!(after_key(FEATHER, 10.0, Key::ArrowUp, Modifiers::SHIFT), Some(11.0), "Feather 10, Shift+Up");
    assert_eq!(after_key(FEATHER, 10.05, Key::ArrowUp, Modifiers::SHIFT), Some(11.05), "Feather 10.05, Shift+Up");
    let fine = Setup { step: 1e-10, range: (0.0, 1.0), ..OPACITY };
    assert_eq!(after_key(fine, 0.0, Key::ArrowUp, Modifiers::NONE), Some(1e-10), "a step finer than a field's decimals still moves");
    let finer = Setup { step: 1e-13, range: (0.0, 1.0), ..OPACITY };
    assert_eq!(after_key(finer, 0.0, Key::ArrowUp, Modifiers::NONE), Some(1e-13), "a step finer than twelve places still moves");
    let odd = Setup { step: 1.5e-12, range: (0.0, 1.0), ..OPACITY };
    assert_eq!(after_key(odd, 0.0, Key::ArrowUp, Modifiers::NONE), Some(1.5e-12), "a step with digits past twelve places keeps them");
    let vast = Setup { step: 1.0, range: (0.0, f64::MAX), ..OPACITY };
    assert_eq!(after_key(vast, 1e300, Key::ArrowUp, Modifiers::NONE), Some(1e300), "a value too large to round stays finite");
}

/// A value with digits past twelve places keeps them through a step: rounding the sum would move it by more than
/// float noise (1.4e-12 up by 1e-12 would read 2e-12, and back down 1e-12, not where it started).
#[trial]
fn bar_steps_keep_a_values_digits_past_twelve_places() {
    let tiny = Setup { step: 1e-12, range: (0.0, 1.0), ..OPACITY };
    let (mut fixture, value) = field(tiny, 1.4e-12);
    let target = fixture.by_label("Amount").expect("the Amount field");
    fixture.click(&target).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let up = value.get().unwrap_or_default();
    assert!((up - 2.4e-12).abs() < 1e-24, "1.4e-12, Up: {up:e}");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let back = value.get().unwrap_or_default();
    assert!((back - 1.4e-12).abs() < 1e-24, "and Down goes back to the start: {back:e}");
}

/// A step much smaller than its value moves it the right way: rounding the sum must not undo it (1.0000000000000002
/// up by 2e-16 would round to 1, a step down).
#[trial]
fn bar_steps_never_reverse_a_step_much_smaller_than_the_value() {
    let start = 1.0 + f64::EPSILON;
    let small = Setup { step: 2e-16, range: (0.0, 2.0), ..OPACITY };
    let up = after_key(small, start, Key::ArrowUp, Modifiers::NONE).expect("Up leaves a value");
    assert!(up > start, "{start:e}, Up: {up:e}");
    let down = after_key(small, start, Key::ArrowDown, Modifiers::NONE).expect("Down leaves a value");
    assert!(down < start, "{start:e}, Down: {down:e}");
}

/// Ctrl+Up, Ctrl+Down, Page Up and Page Down leave a bar's field as it is.
#[trial]
fn bar_steps_take_no_ctrl_or_page_key_steps() {
    for (key, modifiers) in
        [(Key::ArrowUp, Modifiers::CTRL), (Key::ArrowDown, Modifiers::CTRL), (Key::PageUp, Modifiers::NONE), (Key::PageDown, Modifiers::NONE)]
    {
        assert_eq!(after_key(OPACITY, 51.0, key, modifiers), Some(51.0), "{key:?} {modifiers:?}");
    }
}

/// Without `bar_steps` the field keeps its grid steps: Shift goes to the next multiple of ten, Page keys step.
#[trial]
fn a_plain_field_keeps_its_grid_steps() {
    let plain = Setup { bar_steps: false, ..OPACITY };
    assert_eq!(after_key(plain, 53.0, Key::ArrowUp, Modifiers::SHIFT), Some(60.0), "53, Shift+Up");
    assert_eq!(after_key(plain, 51.0, Key::PageUp, Modifiers::NONE), Some(60.0), "51, Page Up");
}

/// `shift_adds_ten` changes Shift+Up and Shift+Down alone: they add ten to the value as it is, held to the range.
#[trial]
fn shift_adds_ten_leaves_every_other_key() {
    let after = |adds: bool, start: f64, key: Key, modifiers: Modifiers| {
        let value = Rc::new(Cell::new(Some(start)));
        let shown = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            let field = NumberField::new("Amount", Bind::bound(&mut current)).step(1.0).range(1.0..=100.0);
            if adds { field.shift_adds_ten() } else { field }.show(ui);
            shown.set(current);
        });
        fixture.settle();
        let target = fixture.by_label("Amount").expect("the Amount field");
        fixture.click(&target).settle();
        fixture.key(key, modifiers).settle();
        value.get()
    };
    for (start, key, end) in [(21.0, Key::ArrowUp, 31.0), (31.0, Key::ArrowDown, 21.0), (95.0, Key::ArrowUp, 100.0), (5.0, Key::ArrowDown, 1.0)] {
        assert_eq!(after(true, start, key, Modifiers::SHIFT), Some(end), "{start} {key:?}");
    }
    for (key, modifiers) in [
        (Key::ArrowUp, Modifiers::NONE),
        (Key::ArrowUp, Modifiers::ALT),
        (Key::ArrowUp, Modifiers::CTRL),
        (Key::ArrowUp, Modifiers::CTRL | Modifiers::SHIFT),
        (Key::PageUp, Modifiers::NONE),
        (Key::PageDown, Modifiers::NONE),
    ] {
        assert_eq!(after(true, 53.5, key, modifiers), after(false, 53.5, key, modifiers), "{key:?} {modifiers:?}");
    }
}

/// Ctrl counts as the arrow's own press had it, not as it stands at the end of the pass: on macOS the move itself does
/// not name it.
#[trial]
fn an_arrow_reads_the_ctrl_of_its_own_press() {
    let after = |bar: bool, pressed: Modifiers, held: Modifiers| {
        let value = Rc::new(Cell::new(Some(53.5)));
        let shown = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            let field = NumberField::new("Amount", Bind::bound(&mut current)).step(1.0).range(1.0..=100.0);
            if bar { field.bar_steps() } else { field.shift_adds_ten() }.show(ui);
            shown.set(current);
        });
        fixture.os(Os::Mac).settle();
        let target = fixture.by_label("Amount").expect("the Amount field");
        fixture.click(&target).settle();
        fixture.hold(held).frame(vec![key_press(Key::ArrowUp, pressed)]);
        fixture.hold(Modifiers::NONE).settle();
        value.get()
    };
    let (none, ctrl, shift) = (Modifiers::NONE, Modifiers::CTRL, Modifiers::SHIFT);
    assert_eq!(after(false, shift, ctrl | shift), Some(63.5), "Ctrl after the press leaves the ten steps");
    assert_ne!(after(false, ctrl | shift, shift), Some(63.5), "Ctrl let go after the press still counts");
    assert_eq!(after(true, none, ctrl), Some(54.5), "a bar's field steps, Ctrl came later");
    assert_eq!(after(true, ctrl, none), Some(53.5), "a bar's field takes no Ctrl+Up");
}

/// `arrow_steps_keep_decimals` reads the Ctrl of the arrow's own press too.
#[trial]
fn kept_decimal_arrows_read_the_ctrl_of_their_own_press() {
    let after = |pressed: Modifiers, held: Modifiers| {
        let value = Rc::new(Cell::new(Some(53.5)));
        let shown = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            NumberField::new("Amount", Bind::bound(&mut current)).step(1.0).range(1.0..=100.0).arrow_steps_keep_decimals().show(ui);
            shown.set(current);
        });
        fixture.os(Os::Mac).settle();
        let target = fixture.by_label("Amount").expect("the Amount field");
        fixture.click(&target).settle();
        fixture.hold(held).frame(vec![key_press(Key::ArrowUp, pressed)]);
        fixture.hold(Modifiers::NONE).settle();
        value.get()
    };
    let (none, ctrl, shift) = (Modifiers::NONE, Modifiers::CTRL, Modifiers::SHIFT);
    assert_eq!(after(none, ctrl), Some(54.5), "Ctrl after the press leaves the step");
    assert_eq!(after(shift, ctrl | shift), Some(63.5), "and the ten steps");
    assert_ne!(after(ctrl | shift, shift), Some(63.5), "Ctrl let go after the press still counts");
}

/// A field and its label can scrub vertically while the popup slider's handle still scrubs horizontally.
#[trial]
fn the_cursor_follows_the_hovered_scrub_source() {
    let mut fixture = Fixture::new(|ui| {
        Field::new("Amount").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            NumberField::new("Amount", Bind::given(Some(50.0)))
                .range(0.0..=100.0)
                .scrub_axis(craft_behavior::Axis::Y)
                .scrub_by_label()
                .popup_slider(0.0..=100.0)
                .show(ui);
        });
    });
    fixture.settle();
    let body = fixture.by_label("Amount").expect("the field").center();
    let label = fixture.texts().iter().find(|text| text.text == "Amount").expect("the scrub caption").rect.center();
    let chevron = fixture.by_role(craft_ui::contract::Role::BUTTON).first().expect("the slider chevron").center();
    for (at, expected) in [(body, CursorIcon::ResizeVertical), (chevron, CursorIcon::ResizeHorizontal), (label, CursorIcon::ResizeVertical)] {
        fixture.frame(vec![moved(at)]).settle();
        assert_eq!(fixture.cursor_icon(), expected, "hover at {at:?}");
    }
}

/// storytold/photocraft#16814: with `label_scrub_only` the pointer over the field's body is the text cursor and a drag
/// on it leaves the value and puts the field in edit; a drag on the label still scrubs, a point a step. A plain field
/// scrubs from its body under the resize cursor.
#[trial]
fn only_the_label_scrubs_a_bar_s_field() {
    let setup = Setup { label_scrub_only: true, ..OPACITY };
    let (mut fixture, value) = field(setup, 50.0);
    let body = fixture.by_label("Amount").expect("the Amount field");
    fixture.frame(vec![moved(body.center())]).settle();
    assert_eq!(fixture.cursor_icon(), CursorIcon::Text, "the text cursor over the body");
    fixture.drag_at(body.center(), vec2(30.0, 0.0)).settle();
    assert_eq!(value.get(), Some(50.0), "a drag on the body leaves the value");
    assert!(fixture.focused_stop().is_some(), "a drag on the body puts the field (the one stop) in edit");
    let caption = fixture.texts().iter().find(|text| text.text == "Amount").expect("the scrub caption").rect;
    fixture.drag_at(caption.center(), vec2(20.0, 0.0)).settle();
    assert_eq!(value.get(), Some(70.0), "a drag on the label scrubs a step a point");

    let (mut fixture, value) = field(OPACITY, 50.0);
    let body = fixture.by_label("Amount").expect("the Amount field");
    fixture.frame(vec![moved(body.center())]).settle();
    assert_eq!(fixture.cursor_icon(), CursorIcon::ResizeHorizontal, "the resize cursor over a plain field's body");
    fixture.drag_at(body.center(), vec2(30.0, 0.0)).settle();
    assert!(value.get().is_some_and(|value| value > 50.0), "a drag on a plain field's body scrubs: {:?}", value.get());
}

/// The centre of the scrubbing caption.
fn caption(fixture: &Fixture) -> egui::Pos2 {
    fixture.texts().iter().find(|text| text.text == "Amount").expect("the scrub caption").rect.center()
}

/// storytold/photocraft#27194: a drag on the label of a bar's field puts the field in edit with all of its text
/// selected, also where the drag gave it more digits, so the arrows step it and typing replaces it; Escape then keeps
/// the dragged value and leaves the field. Without the bar's keys (a panel, a popover) the drag takes no focus.
#[trial]
fn a_label_drag_leaves_a_bar_s_field_in_edit() {
    let setup = Setup { label_scrub_only: true, bar_keys: true, ..OPACITY };
    let (mut fixture, value) = field(setup, 95.0);
    let at = caption(&fixture);
    fixture.drag_at(at, vec2(20.0, 0.0)).settle();
    assert_eq!(value.get(), Some(100.0));
    assert!(fixture.focused_stop().is_some(), "the drag focuses the field");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(99.0), "Down steps it");

    fixture.drag_at(at, vec2(-9.0, 0.0)).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(90.0), "Escape keeps the dragged value");

    fixture.drag_at(at, vec2(30.0, 0.0)).settle();
    fixture.frame(vec![egui::Event::Text("42".into())]).settle();
    assert_eq!(value.get(), Some(42.0), "typing replaces the whole text");

    for outside in [OPACITY, Setup { bar_keys: false, ..setup }] {
        let (mut fixture, value) = field(outside, 50.0);
        let at = caption(&fixture);
        fixture.drag_at(at, vec2(20.0, 0.0)).settle();
        assert_eq!(value.get(), Some(70.0));
        assert!(fixture.focused_stop().is_none(), "a label outside an options bar takes no focus");
    }
}

/// storytold/photocraft#27194: wheel notches with the button held on the label add to the drag, and the travel after
/// them goes on from there, also from past the end of the range. Escape during the drag still puts the start back.
#[trial]
fn wheel_notches_add_to_a_label_drag() {
    let setup = Setup { label_scrub_only: true, bar_keys: true, ..OPACITY };
    let start_drag = |start: f64, by: f32| {
        let (mut fixture, value) = field(setup, start);
        let at = caption(&fixture);
        fixture.frame(vec![moved(at)]).frame(vec![press(at)]);
        fixture.frame(vec![moved(at + vec2(by / 2.0, 0.0))]).frame(vec![moved(at + vec2(by, 0.0))]);
        fixture.settle();
        (fixture, value, at + vec2(by, 0.0))
    };
    let (mut fixture, value, at) = start_drag(20.0, 10.0);
    assert_eq!(value.get(), Some(30.0));
    fixture.frame(vec![wheel_lines(1.0)]).frame(vec![wheel_lines(1.0)]).settle();
    assert_eq!(value.get(), Some(32.0), "two notches with the button held");
    fixture.frame(vec![moved(at + vec2(3.0, 0.0))]).settle();
    assert_eq!(value.get(), Some(35.0), "the drag goes on from there");
    fixture.frame(vec![release(at + vec2(3.0, 0.0))]).settle();
    assert_eq!(value.get(), Some(35.0), "and the release keeps it");

    let (mut fixture, value, at) = start_drag(95.0, 40.0);
    fixture.frame(vec![wheel_lines(-1.0)]).settle();
    fixture.frame(vec![release(at)]).settle();
    assert_eq!(value.get(), Some(99.0), "a notch down from the end the drag ran past");

    // The wheel gesture ends by itself while the button is still down; the drag's edit goes on past it.
    let (mut fixture, value, at) = start_drag(20.0, 10.0);
    fixture.frame(vec![wheel_lines(1.0)]).advance(1.0).idle(2);
    assert_eq!(value.get(), Some(31.0));
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(20.0), "Escape during the drag puts the start back");
    fixture.frame(vec![moved(at + vec2(5.0, 0.0))]).frame(vec![release(at + vec2(5.0, 0.0))]).settle();
    assert_eq!(value.get(), Some(20.0), "and the rest of that drag changes nothing");
}

/// A label drag of a bar's field started from `start` and moved `by` points, the button still down. Returns the
/// fixture, the value the field shows and where the pointer is.
fn drag_held(setup: Setup, start: f64, by: f32) -> (Fixture, Rc<Cell<Option<f64>>>, egui::Pos2) {
    let (mut fixture, value) = field(setup, start);
    let at = caption(&fixture);
    fixture.frame(vec![moved(at)]).frame(vec![press(at)]);
    fixture.frame(vec![moved(at + vec2(by / 2.0, 0.0))]).frame(vec![moved(at + vec2(by, 0.0))]);
    fixture.settle();
    (fixture, value, at + vec2(by, 0.0))
}

/// A wheel notch in the frame of the label press reaches the focused field before the drag starts. Its wheel run ends
/// with the drag's start: the run's end commits nothing of the drag, and Escape puts back the value the drag started
/// from.
#[trial]
fn a_notch_in_the_label_press_s_frame_is_no_part_of_the_drag_s_edit() {
    let setup = Setup { label_scrub_only: true, bar_keys: true, ..OPACITY };
    let (mut fixture, value) = field(setup, 20.0);
    let at = caption(&fixture);
    // The first drag focuses the field.
    fixture.drag_at(at, vec2(10.0, 0.0)).settle();
    fixture.advance(1.0).frame(vec![moved(at)]).frame(vec![wheel_lines(1.0), press(at)]);
    assert_eq!(value.get(), Some(31.0), "the notch");
    fixture.frame(vec![moved(at + vec2(5.0, 0.0))]).frame(vec![moved(at + vec2(10.0, 0.0))]);
    // Past the gap that ends a wheel gesture, with the button still down.
    fixture.advance(1.0).idle(2);
    assert_eq!(value.get(), Some(41.0), "the drag goes on from the notch");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(31.0), "Escape puts back the value the drag started from");
}

/// A wheel notch whose value the binding's check corrects goes on with the drag from the corrected value, the one the
/// field shows: the move after it does not count from the value the check replaced.
#[trial]
fn a_notch_the_check_corrects_continues_a_label_drag_from_the_corrected_value() {
    use craft_ui::contract::Validity;
    let value = Rc::new(Cell::new(Some(20.0)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Amount").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let mut current = shown.get();
            let binding = Bind::bound(&mut current).check(|value: &Option<f64>| match value {
                Some(value) => Validity::Fix(Some((value / 10.0).round() * 10.0)),
                None => Validity::Ok,
            });
            NumberField::new("Amount", binding)
                .step(1.0)
                .range(1.0..=100.0)
                .bar_steps()
                .scrub_by_label()
                .label_scrub_only()
                .keys(NumberKeys::Bar)
                .show(ui);
            shown.set(current);
        });
    });
    fixture.settle();
    let at = caption(&fixture);
    fixture.frame(vec![moved(at)]).frame(vec![press(at)]);
    fixture.frame(vec![moved(at + vec2(5.0, 0.0))]).frame(vec![moved(at + vec2(10.0, 0.0))]);
    fixture.settle();
    assert_eq!(value.get(), Some(30.0));
    fixture.frame(vec![wheel_lines(1.0)]).settle();
    assert_eq!(value.get(), Some(30.0), "the check puts the notch back to 30");
    fixture.frame(vec![moved(at + vec2(14.0, 0.0))]).settle();
    fixture.frame(vec![release(at + vec2(14.0, 0.0))]).settle();
    assert_eq!(value.get(), Some(30.0), "4 more points from 30, not from the 31 the check replaced");
}

/// The app replacing the value while the label is held ends the drag's gesture before its release. The release still
/// gives the text its restore point back, so an Escape after a later step puts back the replaced value.
#[trial]
fn a_label_drag_the_host_replaced_the_value_of_still_ends_clean() {
    let setup = Setup { label_scrub_only: true, bar_keys: true, ..OPACITY };
    let (mut fixture, value, at) = drag_held(setup, 20.0, 10.0);
    assert_eq!(value.get(), Some(30.0));
    value.set(Some(60.0));
    fixture.frame(vec![]).settle();
    fixture.frame(vec![release(at)]).settle();
    assert_eq!(value.get(), Some(60.0), "the host's value stays");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(61.0), "Up steps it");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(60.0), "Escape puts back the value the drag ended with");
}

/// The root turning label scrubs off while the label is held does not hide the label's release from the field: the
/// text gets its restore point back, so an Escape after a later step puts back the value the drag ended with.
#[trial]
fn a_label_drag_the_root_turned_off_still_ends_clean() {
    use craft_ui::runtime::env::ScrubDrags;
    let setup = Setup { label_scrub_only: true, bar_keys: true, ..OPACITY };
    let (mut fixture, value, at) = drag_held(setup, 20.0, 10.0);
    assert_eq!(value.get(), Some(30.0));
    fixture.root_value(ScrubDrags::Off).frame(vec![]).settle();
    fixture.frame(vec![release(at)]).settle();
    fixture.root_value(ScrubDrags::LabelOnly).frame(vec![]).settle();
    let kept = value.get();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value.get().map(|value| value - kept.unwrap_or_default()), Some(1.0), "Up steps it");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(value.get(), kept, "Escape puts back the value the drag ended with");
}
