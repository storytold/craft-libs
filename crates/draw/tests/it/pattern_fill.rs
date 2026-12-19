//! The Pattern Fill dialog's automation: its fields, set and confirmed through the host.

use craft_draw::ui::pattern::{PatternColors, PatternFillDialog, PatternFillOptions, PatternSwatch};
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::{Outcome as _, Show as _, clicked};
use craft_ui::dialog::{DialogHost, DialogId, DialogResult};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn swatches() -> Vec<PatternSwatch> {
    vec![PatternSwatch::new("bubbles", "Bubbles"), PatternSwatch::new("dots", "Dots")]
}

fn fields(host: &DialogHost, id: DialogId) -> Value {
    host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null)
}

/// A bitmap pattern lists its fields, refuses an unknown or malformed one, takes a scale held to its range, and OK
/// answers the set values; a preset pattern refuses the bitmap rows as inactive.
#[trial]
fn pattern_fill_automation_lists_sets_and_confirms_its_fields() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();

    let id = host.open(PatternFillDialog::new(PatternFillOptions::bitmap("bubbles"), swatches()));
    assert_eq!(fields(&host, id)["scale"], json!(100.0), "the opening scale is listed");
    assert!(host.set_json_field(&ctx, id, "depth", json!(3)).is_err(), "an unknown field is refused");
    assert!(host.set_json_field(&ctx, id, "pattern", json!("missing")).is_err(), "a pattern the app does not offer is refused");
    assert_eq!(host.set_json_field(&ctx, id, "scale", json!(250)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "scale", json!(5000)), Ok(()), "a scale past the range is held to it");
    assert_eq!(fields(&host, id)["scale"], json!(*PatternFillOptions::SCALE.end()));
    assert_eq!(host.set_json_field(&ctx, id, "scale", json!(250)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "pattern", json!("dots")), Ok(()));
    assert!(host.confirm::<PatternFillDialog>(&ctx), "OK is enabled");
    let options = host.take::<PatternFillDialog>().and_then(DialogResult::ok).expect("OK answers the options");
    assert_eq!((options.pattern.as_str(), options.scale), ("dots", 250.0), "the answer carries the set values");

    let colors = PatternColors::new(Srgba::BLACK, Srgba::WHITE);
    let id = host.open(PatternFillDialog::new(PatternFillOptions::preset("bubbles", colors), swatches()));
    assert!(host.set_json_field(&ctx, id, "scale", json!(200)).is_err(), "a bitmap row is inactive in preset mode");
    assert_eq!(host.set_json_field(&ctx, id, "colors", json!({ "foreground": Srgba::WHITE, "background": Srgba::BLACK })), Ok(()));
}

/// Whether a click reaches a canvas (a button stands in for it) under the Pattern Fill dialog of `options`.
fn reaches_canvas(options: PatternFillOptions) -> bool {
    let (host, canvas, reached) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
    let (shown, seen, took) = (Rc::clone(&host), Rc::clone(&canvas), Rc::clone(&reached));
    let mut fixture = Fixture::new(move |ui| {
        let surface = Button::new("Canvas").show(ui);
        seen.set(Some((surface.response().id, surface.response().rect.center())));
        if clicked(&surface) {
            took.set(true);
        }
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture.settle();
    let (id, at) = canvas.get().expect("the canvas showed");
    host.borrow_mut().open(PatternFillDialog::new(options, swatches()).canvas(id));
    fixture.idle(4);
    fixture.click_at(at).settle();
    reached.get()
}

/// A press on the document reaches the canvas under a bitmap Pattern Fill dialog whether or not Link with Layer is on,
/// so the pattern can be dragged either way; a preset pattern has no phase and leaves the canvas blocked.
#[trial]
fn a_pattern_drag_reaches_the_canvas_with_link_with_layer_on_or_off() {
    let mut linked = PatternFillOptions::bitmap("bubbles");
    linked.link = true;
    assert!(reaches_canvas(linked.clone()), "linked: the press reaches the canvas");
    let mut unlinked = linked;
    unlinked.link = false;
    assert!(reaches_canvas(unlinked), "unlinked: the press reaches the canvas");
    let preset = PatternFillOptions::preset("bubbles", PatternColors::new(Srgba::BLACK, Srgba::WHITE));
    assert!(!reaches_canvas(preset), "a preset pattern leaves the canvas blocked");
}
