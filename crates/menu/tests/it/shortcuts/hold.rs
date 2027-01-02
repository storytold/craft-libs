//! Hold shortcuts in the dialog: the switch, the Hold column, and what Cancel and OK leave of the setting.

use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_keymap::{Binding, CommandRef, Overrides, Platform, Policy, Profiles};
use craft_menu::shortcuts::{HoldSetting, Outcome};
use craft_ui::contract::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::fixture::{self, Rig};

/// The setting a trial starts from, at a delay inside its range.
fn setting(on: bool) -> HoldSetting {
    HoldSetting::new(on, 0.5, 0.2..=2.0)
}

/// A host whose numbers are written as in `en-US`, so the delay field reads `1.5` whatever the region of the
/// machine that runs the trial.
fn decimal_point() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// The hold texts the keymap's overrides hold for the command `key`.
fn holds_of(rig: &Rig, key: &str) -> Vec<String> {
    let shared = rig.shared.borrow();
    shared.km.overrides().get(key).map(|texts| texts.iter().filter(|t| t.starts_with("Hold ")).cloned().collect()).unwrap_or_default()
}

/// Whether the message under the table says `part`.
fn says(rig: &Rig, part: &str) -> bool {
    [Role::STATUS, Role::ALERT].into_iter().any(|role| !rig.names_with(role, part).is_empty())
}

#[trial]
fn the_hold_column_records_a_hold_and_cancel_restores_the_setting() {
    let mut rig = Rig::with_holds(fixture::keymap(Platform::Mac), fixture::options(), setting(false));
    rig.fixture.host(decimal_point());
    assert!(!rig.has("Add a hold shortcut to Save"), "no Hold column while holds are off");

    rig.click("Hold Shortcuts");
    assert!(rig.shared.borrow().holds.as_ref().is_some_and(|h| h.on), "the switch turns the setting on");
    assert!(rig.shared.borrow().km.holds(), "and the keymap's holds with it");
    assert!(rig.has("Add a hold shortcut to Save"), "the Hold column shows");

    rig.click("Add a hold shortcut to Save");
    rig.press(Modifiers::NONE, Key::K);
    assert_eq!(holds_of(&rig, "file.save"), ["Hold K"], "a letter recorded in the hold cell is a hold");

    rig.click("Add a hold shortcut to Save");
    rig.press(Modifiers::COMMAND, Key::K);
    assert_eq!(holds_of(&rig, "file.save"), ["Hold K"], "Cmd+K cannot be held, so nothing is written");
    assert!(says(&rig, "optional Shift and Alt"), "the refusal gives the supported modifiers under the table");

    rig.click("Add a hold shortcut to Save");
    rig.press(Modifiers::ALT | Modifiers::SHIFT, Key::J);
    assert!(
        holds_of(&rig, "file.save").iter().any(|binding| binding == "Hold Alt+Shift+J"),
        "a hold recorded in the dialog keeps both the Alt and Shift modifiers"
    );

    let field = rig.find("Hold delay (seconds):");
    rig.fixture.click(&field);
    rig.press(Modifiers::COMMAND, Key::A);
    rig.fixture.type_text("1.5");
    rig.press(Modifiers::NONE, Key::Enter);
    assert_eq!(rig.shared.borrow().holds.as_ref().map(|h| h.delay), Some(1.5), "the delay field edits the setting");

    rig.click("Cancel");
    {
        let shared = rig.shared.borrow();
        assert_eq!(shared.holds, Some(setting(false)), "Cancel puts the setting back, on and delay");
        assert!(!shared.km.holds(), "and the keymap's holds");
        assert!(shared.km.overrides().get("file.save").is_none(), "and drops the hold");
        assert!(shared.outcomes.iter().any(|o| matches!(o, Outcome::Cancel)), "the dialog closed with Cancel");
    }

    let mut rig = Rig::with_holds(fixture::keymap(Platform::Mac), fixture::options(), setting(false));
    rig.click("Hold Shortcuts");
    rig.click("OK");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)), "the dialog closed with OK");
    assert!(rig.shared.borrow().holds.as_ref().is_some_and(|h| h.on), "OK leaves the edited setting for the app to save");
    assert!(rig.shared.borrow().km.holds(), "and the keymap's holds as the setting says");
}

