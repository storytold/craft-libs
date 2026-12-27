//! The row the host reveals scrolls wholly into view, and a row already in view leaves the list where it is.

use std::cell::Cell;
use std::rc::Rc;

use craft_ui::testing::{Fixture, trial};
use egui::Vec2;

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsPanel};

const LAST: usize = 24;

fn in_view(fixture: &Fixture, name: &str) -> bool {
    let list = fixture.by_label("Channels").expect("the rows list is shown").rect;
    fixture.by_label(name).is_some_and(|row| list.contains_rect(row.rect))
}

#[trial]
fn a_revealed_row_scrolls_wholly_into_view() {
    let asked: Rc<Cell<Option<usize>>> = Rc::default();
    let reveal = Rc::clone(&asked);
    let mut fixture = Fixture::new(move |ui| {
        let rows: Vec<_> = (0..=LAST).map(|n| ChannelRow::new(n, ChannelKind::Alpha(Default::default()), format!("Channel {n:02}"))).collect();
        let mut panel = ChannelsPanel::new(&rows);
        if let Some(key) = reveal.take() {
            panel = panel.reveal(key);
        }
        let _ = panel.show(ui);
    });
    fixture.room(Vec2::new(400.0, 320.0)).idle(4);
    assert!(in_view(&fixture, "Channel 00") && !in_view(&fixture, "Channel 24"), "the panel starts at the top");

    asked.set(Some(LAST));
    fixture.idle(4);
    assert!(in_view(&fixture, "Channel 24"), "the revealed row is wholly in view");
    assert!(!in_view(&fixture, "Channel 00"), "the top scrolled away");

    let before = fixture.by_label("Channel 24").expect("the row is drawn").rect;
    asked.set(Some(LAST - 1));
    fixture.idle(4);
    assert_eq!(fixture.by_label("Channel 24").expect("the row is drawn").rect, before, "a row in view does not move the list");
}
