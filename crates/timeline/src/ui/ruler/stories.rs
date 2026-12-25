//! Stories of the ruler: frame, second and minute zoom with the marker strip above, a work area and cache bars, a
//! playhead that differs across a selection, one the check refuses, and a monitor's ruler with and without In and Out.

use super::{InOutDrag, RangeGrab, RenderBarState, RenderSpan, RulerLook, RulerSpan, SplitMarks, SweepSnap, TimelineRuler, TimelineRulerResponse};
use crate::clips::SnapTargets;
use crate::markers::{Marker, MarkerColor, MarkerId};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::DragEvent;
use crate::ui::markers::{MarkerEdit, MarkerNames, MarkerPlacement, MarkerStrip, RulerWithMarkers};
use crate::ui::view::TimelineView;
use crate::ui::view::stories::FixedMeter;
use craft_behavior::Mixed;
use craft_keymap::Mods;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, Validity};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::{Message, with_env};
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use egui::Ui;

const RATE: FrameRate = FrameRate::FPS_29_97;

/// The end of the sequence the ruler stories show, in seconds.
const END_SECONDS: f64 = 90.0;

/// Points per second at about twelve points a frame, at the default timeline zoom and at four points a second.
const FRAME_ZOOM: f64 = 360.0;
const SECOND_ZOOM: f64 = 40.0;
const MINUTE_ZOOM: f64 = 4.0;

/// The latest time the invalid story accepts for the playhead, in seconds.
const LATEST_SECONDS: f64 = 10.0;

fn secs(s: f64) -> Tick {
    Tick::from_seconds_f64(s)
}

fn span(start: f64, end: f64) -> TimeRange {
    TimeRange::from_bounds(secs(start), secs(end))
}

/// 29.97 drop-frame timecode.
fn format() -> TimeFormat {
    TimeFormat::timecode(RATE).drop_frame(true)
}

/// The state of a ruler story: its view, playhead, In and Out, work area and render bar.
#[derive(Clone, Debug, PartialEq)]
struct Demo {
    view: TimeView,
    playhead: Tick,
    work_area: TimeRange,
    render: Vec<RenderSpan>,
}

impl Demo {
    fn at(start: Tick, zoom: f64) -> Self {
        Demo {
            view: TimeView::new(start, zoom),
            playhead: secs(5.0),
            work_area: span(2.0, 60.0),
            render: vec![
                RenderSpan::new(span(1.0, 8.0), RenderBarState::Rendered, "Rendered preview"),
                RenderSpan::new(span(8.0, 20.0), RenderBarState::OnDisk, "Frames on disk"),
                RenderSpan::new(span(20.0, 31.0), RenderBarState::Rendered, "Rendered preview"),
            ],
        }
    }
}

/// A point marker and a range marker, as the timeline panel's strip shows them above its ruler.
fn markers() -> [Marker; 2] {
    let marker = |id, start, duration, name: &str, color| Marker {
        id: MarkerId(id),
        start: secs(start),
        duration: secs(duration),
        name: name.into(),
        comment: String::new(),
        color: MarkerColor(color),
        custom: None,
    };
    [marker(1, 6.0, 0.0, "Check this cut", 0), marker(2, 30.0, 8.0, "Music swell", 8)]
}

/// Shows the ruler `show` makes inside a strip timeline view over `view`, which publishes the time axis the ruler
/// reads. `show` builds the ruler and shows it on every run of the view's body.
fn in_view(ui: &mut Ui, view: &mut TimeView, mut show: impl FnMut(&mut Ui) -> Option<TimelineRulerResponse>) -> StoryOutput {
    TimelineView::new("Time", Bind::bound(view), format(), secs(END_SECONDS))
        .strip()
        .show(ui, |ui, _cx| show(ui))
        .inner
        .flatten()
        .map(StoryOutput::from)
        .unwrap_or_default()
}

