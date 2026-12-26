//! The Keyboard Shortcuts dialog on the dialog host.

use std::cell::RefCell;
use std::rc::Rc;

use craft_keymap::{Binding, CommandDef, CommandRef, Keymap, Overrides, Platform, Profiles, Scope, Scopes};
use craft_menu::shortcuts::{CellEdit, ClickCells, DialogState, HoldSetting, HostedShortcuts, Layout, ShortcutsDialog};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::{Fixture, trial};
use serde_json::json;

use super::fixture::{builtins, keymap, options};

/// A keyed dialog keys a command's shortcut cell `<key>.cell.<command key>`: a click on it records, and the recording
/// field, which holds key focus, carries the cell's key, so one key names the cell before and while it records.
#[trial]
fn a_shortcut_cell_is_keyed_and_its_recording_field_keeps_the_key() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap(Platform::Mac)).automation_key("shortcuts"));
    fixture.settle();
    let keyed = |fixture: &Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).expect("the node is on screen")
    };
    let idle = keyed(&fixture, "shortcuts.cell.file.save");
    fixture.click(&idle).settle();
    let recording = keyed(&fixture, "shortcuts.cell.file.save");
    assert_eq!(fixture.tree().focused_key(), recording.node, "the recording field under the cell's key holds key focus");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();

    // From the search field, a command found with no shortcut: its None cell records and takes the focus from the field
    // when it is clicked through its node.
    let search = keyed(&fixture, "shortcuts.search");
    fixture.click(&search).settle();
    fixture.type_text("Front");
    fixture.settle();
    // A script's click on the cell is the node's own action, as a screen reader's is.
    let none = keyed(&fixture, "shortcuts.cell.object.front");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &none).settle();
    let recording = keyed(&fixture, "shortcuts.cell.object.front");
    assert_eq!(fixture.tree().focused_key(), recording.node, "the recording field took the focus from the search field");
}

/// A command's row, its shortcut cell and the search field each show a hint under the pointer (LoopCraft's shortcut
/// cells said how to record one).
#[trial]
fn a_commands_row_its_cell_and_the_search_show_hints() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let seen: Rc<RefCell<Option<std::sync::Arc<str>>>> = Rc::new(RefCell::new(None));
    let read = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        *read.borrow_mut() = craft_ui::contract::tooltip::hovered_hint(ui.ctx());
    });
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap(Platform::Mac)).automation_key("shortcuts"));
    fixture.settle();
    for key in ["shortcuts.row.file.save", "shortcuts.cell.file.save", "shortcuts.search"] {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        let at = fixture.target(*node).expect("the node is on screen").center();
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).idle(1);
        assert!(seen.borrow().as_deref().is_some_and(|hint| !hint.is_empty()), "{key} shows a hint");
    }
}

/// A keyed dialog keys its footer buttons under its key, also while a cell records: a script presses OK as `<key>.ok`,
/// and that click answers OK. Guards against a footer with unkeyed buttons, which a script could not press after
/// assigning a key (FilmCraft's Close Gap shortcut, clicked through `shortcuts.ok`).
#[trial]
fn a_keyed_dialogs_footer_buttons_are_keyed_under_it_and_ok_answers() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap(Platform::Mac)).automation_key("shortcuts"));
    fixture.settle();
    let keyed = |fixture: &Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).expect("the node is on screen")
    };
    let _ = keyed(&fixture, "shortcuts.cancel");
    let cell = keyed(&fixture, "shortcuts.cell.file.save");
    fixture.click(&cell).settle();
    let _ = keyed(&fixture, "shortcuts.ok");
    let _ = keyed(&fixture, "shortcuts.cancel");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();

    let ok = keyed(&fixture, "shortcuts.ok");
    fixture.click(&ok).settle();
    let answer = host.borrow_mut().take::<HostedShortcuts>();
    assert!(matches!(answer, Some(DialogResult::Ok(_))), "a click on shortcuts.ok answers OK: {answer:?}");
}

