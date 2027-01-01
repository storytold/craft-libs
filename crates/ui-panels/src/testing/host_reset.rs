//! The check of a hosted dialog's Reset.

use crate::dialog::{DialogHost, StackDialog};
use crate::testing::Fixture;
use egui::{Context, Vec2};
use serde_json::Value;
use std::any::type_name;
use std::cell::RefCell;
use std::rc::Rc;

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
            let host = Rc::new(RefCell::new(DialogHost::new()));
            let shown = Rc::clone(&host);
            let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
            fixture.room(Vec2::new(1400.0, 1000.0));
            let ctx = fixture.ctx().clone();
            let id = host.borrow_mut().open(make(&ctx));
            fixture.idle(passes);
            let listed = || host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields);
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
