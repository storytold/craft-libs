//! A read-only row whose value has no break opportunity wraps inside the dialog: the dialog keeps to its share of the
//! window rather than growing to the value's one-line width.

use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog};
use craft_ui::testing::snapshot::layer_rects;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

#[trial]
fn a_long_unbroken_read_only_value_wraps_inside_the_dialog() {
    let room = vec2(900.0, 700.0);
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        ParamDialog::new("long", "Document Properties", vec![Param::read_only_text("file", "File", "a".repeat(240))])
            .values(Bind::bound(&mut fields))
            .show(ui);
    });
    fixture.room(room);
    fixture.settle();
    let layers = layer_rects(fixture.ctx());
    let dialog = layers.first().expect("the dialog layer");
    assert!(dialog.left() >= 0.0 && dialog.right() <= room.x, "the dialog stays inside the window: {dialog:?}");
}

/// A read-only row's action button (`Param::action`) stands in the row, keyed under the dialog, and a press reports
/// its action as the dialog's action, as a footer button that stays open does. Guards the button that computes a
/// row's text (a Calculate beside a disk-space estimate) reaching the host from the body rather than the footer.
#[trial]
fn a_read_only_rows_action_button_reports_its_action() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let reported = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut fields = DialogFields::new();
        let rows = vec![Param::read_only_text("sizes", "Disk space", "—").action("calculate", "Calculate")];
        let out = ParamDialog::new("pm", "Project Manager", rows).values(Bind::bound(&mut fields)).show(ui);
        reported.borrow_mut().extend(out.action);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.key_of(*key) == Some("pm.calculate")).expect("the row's button is keyed pm.calculate");
    let button = fixture.target(key).expect("the row's button is shown");
    fixture.click(&button).settle();
    assert_eq!(seen.borrow().as_slice(), ["calculate"], "the press reports the row's action once");
}

/// A number row with a unit shows the unit's symbol after the number, as the parameter says.
#[trial]
fn a_number_row_shows_its_unit_after_the_number() {
    use craft_ui::runtime::env::UnitKind;
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        let rows = vec![Param::number("width", "Width", 0.01, 0.001, 3).unit(UnitKind::Inches)];
        ParamDialog::new("units", "Hairlines", rows).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    assert!(
        fixture.texts().iter().any(|run| run.text == "in"),
        "the unit symbol is painted: {:?}",
        fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    );
}
