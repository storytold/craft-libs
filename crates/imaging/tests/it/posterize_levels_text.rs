//! Posterize's Levels row as its dialog shows it (`AdjustField::posterize_dialog`): letters are refused as typed, text
//! the field cannot read shows invalid and commits as the lowest level, and numbers are held in 2..255 and rounded as
//! before. The plain row (`AdjustField::posterize`, as Properties shows it) keeps the value over such text.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{AdjustContext, AdjustField, AdjustSliders, AdjustWords};
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::env::Env;
use craft_ui::testing::pointer::wheel_lines;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Event, Key, Modifiers, vec2};

/// A host whose numbers read as the region `tag` writes them, so no trial depends on the machine's own region.
fn host(tag: &str) -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(tag));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// A Posterize table over `start` levels, its dialog row when `dialog`, else the plain row in Properties, and the
/// value it holds. Its decimal mark is the dot, whatever the machine's region.
fn posterize(dialog: bool, start: f64) -> (Fixture, Rc<RefCell<Vec<f64>>>) {
    let value = Rc::new(RefCell::new(vec![start]));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let words = Env::of(ui).words::<AdjustWords>();
        let (fields, context) = if dialog {
            (AdjustField::posterize_dialog(&words), AdjustContext::dialog(true))
        } else {
            (AdjustField::posterize(&words), AdjustContext::properties(true))
        };
        AdjustSliders::new("Posterize", &fields, Bind::bound(&mut *held.borrow_mut())).context(context).show(ui);
    });
    fixture.host(host("en-US")).room(vec2(420.0, 200.0)).settle();
    (fixture, value)
}

/// Whether the Levels field is marked invalid for assistive technology, as its invalid frame shows it.
fn reads_invalid(fixture: &Fixture) -> bool {
    let field = levels(fixture).node.raw();
    let tree = fixture.tree();
    tree.update().nodes.iter().any(|(id, node)| id.0 == field && node.invalid().is_some())
}

/// The same fixture in a locale whose decimal mark is the comma.
fn decimal_comma(fixture: &mut Fixture) {
    fixture.host(host("de-DE")).settle();
}

fn levels(fixture: &Fixture) -> Target {
    fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|part| fixture.tree().name_of(part.node) == Some("Levels")).expect("the Levels field")
}

/// Selects the Levels text and types `text` over it, leaving the entry open.
fn type_over(fixture: &mut Fixture, text: &str) {
    let field = levels(fixture);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
}

/// Types `text` over the Levels text and ends the entry with `key` (Tab or Enter).
fn enter(fixture: &mut Fixture, text: &str, key: Key) {
    type_over(fixture, text);
    fixture.key(key, Modifiers::NONE).settle();
}

#[trial]
fn letters_typed_into_the_dialog_levels_field_are_not_inserted() {
    let (mut fixture, value) = posterize(true, 4.0);
    type_over(&mut fixture, "a7");
    let shown = fixture.tree().value_of(levels(&fixture).node).map(str::to_owned);
    assert!(shown.as_deref().is_some_and(|text| !text.contains('a')), "the typed letter stays out of the draft: {shown:?}");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value.borrow()[0], 7.0, "the digit typed after the letter is the value");
}

#[trial]
fn a_lone_minus_shows_invalid_and_commits_as_the_lowest_level_from_any_value() {
    for key in [Key::Tab, Key::Enter] {
        let (mut fixture, value) = posterize(true, 9.0);
        type_over(&mut fixture, "7");
        assert!(!reads_invalid(&fixture), "a number reads valid while typed");
        type_over(&mut fixture, "-");
        assert!(reads_invalid(&fixture), "the open draft \"-\" shows the field invalid ({key:?})");
        fixture.key(key, Modifiers::NONE).settle();
        let now = value.borrow()[0];
        enter(&mut fixture, "1", Key::Tab);
        let lowest = value.borrow()[0];
        assert!(now < 9.0 && now == lowest, "{key:?} over \"-\" commits the lowest level ({lowest}), not the 9 held before: {now}");
    }
}

