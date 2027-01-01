//! The Customize Keyboard layout: each change is applied at once and Escape closes without rolling back.

use craft_keymap::{Binding, CommandDef, CommandRef, Keymap, Platform, Scope, Scopes, Trigger};
use craft_menu::shortcuts::{Area, DialogState, Layout, Outcome, ShortcutsDialog};
use craft_theme::Size;
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::ThemeScope;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use serde_json::json;

use super::fixture::{Rig, keymap, options};

/// Records `key` with the command modifier in the New Shortcut field.
fn record(rig: &mut Rig, key: Key) {
    rig.click("New shortcut: None");
    rig.press(Modifiers::COMMAND, key);
}

/// The line under the New Shortcut field names every command that Assign takes the shortcut from.
#[trial]
fn the_line_under_the_field_names_every_holder() {
    let command = |id: &str, label: &str, folder: &str| {
        CommandDef::new(id, label, Scope::app())
            .with_path(["File", folder, label].map(str::to_owned).to_vec())
            .with_default(Binding::parse("Cmd+J").unwrap())
    };
    let catalog = vec![
        command("script.print", "Run", "Print"),
        command("script.web", "Run", "Web"),
        command("file.place", "Place", "Import"),
        CommandDef::new("file.save", "Save", Scope::app()),
    ];
    let mut options = options();
    options.layout = Layout::CommandLists;
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), options, None);
    rig.click("Save");
    record(&mut rig, Key::J);
    let line = "Now used by File › Print › Run, File › Web › Run, Place";
    let texts: Vec<_> = rig.fixture.texts().iter().map(|run| run.text.to_string()).collect();
    assert!(texts.iter().any(|text| text == line), "{texts:?}");

    rig.click("Assign");
    for id in ["script.print", "script.web", "file.place"] {
        assert!(rig.bindings(id).is_empty(), "the shortcut is taken from {id}");
    }
}

/// The text the dialog shows that starts with `start`.
fn line(rig: &Rig, start: &str) -> String {
    let texts: Vec<_> = rig.fixture.texts().iter().map(|run| run.text.to_string()).collect();
    texts.iter().find(|text| text.starts_with(start)).cloned().unwrap_or_else(|| panic!("{start} in {texts:?}"))
}

/// The line names the selected command when it is the only one with the shortcut.
#[trial]
fn the_line_under_the_field_names_the_selected_command_when_it_already_holds_the_shortcut() {
    let mut rig = Rig::tuned(Platform::Mac, |options| options.layout = Layout::CommandLists);
    rig.click("Save");
    record(&mut rig, Key::S);
    assert_eq!(line(&rig, "Now used by"), "Now used by Save");
}

/// On Windows a recorded Ctrl shortcut is the one a default writes as `Ctrl+J`, so Assign does not add it again.
#[trial]
fn a_recorded_windows_ctrl_shortcut_matches_the_selected_commands_ctrl_default() {
    let save = CommandDef::new("file.save", "Save", Scope::app()).with_default(Binding::parse("Ctrl+J").expect("a chord"));
    let mut options = options();
    options.layout = Layout::CommandLists;
    let mut rig = Rig::new(Keymap::new(vec![save], Scopes::new(), Platform::Windows), options, None);
    rig.click("Save");
    rig.click("New shortcut: None");
    rig.press(Modifiers::CTRL | Modifiers::COMMAND, Key::J);

    assert_eq!(line(&rig, "Now used by"), "Now used by Save");
    let assign = rig.named("Assign", Role::BUTTON);
    assert!(rig.fixture.tree().is_disabled_key(assign.node));
}

/// Two commands that share a default in one scope do not both answer it: the line names the other one without saying
/// that both work.
#[trial]
fn the_line_under_the_field_names_a_command_that_shares_the_default() {
    let command = |id: &str, label: &str| CommandDef::new(id, label, Scope::app()).with_default(Binding::parse("Cmd+J").unwrap());
    let catalog = vec![command("file.place", "Place"), command("file.link", "Link")];
    let mut options = options();
    options.layout = Layout::CommandLists;
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), options, None);
    rig.click("Link");
    record(&mut rig, Key::J);
    assert_eq!(line(&rig, "Now used by"), "Now used by Place");
}

