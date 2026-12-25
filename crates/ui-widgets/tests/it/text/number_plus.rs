//! `NumberField::explicit_plus`: a positive value shows its sign, zero shows none, and the shown text reads back as
//! itself.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::form::SliderField;
use craft_ui::runtime::env::{LengthUnits, UnitKind};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{FieldLook, NumberField};
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

fn angle(start: f64) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(Some(start)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Angle", Bind::bound(&mut now)).range(-45.0..=45.0).step(0.01).fixed_decimals(2).explicit_plus().show(ui);
        held.set(now);
    });
    fixture.settle();
    (fixture, value)
}

#[trial]
fn an_explicit_plus_field_writes_a_positive_angle_with_its_sign() {
    for (value, shown) in [(2.5, "+2.50"), (-3.25, "-3.25"), (0.0, "0.00")] {
        let (fixture, _) = angle(value);
        assert!(fixture.texts().iter().any(|painted| painted.text == shown), "{value} shows as {shown}: {:?}", fixture.texts());
    }
}

#[trial]
fn committing_an_explicit_plus_fields_text_unchanged_keeps_its_value() {
    let (mut fixture, value) = angle(2.5);
    let field = fixture.by_label("Angle").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(2.5), "\"+2.50\" reads back as 2.5, not 2.5 added to the start");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("+1.25");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(1.25), "a typed leading plus is the sign");
}

/// The field's own text, "+7", is a plain number: it applies as it is typed, not on commit, as "-7" does.
#[trial]
fn an_explicit_plus_fields_own_text_applies_as_it_is_typed() {
    let (mut fixture, value) = angle(2.5);
    let field = fixture.by_label("Angle").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("+7").settle();
    assert_eq!(value.get(), Some(7.0), "the typed value applies before Enter");
}

/// A slider field forwards the sign rule to its number field, so the two children show the value alike.
#[trial]
fn a_slider_field_writes_its_value_with_the_sign_it_is_given() {
    let value = Rc::new(Cell::new(2.5f64));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        SliderField::new("Angle", Bind::bound(&mut now), -45.0..=45.0).step(0.01).typed_decimals(2).explicit_plus().show(ui);
        held.set(now);
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|painted| painted.text == "+2.5"), "the number shows its sign: {:?}", fixture.texts());
}

#[trial]
fn a_length_slider_field_uses_its_sign_without_adding_the_starting_length() {
    let value = Rc::new(Cell::new(144.0));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        SliderField::new("Depth", Bind::bound(&mut now), 0.0..=720.0)
            .lengths(LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0))
            .step(18.0)
            .explicit_plus()
            .show(ui);
        held.set(now);
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|text| text.text == "+2"), "the positive length shows its sign in inches");
    let field = fixture.by_label("Depth").expect("the length field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("+1.25");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), 90.0, "the typed length is 1.25 inches, not 2 + 1.25 inches");
}

/// A field typed as a plain number (`plain_edit`) starts its edit from the number alone, and still reads a unit the
/// user types after it: "-3 dB" in a decibel field is -3, as it is in a field that writes its unit into the edit.
#[trial]
fn a_plainly_typed_field_reads_a_unit_typed_by_hand() {
    for (unit, typed, want) in [("dB", "-4", -4.0), ("dB", "-3 dB", -3.0), ("dB", "-3dB", -3.0), ("%", "50 %", 50.0)] {
        let value = Rc::new(Cell::new(Some(-6.0)));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            // the look that writes the unit inside the field, where the edit would start with it
            NumberField::new("Level", Bind::bound(&mut now))
                .range(-96.0..=100.0)
                .step(0.1)
                .unit(unit)
                .plain_edit(true)
                .look(FieldLook::Inline)
                .show(ui);
            held.set(now);
        });
        fixture.settle();
        let field = fixture.by_label("Level").expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(want), "\"{typed}\" typed into a field of {unit}");
    }
}

/// A plainly typed field shows its unit at rest and starts an edit from the number alone: "+2" typed at the end of a
/// shown "-6.0 dB" is a sum.
#[trial]
fn a_plainly_typed_fields_edit_starts_from_the_bare_number() {
    let value = Rc::new(Cell::new(Some(-6.0)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Level", Bind::bound(&mut now)).range(-96.0..=24.0).step(0.1).unit("dB").plain_edit(true).look(FieldLook::Inline).show(ui);
        held.set(now);
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text.ends_with("dB")), "the resting number shows its unit");
    let field = fixture.by_label("Level").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::End, Modifiers::NONE).type_text("+2").settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(-4.0), "the shown -6 with +2 typed after it");
}

/// A step in a plainly typed field that applies on commit puts the number alone in the draft, as the edit started:
/// "+2" typed after the stepped "-5" reads as a sum, not as text after a unit.
#[trial]
fn a_plainly_typed_fields_stepped_draft_is_the_bare_number() {
    let value = Rc::new(Cell::new(Some(-6.0)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Level", Bind::bound(&mut now))
            .range(-96.0..=24.0)
            .step(1.0)
            .unit("dB")
            .plain_edit(true)
            .applies_on_commit()
            .look(FieldLook::Inline)
            .show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Level").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::End, Modifiers::NONE).type_text("+2").settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(-3.0), "the stepped -5 with +2 typed after it");
}
