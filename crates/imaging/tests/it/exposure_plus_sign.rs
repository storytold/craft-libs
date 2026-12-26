//! The Exposure dialog writes a value of 1 and above with its `+` in all three fields, as the reference application
//! does: "+1", "+1.23", "+20". A value under 1 keeps today's text ("0.5", "0", "-1"), the Properties panel keeps
//! today's text, and the stored values are the same as without the sign (photocraft#14639).

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::adjust::{AdjustContext, AdjustField, AdjustSliders, AdjustWords};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};

/// The Exposure table over `start` (exposure, offset, gamma), in a dialog or the Properties panel.
fn exposure(start: [f64; 3], context: AdjustContext) -> (Fixture, Rc<RefCell<Vec<f64>>>) {
    let fields = AdjustField::exposure(&AdjustWords::default());
    let value = Rc::new(RefCell::new(start.to_vec()));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.borrow_mut();
        AdjustSliders::new("Exposure table", &fields, Bind::bound(&mut *now)).context(context).show(ui);
    });
    fixture.room(vec2(420.0, 320.0));
    fixture.settle();
    (fixture, value)
}

fn shows(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text.replace(',', ".") == text)
}

fn assert_shows(fixture: &Fixture, texts: &[&str], why: &str) {
    for text in texts {
        assert!(shows(fixture, text), "{why}: expected {text} in {:?}", fixture.texts());
    }
}

/// The decimal separator the fields write in this locale, read from a field showing 0.5.
fn separator(fixture: &Fixture) -> char {
    if fixture.texts().iter().any(|painted| painted.text == "0,5") { ',' } else { '.' }
}

/// Types `text` into the field labelled `label` and commits it with Enter.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).expect("the number field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn gamma_correction_opens_as_plus_one() {
    let (fixture, _) = exposure([0.0, 0.0, 1.0], AdjustContext::dialog(true));
    assert_shows(&fixture, &["+1"], "the default Gamma Correction");
    assert!(!shows(&fixture, "+0") && !shows(&fixture, "+0.0000"), "0 carries no sign: {:?}", fixture.texts());
}

#[trial]
fn values_of_one_and_above_carry_a_plus_and_smaller_ones_do_not() {
    let (fixture, _) = exposure([1.23, 0.5, 9.99], AdjustContext::dialog(true));
    assert_shows(&fixture, &["+1.23", "0.5", "+9.99"], "Exposure 1.23, Offset 0.5, Gamma 9.99");
    let (fixture, _) = exposure([20.0, -0.5, 0.5], AdjustContext::dialog(true));
    assert_shows(&fixture, &["+20", "-0.5", "0.5"], "Exposure 20, Offset -0.5, Gamma 0.5");
    let (fixture, _) = exposure([0.12, 0.25, 1.0], AdjustContext::dialog(true));
    assert_shows(&fixture, &["0.12", "0.25", "+1"], "Exposure 0.12, Offset 0.25, Gamma 1");
    let (fixture, _) = exposure([-1.0, 0.0, 1.0], AdjustContext::dialog(true));
    assert_shows(&fixture, &["-1", "0"], "Exposure -1, Offset 0");
}

#[trial]
fn typed_values_store_as_without_the_sign() {
    let (mut fixture, value) = exposure([0.0, 0.5, 1.0], AdjustContext::dialog(true));
    let sep = separator(&fixture);
    type_into(&mut fixture, "Exposure", &format!("1{sep}23456"));
    assert_eq!(value.borrow()[0], 1.23, "the typed value rounds to the row's step");
    assert_shows(&fixture, &["+1.23"], "the typed Exposure");
    type_into(&mut fixture, "Exposure", "+2");
    assert_eq!(value.borrow()[0], 2.0, "a typed plus is the sign, not an addition to the value");
    type_into(&mut fixture, "Exposure", "+30");
    assert_eq!(value.borrow()[0], 20.0, "a typed value is clamped to the range as before");
    type_into(&mut fixture, "Gamma Correction", &format!("2{sep}5"));
    assert_eq!(value.borrow()[2], 2.5, "a value typed without the sign");
    let field = fixture.by_label("Gamma Correction").expect("the gamma field");
    fixture.click(&field).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.borrow()[2], 2.5, "committing the shown \"+2.5\" unchanged keeps the value");
}

#[trial]
fn the_properties_panel_keeps_its_unsigned_text() {
    let (fixture, _) = exposure([1.23, 0.0, 1.0], AdjustContext::properties(true));
    assert_shows(&fixture, &["1.23", "1"], "the Properties panel");
    assert!(!shows(&fixture, "+1.23") && !shows(&fixture, "+1"), "no sign in the panel: {:?}", fixture.texts());
}
