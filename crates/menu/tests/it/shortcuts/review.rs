//! The import review: its choices re-plan the import and reach the app, and it draws only the lines in view.

use std::collections::BTreeMap;

use craft_keymap::import::{MAX_SUGGESTIONS, kys};
use craft_keymap::{CommandRef, ForeignEntry, ForeignKey, ForeignSet, ImportOptions, Overrides, Platform, Profiles};
use craft_menu::shortcuts::{Layout, Outcome};
use craft_ui::contract::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::fixture::{Rig, keymap, options};

const HEAD: &str = "<photoshop-keyboard-shortcuts version=\"4\" filename=\"$$$/FileName/Presets/KeyboardCustomization/Mine=Mine\">";
const TAIL: &str = "</photoshop-keyboard-shortcuts>";

fn command(name: &str, keys: &str) -> String {
    format!("<command name=\"{name}\"><shortcut>{keys}</shortcut></command>")
}

fn set(commands: &[String]) -> ForeignSet {
    kys::read(&format!("{HEAD}{}{TAIL}", commands.concat())).expect("a set")
}

/// The command each foreign entry was matched to and the code each was given.
type Remembered = (BTreeMap<String, Option<CommandRef>>, BTreeMap<String, Option<String>>);

/// What the dialog last asked the app to keep.
fn answers(rig: &Rig) -> Option<Remembered> {
    rig.outcomes().into_iter().rev().find_map(|outcome| match outcome {
        Outcome::Remembered { targets, codes, .. } => Some((targets, codes)),
        _ => None,
    })
}

/// A set that matches Save, and two entries that match nothing.
fn review_rig() -> Rig {
    let mut km = keymap(Platform::Mac);
    let mut overrides = Overrides::new();
    overrides.insert("file.save", vec!["Cmd+Shift+S".into()]);
    km.set_overrides(overrides);
    let mut rig = Rig::new(km, options(), None);
    rig.review(set(&[command("Save", "Cmd+S"), command("Zorp", "Cmd+Q"), command("Blorp", "Cmd+J")]), ImportOptions::default());
    rig
}

/// Cancel Import closes the review in the command-list layout.
#[trial]
fn an_import_review_can_be_canceled_in_command_lists() {
    let mut rig = Rig::tuned(Platform::Mac, |options| options.layout = Layout::CommandLists);
    rig.review(set(&[command("Save", "Cmd+J")]), ImportOptions::default());
    assert!(rig.has("Cancel Import"));
    rig.click("Cancel Import");
    assert!(!rig.has("Cancel Import"));
}

/// Import in the command-list layout applies Save's shortcut, and Done returns to the lists.
#[trial]
fn an_import_in_command_lists_applies_the_shortcut_and_done_restores_the_lists() {
    let mut rig = Rig::tuned(Platform::Mac, |options| options.layout = Layout::CommandLists);
    assert!(rig.has_role(Role::LIST_ITEM, "Save"));
    rig.review(set(&[command("Save", "Cmd+J")]), ImportOptions::default());
    rig.click("Import");
    assert_eq!(rig.bindings("file.save"), ["Cmd+J"]);
    assert!(!rig.has_role(Role::LIST_ITEM, "Save"));
    rig.click("Done");
    assert!(rig.has_role(Role::LIST_ITEM, "Save"));
}

/// A read-only import review stays open and leaves the overrides unchanged when Import is clicked.
#[trial]
fn a_read_only_import_review_does_not_apply_the_shortcuts() {
    let mut rig = review_rig();
    let before = rig.shared.borrow().km.overrides().clone();
    rig.shared.borrow_mut().options.editable = false;
    rig.pass();
    let import = rig.named("Import", Role::BUTTON);
    assert!(rig.fixture.tree().is_disabled_key(import.node));
    rig.click("Import");
    assert_eq!(*rig.shared.borrow().km.overrides(), before);
    assert!(rig.has("Cancel Import"));
}

/// In a short window the review's buttons stand above the bars: the browsing header, which a review disables, gives
/// its room to the review.
#[trial]
fn a_review_in_a_short_window_keeps_its_buttons_above_the_bars() {
    let mut rig = review_rig();
    rig.fixture.window(egui::vec2(1000.0, 180.0));
    rig.fixture.settle();
    let bars = rig.find("Undo").rect.top();
    for label in ["Import", "Cancel Import"] {
        let button = rig.find(label).rect;
        assert!(button.top() >= 0.0 && button.bottom() <= bars, "{label} at {button:?} is not above the bars at {bars}");
    }
    assert!(!rig.has("Search by key"), "the browsing header is not shown during a review");

    rig.click("Cancel Import");
    assert!(rig.has("Search by key"), "Cancel Import, pressed in the short window, goes back to browsing");

    let mut rig = review_rig();
    rig.fixture.window(egui::vec2(1000.0, 180.0));
    rig.fixture.settle();
    let before = rig.bindings("file.save");
    rig.click("Import");
    let after = rig.bindings("file.save");
    assert!(after != before && after.iter().any(|b| b.ends_with("Cmd+S")), "Import, pressed in the short window, gives Save {after:?}");
}

