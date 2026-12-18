//! A number field's popup slider chevron as a focus stop of its own (`popup_slider_focus_stop`): Tab from the field
//! reaches it, Enter opens the slider, and its name starts with the field's (storytold/photocraft#18643).

use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers};

/// An Opacity field with a popup slider over 1 to 100 %, then a second field, so Tab has somewhere else to go.
fn opacity(focus_stop: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut now = Some(40.0);
        let field = NumberField::new("Opacity", Bind::bound(&mut now)).range(1.0..=100.0).step(1.0).unit("%").popup_slider(1.0..=100.0);
        let field = if focus_stop { field.popup_slider_focus_stop() } else { field };
        field.show(ui);
        let mut next = Some(1.0);
        NumberField::new("Next", Bind::bound(&mut next)).show(ui);
    });
    fixture.settle();
    fixture
}

/// Focuses the Opacity field, then Tab and Enter: whether the slider opened.
fn tab_then_enter_opens_the_slider(fixture: &mut Fixture) -> bool {
    let field = fixture.by_label("Opacity").unwrap_or_else(|| panic!("the field is shown"));
    fixture.click(&field).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    !fixture.by_role(Role::SLIDER).is_empty()
}

#[trial]
fn the_chevron_stop_is_reached_by_tab_and_opens_the_slider_with_enter() {
    let mut fixture = opacity(true);
    let chevron = fixture.by_label("Opacity slider").unwrap_or_else(|| panic!("the chevron is named after the field"));
    assert!(fixture.by_role(Role::BUTTON).iter().any(|button| button.node == chevron.node), "the named node is the chevron button");
    assert!(tab_then_enter_opens_the_slider(&mut fixture), "Tab from the field lands on the chevron and Enter opens the slider");
}

#[trial]
fn without_the_stop_tab_passes_the_chevron() {
    let mut fixture = opacity(false);
    assert!(fixture.by_label("Opacity slider").is_none(), "the pointer-only chevron keeps its plain name");
    assert!(!tab_then_enter_opens_the_slider(&mut fixture), "Tab leaves for the next field, so Enter opens nothing");
}
