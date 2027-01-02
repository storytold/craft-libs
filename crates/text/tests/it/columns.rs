//! The Columns dialog's preset thumbnails and page preview.

use craft_text::ui::columns::{ColumnsApply, TextColumns, TextColumnsDialog};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogStack, StackDialog as _};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

fn opened() -> (Fixture, Rc<RefCell<TextColumnsDialog>>) {
    let columns = TextColumns { count: Some(1), spacing: Some(36.0), equal_width: Some(true), line_between: Some(false), ..TextColumns::default() };
    let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(columns).word(468.0).apply_to(&[ColumnsApply::Document], ColumnsApply::Document)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(2);
    (fixture, dialog)
}

/// A preset is a drawn thumbnail that a click applies, and the preview is larger than the thumbnail.
#[trial]
fn a_preset_thumbnail_applies_its_preset_and_the_preview_is_larger() {
    let (mut fixture, dialog) = opened();
    let tile = fixture.by_label("Two").expect("the Two preset");
    let preview = fixture.by_label("Preview").expect("the preview");
    let field = fixture.by_label("Line between").expect("a text control");
    assert!(tile.rect.height() > field.rect.height() * 1.5, "a drawn thumbnail, not a text button: {:?} against {:?}", tile.rect, field.rect);
    assert!(preview.rect.width() > tile.rect.width(), "preview {:?} over tile {:?}", preview.rect, tile.rect);
    fixture.click(&tile).idle(4);
    assert_eq!(dialog.borrow().edited().count, Some(2));
}

/// Escape in the open Apply to list puts back the part of the document from before the list opened.
#[trial]
fn escape_in_the_apply_to_list_puts_the_part_back() {
    let choices = [ColumnsApply::Section, ColumnsApply::Document, ColumnsApply::Forward];
    let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(TextColumns::default()).word(468.0).apply_to(&choices, ColumnsApply::Document)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(2);
    let list = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(dialog.borrow().edited().apply, Some(ColumnsApply::Forward), "the arrow key applies the next part");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(dialog.borrow().edited().apply, Some(ColumnsApply::Document));
}

/// Columns with their own widths are the same again when the number typed into Number is deleted in the same frame in
/// which Tab leaves the field.
#[trial]
fn a_number_field_left_empty_keeps_the_columns() {
    let widths = vec![(100.0, 36.0), (332.0, 0.0)];
    let columns = TextColumns { count: Some(2), spacing: Some(36.0), widths: widths.clone(), equal_width: Some(false), ..TextColumns::default() };
    let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(columns).word(468.0)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(2);
    let number = fixture.by_role(Role::SPIN_BUTTON)[0];
    fixture.click(&number).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
    assert_eq!(dialog.borrow().edited().count, Some(3), "the typed number applies");
    fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
    assert_eq!(dialog.borrow().edited().count, Some(2), "the number from before the typing is back");
    assert_eq!(dialog.borrow().edited().widths, widths, "and so are the widths");
}

/// Tab reaches a preset thumbnail and draws a focus ring on it.
#[trial]
fn a_focused_preset_thumbnail_draws_a_focus_ring() {
    use craft_text::ui::columns::ColumnsPresetTile;
    use craft_ui::contract::Show as _;
    let mut fixture = Fixture::new(|ui| {
        let _ = ColumnsPresetTile::new("Left", vec![(1.0, 0.0)]).show(ui);
    });
    fixture.idle(2);
    let before = fixture.frame_shapes().len();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert!(fixture.focused().is_some(), "Tab reaches the thumbnail");
    let after = fixture.frame_shapes().len();
    assert!(after > before, "focus adds a ring: {before} shapes before, {after} after");
}

/// Every preset thumbnail draws its columns apart, over a text width of 1: gaps between them, nothing past the page.
#[trial]
fn preset_thumbnails_draw_their_columns_apart() {
    use craft_text::ui::columns::ColumnsPreset::{Left, One, Right, Three, Two};
    for preset in [One, Two, Three, Left, Right] {
        let rows = TextColumnsDialog::preset_rows(preset);
        let total: f32 = rows.iter().map(|(width, gap)| width + gap).sum();
        assert!((total - 1.0).abs() < 1e-4, "{preset:?} fills the text width: {rows:?}");
        assert!(rows[..rows.len() - 1].iter().all(|(_, gap)| *gap > 0.0), "{preset:?} has a gap between columns: {rows:?}");
    }
}
