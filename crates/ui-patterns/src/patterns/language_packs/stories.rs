//! Stories of `MissingPackBar`.

use super::{BarOffer, BarResponse, BarState, MissingPackBar};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

const MESSAGE: &str = "Konkani spelling and hyphenation need a Language pack.";

fn output(response: BarResponse) -> StoryOutput {
    StoryOutput { clicked: response.clicked, ..StoryOutput::default() }
}

/// The list has the pack: Install, with its size.
#[story(MissingPackBar, covers = [], drive = Drive::Never)]
fn missing_pack_bar_install(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    output(MissingPackBar::new(MESSAGE, BarOffer::install(1_900_000)).show(ui))
}

/// No list yet: Get Language Pack, after a failed try.
#[story(MissingPackBar, covers = [], drive = Drive::Never)]
fn missing_pack_bar_get_after_an_error(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    output(MissingPackBar::new(MESSAGE, BarOffer::Get).error(Some("Couldn't get the list of languages: offline".into())).show(ui))
}

/// The pack installing: no action, and its progress.
#[story(MissingPackBar, covers = [], drive = Drive::Never)]
fn missing_pack_bar_installing(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    output(MissingPackBar::new(MESSAGE, BarOffer::install(100)).state(BarState::installing(29, 100)).show(ui))
}
