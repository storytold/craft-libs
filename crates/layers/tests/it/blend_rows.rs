//! `BlendRows`: a percent field keeps its side label while the field's tooltip shows.

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::rows::BlendRows;
use craft_layers::ui::tree::{LayerProperties, LayerTree as _};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::Rect;

/// The rect of the run whose text starts with `start`, if the last frame painted one.
fn run(fixture: &Fixture, start: &str) -> Option<Rect> {
    fixture.texts().iter().find(|run| run.text.starts_with(start)).map(|run| run.rect)
}

#[trial]
fn a_field_keeps_its_side_label_while_its_tooltip_shows() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.opacity = 80.0;
    properties.editable = true;
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        let _ = BlendRows::new(Some(&properties), &modes).show(ui);
    });
    fixture.settle();
    let label = run(&fixture, "Opacity").expect("the Opacity label shows");
    let value = run(&fixture, "80").expect("the Opacity value shows");
    fixture.frame(vec![moved(value.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let texts: Vec<_> = fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect();
    let shown: Vec<Rect> = fixture.texts().iter().filter(|run| run.text.starts_with("Opacity")).map(|run| run.rect).collect();
    assert!(shown.len() >= 2, "the tooltip shows beside the label: {texts:?}");
    assert!(shown.contains(&label), "the label stays where it was while the tooltip shows: {label:?} in {texts:?}");
}

/// The lock row's edits after one click on Lock all, with the document taking locks or not.
fn lock_all_click(locks_enabled: bool) -> (Vec<craft_layers::ui::rows::LayerPropertyEdit>, bool) {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.locks_enabled = locks_enabled;
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        seen.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
    });
    fixture.settle();
    let lock_all = fixture.by_label("Lock all").expect("the Lock all button");
    let described = fixture.tree().description_of(lock_all.node).is_some_and(|text| text.contains("not available in this color mode"));
    let disabled = fixture.tree().is_disabled_key(lock_all.node) && described;
    fixture.click(&lock_all).settle();
    let edits = events.borrow().clone();
    (edits, disabled)
}

#[trial]
fn locks_grey_out_and_send_nothing_where_the_document_takes_none() {
    let (edits, disabled) = lock_all_click(true);
    assert!(!disabled && !edits.is_empty(), "with locks enabled a click on Lock all asks for it: {edits:?}");
    let (edits, disabled) = lock_all_click(false);
    assert!(disabled, "Lock all is reported disabled, its description saying why");
    assert!(edits.is_empty(), "a click on a disabled lock sends nothing: {edits:?}");
}
