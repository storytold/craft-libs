//! The set row: Cancel with sets, a delete prompt that outlives its set, export and import.

use craft_keymap::{CommandDef, CommandRef, Keymap, MAX_SETS, Overrides, Platform, ProfileError, Profiles, Scope, Scopes};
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

/// The shortcuts of Save in the stored set `name`.
fn stored_save(rig: &Rig, name: &str) -> Option<Vec<String>> {
    let shared = rig.shared.borrow();
    let (profiles, _) = shared.sets.as_ref().expect("the rig has sets");
    profiles.sets().get(name).and_then(|set| set.get("file.save")).map(<[String]>::to_vec)
}

/// Cancel after Save goes back to what Save stored: the set and the keymap keep it, the edit made after it goes, and the
/// app is told to save (`Ok`).
#[trial]
fn cancel_keeps_what_save_stored() {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine"]));
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("Save");
    rig.click("Save: F2");
    rig.press(Modifiers::NONE, Key::F3);
    assert_eq!(rig.bindings("file.save"), ["F3"]);
    rig.click("Cancel");
    assert!(!rig.is_open());
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)) && !rig.has_outcome(|o| matches!(o, Outcome::Cancel)));
    assert!(matches!(rig.outcomes().last(), Some(Outcome::Changed)), "Changed follows, as F3 was undone");
    assert_eq!(rig.bindings("file.save"), ["F2"], "the keymap has the saved shortcut");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert_eq!(stored_save(&rig, "Mine"), Some(vec!["F2".to_owned()]), "and so has the set");
}

/// Save on a built-in set makes a new set, which Cancel keeps in use.
#[trial]
fn cancel_keeps_the_set_save_made_from_a_built_in() {
    let mut rig = Rig::mac_with_sets(Profiles::default());
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("Save");
    rig.click("Create");
    rig.click("Cancel");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)));
    let copy = "Fixture Defaults (modified) Copy";
    assert_eq!(rig.active_set().as_deref(), Some(copy));
    assert_eq!(rig.bindings("file.save"), ["F2"]);
    assert_eq!(stored_save(&rig, copy), Some(vec!["F2".to_owned()]));
}

/// As many user sets as fit, with the built-in set active.
fn full_profiles() -> Profiles {
    let builtins = builtins();
    let mut profiles = Profiles::default();
    for i in 0..MAX_SETS {
        profiles.save_as(&format!("Set {i}"), Overrides::new(), &builtins).expect("room for a user set");
    }
    profiles.select("Fixture Defaults", &builtins).expect("the built-in exists");
    profiles
}

/// If the question's Save cannot make a copy of the built-in because all set slots are taken, the import does not start,
/// and Cancel restores the opening shortcut.
#[trial]
fn a_refused_save_in_the_question_does_not_start_the_import() {
    let before = full_profiles();
    let mut rig = Rig::mac_with_sets(before.clone());
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("Import…");
    rig.answer("Save");
    assert!(rig.has("There are too many sets"));
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Import { .. })));
    assert_eq!(rig.bindings("file.save"), ["F2"], "the edit stays");
    rig.click("Cancel");
    assert!(!rig.is_open());
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Cancel)) && !rig.has_outcome(|o| matches!(o, Outcome::Ok)));
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
    assert_eq!(rig.shared.borrow().sets.as_ref().map(|(p, _)| p), Some(&before));
}

/// If Save cannot make a copy of the built-in because all set slots are taken, the dialog's Cancel restores the opening shortcut.
#[trial]
fn cancel_restores_the_shortcut_when_save_cannot_make_a_set() {
    let mut rig = Rig::mac_with_sets(full_profiles());
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("Save");
    rig.click("Create");
    assert!(rig.has("There are too many sets"));
    assert_eq!(rig.bindings("file.save"), ["F2"]);

    // The form stays open with its own Cancel above the footer.
    let tree = rig.fixture.tree();
    let footer_cancel = rig
        .fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .filter(|button| tree.name_of(button.node) == Some("Cancel"))
        .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
        .expect("the footer has a Cancel button");
    rig.fixture.click(&footer_cancel);
    rig.fixture.settle();
    assert!(!rig.is_open());
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Cancel)));
}

