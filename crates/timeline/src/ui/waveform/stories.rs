//! Waveform states inside a monitor's time view.

use super::{RegionLook, WaveContent, WaveData, WaveGrip, WaveInk, WaveRegion, WaveTool, WaveformStrip, WaveformStripOutput};
use crate::ui::TimelineView;
use crate::{FrameRate, Tick, TimeFormat, TimeRange, TimeView, ValueKey, ValueLineInfo};
use craft_behavior::Mixed;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, Validity};
use craft_ui::runtime::env::Message;
use craft_ui::testing::pictures::StoryPictures;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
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

/// A second channel, quieter than [`PEAKS`].
const QUIET: [(f32, f32); 12] = [
    (-0.1, 0.1),
    (-0.3, 0.4),
    (-0.2, 0.2),
    (-0.1, 0.1),
    (-0.4, 0.3),
    (-0.2, 0.2),
    (-0.5, 0.4),
    (-0.1, 0.2),
    (-0.3, 0.3),
    (-0.1, 0.1),
    (-0.4, 0.5),
    (-0.1, 0.1),
];

const LANES: [&[(f32, f32)]; 2] = [&PEAKS, &QUIET];

fn seconds(s: f64) -> Tick {
    Tick::from_seconds_f64(s)
}

/// `strip` inside the monitor's time view the story keeps.
fn framed(ui: &mut Ui, view: &mut TimeView, mut strip: impl FnMut(&mut Ui) -> WaveformStripOutput) -> StoryOutput {
    TimelineView::new("Time", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_30), seconds(12.0))
        .strip()
        .show(ui, |ui, _| strip(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// The strip of `wave` with `tool`, its playhead kept by the story.
fn tooled(ui: &mut Ui, data: &mut StoryData, wave: WaveData<'_>, tool: WaveTool) -> StoryOutput {
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0)));
    framed(ui, view, |ui| WaveformStrip::new("Waveform", wave).playhead(Bind::bound(&mut *playhead)).tool(tool).show(ui))
}

/// A sampler's well over [`PEAKS`] with `grips` at `values`, and `regions` under them.
fn gripped(ui: &mut Ui, data: &mut StoryData, grips: &[WaveGrip], values: Vec<f64>, regions: &[WaveRegion], reversed: bool) -> StoryOutput {
    let (view, playhead, held) = data.value("grips", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0), values));
    framed(ui, view, |ui| {
        WaveformStrip::new("Waveform", WaveData::buckets(&PEAKS, 1.0, Tick::ZERO))
            .playhead(Bind::bound(&mut *playhead))
            .tool(WaveTool::View)
            .reversed(reversed)
            .regions(regions)
            .grips(grips, Bind::bound(&mut *held))
            .show(ui)
    })
}

/// A sampler's trim, loop and crossfade grips.
fn sampler_grips() -> [WaveGrip; 4] {
    [
        WaveGrip::new("start", "Start").mark("S"),
        WaveGrip::new("end", "End").mark("E").mark_end(true).reset(1.0),
        WaveGrip::new("loopStart", "Loop start").accent(true),
        WaveGrip::new("loopEnd", "Loop end").accent(true).mark_end(true).reset(1.0),
    ]
}

#[story(WaveformStrip<'static>, covers = [Default])]
fn waveform_default(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data, WaveData::buckets(&PEAKS, 1.0, Tick::ZERO), false)
}

/// A sample editor's waveform in the accent (`WaveInk::Accent`) rather than the data ink.
#[story(WaveformStrip<'static>, covers = [], title = "Waveform in the accent")]
fn waveform_accent_ink(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0)));
    framed(ui, view, |ui| {
        WaveformStrip::new("Waveform", WaveData::buckets(&PEAKS, 1.0, Tick::ZERO)).playhead(Bind::bound(&mut *playhead)).ink(WaveInk::Accent).show(ui)
    })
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

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_lanes(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    tooled(ui, data, WaveData::lanes(&LANES, 1.0, Tick::ZERO), WaveTool::Scrub)
}

