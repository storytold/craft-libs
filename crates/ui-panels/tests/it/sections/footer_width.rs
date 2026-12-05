//! The width of a dialog footer's buttons: in a row each is as wide as the widest, in a column each takes the
//! column's width (storytold/photocraft#20855).

use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Stack;
use craft_ui::sections::{DialogRole, FooterBar, FooterButton};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};

/// A label longer than a dialog button's least width, as a translation of "Cancel" can be.
const LONG: &str = "Cancel and Discard Every Change";

/// The rect of each of `labels`, shown as dialog buttons in a footer bar, in a row or in a `column`.
fn button_rects(labels: &[&'static str], column: bool) -> Vec<Rect> {
    let roles = [DialogRole::Accept, DialogRole::Cancel, DialogRole::Other];
    let buttons: Vec<FooterButton> = labels.iter().zip(roles).map(|(label, role)| FooterButton::new(*label, role)).collect();
    let mut fixture = Fixture::new(move |ui| {
        if column {
            // A dialog's button column stands in a region as wide as its content, beside the body.
            Stack::new().show(ui, |ui, _| {
                FooterBar::buttons(buttons.clone()).column().show_footer(ui);
            });
        } else {
            FooterBar::buttons(buttons.clone()).show_footer(ui);
        }
    });
    fixture.room(Vec2::new(900.0, 400.0)).settle();
    labels.iter().map(|label| fixture.by_label(label).map_or(Rect::NOTHING, |target| target.rect)).collect()
}

fn widths(rects: &[Rect]) -> Vec<f32> {
    rects.iter().map(Rect::width).collect()
}

/// In a row, a label longer than the least width widens every button to the widest one's width, not just its own.
#[trial]
fn a_long_label_widens_every_button_in_a_footer_row() {
    let short = widths(&button_rects(&["OK", "Cancel"], false));
    let long = widths(&button_rects(&["OK", LONG], false));
    assert!(long[1] > short[1] + 1.0, "the long label widens its own button: {short:?} -> {long:?}");
    assert!(long[0] > short[0] + 1.0, "the long label widens OK too: {short:?} -> {long:?}");
    let widest = long.iter().copied().fold(0.0, f32::max);
    assert!(long.iter().all(|width| (width - widest).abs() < 0.5), "every button is as wide as the widest: {long:?}");
}

/// In a row of three, every button is as wide as the widest, whichever button holds the long label.
#[trial]
fn every_button_in_a_footer_row_is_as_wide_as_the_widest() {
    for labels in [[LONG, "Cancel", "Reset"], ["OK", "Cancel", LONG]] {
        let rects = button_rects(&labels, false);
        let widths = widths(&rects);
        assert!(rects.iter().all(|rect| rect.is_positive()), "{labels:?}: every button is shown: {rects:?}");
        let widest = widths.iter().copied().fold(0.0, f32::max);
        assert!(widths.iter().all(|width| (width - widest).abs() < 0.5), "{labels:?}: every button is as wide as the widest: {widths:?}");
    }
}

/// In a column, every button takes the column's width, which a long label widens.
#[trial]
fn every_button_in_a_footer_column_takes_the_columns_width() {
    let short = widths(&button_rects(&["OK", "Cancel"], true));
    let long = button_rects(&["OK", LONG], true);
    let widths = widths(&long);
    assert!(widths[0] > short[0] + 1.0, "the long label widens the column and OK with it: {short:?} -> {widths:?}");
    assert!((widths[0] - widths[1]).abs() < 0.5, "both buttons take the column's width: {widths:?}");
    assert!((long[0].min.x - long[1].min.x).abs() < 0.5, "the buttons share the column's start edge: {long:?}");
}

/// A settled footer row whose buttons take the widest label's room runs one pass a frame: measuring the labels to
/// find the widest leaves the kept layout of the footer as the shown buttons left it.
#[trial]
fn a_settled_footer_row_of_unequal_labels_runs_one_pass_a_frame() {
    let buttons: Vec<FooterButton> =
        [("OK", DialogRole::Accept), (LONG, DialogRole::Cancel)].into_iter().map(|(label, role)| FooterButton::new(label, role)).collect();
    let mut fixture = Fixture::new(move |ui| {
        FooterBar::buttons(buttons.clone()).show_footer(ui);
    });
    fixture.room(Vec2::new(900.0, 400.0)).settle();
    for _ in 0..3 {
        fixture.frame(Vec::new());
        assert_eq!(fixture.passes(), 1, "a settled footer asks for no discard pass");
    }
}
