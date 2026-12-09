//! Stories of `StatusCard`.

use super::{StatusCard, StatusHost};
use crate::buttons::Button;
use crate::contract::{Show as _, clicked};
use crate::style::TypeRole;
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use craft_theme::variant::Tone;
use egui::{Align2, Ui};

#[story(StatusCard, covers = [Default], drive = Drive::Never)]
fn status_card_plain(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    StatusCard::new("Drop files here").show(ui).into()
}

#[story(StatusCard, covers = [], drive = Drive::Never)]
fn status_card_countdown(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let button = Button::new("Show countdown").show(ui);
    let open = data.value("open", false);
    if clicked(&button) {
        *open = !*open;
    }
    if *open {
        let body = ui.max_rect();
        StatusCard::new("3").tone(Tone::Bad).role(TypeRole::Display).show_over(ui, body, Align2::CENTER_TOP);
    }
    button.into()
}

/// A card that says a countdown's large digit while keeping the room of the smaller phase words after it, so it holds
/// one size.
#[story(StatusCard, covers = [], drive = Drive::Never)]
fn status_card_reserved(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    StatusCard::new("3").tone(Tone::Bad).role(TypeRole::Display).reserve(TypeRole::Heading, ["● Recording", "Post-roll"]).show(ui).into()
}

fn open_status(fixture: &mut Fixture) {
    if let Some(button) = fixture.by_label("Show countdown") {
        fixture.click(&button);
    }
}

#[story(StatusHost, covers = [Default], drive = Drive::Custom(open_status))]
fn status_host(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    status_card_countdown(ui, data)
}
