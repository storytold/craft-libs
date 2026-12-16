//! The footer's New Layer button: greyed when the host says the document can't take a new layer
//! (storytold/photocraft#24475: Indexed Color, Bitmap and Multichannel).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersFooterAction, LayersFooterButton, LayersPanel};
use craft_layers::ui::tree::LayerRowKey;
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// The panel's room: tall enough for the sample tree and the footer.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

const NEW_LAYER: &str = "Create a new layer";

type Events = Rc<RefCell<Vec<LayersEvent<u32>>>>;

fn rig(no_new_layer: bool) -> (Fixture, Events) {
    let mut layers = FakeLayers::sample();
    layers.no_new_layer = no_new_layer;
    let tree = Tracked::new(layers);
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let panel = LayersPanel::new(&tree).show(ui);
        seen.borrow_mut().extend(panel.events);
    });
    fixture.room(PANEL).settle();
    (fixture, events)
}

fn new_layer_presses(no_new_layer: bool) -> (bool, usize) {
    let (mut fixture, events) = rig(no_new_layer);
    let button = fixture.by_label(NEW_LAYER).unwrap();
    let disabled = fixture.tree().is_disabled_key(button.node);
    fixture.click_at(button.center()).settle();
    let presses = events.borrow().iter().filter(|event| matches!(event, LayersEvent::Footer(LayersFooterAction::NewLayer { .. }))).count();
    (disabled, presses)
}

#[trial]
fn the_new_layer_button_is_enabled_by_default_and_reports_a_press() {
    assert_eq!(new_layer_presses(false), (false, 1));
}

#[trial]
fn a_document_that_takes_no_new_layer_greys_the_button_and_a_click_reports_nothing() {
    assert_eq!(new_layer_presses(true), (true, 0));
}

/// Only the click is greyed: a layer row dropped on New Layer is still reported, as before.
#[trial]
fn a_greyed_new_layer_button_still_takes_a_dropped_layer_row() {
    for no_new_layer in [false, true] {
        let (mut fixture, events) = rig(no_new_layer);
        let from = fixture.by_label("Title").unwrap().center();
        let to = fixture.by_label(NEW_LAYER).unwrap().center();
        fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
        let drops: Vec<_> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                LayersEvent::FooterDrop { button, rows, .. } => Some((*button, rows.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(drops, vec![(LayersFooterButton::NewLayer, vec![LayerRowKey::Layer(4)])], "no_new_layer {no_new_layer}");
    }
}
