//! The footer's layer style button follows the tree's `style_enabled` (photocraft#31405): greyed, it reports disabled
//! and a press opens no menu; enabled again, the press opens the effect list.

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::LayersPanel;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::Cell;
use std::rc::Rc;

const PANEL: Vec2 = Vec2::new(420.0, 560.0);
const STYLE: &str = "Add a layer style";
const EFFECT: &str = "Drop Shadow";

#[trial]
fn a_blocked_style_button_reports_disabled_and_opens_no_menu() {
    let blocked = Rc::new(Cell::new(true));
    let shared = Rc::clone(&blocked);
    let mut fixture = Fixture::new(move |ui| {
        let mut tree = FakeLayers::sample();
        tree.style_blocked = shared.get();
        let tree = craft_ui::contract::Tracked::new(tree);
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    let button = fixture.by_label(STYLE).expect("the footer shows the layer style button");
    assert!(fixture.tree().is_disabled_key(button.node), "a blocked layer style button is greyed");
    fixture.click(&button);
    fixture.idle(2);
    assert!(fixture.by_label(EFFECT).is_none(), "a press on the greyed button opens no menu");

    blocked.set(false);
    fixture.idle(2);
    let button = fixture.by_label(STYLE).unwrap();
    assert!(!fixture.tree().is_disabled_key(button.node), "the button is enabled again");
    fixture.click(&button);
    fixture.idle(2);
    assert!(fixture.by_label(EFFECT).is_some(), "the enabled button opens the effect list");
}
