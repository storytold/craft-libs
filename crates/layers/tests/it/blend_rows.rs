//! `BlendRows`: a percent field keeps its side label while the field's tooltip shows; Tab cycles between Opacity and
//! Fill, except for a group or a locked layer.

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::rows::{BlendRows, LayerPropertyEdit};
use craft_layers::ui::tree::{LayerProperties, LayerTree as _};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect};
use std::cell::RefCell;
use std::rc::Rc;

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

/// Tab and Shift+Tab in Opacity or Fill commit the typed value and move to the other field with its whole value
/// selected, so the next typing replaces it; neither key leaves the pair for a lock button or the blend list
/// (photocraft#19889).
#[trial]
fn tab_in_opacity_or_fill_moves_to_the_other_field_with_its_value_selected() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut start = LayerProperties::new("normal");
    start.editable = true;
    let properties = Rc::new(RefCell::new(start));
    let held = properties.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        let shown = held.borrow().clone();
        let out = BlendRows::new(Some(&shown), &modes).show(ui);
        let mut props = held.borrow_mut();
        for event in out.events {
            match event {
                LayerPropertyEdit::Opacity(edit) => _ = edit.apply(&mut props.opacity),
                LayerPropertyEdit::Fill(edit) => _ = edit.apply(&mut props.fill),
                _ => {}
            }
        }
    });
    fixture.settle();
    let focused_on = |fixture: &Fixture, label: &str| fixture.tree().focused_key() == fixture.by_label(label).expect("the field shows").node;

    let opacity = fixture.by_label("Opacity").expect("the Opacity field shows");
    fixture.click(&opacity).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("50").key(Key::Tab, Modifiers::NONE).settle();
    assert!(focused_on(&fixture, "Fill"), "Tab in Opacity moves to Fill");
    fixture.type_text("40").key(Key::Tab, Modifiers::SHIFT).settle();
    assert!(focused_on(&fixture, "Opacity"), "Shift+Tab in Fill moves to Opacity");
    fixture.type_text("70").key(Key::Tab, Modifiers::SHIFT).settle();
    assert!(focused_on(&fixture, "Fill"), "Shift+Tab in Opacity moves to Fill");
    fixture.type_text("30").key(Key::Tab, Modifiers::NONE).settle();
    assert!(focused_on(&fixture, "Opacity"), "Tab in Fill wraps to Opacity");

    let props = properties.borrow();
    assert!((props.opacity - 70.0).abs() < 1e-9, "each Tab committed Opacity, and typing replaced the value: {}", props.opacity);
    assert!((props.fill - 30.0).abs() < 1e-9, "each Tab committed Fill, and typing replaced the value: {}", props.fill);
}

/// A group, or a layer with a lock on, keeps the panel's Tab order: Tab in Opacity does not jump to Fill
/// (photocraft#19889).
#[trial]
fn tab_in_opacity_keeps_the_panels_order_for_a_group_or_a_locked_layer() {
    for locked in [false, true] {
        let modes = FakeLayers::sample().blend_modes(locked, "normal");
        let mut properties = LayerProperties::new("normal");
        properties.editable = true;
        properties.group = !locked;
        properties.locks.position = locked;
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(320.0);
            let _ = BlendRows::new(Some(&properties), &modes).show(ui);
        });
        fixture.settle();
        let opacity = fixture.by_label("Opacity").expect("the Opacity field shows");
        fixture.click(&opacity).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let fill = fixture.by_label("Fill").expect("the Fill field shows").node;
        assert!(fixture.tree().focused_key() != fill, "Tab in Opacity keeps the panel's order (locked: {locked})");
    }
}