/// Save in the question before a switch keeps the edits of the set it asks about. Cancel then undoes the switch alone.
#[trial]
fn cancel_after_the_save_question_undoes_the_switch_alone() {
    let mut profiles = profiles_with(&["Mine", "Other"]);
    profiles.select("Mine", &builtins()).expect("Mine exists");
    let mut rig = Rig::mac_with_sets(profiles);
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.choose("Set:", "Other");
    rig.answer("Save");
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    rig.click("Cancel");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)));
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert_eq!(rig.bindings("file.save"), ["F2"]);
    assert_eq!(stored_save(&rig, "Mine"), Some(vec!["F2".to_owned()]));
}

/// Save keeps Mine's edits even when the destination set vanishes under the question. Cancel keeps that save.
#[trial]
fn cancel_keeps_the_save_when_the_switch_target_disappears() {
    let mut profiles = profiles_with(&["Mine", "Other"]);
    profiles.select("Mine", &builtins()).expect("Mine exists");
    let mut rig = Rig::mac_with_sets(profiles);
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.choose("Set:", "Other");
    assert!(rig.has("Save changes to “Mine”?"));
    {
        let mut shared = rig.shared.borrow_mut();
        let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
        profiles.delete("Other", builtins).expect("Other exists");
    }
    rig.fixture.idle(2);
    rig.answer("Save");
    assert!(rig.has("The set was not found"));
    assert_eq!(stored_save(&rig, "Mine"), Some(vec!["F2".to_owned()]));
    rig.click("Cancel");
    assert!(!rig.is_open());
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)));
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert_eq!(rig.bindings("file.save"), ["F2"]);
    assert_eq!(stored_save(&rig, "Mine"), Some(vec!["F2".to_owned()]));
}

/// Saving leaves the active set in place when a built-in displaces the user's queued switch target.
#[trial]
fn a_built_in_displaces_the_queued_switch_target() {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine", "Other"]));
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.choose("Set:", "Mine");
    assert!(rig.has("Save changes to “Other”?"));

    rig.shared.borrow_mut().sets.as_mut().expect("the rig has sets").1.push(("Mine", Overrides::new()));
    rig.answer("Save");
    assert!(rig.has("The set was not found"));
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert_eq!(stored_save(&rig, "Other"), Some(vec!["F2".to_owned()]));
}

/// Saving refuses a queued copy when a built-in displaces the user's selected base.
#[trial]
fn a_built_in_displaces_the_queued_copy_base() {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine", "Other"]));
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("New Set…");
    rig.choose("Based on:", "Mine");
    rig.click("Create");
    assert!(rig.has("Save changes to “Other”?"));

    rig.shared.borrow_mut().sets.as_mut().expect("the rig has sets").1.push(("Mine", Overrides::new()));
    rig.answer("Save");
    assert!(rig.has("The set was not found"));
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert_eq!(set_names(&rig).len(), 2);
    assert_eq!(stored_save(&rig, "Other"), Some(vec!["F2".to_owned()]));
}

fn new_set_with_missing_base() -> Rig {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine", "Other"]));
    rig.action("New Set…");
    rig.choose("Based on:", "Mine");
    {
        let mut shared = rig.shared.borrow_mut();
        let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
        profiles.delete("Mine", builtins).expect("Mine exists");
    }
    rig
}

/// Create refuses a missing base and leaves the form open so the user can select another base.
#[trial]
fn create_refuses_a_missing_base() {
    let mut rig = new_set_with_missing_base();
    rig.click("Create");
    assert!(rig.has("The set was not found"));
    assert!(rig.has_role(Role::TEXT_INPUT, "Name:"));
    assert_eq!(set_names(&rig), ["Other"]);

    rig.choose("Based on:", "Fixture Defaults");
    rig.click("Create");
    assert!(!rig.has_role(Role::TEXT_INPUT, "Name:"));
    assert_eq!(set_names(&rig), ["Other", "Other Copy"]);
}

