//! The host's tooltip over the empty part of a layer row (`LayerTree::row_tip`, photocraft#32059).

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind};
use craft_ui::contract::Tracked;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

/// Rests the pointer at `at` for the tooltip's delay; the host's tooltips that show then.
fn tips_at(fixture: &mut Fixture, at: Pos2) -> Vec<String> {
    fixture.frame(vec![moved(at)]);
    fixture.advance(DELAY);
    fixture.settle();
    fixture.texts().iter().filter(|run| run.text.starts_with("About ")).map(|run| run.text.clone()).collect()
}

/// A rest right of the name shows the hovered row's own tooltip, on a selected and an unselected row and on a group; a
/// rest on the name shows none, and a press where the tooltip shows is still the row's.
#[trial]
fn the_empty_part_of_a_row_shows_that_rows_tooltip_and_stays_the_rows() {
    let mut tree = FakeLayers::default();
    let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), false);
    tree.add(None, LayerInfo::new("Red", LayerKind::Pixel), false);
    tree.selection.layers = vec![group];
    tree.selection.active = Some(group);
    tree.row_tip = Some(String::from("About {name}"));
    let tree = Tracked::new(tree);
    let events: Rc<RefCell<Vec<LayersEvent<u32>>>> = Rc::default();
    let seen = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(LayersPanel::new(&tree).show(ui).events));
    fixture.room(PANEL);
    fixture.settle();

    let mut empty = Pos2::ZERO;
    for name in ["Group", "Red"] {
        let row = fixture.by_label(name).expect("the layer's row").rect;
        let text = fixture.texts().iter().find(|run| run.text == name).expect("the name is painted").rect;
        empty = Pos2::new((text.right() + row.right()) / 2.0, row.center().y);
        assert_eq!(tips_at(&mut fixture, empty), [format!("About {name}")], "right of {name}");
        assert!(tips_at(&mut fixture, text.center()).is_empty(), "on the name {name}");
    }
    // The last row is the one not selected yet: a click on the selected one changes nothing.
    fixture.click_at(empty).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, LayersEvent::Select(_))), "a click right of the name selects the row");
}
