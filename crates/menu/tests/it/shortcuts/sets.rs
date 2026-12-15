//! The set row: Cancel with sets, a delete prompt that outlives its set, export and import.

use craft_keymap::{CommandDef, CommandRef, Keymap, Overrides, Platform, Profiles, Scope, Scopes};
use craft_menu::shortcuts::Outcome;
use craft_ui::contract::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::fixture::{Rig, builtins, keymap, options};

fn profiles_with(names: &[&str]) -> Profiles {
    let mut profiles = Profiles::default();
    for name in names {
        profiles.save_as(name, Overrides::new(), &builtins()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
    profiles
}

fn new_set(rig: &mut Rig, name: &str) {
    rig.action("New Set…");
    let field = rig.named("Name:", Role::TEXT_INPUT);
    rig.fixture.click(&field);
    // The field starts as the suggested copy name: replace it.
    rig.fixture.key(Key::A, Modifiers::COMMAND);
    rig.fixture.type_text(name);
    rig.fixture.idle(2);
    rig.click("Create");
}

#[trial]
fn escape_abandons_an_edited_set_name_without_losing_shortcuts() {
    for action in ["New Set…", "Rename…", "Yes"] {
        let mut rig = Rig::mac_with_sets(profiles_with(&["Other", "Mine"]));
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        if action == "Yes" {
            rig.choose("Set:", "Other");
            rig.answer("Yes");
        } else {
            rig.action(action);
        }
        let field = rig.named("Name:", Role::TEXT_INPUT);
        rig.fixture.click(&field);
        rig.fixture.type_text("Draft");
        rig.fixture.idle(2);
        assert!(rig.fixture.tree().value_of(field.node).is_some_and(|name| name.contains("Draft")));
        rig.press(Modifiers::NONE, Key::Escape);
        assert!(rig.is_open() && !rig.has("Name:"), "{action}: Escape closes only the name form");
        assert_eq!(rig.active_set().as_deref(), Some("Mine"));
        assert_eq!(rig.bindings("file.save"), ["F2"]);
    }
}

/// Cancel restores the keymap and the sets as they were at open, also after a set was made and deleted.
#[trial]
fn cancel_restores_the_keymap_and_the_sets() {
    let before = profiles_with(&["Mine"]);
    let mut rig = Rig::mac_with_sets(before.clone());
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    new_set(&mut rig, "Other");
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert_eq!(rig.bindings("file.save"), ["F2"], "based on the current shortcuts");
    rig.click("Delete");
    assert!(rig.has("Delete the set “Other”?"));
    rig.click("Cancel");
    rig.click("Cancel");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Cancel)));
    let shared = rig.shared.borrow();
    assert_eq!(shared.sets.as_ref().map(|(p, _)| p), Some(&before));
    assert!(shared.km.overrides().is_empty());
}

/// A delete prompt that outlives its set's activity (the app made another set active meanwhile) deletes the set it
/// names and keeps the edits of the active set.
#[trial]
fn a_stale_delete_prompt_neither_reloads_nor_drops_edits() {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine", "Other"]));
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.click("Delete");
    assert!(rig.has("Delete the set “Other”?"));
    {
        let mut shared = rig.shared.borrow_mut();
        let (profiles, _) = shared.sets.as_mut().expect("the rig has sets");
        profiles.select("Mine", &builtins()).expect("Mine exists");
    }
    rig.fixture.idle(2);
    rig.answer("Delete");
    let shared = rig.shared.borrow();
    let profiles = shared.sets.as_ref().map(|(profiles, _)| profiles).expect("the rig has sets");
    assert!(!profiles.sets().contains_key("Other"));
    assert_eq!(profiles.active(), "Mine");
    drop(shared);
    assert_eq!(rig.bindings("file.save"), ["F2"], "the active set keeps its edits");
}

/// A catalog of `n` File commands: a table taller than the window.
pub(super) fn long_keymap(n: usize) -> Keymap {
    let catalog = (0..n)
        .map(|i| {
            CommandDef::new(CommandRef::new(format!("file.c{i}")), format!("Command {i}"), Scope::app())
                .with_path(vec!["File".into(), format!("Command {i}")])
        })
        .collect();
    Keymap::new(catalog, Scopes::new(), Platform::Mac)
}

/// The Delete Set question is laid out above the footer, not under it, also when the table is taller than the window:
/// the table gives up the room the bars take, so a press on the question's Cancel reaches it and not the footer button
/// that a greyed dialog keeps under it.
#[trial]
fn the_delete_question_sits_above_the_footer() {
    let mut rig = Rig::new(long_keymap(300), options(), Some(profiles_with(&["Mine", "Other"])));
    rig.click("Delete");
    let question = rig.find("Delete the set “Other”?");
    let ok = rig.named("OK", Role::BUTTON);
    assert!(question.rect.bottom() <= ok.rect.top(), "the question {:?} ends above the footer's OK {:?}", question.rect, ok.rect);
    rig.answer("Cancel");
    assert!(!rig.has("Delete the set “Other”?"), "the question's Cancel closes it");
}