/// The line under the New Shortcut field names a command that has the shortcut in another scope, where both work, and
/// Assign leaves the shortcut to it.
#[trial]
fn the_line_under_the_field_names_a_holder_of_another_scope() {
    let mut rig = Rig::tuned(Platform::Mac, |options| options.layout = Layout::CommandLists);
    rig.click("Bring to Front");
    record(&mut rig, Key::B);
    assert_eq!(line(&rig, "Now used by"), "Now used by Bold (Text, both work)");
    rig.click("Assign");
    assert_eq!(rig.bindings("type.bold"), ["Text: Cmd+B"], "Bold keeps the shortcut");

    record(&mut rig, Key::J);
    assert_eq!(line(&rig, "Not used"), "Not used by any command");
}

/// In the Commands list, rows of one label show the menus of their commands and have them as their description. A label
/// that one row has stands alone.
#[trial]
fn rows_of_one_label_show_their_menus_in_the_commands_list() {
    let command = |id: &str, path: &[&str]| {
        CommandDef::new(id, path[path.len() - 1], Scope::app()).with_path(path.iter().map(|part| (*part).to_owned()).collect())
    };
    let catalog = vec![
        command("script.print", &["File", "Print", "Run"]),
        command("script.web", &["File", "Web", "Run"]),
        command("file.place", &["File", "Import", "Place"]),
        CommandDef::new("page.reload", "Reload", Scope::app()),
        CommandDef::new("window.reload", "Reload", Scope::app()),
    ];
    let mut options = options();
    options.layout = Layout::CommandLists;
    let rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), options, None);
    let texts: Vec<_> = rig.fixture.texts().iter().map(|run| run.text.to_string()).collect();
    for menus in ["File › Print", "File › Web"] {
        assert!(texts.iter().any(|text| text == menus), "{menus} in {texts:?}");
    }
    assert!(!texts.iter().any(|text| text == "File › Import"), "{texts:?}");
    let described = |label: &str| rig.descriptions(Role::LIST_ITEM, label);
    assert_eq!(described("Run"), ["File › Print", "File › Web"]);
    assert_eq!(described("Place"), [""]);
    assert_eq!(described("Reload"), ["", ""]);
    let place_height = rig.named("Place", Role::LIST_ITEM).rect.height();
    let tree = rig.fixture.tree();
    for row in rig.fixture.by_role(Role::LIST_ITEM).into_iter().filter(|row| tree.name_of(row.node) == Some("Reload")) {
        assert_eq!(row.rect.height(), place_height, "a row without menus takes one line");
    }
}

/// The bindings of Bring to Front, compared as bindings rather than as their text.
fn keys(rig: &Rig) -> Vec<Binding> {
    rig.shared.borrow().km.bindings(&CommandRef::from("object.front")).to_vec()
}

#[trial]
fn remove_identifies_the_retained_shortcut_that_blocks_saving() {
    let context = "Text".repeat(16);
    let trigger = Trigger::parse("Cmd+Ctrl+Alt+Shift+IntlBackslash Cmd+Ctrl+Alt+Shift+IntlBackslash").unwrap();
    let retained = Binding::in_scope(trigger, Scope::new(&context).unwrap());
    let command =
        CommandDef::new("text.save", "Save Text", Scope::app()).with_default(retained.clone()).with_default(Binding::parse("Cmd+S").unwrap());
    let keymap = Keymap::new(vec![command], Scopes::new().with_context(&context), Platform::Mac);
    let mut options = options();
    options.layout = Layout::CommandLists;
    let mut rig = Rig::new(keymap, options, None);

    rig.click("Save Text");
    rig.click("⌘S");
    rig.click("Remove");
    assert_eq!(rig.bindings("text.save"), [retained.to_string(), "Cmd+S".into()]);
    assert!([Role::STATUS, Role::ALERT].into_iter().any(|role| !rig.names_with(role, "for Save Text cannot be saved").is_empty()));
}

