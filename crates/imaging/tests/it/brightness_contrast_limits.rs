//! `BrightnessContrastEditor` limits: Brightness −100..100 with Use Legacy, held when Use Legacy turns on, and typed
//! text that is not a number commits as 0.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::adjust::{BrightnessContrast, BrightnessContrastEditor};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers};

/// An editor over `start`, and the value it holds.
fn editor(start: BrightnessContrast) -> (Fixture, Rc<RefCell<BrightnessContrast>>) {
    let value = Rc::new(RefCell::new(start));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        BrightnessContrastEditor::new("Brightness/Contrast", Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.settle();
    (fixture, value)
}

fn field(fixture: &Fixture, label: &str) -> Target {
    let found = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label));
    found.unwrap_or_else(|| panic!("the {label} field"))
}

/// Replaces the text of the field named `label` with `text` and leaves it with Tab.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let target = field(fixture, label);
    fixture.click(&target).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}

#[trial]
fn with_use_legacy_a_typed_brightness_past_100_is_held_at_the_limit() {
    let (mut fixture, value) = editor(BrightnessContrast::new(0.0, 0.0, true));
    type_into(&mut fixture, "Brightness", "999");
    assert_eq!(value.borrow().brightness, 100.0);
    type_into(&mut fixture, "Brightness", "-999");
    assert_eq!(value.borrow().brightness, -100.0);
}

#[trial]
fn without_use_legacy_the_wider_brightness_and_narrower_contrast_stay() {
    let (mut fixture, value) = editor(BrightnessContrast::default());
    type_into(&mut fixture, "Brightness", "999");
    type_into(&mut fixture, "Contrast", "-999");
    assert_eq!((value.borrow().brightness, value.borrow().contrast), (150.0, -50.0));
}

#[trial]
fn turning_use_legacy_on_holds_a_brightness_past_100_in_the_legacy_range() {
    let (mut fixture, value) = editor(BrightnessContrast::new(130.0, 0.0, false));
    let legacy = fixture.by_label("Use Legacy").expect("the Use Legacy check box");
    fixture.click(&legacy).settle();
    let now = *value.borrow();
    assert!(now.legacy, "Use Legacy turned on");
    assert!(now.brightness.abs() <= 100.0, "Brightness {} is inside −100..100", now.brightness);
}

#[trial]
fn text_that_is_not_a_number_commits_as_zero() {
    let (mut fixture, value) = editor(BrightnessContrast::new(40.0, 20.0, false));
    type_into(&mut fixture, "Brightness", "abc");
    type_into(&mut fixture, "Contrast", "abc");
    assert_eq!((value.borrow().brightness, value.borrow().contrast), (0.0, 0.0));
}
