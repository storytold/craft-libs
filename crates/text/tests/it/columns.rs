//! The Columns dialog's preset thumbnails and page preview.

use craft_text::ui::columns::{ColumnsApply, TextColumns, TextColumnsDialog};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogStack, StackDialog as _};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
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

/// Escape in Spacing takes back only the spacing when assistive technology changed a width during the typing. The next
/// column keeps the width change and gets back what the spacing took from it.
#[trial]
fn a_canceled_spacing_keeps_a_width_set_in_the_meantime() {
    let widths = vec![(100.0, 36.0), (100.0, 36.0), (196.0, 0.0)];
    for (is_deleted, is_one_frame) in [(false, false), (false, true), (true, true)] {
        let case = format!("text deleted: {is_deleted}, in one frame: {is_one_frame}");
        let columns = TextColumns { count: Some(3), spacing: Some(36.0), widths: widths.clone(), equal_width: Some(false), ..TextColumns::default() };
        let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(columns).word(468.0)));
        let shown = dialog.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = shown.borrow_mut().show(ui, &DialogStack::default());
        });
        fixture.idle(2);
        // Number, then the width and the spacing of each column.
        let mut fields = fixture.by_role(Role::SPIN_BUTTON).into_iter().skip(1);
        let (width, spacing) = (fields.next().expect("the first width"), fields.next().expect("the first spacing"));
        fixture.click(&spacing).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("50pt").settle();
        assert_eq!(dialog.borrow().edited().widths, [(100.0, 50.0), (86.0, 36.0), (196.0, 0.0)], "{case}: the typed spacing applies");
        if is_deleted {
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
            assert_eq!(dialog.borrow().edited().widths, widths, "{case}: the deletion takes the spacing back");
        }
        let set = access_request_on(AccessActionKind::SetValue(120.0), &width);
        // Setting the width moves the focus to it. The focus returns in the same frame, so the typing stays open.
        let focus = access_request_on(AccessActionKind::Focus, &spacing);
        if is_one_frame {
            fixture.frame(vec![set, focus, key_press(Key::Escape, Modifiers::NONE)]).settle();
        } else {
            fixture.frame(vec![set, focus]).settle();
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        }
        assert_eq!(dialog.borrow().edited().widths, [(120.0, 36.0), (80.0, 36.0), (196.0, 0.0)], "{case}");
    }
}

/// Escape in Width leaves the spacing that assistive technology set during the typing. The typed width limited that
/// spacing, and the spacing does not grow when the next column gets its room back.
#[trial]
fn a_canceled_width_keeps_the_limited_spacing_set_in_the_meantime() {
    let widths = vec![(100.0, 36.0), (100.0, 36.0), (196.0, 0.0)];
    let columns = TextColumns { count: Some(3), spacing: Some(36.0), widths, equal_width: Some(false), ..TextColumns::default() };
    let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(columns).word(468.0)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(2);
    // Number, then the width and the spacing of each column.
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let (width, spacing) = (fields[1], fields[2]);
    fixture.click(&width).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("120pt").settle();
    assert_eq!(dialog.borrow().edited().widths, [(120.0, 36.0), (80.0, 36.0), (196.0, 0.0)], "the typed width applies");
    // Setting the spacing moves the focus to it. The focus returns in the same frame, so the typing stays open.
    let set = access_request_on(AccessActionKind::SetValue(200.0), &spacing);
    fixture.frame(vec![set, access_request_on(AccessActionKind::Focus, &width)]).settle();
    let limited = [(120.0, 98.0), (18.0, 36.0), (196.0, 0.0)];
    assert_eq!(dialog.borrow().edited().widths, limited, "the next column keeps its least width");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(dialog.borrow().edited().widths, [(100.0, 98.0), (38.0, 36.0), (196.0, 0.0)], "only the width is taken back");
}

/// A spacing that assistive technology sets takes its room from the next column and ends the typing in that column's width.
/// Both numbers stay as the spacing left them, also after Escape.
#[trial]
fn a_spacing_that_changes_a_typed_width_keeps_both_numbers() {
    let widths = vec![(100.0, 36.0), (100.0, 36.0), (196.0, 0.0)];
    let columns = TextColumns { count: Some(3), spacing: Some(36.0), widths, equal_width: Some(false), ..TextColumns::default() };
    let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(columns).word(468.0)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(2);
    // Number, then the width and the spacing of each column.
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let (spacing, width) = (fields[2], fields[3]);
    fixture.click(&width).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("120pt").settle();
    assert_eq!(dialog.borrow().edited().widths, [(100.0, 36.0), (120.0, 36.0), (176.0, 0.0)], "the typed width applies");
    // Setting the spacing moves the focus to it. The focus returns in the same frame.
    let set = access_request_on(AccessActionKind::SetValue(50.0), &spacing);
    fixture.frame(vec![set, access_request_on(AccessActionKind::Focus, &width)]).settle();
    let taken = [(100.0, 50.0), (106.0, 36.0), (176.0, 0.0)];
    assert_eq!(dialog.borrow().edited().widths, taken, "the width gives the spacing its room");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(dialog.borrow().edited().widths, taken, "Escape has no typing to take back");
}

