//! A disabled item that says why: the in-window bar reports the reason as the row's accessible description and keeps
//! the row a keyboard stop, so a keyboard or screen reader user reaches it and hears why; an enabled row ignores it.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use craft_host::target::Os;
use craft_keymap::Mods;
use craft_menu::{Alternate, Item, Menu, MenuBar, MenuBarUi, Node, context};
use craft_ui::contract::{Props as _, ShowContainer as _, Tracked};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::{AppCatalog, CommandDef, CommandInput, CommandState, Scope};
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

    let open = fixture.by_label("Open").expect("the enabled row shows");
    assert_ne!(fixture.tree().description_of(open.node), Some(REASON), "an enabled row ignores the reason");
}

/// The reason of the row's description now, by its label.
fn reason_of(fixture: &Fixture, label: &str) -> bool {
    let row = fixture.by_label(label).expect("the row shows");
    fixture.tree().description_of(row.node) == Some(REASON)
}

#[trial]
fn a_row_the_scope_around_it_disables_says_why_too() {
    let nodes: Vec<Node> = vec![Item::new("file.open", "Open").disabled_reason(REASON).into()];
    let enabled = Rc::new(Cell::new(true));
    let scope = Rc::clone(&enabled);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().enabled(scope.get()).show(ui, |ui, _| context::rows(ui, &nodes));
    });
    fixture.os(Os::Linux).settle();
    assert!(!reason_of(&fixture, "Open"), "in an enabled scope the row is enabled and has no reason");
    enabled.set(false);
    fixture.settle();
    assert!(reason_of(&fixture, "Open"), "in a disabled scope the row is disabled and says why");
}

#[trial]
fn the_reason_follows_the_command_the_row_runs_while_its_alternate_is_held() {
    let nodes: Vec<Node> = vec![Item::new("layer.merge", "Merge").alternate(Alternate::new(Mods::ALT, "layer.stamp")).disabled_reason(REASON).into()];
    let mut fixture = Fixture::new(move |ui| context::rows(ui, &nodes));
    let defs = vec![CommandDef::new("layer.merge", "Merge", Scope::app()), CommandDef::new("layer.stamp", "Stamp", Scope::app())];
    fixture.os(Os::Linux).commands(CommandInput::new().catalog(AppCatalog::new(defs, 1).expect("the trial's catalog")));

    // The alternate is disabled: the row says why only while it runs the alternate.
    fixture.command_state("layer.stamp", CommandState::new().enabled(false));
    fixture.hold(Modifiers::NONE).settle();
    assert!(!reason_of(&fixture, "Merge"), "the row's own command is enabled");
    fixture.hold(Modifiers::ALT).settle();
    assert!(reason_of(&fixture, "Merge"), "with the modifiers held the row runs the disabled alternate and says why");

    // The row's own command is disabled and the alternate is not: the reverse.
    fixture.command_state("layer.stamp", CommandState::new()).command_state("layer.merge", CommandState::new().enabled(false));
    fixture.settle();
    assert!(!reason_of(&fixture, "Merge"), "with the modifiers held the row runs the enabled alternate");
    fixture.hold(Modifiers::NONE).settle();
    assert!(reason_of(&fixture, "Merge"), "released, it runs its own disabled command and says why");
}
