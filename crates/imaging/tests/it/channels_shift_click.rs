//! A Shift-click can request a toggle even when the list reports a range of just one row.

use std::cell::Cell;
use std::rc::Rc;

use craft_ui::testing::{Fixture, trial};
use egui::{Modifiers, Vec2};

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsEvent, ChannelsPanel};

#[trial]
fn shift_click_extends_even_on_the_first_targeted_channel() {
    let request = Rc::new(Cell::new(None));
    let out = Rc::clone(&request);
    let mut fixture = Fixture::new(move |ui| {
        let rows = ["Red", "Green", "Blue"].map(|name| {
            let mut row = ChannelRow::new(name, ChannelKind::Color, name);
            row.targeted = name != "Blue";
            row
        });
        for event in ChannelsPanel::new(&rows).show(ui).events {
            if let ChannelsEvent::Target { key, extend, .. } = event {
                out.set(Some((key, extend)));
            }
        }
    });
    fixture.room(Vec2::new(400.0, 320.0)).idle(4);
    for (name, mods) in [("Red", Modifiers::SHIFT), ("Green", Modifiers::SHIFT), ("Red", Modifiers::NONE)] {
        let row = fixture.by_label(name).expect("a colour channel");
        fixture.hold(mods).click(&row).hold(Modifiers::NONE).idle(4);
        assert_eq!(request.take(), Some((name, mods.shift)));
    }
}
