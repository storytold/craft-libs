//! Lines of rows in a form whose captions share a column: only the first row of a line starts in the control column.

use craft_ui::contract::{Bind, LabelScheme, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamRows};
use craft_ui::runtime::env::{Direction, UnitKind};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The gap between two rows of a line, with room for rounding: far less than the caption column of `form`.
const LINE_GAP: f32 = 30.0;
const SNAP: f32 = 1.0;

fn check(key: &'static str) -> Param {
    Param::new(key, key, ParamKind::bool(false))
}

/// A form with a long caption and a single check box "alone" over `rows`, `width` wide.
fn form(rows: Vec<Param>, width: f32, direction: Direction) -> (Fixture, Rc<RefCell<DialogFields>>) {
    let mut params = vec![Param::number("size", "A caption wide enough to see", 1.0, 1.0, 0), check("alone")];
    params.extend(rows);
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().show(ui, |ui, _| {
            let _ = ParamRows::new("Form", &params, Bind::bound(&mut *shown.borrow_mut())).labels(LabelScheme::Form).show(ui);
        });
    });
    fixture.direction(direction).room(Vec2::new(width, 600.0)).settle();
    (fixture, values)
}

/// The rect of the check box row named `name`, its label included.
fn row(fixture: &Fixture, name: &str) -> Rect {
    let target = fixture.by_label(name).unwrap_or_else(|| panic!("no check box {name}"));
    let text = fixture.texts().iter().find(|text| text.text == name).unwrap_or_else(|| panic!("no text {name}")).rect;
    target.rect.union(text)
}

fn line_of_three() -> Vec<Param> {
    vec![check("one"), check("two").beside_previous(), check("the third box").beside_previous()]
}

/// The first check box of a line starts where a single one does, and each one after it stands a gap past the one before.
#[trial]
fn check_boxes_on_a_line_take_one_indent() {
    for (rows, names) in
        [(line_of_three(), &["one", "two", "the third box"][..]), (vec![check("one").beside_next(), check("two")], &["one", "two"][..])]
    {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let (fixture, _) = form(rows.clone(), 700.0, direction);
            let rects: Vec<Rect> = names.iter().map(|name| row(&fixture, name)).collect();
            let alone = row(&fixture, "alone");
            let start = |rect: Rect| if direction == Direction::Rtl { rect.right() } else { rect.left() };
            assert!((start(rects[0]) - start(alone)).abs() < SNAP, "{names:?} start in the control column: {:?} under {alone:?}", rects[0]);
            for pair in rects.windows(2) {
                let gap = if direction == Direction::Rtl { pair[0].left() - pair[1].right() } else { pair[1].left() - pair[0].right() };
                assert!((0.0..LINE_GAP).contains(&gap), "{names:?} stand a gap apart: {gap}");
                assert!((pair[0].center().y - pair[1].center().y).abs() < SNAP, "{names:?} share the line");
            }
        }
    }
}

/// A dialog as wide as its rows, with a line of check boxes before the row with the widest caption, comes to rest and runs
/// one pass a frame.
#[trial]
fn a_dialog_with_a_line_of_check_boxes_before_its_widest_caption_comes_to_rest() {
    let rows = vec![
        Param::number("angle", "Angle", 0.0, 1.0, 3).unit(UnitKind::Degrees),
        check("Transform Objects"),
        check("Transform Patterns").beside_previous(),
        check("Copy (make a transformed copy)"),
        Param::separator("guides"),
        check("Angle Ticks While Rotating"),
        Param::number("step", "Angle Tick Step", 5.0, 1.0, 0).unit(UnitKind::Degrees),
    ];
    let mut values = DialogFields::new();
    let mut fixture = Fixture::new(move |ui| {
        ParamDialog::new("rotate", "Rotate", rows.clone()).previews(true).values(Bind::bound(&mut values)).show(ui);
    });
    fixture.room(Vec2::new(1600.0, 900.0)).settle();
    let passes: Vec<usize> = (0..6).map(|_| fixture.frame(Vec::new()).passes()).collect();
    assert_eq!(passes, [1; 6], "the dialog is at rest");
}

/// A line too long for the form goes on under its first check box, in the control column.
#[trial]
fn a_wrapped_line_of_check_boxes_stays_in_the_control_column() {
    for (rows, last) in [
        (line_of_three(), "the third box"),
        (vec![check("one").beside_next(), check("a second box with a long name")], "a second box with a long name"),
        (vec![check("one").beside_next(), check("two"), check("the third box").beside_previous()], "the third box"),
    ] {
        let (fixture, _) = form(rows, 290.0, Direction::Ltr);
        let (alone, one, last) = (row(&fixture, "alone"), row(&fixture, "one"), row(&fixture, last));
        assert!((one.left() - alone.left()).abs() < SNAP, "the line starts in the control column: {one:?} under {alone:?}");
        assert!(last.top() > one.bottom() - SNAP, "the last check box wraps: {last:?} after {one:?}");
        assert!((last.left() - alone.left()).abs() < SNAP, "it starts in the control column: {last:?} under {alone:?}");
    }
}

