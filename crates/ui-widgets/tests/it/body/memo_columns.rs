//! Memoized rows in a field group share its label column: the column is as wide as the widest label whichever rows run
//! in a pass (the pointer over one runs only that one), and a label that widens or narrows it moves every row in the
//! frame it changed.

use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, Show as _, ShowContainer as _, Tracked};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, MemoRun, forget_measurements, last_frame_memo_runs_by_pass, trial};
use egui::{Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The rows' labels, of clearly different widths, the widest in the middle.
const LABELS: [&str; 3] = ["W", "A much wider label", "Mid"];

/// Each row's label, a value of the app's model the row's props hold: an app edits it and the row runs.
type Labels = Rc<RefCell<Vec<Tracked<String>>>>;

#[derive(MemoProps)]
struct LabelledRow<'a> {
    label: &'a Tracked<String>,
    at: usize,
}

fn labelled_row(props: &mut LabelledRow<'_>, ui: &mut Ui) {
    Field::new(props.label.as_str().to_owned()).show(ui, |ui, _| {
        Button::new(format!("Act {}", props.at)).show(ui);
    });
}

/// A field group of one memoized row per label in `labels`.
fn rows(labels: &Labels) -> Fixture {
    let shown = Rc::clone(labels);
    let mut fixture = Fixture::new(move |ui| {
        let labels = shown.borrow();
        FieldGroup::new("Rows").show(ui, |ui, _| {
            for (at, label) in labels.iter().enumerate() {
                let _ = MemoView::new(("row", at), LabelledRow { label, at }, labelled_row).show(ui);
            }
        });
    });
    fixture.room(Vec2::new(480.0, 300.0)).settle();
    fixture
}

/// The model's labels, `LABELS` at first.
fn labels() -> Labels {
    Rc::new(RefCell::new(LABELS.map(|label| Tracked::new(label.to_owned())).into_iter().collect()))
}

/// Each row's control rect, in row order: the control a row's field labels with its label.
fn controls(fixture: &Fixture, labels: &Labels) -> Vec<Rect> {
    labels.borrow().iter().map(|label| fixture.by_label(label.as_str()).expect("every row shows its control").rect).collect()
}

/// The left edges of `rects`, which share one column when they are all equal.
fn lefts(rects: &[Rect]) -> Vec<f32> {
    rects.iter().map(|rect| rect.left()).collect()
}

#[trial]
fn memoized_rows_keep_one_label_column_while_one_of_them_runs() {
    let labels = labels();
    let mut fixture = rows(&labels);
    let settled = controls(&fixture, &labels);
    let left = settled[0].left();
    assert!(lefts(&settled).iter().all(|x| (x - left).abs() < 0.5), "the settled rows share one column: {:?}", lefts(&settled));
    for at in 0..LABELS.len() {
        for _ in 0..2 {
            // The group measures its rows again in this frame (a rerun pass does in an app) while the pointer runs one.
            forget_measurements(fixture.ctx());
            fixture.frame(vec![moved(settled[at].center())]);
            assert_eq!(controls(&fixture, &labels), settled, "the rows hold still with the pointer over row {at}");
        }
    }
}

/// An edit of a row's label that widens the column runs every row that read it: each control moves to the new column
/// in the frame of the edit.
#[trial]
fn a_label_that_widens_the_column_moves_every_memoized_row() {
    let labels = labels();
    let mut fixture = rows(&labels);
    let before = controls(&fixture, &labels);
    labels.borrow_mut()[2].edit(|label| *label = "A label wider than every other one".to_owned());
    fixture.frame(vec![]);
    let after = controls(&fixture, &labels);
    let left = after[0].left();
    assert!(left > before[0].left() + 1.0, "the column widened: {:?} -> {:?}", lefts(&before), lefts(&after));
    assert!(lefts(&after).iter().all(|x| (x - left).abs() < 0.5), "every row moved to the new column in the same frame: {:?}", lefts(&after));
    fixture.idle(3);
    assert_eq!(controls(&fixture, &labels), after, "the rows stay at the new column");
}

/// An edit that shortens the widest label narrows the column: every control moves to the new column in that frame.
#[trial]
fn a_label_that_narrows_the_column_moves_every_memoized_row() {
    let labels = labels();
    let mut fixture = rows(&labels);
    let before = controls(&fixture, &labels);
    labels.borrow_mut()[1].edit(|label| *label = "B".to_owned());
    fixture.frame(vec![]);
    let after = controls(&fixture, &labels);
    let left = after[0].left();
    assert!(left < before[0].left() - 1.0, "the column narrowed: {:?} -> {:?}", lefts(&before), lefts(&after));
    assert!(lefts(&after).iter().all(|x| (x - left).abs() < 0.5), "every row moved to the new column in the same frame: {:?}", lefts(&after));
    fixture.idle(3);
    assert_eq!(controls(&fixture, &labels), after, "the rows stay at the new column");
}

/// The rows that ran in the last frame, and how many passes it had.
fn rows_ran(fixture: &Fixture) -> (usize, usize) {
    let runs = last_frame_memo_runs_by_pass(fixture.ctx());
    let mut passes: Vec<u64> = runs.iter().map(|(pass, ..)| *pass).collect();
    passes.dedup();
    let ran = runs.iter().filter(|(_, name, _, run)| name.contains("LabelledRow") && *run == MemoRun::Ran).count();
    (ran, passes.len())
}

/// In a settled group the pointer over one row runs that row only, in one pass: its unchanged reports to the column
/// ask for no second measure. A frame with nothing new runs none.
#[trial]
fn a_hover_runs_only_the_hovered_memoized_row() {
    let labels = labels();
    let mut fixture = rows(&labels);
    let settled = controls(&fixture, &labels);
    fixture.frame(vec![moved(settled[1].center())]);
    assert_eq!(rows_ran(&fixture), (1, 1), "the hovered row ran, alone, in one pass");
    // The row's hover fade runs it, asking for each next frame, until it ends.
    for _ in 0..30 {
        fixture.frame(vec![]);
        if !fixture.repaint_requested() {
            break;
        }
    }
    fixture.frame(vec![]);
    assert_eq!(rows_ran(&fixture).0, 0, "an idle frame runs no row");
    assert_eq!(controls(&fixture, &labels), settled, "the rows hold still");
}
