//! Stories of `DetailText`.

use super::DetailText;
use crate::contract::Show as _;
use crate::display::Shade;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// A readout whose details show in its tooltip on hover or keyboard focus.
#[story(DetailText, covers = [Default], drive = Drive::Never)]
fn detail_text(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    DetailText::new("Cache: 40%", "Memory cache: 410 MiB of 1 GiB\nDisk cache: 96 MiB").show(ui).into()
}

/// The faint shade a status bar's trailing readout reads in.
#[story(DetailText, covers = [], drive = Drive::Never)]
fn detail_text_faint(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    DetailText::new("Version 2.4 (Vulkan)", "Build 2.4.1, graphics through Vulkan").shade(Shade::Faint).show(ui).into()
}