/// The hosted dialog edits the keymap it was handed, which the app reads live while it is open, and leaves the app's
/// own as it was; a refused import changes nothing; OK hands the edited keymap back.
#[trial]
fn a_hosted_shortcuts_dialog_edits_its_own_keymap_and_hands_it_back_on_ok() {
    let save = CommandRef::parse_key("file.save").expect("a command key");
    let chord = Binding::parse("Cmd+Shift+J").expect("a chord");
    let app = keymap(Platform::Mac);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    let id = host.borrow_mut().open(HostedShortcuts::new(app.clone()).automation_key("shortcuts"));
    fixture.settle();
    let listed = host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.key);
    assert_eq!(listed.as_deref(), Some("shortcuts"), "the host lists the dialog under its key");

    let ctx = fixture.ctx().clone();
    for (field, value) in [("command", json!("file.save")), ("pressed", json!("Cmd+Shift+J")), ("assign", json!(true))] {
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{field}");
    }
    fixture.settle();
    let live = |host: &DialogHost| host.get::<HostedShortcuts>().is_some_and(|dialog| dialog.keymap().bindings(&save).contains(&chord));
    assert!(live(&host.borrow()), "the open dialog's keymap has the new key");
    assert!(!app.bindings(&save).contains(&chord), "the app's own keymap is as it was");

    let refused = host.borrow_mut().get_mut::<HostedShortcuts>().map(|dialog| dialog.import_text(&ctx, "not a shortcut set"));
    assert!(matches!(refused, Some(Err(_))), "a text that is no set is refused");
    assert!(live(&host.borrow()), "a refused import changes nothing");

    assert!(host.borrow_mut().confirm_by_id(&ctx, id), "OK answers");
    let answer = host.borrow_mut().take::<HostedShortcuts>();
    let Some(DialogResult::Ok(answer)) = answer else { panic!("OK hands the keymap back: {answer:?}") };
    assert!(answer.keymap.bindings(&save).contains(&chord), "the answer's keymap has the new key");
}

/// A list that assigns a shortcut and is then refused leaves the command's shortcuts as they were.
#[trial]
fn a_refused_list_leaves_the_shortcuts() {
    let save = CommandRef::parse_key("file.save").expect("a command key");
    let chord = Binding::parse("Cmd+Shift+J").expect("a chord");
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(HostedShortcuts::new(keymap(Platform::Mac)).automation_key("shortcuts"));
    let assigned = |host: &DialogHost| host.get::<HostedShortcuts>().expect("the dialog is open").keymap().bindings(&save).contains(&chord);
    let list = [("command", json!("file.save")), ("pressed", json!("Cmd+Shift+J")), ("assign", json!(true)), ("noSuchField", json!(1))]
        .map(|(field, value)| (field.to_owned(), value));
    let refused = host.set_json_fields(&ctx, id, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert!(!assigned(&host), "the shortcut is not assigned");
    assert_eq!(host.set_json_fields(&ctx, id, &list[..3]), Ok(()));
    assert!(assigned(&host), "the list without the refused field assigns it");
}

/// The shortcuts dialog on a host shown each pass, opened with the fixture catalog for the Mac under the key
/// `shortcuts`, and Save's cell clicked so it records; with the host, the fixture and the recording field.
fn recording_save() -> (Rc<RefCell<DialogHost>>, Fixture, craft_ui::testing::Target) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap(Platform::Mac)).automation_key("shortcuts"));
    fixture.settle();
    let cell = keyed(&fixture, "shortcuts.cell.file.save");
    fixture.click(&cell).settle();
    let recording = keyed(&fixture, "shortcuts.cell.file.save");
    assert_eq!(fixture.tree().focused_key(), recording.node, "Save's cell records");
    (host, fixture, recording)
}

/// The one node keyed `key`, on screen.
fn keyed(fixture: &Fixture, key: &str) -> craft_ui::testing::Target {
    let keyed = fixture.tree().find_key(key);
    let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
    fixture.target(*node).expect("the node is on screen")
}

/// Save's bindings in the open dialog's keymap.
fn save_bindings(host: &Rc<RefCell<DialogHost>>) -> Vec<Binding> {
    let save = CommandRef::parse_key("file.save").expect("a command key");
    host.borrow().get::<HostedShortcuts>().map(|dialog| dialog.keymap().bindings(&save).to_vec()).unwrap_or_default()
}

