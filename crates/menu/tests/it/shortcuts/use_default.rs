//! A pending command's single default follows the same conflict/accept channel as a typed shortcut.

use craft_keymap::{Binding, CommandRef, Keymap, Overrides, Platform, Policy};
use craft_menu::shortcuts::{CellEdit, ConflictMode, Outcome};
use craft_ui::contract::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};
use serde_json::json;

use super::fixture::{self, Rig};

fn rig() -> Rig {
    Rig::tuned(Platform::Windows, |options| {
        // PhotoCraft's actual shortcut dialog uses these two existing policies.
        options.cell_edit = CellEdit::Pending;
        options.conflicts = ConflictMode::Ask;
    })
}

fn enabled(rig: &Rig, name: &str) -> bool {
    let button = rig.named(name, Role::BUTTON);
    !rig.fixture.tree().is_disabled_key(button.node)
}

fn select(rig: &mut Rig, id: &str) {
    rig.set_json_field("command", json!(id)).unwrap();
}

fn move_default_to_export(rig: &mut Rig) {
    let mut shared = rig.shared.borrow_mut();
    let export = CommandRef::from("file.export");
    shared.km.clear(&export);
    shared.km.assign(&export, Binding::parse("Cmd+S").unwrap(), Policy::Steal).unwrap();
    drop(shared);
    rig.pass();
    assert!(rig.bindings("file.save").is_empty());
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"]);
}

#[trial]
fn use_default_is_disabled_when_effective_keys_already_equal_defaults() {
    let mut rig = rig();
    select(&mut rig, "file.save");
    assert!(!enabled(&rig, "Use Default"));
    let mut overrides = Overrides::new();
    overrides.insert("file.save", vec!["Cmd+S".into()]);
    rig.shared.borrow_mut().km.set_overrides(overrides);
    rig.pass();
    assert!(!enabled(&rig, "Use Default"), "an explicit but equivalent override changes no key");
    rig.click("Use Default");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
    assert!(!enabled(&rig, "Accept"));
}

#[trial]
fn use_default_waits_warns_and_accept_go_persists_the_transfer_after_ok() {
    let mut rig = rig();
    move_default_to_export(&mut rig);
    select(&mut rig, "file.save");
    let before = rig.shared.borrow().km.overrides().clone();
    rig.click("Use Default");
    let field = rig.named("Save: press keys", Role::BUTTON);
    assert_eq!(rig.fixture.tree().focused_key(), field.node, "the pending shortcut receives actual keyboard focus");
    {
        let shared = rig.shared.borrow();
        assert_eq!(*shared.km.overrides(), before, "filling a default is not a dirty edit");
        assert!(!shared.state.snapshot(&shared.km).unwrap().can_undo);
    }
    assert!(rig.bindings("file.save").is_empty(), "the key only fills its pending cell");
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"], "the holder keeps it before Accept");
    assert!([Role::STATUS, Role::ALERT].into_iter().any(|role| !rig.names_with(role, "is used by Export").is_empty()));
    assert!(enabled(&rig, "Accept and Go to Conflict"));
    assert!(enabled(&rig, "Undo Changes"));
    rig.click("Accept and Go to Conflict");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
    assert!(rig.bindings("file.export").is_empty(), "the holder's former default is not revived");
    {
        let shared = rig.shared.borrow();
        let snapshot = shared.state.snapshot(&shared.km).unwrap();
        assert_eq!(snapshot.selected, Some(CommandRef::from("file.export")));
        assert!(snapshot.can_undo, "Accept makes a real edit through the existing history actor");
        assert_ne!(*shared.km.overrides(), before);
    }
    rig.click("OK");
    assert!(!rig.is_open());
    assert!(rig.outcomes().iter().any(|outcome| matches!(outcome, Outcome::Ok)), "the host receives the normal save signal");
    let bytes = serde_json::to_vec(rig.shared.borrow().km.overrides()).unwrap();
    let saved: Overrides = serde_json::from_slice(&bytes).unwrap();
    let reopened = fixture::keymap(Platform::Windows).with_overrides(saved);
    assert_eq!(reopened.bindings(&CommandRef::from("file.save")), reopened.default_bindings(&CommandRef::from("file.save")));
    assert!(reopened.bindings(&CommandRef::from("file.export")).is_empty());
}

#[trial]
fn undo_changes_and_escape_discard_the_pending_default_without_stealing() {
    for escape in [false, true] {
        let mut rig = rig();
        move_default_to_export(&mut rig);
        select(&mut rig, "file.save");
        let before = rig.shared.borrow().km.overrides().clone();
        rig.click("Use Default");
        if escape {
            rig.press(Modifiers::NONE, Key::Escape);
        } else {
            rig.click("Undo Changes");
        }
        assert_eq!(*rig.shared.borrow().km.overrides(), before);
        assert!(!enabled(&rig, "Accept"));
        assert!(rig.is_open());
    }
}

#[trial]
fn the_row_reset_uses_the_same_pending_default_and_enter_accepts_it() {
    let mut rig = rig();
    move_default_to_export(&mut rig);
    rig.click("Restore the default for Save");
    assert!(rig.bindings("file.save").is_empty());
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"]);
    assert!(enabled(&rig, "Accept"));
    rig.press(Modifiers::NONE, Key::Enter);
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
    assert!(rig.bindings("file.export").is_empty());
    assert!(rig.is_open(), "Enter accepts the field, not the whole dialog");
}

#[trial]
fn immediate_multi_key_and_tool_resets_retain_their_existing_behavior() {
    for variant in ["immediate", "multi-default", "multi-current", "tool"] {
        let mut rig = rig();
        if variant == "immediate" {
            rig.shared.borrow_mut().options.cell_edit = CellEdit::Immediate;
        }
        let command = if variant == "tool" { "tool.marquee" } else { "file.save" };
        if variant == "multi-default" {
            let mut catalog = rig.shared.borrow().km.catalog().to_vec();
            catalog.iter_mut().find(|def| def.command.id == command).unwrap().defaults.push(Binding::parse("F11").unwrap());
            let scopes = rig.shared.borrow().km.scopes().clone();
            rig.shared.borrow_mut().km = Keymap::new(catalog, scopes, Platform::Windows);
        }
        {
            let mut shared = rig.shared.borrow_mut();
            let command = CommandRef::from(command);
            shared.km.clear(&command);
            shared.km.assign(&command, Binding::parse("F12").unwrap(), Policy::Steal).unwrap();
            if variant == "multi-current" {
                shared.km.assign(&command, Binding::parse("F11").unwrap(), Policy::Keep).unwrap();
            }
        }
        rig.pass();
        select(&mut rig, command);
        rig.click("Use Default");
        let shared = rig.shared.borrow();
        let command = CommandRef::from(command);
        assert_eq!(shared.km.bindings(&command), shared.km.default_bindings(&command), "{variant}");
        assert!(!shared.state.is_recording(), "{variant} keeps immediate reset");
    }
}

#[trial]
fn reset_all_keeps_its_confirmation_and_restores_both_commands_at_once() {
    let mut rig = rig();
    move_default_to_export(&mut rig);
    rig.click("Reset All…");
    assert!(rig.has("Reset All"));
    assert!(rig.bindings("file.save").is_empty(), "the prompt has not reset anything yet");
    rig.answer("Reset All");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
    assert_eq!(rig.bindings("file.export"), ["Cmd+E"]);
    assert!(!enabled(&rig, "Accept"));
}
