//! The type bar's font style select keeps the wheel out once it has focus; the anti-aliasing select beside it still
//! steps on the wheel with focus.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::GESTURE_GAP;
use craft_text::ui::character::{CharacterChange, CharacterValues, ParagraphValues};
use craft_text::ui::type_bar::{TypeBar, TypeBarChange};
use craft_text::ui::type_options::TextAntiAlias;
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};

/// The changes the bar reported after a click on the control named `label` and a notch down and up over it.
fn wheel_after_click(label: &str) -> Vec<TypeBarChange> {
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    let character =
        CharacterValues { family: Some("Ubuntu".to_owned()), style: Some("Regular".to_owned()), size: Some(24.0), ..CharacterValues::default() };
    let paragraph = ParagraphValues::default();
    let families = vec!["Ubuntu".to_owned()];
    let styles: Vec<String> = ["Light Italic", "Regular", "Italic", "Bold"].map(str::to_owned).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let out = TypeBar::new(&character, &paragraph, &families, &styles).anti_alias(TextAntiAlias::Smooth).show(ui);
        sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()));
    });
    fixture.room(egui::vec2(1600.0, 400.0)).settle();
    let control = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control"));
    fixture.click(&control).settle();
    changes.borrow_mut().clear();
    fixture.frame(vec![moved(control.rect.center())]);
    for lines in [-1.0, 1.0] {
        fixture.frame(vec![wheel_lines(lines)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
    }
    changes.take()
}

#[trial]
fn the_wheel_over_the_clicked_style_select_leaves_the_style_alone() {
    let changes = wheel_after_click("Set font style");
    assert!(!changes.iter().any(|change| matches!(change, TypeBarChange::Character(CharacterChange::Style(_)))), "no style change: {changes:?}");
}

#[trial]
fn the_wheel_over_the_clicked_anti_aliasing_select_still_steps_it() {
    let changes = wheel_after_click("Anti-aliasing method");
    assert!(changes.iter().any(|change| matches!(change, TypeBarChange::AntiAlias(_))), "the method steps: {changes:?}");
}