/// A recording cell under a dialog opened over the shortcuts dialog leaves Escape to the dialog on top and keeps
/// recording: once the top dialog is answered, the next key goes into the cell (production TextureCraft's
/// a_covered_shortcut_recorder_leaves_escape_to_the_top_dialog).
#[trial]
fn a_covered_recording_cell_leaves_escape_to_the_dialog_on_top_and_keeps_recording() {
    use craft_ui::dialog::{Alert, HostedAlert};
    let (host, mut fixture, recording) = recording_save();
    host.borrow_mut().open(HostedAlert::new(Alert::new("Reset the interface?", "Panels go back to their places.")));
    fixture.settle();
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(host.borrow_mut().take::<HostedAlert>().is_some(), "Escape answers the dialog on top");
    assert!(host.borrow().is_open::<HostedShortcuts>(), "the shortcuts dialog stays open");
    assert_eq!(fixture.tree().focused_key(), recording.node, "the covered cell is still recording");
    fixture.key(egui::Key::F11, egui::Modifiers::NONE).settle();
    let f11 = Binding::parse("F11").expect("a chord");
    assert!(save_bindings(&host).contains(&f11), "the next key goes into the cell");
}

/// A click on OK while a cell records closes the dialog with that click, and the recording records nothing: Save
/// keeps its shortcut (production TextureCraft's clicking_ok_while_recording_keeps_save_and_the_paint_gesture; the
/// paint-gesture half is the app's button routing).
#[trial]
fn ok_clicked_while_a_cell_records_closes_at_once_and_keeps_the_shortcut() {
    let (host, mut fixture, _) = recording_save();
    let before = save_bindings(&host);
    let ok = keyed(&fixture, "shortcuts.ok");
    fixture.click(&ok).settle();
    let answer = host.borrow_mut().take::<HostedShortcuts>();
    let Some(DialogResult::Ok(answer)) = answer else { panic!("one click on OK answers OK: {answer:?}") };
    let save = CommandRef::parse_key("file.save").expect("a command key");
    assert_eq!(answer.keymap.bindings(&save).to_vec(), before, "Save keeps its shortcut");
}

/// A dialog the app closes from elsewhere (a layout change, Reset UI, the control channel) while a cell records stops
/// recording: no stop holds the keys for the recorder and no text field has the keys, so the app's shortcuts and
/// native menu keys work again (production TextureCraft's closing_the_window_from_elsewhere_stops_waiting_for_a_key).
#[trial]
fn closing_the_dialog_from_elsewhere_while_a_cell_records_ends_the_recording() {
    use craft_ui::runtime::windows::WindowHost;
    let (host, mut fixture, recording) = recording_save();
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().cancel::<HostedShortcuts>(&ctx), "the app closes the dialog");
    fixture.settle();
    assert!(!host.borrow().is_open::<HostedShortcuts>());
    assert!(fixture.tree().find_key("shortcuts.cell.file.save").is_empty(), "the recording field is gone");
    assert_ne!(fixture.tree().focused_key(), recording.node, "nothing records");
    assert!(!WindowHost::of(&ctx).typing(), "no field has the keys, so the app's keys work again");
}

/// Reset All puts every shortcut of the open dialog back to its default, the app's own keymap waits for OK, and OK
/// hands back the defaults (production TextureCraft's the_shortcuts_page_has_editable_sections_a_reference_and_reset_all_to_default,
/// its edit and reset half).
#[trial]
fn reset_all_restores_the_defaults_in_the_dialog_and_ok_hands_them_back() {
    let (host, mut fixture, _) = recording_save();
    let defaults = keymap(Platform::Mac);
    let save = CommandRef::parse_key("file.save").expect("a command key");
    fixture.key(egui::Key::F11, egui::Modifiers::NONE).settle();
    assert_ne!(save_bindings(&host), defaults.bindings(&save), "the cell recorded F11");
    let reset = fixture.by_label("Reset All…").expect("Reset All… shows");
    fixture.click(&reset).settle();
    let confirm = fixture.by_label("Reset All").expect("Reset All asks first");
    fixture.click(&confirm).settle();
    assert_eq!(save_bindings(&host), defaults.bindings(&save), "Save is back to its default in the dialog");
    let ok = keyed(&fixture, "shortcuts.ok");
    fixture.click(&ok).settle();
    let Some(DialogResult::Ok(answer)) = host.borrow_mut().take::<HostedShortcuts>() else { panic!("OK answers") };
    assert_eq!(answer.keymap.bindings(&save), defaults.bindings(&save), "OK hands back the default");
}

