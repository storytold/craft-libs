//! Stories of the level meter.

use super::{ChannelLevel, LevelMeter, LoudnessReadout, MeterBridge, MeterLook, MeterScale, ScaleSide};
use craft_behavior::Axis;
use craft_ui::contract::{LeastHeight, Props as _, Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// Vertical bars fill their row. Give them a track's height in a card that sizes to its content.
fn meter_row(ui: &mut Ui, mut show: impl FnMut(&mut Ui) -> StoryOutput) -> StoryOutput {
    let height = Env::of(ui).tokens.size.length.track;
    Row::new().fill_width().least_height(LeastHeight::Points(height)).show(ui, |ui, _| show(ui)).inner.unwrap_or_default()
}

#[story(LevelMeter<'static>, covers = [Default], drive = Drive::Never)]
fn level_meter(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    meter_row(ui, |ui| LevelMeter::new("Level", -9.0).peak(-5.0).show(ui).into())
}

#[story(LevelMeter<'static>, covers = [], drive = Drive::Never)]
fn level_meter_silent(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    meter_row(ui, |ui| LevelMeter::new("Silent level", f32::NEG_INFINITY).show(ui).into())
}

#[story(LevelMeter<'static>, covers = [], drive = Drive::Never)]
fn level_meter_clipping(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    meter_row(ui, |ui| LevelMeter::new("Clipping level", 0.0).peak(0.0).clip_light(0.0).show(ui).into())
}

#[story(LevelMeter<'static>, covers = [], drive = Drive::Never)]
fn level_meter_horizontal(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LevelMeter::new("Horizontal level", -12.0).peak(-6.0).axis(Axis::X).show(ui).into()
}

/// A meter whose clip latch is set: its clip cell is lit, and a click on it clears the latch. The readout shows the latch.
#[story(LevelMeter<'static>, covers = [], drive = Drive::Never)]
fn level_meter_clip_latched(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown = meter_row(ui, |ui| LevelMeter::new("Latched level", -9.0).peak(-5.0).clip_latch(data.bind("clip", true)).show(ui).into());
    let readout = if *data.value("clip", true) { "Clip: latched" } else { "Clip: clear" };
    shown.readout(readout.to_owned())
}

static STEREO: [ChannelLevel; 2] = [ChannelLevel { level: -9.0, peak: Some(-5.0) }, ChannelLevel { level: -15.0, peak: Some(-8.0) }];
static SURROUND: [ChannelLevel; 6] = [ChannelLevel { level: -9.0, peak: Some(-5.0) }; 6];
static HOT: [ChannelLevel; 2] = [ChannelLevel { level: 0.0, peak: Some(0.0) }; 2];
static SILENT: [ChannelLevel; 2] = [ChannelLevel { level: f32::NEG_INFINITY, peak: None }; 2];
static ASYMMETRIC: [ChannelLevel; 2] = [ChannelLevel { level: -30.0, peak: Some(-24.0) }, ChannelLevel { level: -14.0, peak: Some(-10.0) }];
static ACROSS: [ChannelLevel; 2] = [ChannelLevel { level: -1.0, peak: Some(2.0) }, ChannelLevel { level: -6.0, peak: Some(-2.0) }];

fn bridge<'a>(channels: &'a [ChannelLevel]) -> MeterBridge<'a> {
    MeterBridge::new("Meters", channels)
        .names(["L", "R", "C", "LFE", "Ls", "Rs"].into_iter().take(channels.len()).map(Into::into).collect())
        .scale(MeterScale { range: -57.0..=0.0, steps: &[3.0, 6.0, 12.0, 24.0], side: ScaleSide::End })
}

fn readout() -> LoudnessReadout {
    LoudnessReadout { momentary: -18.0, short_term: -19.0, integrated: -20.0, true_peak: -2.0, true_peak_danger: -1.0 }
}

#[story(MeterBridge<'static>, covers = [Default], drive = Drive::Never)]
fn meter_bridge_stereo(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    bridge(&STEREO).show(ui).into()
}

#[story(MeterBridge<'static>, covers = [], drive = Drive::Never)]
fn meter_bridge_51(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    bridge(&SURROUND).show(ui).into()
}

#[story(MeterBridge<'static>, covers = [], drive = Drive::Never)]
fn meter_bridge_clipping(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    bridge(&HOT).clip_light(0.0).show(ui).into()
}

#[story(MeterBridge<'static>, covers = [], drive = Drive::Never)]
fn meter_bridge_readout(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    bridge(&STEREO).readout(readout()).show(ui).into()
}

#[story(MeterBridge<'static>, covers = [], drive = Drive::Never)]
fn meter_bridge_narrow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(70.0);
    bridge(&STEREO).readout(readout()).show(ui).into()
}

/// Desk stereo: silent, asymmetric, across both thresholds. Three bridges in the desk look over −48…+6 dB: one well
/// each, the bars a hairline apart, every zone shaded, no scale and no names although the bridges are given both.
#[story(MeterBridge<'static>, covers = [], drive = Drive::Never)]
fn meter_bridge_desk_stereo(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |env| {
            env.values.set(MeterLook::Desk);
        },
        |ui| {
            meter_row(ui, |ui| {
                bridge(&SILENT).label("Silent meters").range(-48.0..=6.0).show(ui);
                bridge(&ASYMMETRIC).label("Asymmetric meters").range(-48.0..=6.0).show(ui);
                bridge(&ACROSS).label("Hot meters").range(-48.0..=6.0).show(ui).into()
            })
        },
    )
}

#[story(MeterBridge<'static>, covers = [], drive = Drive::Never)]
fn meter_bridge_short(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(120.0);
    ui.set_max_height(70.0);
    bridge(&STEREO).show(ui).into()
}
