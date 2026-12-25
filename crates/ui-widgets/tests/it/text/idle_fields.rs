//! Number and text fields with side labels, at rest with AccessKit off, draw their text without running egui's text
//! widget.

use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Fixture, last_pass_text_edit_runs, trial};
use craft_ui::text::{NumberField, TextField};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// An inspector's rows at rest run no text widget, and each row still paints its value.
#[trial]
fn idle_number_and_text_fields_run_no_text_widget() {
    let number = Rc::new(Cell::new(Some(12.0)));
    let text = Rc::new(RefCell::new(String::from("Value 1")));
    let (shown, written) = (number.clone(), text.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        let _ = NumberField::new("Property 0:", Bind::bound(&mut now)).id_salt("number").show(ui);
        shown.set(now);
        let mut words = written.borrow_mut();
        let _ = TextField::new("Property 1:", Bind::bound(&mut *words)).id_salt("text").show(ui);
    });
    fixture.ctx().disable_accesskit();
    fixture.settle();
    fixture.idle(2);
    assert_eq!(last_pass_text_edit_runs(fixture.ctx()), 0, "idle fields ran the text widget");
    for value in ["12", "Value 1"] {
        assert!(fixture.texts().iter().any(|run| run.text == value), "the idle frame painted {value:?}");
    }
}
