//! A number field that scrubs, pressed as a hand presses it: the button stays down for a few passes before it goes up.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{FieldLook, NumberField};
use egui::{Key, Modifiers, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A field showing `start` with a percent unit, in the inline look, typed plainly or with its unit.
fn scale(start: f64, plain: bool) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(Some(start)));
    let held = Rc::clone(&value);
    let fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Scale", Bind::bound(&mut now)).range(0.0..=10_000.0).step(0.1).unit("%").plain_edit(plain).look(FieldLook::Inline).show(ui);
        held.set(now);
    });
    (fixture, value)
}

/// The press gives the text the focus while the button is down, and its release is the click that selects the value:
/// "50" typed next is 50, not the old number with "50" after it ("100.050").
#[trial]
fn a_number_typed_after_a_held_press_replaces_the_value() {
    for plain in [false, true] {
        let (mut fixture, value) = scale(100.0, plain);
        fixture.settle();
        let field = fixture.by_label("Scale").expect("the field");
        fixture.press(&field);
        for _ in 0..5 {
            fixture.frame(Vec::new());
        }
        fixture.release(&field).settle();
        fixture.type_text("50");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(50.0), "plain_edit {plain}: \"50\" typed after a held press is the value");
    }
}

/// A press that travels is a scrub, as before: it moves the value and leaves no edit behind for typed text to land in.
#[trial]
fn a_held_press_that_travels_still_scrubs() {
    let (mut fixture, value) = scale(100.0, true);
    fixture.settle();
    let field = fixture.by_label("Scale").expect("the field");
    fixture.drag(&field, vec2(40.0, 0.0)).settle();
    let scrubbed = value.get().expect("a value");
    assert!(scrubbed > 100.0, "a drag to the right raises the value: {scrubbed}");
    fixture.type_text("50");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(scrubbed), "text typed after a scrub is no edit of the field");
}
