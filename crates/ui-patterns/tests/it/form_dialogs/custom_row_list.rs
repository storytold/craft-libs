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

/// A scrolling custom field moves with its form row. The form's outer scroll must not leave the
/// inner viewport at its old screen position, with the field's caption on a different line.
#[trial]
fn a_scrolling_custom_text_field_moves_with_its_caption() {
    use craft_ui::contract::Scroll;
    use craft_ui::testing::pointer;
    use craft_ui::text::SelectableText;

    let text = (0..160).map(|i| format!("test line {i:03}\n")).collect::<String>();
    let mut fields = DialogFields::new();
    let mut fixture = Fixture::new(move |ui| {
        let mut rows: Vec<_> = (0..16).map(|i| Param::new(format!("option{i}"), format!("Option {i}"), ParamKind::bool(false))).collect();
        let text = text.clone();
        rows.push(Param::custom("code", "Code", move |ui, _, _| {
            Stack::new()
                .scroll(Scroll::vertical())
                .room_height(260.0)
                .show(ui, |ui, _| {
                    SelectableText::new("Source text", &text).mono().multiline().show(ui);
                })
                .output
        }));
        ParamDialog::new("code-view", "Code View", rows).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.window(vec2(900.0, 700.0)).idle(6);

    // Scroll the outer form by pointing at the option column, away from the custom field.
    let first = fixture.by_label("Option 0").expect("first option").rect;
    fixture.frame(vec![pointer::moved(first.center())]);
    let mut aligned = false;
    for _ in 0..12 {
        fixture.frame(vec![pointer::wheel(-80.0)]).idle(2);
        let caption = fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == "Code");
        let source = fixture.texts().iter().find(|run| run.text.starts_with("test line 000"));
        if let Some(caption) = caption {
            let ok = fixture.by_label("OK").expect("footer button").rect;
            // Once a complete 260-point field fits above the footer, its inner viewport has
            // enough room. Its top must be beside the caption rather than in the old position.
            if caption.rect.top() >= caption.clip.top() && caption.rect.top() + 260.0 < ok.top() - 8.0 {
                let source = source.expect("the source text paints in its visible row");
                assert!((source.clip.top() - caption.rect.top()).abs() < 24.0, "caption {:?}, text clip {:?}", caption.rect, source.clip);
                assert!(source.clip.bottom() <= ok.top(), "the text stays above the footer: {:?}", source.clip);
                assert!(source.clip.height() >= 240.0, "the inner viewport has its room: {:?}", source.clip);
                aligned = true;
                break;
            }
        }
    }
    assert!(aligned, "the full custom row must be reachable by scrolling the form");
}