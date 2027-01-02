//! `ColumnGroup`: what a row's width report costs a measuring run, and the heights of rows whose columns settle over
//! several sweeps.

use craft_behavior::{ColumnKey, ColumnWidth};
use craft_ui::contract::{ContainerProps, Props as _, Show as _, ShowContainer as _};
use craft_ui::layout::{BodyLayout, ColumnGroup, GridFit, ambient_width};
use craft_ui::testing::{Fixture, Frames, measured_contributions, measuring_run, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, Probe, Seen};
use egui::{Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The column the rows report to.
const MARKS: ColumnKey = ColumnKey::new("marks");
/// The rows of each run.
const ROWS: usize = 40;
/// The one row with content in the column.
const WIDE: f32 = 12.0;

/// A measuring run of the group `key` of `widths.len()` rows, each reporting its width to `MARKS`: the width each row
/// read, and how many contributions the run made.
fn measured(ui: &mut Ui, key: &str, widths: &[f32]) -> (Vec<f32>, i64) {
    let ctx = ui.ctx().clone();
    let before = measured_contributions(&ctx);
    let read = measuring_run(&ctx, || {
        ColumnGroup::scope(ui, key, |ui, _| widths.iter().map(|width| ambient_width(ui.ctx(), &MARKS, *width).unwrap_or(-1.0)).collect())
    });
    (read, measured_contributions(&ctx) - before)
}

/// Count relation: a row with nothing in a column (a menu row without a mark) cannot widen it, so its report reads the
/// column as wide as the rows before it made it and makes no contribution, except the first such row of a column the
/// group has no entry for: that one makes one, so a pass that takes the kept transcript gives the column the entry the
/// measuring run gave it and sums it into the group's extent. Each row with content makes one.
#[trial]
fn a_row_with_no_width_in_a_column_makes_no_contribution_once_the_column_has_an_entry() {
    let mut frames = Frames::new();
    frames.frame(Vec::new(), |ui| {
        // The first run makes this pass's count start from it.
        let (_, first) = measured(ui, "first", &[WIDE]);
        assert_eq!(first, 1, "a row with content in the column makes one contribution");
        let empty = vec![0.0; ROWS];
        let (read, made) = measured(ui, "empty", &empty);
        assert_eq!(made, 1, "of {ROWS} rows with nothing in the column only the first makes a contribution, for the column's entry");
        assert!(read.iter().all(|width| *width == 0.0), "rows with nothing in the column read it empty: {read:?}");
        let mut one = empty.clone();
        one[ROWS / 2] = WIDE;
        let (read, made) = measured(ui, "one", &one);
        assert_eq!(made, 2, "of {ROWS} rows only the first, for the column's entry, and the one with content make a contribution");
        assert!(read[..ROWS / 2].iter().all(|width| *width == 0.0), "rows before the one with content read the column empty: {read:?}");
        assert!(read[ROWS / 2..].iter().all(|width| *width == WIDE), "the row with content and the rows after it read its width: {read:?}");
    });
}

/// What the rows of a chain (`chain`) showed, from the first row down.
type Links = [RefCell<Seen>; 3];
/// A body that shows the rows of a chain.
type Body = fn(&mut Ui, &Links);
/// The column of each row of a chain.
static LINKS: [ColumnKey; 3] = [ColumnKey::new("link 1"), ColumnKey::new("link 2"), ColumnKey::new("link 3")];
/// The height of a line of a chain's row.
const LINE: f32 = 10.0;

/// Rows under one another, each in a container of its own. The last row gives its column a width and is two lines high.
/// Any other row is so once the column of the row after it has a width, and is one line high until then. A row runs before
/// the one it waits for, so each sweep of the rows finds the column of one more row, from the last row up.
fn chain(ui: &mut Ui, rows: &Links) {
    for (at, (seen, link)) in rows.iter().zip(&LINKS).enumerate() {
        Panel::new().id_salt(("row", at)).show(ui, |ui, _| {
            let linked = LINKS.get(at + 1).is_none_or(|next| ambient_width(ui.ctx(), next, 0.0).is_some_and(|width| width > 0.0));
            let _ = ambient_width(ui.ctx(), link, if linked { WIDE } else { 0.0 });
            Probe::new(seen).size(Vec2::new(WIDE, if linked { 2.0 * LINE } else { LINE })).id_salt("lines").show(ui);
        });
    }
}

/// A row shows at the height it measured, in a container whose rows share columns and in the cells of a grid, also when
/// the columns take three sweeps to settle.
#[trial]
fn rows_that_wait_for_the_columns_of_later_rows_show_at_the_heights_they_measured() {
    static CELLS: [ColumnWidth; 1] = [ColumnWidth::Content];
    let bodies: [(&str, Body); 3] = [
        ("a group's rows", |ui, rows| {
            Slab::new(ContainerProps::new().label_column(true)).id_salt("group").show(ui, |ui, _| chain(ui, rows));
        }),
        ("a grid's cells", |ui, rows| {
            Panel::new().layout(BodyLayout::grid(&CELLS)).id_salt("grid").show(ui, |ui, _| chain(ui, rows));
        }),
        ("a fixed grid's cells", |ui, rows| {
            Panel::new().layout(BodyLayout::grid(&CELLS).fit(GridFit::Fixed)).id_salt("fixed").show(ui, |ui, _| chain(ui, rows));
        }),
    ];
    for (what, show) in bodies {
        let rows = Rc::<Links>::default();
        let shown = Rc::clone(&rows);
        let mut fixture = Fixture::new(move |ui| show(ui, &shown));
        fixture.settle();
        let rects: Vec<Rect> = rows.iter().map(|row| row.borrow().rect).collect();
        assert!(rects.iter().all(|rect| rect.height() > 1.5 * LINE), "{what}: every row is two lines high: {rects:?}");
        for pair in rects.windows(2) {
            assert!(pair[1].top() >= pair[0].bottom() - 0.5, "{what}: a row starts below the one before it: {rects:?}");
        }
        let passes: Vec<usize> = (0..4).map(|_| fixture.frame(Vec::new()).passes()).collect();
        assert_eq!(passes, [1; 4], "{what}: the rows are at rest");
    }
}
