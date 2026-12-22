//! `UndoButtons::Toggle`: one footer button that steps the last change back and forth.

use craft_keymap::{CommandRef, Platform};
use craft_menu::shortcuts::UndoButtons;
use craft_ui::contract::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::fixture::Rig;

fn rig() -> Rig {
    Rig::tuned(Platform::Windows, |options| options.undo = UndoButtons::Toggle)
}

/// Whether the footer button `label` can be clicked.
fn enabled(rig: &Rig, label: &str) -> bool {
    let button = rig.named(label, Role::BUTTON);
    !rig.fixture.tree().is_disabled_key(button.node)
}

/// Records `key` over the selected command's `old` key in the detail pane.
fn replace(rig: &mut Rig, id: &str, control: &str, key: Key) {
    rig.shared.borrow_mut().state.select(&CommandRef::from(id));
    rig.pass();
    rig.click(control);
    rig.press(Modifiers::NONE, key);
}

#[trial]
fn the_button_undoes_the_last_change_then_redoes_it() {
    let mut rig = rig();
    assert!(!rig.has("Redo"), "one button, not Undo and Redo side by side");
    assert!(!enabled(&rig, "Undo"), "nothing to undo when the dialog opens");
    let original = rig.bindings("file.save");

    replace(&mut rig, "file.save", "Replace Ctrl+S for Save", Key::F11);
    assert_eq!(rig.bindings("file.save"), ["F11"]);
    assert!(enabled(&rig, "Undo"));

    rig.click("Undo");
    assert_eq!(rig.bindings("file.save"), original);
    assert!(!rig.has("Undo") && enabled(&rig, "Redo"), "after Undo the button reads Redo");

    rig.click("Redo");
    assert_eq!(rig.bindings("file.save"), ["F11"]);
    assert!(!rig.has("Redo") && enabled(&rig, "Undo"), "after Redo the button reads Undo again");
}

#[trial]
fn the_button_reaches_only_the_last_change() {
    let mut rig = rig();
    let export = rig.bindings("file.export");
    replace(&mut rig, "file.save", "Replace Ctrl+S for Save", Key::F11);
    replace(&mut rig, "file.export", "Replace Ctrl+E for Export…", Key::F9);

    rig.click("Undo");
    assert_eq!(rig.bindings("file.export"), export);
    assert_eq!(rig.bindings("file.save"), ["F11"], "the change before the last one stays");
    assert!(!rig.has("Undo"), "a second Undo is not offered");
}

#[trial]
fn starting_to_record_disables_the_button() {
    let mut rig = rig();
    replace(&mut rig, "file.save", "Replace Ctrl+S for Save", Key::F11);
    assert!(enabled(&rig, "Undo"));

    rig.click("Replace F11 for Save");
    assert!(!enabled(&rig, "Undo"), "a new edit has begun");
    rig.press(Modifiers::NONE, Key::Escape);
    assert_eq!(rig.bindings("file.save"), ["F11"]);
    assert!(!enabled(&rig, "Undo"), "a cancelled recording does not bring the earlier change back");
}
