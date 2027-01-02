//! The Keyboard Shortcuts dialog on the dialog host.

use std::cell::RefCell;
use std::rc::Rc;

use craft_keymap::{Binding, CommandRef, Overrides, Platform, Profiles};
use craft_menu::shortcuts::{HostedShortcuts, Options};
use craft_ui::contract::{Bind, Role, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogHost, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, ViewportId, ViewportInfo, vec2};
use serde_json::json;

use super::fixture::{builtins, keymap};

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

/// After Save stored a shortcut in a set, the dialog's Cancel button and the app closing it both answer the keymap and
/// the sets as that Save left them, without the shortcut assigned later. Without a Save both answer Cancel.
#[trial]
fn closing_a_hosted_dialog_after_save_answers_what_save_stored() {
    let save = CommandRef::parse_key("file.save").expect("a command key");
    let (stored, later) = ("Cmd+Shift+J", "Cmd+Shift+K");
    for (saves, by_app) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut profiles = Profiles::default();
        profiles.save_as("Mine", Overrides::new(), &builtins()).expect("a new set");
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(egui::vec2(1000.0, 700.0));
        let dialog = HostedShortcuts::new(keymap(Platform::Mac)).sets(profiles, builtins()).automation_key("shortcuts");
        let id = host.borrow_mut().open(dialog);
        fixture.settle();
        let ctx = fixture.ctx().clone();
        let assign = |fixture: &mut Fixture, chord: &str| {
            for (field, value) in [("command", json!("file.save")), ("pressed", json!(chord)), ("assign", json!(true))] {
                assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{field}");
            }
            fixture.settle();
        };
        assign(&mut fixture, stored);
        if saves {
            if fixture.by_label("Save").is_none() {
                let more = fixture.by_label("More").expect("the set row's More");
                fixture.click(&more).settle();
            }
            let button = fixture.by_label("Save").expect("the set row's Save");
            fixture.click(&button).settle();
        }
        assign(&mut fixture, later);
        if by_app {
            assert!(host.borrow_mut().cancel_by_id(&ctx, id), "the app closes the dialog");
        } else {
            let cancel = keyed(&fixture, "shortcuts.cancel");
            fixture.click(&cancel).settle();
        }
        let answer = host.borrow_mut().take::<HostedShortcuts>();
        if !saves {
            assert!(matches!(answer, Some(DialogResult::Cancel)), "by the app: {by_app}: {answer:?}");
            continue;
        }
        let Some(DialogResult::Ok(answer)) = answer else { panic!("by the app: {by_app}: {answer:?}") };
        let bindings = answer.keymap.bindings(&save).to_vec();
        assert!(bindings.contains(&Binding::parse(stored).expect("a chord")), "by the app: {by_app}: {bindings:?}");
        assert!(!bindings.contains(&Binding::parse(later).expect("a chord")), "by the app: {by_app}: {bindings:?}");
        let profiles = answer.profiles.expect("the dialog has sets");
        assert_eq!(profiles.sets().get("Mine"), Some(answer.keymap.overrides()), "by the app: {by_app}");
    }
}

/// A settings dialog that finishes after showing its window.
struct WindowSettings {
    open: bool,
    finish: bool,
}

impl StackDialog for WindowSettings {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("settings")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = Dialog::new("Settings").viewport().opened(Bind::bound(&mut self.open)).show(ui, |ui, _| {
            ui.set_min_size(vec2(1100.0, 700.0));
        });
        (self.finish || shown.output.closed.is_some()).then_some(DialogResult::Cancel)
    }
}