/// Create still refuses a missing base after an import gives its name to another set.
#[trial]
fn create_refuses_the_set_imported_under_a_missing_bases_name() {
    let mut rig = new_set_with_missing_base();
    let file = r#"{"format":"craft-keymap","version":1,"name":"Mine","overrides":{}}"#;
    assert_eq!(rig.import_json(file), Ok("Mine".to_owned()));

    rig.click("Create");
    assert!(rig.has("The set was not found"));
    assert!(rig.has_role(Role::TEXT_INPUT, "Name:"));
    assert_eq!(set_names(&rig), ["Mine", "Other"]);
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
}

/// Save on a built-in set whose form then takes another set to base the new one on: Cancel keeps the named set, with
/// either answer to the question about the edits.
#[trial]
fn cancel_keeps_the_set_save_made_from_another_base() {
    for answer in ["Save", "Don't Save"] {
        let mut profiles = profiles_with(&["Mine"]);
        profiles.select("Fixture Defaults", &builtins()).expect("the built-in exists");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        rig.action("Save");
        rig.choose("Based on:", "Mine");
        rig.click("Create");
        rig.answer(answer);
        let made = "Fixture Defaults (modified) Copy";
        assert_eq!(rig.active_set().as_deref(), Some(made), "{answer}");
        rig.click("Cancel");
        assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)), "{answer}");
        assert_eq!(rig.active_set().as_deref(), Some(made), "{answer}");
    }
}

/// If the app makes another set active under the question about Mine's edits, either answer asks about the active set
/// and leaves both stored sets as they were.
#[trial]
fn a_stale_save_question_asks_about_the_active_set() {
    for answer in ["Save", "Don't Save"] {
        let mut profiles = profiles_with(&["Mine", "Other"]);
        profiles.select("Mine", &builtins()).expect("Mine exists");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        rig.choose("Set:", "Fixture Defaults");
        assert!(rig.has("Save changes to “Mine”?"));
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            profiles.select("Other", builtins).expect("Other exists");
        }
        rig.fixture.idle(2);
        rig.answer(answer);
        assert!(rig.has("Save changes to “Other”?"), "{answer}");
        assert_eq!(rig.active_set().as_deref(), Some("Other"), "{answer}");
        assert_eq!((stored_save(&rig, "Mine"), stored_save(&rig, "Other")), (None, None), "{answer}");
    }
}

/// If the app makes another set active under the question and loads its shortcuts too, no edits are left to ask about:
/// either answer starts the import at once and leaves both stored sets as they were.
#[trial]
fn a_stale_save_question_without_edits_runs_the_next_step() {
    for answer in ["Save", "Don't Save"] {
        let mut profiles = profiles_with(&["Mine", "Other"]);
        profiles.select("Mine", &builtins()).expect("Mine exists");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        rig.action("Import…");
        assert!(rig.has("Save changes to “Mine”?"));
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            profiles.select("Other", builtins).expect("Other exists");
            shared.km.set_overrides(Overrides::new());
        }
        rig.fixture.idle(2);
        rig.answer(answer);
        assert!(!rig.has("Save changes to “Other”?"), "{answer}");
        assert!(rig.has_outcome(|o| matches!(o, Outcome::Import { .. })), "{answer}");
        assert_eq!(rig.active_set().as_deref(), Some("Other"), "{answer}");
        assert_eq!((stored_save(&rig, "Mine"), stored_save(&rig, "Other")), (None, None), "{answer}");
        rig.click("Cancel");
        assert!(rig.has_outcome(|o| matches!(o, Outcome::Cancel)), "{answer}: nothing was saved");
        assert!(!rig.has_outcome(|o| matches!(o, Outcome::Ok)), "{answer}");
    }
}

/// The names of the user sets.
fn set_names(rig: &Rig) -> Vec<String> {
    let shared = rig.shared.borrow();
    let (profiles, _) = shared.sets.as_ref().expect("the rig has sets");
    profiles.sets().keys().cloned().collect()
}

/// OK without edits keeps the user set names when a new built-in shares one of them.
#[trial]
fn ok_without_edits_keeps_the_user_set_names() {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine", "Other"]));
    rig.shared.borrow_mut().sets.as_mut().expect("the rig has sets").1.push(("Other", Overrides::new()));
    rig.click("OK");
    assert_eq!(set_names(&rig), ["Mine", "Other"]);
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)));
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)));
    assert!(!rig.is_open());
}

