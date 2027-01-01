//! The Reset that a `DialogHost` runs on the open Pattern Fill, Slice Options and Divide Slice dialogs (`reset_by_id`).

use std::cell::RefCell;
use std::rc::Rc;

use craft_draw::ui::slice::{DivideBy, DivideSlices, DivideSlicesDialog, SliceOptions, SliceOptionsDialog};
use craft_draw::ui::{PatternFillDialog, PatternFillOptions, PatternSwatch};
use craft_ui::dialog::{DialogHost, DialogId, StackDialog};
use craft_ui::runtime::measure;
use craft_ui::testing::{Fixture, trial};
use egui::{Context, UiBuilder, Vec2};
use serde_json::{Value, json};

/// A fixture that runs `host` every pass.
fn fixture(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let shown = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    fixture
}

/// Opens `make()` on a host and sets each field of `edits` in turn, to a value the dialog does not open with, before the
/// first pass and after ten. The host then has something to reset. Its Reset restores every listed field before the next
/// pass, and nothing is left to reset, then and after more passes. A second Reset runs and changes nothing.
fn resets<D: StackDialog>(make: impl Fn() -> D, edits: &[(&str, Value)]) {
    for passes in [0, 10] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(make());
        fixture.idle(passes);
        let listed = || host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields);
        let opened = listed();
        assert!(!host.borrow().can_reset_by_id(id), "after {passes} passes: the dialog opens with nothing to reset");
        for (field, value) in edits {
            let case = format!("{field} set after {passes} passes");
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value.clone()), Ok(()), "{case}: the field takes {value}");
            assert_ne!(listed(), opened, "{case}: the dialog opened with another value");
            for edited in [true, false] {
                assert_eq!(host.borrow().can_reset_by_id(id), edited, "{case}: there is something to reset until the first Reset");
                assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: the dialog has a Reset");
                assert_eq!(listed(), opened, "{case}: every field is as it was before the next pass");
            }
        }
        fixture.idle(4);
        assert_eq!(listed(), opened, "after {passes} passes: the next ones keep every field");
        assert!(!host.borrow().can_reset_by_id(id), "after {passes} passes: the next ones leave nothing to reset");
    }
}

fn pattern_fill() -> PatternFillDialog {
    let swatches = vec![PatternSwatch::new("bubbles", "Bubbles"), PatternSwatch::new("dots", "Dots")];
    PatternFillDialog::new(PatternFillOptions::bitmap("bubbles"), swatches)
}

/// Divide Slice opens with both axes on. An axis that is turned off or counted another way comes back as it was.
#[trial]
fn the_host_resets_each_dialog_to_the_values_it_opened_with() {
    resets(pattern_fill, &[("pattern", json!("dots")), ("scale", json!(250.0)), ("angle", json!(45.0))]);
    resets(
        || SliceOptionsDialog::new(SliceOptions::default()),
        &[("name", json!("Hero")), ("url", json!("https://example.com/")), ("alt", json!("A hill")), ("background", json!("matte"))],
    );
    resets(
        || DivideSlicesDialog::new(DivideSlices::new(Some(DivideBy::Count(2)), Some(DivideBy::Count(3)))),
        &[("rows", json!(5)), ("columns", Value::Null), ("columnsBy", json!("size"))],
    );
}

/// The app refreshes its preview of the fill while the dialog says that the values changed. A field that automation sets, a
/// phase that the app's canvas drag sets and a Reset of the host change them between two passes. The dialog says so at
/// once, and in the next pass to an app that asks it once the host has shown it. A Reset that finds nothing to restore is
/// no change. A host that is measured before it shows says the same.
#[trial]
fn a_change_between_two_passes_is_told_at_once_and_in_the_next_pass() {
    type Change = fn(&mut DialogHost, &Context, DialogId);
    let cases: &[(&str, bool, Change)] = &[
        ("a set scale", true, |host, ctx, id| assert_eq!(host.set_json_field(ctx, id, "scale", json!(250.0)), Ok(()))),
        ("a dragged phase", true, |host, _, _| host.get_mut::<PatternFillDialog>().expect("the dialog is open").set_phase([3.0, 4.0])),
        ("a Reset", true, |host, ctx, id| assert!(host.reset_by_id(ctx, id), "the dialog has a Reset")),
        ("a second Reset", false, |host, ctx, id| assert!(host.reset_by_id(ctx, id), "the dialog has a Reset")),
    ];
    for measured in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let told = Rc::new(RefCell::new(Vec::new()));
        let (shown, asked) = (Rc::clone(&host), Rc::clone(&told));
        let mut fixture = Fixture::new(move |ui| {
            if measured {
                let ctx = ui.ctx().clone();
                let builder = UiBuilder::new().sizing_pass().invisible();
                measure::run(&ctx, || ui.scope_builder(builder, |ui| shown.borrow_mut().run(ui)));
            }
            shown.borrow_mut().run(ui);
            asked.borrow_mut().extend(shown.borrow().get::<PatternFillDialog>().map(PatternFillDialog::changed));
        });
        fixture.room(Vec2::new(900.0, 700.0));
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(pattern_fill());
        fixture.idle(4);
        assert_eq!(told.borrow().last(), Some(&false), "measured {measured}: a pass without input changes nothing");
        for &(what, changes, change) in cases {
            let case = format!("{what}, measured {measured}");
            told.borrow_mut().clear();
            change(&mut host.borrow_mut(), &ctx, id);
            let at_once = host.borrow().get::<PatternFillDialog>().map(PatternFillDialog::changed);
            assert_eq!(at_once, Some(changes), "{case}: whether the dialog tells a change before the next pass");
            fixture.idle(3);
            let told = told.borrow();
            assert_eq!(told.first(), Some(&changes), "{case}: whether the next pass tells a change");
            assert!(told.len() > 1 && !told[1..].contains(&true), "{case}: the passes after it tell none: {told:?}");
        }
    }
}