/// Escape closes a review that opened over a New Set form first, and the form and its name stay for the next one.
#[trial]
fn escape_closes_a_review_before_the_set_form_under_it() {
    let mut rig = Rig::mac_with_sets(Profiles::default());
    rig.action("New Set…");
    rig.review(set(&[command("Save", "Cmd+J")]), ImportOptions::default());
    assert!(rig.has("Cancel Import"));
    rig.press(Modifiers::NONE, Key::Escape);
    assert!(!rig.has("Cancel Import"), "the review closes");
    assert!(rig.has_role(Role::TEXT_INPUT, "Name:"), "the form is still open");
    assert!(rig.is_open());
}

/// Only the lines in view are drawn: a review of several hundred entries holds a few include boxes, not one per entry.
#[trial]
fn a_large_review_draws_only_the_rows_in_view() {
    let commands: Vec<String> = (0..400).map(|i| command(&format!("Entry {i}"), "Cmd+K")).collect();
    let mut rig = Rig::new(keymap(Platform::Mac), options(), None);
    rig.review(set(&commands), ImportOptions::default());
    let drawn = rig.names_with(Role::CHECK_BOX, "").len();
    assert!(drawn > 0, "the lines in view carry include boxes");
    assert!(drawn < 100, "{drawn} include boxes drawn for 400 entries");
}

#[trial]
fn a_large_review_reports_suggestion_limits_separately_from_truncated_input() {
    let commands: Vec<String> = (0..MAX_SUGGESTIONS + 3).map(|i| command(&format!("Foreign command {i}"), "Cmd+K")).collect();
    let import_options = ImportOptions { suggest: true, ..ImportOptions::default() };
    let mut rig = Rig::new(keymap(Platform::Mac), options(), None);
    rig.review(set(&commands), import_options.clone());
    let counts = "0 commands will change · 203 items not matched · 3 entries beyond the suggestion limit";
    assert!(rig.has(counts));
    rig.click("Cancel Import");

    rig.review(set(&commands).with_truncated(1), import_options);
    assert!(rig.has(&format!("{counts} · 1 entry cut at a limit")));
}

/// Start, include and a picked target re-plan the import; a pick and No equivalent reach the app.
#[trial]
fn review_choices_replan_the_import() {
    let mut rig = review_rig();
    assert!(rig.has("Will change (1)"), "Save's own shortcut differs from the current one");

    // The start changes what the import is applied over, not which entries it takes, as in the production app.
    rig.click("Defaults");
    assert!(rig.has("Will change (1)"), "from the defaults Save still takes the set's key");
    rig.click("Current shortcuts");
    assert!(rig.has("Will change (1)"));

    rig.click("Include: Save");
    assert!(!rig.has("Will change (1)"), "a left-out entry is not imported");
    assert!(rig.has("Skipped (1)"), "and is listed as skipped");
    rig.click("Include: Save");
    assert!(rig.has("Will change (1)"));

    rig.choose("Command for Zorp", "Export…");
    assert!(rig.has("Will change (2)"), "the picked command takes Zorp's key");
    let (targets, _) = answers(&rig).expect("the pick is reported");
    assert_eq!(targets.get("zorp"), Some(&Some(CommandRef::from("file.export"))));

    rig.choose("Command for Blorp", "No equivalent");
    let (targets, _) = answers(&rig).expect("the answer is reported");
    assert_eq!(targets.get("blorp"), Some(&None), "No equivalent is kept as an answer");
    assert!(rig.has("Will change (2)"), "and imports nothing");
}

/// A key code both entries leave undecided is answered by recording a key or by No equivalent.
#[trial]
fn an_undecided_key_code_is_answered_by_recording_or_no_equivalent() {
    let coded = |name: &str| ForeignEntry::new(None, [name]).with_key(ForeignKey::code(None, "931", Some(931), None));
    let mut rig = Rig::new(keymap(Platform::Mac), options(), None);
    rig.review(ForeignSet::new(vec![coded("Save"), coded("Export")]), ImportOptions::default());
    assert!(rig.has("key:931 · Save, Export"), "the code is listed once with its entries");
    assert!(rig.has("Unreadable (2)"));

    rig.click("Record a key: key:931");
    rig.press(Modifiers::SHIFT, Key::ShiftLeft);
    assert!(rig.has("Unreadable (2)"), "a modifier press waits for the key");
    assert!(answers(&rig).is_none());

    rig.press(Modifiers::NONE, Key::K);
    assert!(!rig.has("Unreadable (2)"), "the entries are readable once the code is answered");
    let (_, codes) = answers(&rig).expect("the answer is reported");
    assert_eq!(codes.get("key:931"), Some(&Some("K".to_owned())));

    rig.click("Record a key: key:931");
    rig.press(Modifiers::NONE, Key::Escape);
    assert!(rig.is_open(), "Escape stops the recording, not the dialog");
    assert!(!rig.shared.borrow().state.is_recording());
    let (_, codes) = answers(&rig).expect("the answer is kept");
    assert_eq!(codes.get("key:931"), Some(&Some("K".to_owned())));

    rig.click("No equivalent");
    let (_, codes) = answers(&rig).expect("the answer is reported");
    assert_eq!(codes.get("key:931"), Some(&None));
}