/// Types `name` in the open Rename form and submits it.
fn submit_rename(rig: &mut Rig, name: &str) {
    let field = rig.named("Name:", Role::TEXT_INPUT);
    rig.fixture.click(&field);
    rig.fixture.key(Key::A, Modifiers::COMMAND);
    rig.fixture.type_text(name);
    rig.fixture.idle(2);
    rig.click("Rename");
}

/// Rename renames the set its form was opened for, also when the app makes another set active while the form is open.
#[trial]
fn rename_keeps_to_the_set_its_form_was_opened_for() {
    let mut profiles = profiles_with(&["Mine", "Other"]);
    profiles.select("Mine", &builtins()).expect("Mine exists");
    let mut rig = Rig::mac_with_sets(profiles);
    rig.action("Rename…");
    {
        let mut shared = rig.shared.borrow_mut();
        let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
        profiles.select("Other", builtins).expect("Other exists");
    }
    rig.fixture.idle(2);
    submit_rename(&mut rig, "Renamed");
    assert_eq!(set_names(&rig), ["Other", "Renamed"]);
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Changed)));
}

/// When the app deletes the set under its Rename form, the rename is refused, the active set keeps its name, and the form
/// stays open.
#[trial]
fn rename_is_refused_when_its_set_is_gone() {
    let mut profiles = profiles_with(&["Mine", "Other"]);
    profiles.select("Mine", &builtins()).expect("Mine exists");
    let mut rig = Rig::mac_with_sets(profiles);
    rig.action("Rename…");
    {
        let mut shared = rig.shared.borrow_mut();
        let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
        profiles.delete("Mine", builtins).expect("Mine exists");
        profiles.select("Other", builtins).expect("Other exists");
    }
    rig.fixture.idle(2);
    submit_rename(&mut rig, "Renamed");
    assert!(rig.has("The set was not found"));
    assert!(rig.has_role(Role::TEXT_INPUT, "Name:"), "the form stays open");
    assert_eq!(set_names(&rig), ["Other"]);
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)));
}

/// A new built-in with the target's name refuses the rename and moves the user set to a free name.
#[trial]
fn rename_is_refused_when_a_new_built_in_takes_its_name() {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine"]));
    rig.action("Rename…");
    rig.shared.borrow_mut().sets.as_mut().expect("the rig has sets").1.push(("Mine", Overrides::new()));
    rig.fixture.idle(2);
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)));
    submit_rename(&mut rig, "Renamed");
    assert!(rig.has("Built-in sets cannot be changed"));
    let names = set_names(&rig);
    assert!(names.len() == 1 && names[0] != "Mine" && names[0] != "Renamed", "{names:?}");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Changed)));
}

/// Rename gives a set that shares its name with a new built-in another name, and that change is reported also when the
/// form's own name is left as it was.
#[trial]
fn rename_reports_a_set_that_made_way_for_a_new_built_in() {
    let mut profiles = profiles_with(&["Mine", "Other"]);
    profiles.select("Mine", &builtins()).expect("Mine exists");
    let mut rig = Rig::mac_with_sets(profiles);
    rig.action("Rename…");
    rig.shared.borrow_mut().sets.as_mut().expect("the rig has sets").1.push(("Other", Overrides::new()));
    rig.fixture.idle(2);
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)));
    rig.click("Rename");
    assert!(!rig.has_role(Role::TEXT_INPUT, "Name:"));
    let names = set_names(&rig);
    assert!(names.len() == 2 && names.iter().any(|name| name == "Mine") && !names.iter().any(|name| name == "Other"), "{names:?}");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Changed)));
}

