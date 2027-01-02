//! `TableProperties`: what its number fields leave in the table.

use craft_behavior::EditedPart;
use craft_pages::ui::{TableChange, TableLength, TableProperties, TableValues};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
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
    fixture.frame(vec![key_press(Key::Escape, Modifiers::NONE), access_request_on(AccessActionKind::SetValue(24.0), &height)]).settle();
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

/// A panel over two cells with the lengths 12 and 20 for `length`, in an app that gives each cell its own length back,
/// and those lengths.
fn two_cells(length: TableLength) -> (Fixture, Rc<RefCell<Vec<f64>>>) {
    let cells = Rc::new(RefCell::new(vec![12.0, 20.0]));
    let (stored, mut own) = (Rc::clone(&cells), EditedPart::<Vec<f64>>::default());
    let mut fixture = Fixture::new(move |ui| {
        let mut cells = stored.borrow_mut();
        let shared = (cells[0] == cells[1]).then_some(cells[0]);
        let mut values = TableValues::default();
        match length {
            TableLength::RowHeight => values.row_height = shared,
            TableLength::ColumnWidth => values.column_width = shared,
            TableLength::Inset(index) => values.insets[index] = shared,
            _ => {}
        }
        let out = TableProperties::new(&values, UnitKind::Points).show(ui);
        for edit in &out.length_edits {
            assert_eq!(edit.length, length, "only this length is edited");
            own.land(&edit.events, out.empty_draft == Some(edit.length), &mut cells, |cells, points| cells.fill(points));
        }
    });
    fixture.room(Vec2::new(400.0, 1200.0)).settle();
    (fixture, cells)
}

/// Cells with different lengths each have their own one again when the typed number is deleted, when Enter refuses the
/// text, and when Escape ends the edit. A number that the user commits stays in all of them.
#[trial]
fn cells_that_differ_get_their_own_lengths_back() {
    let fields: [(&str, TableLength); 6] = [
        ("Height", TableLength::RowHeight),
        ("Column Width", TableLength::ColumnWidth),
        ("Top", TableLength::Inset(0)),
        ("Left", TableLength::Inset(1)),
        ("Bottom", TableLength::Inset(2)),
        ("Right", TableLength::Inset(3)),
    ];
    let own = [12.0, 20.0];
    for (label, length) in fields {
        // The keys after the typed number, and what they leave in the cells.
        let ends: [(&str, &[Key], [f64; 2]); 6] = [
            ("deleted", &[Key::Backspace], own),
            ("deleted, then left", &[Key::Backspace, Key::Tab], own),
            ("refused", &[Key::X, Key::Enter], own),
            ("refused, then left", &[Key::X, Key::Enter, Key::Tab], own),
            ("canceled", &[Key::Escape], own),
            ("committed", &[Key::Enter], [7.0; 2]),
        ];
        for (end, keys, left) in ends {
            let (mut fixture, cells) = two_cells(length);
            let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
            fixture.click(&field).settle();
            fixture.type_text("7").settle();
            assert_eq!(*cells.borrow(), [7.0; 2], "{label}, {end}: the typed number goes to both cells");
            for key in keys {
                match key {
                    Key::X => fixture.type_text("x"),
                    key => fixture.key(*key, Modifiers::NONE),
                };
                fixture.settle();
            }
            assert_eq!(*cells.borrow(), left, "{label}, {end}");
        }
    }
}

/// A new edit target ends the typing in a length or a count: Escape and Enter change nothing in the newly selected
/// cells, also when those have the number that was typed for the cells selected before.
#[trial]
fn selecting_other_cells_ends_the_edit_of_the_ones_before() {
    for label in ["Height", "Rows"] {
        for key in [Key::Escape, Key::Enter] {
            let selected = Rc::new(Cell::new(0));
            // The row heights of two selections of two cells each, and the number of rows of their tables.
            let heights = Rc::new(RefCell::new([vec![12.0, 20.0], vec![7.0, 7.0]]));
            let rows = Rc::new(RefCell::new([4, 7]));
            let (at, stored, counts) = (Rc::clone(&selected), Rc::clone(&heights), Rc::clone(&rows));
            let mut own = EditedPart::<Vec<f64>>::default();
            let mut fixture = Fixture::new(move |ui| {
                let (mut heights, mut counts) = (stored.borrow_mut(), counts.borrow_mut());
                let cells = &mut heights[at.get()];
                let mut values = TableValues::default();
                (values.rows, values.row_height) = (counts[at.get()], (cells[0] == cells[1]).then_some(cells[0]));
                let out = TableProperties::new(&values, UnitKind::Points).edit_target(at.get()).show(ui);
                for edit in &out.length_edits {
                    own.land(&edit.events, out.empty_draft == Some(edit.length), cells, |cells, points| cells.fill(points));
                }
                for change in &out.changes {
                    if let TableChange::Rows(rows) = change {
                        counts[at.get()] = *rows;
                    }
                }
            });
            fixture.room(Vec2::new(400.0, 1200.0)).settle();
            let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
            let before = (heights.borrow().clone(), *rows.borrow());
            let typed = if label == "Rows" { ([vec![12.0, 20.0], vec![7.0, 7.0]], [7, 7]) } else { ([vec![7.0, 7.0], vec![7.0, 7.0]], [4, 7]) };
            assert_eq!(before, typed, "{label}: the typed number applies to the selected cells");

            selected.set(1);
            fixture.settle();
            fixture.key(key, Modifiers::NONE).settle();
            assert_eq!((heights.borrow().clone(), *rows.borrow()), typed, "{label}, {key:?}: nothing changes after the selection did");
        }
    }
}
