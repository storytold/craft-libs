//! Memoized rows in a field group share its label column: the column is as wide as the widest label whichever rows run
//! in a pass (the pointer over one runs only that one).

use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, forget_measurements, trial};
use egui::{Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The rows' labels, of clearly different widths, the widest in the middle.
const LABELS: [&str; 3] = ["W", "A much wider label", "Mid"];

#[derive(MemoProps)]
struct LabelledRow<'a> {
    label: &'a str,
    at: usize,
}

fn labelled_row(props: &mut LabelledRow<'_>, ui: &mut Ui) {
    Field::new(props.label.to_owned()).show(ui, |ui, _| {
        Button::new(format!("Act {}", props.at)).show(ui);
    });
}

/// A field group of one memoized row per label in `labels`.
fn rows(labels: &Rc<RefCell<Vec<String>>>) -> Fixture {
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

/// Each row's control rect, in row order: the control a row's field labels with its label.
fn controls(fixture: &Fixture, labels: &Rc<RefCell<Vec<String>>>) -> Vec<Rect> {
    labels.borrow().iter().map(|label| fixture.by_label(label).expect("every row shows its control").rect).collect()
}

/// The left edges of `rects`, which share one column when they are all equal.
fn lefts(rects: &[Rect]) -> Vec<f32> {
    rects.iter().map(|rect| rect.left()).collect()
}

#[trial]
fn memoized_rows_keep_one_label_column_while_one_of_them_runs() {
    let labels = Rc::new(RefCell::new(LABELS.map(str::to_owned).to_vec()));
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
