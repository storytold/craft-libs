//! `TableProperties`: what its number fields leave in the table.

use craft_pages::ui::{TableChange, TableProperties, TableValues};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// Two fields that report in one pass both give their change: Escape puts the rows back while the row height is set.
/// `change` is the first of them.
#[trial]
fn two_fields_that_change_in_one_pass_both_report() {
    let mut start = TableValues::default();
    (start.rows, start.row_height) = (4, Some(18.0));
    let values = Rc::new(RefCell::new(start));
    let passes = Rc::new(RefCell::new(Vec::new()));
    let (shown, log) = (Rc::clone(&values), Rc::clone(&passes));
    let mut fixture = Fixture::new(move |ui| {
        let mut values = shown.borrow_mut();
        let out = TableProperties::new(&values, UnitKind::Points).show(ui);
        assert_eq!(out.change, out.changes.first().cloned());
        for change in &out.changes {
            match change {
                TableChange::Rows(rows) => values.rows = *rows,
                TableChange::RowHeight(points) => values.row_height = Some(*points),
                _ => {}
            }
        }
        if !out.changes.is_empty() {
            log.borrow_mut().push(out.changes);
        }
    });
    fixture.room(Vec2::new(400.0, 1200.0)).settle();
    let rows = fixture.by_label("Rows").expect("the Rows field");
    fixture.click(&rows).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_eq!(values.borrow().rows, 7, "the typed number applies");
    passes.borrow_mut().clear();
    let height = fixture.by_label("Height").expect("the Height field");
    // Setting the height moves the focus to it. The focus returns in the same frame, so Escape still ends the typing.
    let set = access_request_on(AccessActionKind::SetValue(24.0), &height);
    let focus = access_request_on(AccessActionKind::Focus, &rows);
    fixture.frame(vec![set, focus, key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert_eq!((values.borrow().rows, values.borrow().row_height), (4, Some(24.0)));
    assert_eq!(passes.borrow().first(), Some(&vec![TableChange::Rows(4), TableChange::RowHeight(24.0)]), "one pass reports both");
}

/// A number typed into a count or a length goes back to the one from before the typing when Escape ends the edit, and
/// when the text is deleted in the same frame in which Tab leaves the field.
#[trial]
fn a_number_field_left_without_a_number_keeps_its_number() {
    for (label, typed, kept) in [("Rows", (7, 18.0), (4, 18.0)), ("Height", (4, 7.0), (4, 18.0))] {
        for keys in [vec![Key::Escape], vec![Key::Backspace, Key::Tab]] {
            let values = Rc::new(RefCell::new(TableValues::default()));
            values.borrow_mut().rows = 4;
            values.borrow_mut().row_height = Some(18.0);
            let shown = Rc::clone(&values);
            let mut fixture = Fixture::new(move |ui| {
                let mut values = shown.borrow_mut();
                let out = TableProperties::new(&values, UnitKind::Points).show(ui);
                match out.change {
                    Some(TableChange::Rows(rows)) => values.rows = rows,
                    Some(TableChange::RowHeight(points)) => values.row_height = Some(points),
                    _ => {}
                }
            });
            fixture.room(Vec2::new(400.0, 1200.0)).settle();
            let table = || (values.borrow().rows, values.borrow().row_height.unwrap_or_default());
            let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
            assert_eq!(table(), typed, "{label}, {keys:?}: the typed number applies");
            fixture.frame(keys.iter().map(|key| key_press(*key, Modifiers::NONE)).collect()).settle();
            assert_eq!(table(), kept, "{label}, {keys:?}: the number from before the typing is back");
        }
    }
}
