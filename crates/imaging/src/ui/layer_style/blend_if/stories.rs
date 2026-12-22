//! Stories of `BlendIfBar`: halves together (one triangle per pair), halves apart (split handles) and a ramp in a
//! channel's colour.

use craft_theme::Srgba;
use craft_ui::contract::Show as _;
use craft_ui::display::{Shade, Text};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use super::BlendIfBar;
use crate::layer_style::BlendIfRange;

#[story(BlendIfBar<'static>, covers = [], drive = Drive::Never, group = "Handles", title = "Unsplit pairs")]
fn blend_if_bar_unsplit(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    // The card's hint over both bars: the first case shows it.
    Text::new("Tab to a handle. Arrows move one level, Shift ten, Alt one half.").shade(Shade::Muted).show(ui);
    let (range, range_at) = data.value_at("range", BlendIfRange([30, 30, 220, 220]));
    BlendIfBar::new("Underlying Layer", range_at.bind(range)).show(ui).into()
}

#[story(BlendIfBar<'static>, covers = [Default], drive = Drive::Never, group = "Handles", title = "Split pairs (Alt-drag splits a pair)")]
fn blend_if_bar_split(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (range, range_at) = data.value_at("range", BlendIfRange([10, 60, 190, 240]));
    BlendIfBar::new("This Layer", range_at.bind(range)).show(ui).into()
}

#[story(BlendIfBar<'static>, covers = [], drive = Drive::Never, group = "Ramp", title = "Red channel (ramp to the channel's colour)")]
fn blend_if_bar_red(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (range, range_at) = data.value_at("range", BlendIfRange([0, 0, 255, 255]));
    BlendIfBar::new("This Layer", range_at.bind(range)).ramp_end(Srgba::rgb(1.0, 0.0, 0.0)).show(ui).into()
}
