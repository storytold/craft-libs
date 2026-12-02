//! `ColumnGroup`: what a row's width report costs a measuring run.

use craft_behavior::ColumnKey;
use craft_ui::layout::{ColumnGroup, ambient_width};
use craft_ui::testing::{Frames, measured_contributions, measuring_run, trial};
use egui::Ui;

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

/// Count relation: a row with nothing in a column (a menu row without a mark) cannot widen it, so its report makes no
/// contribution and reads the column as wide as the rows before it made it. Each row with content makes one.
#[trial]
fn a_row_with_no_width_in_a_column_makes_no_contribution() {
    let mut frames = Frames::new();
    frames.frame(Vec::new(), |ui| {
        // The first run makes this pass's count start from it.
        let (_, first) = measured(ui, "first", &[WIDE]);
        assert_eq!(first, 1, "a row with content in the column makes one contribution");
        let empty = vec![0.0; ROWS];
        let (read, made) = measured(ui, "empty", &empty);
        assert_eq!(made, 0, "{ROWS} rows with nothing in the column make no contribution");
        assert!(read.iter().all(|width| *width == 0.0), "rows with nothing in the column read it empty: {read:?}");
        let mut one = empty.clone();
        one[ROWS / 2] = WIDE;
        let (read, made) = measured(ui, "one", &one);
        assert_eq!(made, 1, "of {ROWS} rows only the one with content in the column makes a contribution");
        assert!(read[..ROWS / 2].iter().all(|width| *width == 0.0), "rows before the one with content read the column empty: {read:?}");
        assert!(read[ROWS / 2..].iter().all(|width| *width == WIDE), "the row with content and the rows after it read its width: {read:?}");
    });
}