/// The same change is reported when the action itself is refused: a rename to a taken name, and a delete of a set that is
/// gone.
#[trial]
fn a_refused_action_reports_a_set_that_made_way_for_a_new_built_in() {
    for action in ["Rename…", "Delete"] {
        let mut profiles = profiles_with(&["Mine", "Other", "Third"]);
        profiles.select("Mine", &builtins()).expect("Mine exists");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.action(action);
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            if action == "Delete" {
                profiles.delete("Mine", builtins).expect("Mine exists");
            }
            builtins.push(("Other", Overrides::new()));
        }
        rig.fixture.idle(2);
        if action == "Delete" {
            rig.answer("Delete");
            assert!(rig.has("The set was not found"));
        } else {
            submit_rename(&mut rig, "Third");
            assert!(rig.has("A set with this name exists"));
            assert!(set_names(&rig).contains(&"Mine".to_owned()), "the refused rename leaves its set");
        }
        assert!(!set_names(&rig).contains(&"Other".to_owned()), "{action}");
        assert!(rig.has_outcome(|o| matches!(o, Outcome::Changed)), "{action}");
    }
}

/// A set that takes the name of a deleted set survives the old set's Rename or Delete action.
#[trial]
fn a_refused_action_leaves_the_set_that_took_the_missing_name() {
    for action in ["Rename…", "Delete"] {
        let mut overrides = Overrides::new();
        assert!(overrides.insert("file.save", vec!["F2".into()]));
        let mut profiles = Profiles::default();
        let defaults = builtins();
        profiles.save_as("Mine", overrides, &defaults).expect("room for Mine");
        profiles.save_as("Mine 2", Overrides::new(), &defaults).expect("room for Mine 2");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.action(action);
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            profiles.delete("Mine 2", builtins).expect("Mine 2 exists");
            builtins.push(("Mine", Overrides::new()));
        }
        rig.fixture.idle(2);
        assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)), "{action}");
        if action == "Rename…" {
            submit_rename(&mut rig, "Renamed");
        } else {
            rig.answer("Delete");
        }
        assert!(rig.has("The set was not found"), "{action}");
        assert_eq!(set_names(&rig), ["Mine 2"], "{action}");
        assert_eq!(stored_save(&rig, "Mine 2"), Some(vec!["F2".to_owned()]), "{action}");
        assert!(rig.has_outcome(|o| matches!(o, Outcome::Changed)), "{action}");
    }
}

/// A set that later takes a missing name survives Rename and Delete actions for that name.
#[trial]
fn a_set_that_takes_a_missing_name_between_passes_survives_rename_and_delete() {
    for action in ["Rename…", "Delete"] {
        let mut overrides = Overrides::new();
        assert!(overrides.insert("file.save", vec!["F2".into()]));
        let mut profiles = Profiles::default();
        let defaults = builtins();
        profiles.save_as("Mine", overrides, &defaults).expect("room for Mine");
        profiles.save_as("Mine 2", Overrides::new(), &defaults).expect("room for Mine 2");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.action(action);
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            profiles.delete("Mine 2", builtins).expect("Mine 2 exists");
        }
        rig.fixture.idle(2);
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            builtins.push(("Mine", Overrides::new()));
            assert!(profiles.reconcile(builtins));
        }
        rig.fixture.idle(2);
        if action == "Rename…" {
            submit_rename(&mut rig, "Renamed");
        } else {
            rig.answer("Delete");
        }
        assert!(rig.has("The set was not found"), "{action}");
        assert_eq!(stored_save(&rig, "Mine 2"), Some(vec!["F2".to_owned()]), "{action}");
    }
}

/// Save and Don't Save keep the active set when the queued switch target disappears and another set takes its name.
#[trial]
fn a_queued_switch_is_refused_when_its_target_disappears() {
    for answer in ["Save", "Don't Save"] {
        let mut overrides = Overrides::new();
        assert!(overrides.insert("file.save", vec!["F2".into()]));
        let defaults = builtins();
        let mut profiles = Profiles::default();
        profiles.save_as("Mine", overrides, &defaults).expect("room for Mine");
        profiles.save_as("Mine 2", Overrides::new(), &defaults).expect("room for Mine 2");
        profiles.save_as("Other", Overrides::new(), &defaults).expect("room for Other");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F3);
        rig.choose("Set:", "Mine 2");
        assert!(rig.has("Save changes to “Other”?"));
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            profiles.delete("Mine 2", builtins).expect("Mine 2 exists");
            builtins.push(("Mine", Overrides::new()));
        }
        rig.answer(answer);
        assert!(rig.has("The set was not found"), "{answer}");
        assert_eq!(rig.active_set().as_deref(), Some("Other"), "{answer}");
        assert_eq!(stored_save(&rig, "Mine 2"), Some(vec!["F2".to_owned()]), "{answer}");
    }
}