fn ruler<'a>(playhead: Bind<'a, Tick>, demo_work: TimeRange, render: &'a [RenderSpan]) -> TimelineRuler<'a> {
    TimelineRuler::new("Time ruler", playhead)
        .in_out((Some(secs(3.0)), Some(secs(40.0))))
        .work_area(demo_work)
        .render_bar(render)
        .split_marks(split_marks())
}

fn split_marks() -> SplitMarks {
    SplitMarks { video_in: Some(secs(12.0)), audio_out: Some(secs(26.0)), ..SplitMarks::default() }
}

/// Moves `playhead` to the start of each marker of `markers` that `edits` reports pressed, by its flag or its end, as a
/// host does.
fn seek_to_pressed(edits: &[MarkerEdit], markers: &[Marker], playhead: &mut Tick) {
    for edit in edits {
        if let MarkerEdit::Pressed(id) = edit
            && let Some(marker) = markers.iter().find(|marker| marker.id == *id)
        {
            *playhead = marker.start;
        }
    }
}

/// The marker strip above the ruler over `demo`, as the timeline panel stacks them.
fn with_markers(ui: &mut Ui, demo: &mut Demo) -> StoryOutput {
    let Demo { view, playhead, work_area, render } = demo;
    let markers = markers();
    in_view(ui, view, |ui| {
        Stack::new()
            .show(ui, |ui, _| {
                seek_to_pressed(&MarkerStrip::new("Markers", &markers).show(ui).edits, &markers, playhead);
                ruler(Bind::bound(&mut *playhead), *work_area, render).show(ui)
            })
            .inner
    })
}

/// The flags in the ruler under [`MarkerPlacement::InRuler`], names in their tooltips: they stand in a row along the
/// ruler's top, over the work-area bar, and a press where they overlap takes the marker.
#[story(RulerWithMarkers<'static>, covers = [], title = "Markers in the ruler")]
fn markers_in_the_ruler(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Demo { view, playhead, work_area, render } = data.value("inRuler", Demo::at(Tick::ZERO, SECOND_ZOOM));
    let markers = markers();
    with_env(
        ui,
        |overrides| {
            overrides.values.set(MarkerPlacement::InRuler);
            overrides.values.set(MarkerNames::Tooltip);
        },
        |ui| {
            in_view(ui, view, |ui| {
                Stack::new()
                    .show(ui, |ui, _| {
                        let strip = MarkerStrip::new("Markers", &markers);
                        let (strip, shown) = RulerWithMarkers::new(strip, ruler(Bind::bound(&mut *playhead), *work_area, render)).show(ui);
                        seek_to_pressed(&strip.edits, &markers, playhead);
                        shown
                    })
                    .inner
            })
        },
    )
}

#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Frames")]
fn ruler_at_frame_zoom(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_markers(ui, data.value("frame", Demo::at(secs(4.0), FRAME_ZOOM)))
}

#[story(TimelineRuler<'static>, covers = [Default], group = "Ruler", title = "Seconds")]
fn ruler_at_second_zoom(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_markers(ui, data.value("second", Demo::at(Tick::ZERO, SECOND_ZOOM)))
}

#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Minutes")]
fn ruler_at_minute_zoom(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_markers(ui, data.value("minute", Demo::at(Tick::ZERO, MINUTE_ZOOM)))
}

