//! Stories of `StatusCard`.

use super::StatusCard;
use crate::buttons::Button;
use crate::contract::{Show as _, clicked};
use crate::style::TypeRole;
use crate::testing::{Drive, StoryData, StoryOutput, story};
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
