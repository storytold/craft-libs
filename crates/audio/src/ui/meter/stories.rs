//! Stories of the level meter.

use super::{ChannelLevel, LevelMeter, LoudnessReadout, MeterBridge, MeterScale, ScaleSide};
use craft_behavior::Axis;
use craft_ui::contract::Show as _;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(LevelMeter<'static>, covers = [Default], drive = Drive::Never)] // P3(controls-w3): sp.S11
fn level_meter(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LevelMeter::new("Level", -9.0).peak(-5.0).show(ui).into()
}

#[story(LevelMeter<'static>, covers = [], drive = Drive::Never)] // P3(controls-w3): sp.S11
fn level_meter_silent(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LevelMeter::new("Silent level", f32::NEG_INFINITY).show(ui).into()
}

#[story(LevelMeter<'static>, covers = [], drive = Drive::Never)] // P3(controls-w3): sp.S11
fn level_meter_clipping(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LevelMeter::new("Clipping level", 0.0).peak(0.0).clip_light(0.0).show(ui).into()
}

#[story(LevelMeter<'static>, covers = [], drive = Drive::Never)] // P3(controls-w3): sp.S11
fn level_meter_horizontal(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LevelMeter::new("Horizontal level", -12.0).peak(-6.0).axis(Axis::X).show(ui).into()
}

static STEREO: [ChannelLevel; 2] = [ChannelLevel { level: -9.0, peak: Some(-5.0) }, ChannelLevel { level: -15.0, peak: Some(-8.0) }]; // P3(controls-w3): cw.C15
static SURROUND: [ChannelLevel; 6] = [ChannelLevel { level: -9.0, peak: Some(-5.0) }; 6]; // P3(controls-w3): cw.C15
static HOT: [ChannelLevel; 2] = [ChannelLevel { level: 0.0, peak: Some(0.0) }; 2]; // P3(controls-w3): cw.C15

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

#[story(MeterBridge<'static>, covers = [], drive = Drive::Never)]
fn meter_bridge_short(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.set_max_width(120.0);
    ui.set_max_height(70.0);
    bridge(&STEREO).show(ui).into()
}