/// A monitor's ruler over the whole sequence (or `zoom` points a second from `start`) with `marks`, the marker strip
/// above it when `with_markers`; an In/Out drag that ends with a range moves the marks it reports (the ruler draws the
/// band as dragged until then, and Esc leaves them where they were). `fixed` marks are drawn but not dragged.
fn monitor(ui: &mut Ui, data: &mut StoryData, view: TimeView, marks: (Option<Tick>, Option<Tick>), with_markers: bool, fixed: bool) -> StoryOutput {
    let ((view, marks), playhead) = data.value("monitor", ((view, marks), secs(20.0)));
    let markers = markers();
    in_view(ui, view, |ui| {
        Stack::new()
            .show(ui, |ui, _| {
                if with_markers {
                    seek_to_pressed(&MarkerStrip::new("Markers", &markers).show(ui).edits, &markers, playhead);
                }
                let shown = TimelineRuler::new("Time ruler", Bind::bound(&mut *playhead))
                    .look(RulerLook::Monitor)
                    .in_out(*marks)
                    .in_out_fixed(fixed)
                    .show(ui);
                if let Some(DragEvent::Commit(InOutDrag { grab, range, .. })) = shown.in_out.as_ref() {
                    let out = range.end() - RATE.frame_duration();
                    match grab {
                        RangeGrab::Start => marks.0 = Some(range.start),
                        RangeGrab::End => marks.1 = Some(out),
                        _ => *marks = (Some(range.start), Some(out)),
                    }
                }
                shown
            })
            .inner
    })
}

/// The whole sequence across the ruler's width at the stories' room.
fn whole_sequence() -> TimeView {
    TimeView::new(Tick::ZERO, MINUTE_ZOOM * 2.0)
}

/// An inspector's lane header: the label line over the ticks, with the timeline's In and Out shading and no work band,
/// render bar or split marks, though the ruler is given them.
#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Lane header")]
fn lane_header(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Demo { view, playhead, work_area, render } = data.value("lane", Demo::at(secs(4.0), SECOND_ZOOM));
    in_view(ui, view, |ui| Some(ruler(Bind::bound(&mut *playhead), *work_area, render).look(RulerLook::Lane).show(ui)))
}

/// A music editor's ruler: one row of labels, the work area (a loop region) shaded across it between accent ends, and
/// no ticks, render bar or split marks, though the ruler is given them.
#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Music")]
fn music(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Demo { view, playhead, work_area, render } = data.value("music", Demo::at(secs(4.0), SECOND_ZOOM));
    in_view(ui, view, |ui| Some(ruler(Bind::bound(&mut *playhead), *work_area, render).look(RulerLook::Music).show(ui)))
}

#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Monitor, no marks")]
fn monitor_without_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    monitor(ui, data, whole_sequence(), (None, None), false, false)
}

#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Monitor, In only")]
fn monitor_with_in_only(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    monitor(ui, data, whole_sequence(), (Some(secs(12.0)), None), false, false)
}

/// A subclip's range: drawn, but a press on it scrubs.
#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Monitor, fixed In and Out")]
fn monitor_with_fixed_in_out(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    monitor(ui, data, whole_sequence(), (Some(secs(12.0)), Some(secs(40.0))), false, true)
}

/// The In/Out band fills the middle of this ruler, so the playhead is driven by its head.
#[story(TimelineRuler<'static>, covers = [], drive = Drive::Drag(Grip::new(super::HEAD)), group = "Ruler", title = "Monitor, In and Out with markers")]
fn monitor_with_in_out_and_markers(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    monitor(ui, data, whole_sequence(), (Some(secs(12.0)), Some(secs(40.0))), true, false)
}

#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Monitor, zoomed")]
fn monitor_zoomed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    monitor(ui, data, TimeView::new(secs(10.0), FRAME_ZOOM), (Some(secs(11.0)), Some(secs(12.0))), false, false)
}

/// The state of the sweeps story: its view, playhead, work area and In and Out.
#[derive(Clone, Debug, Default, PartialEq)]
struct Swept {
    view: TimeView,
    playhead: Tick,
    work_area: Option<TimeRange>,
    in_out: (Option<Tick>, Option<Tick>),
}

/// The spans the sweeps story's ruler sweeps: Cmd/Ctrl+drag the work area (a loop region), Shift+drag In and Out (a
/// time selection); a plain drag scrubs.
const SWEEPS: [(Mods, RulerSpan); 2] = [(Mods::CMD, RulerSpan::WorkArea), (Mods::SHIFT, RulerSpan::InOut)];

