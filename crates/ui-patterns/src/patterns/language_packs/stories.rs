//! Stories of `MissingPackBar`.

use super::{BarOffer, BarState, MissingPackBar};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

const MESSAGE: &str = "Konkani spelling and hyphenation need a Language pack.";

fn shown(ui: &mut Ui, bar: MissingPackBar) -> StoryOutput {
    let response = bar.show(ui);
    StoryOutput { clicked: response.clicked, ..StoryOutput::default() }
}

/// The bar once the list has the pack: Install with its size.
#[story(MissingPackBar, covers = [], drive = Drive::Never)]
fn missing_pack_bar(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, MissingPackBar::new(MESSAGE, BarOffer::install(1_900_000)))
}

/// The bar before the list is known: Get Language Pack.
#[story(MissingPackBar, covers = [], drive = Drive::Never)]
fn missing_pack_bar_get(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, MissingPackBar::new(MESSAGE, BarOffer::Get))
}

/// The bar while the pack installs, with its progress and no action.
#[story(MissingPackBar, covers = [], drive = Drive::Never)]
fn missing_pack_bar_installing(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, MissingPackBar::new(MESSAGE, BarOffer::install(1_900_000)).state(BarState::installing(29, 100)))
}

/// The bar after a failure: a bad notice with the error under the message.
#[story(MissingPackBar, covers = [], drive = Drive::Never)]
fn missing_pack_bar_error(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, MissingPackBar::new(MESSAGE, BarOffer::Get).error(Some("Couldn't get the list of languages: offline".to_string())))
}
