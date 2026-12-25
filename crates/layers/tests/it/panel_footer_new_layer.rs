//! The footer's New Layer button follows the tree's `new_layer_enabled` (photocraft#24475): greyed, it reports disabled
//! and a press sends no event; enabled again, the press reports New Layer.

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersFooterAction, LayersPanel};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

const PANEL: Vec2 = Vec2::new(420.0, 560.0);
const NEW_LAYER: &str = "Create a new layer";

/// The panel over a tree whose New Layer is blocked or not, and the footer events it reported.
fn rig(blocked: &Rc<RefCell<bool>>) -> (Fixture, Rc<RefCell<Vec<LayersEvent<u32>>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shared, blocked) = (Rc::clone(&events), Rc::clone(blocked));
    let mut fixture = Fixture::new(move |ui| {
        let mut tree = FakeLayers::sample();
        tree.new_layer_blocked = *blocked.borrow();
        let tree = craft_ui::contract::Tracked::new(tree);
        shared.borrow_mut().extend(LayersPanel::new(&tree).show(ui).events);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, events)
}

fn new_layer_presses(events: &Rc<RefCell<Vec<LayersEvent<u32>>>>) -> usize {
    events.borrow().iter().filter(|event| matches!(event, LayersEvent::Footer(LayersFooterAction::NewLayer { .. }))).count()
}

#[trial]
fn a_blocked_new_layer_button_reports_disabled_and_sends_nothing() {
    let blocked = Rc::new(RefCell::new(true));
    let (mut fixture, events) = rig(&blocked);
    let button = fixture.by_label(NEW_LAYER).expect("the footer shows New Layer");
    assert!(fixture.tree().is_disabled_key(button.node), "a blocked New Layer is greyed");
    fixture.click(&button);
    assert_eq!(new_layer_presses(&events), 0, "a press on a greyed New Layer sends no event");

    *blocked.borrow_mut() = false;
    fixture.idle(2);
    let button = fixture.by_label(NEW_LAYER).unwrap();
    assert!(!fixture.tree().is_disabled_key(button.node), "the button is enabled again");
    fixture.click(&button);
    assert_eq!(new_layer_presses(&events), 1, "an enabled New Layer reports its press");
}