/// Escape in the parent's window preserves the saved set when the parent finishes in the same frame.
#[trial]
fn escape_after_save_keeps_the_saved_set_when_the_parent_finishes() {
    let windows = Windows::new();
    let place = Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(1280.0, 800.0));
    windows.child_info(ViewportInfo {
        inner_rect: Some(place),
        outer_rect: Some(place),
        native_pixels_per_point: Some(1.0),
        focused: Some(true),
        ..Default::default()
    });
    let mut host = DialogHost::new();
    let parent = host.open(WindowSettings { open: true, finish: false });
    let frame = |host: &mut DialogHost| windows.frame(vec![], vec![], |ui| host.run(ui));
    let out = frame(&mut host);
    let window = out
        .builders
        .iter()
        .find(|(id, spec)| *id != ViewportId::ROOT && spec.title.as_deref() == Some("Settings"))
        .expect("Settings opens in its own window")
        .0;

    let mut profiles = Profiles::default();
    profiles.save_as("Mine", Overrides::new(), &builtins()).expect("a new set");
    let mut options = Options::default();
    options.size = Some(vec2(1120.0, 700.0));
    let dialog = HostedShortcuts::new(keymap(Platform::Mac)).sets(profiles, builtins()).options(options);
    let id = host.open_child(dialog, parent);
    windows.focus(window);
    for _ in 0..4 {
        frame(&mut host);
    }
    let chord = "Cmd+Shift+J";
    for (field, value) in [("command", json!("file.save")), ("pressed", json!(chord)), ("assign", json!(true))] {
        assert_eq!(host.set_json_field(&windows.ctx, id, field, value), Ok(()), "{field}");
    }
    // The set row shows Save, or holds it under More.
    for label in ["More", "Save"] {
        let mut out = frame(&mut host);
        for _ in 0..3 {
            out = frame(&mut host);
        }
        let place = |label: &str| {
            out.trees.iter().rev().find_map(|(id, tree)| {
                let named = [Role::BUTTON, Role::MENU_ITEM].into_iter().flat_map(|role| tree.with_role(role));
                let node = named.into_iter().find(|&node| tree.name_of(node) == Some(label) && !tree.is_disabled_key(node))?;
                tree.bounds_of(node).map(|rect| (*id, rect.center()))
            })
        };
        if label == "More" && place("Save").is_some() {
            continue;
        }
        let (shown_in, at) = place(label).unwrap_or_else(|| {
            let names: Vec<_> = out
                .trees
                .iter()
                .map(|(id, tree)| (*id, tree.with_role(Role::BUTTON).into_iter().filter_map(|node| tree.name_of(node)).collect::<Vec<_>>()))
                .collect();
            panic!("no enabled {label}: {names:?}")
        });
        for event in [pointer::moved(at), pointer::press(at), pointer::release(at)] {
            windows.send(shown_in, vec![event]);
            frame(&mut host);
        }
    }

    let save = CommandRef::parse_key("file.save").expect("a command key");
    let stored = Binding::parse(chord).expect("a chord");
    let out = frame(&mut host);
    let child = host.get::<HostedShortcuts>().expect("the shortcuts dialog is open");
    let profiles = child.profiles().expect("the dialog has sets");
    assert!(child.keymap().bindings(&save).contains(&stored));
    assert_eq!(profiles.sets().get("Mine"), Some(child.keymap().overrides()));

    let key = |key, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let text_focused = |out: &craft_ui_test_kit::windows::Out| {
        out.trees.iter().rev().find(|(id, _)| *id == window).is_some_and(|(_, tree)| tree.role_of(tree.focused_key()) == Some(Role::TEXT_INPUT))
    };
    if text_focused(&out) {
        for pressed in [true, false] {
            windows.send(window, vec![key(Key::Tab, pressed)]);
            frame(&mut host);
        }
        assert!(!text_focused(&frame(&mut host)), "Escape is available to the dialog");
    }

    host.get_mut::<WindowSettings>().expect("Settings is open").finish = true;
    windows.send(window, vec![key(Key::Escape, true)]);
    let out = frame(&mut host);
    assert!(
        out.texts.iter().any(|(id, texts)| *id == window && texts.iter().any(|text| text.text == "Keyboard Shortcuts")),
        "Settings shows the child in its final frame"
    );
    assert!(!host.is_open::<WindowSettings>() && !host.is_open::<HostedShortcuts>());

    let answer = host.take::<HostedShortcuts>();
    let Some(DialogResult::Ok(answer)) = answer else { panic!("the saved set is answered: {answer:?}") };
    assert!(answer.keymap.bindings(&save).contains(&stored));
    let profiles = answer.profiles.expect("the dialog has sets");
    assert_eq!(profiles.active(), "Mine");
    assert_eq!(profiles.sets().get("Mine"), Some(answer.keymap.overrides()));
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
