//! A Mixed text field shows no text, whatever its codec: typing starts from empty text and the codec parses what is
//! typed. Empty text leaves the value Mixed without an event, or cancels the edit when typed text had already applied.

use craft_behavior::Mixed;
use craft_theme::Rgba;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::HexField;
use egui::{Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Rig = (Fixture, Rc<RefCell<Mixed<Rgba>>>, Rc<Cell<usize>>);

fn rig() -> Rig {
    let value = Rc::new(RefCell::new(Mixed::<Rgba>::Mixed));
    let events = Rc::new(Cell::new(0));
    let (shown, seen) = (value.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = HexField::hex("Colour", Bind::bound_mixed(&mut *shown.borrow_mut())).show(ui);
        if !out.events.is_empty() {
            seen.set(seen.get() + 1);
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    (fixture, value, events)
}

/// Enter on text that was emptied sends no event and the value stays Mixed.
#[trial]
fn enter_on_empty_text_leaves_a_mixed_field_mixed() {
    let (mut fixture, value, events) = rig();
    fixture.type_text("f");
    fixture.key(Key::Backspace, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    assert_eq!(*value.borrow(), Mixed::Mixed, "empty text is not a colour");
    assert_eq!(events.get(), 0, "no event for empty text");
}

/// Emptying a whole colour typed over a mixed value, which applied as it was typed, makes the value Mixed again, and
/// typing then goes on from the empty text. A `#` with no digits left after it is empty too.
#[trial]
fn emptying_a_live_draft_makes_a_mixed_field_mixed_again() {
    let (mut fixture, value, _) = rig();
    let typed = Rgba([0x33, 0x66, 0x99, 0xff]);
    fixture.type_text("336699").settle();
    assert_eq!(*value.borrow(), Mixed::Same(typed), "a whole colour applies as typed");
    fixture.key(Key::A, Modifiers::COMMAND).settle();
    fixture.key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Mixed::Mixed, "the emptied field puts the mixed value back");
    fixture.type_text("#336699").settle();
    assert_eq!(*value.borrow(), Mixed::Same(typed), "typing goes on");
    for _ in 0.."336699".len() {
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
    }
    assert_eq!(*value.borrow(), Mixed::Mixed, "the # alone is no colour left over");
}

/// A mixed number field that asks for it reads "Mixed" where it otherwise shows the dash.
#[trial]
fn a_mixed_number_field_can_read_mixed() {
    use craft_ui::text::NumberField;
    let mut fixture = Fixture::new(|ui| {
        NumberField::new("Size", Bind::given(Mixed::<Option<f64>>::Mixed)).mixed_word(true).show(ui);
    });
    fixture.settle();
    assert!(
        fixture.texts().iter().any(|run| run.text == "Mixed"),
        "reads Mixed: {:?}",
        fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    );
}

/// The word a mixed number field paints reaches assistive technology as its placeholder, not as its value.
#[trial]
fn a_mixed_number_field_exposes_mixed_as_its_placeholder() {
    use craft_ui::text::NumberField;
    let mut fixture = Fixture::new(|ui| {
        NumberField::new("Size", Bind::given(Mixed::<Option<f64>>::Mixed)).mixed_word(true).show(ui);
        NumberField::new("Leading", Bind::given(Mixed::Same(Some(12.0)))).mixed_word(true).show(ui);
        NumberField::new("Width", Bind::given(Mixed::<Option<f64>>::Mixed)).show(ui);
    });
    fixture.settle();
    let mixed = fixture.by_label("Size").expect("the mixed field");
    assert_eq!(fixture.tree().placeholder_of(mixed.node), Some("Mixed"), "the mixed field's placeholder");
    assert_ne!(fixture.tree().value_of(mixed.node), Some("Mixed"), "Mixed is not the value");
    let held = fixture.by_label("Leading").expect("the field with a value");
    assert_eq!(fixture.tree().placeholder_of(held.node), None, "a field with a value has no Mixed placeholder");
    let dashed = fixture.by_label("Width").expect("the mixed field without the word");
    assert_ne!(fixture.tree().placeholder_of(dashed.node), Some("Mixed"), "a field that paints the dash doesn't claim Mixed");
}

/// The word takes the room of the unit: a mixed field that reads "Mixed" shows no unit after it.
#[trial]
fn a_mixed_number_field_that_reads_mixed_shows_no_unit() {
    use craft_ui::text::NumberField;
    let mut fixture = Fixture::new(|ui| {
        NumberField::new("Size", Bind::given(Mixed::<Option<f64>>::Mixed)).unit("pt").mixed_word(true).show(ui);
    });
    fixture.settle();
    assert!(!fixture.texts().iter().any(|run| run.text == "pt"), "no unit beside Mixed");
}