/// Cmd/Ctrl+drag sweeps the work area and Shift+drag the In/Out span to the nearest beat. A click with
/// either clears its span. A plain drag scrubs to the start of each beat.
#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "Sweeps")]
fn sweeps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let state = data.value("sweeps", Swept { view: TimeView::new(Tick::ZERO, SECOND_ZOOM), playhead: secs(5.0), ..Swept::default() });
    let Swept { view, playhead, work_area, in_out } = state;
    in_view(ui, view, |ui| {
        let mut targets = SnapTargets::new();
        targets.grid(std::sync::Arc::new(FixedMeter::story()));
        let ruler = TimelineRuler::new("Time ruler", Bind::bound(&mut *playhead))
            .in_out(*in_out)
            .sweeps(&SWEEPS)
            .snap(&targets)
            .sweep_snap(SweepSnap::Nearest);
        let ruler = match *work_area {
            Some(area) => ruler.work_area(area),
            None => ruler,
        };
        let shown = ruler.show(ui);
        if let Some(DragEvent::Begin(range) | DragEvent::Update(range) | DragEvent::Commit(range)) = shown.work_area.as_ref() {
            *work_area = Some(*range);
        }
        if let Some(DragEvent::Begin(drag) | DragEvent::Update(drag) | DragEvent::Commit(drag)) = shown.in_out.as_ref() {
            *in_out = (Some(drag.range.start), Some(drag.range.end() - RATE.frame_duration()));
        }
        match shown.sweep_click {
            Some((RulerSpan::WorkArea, _)) => *work_area = None,
            Some((RulerSpan::InOut, _)) => *in_out = (None, None),
            _ => {}
        }
        Some(shown)
    })
}

/// A ruler in a view with no playhead, as a music editor's pattern mode shows its song ruler: ticks and labels, no head
/// and no line; a press still scrubs and reports its time.
#[story(TimelineRuler<'static>, covers = [], group = "Ruler", title = "No playhead")]
fn ruler_without_playhead(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let Demo { view, playhead, .. } = data.value("noPlayhead", Demo::at(Tick::ZERO, SECOND_ZOOM));
    TimelineView::new("Time", Bind::bound(view), format(), secs(END_SECONDS))
        .strip()
        .follow(crate::clock::FollowMode::None, false, None)
        .show(ui, |ui, _| TimelineRuler::new("Time ruler", Bind::bound(&mut *playhead)).hide_playhead(true).show(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

#[story(TimelineRuler<'static>, covers = [Mixed])]
fn playheads_that_differ(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut view = *data.value("view", TimeView::new(Tick::ZERO, SECOND_ZOOM));
    let (playhead, playhead_at) = data.value_at("playhead", Mixed::<Tick>::Mixed);
    let shown = in_view(ui, &mut view, |ui| Some(TimelineRuler::new("Time ruler", playhead_at.bind_mixed(&mut *playhead)).show(ui)));
    *data.value("view", TimeView::new(Tick::ZERO, SECOND_ZOOM)) = view;
    shown
}

#[story(TimelineRuler<'static>, covers = [Invalid])]
fn playhead_after_the_limit(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut view = *data.value("view", TimeView::new(Tick::ZERO, SECOND_ZOOM));
    let (playhead, playhead_at) = data.value_at("playhead", secs(LATEST_SECONDS + 1.0));
    let shown = in_view(ui, &mut view, |ui| {
        let before_the_limit = |t: &Tick| {
            if *t > secs(LATEST_SECONDS) { Validity::Refuse(Message::new("The playhead is past the limit")) } else { Validity::Ok }
        };
        Some(TimelineRuler::new("Time ruler", playhead_at.bind(&mut *playhead).check(before_the_limit)).show(ui))
    });
    *data.value("view", TimeView::new(Tick::ZERO, SECOND_ZOOM)) = view;
    shown
}
