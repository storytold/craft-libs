//! The Keyboard Shortcuts dialog on the dialog host.

use std::cell::RefCell;
use std::rc::Rc;

use craft_keymap::{Binding, CommandRef, Platform};
use craft_menu::shortcuts::{HostedShortcuts, Options};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::{Fixture, focus::AccessActionKind, trial};
use serde_json::json;

use super::fixture::keymap;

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

#[trial]
fn an_idle_editable_shortcut_table_explains_replacing_and_adding() {
    let has_hint = |fixture: &Fixture| {
        let tree = fixture.tree();
        tree.keys().into_iter().any(|key| tree.name_of(key) == Some("Click a shortcut to replace it. Use + to add another."))
    };
    for editable in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(egui::vec2(1000.0, 700.0));
        let options = Options::default().with(|options| options.editable = editable);
        host.borrow_mut().open(HostedShortcuts::new(keymap(Platform::Windows)).options(options).automation_key("shortcuts"));
        fixture.settle();
        assert_eq!(has_hint(&fixture), editable, "only the editable table explains editing");
        if !editable {
            continue;
        }

        for key in [egui::Key::Enter, egui::Key::Space] {
            let cell = fixture.tree().find_key("shortcuts.cell.file.save")[0];
            let target = fixture.target(cell).expect("Save shortcut is on screen");
            fixture.access(AccessActionKind::Focus, &target).settle();
            fixture.key(key, egui::Modifiers::NONE).settle();
            assert!(!has_hint(&fixture), "the recorder replaces the idle instruction");
            let recorder = fixture.tree().find_key("shortcuts.cell.file.save")[0];
            assert_eq!(fixture.tree().value_of(recorder), Some("press keys"), "the shortcut cell shows the recording prompt");
            assert_eq!(fixture.tree().focused_key(), recorder, "keyboard activation focuses the recorder");
            fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
            assert!(has_hint(&fixture), "Escape returns to the idle table");
        }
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