/// The controls named Undo, of any role.
fn undos(rig: &Rig) -> usize {
    [Role::BUTTON, Role::LINK].into_iter().flat_map(|role| rig.names_with(role, "Undo")).filter(|name| name == "Undo").count()
}

/// By default a reassignment's message offers its own Undo: beside the footer's in the table layout, alone in the
/// command lists, whose footer has none.
#[trial]
fn a_reassignment_offers_the_messages_undo_beside_the_footers_by_default() {
    let mut rig = Rig::mac();
    rig.set_json_field("command", json!("file.save")).unwrap();
    rig.set_json_field("replace", json!({"old": "Cmd+S", "new": "Cmd+E"})).unwrap();
    rig.click("Take It");
    assert_eq!(undos(&rig), 2, "the message offers Undo beside the footer's");

    let mut rig = Rig::tuned(Platform::Mac, |options| options.layout = Layout::CommandLists);
    rig.click("Bring to Front");
    record(&mut rig, Key::E);
    rig.click("Assign");
    assert_eq!(undos(&rig), 1, "the command lists' message offers its Undo");
}

/// A dialog that turns read-only offers no Undo, also under `single_undo`, and the undo and redo keys leave the shortcuts
/// as they are until the dialog can be edited again.
#[trial]
fn a_read_only_dialog_undoes_and_redoes_nothing() {
    for single_undo in [false, true] {
        let mut rig = Rig::tuned(Platform::Mac, |options| options.single_undo = single_undo);
        let editable = |rig: &mut Rig, on: bool| {
            rig.shared.borrow_mut().options.editable = on;
            rig.pass();
        };
        rig.set_json_field("command", json!("file.save")).unwrap();
        rig.set_json_field("replace", json!({"old": "Cmd+S", "new": "Cmd+E"})).unwrap();
        rig.click("Take It");

        editable(&mut rig, false);
        assert_eq!(undos(&rig), 0, "single_undo: {single_undo}");
        rig.press(Modifiers::COMMAND, Key::Z);
        assert_eq!(rig.bindings("file.save"), ["Cmd+E"], "single_undo: {single_undo}");

        editable(&mut rig, true);
        rig.press(Modifiers::COMMAND, Key::Z);
        assert_eq!(rig.bindings("file.save"), ["Cmd+S"], "single_undo: {single_undo}");

        editable(&mut rig, false);
        rig.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        assert_eq!(rig.bindings("file.save"), ["Cmd+S"], "single_undo: {single_undo}");
    }
}

/// Under `single_undo` a reassignment is taken back by one Undo: the footer's where the dialog has one, else the
/// message's own.
#[trial]
fn a_reassignment_offers_one_undo_the_footers_or_else_the_messages() {
    let mut rig = Rig::tuned(Platform::Mac, |options| options.single_undo = true);
    rig.set_json_field("command", json!("file.save")).unwrap();
    rig.set_json_field("replace", json!({"old": "Cmd+S", "new": "Cmd+E"})).unwrap();
    rig.click("Take It");
    assert_eq!(undos(&rig), 1, "beside the footer's Undo the message offers none");

    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.layout = Layout::CommandLists;
        options.single_undo = true;
    });
    rig.click("Bring to Front");
    record(&mut rig, Key::E);
    rig.click("Assign");
    assert!(rig.bindings("file.export").is_empty(), "the chord is taken from its holder");
    assert_eq!(undos(&rig), 1, "with no footer Undo the message offers its own");
    rig.click("Undo");
    assert!(rig.bindings("object.front").is_empty(), "Undo takes the chord back");
    assert!(!rig.bindings("file.export").is_empty(), "and gives it to its holder again");
}