#[trial]
fn a_wrapped_check_line_uses_the_control_column_when_its_number_is_hidden() {
    let number = || Param::number("count", "Count", 1.0, 1.0, 0).visible_when("alone", true);
    let last = "a second box with a long name";
    for (rows, caption_first) in [
        (vec![check("one"), number().beside_previous(), check(last).beside_previous()], false),
        (vec![check("one").beside_next(), number(), check(last).beside_previous()], false),
        (vec![number(), check("one").beside_previous(), check(last).beside_previous()], true),
    ] {
        let (mut fixture, values) = form(rows, 290.0, Direction::Ltr);
        let nodes = |fixture: &Fixture| ["one", last].map(|name| fixture.by_label(name).expect("the check box shows").node);
        let ids = nodes(&fixture);
        for visible in [false, true, false] {
            values.borrow_mut().set("alone", FieldValue::Bool(visible));
            fixture.settle();
            let count = fixture.by_label("Count");
            assert_eq!(count.is_some(), visible);
            assert_eq!(nodes(&fixture), ids, "the check boxes keep their ids");
            let alone = row(&fixture, "alone");
            if let Some(count) = count {
                if caption_first {
                    assert!((count.rect.left() - alone.left()).abs() < SNAP, "the captioned row uses the form's column");
                }
            } else {
                let (one, last) = (row(&fixture, "one"), row(&fixture, last));
                assert!((one.left() - alone.left()).abs() < SNAP, "the line starts in the control column: {one:?} under {alone:?}");
                assert!(last.top() > one.bottom() - SNAP, "the last check box wraps: {last:?} after {one:?}");
                assert!((last.left() - one.left()).abs() < SNAP, "the last check box starts under the first: {last:?} under {one:?}");
            }
        }
    }
}

/// A line of check boxes wraps in the control column while the row nested under its first one is hidden, and keeps its
/// ids when that row shows.
#[trial]
fn a_check_box_whose_nested_row_is_hidden_counts_as_a_check_box() {
    let nested = Param::number("count", "Count", 1.0, 1.0, 0).under_row("one").visible_when("alone", true);
    let last = "a second box with a long name";
    let (mut fixture, values) = form(vec![check("one"), nested, check(last).beside_previous()], 290.0, Direction::Ltr);
    let nodes = |fixture: &Fixture| ["one", last].map(|name| fixture.by_label(name).expect("the check box shows").node);
    let ids = nodes(&fixture);
    for visible in [false, true, false] {
        values.borrow_mut().set("alone", FieldValue::Bool(visible));
        fixture.settle();
        assert_eq!(fixture.by_label("Count").is_some(), visible);
        assert_eq!(nodes(&fixture), ids, "the check boxes keep their ids");
        if !visible {
            let (alone, one, last) = (row(&fixture, "alone"), row(&fixture, "one"), row(&fixture, last));
            assert!((one.left() - alone.left()).abs() < SNAP, "the line starts in the control column: {one:?} under {alone:?}");
            assert!(last.top() > one.bottom() - SNAP, "the last check box wraps: {last:?} after {one:?}");
            assert!((last.left() - one.left()).abs() < SNAP, "it starts under the first: {last:?} under {one:?}");
        }
    }
}

/// A check box or a field without a caption that follows another row stands right after it, whatever the line's first row
/// is.
#[trial]
fn a_row_without_a_caption_follows_the_row_before_it() {
    let field = || Param::number("count", "Count", 1.0, 1.0, 0);
    let hidden = || Param::number("other", "Other", 1.0, 1.0, 0).hide_caption();
    for rows in [vec![field(), check("after").beside_previous()], vec![field().beside_next(), check("after")]] {
        let (fixture, _) = form(rows, 700.0, Direction::Ltr);
        let gap = row(&fixture, "after").left() - fixture.by_label("Count").expect("the field shows").rect.right();
        assert!((0.0..LINE_GAP).contains(&gap), "the check box follows the field: {gap}");
    }
    for rows in [vec![check("before"), hidden().beside_previous()], vec![check("before").beside_next(), hidden()]] {
        let (fixture, _) = form(rows, 700.0, Direction::Ltr);
        let (before, alone) = (row(&fixture, "before"), row(&fixture, "alone"));
        assert!((before.left() - alone.left()).abs() < SNAP, "the check box starts in the control column: {before:?} under {alone:?}");
        let gap = fixture.by_label("Other").expect("the field shows").rect.left() - before.right();
        assert!((0.0..LINE_GAP).contains(&gap), "the field follows the check box: {gap}");
    }
}

/// A check box that shows the field it is paired with keeps its id, and with it the focus.
#[trial]
fn a_check_box_keeps_its_id_when_its_pair_shows() {
    let field = Param::number("count", "Count", 1.0, 1.0, 0).visible_when("one", true);
    let (mut fixture, _) = form(vec![check("one").beside_next(), field], 700.0, Direction::Ltr);
    let target = fixture.by_label("one").expect("the check box shows");
    assert!(fixture.by_label("Count").is_none(), "the field is hidden at first");
    fixture.click(&target).settle();
    assert!(fixture.by_label("Count").is_some(), "the field shows");
    assert_eq!(fixture.by_label("one").expect("the check box shows").node, target.node, "the check box is the same one");
}

/// A pair whose first row is hidden starts in the control column with the row that shows, which takes a click there.
#[trial]
fn a_pair_with_a_hidden_first_row_starts_in_the_control_column() {
    let (mut fixture, values) = form(vec![check("one").visible_when("alone", true).beside_next(), check("two")], 700.0, Direction::Ltr);
    let (alone, two) = (row(&fixture, "alone"), row(&fixture, "two"));
    assert!((two.left() - alone.left()).abs() < SNAP, "the row that shows starts in the control column: {two:?} under {alone:?}");
    let target = fixture.by_label("two").expect("the check box shows");
    fixture.click(&target).settle();
    assert_eq!(values.borrow().get("two"), Some(&FieldValue::Bool(true)), "a click on the line's check box sets it");
}