/// Presses the one control keyed `shortcuts.<part>`.
fn press(fixture: &mut Fixture, part: &str) {
    let target = keyed(fixture, &format!("shortcuts.{part}"));
    fixture.click(&target).settle();
}

/// Each of `parts` names one control under the dialog's key.
fn keyed_parts(fixture: &Fixture, parts: &[&str]) {
    for part in parts {
        let _ = keyed(fixture, &format!("shortcuts.{part}"));
    }
}

/// No key names two controls of the window.
fn keys_are_unique(fixture: &Fixture) {
    let tree = fixture.tree();
    let mut keys: Vec<&str> = tree.keys().into_iter().filter_map(|node| tree.key_of(node)).collect();
    keys.sort_unstable();
    let twice: Vec<&&str> = keys.windows(2).filter_map(|pair| (pair[0] == pair[1]).then_some(&pair[0])).collect();
    assert!(twice.is_empty(), "keys that name two controls: {twice:?}");
}

/// The shortcuts dialog open on a host under the key `shortcuts`.
struct Keyed {
    host: Rc<RefCell<DialogHost>>,
    fixture: Fixture,
    id: craft_ui::dialog::DialogId,
}

/// Opens `dialog` under the key `shortcuts` in a room of `size`.
fn opened(dialog: HostedShortcuts, size: egui::Vec2) -> Keyed {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(size);
    let id = host.borrow_mut().open(dialog.automation_key("shortcuts"));
    fixture.settle();
    Keyed { host, fixture, id }
}

impl Keyed {
    /// Sets an automation field of the open dialog.
    fn set(&mut self, field: &str, value: serde_json::Value) {
        let ctx = self.fixture.ctx().clone();
        assert_eq!(self.host.borrow_mut().set_json_field(&ctx, self.id, field, value), Ok(()), "{field}");
        self.fixture.settle();
    }

    /// The bindings of a command in the open dialog's keymap.
    fn held(&self, command: &str) -> Vec<Binding> {
        let command = CommandRef::parse_key(command).expect("a command key");
        self.host.borrow().get::<HostedShortcuts>().map(|dialog| dialog.keymap().bindings(&command).to_vec()).unwrap_or_default()
    }
}

/// The detail pane's controls and its typed entry have keys under the dialog's, so a script can press them without
/// their translated words.
/// Over 1 s on a busy machine: each step clicks and settles the whole dialog in a debug build, and the pane has many controls to press.
#[trial]
fn the_detail_pane_and_typed_entry_are_keyed() {
    let mut dialog = opened(HostedShortcuts::new(keymap(Platform::Mac)), egui::vec2(1000.0, 700.0));
    dialog.set("command", json!("file.save"));
    let fixture = &mut dialog.fixture;
    keyed_parts(fixture, &["detail.replace.0", "detail.remove.0", "detail.new", "detail.typeMore", "detail.context"]);
    keyed_parts(fixture, &["detail.assign", "detail.useDefault", "detail.clear"]);
    keys_are_unique(fixture);

    // The button that records over a shortcut and the recorder in its place are one control.
    press(fixture, "detail.replace.0");
    let recorder = keyed(fixture, "shortcuts.detail.replace.0");
    assert_eq!(fixture.tree().focused_key(), recorder.node, "the recorder under the button's key has the keys");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();

    press(&mut dialog.fixture, "detail.clear");
    assert!(dialog.held("file.save").is_empty(), "Clear took the shortcuts away");
    press(&mut dialog.fixture, "detail.useDefault");
    assert!(!dialog.held("file.save").is_empty(), "Use Default put them back");

    press(&mut dialog.fixture, "detail.typeMore");
    keyed_parts(&dialog.fixture, &["detail.type"]);
    dialog.fixture.type_text("F9");
    dialog.fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    press(&mut dialog.fixture, "detail.assign");
    assert!(dialog.held("file.save").contains(&Binding::parse("F9").expect("a chord")), "Assign gave Save the typed shortcut");

    dialog.set("pressed", json!("L"));
    keyed_parts(&dialog.fixture, &["detail.shadow.0"]);
    dialog.set("pressed", json!("Cmd+E"));
    keyed_parts(&dialog.fixture, &["detail.holder.0"]);
}

