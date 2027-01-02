//! The card of a plain tooltip.

use craft_ui::contract::tooltip::{DELAY, attach};
use craft_ui::contract::{Role, Tooltip};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Rect, Sense, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The height of the card that shows `text` as the tooltip of a plain response.
fn card_height(text: &'static str) -> f32 {
    let control = Rc::new(Cell::new(Rect::NOTHING));
    let shown = Rc::clone(&control);
    let tooltip = Tooltip::from(text);
    let mut fixture = Fixture::new(move |ui| {
        let response = ui.allocate_response(Vec2::splat(20.0), Sense::hover());
        shown.set(response.rect);
        attach(&response, &tooltip);
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(control.get().center())]);
    fixture.advance(DELAY * 2.0).frame(vec![]).settle();
    fixture.by_role(Role::TOOLTIP).first().expect("the tooltip shows after a rest").rect.height()
}

/// A card with more lines keeps the space above and below its text, so each further line adds the same height.
#[trial]
fn every_further_line_adds_the_same_height_to_a_tooltip_card() {
    let one = card_height("Keeps the layer");
    let two = card_height("Keeps the layer\nand its mask");
    let three = card_height("Keeps the layer\nand its mask\nand its name");
    assert!(((two - one) - (three - two)).abs() < 0.5, "cards of one, two and three lines are {one}, {two} and {three} high");
}
