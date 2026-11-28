//! The Keyboard Shortcuts dialog on the dialog host.

use std::cell::RefCell;
use std::rc::Rc;

use craft_keymap::{Binding, CommandRef, Platform};
use craft_menu::shortcuts::HostedShortcuts;
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::{Fixture, trial};
use serde_json::json;

use super::fixture::keymap;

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