/// The search by key and the drawn keyboard's toggles, button and holder links have keys under the dialog's.
/// Over 1 s on a busy machine: each step clicks and settles the whole dialog in a debug build, here with every keycap drawn.
#[trial]
fn the_search_by_key_and_the_drawn_keyboard_are_keyed() {
    let mut options = options();
    options.keyboard = true;
    let mut dialog = opened(HostedShortcuts::new(keymap(Platform::Mac)).options(options), egui::vec2(1400.0, 1000.0));
    dialog.set("command", json!("file.save"));

    press(&mut dialog.fixture, "searchKey");
    keyed_parts(&dialog.fixture, &["searchRecorder"]);
    press(&mut dialog.fixture, "searchKey");

    // A key and a modifier Save does not hold, so only the toggle and Assign to Selected can give it the chord.
    let chord = Binding::parse("Cmd+J").expect("a chord");
    let plain = Binding::parse("J").expect("a chord");
    assert!(!dialog.held("file.save").iter().any(|held| *held == chord || *held == plain), "the premise: Save has no J");
    press(&mut dialog.fixture, "key.J");
    keyed_parts(&dialog.fixture, &["assignKey", "mods.Cmd", "mods.Ctrl", "mods.Alt", "mods.Shift"]);
    keys_are_unique(&dialog.fixture);
    press(&mut dialog.fixture, "mods.Cmd");
    press(&mut dialog.fixture, "assignKey");
    let held = dialog.held("file.save");
    assert!(held.contains(&chord) && !held.contains(&plain), "Save got the clicked key with the toggled modifier: {held:?}");

    press(&mut dialog.fixture, "key.S");
    dialog.set("command", json!("file.export"));
    assert!(dialog.fixture.tree().find_key("shortcuts.detail.replace.1").is_empty(), "the premise: Export has one shortcut");
    press(&mut dialog.fixture, "keyHolder.0");
    keyed_parts(&dialog.fixture, &["detail.replace.1"]);
}

/// The conflict's answers, the message's and the link to the clashing commands have keys under the dialog's.
/// Over 1 s on a busy machine: each step clicks and settles the whole dialog in a debug build, and the answers are pressed one after another.
#[trial]
fn the_answers_to_a_conflict_and_its_message_are_keyed() {
    let mut dialog = opened(HostedShortcuts::new(keymap(Platform::Mac)), egui::vec2(1000.0, 700.0));
    dialog.set("command", json!("file.save"));

    dialog.set("replace", json!({"old": "Cmd+S", "new": "Cmd+E"}));
    keyed_parts(&dialog.fixture, &["conflict.takeIt", "conflict.takeAndGo", "conflict.keepBoth", "conflict.undo"]);
    keys_are_unique(&dialog.fixture);
    press(&mut dialog.fixture, "conflict.takeIt");
    assert!(dialog.held("file.export").is_empty(), "Take It moved the key");
    keyed_parts(&dialog.fixture, &["message.goToConflict", "message.undo"]);
    press(&mut dialog.fixture, "message.undo");
    assert!(!dialog.held("file.export").is_empty(), "the message's Undo gave it back");
    dialog.set("replace", json!({"old": "Cmd+S", "new": "Cmd+E"}));
    press(&mut dialog.fixture, "conflict.keepBoth");
    keyed_parts(&dialog.fixture, &["clashes"]);
}

