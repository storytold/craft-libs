//! The table size picker's keys.

use craft_behavior::PartKey;
use craft_pages::ui::table::size_picker::{COLUMNS, ROWS};
use craft_pages::ui::table::{TableSizePicker, TableSizePickerStyle};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Right on the last square of a row moves on to the first square of the next row.
#[trial]
fn right_at_a_row_end_goes_on_to_the_next_row() {
    let hovered = Rc::new(Cell::new(None));
    let seen = hovered.clone();
    let mut fixture = Fixture::new(move |ui| seen.set(TableSizePicker::new("Insert Table").show(ui).hovered));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert_eq!(hovered.get(), Some((1, 1)), "focus lands on the first square");
    for _ in 0..COLUMNS - 1 {
        fixture.key(Key::ArrowRight, Modifiers::NONE);
    }
    fixture.idle(2);
    assert_eq!(hovered.get(), Some((1, COLUMNS)), "the last square of the first row");
    fixture.key(Key::ArrowRight, Modifiers::NONE).idle(2);
    assert_eq!(hovered.get(), Some((2, 1)), "Right wraps to the next row");
}

/// A picker asked for sample size draws a larger square than the default thumbnail.
#[trial]
fn edge_picker_sample_size_is_larger_than_the_thumbnail() {
    use craft_pages::ui::table::{BorderEdges, EdgePicker, EdgeSize};
    use craft_ui::contract::Bind;
    let sides = Rc::new(Cell::new((0.0, 0.0)));
    let seen = sides.clone();
    let mut edges = BorderEdges::default();
    let mut fixture = Fixture::new(move |ui| {
        let thumb = EdgePicker::new("Thumb", Bind::bound(&mut edges)).show(ui).response.rect.width();
        let mut other = BorderEdges::default();
        let sample = EdgePicker::new("Sample", Bind::bound(&mut other)).preview(EdgeSize::Sample).show(ui).response.rect.width();
        seen.set((thumb, sample));
    });
    fixture.settle();
    let (thumb, sample) = sides.get();
    assert!(thumb > 0.0 && sample > thumb, "thumb {thumb}, sample {sample}");
}

/// Ten points of padding on every side.
static PADDED: Adjust<TableSizePickerStyle> =
    Adjust::new("test.padded-picker", |style, _| style.metrics.padding = craft_behavior::Insets::uniform(10.0));

/// An app's padding stands round the whole grid, and the squares keep their size.
#[trial]
fn padding_stands_round_the_grid() {
    let pickers = Rc::new(RefCell::new(Vec::new()));
    let seen = pickers.clone();
    let mut fixture = Fixture::new(move |ui| {
        let plain = TableSizePicker::new("Plain").show(ui).response;
        let padded = TableSizePicker::new("Padded").adjust(&PADDED).show(ui).response;
        *seen.borrow_mut() = vec![(plain.id, plain.rect), (padded.id, padded.rect)];
    });
    fixture.settle();
    let shown = pickers.borrow().clone();
    let [(plain, plain_rect), (padded, padded_rect)] = shown[..] else { panic!("{shown:?}") };
    assert!((padded_rect.size() - plain_rect.size() - egui::Vec2::splat(20.0)).abs().max_elem() < 0.5, "{padded_rect:?} against {plain_rect:?}");
    let cell = |picker, index| fixture.part_rect(picker, PartKey::new("cell").at(index)).expect("a square");
    assert!((cell(padded, 0).size() - cell(plain, 0).size()).abs().max_elem() < 0.1);
    let last = cell(padded, (ROWS * COLUMNS) as u64 - 1);
    assert!((padded_rect.max - last.max - egui::Vec2::splat(10.0)).abs().max_elem() < 0.5, "{last:?} in {padded_rect:?}");
}