/// Don't Save goes back to the stored shortcuts of the user's set also when a new built-in took its name under the
/// question: the set gets another name, stays active, and the import starts from its shortcuts.
#[trial]
fn dont_save_reloads_the_users_set_when_a_new_built_in_takes_its_name() {
    let mut overrides = Overrides::new();
    assert!(overrides.insert("file.save", vec!["F2".into()]));
    let mut profiles = Profiles::default();
    profiles.save_as("Mine", overrides, &builtins()).expect("room for Mine");
    let mut rig = Rig::mac_with_sets(profiles);
    rig.shared.borrow_mut().km.set_overrides({
        let mut edited = Overrides::new();
        assert!(edited.insert("file.save", vec!["F3".into()]));
        edited
    });
    rig.pass();
    rig.action("Import…");
    assert!(rig.has("Save changes to “Mine”?"));
    rig.shared.borrow_mut().sets.as_mut().expect("the rig has sets").1.push(("Mine", Overrides::new()));
    rig.answer("Don't Save");
    assert_eq!(rig.bindings("file.save"), ["F2"]);
    assert_eq!(rig.active_set().as_deref(), Some("Mine 2"));
    assert_eq!(stored_save(&rig, "Mine 2"), Some(vec!["F2".to_owned()]));
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Import { .. })));
}

/// A dialog that turns read-only drops the open question: the sets and the shortcuts stay as they are, Escape closes the
/// dialog, and the question does not come back when the dialog can be edited again.
#[trial]
fn a_read_only_dialog_drops_the_open_question() {
    for (action, question) in [
        ("Delete", "Delete the set “Other”?"),
        ("Reset All…", "Restore every default shortcut in this set?"),
        ("Import…", "Save changes to “Other”?"),
    ] {
        let mut rig = Rig::mac_with_sets(profiles_with(&["Mine", "Other"]));
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        if action == "Import…" {
            rig.action(action);
        } else {
            rig.click(action);
        }
        assert!(rig.has(question), "{action}");
        rig.shared.borrow_mut().options.editable = false;
        rig.pass();
        assert!(!rig.has(question), "{action}");
        assert_eq!(set_names(&rig), ["Mine", "Other"], "{action}");
        assert_eq!(rig.bindings("file.save"), ["F2"], "{action}");
        assert_eq!(stored_save(&rig, "Other"), None, "{action}");
        assert!(!rig.has_outcome(|o| matches!(o, Outcome::Import { .. })), "{action}");

        rig.shared.borrow_mut().options.editable = true;
        rig.pass();
        assert!(!rig.has(question), "{action}");
        rig.shared.borrow_mut().options.editable = false;
        rig.pass();
        rig.press(Modifiers::NONE, Key::Escape);
        assert!(!rig.is_open(), "{action}");
    }
}

/// A Rename form whose set is gone never renames the set that takes the name, whether the first refused rename or an
/// import gave that set the name.
#[trial]
fn a_rename_form_whose_set_is_gone_never_renames_the_set_that_takes_its_name() {
    for imports in [false, true] {
        let mut overrides = Overrides::new();
        assert!(overrides.insert("file.save", vec!["F2".into()]));
        let mut profiles = Profiles::default();
        profiles.save_as("Mine", overrides, &builtins()).expect("room for Mine");
        profiles.save_as("Mine 2", Overrides::new(), &builtins()).expect("room for Mine 2");
        let mut rig = Rig::mac_with_sets(profiles);
        rig.action("Rename…");
        {
            let mut shared = rig.shared.borrow_mut();
            let (profiles, builtins) = shared.sets.as_mut().expect("the rig has sets");
            profiles.delete("Mine 2", builtins).expect("Mine 2 exists");
            builtins.push(("Mine", Overrides::new()));
        }
        let mut names = vec!["Mine 2".to_owned()];
        if imports {
            let file = r#"{"format":"craft-keymap","version":1,"name":"New","overrides":{}}"#;
            assert_eq!(rig.import_json(file), Ok("New".to_owned()));
            names.push("New".to_owned());
        } else {
            submit_rename(&mut rig, "Renamed");
        }
        assert_eq!(set_names(&rig), names, "the user's Mine made way for the built-in one: imports: {imports}");
        submit_rename(&mut rig, "Renamed");
        assert!(rig.has("The set was not found"), "imports: {imports}");
        assert!(rig.has_role(Role::TEXT_INPUT, "Name:"), "the form stays open: imports: {imports}");
        assert_eq!(set_names(&rig), names, "imports: {imports}");
        assert_eq!(stored_save(&rig, "Mine 2"), Some(vec!["F2".to_owned()]), "imports: {imports}");
    }
}