/// The form for a new set and the three questions have keys under the dialog's.
/// Over 1 s on a busy machine: each step clicks and settles the whole dialog in a debug build, and the form and three questions open in turn.
#[trial]
fn the_set_form_and_the_questions_are_keyed() {
    let mut profiles = Profiles::default();
    for name in ["Mine", "Other"] {
        profiles.save_as(name, Overrides::new(), &builtins()).expect("a new set");
    }
    let mut dialog = opened(HostedShortcuts::new(keymap(Platform::Mac)).sets(profiles, builtins()), egui::vec2(1000.0, 700.0));
    // A change to the set, so Reset All can be pressed and leaving the set asks to save it.
    dialog.set("command", json!("file.save"));
    press(&mut dialog.fixture, "detail.clear");
    let fixture = &mut dialog.fixture;

    let new_set = fixture.by_label("New Set…").expect("New Set… shows");
    fixture.click(&new_set).settle();
    keyed_parts(fixture, &["setForm.name", "setForm.basedOn", "setForm.ok", "setForm.cancel"]);
    keys_are_unique(fixture);
    press(fixture, "setForm.cancel");
    assert!(fixture.tree().find_key("shortcuts.setForm.name").is_empty(), "Cancel closed the form");

    press(fixture, "delete");
    keyed_parts(fixture, &["prompt.delete", "prompt.cancel"]);
    press(fixture, "prompt.cancel");
    press(fixture, "resetAll");
    keyed_parts(fixture, &["prompt.resetAll"]);
    press(fixture, "prompt.cancel");
    let picker = fixture.by_role(Role::COMBO_BOX).into_iter().find(|node| fixture.tree().name_of(node.node) == Some("Set:"));
    fixture.click(&picker.expect("the set picker")).settle();
    let mine = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|entry| fixture.tree().name_of(entry.node) == Some("Mine"));
    fixture.click(&mine.expect("the other set")).settle();
    keyed_parts(fixture, &["prompt.save", "prompt.dontSave", "prompt.cancel"]);
    keys_are_unique(fixture);
}

/// A shortcut waiting in its cell has its two answers and the Accept button keyed under the dialog's key.
/// Over 1 s on a busy machine: each step clicks and settles the whole dialog in a debug build, from the first recording to the answer.
#[trial]
fn the_answers_to_a_waiting_shortcut_are_keyed() {
    let mut options = options();
    options.cell_edit = CellEdit::Pending;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1400.0, 1000.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap(Platform::Mac)).options(options).automation_key("shortcuts"));
    fixture.settle();
    press(&mut fixture, "cell.file.save");
    fixture.key(egui::Key::E, egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND).settle();
    keyed_parts(&fixture, &["pending.takeAndGo", "pending.undo", "accept"]);
    keys_are_unique(&fixture);
    press(&mut fixture, "pending.undo");
    assert!(fixture.tree().find_key("shortcuts.pending.undo").is_empty(), "Undo Changes dropped the waiting shortcut");
}

/// The command lists key their detail column's buttons as the detail pane does.
#[trial]
fn the_command_lists_buttons_are_keyed_as_the_detail_panes() {
    let mut options = options();
    options.layout = Layout::CommandLists;
    let mut state = DialogState::new();
    state.select(&CommandRef::from("file.save"));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap(Platform::Mac)).options(options).state(state).automation_key("shortcuts"));
    fixture.settle();
    keyed_parts(&fixture, &["detail.assign", "detail.remove", "detail.new", "detail.typeMore"]);
    keys_are_unique(&fixture);
}

/// The add buttons are keyed with the fixed word before the command: a command's id may end in that word, and its row's
/// key must not have the form of a button's.
#[trial]
fn the_add_buttons_are_keyed_before_the_command() {
    let ids = ["markers.add", "markers.addHold", "markers.addClick"];
    let catalog = ids.map(|id| CommandDef::new(id, id, Scope::app())).to_vec();
    let mut keymap = Keymap::new(catalog, Scopes::new(), Platform::Mac);
    let mut options = options();
    options.clicks = ClickCells::Column;
    let mut holds = HoldSetting::new(true, 0.5, 0.2..=2.0);
    let mut state = DialogState::new();
    let mut fixture = Fixture::new(move |ui| {
        ShortcutsDialog::new(&mut keymap).options(&options).holds(&mut holds).automation_key("shortcuts").show(ui, &mut state);
    });
    fixture.room(egui::vec2(1400.0, 1000.0));
    fixture.settle();
    keys_are_unique(&fixture);
    for part in ["add", "addHold", "addClick"] {
        for id in ids {
            keyed_parts(&fixture, &[&format!("{part}.{id}")]);
        }
    }
    press(&mut fixture, "add.markers.add");
    assert!(fixture.tree().find_key("shortcuts.add.markers.add").is_empty(), "the add button opened the cell's recorder");
    keyed_parts(&fixture, &["cell.markers.add", "row.markers.add"]);
}