/// Production applies each change at once and has no Cancel: an Escape that rolled back would silently lose them.
#[trial]
fn command_lists_assign_remove_and_close_apply_each_change_at_once() {
    let mut rig = Rig::tuned(Platform::Mac, |options| options.layout = Layout::CommandLists);
    rig.click("Bring to Front");
    record(&mut rig, Key::E);
    let snapshot = {
        let shared = rig.shared.borrow();
        shared.state.snapshot(&shared.km)
    }
    .expect("the dialog has shown");
    assert_eq!(snapshot.selected, Some(CommandRef::from("object.front")));
    assert_eq!(snapshot.holders, [CommandRef::from("file.export")], "the chord's holder is reported");
    assert!(snapshot.pressed.is_some(), "the field holds the chord");
    assert!(rig.bindings("object.front").is_empty());

    rig.click("Assign");
    assert_eq!(rig.bindings("object.front").len(), 1, "Assign gives the command the chord");
    assert!(rig.bindings("file.export").is_empty(), "the chord is taken from its holder");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Changed)), "Assign reports Changed");

    record(&mut rig, Key::J);
    rig.click("Assign");
    assert_eq!(rig.bindings("object.front").len(), 2);

    let both = keys(&rig);
    let changes = rig.outcomes().iter().filter(|o| matches!(o, Outcome::Changed)).count();
    rig.click("⌘E");
    rig.click("Remove");
    let left = keys(&rig);
    assert_eq!(left, [both[1].clone()], "Remove takes away the picked key only");
    let after = rig.outcomes().iter().filter(|o| matches!(o, Outcome::Changed)).count();
    assert!(after > changes, "Remove reports Changed");

    rig.press(Modifiers::NONE, Key::Escape);
    assert!(!rig.is_open(), "Escape closes the dialog");
    assert!(rig.has_outcome(|o| matches!(o, Outcome::Ok)), "Escape closes as OK");
    assert!(!rig.has_outcome(|o| matches!(o, Outcome::Cancel)), "there is no Cancel");
    assert_eq!(keys(&rig), left, "the keymap keeps the edits");
    assert!(rig.bindings("file.export").is_empty(), "the taken chord is not given back");
}

/// A long Categories list must not take the room the Commands list needs: in a dialog of ordinary height a command row
/// still shows above the footer.
#[trial]
fn commands_keep_room_beside_a_long_categories_list() {
    let rig = Rig::tuned(Platform::Mac, |options| {
        options.layout = Layout::CommandLists;
        options.own_areas = true;
        options.size = Some(egui::vec2(640.0, 460.0));
        options.areas = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L"].map(|name| Area::new(name, name, |_| true)).to_vec();
    });
    let row = rig.find("Bring to Front").center();
    let footer = rig.find("Reset All…").center();
    assert!(row.y < footer.y, "the command row ({row:?}) sits above the footer ({footer:?})");
    // The capped list scrolls: the arrow keys still reach its last entry.
    let mut rig = rig;
    rig.click("A");
    for _ in 0..11 {
        rig.press(Modifiers::NONE, Key::ArrowDown);
    }
    let area = {
        let shared = rig.shared.borrow();
        shared.state.snapshot(&shared.km).expect("the dialog has shown").area
    };
    assert_eq!(area, "L", "the last Categories entry is reachable");
}

/// In a compact area of a comfortable window, the Categories list keeps the height it has in a window that is compact
/// everywhere.
#[trial]
fn the_categories_list_counts_its_rows_in_the_area_the_dialog_is_in() {
    let list_height = |area: Size, window: Size| {
        let (mut km, mut state, mut options) = (keymap(Platform::Mac), DialogState::new(), options());
        options.layout = Layout::CommandLists;
        options.own_areas = true;
        options.size = Some(egui::vec2(640.0, 660.0));
        options.areas = [["A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8"], ["B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8"]]
            .into_iter()
            .chain([["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8"], ["D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8"]])
            .flatten()
            .map(|name| Area::new(name, name, |_| true))
            .collect();
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().theme(ThemeScope::new().density(area)).fill().show(ui, |ui, _| {
                ShortcutsDialog::new(&mut km).options(&options).show(ui, &mut state);
            });
        });
        fixture.density(window).room(egui::vec2(1000.0, 760.0)).settle();
        let top = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect.top();
        top("Bring to Front") - top("A1")
    };
    let (shown, wanted) = (list_height(Size::Compact, Size::Comfortable), list_height(Size::Compact, Size::Compact));
    assert!((shown - wanted).abs() <= 1.5, "a compact area in a comfortable window: {shown}, not {wanted}");
}