/// Escape after Save keeps the shortcut in the stored set and puts the hold setting, which is no part of a set, back as
/// it was when the dialog opened.
#[trial]
fn escape_after_save_keeps_the_set_and_restores_the_hold_setting() {
    let mut profiles = Profiles::default();
    profiles.save_as("Mine", Overrides::new(), &fixture::builtins()).expect("room for a set");
    let mut rig = Rig::mac_with_sets_and_holds(profiles, setting(false));
    rig.click("Hold Shortcuts");
    rig.click("Save: ⌘S");
    rig.press(Modifiers::NONE, Key::F2);
    rig.action("Save");
    assert!(rig.shared.borrow().holds.as_ref().is_some_and(|h| h.on), "Save leaves the switch on");
    rig.press(Modifiers::NONE, Key::Escape);
    assert!(!rig.is_open());
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)) && !rig.has_outcome(|o| matches!(o, Outcome::Cancel)));
    assert_eq!(rig.bindings("file.save"), ["F2"]);
    let shared = rig.shared.borrow();
    let stored = shared.sets.as_ref().and_then(|(p, _)| p.sets().get("Mine")).and_then(|set| set.get("file.save"));
    assert_eq!(stored.map(<[String]>::to_vec), Some(vec!["F2".to_owned()]), "the set keeps what Save stored");
    assert_eq!(shared.holds, Some(setting(false)), "the hold setting goes back");
    assert!(!shared.km.holds(), "and the keymap's holds with it");
}

/// The row cache is keyed on the overrides, which the switch does not change: the rows follow the switch all the
/// same.
#[trial]
fn toggling_holds_rebuilds_the_rows_and_the_keymap_view() {
    let mut km = fixture::keymap(Platform::Mac);
    km.set_holds(true);
    km.assign(&CommandRef::from("file.save"), Binding::parse("Hold K").expect("a hold"), Policy::Keep).expect("assigns");
    let mut rig = Rig::with_holds(km, fixture::options(), setting(true));
    assert!(rig.has("Save: Hold K"), "the hold shows in Save's row");

    rig.click("Hold Shortcuts");
    assert!(!rig.has("Save: Hold K"), "switched off, the row shows no hold");

    rig.click("Hold Shortcuts");
    assert!(rig.has("Save: Hold K"), "switched on again, the hold is back");
}

/// A read-only dialog shows the hold setting and does not change it.
#[trial]
fn a_read_only_dialog_keeps_the_hold_setting() {
    let mut rig = Rig::with_holds(fixture::keymap(Platform::Mac), fixture::options().with(|o| o.editable = false), setting(true));
    let switch = rig.named("Hold Shortcuts", Role::SWITCH);
    assert!(rig.fixture.tree().is_disabled_key(switch.node));
    let delay = rig.find("Hold delay (seconds):");
    assert!(rig.fixture.tree().is_disabled_key(delay.node));
    rig.click("Hold Shortcuts");
    let shared = rig.shared.borrow();
    assert_eq!(shared.holds, Some(setting(true)));
    assert!(shared.km.holds());
}

#[trial]
fn the_hold_column_explains_why_it_refuses_backtick() {
    let mut rig = Rig::with_holds(fixture::keymap(Platform::Mac), fixture::options(), setting(true));
    rig.click("Add a hold shortcut to Save");
    rig.press(Modifiers::NONE, Key::Backtick);
    assert!(holds_of(&rig, "file.save").is_empty(), "Backtick is not recorded as a hold shortcut");
    assert!(says(&rig, "except Backtick"), "the refusal names the excluded punctuation key");
}

/// A saved hold the keymap cannot bind is listed with the saved shortcuts that could not be used.
#[trial]
fn a_saved_hold_that_cannot_be_held_is_listed() {
    let mut saved = Overrides::new();
    saved.insert("file.save", vec!["Hold F1".into()]);
    let mut rig = Rig::with_holds(fixture::keymap(Platform::Mac).with_overrides(saved), fixture::options(), setting(true));
    rig.click("1 saved shortcut could not be used");
    assert!(rig.has("file.save: “Hold F1” cannot be used as a hold shortcut for this command"), "the list names the command and the hold");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"], "Save keeps its default shortcut");
    assert_eq!(holds_of(&rig, "file.save"), ["Hold F1"], "the saved hold stays in the overrides");
}

#[trial]
fn replacing_a_hold_in_the_detail_pane_records_another_hold() {
    let command = CommandRef::from("file.save");
    let mut km = fixture::keymap(Platform::Mac);
    km.set_holds(true);
    km.assign(&command, Binding::parse("Hold K").unwrap(), Policy::Keep).unwrap();
    let mut options = fixture::options();
    options.double_press = true;
    let mut rig = Rig::with_holds(km, options, setting(true));
    rig.shared.borrow_mut().state.select(&command);
    rig.pass();

    rig.click("Replace Hold K for Save");
    {
        let shared = rig.shared.borrow();
        assert_eq!(shared.state.snapshot(&shared.km).unwrap().recording_hold, Some(command));
    }
    rig.press(Modifiers::NONE, Key::J);
    assert_eq!(holds_of(&rig, "file.save"), ["Hold J"]);
}