/// An import at the set limit changes nothing unless a user set has to make way for a built-in.
#[trial]
fn an_import_refused_for_room_reports_a_set_that_made_way_for_a_new_built_in() {
    let others: Vec<String> = (1..MAX_SETS).map(|i| format!("Set {i}")).collect();
    let names: Vec<&str> = std::iter::once("Other").chain(others.iter().map(String::as_str)).collect();
    let mut rig = Rig::mac_with_sets(profiles_with(&names));
    let before = set_names(&rig);
    let active = rig.active_set();
    let file = r#"{"format":"craft-keymap","version":1,"name":"New","overrides":{}}"#;
    assert_eq!(rig.import_json(file), Err(ProfileError::TooMany));
    assert!(rig.has("There are too many sets"));
    assert_eq!(set_names(&rig), before);
    assert_eq!(rig.active_set(), active);
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)));

    rig.shared.borrow_mut().sets.as_mut().expect("the rig has sets").1.push(("Other", Overrides::new()));
    assert_eq!(rig.import_json("{}"), Err(ProfileError::WrongFormat));
    assert_eq!(set_names(&rig), before);
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)));

    assert_eq!(rig.import_json(file), Err(ProfileError::TooMany));
    assert!(!set_names(&rig).contains(&"Other".to_owned()), "the user's Other made way for the built-in one");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Changed)));
}

/// When the app takes the sets away or makes the dialog read-only, Escape closes the dialog.
#[trial]
fn escape_closes_the_dialog_when_the_sets_disappear_under_the_rename_form() {
    for read_only in [false, true] {
        let mut rig = Rig::mac_with_sets(profiles_with(&["Mine"]));
        rig.action("Rename…");
        assert!(rig.has_role(Role::TEXT_INPUT, "Name:"));
        if read_only {
            rig.shared.borrow_mut().options.editable = false;
        } else {
            rig.shared.borrow_mut().sets = None;
        }
        rig.fixture.idle(2);
        assert!(!rig.has_role(Role::TEXT_INPUT, "Name:"), "read_only: {read_only}");
        rig.press(Modifiers::NONE, Key::Escape);
        assert!(!rig.is_open(), "read_only: {read_only}");
    }
}

/// Rename with the name left as it was closes the form and reports no change.
#[trial]
fn rename_to_the_same_name_changes_nothing() {
    let mut rig = Rig::mac_with_sets(profiles_with(&["Mine"]));
    rig.action("Rename…");
    rig.click("Rename");
    assert!(!rig.has_role(Role::TEXT_INPUT, "Name:"));
    assert_eq!(set_names(&rig), ["Mine"]);
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Changed)));
}

/// The app takes the sets away under the question: Save and Don't Save leave the edit and say why, the import does not
/// start, and Cancel undoes the edit.
#[trial]
fn cancel_undoes_edits_when_sets_disappear_under_the_save_question() {
    for answer in ["Save", "Don't Save"] {
        let mut rig = Rig::mac_with_sets(profiles_with(&["Mine"]));
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        rig.action("Import…");
        rig.shared.borrow_mut().sets = None;
        rig.fixture.idle(2);
        assert!(rig.has("Save changes to “Mine”?"), "{answer}");
        rig.answer(answer);
        assert!(rig.has("The set was not found"), "{answer}");
        assert_eq!(rig.bindings("file.save"), ["F2"], "{answer}");
        assert!(!rig.has_outcome(|o| matches!(o, Outcome::Import { .. })), "{answer}");
        rig.click("Cancel");
        assert_eq!(rig.bindings("file.save"), ["Cmd+S"], "{answer}");
        assert!(rig.has_outcome(|o| matches!(o, Outcome::Cancel)), "{answer}");
    }
}

