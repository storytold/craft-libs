//! A pending command's single default follows the same conflict/accept channel as a typed shortcut.

use craft_keymap::{Binding, CommandRef, Keymap, Overrides, Platform, Policy};
use craft_menu::shortcuts::{CellEdit, ConflictMode, HoldSetting, Outcome};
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

#[trial]
fn hidden_declared_and_stored_holds_keep_the_complete_reset_path() {
    for variant in ["declared", "stored", "both", "legacy"] {
        let mut rig = rig();
        let mut catalog = rig.shared.borrow().km.catalog().to_vec();
        if variant == "declared" || variant == "both" {
            catalog.iter_mut().find(|def| def.command.id == "file.save").unwrap().defaults.push(Binding::parse("Hold H").unwrap());
        }
        let scopes = rig.shared.borrow().km.scopes().clone();
        let mut overrides = Overrides::new();
        let mut keys = vec!["F12".to_owned()];
        if variant != "declared" {
            keys.push("Hold X".into());
        }
        overrides.insert(if variant == "legacy" { "file.save null" } else { "file.save" }, keys);
        rig.shared.borrow_mut().km = Keymap::new(catalog, scopes, Platform::Windows).with_overrides(overrides);
        rig.pass();
        assert!(!rig.shared.borrow().km.holds());
        assert_eq!(rig.bindings("file.save"), ["F12"], "the hidden hold is not counted by visible queries");
        select(&mut rig, "file.save");
        rig.click("Use Default");
        assert!(!rig.shared.borrow().state.is_recording(), "{variant}: complete immediate reset");
        let mut shared = rig.shared.borrow_mut();
        shared.km.set_holds(true);
        let command = CommandRef::from("file.save");
        assert_eq!(shared.km.bindings(&command), shared.km.default_bindings(&command), "{variant}: all defaults restored");
        assert!(shared.km.overrides().is_empty(), "{variant}: old hold overrides and legacy keys removed");
    }
}

#[trial]
fn use_default_compares_platform_effective_triggers_but_keeps_scope_and_press_kind() {
    for (platform, text, wanted) in [
        (Platform::Windows, "Ctrl+S", false),
        (Platform::Mac, "Ctrl+S", true),
        (Platform::Windows, "Text: Ctrl+S", true),
        (Platform::Windows, "Ctrl+S Ctrl+S", true),
    ] {
        let mut options = fixture::options();
        options.cell_edit = CellEdit::Pending;
        options.conflicts = ConflictMode::Ask;
        let mut overrides = Overrides::new();
        overrides.insert("file.save", vec![text.into()]);
        let mut rig = Rig::new(fixture::keymap(platform).with_overrides(overrides), options, None);
        select(&mut rig, "file.save");
        assert_eq!(enabled(&rig, "Use Default"), wanted, "{platform:?}: {text}");
        if !wanted {
            let before = rig.shared.borrow().km.overrides().clone();
            rig.click("Use Default");
            assert_eq!(*rig.shared.borrow().km.overrides(), before);
            assert!(!rig.shared.borrow().state.is_recording());
        }
    }
}

#[trial]
fn use_default_reveals_a_filtered_out_recorder_before_keyboard_accept_or_cancel() {
    for escape in [false, true] {
        let mut rig = rig();
        move_default_to_export(&mut rig);
        select(&mut rig, "file.save");
        rig.choose("Filter:", "With Shortcut");
        assert!(!rig.has("Add a shortcut to Save"), "the empty target row really is filtered out");
        let before = rig.shared.borrow().km.overrides().clone();
        rig.click("Use Default");
        let recorder = rig.named("Save: press keys", Role::BUTTON);
        assert_eq!(rig.fixture.tree().focused_key(), recorder.node, "the revealed mounted recorder has keyboard focus");
        assert_eq!(*rig.shared.borrow().km.overrides(), before);
        rig.press(Modifiers::NONE, if escape { Key::Escape } else { Key::Enter });
        if escape {
            assert_eq!(*rig.shared.borrow().km.overrides(), before);
        } else {
            assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
            assert!(rig.bindings("file.export").is_empty());
        }
        assert!(rig.is_open(), "the mounted cell owns keyboard acceptance/cancellation");
        assert!(!rig.shared.borrow().state.is_recording());
    }
}

