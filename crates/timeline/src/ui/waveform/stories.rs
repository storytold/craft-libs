//! Waveform states inside a monitor's time view.

use super::{WaveData, WaveformStrip};
use crate::ui::TimelineView;
use crate::{FrameRate, Tick, TimeFormat, TimeView};
use craft_behavior::Mixed;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, Validity};
use craft_ui::runtime::env::Message;
use craft_ui::testing::{StoryData, StoryOutput, story};
use egui::Ui;

fn shown(ui: &mut Ui, data: &mut StoryData, wave: WaveData<'_>, marked: bool) -> StoryOutput {
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), Tick::from_seconds_f64(2.0)));
    let marks = if marked { (Some(Tick::from_seconds_f64(1.0)), Some(Tick::from_seconds_f64(5.0))) } else { (None, None) };
    TimelineView::new("Time", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(12.0))
        .strip()
        .show(ui, |ui, _| WaveformStrip::new("Waveform", wave).playhead(Bind::bound(&mut *playhead)).in_out(marks).show(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

const PEAKS: [(f32, f32); 12] = [
    (-0.2, 0.3),
    (-0.7, 0.8),
    (-0.4, 0.5),
    (-0.1, 0.2),
    (-0.6, 0.7),
    (-0.3, 0.4),
    (-0.8, 0.9),
    (-0.2, 0.3),
    (-0.5, 0.6),
    (-0.2, 0.3),
    (-0.7, 0.8),
    (-0.1, 0.2),
];

#[story(WaveformStrip<'static>, covers = [Default])]
fn waveform_default(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, WaveData::buckets(&PEAKS, 1.0, Tick::ZERO), false)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_silent(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, WaveData::Silent, false)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_pending(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, WaveData::Pending, false)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_in_out_marked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, WaveData::buckets(&PEAKS, 1.0, Tick::ZERO), true)
}

#[story(WaveformStrip<'static>, covers = [Mixed])]
fn waveform_mixed_playhead(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut view = *data.value("view", TimeView::new(Tick::ZERO, 40.0));
    let (playhead, at) = data.value_at("playhead", Mixed::<Tick>::Mixed);
    TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(12.0))
        .strip()
        .show(ui, |ui, _| WaveformStrip::new("Waveform", WaveData::buckets(&PEAKS, 1.0, Tick::ZERO)).playhead(at.bind_mixed(&mut *playhead)).show(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

#[story(WaveformStrip<'static>, covers = [Invalid])]
fn waveform_invalid_playhead(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut view = *data.value("view", TimeView::new(Tick::ZERO, 40.0));
    let (playhead, at) = data.value_at("playhead", Tick::from_seconds_f64(11.0));
    let check = |time: &Tick| {
        if *time > Tick::from_seconds_f64(10.0) { Validity::Refuse(Message::new("The playhead is past the limit")) } else { Validity::Ok }
    };
    TimelineView::new("Time", Bind::bound(&mut view), TimeFormat::timecode(FrameRate::FPS_30), Tick::from_seconds_f64(12.0))
        .strip()
        .show(ui, |ui, _| {
            WaveformStrip::new("Waveform", WaveData::buckets(&PEAKS, 1.0, Tick::ZERO)).playhead(at.bind(&mut *playhead).check(check)).show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}