/// With no user set and no built-in, Don't Save goes back to the default shortcuts and the import starts.
#[trial]
fn dont_save_without_any_set_goes_back_to_the_defaults() {
    let mut rig = Rig::with_builtins(keymap(Platform::Mac), options(), Some((Profiles::default(), Vec::new())));
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("Import…");
    rig.answer("Don't Save");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Import { .. })));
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

/// Switching away from a set with unsaved edits asks to save them first, and the set row waits while the question is
/// open: Cancel keeps the set and its edits, Don't Save switches and leaves the set as stored, Save stores the edits
/// and switches. An unmodified set switches with no question.
#[trial]
fn switching_away_from_a_modified_set_asks_to_save_first() {
    let mut profiles = profiles_with(&["Mine", "Other"]);
    profiles.select("Mine", &builtins()).expect("Mine exists");
    let mut rig = Rig::mac_with_sets(profiles);
    let stored = |rig: &Rig| {
        let shared = rig.shared.borrow();
        shared.sets.as_ref().and_then(|(profiles, _)| profiles.sets().get("Mine").cloned()).expect("Mine is stored")
    };
    let question = "Save changes to “Mine”?";
    let edit = |rig: &mut Rig| {
        rig.click("Save: ⌘S");
        rig.press(Modifiers::NONE, Key::F2);
        assert_eq!(rig.bindings("file.save"), ["F2"]);
    };

    edit(&mut rig);
    rig.choose("Set:", "Other");
    assert!(rig.has(question), "a switch away from unsaved edits asks first");
    let select = rig.control("Set:", Role::COMBO_BOX);
    assert!(rig.fixture.tree().is_disabled_key(select.node), "the set row waits while the question is open");
    rig.click("Cancel");
    assert!(rig.is_open() && !rig.has(question), "Cancel answers the question and keeps the dialog");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    assert_eq!(rig.bindings("file.save"), ["F2"], "Cancel keeps the edits");

    rig.choose("Set:", "Other");
    rig.answer("Don't Save");
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert!(stored(&rig).is_empty(), "Don't Save leaves Mine as stored");

    rig.choose("Set:", "Mine");
    assert!(!rig.has("Save changes to “Other”?"), "an unmodified set switches with no question");
    assert_eq!(rig.active_set().as_deref(), Some("Mine"));
    edit(&mut rig);
    rig.choose("Set:", "Other");
    rig.answer("Save");
    assert_eq!(rig.active_set().as_deref(), Some("Other"));
    assert!(!stored(&rig).is_empty(), "Save stores the edits in Mine");
    assert_ne!(rig.bindings("file.save"), ["F2"], "Other has its own shortcuts");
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

/// Translated built-in labels are used for display and copy suggestions, but never replace the stored key.
#[trial]
fn builtin_set_labels_keep_the_profile_key() {
    let mut options = options();
    options.builtin_set_labels.insert("Fixture Defaults".into(), "Translated Defaults".into());
    let mut profiles = Profiles::default();
    profiles.select("Fixture Defaults", &builtins()).expect("built-in exists");
    let mut rig = Rig::new(keymap(Platform::Mac), options, Some(profiles));
    assert_eq!(rig.active_set().as_deref(), Some("Fixture Defaults"));
    rig.action("Summarize…");
    assert!(rig.outcomes().iter().any(|outcome| matches!(outcome, Outcome::Summary { name, text, html, .. } if
        name == "Fixture Defaults" && text.contains("Translated Defaults") && html.contains("Translated Defaults"))));
    rig.action("New Set…");
    rig.click("Create");
    assert_eq!(rig.active_set().as_deref(), Some("Translated Defaults Copy"));
}
