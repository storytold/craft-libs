//! Stories of the transport bar and the media controls.

use super::{MediaControls, TransportBar, TransportBarSettings, TransportButton, TransportLook};
use craft_behavior::IconId;
use craft_ui::bars::BarBackgroundPress;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::display::{Picture, PictureSize, Text};
use craft_ui::layout_components::Stack;
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use egui::{Key, Modifiers, Ui};

#[story(TransportBar<'static>, covers = [Default], drive = Drive::Never)]
fn transport_bar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (settings, settings_at) = data.value_at("settings", TransportBarSettings::default());
    TransportBar::new("Program transport", &TransportButton::PROGRAM).playing(true).looping(true).settings(settings_at.bind(settings)).show(ui).into()
}

/// The media look (FilmCraft's): the code-drawn glyphs at the tool size, Loop lit in the accent ink.
#[story(TransportBar<'static>, covers = [], drive = Drive::Never)]
fn transport_bar_media(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(TransportLook::Media);
        },
        |ui| TransportBar::new("Program transport", &TransportButton::PROGRAM).playing(true).looping(true).editable(false).show(ui),
    )
    .into()
}

/// The sequencer's buttons: the pattern/song switch, Play and Stop in one capsule, then Record in its own slot.
const SEQUENCER: [TransportButton; 4] = [TransportButton::Mode, TransportButton::PlayStop, TransportButton::Stop, TransportButton::Record];

/// The sequencer look: stopped in pattern mode, then playing and recording in song mode.
#[story(TransportBar<'static>, covers = [], drive = Drive::Never)]
fn transport_bar_sequencer(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(TransportLook::Sequencer).set(craft_ui::buttons::SwitchTones::Status);
        },
        |ui| {
            Stack::new().show(ui, |ui, _| {
                let _ = TransportBar::new("Sequencer transport, stopped", &SEQUENCER).show(ui);
                TransportBar::new("Sequencer transport, playing", &SEQUENCER).song(true).playing(true).recording(true).show(ui)
            })
        },
    );
    match shown.inner {
        Some(bar) => bar.into(),
        None => shown.output.into(),
    }
}

#[story(TransportBar<'static>, covers = [], drive = Drive::Never)]
fn transport_bar_with_ends(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let buttons = [TransportButton::GoToIn, TransportButton::PlayStop, TransportButton::GoToOut, TransportButton::Record];
    TransportBar::new("Mixer transport", &buttons)
        .recording(true)
        .leading(|ui, _| {
            Text::new("00:00:12:15").show(ui);
        })
        .trailing(|ui, _| {
            Text::new("00:01:05:00").show(ui);
        })
        .show(ui)
        .into()
}

fn open_more(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::End, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
}

#[story(TransportBar<'static>, covers = [], drive = Drive::Custom(open_more))]
fn transport_bar_overflow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    craft_ui::testing::memory::scoped(ui, |ui| {
        // Story room narrow enough to show the media look's overflow menu.
        ui.set_max_width(180.0);
        craft_ui::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(TransportLook::Media);
            },
            |ui| TransportBar::new("Narrow transport", &TransportButton::PROGRAM).show(ui),
        )
    })
    .into()
}

#[story(TransportBar<'static>, covers = [], drive = Drive::Never)]
fn transport_bar_custom_toggle(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let button = TransportButton::custom_toggle("proxy", IconId::new("image"), "Toggle proxies");
    let buttons = [TransportButton::PlayStop, button.clone()];
    TransportBar::new("Transport with proxies", &buttons).toggled(&[button]).show(ui).into()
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