#[trial]
fn legacy_hidden_holds_do_not_expand_other_hosts_reset_eligibility() {
    for variant in ["immediate", "tool", "multi-default", "multi-current", "holds-enabled"] {
        let platform = Platform::Windows;
        let mut options = fixture::options();
        options.cell_edit = if variant == "immediate" { CellEdit::Immediate } else { CellEdit::Pending };
        let command = if variant == "tool" { "tool.marquee" } else { "file.save" };
        let original = fixture::keymap(platform);
        let mut catalog = original.catalog().to_vec();
        if variant == "multi-default" {
            catalog.iter_mut().find(|def| def.command.id == command).unwrap().defaults.push(Binding::parse("F11").unwrap());
        }
        let mut keys = vec!["F12".to_owned(), "Hold X".to_owned()];
        if variant == "multi-current" {
            keys.push("F11".into());
        }
        let mut overrides = Overrides::new();
        overrides.insert(format!("{command} null"), keys);
        let mut km = Keymap::new(catalog, original.scopes().clone(), platform).with_overrides(overrides);
        km.set_holds(variant == "holds-enabled");
        let mut rig = Rig::new(km, options, None);
        select(&mut rig, command);
        let before = rig.shared.borrow().km.overrides().clone();
        assert!(!enabled(&rig, "Use Default"), "{variant}: legacy-only availability stays as before");
        rig.click("Use Default");
        assert_eq!(*rig.shared.borrow().km.overrides(), before);
        assert!(!rig.shared.borrow().state.is_recording());
    }
}

#[trial]
fn use_default_preserves_a_view_that_still_lists_its_recorder() {
    for query in [false, true] {
        let mut rig = rig();
        {
            let mut shared = rig.shared.borrow_mut();
            shared.km.clear(&CommandRef::from("file.save"));
            shared.km.assign(&CommandRef::from("file.save"), Binding::parse("F12").unwrap(), Policy::Steal).unwrap();
        }
        rig.pass();
        select(&mut rig, "file.save");
        if query {
            let search = rig.find("Search:");
            rig.fixture.click(&search).type_text("Save").settle();
            assert!(rig.names_with(Role::ROW, "Export").is_empty());
        } else {
            rig.choose("Filter:", "With Shortcut");
            assert!(rig.names_with(Role::ROW, "Bring to Front").is_empty());
        }
        rig.click("Use Default");
        let recorder = rig.named("Save: press keys", Role::BUTTON);
        assert_eq!(rig.fixture.tree().focused_key(), recorder.node);
        if query {
            let shared = rig.shared.borrow();
            assert_eq!(shared.state.snapshot(&shared.km).unwrap().query, "Save");
            assert!(rig.names_with(Role::ROW, "Export").is_empty());
        } else {
            assert!(rig.names_with(Role::ROW, "Bring to Front").is_empty(), "With Shortcut remains active");
        }
        rig.press(Modifiers::NONE, Key::Enter);
        assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
        assert!(rig.is_open());
    }
}

#[trial]
fn revealing_a_visible_default_preserves_an_unrelated_collapsed_group() {
    let mut rig = rig();
    {
        let mut shared = rig.shared.borrow_mut();
        shared.km.clear(&CommandRef::from("file.save"));
        shared.km.assign(&CommandRef::from("file.save"), Binding::parse("F12").unwrap(), Policy::Steal).unwrap();
    }
    rig.pass();
    let group = rig.named("Object", Role::HEADING);
    rig.fixture.access(craft_ui::testing::focus::AccessActionKind::Collapse, &group).settle();
    let group = rig.named("Object", Role::HEADING);
    assert_eq!(rig.fixture.tree().expanded_of(group.node), Some(false), "the unrelated group is actually collapsed");
    select(&mut rig, "file.save");
    rig.click("Use Default");
    let recorder = rig.named("Save: press keys", Role::BUTTON);
    assert_eq!(rig.fixture.tree().focused_key(), recorder.node);
    let group = rig.named("Object", Role::HEADING);
    assert_eq!(rig.fixture.tree().expanded_of(group.node), Some(false), "revealing Save never expands Object");
    assert!(rig.names_with(Role::ROW, "Bring to Front").is_empty());
}

