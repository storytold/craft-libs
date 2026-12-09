//! A disabled item that says why: the in-window bar reports the reason as the row's accessible description and keeps
//! the row a keyboard stop, so a keyboard or screen reader user reaches it and hears why; an enabled row ignores it.

use std::collections::HashSet;

use craft_host::target::Os;
use craft_menu::{Item, Menu, MenuBar, MenuBarUi};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

const REASON: &str = "Not available yet.";

#[trial]
fn a_disabled_rows_reason_is_its_description_and_keeps_it_a_keyboard_stop() {
    let bar = Tracked::new(MenuBar::new(vec![Menu::new(
        "File",
        vec![
            Item::new("file.new", "New").into(),
            Item::new("file.placeholder", "Placeholder").enabled(false).disabled_reason(REASON).into(),
            Item::new("file.silent", "Silent").enabled(false).into(),
            Item::new("file.open", "Open").tooltip("Open a file").disabled_reason(REASON).into(),
        ],
    )]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    fixture.key(Key::F, Modifiers::ALT).settle();

    let placeholder = fixture.by_label("Placeholder").expect("the disabled row shows");
    assert_eq!(fixture.tree().description_of(placeholder.node), Some(REASON), "the reason is the disabled row's description");
    let silent = fixture.by_label("Silent").expect("the row without a reason shows");
    assert_ne!(fixture.tree().description_of(silent.node), Some(REASON), "a row without a reason has none");

    let mut reached = HashSet::new();
    for _ in 0..8 {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let tree = fixture.tree();
        if let Some(name) = tree.name_of(tree.focused_key()) {
            reached.insert(name.to_owned());
        }
    }
    assert!(reached.contains("Placeholder"), "the arrows reach the disabled row that says why: {reached:?}");
    assert!(!reached.contains("Silent"), "a disabled row with no reason is still skipped: {reached:?}");
}
