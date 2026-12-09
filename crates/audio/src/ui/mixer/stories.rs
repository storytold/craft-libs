//! Mixer strip and row stories.

use super::{ChannelStrip, StripKind, StripRow, fader_meter};
use crate::ui::controls::Fader;
use crate::ui::meter::{ChannelLevel, MeterBridge};
use craft_ui::contract::{Bind, Gap, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

const STEREO: [ChannelLevel; 2] = [ChannelLevel { level: -12.0, peak: Some(-6.0) }, ChannelLevel { level: -18.0, peak: Some(-9.0) }]; // P3(rack-mixer-w2): cw.C15
const SURROUND: [ChannelLevel; 6] = [ChannelLevel { level: -12.0, peak: Some(-6.0) }; 6]; // P3(rack-mixer-w2): cw.C15

fn strip(ui: &mut Ui, label: &'static str, name: &'static str, kind: StripKind, channels: &'static [ChannelLevel], routing: bool) -> egui::Response {
    let mut strip = ChannelStrip::new(label, name)
        .kind(kind)
        .pan(|ui, _| {
            Text::new("Pan").show(ui);
        })
        .mode(|ui, _| {
            Text::new("Read").show(ui);
        })
        .switches(|ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                for label in ["M", "S", "R"] {
                    Text::new(label).show(ui);
                }
            });
        })
        .fader_meter(fader_meter(
            |ui| {
                Fader::new("Volume", Bind::given(0.0), -96.0..=12.0).show(ui);
            },
            move |ui| {
                MeterBridge::new("Meters", channels).show(ui);
            },
        ))
        .value(|ui, _| {
            Text::new("0 dB").show(ui);
        });
    if routing {
        strip = strip.routing(|ui, _| {
            Stack::new().show(ui, |ui, _| {
                Text::new("Input").show(ui);
                Text::new("Mix").show(ui);
            });
        });
    }
    strip.show(ui).response // P3(rack-mixer-w2): rm.R31
}

#[story(ChannelStrip<'static>, covers = [Default], drive = Drive::Never)]
fn channel_strip_track(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "A1", "Dialogue", StripKind::Track, &STEREO, true).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_submix(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "S1", "Submix", StripKind::Track, &STEREO, true).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_master(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "M", "Master", StripKind::Track, &STEREO, false).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_51(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "A2", "Surround", StripKind::Track, &SURROUND, true).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_clip(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "A3", "Clip", StripKind::Clip, &STEREO, false).into()
}

#[story(StripRow, covers = [Default], drive = Drive::Never)]
fn strip_row_narrow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .fill()
        .scroll(Scroll::horizontal())
        .show(ui, |ui, _| {
            StripRow::new("Mixer").share(true).show(ui, &[1, 2, 3, 4, 5, 6, 7, 8], |ui, _| {
                strip(ui, "A", "Audio", StripKind::Clip, &STEREO, false);
            });
        })
        .into()
}
