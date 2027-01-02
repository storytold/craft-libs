//! The check of a hosted dialog's Reset.

use crate::dialog::{DialogHost, DialogId, StackDialog};
use crate::testing::Fixture;
use egui::{Context, Vec2};
use serde_json::Value;
use std::any::type_name;
use std::cell::RefCell;
use std::rc::Rc;

fn open<D: StackDialog>(make: impl Fn(&Context) -> D) -> (Rc<RefCell<DialogHost>>, Fixture, DialogId) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let id = host.borrow_mut().open(make(fixture.ctx()));
    (host, fixture, id)
}

fn listed(host: &RefCell<DialogHost>, id: DialogId) -> Option<Value> {
    host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields)
}

/// Checks that a [`DialogHost`] resets the dialog of `make` to what it opened with ([`DialogHost::reset_by_id`]).
///
/// `edits` lists fields of the dialog ([`StackDialog::set_json_field`]), each with a value that the dialog does not open
/// with. The check opens two dialogs for each field and sets the field, in one before its first pass and in the other after
/// ten. The dialog then has something to reset ([`DialogHost::can_reset_by_id`]). The Reset restores every listed field
/// ([`StackDialog::json_fields`]) before the next pass and keeps the dialog open. Nothing is left to reset, then and after
/// the next passes. A Reset with nothing to restore answers true and changes nothing. The same holds for a second edit of
/// the same dialog.
pub fn check_host_reset<D: StackDialog>(make: impl Fn(&Context) -> D, edits: &[(&str, Value)]) {
    let dialog = type_name::<D>();
    for (field, value) in edits {
        for passes in [0, 10] {
            let (host, mut fixture, id) = open(&make);
            let ctx = fixture.ctx().clone();
            fixture.idle(passes);
            let listed = || listed(&host, id);
            assert!(!host.borrow().can_reset_by_id(id), "{dialog}: after {passes} passes there is nothing to reset yet");

            for edit in 1..=2 {
                let case = format!("{dialog}: edit {edit} of {field}, in a dialog that opened {passes} passes before the first one");
                let before = listed();
                let set = host.borrow_mut().set_json_field(&ctx, id, field, value.clone());
                assert_eq!(set, Ok(()), "{case}: the field takes {value}");
                assert_ne!(listed(), before, "{case}: the field had another value");
                for edited in [true, false] {
                    assert_eq!(host.borrow().can_reset_by_id(id), edited, "{case}: there is something to reset until the first Reset");
                    assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: the dialog has a Reset");
                    assert_eq!(listed(), before, "{case}: every field is as it was before the next pass");
                }

                fixture.idle(4);
                assert!(!host.borrow().can_reset_by_id(id), "{case}: the next passes leave nothing to reset");
                // The first pass can fill in a field, so only a dialog that has shown lists the same ones after it.
                if passes > 0 || edit > 1 {
                    assert_eq!(listed(), before, "{case}: the next passes keep every field");
                }
            }
        }
    }
}

/// Checks that a host Reset drops a waiting answer and that the same answer after Reset changes the dialog's listed
/// fields. The dialog stays open with its opening fields and nothing to reset until the second answer is applied.
pub fn check_reset_drops_answer<D: StackDialog>(make: impl Fn(&Context) -> D, answer: impl Fn(&mut D)) {
    let dialog = type_name::<D>();
    let (host, mut fixture, id) = open(make);
    let give_answer = || {
        let mut host = host.borrow_mut();
        let open = host.get_mut::<D>();
        assert!(open.is_some(), "{dialog}: the dialog is open to receive the answer");
        if let Some(open) = open {
            answer(open);
        }
    };

    fixture.idle(4);
    let opening = listed(&host, id);
    assert!(opening.is_some(), "{dialog}: the dialog lists its fields");
    give_answer();
    assert!(host.borrow_mut().reset_by_id(fixture.ctx(), id), "{dialog}: the dialog has a Reset");
    fixture.idle(4);
    assert_eq!(listed(&host, id), opening, "{dialog}: Reset keeps every opening field");
    assert!(!host.borrow().can_reset_by_id(id), "{dialog}: nothing is left to reset");

    give_answer();
    fixture.idle(4);
    let answered = listed(&host, id);
    assert!(answered.is_some(), "{dialog}: the dialog still lists its fields");
    assert_ne!(answered, opening, "{dialog}: the answer after Reset changes the listed fields");
}
