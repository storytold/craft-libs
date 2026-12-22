//! Selective Color's Cyan, Magenta, Yellow and Black rows show a shift with its sign and keep the percent unit
//! ("+24%", "-53%", "0%"), as the reference application does (storytold/photocraft#26553), and the text a row shows
//! commits the value it shows. Other percent rows keep their format.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::adjust::{AdjustContext, AdjustField, AdjustSliders, AdjustWords, SelectiveColor, SelectiveColorEditor, SelectiveMethod};
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};

fn control(fixture: &Fixture, role: Role, name: &str) -> Target {
    fixture.by_role(role).into_iter().find(|part| fixture.tree().name_of(part.node) == Some(name)).unwrap_or_else(|| panic!("the {name} {role:?}"))
}

fn shown(fixture: &Fixture, name: &str) -> Option<String> {
    let field = control(fixture, Role::SPIN_BUTTON, name);
    fixture.tree().value_of(field.node).map(str::to_owned)
}

/// The editor over Reds = Cyan 24, Magenta -53, Yellow 0, Black 100.
fn selective() -> (Fixture, Rc<RefCell<SelectiveColor>>) {
    let mut ranges = [[0.0; 4]; 9];
    ranges[0] = [24.0, -53.0, 0.0, 100.0];
    let value = Rc::new(RefCell::new(SelectiveColor::new(ranges, SelectiveMethod::Relative)));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        SelectiveColorEditor::new("Selective Color", Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.room(vec2(480.0, 400.0)).settle();
    (fixture, value)
}

fn retype(fixture: &mut Fixture, name: &str, text: &str) {
    let field = control(fixture, Role::SPIN_BUTTON, name);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}

#[trial]
fn selective_color_rows_show_the_sign_and_keep_the_percent_unit() {
    let (fixture, _) = selective();
    // The number is written with its sign and the unit follows it, in the accessible value and in what the field draws
    // (the number and the unit are separate runs).
    for (name, number) in [("Cyan", "+24"), ("Magenta", "-53"), ("Yellow", "0"), ("Black", "+100")] {
        let value = shown(&fixture, name).unwrap_or_else(|| panic!("{name}'s value"));
        assert!(value.starts_with(number) && value.ends_with('%'), "{name}: {value}");
        let field = control(&fixture, Role::SPIN_BUTTON, name);
        let drawn = |text: &str| fixture.texts().iter().any(|run| field.rect.contains(run.rect.center()) && run.text == text);
        assert!(drawn(number) && drawn("%"), "{name}: the field draws {number} and its unit");
    }
}

#[trial]
fn the_text_a_selective_color_row_shows_commits_the_value_it_shows() {
    let (mut fixture, value) = selective();
    // Typed back as shown: the sign is the number's, not an addition to the value the edit started from.
    retype(&mut fixture, "Cyan", "+24%");
    retype(&mut fixture, "Black", "+100%");
    assert_eq!(value.borrow().ranges[0], [24.0, -53.0, 0.0, 100.0], "the shown text keeps the value");
    retype(&mut fixture, "Yellow", "+7%");
    assert_eq!(value.borrow().ranges[0][2], 7.0, "a signed number sets the value");
    // Out of range clamps, and the clamped value shows its sign.
    retype(&mut fixture, "Magenta", "999");
    assert_eq!(value.borrow().ranges[0][1], 100.0);
    let clamped = shown(&fixture, "Magenta").expect("Magenta's value");
    assert!(clamped.starts_with("+100") && clamped.ends_with('%'), "{clamped}");
}

#[trial]
fn other_percent_rows_keep_their_unsigned_format() {
    let value = Rc::new(RefCell::new(vec![21.0, -13.0]));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let words = Env::of(ui).words::<AdjustWords>();
        let fields = AdjustField::vibrance(&words);
        AdjustSliders::new("Vibrance adjustment", &fields, Bind::bound(&mut *held.borrow_mut())).context(AdjustContext::dialog(true)).show(ui);
    });
    fixture.room(vec2(420.0, 250.0)).settle();
    let vibrance = shown(&fixture, "Vibrance").expect("Vibrance's value");
    assert!(vibrance.contains('%') && !vibrance.starts_with('+'), "Vibrance in the dialog keeps its format: {vibrance}");
}