/// The wheel edit ends when the lowest level is written under it, and must not bring back the level from before.
#[trial]
fn a_wheel_line_in_the_frame_of_enter_keeps_the_lowest_level() {
    let (mut fixture, value) = posterize(true, 9.0);
    type_over(&mut fixture, "-");
    let enter = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    fixture.frame(vec![enter, wheel_lines(1.0)]).settle();
    assert_eq!(value.borrow()[0], 2.0);
}

#[trial]
fn a_decimal_with_the_other_mark_commits_as_the_lowest_level_where_the_mark_is_a_comma() {
    let (mut fixture, value) = posterize(true, 9.0);
    decimal_comma(&mut fixture);
    type_over(&mut fixture, "4.6");
    assert!(reads_invalid(&fixture), "\"4.6\" under a decimal comma shows the field invalid while typed");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let now = value.borrow()[0];
    enter(&mut fixture, "1", Key::Tab);
    let lowest = value.borrow()[0];
    assert!(now < 4.0 && now == lowest, "\"4.6\" commits the lowest level ({lowest}), not the 4 in front of the dot or the 9 held before: {now}");

    // The locale's own mark still reads a decimal, rounded half up.
    enter(&mut fixture, "4,5", Key::Tab);
    assert!(value.borrow()[0] > 4.0, "\"4,5\" rounds up: {}", value.borrow()[0]);
}

#[trial]
fn numbers_in_the_dialog_levels_field_are_held_in_range_and_rounded() {
    let (mut fixture, value) = posterize(true, 9.0);
    let mut seen = Vec::new();
    for text in ["1", "0", "-5", "300", "4.4", "4.5"] {
        enter(&mut fixture, text, Key::Tab);
        seen.push(value.borrow()[0]);
    }
    let range = AdjustField::posterize_dialog(&AdjustWords::default()).remove(0).range;
    assert!(seen[..3].iter().all(|x| x == range.start()), "1, 0 and -5 hold at the row's lowest level: {seen:?}");
    assert!(seen[3] == *range.end() && range.end() > range.start(), "300 holds at the row's highest level: {seen:?}");
    assert!(seen[4] < 4.4 && seen[5] > 4.5, "4.4 rounds down and 4.5 up: {seen:?}");
    assert!(seen.iter().all(|x| range.contains(x) && x.fract() == 0.0), "every committed level is a whole number in range: {seen:?}");

    // Cleared text is not unreadable text: the value stays.
    let before = value.borrow()[0];
    let field = levels(&fixture);
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value.borrow()[0], before, "an emptied field keeps its value");
}

#[trial]
fn the_value_for_unreadable_text_stays_inside_an_end_that_rounding_would_pass() {
    // The range's own step, 0.01, rounds its highest value, 0.125, up to 0.13.
    let row = [AdjustField::new("levels", "Levels", 0.0..=0.125, 0.0).invalid_as(1.0)];
    let end = *row[0].range.end();
    let value = Rc::new(RefCell::new(vec![0.0]));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        AdjustSliders::new("Narrow", &row, Bind::bound(&mut *held.borrow_mut())).context(AdjustContext::dialog(true)).show(ui);
    });
    fixture.host(host("en-US")).room(vec2(420.0, 200.0)).settle();

    enter(&mut fixture, "-", Key::Tab);
    let now = value.borrow()[0];
    assert!(now > 0.0 && now <= end, "the value for unreadable text is committed within the range: {now}");
}

#[trial]
fn the_plain_levels_row_keeps_its_value_over_text_it_cannot_read() {
    let (mut fixture, value) = posterize(false, 9.0);
    enter(&mut fixture, "-", Key::Tab);
    assert_eq!(value.borrow()[0], 9.0, "without the dialog's rule a lone minus keeps the value");
}
