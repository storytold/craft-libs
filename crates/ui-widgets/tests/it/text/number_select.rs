//! A number field's `select_on_focus`: a click on the value selects its whole text, so typing replaces it.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::form::SliderField;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// A field that writes every decimal ("0.00"): a click on it and "0.5" typed give 0.5, not "0.000.5".
#[trial]
fn a_click_on_a_select_on_focus_number_field_selects_its_value() {
    let value = Rc::new(Cell::new(Some(0.0)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Amount", Bind::bound(&mut now)).range(-1.0..=1.0).step(0.01).fixed_decimals(2).select_on_focus().show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Amount").expect("the field");
    fixture.click(&field).settle();
    fixture.type_text("0.5");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(0.5), "the typed value replaced the shown one");
}

/// A slider field passes the option to its number field.
#[trial]
fn a_click_on_a_select_on_focus_slider_fields_value_selects_it() {
    let value = Rc::new(Cell::new(20.0));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        SliderField::new("Size", Bind::bound(&mut now), 0.0..=100.0).step(1.0).select_on_focus().show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.type_text("36");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), 36.0, "the typed value replaced the shown one");
}

/// A root that reserves scrubs for labels leaves a first body drag to the number's text editor.
#[trial]
fn a_first_body_drag_selects_characters_when_body_scrubbing_is_off() {
    use craft_ui::runtime::env::ScrubDrags;
    use egui::{Id, Pos2};

    for policy in [ScrubDrags::LabelOnly, ScrubDrags::Off] {
        for already_focused in [false, true] {
            for reverse in [false, true] {
                let value = Rc::new(Cell::new(Some(12345.0)));
                let held = Rc::clone(&value);
                let id = Rc::new(Cell::new(Id::NULL));
                let shown_id = Rc::clone(&id);
                let mut fixture = Fixture::new(move |ui| {
                    let mut now = held.get();
                    let out = NumberField::new("Amount", Bind::bound(&mut now)).fixed_decimals(1).show(ui);
                    shown_id.set(out.response.id);
                    held.set(now);
                });
                fixture.root_value(policy).settle();
                let field = fixture.by_label("Amount").expect("the number field");
                if already_focused {
                    fixture.click(&field).settle();
                }
                let before = fixture.tree().value(id.get()).expect("the shown number").to_owned();
                let run = fixture.texts().iter().find(|run| run.text == before).expect("the painted number").rect;
                let left = Pos2::new(run.left() + run.width() * 0.2, run.center().y);
                let right = Pos2::new(run.left() + run.width() * 0.65, run.center().y);
                let (from, to) = if reverse { (right, left) } else { (left, right) };
                fixture.drag_at(from, to - from).settle();
                let (anchor, focus) = fixture.tree().text_selection(id.get()).expect("the drag leaves a text selection");
                let start = anchor.1.min(focus.1);
                let end = anchor.1.max(focus.1);
                assert!(
                    start < end && end - start < before.chars().count(),
                    "the drag selects part of the number, focused={already_focused}, reverse={reverse}"
                );
                let expected: String = before.chars().take(start).chain("7".chars()).chain(before.chars().skip(end)).collect();
                fixture.type_text("7").key(Key::Enter, Modifiers::NONE).settle();
                assert_eq!(value.get(), Some(expected.parse::<f64>().unwrap()), "typing replaces only the dragged characters");
            }
        }
    }
}

/// A plainly typed field (`plain_edit`) rests on "12345.0 mm" and is edited as "12345.0". Left to right, where a body
/// drag selects text, the number starts at the same place in both, so the characters dragged over at rest are the ones
/// replaced.
#[trial]
fn a_first_body_drag_on_a_plainly_typed_field_selects_the_characters_under_it() {
    use craft_ui::runtime::env::ScrubDrags;
    use craft_ui::text::FieldLook;
    use egui::{Id, Pos2};

    let value = Rc::new(Cell::new(Some(12345.0)));
    let held = Rc::clone(&value);
    let id = Rc::new(Cell::new(Id::NULL));
    let shown_id = Rc::clone(&id);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Amount", Bind::bound(&mut now)).fixed_decimals(1).unit("mm").plain_edit(true).look(FieldLook::Inline).show(ui);
        shown_id.set(out.response.id);
        held.set(now);
    });
    fixture.root_value(ScrubDrags::Off).settle();
    let resting = fixture.tree().value(id.get()).expect("the shown number").to_owned();
    let run = fixture.texts().iter().find(|run| run.text == resting).expect("the painted number").rect;
    // From the left edge of the text to about the middle of the number.
    let from = Pos2::new(run.left() + 1.0, run.center().y);
    let to = Pos2::new(run.left() + run.width() * 0.3, run.center().y);
    fixture.drag_at(from, to - from).settle();
    let (anchor, focus) = fixture.tree().text_selection(id.get()).expect("the drag leaves a text selection");
    let (start, end) = (anchor.1.min(focus.1), anchor.1.max(focus.1));
    let number = resting.trim_end_matches(" mm");
    assert_eq!(start, 0, "the drag started before the first digit of {resting:?}");
    assert!(end > 0 && end < number.chars().count(), "the drag selects part of {number:?}: {end}");
    let expected: String = "7".chars().chain(number.chars().skip(end)).collect();
    fixture.type_text("7").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(expected.parse::<f64>().unwrap()), "typing replaces only the dragged characters");
}