/// A set exported from one dialog imports into another as a new set with the same shortcuts; a file that is not a set
/// is refused; without sets the import replaces the keymap's overrides as one undo step.
#[trial]
fn set_export_import_round_trip() {
    let mut rig = Rig::mac_with_sets(Profiles::default());
    new_set(&mut rig, "Name");
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.click("Export…");
    let (name, json) = rig
        .outcomes()
        .into_iter()
        .find_map(|o| if let Outcome::Export { name, json, .. } = o { Some((name, json)) } else { None })
        .unwrap_or_else(|| panic!("Outcome::Export"));
    assert_eq!(name, "Name");
    let edited = rig.shared.borrow().km.overrides().clone();
    let profiles = rig.shared.borrow().sets.as_ref().map(|(p, _)| p.clone());

    let mut fresh = Rig::new(keymap(craft_keymap::Platform::Mac), options(), profiles);
    assert_eq!(fresh.import_json(&json), Ok("Name 2".into()));
    assert_eq!(fresh.active_set().as_deref(), Some("Name 2"));
    assert_eq!(fresh.shared.borrow().km.overrides(), &edited);
    assert!(fresh.import_json("{}").is_err());
    assert!(fresh.has("This is not a shortcut set file") || fresh.has("This is not a craft-keymap file"));

    let mut plain = Rig::mac();
    assert!(plain.import_json(&json).is_ok());
    assert_eq!(plain.shared.borrow().km.overrides(), &edited);
    plain.click("Undo");
    assert!(plain.shared.borrow().km.overrides().is_empty());
}

/// The modal question owns focus. Cancel and Escape retain the edits, No discards them, and Yes saves a named copy
/// before switching. An unmodified set switches directly.
#[trial]
fn switching_away_from_a_modified_set_asks_to_save_first() {
    let mut profiles = profiles_with(&["Mine", "Other"]);
    profiles.select("Mine", &builtins()).expect("Mine exists");
    let mut rig = Rig::mac_with_sets(profiles);
    let stored = |rig: &Rig| {
        let shared = rig.shared.borrow();
        shared.sets.as_ref().and_then(|(profiles, _)| profiles.sets().get("Mine").cloned()).expect("Mine is stored")
    };
    let title = "Save Shortcut Changes";
    let question = "Switching shortcut sets will discard your unsaved changes. Save a copy first?";
    let edit = |rig: &mut Rig| {
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        assert_eq!(rig.bindings("file.save"), ["F2"]);
    };

    edit(&mut rig);
    rig.choose("Set:", "Other");
    assert!(rig.has(question), "a switch away from unsaved edits asks first");
    let prompt = rig.named(title, Role::DIALOG);
    let tree = rig.fixture.tree();
    assert!(tree.is_modal(prompt.node), "the accessibility tree marks the prompt modal");
    assert_eq!(tree.name_of(tree.focused_key()), Some("Yes"), "the prompt receives keyboard focus");
    assert!(
        rig.fixture.by_role(Role::COMBO_BOX).iter().all(|node| tree.name_of(node.node) != Some("Set:") || tree.is_disabled_key(node.node)),
        "the set row is inaccessible or disabled while the question is open"
    );
    let mut visited = Vec::new();
    for _ in 0..4 {
        rig.press(Modifiers::NONE, Key::Tab);
        let tree = rig.fixture.tree();
        let focused = tree.focused_key();
        let name = tree.name_of(focused);
        assert!(
            std::iter::successors(Some(focused), |node| tree.parent_of_key(*node)).any(|node| node == prompt.node),
            "Tab stays inside the prompt, found {:?} {name:?}",
            tree.role_of(focused)
        );
        visited.extend(name.map(str::to_owned));
    }
    assert!(["Yes", "No", "Cancel"].into_iter().all(|answer| visited.iter().any(|name| name == answer)), "Tab reached {visited:?}");
    rig.press(Modifiers::NONE, Key::Escape);
    assert!(rig.is_open() && !rig.has(title), "Escape closes the prompt and keeps the editor");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert_eq!(rig.bindings("file.save"), ["F2"]);

    rig.choose("Set:", "Other");
    assert!(rig.has(title), "the prompt reopens after Escape");
    rig.answer("Cancel");
    assert!(rig.is_open() && !rig.has(title), "Cancel answers the question and keeps the editor");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert_eq!(rig.bindings("file.save"), ["F2"], "Cancel keeps the edits");

    rig.choose("Set:", "Other");
    rig.answer("No");
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert!(stored(&rig).is_empty(), "No leaves Mine as stored");

    rig.choose("Set:", "Mine");
    assert!(!rig.has(title), "an unmodified set switches with no question");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    edit(&mut rig);
    rig.choose("Set:", "Other");
    rig.answer("Yes");
    let name = rig.named("Name:", Role::TEXT_INPUT);
    assert_eq!(rig.fixture.tree().value_of(name.node), Some("Mine Copy"));
    assert_eq!(rig.active_set().as_deref(), Some("Mine"), "Yes waits for a name before switching");
    rig.press(Modifiers::NONE, Key::Escape);
    assert!(!rig.has("Name:"), "Escape cancels the name form");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert_eq!(rig.bindings("file.save"), ["F2"]);

    rig.choose("Set:", "Other");
    rig.answer("Yes");
    rig.answer("Create");
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert!(stored(&rig).is_empty(), "the original set stays as stored");
    assert_ne!(rig.bindings("file.save"), ["F2"], "Other has its own shortcuts");
    rig.choose("Set:", "Mine Copy");
    assert_eq!(rig.bindings("file.save"), ["F2"], "the copy holds the edits");

    rig.choose("Set:", "Mine");
    edit(&mut rig);
    rig.choose("Set:", "Other");
    rig.answer("Yes");
    let name = rig.named("Name:", Role::TEXT_INPUT);
    assert_eq!(rig.fixture.tree().value_of(name.node), Some("Mine Copy 2"), "the offered name is not already taken");
    rig.answer("Create");
    assert_eq!(rig.active_set().as_deref(), Some("Other"), "the offered name is accepted as it stands");
}

