//! `TableProperties`: what its number fields leave in the table.

use craft_pages::ui::{TableChange, TableProperties, TableValues};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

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
