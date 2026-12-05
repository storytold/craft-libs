//! An empty list with a row floor in a form's custom row: the row keeps the list's floor, so what stands under the list
//! stays inside the row and takes clicks.

use craft_behavior::keyed;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowCollection as _, ShowContainer as _, clicked};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow};
use craft_ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind};
use craft_ui::testing::relations::above;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The measuring run sizes the list as the real run does: with the floor of `min_rows`, so the cell the row is
/// measured into holds the button under the list.
#[trial]
fn a_button_under_an_empty_floored_list_in_a_custom_row_takes_its_click() {
    let presses = Arc::new(AtomicU32::new(0));
    let seen = presses.clone();
    let mut fixture = Fixture::new(move |ui| {
        let seen = seen.clone();
        let rows = vec![
            Param::custom("items", "Pictures", move |ui, _, _| {
                Stack::new()
                    .show(ui, |ui, _| {
                        let keys: [u32; 0] = [];
                        List::new("Pictures").min_rows(5).max_rows(5).empty("No pictures yet").show_items(
                            ui,
                            &keyed(&keys, |key| *key),
                            &mut |key, _| ListRow::new(format!("Picture {key}")),
                        );
                        if clicked(&Button::new("Add Pictures").show(ui)) {
                            seen.fetch_add(1, Ordering::Relaxed);
                        }
                    })
                    .output
            })
            .full_width(),
            Param::new("captions", "Captions", ParamKind::bool(false)),
        ];
        let mut fields = DialogFields::new();
        ParamDialog::new("album", "Album", rows).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.room(vec2(1000.0, 800.0)).settle();
    let list = fixture.by_label("Pictures").expect("the list").rect;
    let add = fixture.by_label("Add Pictures").expect("the button");
    assert!(above(list, add.rect), "the button stands under the list: {list:?} over {:?}", add.rect);
    fixture.click(&add).settle();
    assert_eq!(presses.load(Ordering::Relaxed), 1, "the button under the list takes its click");
}