/// Escape in the Spacing of text boxes with different spacings leaves the spacings different, also when assistive
/// technology sets the number of columns in the same frame. A drag on the field gives every box its spacing at once, and
/// a number typed over different spacings waits for the end of the typing.
#[trial]
fn a_canceled_mixed_spacing_stays_mixed_when_the_number_changes() {
    for is_typed in [false, true] {
        let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(TextColumns { count: Some(2), ..TextColumns::default() })));
        let shown = dialog.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = shown.borrow_mut().show(ui, &DialogStack::default());
        });
        fixture.idle(2);
        let fields = fixture.by_role(Role::SPIN_BUTTON);
        let (number, spacing) = (fields[0], fields[1]);
        let (from, by) = (spacing.center(), vec2(30.0, 0.0));
        if is_typed {
            fixture.click(&spacing).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("50pt").settle();
            assert_eq!(dialog.borrow().edited().spacing, None, "the typed spacing waits");
        } else {
            fixture.drag_hold_at(from, by);
            assert!(dialog.borrow().edited().spacing.is_some_and(|spacing| spacing > 0.0), "the dragged spacing applies");
        }
        // Setting the number moves the focus to it. The focus returns in the same frame, so the edit stays open.
        let set = access_request_on(AccessActionKind::SetValue(3.0), &number);
        let focus = access_request_on(AccessActionKind::Focus, &spacing);
        fixture.frame(vec![set, focus, key_press(Key::Escape, Modifiers::NONE)]).settle();
        if !is_typed {
            fixture.release_at(from + by).settle();
        }
        assert_eq!(*dialog.borrow().edited(), TextColumns { count: Some(3), ..TextColumns::default() }, "typed: {is_typed}");
    }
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

/// Line between checked while a typed number is open stays when the field is left empty, and the columns have their own
/// widths again.
#[trial]
fn a_line_between_checked_during_a_number_edit_stays() {
    let columns = TextColumns {
        count: Some(2),
        spacing: Some(36.0),
        widths: vec![(100.0, 36.0), (332.0, 0.0)],
        equal_width: Some(false),
        line_between: Some(false),
        ..TextColumns::default()
    };
    let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(columns.clone()).word(468.0)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(2);
    let number = fixture.by_role(Role::SPIN_BUTTON)[0];
    let line = fixture.by_label("Line between").expect("the Line between check box");
    fixture.click(&number).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
    assert_eq!(dialog.borrow().edited().count, Some(3), "the typed number applies");
    fixture.frame(vec![access_request_on(AccessActionKind::Click, &line), access_request_on(AccessActionKind::Focus, &number)]).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
    assert_eq!(*dialog.borrow().edited(), TextColumns { line_between: Some(true), ..columns });
}

/// A width that assistive technology sets while a typed number is open stays when the field is left empty, and the other
/// column gives up the difference from its own width.
#[trial]
fn a_width_set_during_a_number_edit_stays_with_the_columns_from_before() {
    let columns = TextColumns {
        count: Some(2),
        spacing: Some(36.0),
        widths: vec![(100.0, 36.0), (332.0, 0.0)],
        equal_width: Some(false),
        ..TextColumns::default()
    };
    let dialog = Rc::new(RefCell::new(TextColumnsDialog::new(columns.clone()).word(468.0)));
    let shown = dialog.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = shown.borrow_mut().show(ui, &DialogStack::default());
    });
    fixture.idle(2);
    let number = fixture.by_role(Role::SPIN_BUTTON)[0];
    fixture.click(&number).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
    assert_eq!(dialog.borrow().edited().count, Some(3), "the typed number applies");
    let width = fixture.by_role(Role::SPIN_BUTTON)[1];
    let set = access_request_on(AccessActionKind::SetValue(120.0), &width);
    fixture.frame(vec![set, access_request_on(AccessActionKind::Focus, &number)]).settle();
    assert_eq!(dialog.borrow().edited().widths.first(), Some(&(120.0, 36.0)), "the width applies to the three columns");
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
    assert_eq!(*dialog.borrow().edited(), TextColumns { widths: vec![(120.0, 36.0), (312.0, 0.0)], ..columns });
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