/// Lanes a host paints itself, as a spectrum: each lane shows a picture of its own.
#[story(WaveformStrip<'static>, covers = [])]
fn waveform_painted_lanes(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let pictures = StoryPictures::of(ui.ctx());
    let painter = WaveContent::new(move |cx, lane, rect| (pictures.thumb(lane as u64))(cx, rect));
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0)));
    framed(ui, view, |ui| {
        WaveformStrip::new("Waveform", WaveData::painted(2)).playhead(Bind::bound(&mut *playhead)).painter(painter.clone()).show(ui)
    })
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_select_tool(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    tooled(ui, data, WaveData::lanes(&LANES, 1.0, Tick::ZERO), WaveTool::Select)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_draw_tool(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    tooled(ui, data, WaveData::lanes(&LANES, 1.0, Tick::ZERO), WaveTool::Draw)
}

/// The Envelope tool: the line takes the presses, a click off its keys adds a key, and no press moves the playhead, the
/// strip's value, so the story has no pointer drive of it.
#[story(WaveformStrip<'static>, covers = [], drive = Drive::Never)]
fn waveform_envelope_tool(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let points = [(Tick::ZERO, 0.8), (seconds(4.0), 0.8), (seconds(8.0), 0.3), (seconds(12.0), 0.3)];
    let keys = [ValueKey::new(seconds(4.0), 0.8), ValueKey::new(seconds(8.0), 0.3)];
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0)));
    framed(ui, view, |ui| {
        WaveformStrip::new("Waveform", WaveData::lanes(&LANES, 1.0, Tick::ZERO))
            .playhead(Bind::bound(&mut *playhead))
            .tool(WaveTool::Envelope)
            .envelope(ValueLineInfo::new(&points, &keys, "waveform.envelope").name("Volume"))
            .show(ui)
    })
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_view_tool(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    tooled(ui, data, WaveData::buckets(&PEAKS, 1.0, Tick::ZERO), WaveTool::View)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_selection_cursor_and_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let marks = [seconds(3.0), seconds(9.0)];
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0)));
    framed(ui, view, |ui| {
        WaveformStrip::new("Waveform", WaveData::lanes(&LANES, 1.0, Tick::ZERO))
            .playhead(Bind::bound(&mut *playhead))
            .tool(WaveTool::Select)
            .selection(TimeRange::from_bounds(seconds(4.0), seconds(7.0)))
            .cursor(seconds(4.0))
            .marks(&marks)
            .show(ui)
    })
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_reversed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let grips = sampler_grips();
    gripped(ui, data, &grips, vec![0.0, 1.0, 0.25, 0.75], &[], true)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_regions(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let regions = [
        WaveRegion::new(TimeRange::from_bounds(seconds(3.0), seconds(9.0)), RegionLook::Band).caption("Loop"),
        WaveRegion::new(TimeRange::from_bounds(seconds(8.0), seconds(9.0)), RegionLook::Cross),
        WaveRegion::new(TimeRange::from_bounds(seconds(3.0), seconds(4.0)), RegionLook::Cross),
    ];
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0)));
    framed(ui, view, |ui| {
        WaveformStrip::new("Waveform", WaveData::buckets(&PEAKS, 1.0, Tick::ZERO))
            .playhead(Bind::bound(&mut *playhead))
            .tool(WaveTool::View)
            .regions(&regions)
            .show(ui)
    })
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_grips(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let grips = sampler_grips();
    let regions = [
        WaveRegion::new(TimeRange::from_bounds(seconds(3.0), seconds(9.0)), RegionLook::Band).caption("Loop"),
        WaveRegion::new(TimeRange::from_bounds(seconds(8.0), seconds(9.0)), RegionLook::Cross),
    ];
    gripped(ui, data, &grips, vec![0.05, 0.95, 0.25, 0.75], &regions, false)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_coincident_grips(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let grips = [WaveGrip::new("start", "Start").mark("S"), WaveGrip::new("loopStart", "Loop start").accent(true)];
    gripped(ui, data, &grips, vec![0.5, 0.5], &[], false)
}

#[story(WaveformStrip<'static>, covers = [])]
fn waveform_slices(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let marks = [seconds(2.0), seconds(5.0), seconds(7.0), seconds(10.0)];
    let (view, playhead) = data.value("waveform", (TimeView::new(Tick::ZERO, 40.0), seconds(2.0)));
    framed(ui, view, |ui| {
        WaveformStrip::new("Waveform", WaveData::buckets(&PEAKS, 1.0, Tick::ZERO))
            .playhead(Bind::bound(&mut *playhead))
            .tool(WaveTool::View)
            .marks(&marks)
            .show(ui)
    })
}
