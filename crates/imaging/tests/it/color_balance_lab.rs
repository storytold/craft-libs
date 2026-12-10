//! Lab Color Balance's mode-specific controls and editing through the public editor.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::adjust::{ColorBalance, ColorBalanceEditor};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

#[trial]
fn lab_color_balance_edits_the_shown_tone_without_touching_the_hidden_fields() {
    let start = ColorBalance::new([8.0, 10.0, 12.0], [14.0, 16.0, 18.0], [20.0, 22.0, 24.0], true);
    let value = Rc::new(RefCell::new(start));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        ColorBalanceEditor::new("Color Balance", Bind::bound(&mut *held.borrow_mut())).lab(true).show(ui);
    });
    fixture.settle();

    let fields = fixture.by_role(Role::SPIN_BUTTON);
    assert_eq!(fields.len(), 2);
    for (control, label) in fields.iter().zip(["a", "b"]) {
        assert_eq!(name(fixture.tree(), control.node), Some(label));
    }
    assert!(fixture.by_label("Preserve Luminosity").is_none());

    let highlights = fixture.by_label("Highlights").expect("the Highlights tone");
    fixture.click(&highlights).settle();
    let field = fixture.by_label("b").expect("the Lab b field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("-45").key(Key::Tab, Modifiers::NONE).settle();

    let edit = *value.borrow();
    assert_eq!(edit.shadows, start.shadows);
    assert_eq!(edit.midtones, start.midtones);
    assert_eq!(edit.highlights, [start.highlights[0], -45.0, start.highlights[2]]);
    assert_eq!(edit.preserve_luminosity, start.preserve_luminosity);
}

#[trial]
fn standard_color_balance_still_exposes_three_fields_and_preserves_luminosity() {
    let mut value = ColorBalance::default();
    let mut fixture = Fixture::new(move |ui| {
        ColorBalanceEditor::new("Color Balance", Bind::bound(&mut value)).show(ui);
    });
    fixture.settle();

    assert_eq!(fixture.by_role(Role::SPIN_BUTTON).len(), 3);
    assert!(fixture.by_label("Preserve Luminosity").is_some());
}