#[trial]
fn a_sole_current_hold_uses_complete_reset_with_the_same_conflict_behavior_as_immediate_editors() {
    for conflict in [false, true] {
        let run = |pending| {
            let mut km = fixture::keymap(Platform::Windows);
            km.set_holds(true);
            let save = CommandRef::from("file.save");
            km.clear(&save);
            km.assign(&save, Binding::parse("Hold X").unwrap(), Policy::Keep).unwrap();
            if conflict {
                let export = CommandRef::from("file.export");
                km.clear(&export);
                km.assign(&export, Binding::parse("Cmd+S").unwrap(), Policy::Steal).unwrap();
            }
            let mut options = fixture::options();
            options.cell_edit = if pending { CellEdit::Pending } else { CellEdit::Immediate };
            options.conflicts = ConflictMode::Ask;
            let mut rig = Rig::with_holds(km, options, HoldSetting::new(true, 0.5, 0.2..=2.0));
            select(&mut rig, "file.save");
            assert!(rig.has("Save: Hold X"), "the current binding really is a chip in the Hold column");
            rig.click("Use Default");
            assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
            assert!(rig.has("Save: Ctrl+S"), "the restored normal binding is visible");
            assert!(!rig.has("Save: Hold X"));
            assert!(!rig.has("Save: press keys") && !rig.shared.borrow().state.is_recording(), "no inaccessible pending cell");
            if pending {
                assert!(!enabled(&rig, "Accept"), "the pending editor has no cell awaiting acceptance");
            } else {
                assert!(!rig.has("Accept"), "the immediate editor has no pending Accept row");
            }
            let shared = rig.shared.borrow();
            assert!(shared.state.snapshot(&shared.km).unwrap().can_undo, "reset keeps the existing undoable edit");
            let clashes = shared.km.conflicts().into_iter().filter(|clash| !shared.km.twins_in(clash)).count();
            (rig.bindings("file.export"), clashes, shared.state.snapshot(&shared.km).unwrap().conflict)
        };
        assert_eq!(
            run(true),
            run(false),
            "conflict {conflict}: use the established complete-reset policy rather than stealing or asking differently"
        );
    }
}

#[trial]
fn a_hold_default_can_still_replace_a_normal_current_chip_through_its_visible_recorder() {
    let original = fixture::keymap(Platform::Windows);
    let mut catalog = original.catalog().to_vec();
    catalog.iter_mut().find(|def| def.command.id == "file.save").unwrap().defaults = vec![Binding::parse("Hold H").unwrap()];
    let mut overrides = Overrides::new();
    overrides.insert("file.save", vec!["F12".into()]);
    let mut km = Keymap::new(catalog, original.scopes().clone(), Platform::Windows).with_overrides(overrides);
    km.set_holds(true);
    let mut options = fixture::options();
    options.cell_edit = CellEdit::Pending;
    options.conflicts = ConflictMode::Ask;
    let mut rig = Rig::with_holds(km, options, HoldSetting::new(true, 0.5, 0.2..=2.0));
    select(&mut rig, "file.save");
    assert!(rig.has("Save: F12"));
    rig.click("Use Default");
    let recorder = rig.named("Save: press keys", Role::BUTTON);
    assert_eq!(rig.fixture.tree().focused_key(), recorder.node, "a normal old chip provides the recorder even for a hold default");
    assert_eq!(rig.bindings("file.save"), ["F12"], "the default remains pending");
    rig.press(Modifiers::NONE, Key::Enter);
    assert_eq!(rig.bindings("file.save"), ["Hold H"]);
    assert!(rig.has("Save: Hold H"));
    assert!(!rig.shared.borrow().state.is_recording() && !enabled(&rig, "Accept"));
    assert!(rig.is_open());
}
