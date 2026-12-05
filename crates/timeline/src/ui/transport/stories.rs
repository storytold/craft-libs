//! Stories of the transport bar and the media controls.

use super::{MediaControls, TransportBar, TransportBarSettings, TransportButton};
use craft_ui::bars::BarBackgroundPress;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::display::{Picture, PictureSize};
use craft_ui::layout_components::Stack;
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(TransportBar<'static>, covers = [Default], drive = Drive::Never)]
fn transport_bar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (settings, settings_at) = data.value_at("settings", TransportBarSettings::default());
    TransportBar::new("Program transport", &TransportButton::PROGRAM).playing(true).looping(true).settings(settings_at.bind(settings)).show(ui).into()
}

#[story(MediaControls, covers = [Default], drive = Drive::Never)]
fn media_controls(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    MediaControls::new("Media controls", 12.5, 65.0).trim((5.0, 55.0)).show(ui).into()
}

#[story(MediaControls, covers = [Invalid], drive = Drive::Never)]
fn media_controls_invalid(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    MediaControls::new("Media controls", 0.0, 0.0).error("No sound: the clip has no audio track").show(ui).into()
}

/// The controls over the picture they play: the over-picture pill, flat buttons, the accent fill under a small dot
/// thumb, and no trim ends on an untrimmed clip.
#[story(MediaControls, covers = [], drive = Drive::Never)]
fn media_controls_over_picture(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let stage = Picture::painter("Checker stage", ThumbAspect::new(16, 9), |cx, rect| cx.checker(rect))
        .extent(PictureSize::Thumb(ThumbSize::Large))
        .show(ui)
        .rect;
    let shown = Stack::new().show_at(ui, stage, |ui, _| MediaControls::new("Media controls", 12.5, 65.0).trim((0.0, 65.0)).over_picture().show(ui));
    match shown.inner {
        Some(controls) => controls.into(),
        None => shown.output.into(),
    }
}

#[story(MediaControls, covers = [], drive = Drive::Never)]
fn media_controls_background_press(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    MediaControls::new("Media controls", 12.5, 65.0).background_press(BarBackgroundPress::Absorb).show(ui).into()
}
