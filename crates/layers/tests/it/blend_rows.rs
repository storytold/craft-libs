//! `BlendRows`: a percent field keeps its side label while the field's tooltip shows.

use craft_layers::ui::mock::FakeLayers;
use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_layers::ui::rows::{BlendRows, LayerPropertyEdit};
use craft_layers::ui::tree::{LayerProperties, LayerTree as _};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect};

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

/// An Opacity typed past 0 to 100 is held to the range and reported, so the app can answer with its range alert, and
/// the edit it commits stays inside the range. Reported alongside the edits rather than instead of them: the host
/// applies the held value and shows the alert in the same pass.
#[trial]
fn an_opacity_typed_past_the_range_is_held_and_reported() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let reported = Rc::new(Cell::new(false));
    let committed = Rc::new(Cell::new(None));
    let (saw, took) = (reported.clone(), committed.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        let mut properties = LayerProperties::new("normal");
        properties.opacity = 80.0;
        properties.editable = true;
        let out = BlendRows::new(Some(&properties), &modes).show(ui);
        if out.out_of_range.is_some() {
            saw.set(true);
        }
        for event in &out.events {
            if let LayerPropertyEdit::Opacity(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) = event {
                took.set(Some(*after));
            }
        }
    });
    fixture.settle();
    let field = fixture.by_label("Opacity").expect("the Opacity field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("150").key(Key::Enter, Modifiers::NONE).settle();

    assert!(reported.get(), "the rows report the entry for the app's alert");
    let value = committed.get().expect("the field commits an edit");
    assert!((0.0..=100.0).contains(&value), "the committed opacity stays inside the range, got {value}");
    assert!(value > 80.0, "150 is held to the top of the range, above where it started: {value}");
}