#[trial]
fn refused_switch_does_not_save_a_copy_or_change_the_active_set() {
    let mut profiles = Profiles::default();
    profiles.save_as("fixture defaults", Overrides::new(), &[]).unwrap();
    profiles.save_as("Mine", Overrides::new(), &[]).unwrap();
    let mut rig = Rig::mac_with_sets(profiles);
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.choose("Set:", "fixture defaults");
    rig.answer("Yes");
    rig.answer("Create");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert!(rig.has("Name:"));
    assert_eq!(rig.bindings("file.save"), ["F2"]);
    let shared = rig.shared.borrow();
    let profiles = &shared.sets.as_ref().unwrap().0;
    assert!(profiles.sets().contains_key("fixture defaults"));
    assert!(!profiles.sets().contains_key("Mine Copy"));
}

#[trial]
fn saving_a_copy_cannot_overwrite_a_set_renamed_during_reconciliation() {
    let mut profiles = Profiles::default();
    for name in ["fixture defaults", "Other", "Mine"] {
        profiles.save_as(name, Overrides::new(), &[]).unwrap();
    }
    let mut rig = Rig::mac_with_sets(profiles);
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.choose("Set:", "Other");
    rig.answer("Yes");
    let field = rig.named("Name:", Role::TEXT_INPUT);
    rig.fixture.click(&field);
    rig.press(Modifiers::COMMAND, Key::A);
    rig.fixture.type_text("fixture defaults 2");
    rig.fixture.idle(2);
    assert_eq!(rig.fixture.tree().value_of(field.node), Some("fixture defaults 2"));
    rig.answer("Create");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert!(rig.has("Name:"));
    assert_eq!(rig.bindings("file.save"), ["F2"]);
    let shared = rig.shared.borrow();
    let profiles = &shared.sets.as_ref().unwrap().0;
    assert!(profiles.sets().contains_key("fixture defaults"));
    assert!(!profiles.sets().contains_key("fixture defaults 2"));
}

/// #14329: New Set… suggests "<set> Copy". Save is on for a built-in's edits and asks for a new set's name the same way,
/// suggesting "<set> (modified) Copy"; the built-in keeps its shortcuts. Save on a set of the user's stores the edits
/// without asking.
#[trial]
fn new_set_and_save_on_a_built_in_suggest_a_copy_name() {
    let mut rig = Rig::mac_with_sets(Profiles::default());
    rig.action("New Set…");
    rig.click("Create");
    assert_eq!(rig.active_set().as_deref(), Some("Fixture Defaults Copy"), "the suggested name as it was");

    let mut rig = Rig::mac_with_sets(Profiles::default());
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("Save");
    assert!(rig.has("Create"), "Save on a built-in asks for a name");
    rig.click("Create");
    let copy = "Fixture Defaults (modified) Copy";
    assert_eq!(rig.active_set().as_deref(), Some(copy));
    assert_eq!(rig.bindings("file.save"), ["F2"], "the new set holds the edits");
    let names = |rig: &Rig| rig.shared.borrow().sets.as_ref().map(|(p, _)| p.sets().keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(names(&rig), [copy], "no other set was made; the built-in is not stored");

    rig.click("Save: F2");
    rig.press(Modifiers::NONE, Key::F3);
    assert!(rig.has("(modified)"));
    rig.action("Save");
    assert!(!rig.has("Create"), "Save on the user's set asks nothing");
    assert!(!rig.has("(modified)"), "and stores the edits in it");
    assert_eq!(names(&rig), [copy]);
}
