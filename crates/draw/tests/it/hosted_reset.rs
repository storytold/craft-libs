//! The Reset that a `DialogHost` runs on the open Pattern Fill, Slice Options and Divide Slice dialogs (`reset_by_id`).

use std::cell::RefCell;
use std::rc::Rc;

use craft_color_ui::ui::ColorChoice;
use craft_draw::ui::slice::{DivideBy, DivideSlices, DivideSlicesDialog, SliceOptions, SliceOptionsDialog};
use craft_draw::ui::{PatternFillDialog, PatternFillOptions, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::dialog::{DialogHost, DialogId, StackDialog as _};
use craft_ui::runtime::measure;
use craft_ui::testing::{Fixture, check_host_reset, check_reset_drops_answer, trial};
use egui::{Context, UiBuilder, Vec2};
use serde_json::{Value, json};

fn pattern_fill() -> PatternFillDialog {
    let swatches = vec![PatternSwatch::new("bubbles", "Bubbles"), PatternSwatch::new("dots", "Dots")];
    PatternFillDialog::new(PatternFillOptions::bitmap("bubbles"), swatches)
}

/// Divide Slice opens with both axes on. An axis that is turned off or counted another way comes back as it was.
#[trial]
fn the_host_resets_each_dialog_to_the_values_it_opened_with() {
    check_host_reset(|_| pattern_fill(), &[("pattern", json!("dots")), ("scale", json!(250.0)), ("angle", json!(45.0))]);
    check_host_reset(
        |_| SliceOptionsDialog::new(SliceOptions::default()),
        &[("name", json!("Hero")), ("url", json!("https://example.com/")), ("alt", json!("A hill")), ("background", json!("matte"))],
    );
    check_host_reset(
        |_| DivideSlicesDialog::new(DivideSlices::new(Some(DivideBy::Count(2)), Some(DivideBy::Count(3)))),
        &[("rows", json!(5)), ("columns", Value::Null), ("columnsBy", json!("size"))],
    );
}

#[trial]
fn a_reset_drops_a_slice_background_answer() {
    check_reset_drops_answer(
        |_| SliceOptionsDialog::new(SliceOptions::default()),
        |dialog| dialog.answer_color(ColorChoice::CUSTOM_KEY, Srgba::rgb(1.0, 0.0, 1.0)),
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
