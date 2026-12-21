//! `focus::release_keyboard`: a press the app routes to a command of its own ends a field's text edit first.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::focus::release_keyboard;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::Event;
use std::cell::RefCell;
use std::rc::Rc;

/// A window with one name field, its committed value, and whether the field holds the keyboard after the user typed
/// "Click" into it, then "s" in the pass of a press the app took for a command (no press reaches the framework), with
/// the keyboard released at the raw-input stage of that pass when `release`.
fn typed_through_a_taken_press(release: bool) -> (String, bool, Fixture) {
    let name = Rc::new(RefCell::new(String::new()));
    let bound = Rc::clone(&name);
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Name", Bind::bound(&mut *bound.borrow_mut())).show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Name").expect("the field shows");
    fixture.click(&field).settle();
    fixture.type_text("Click").idle(2);
    if release {
        release_keyboard(fixture.ctx());
    }
    fixture.frame(vec![Event::Text("s".to_owned())]).idle(2);
    let holds = fixture.tree().focused_key() == field.node;
    let committed = name.borrow().clone();
    (committed, holds, fixture)
}

/// q216 (production TextureCraft 8384c439): a release requested at the raw-input stage, in the pass of a press the app
/// routes to a command, lets the field take that pass's typing, commits the edit as any focus loss does, and leaves
/// the keyboard with nothing, so later typing reaches no field. Without the release the field keeps the keys.
#[trial]
fn a_released_keyboard_commits_the_fields_edit_and_takes_its_keys_in_that_pass() {
    let (_, kept, _) = typed_through_a_taken_press(false);
    assert!(kept, "without a release the field keeps the keyboard");
    let (committed, holds, mut fixture) = typed_through_a_taken_press(true);
    assert_eq!(committed, "Clicks", "the pass's typing goes into the field and the edit commits");
    assert!(!holds, "the field lets go of the keyboard");
    fixture.type_text("x").idle(2);
    let typed_after = fixture.by_label("Name").and_then(|field| fixture.tree().value_of(field.node).map(str::to_owned));
    assert!(!typed_after.is_some_and(|value| value.contains('x')), "typing after the release reaches no field");
}
