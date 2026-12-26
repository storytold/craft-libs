//! Stories of `TimelineView`: the time area over a 30 s sequence with its bar, the strip chromes, the wheel that
//! scrolls time, musical divisions and their phrase bands, a loop and a selection band, the Alt wheel and the arrows left to the hosted rows, a
//! range fitted on request, the host's marks, and the drop layer over the panes.

use super::{AltWheel, DivisionLook, Overlay, PressView, TimeBand, TimeBandLook, TimeKeys, TimeMark, TimeMarkLook, TimelineView, WheelScroll};
use crate::clips::SnapTargets;
use crate::clock::FollowMode;
use crate::grid::{Division, Phrase, TimeDivisions};
use crate::model::{TrackId, TrackKind, ValueKey, ValueLineInfo};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::clips::ClipLane;
use crate::ui::drops::{DropBand, DropHover, DropPreview, TimelineDropLayer};
use crate::ui::panel::TimelineRow;
use crate::ui::ruler::{RulerLook, TimelineRuler};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, LeastHeight, Show as _, ShowContainer as _, Validity, clicked};
use craft_ui::contract::{Props as _, Sizing};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Message;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, pointer, story};
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Ui, Vec2};
use std::sync::Arc;

/// The sequence's end, in seconds.
const END_SECONDS: f64 = 30.0;
/// Points per second of the shown view.
const POINTS_PER_SECOND: f64 = 24.0;
/// The closest zoom the invalid story accepts, in points per second.
const CLOSEST_ZOOM: f64 = 100.0;
/// An Alt+wheel turn of this many points zooms the time area.
const ZOOM_TURN: f32 = 10.0;

fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_29_97).drop_frame(true)
}

/// Zooms the time area under the pointer with Alt+wheel: a drive for the stories that show a time area.
pub(crate) fn zoom_the_time_area(fixture: &mut Fixture) {
    let at = fixture.shown().center();
    let turn = Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: Vec2::Y * ZOOM_TURN,
        phase: TouchPhase::Move,
        modifiers: Modifiers::ALT,
        source: MouseWheelSource::Wheel,
    };
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![turn]);
    fixture.idle(2);
}

#[story(TimelineView<'static>, covers = [Default], drive = Drive::Custom(zoom_the_time_area))]
fn timeline_view(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (view, view_at) = data.value_at("view", TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
    let out = TimelineView::new("Time", view_at.bind(view), format(), Tick::from_seconds_f64(END_SECONDS)).show(ui, |_, _| {});
    out.output.into()
}

#[story(TimelineView<'static>, covers = [Invalid], drive = Drive::Never)]
fn view_closer_than_the_limit(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (view, view_at) = data.value_at("close", TimeView::new(Tick::ZERO, CLOSEST_ZOOM * 2.0));
    let not_too_close = |view: &TimeView| {
        if view.points_per_second > CLOSEST_ZOOM { Validity::Refuse(Message::new("The time area cannot zoom in that far")) } else { Validity::Ok }
    };
    let out = TimelineView::new("Time", view_at.bind(view).check(not_too_close), format(), Tick::from_seconds_f64(END_SECONDS)).show(ui, |_, _| {});
    out.output.into()
}

/// Turns the plain wheel down over the time area: a view whose wheel scrolls time moves its start.
fn scroll_the_time_area(fixture: &mut Fixture) {
    let at = fixture.shown().center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::wheel(-ZOOM_TURN)]);
    fixture.idle(2);
}

/// A strip view with its zoom bar around a ruler at the start, its fit bound to the story's when `fitted`, fitting
/// exactly from `origin` to the end when one is given.
fn strip_with_bar_around_a_ruler(ui: &mut Ui, data: &mut StoryData, fitted: bool, origin: Option<Tick>) -> StoryOutput {
    let ((view, view_at), (fit, fit_at)) = data.pair_at(("view", TimeView::new(Tick::ZERO, POINTS_PER_SECOND)), ("fitted", fitted));
    let strip = TimelineView::new("Time", view_at.bind(view), format(), Tick::from_seconds_f64(END_SECONDS)).strip().bar();
    let strip = if fitted { strip.fitted(fit_at.bind(fit)) } else { strip };
    let strip = match origin {
        Some(origin) => strip.fit_origin(origin),
        None => strip,
    };
    let out = strip.show(ui, |ui, _| {
        TimelineRuler::new("Time ruler", Bind::given(Tick::ZERO)).show(ui);
    });
    out.output.into()
}

#[story(TimelineView<'static>, covers = [], title = "Strip with bar", drive = Drive::Custom(zoom_the_time_area))]
fn strip_with_bar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    strip_with_bar_around_a_ruler(ui, data, false, None)
}

#[story(TimelineView<'static>, covers = [], title = "Strip fitted", drive = Drive::Never)]
fn strip_fitted(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    strip_with_bar_around_a_ruler(ui, data, true, None)
}

/// The app-wide [`ZoomEnds::Grips`](craft_ui::style::ZoomEnds): the bar's thumb, whose ends zoom, shows a round grip
/// at each end.
#[story(TimelineView<'static>, covers = [], title = "Strip with zoom grips", drive = Drive::Never)]
fn strip_with_zoom_grips(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(craft_ui::style::ZoomEnds::Grips);
        },
        |ui| strip_with_bar_around_a_ruler(ui, data, false, None),
    )
}

/// A monitor's strip: fitted exactly from its source's origin, 10 s, to the end.
#[story(TimelineView<'static>, covers = [], title = "Strip fitted from an origin", drive = Drive::Never)]
fn strip_fitted_from_an_origin(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    strip_with_bar_around_a_ruler(ui, data, true, Some(Tick::from_seconds_f64(10.0)))
}

/// A strip whose host refits its view each pass to the span up to the scrubbed time and past it: held at the press, the
/// axis keeps still under the scrub, and the refit shows at the release.
#[story(TimelineView<'static>, covers = [], title = "Strip held at the press", drive = Drive::Never)]
fn strip_held_at_the_press(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let shown_at = *data.value("at", Tick::from_seconds_f64(10.0));
    let span = TimeRange::from_bounds(Tick::ZERO, shown_at + Tick::from_seconds_f64(5.0));
    let view = TimeView::fit(span, ui.available_width(), 0.0);
    let (at, at_at) = data.value_at("at", Tick::from_seconds_f64(10.0));
    let strip = TimelineView::new("Time", Bind::given(view), format(), Tick::from_seconds_f64(END_SECONDS)).strip().press_view(PressView::Held);
    let out = strip.show(ui, |ui, _| {
        TimelineRuler::new("Time ruler", at_at.bind(at)).show(ui);
    });
    out.output.into()
}

/// Give both automation stories room for their level names when a gallery card sizes to its content.
pub(crate) fn curve_row(ui: &mut Ui, mut show: impl FnMut(&mut Ui) -> StoryOutput) -> StoryOutput {
    let height = Env::of(ui).tokens.size.plot.height;
    Row::new().fill_width().least_height(LeastHeight::Points(height)).show(ui, |ui, _| show(ui)).inner.unwrap_or_default()
}

/// An automation editor's curve in a plain view with a level scale: the target's level names stand in a gutter at the
/// start edge, the ruler over the curve starts its time after the same gutter, and the view's playhead runs down both.
#[story(TimelineView<'static>, covers = [], title = "Level scale under a ruler")]
fn level_scale_under_a_ruler(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let seconds = Tick::from_seconds_f64;
    let points = [(Tick::ZERO, 0.2), (seconds(2.0), 0.8), (seconds(5.0), 0.5), (seconds(9.0), 0.9)];
    let keys = [ValueKey::new(Tick::ZERO, 0.2), ValueKey::new(seconds(2.0), 0.8), ValueKey::new(seconds(5.0), 0.5), ValueKey::new(seconds(9.0), 0.9)];
    let levels: [(f32, Label); 5] =
        [(0.0, "-inf dB".into()), (0.25, "-18 dB".into()), (0.5, "-6 dB".into()), (0.75, "0 dB".into()), (1.0, "+6 dB".into())];
    let (playhead, playhead_at) = data.value_at("playhead", seconds(3.0));
    let shown = *playhead;
    let overlay = Overlay::default();
    // The curve's key and line events are the lane's, so the story reports the lane's output.
    curve_row(ui, |ui| {
        TimelineView::new("Automation", Bind::given(TimeView::new(Tick::ZERO, 40.0)), format(), seconds(10.0))
            .plain()
            .level_scale(&levels)
            .follow(FollowMode::None, false, shown)
            .overlay(&overlay)
            .show(ui, |ui, _| {
                TimelineRuler::new("Time ruler", playhead_at.bind(playhead)).show(ui);
                let line = ValueLineInfo::new(&points, &keys, "automation.curve").name("Volume");
                let lane = ClipLane::new(&[]).track(TrackId(1)).lines(&|_| None, Some(line)).sizing(Sizing::Fill).show(ui);
                overlay.panes(lane.time_area, lane.time_area.left());
                lane
            })
            .inner
            .map(StoryOutput::from)
            .unwrap_or_default()
    })
}

/// A ruler in the time area shows the times the wheel scrolled to.
#[story(TimelineView<'static>, covers = [], title = "Wheel scrolls time", drive = Drive::Custom(scroll_the_time_area))]
fn wheel_scrolls_time(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (view, view_at) = data.value_at("view", TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
    let out = TimelineView::new("Time", view_at.bind(view), format(), Tick::from_seconds_f64(END_SECONDS)).wheel_scroll(WheelScroll::Time).show(
        ui,
        |ui, _| {
            TimelineRuler::new("Time ruler", Bind::given(Tick::ZERO)).show(ui);
        },
    );
    out.output.into()
}

/// The beats a bar of the fixed meter holds.
const BEATS_PER_BAR: i64 = 4;
/// The cells a beat of the fixed meter splits into at its finest level.
const CELLS_PER_BEAT: i64 = 4;
/// The bars a phrase of the fixed meter groups.
const BARS_PER_PHRASE: i64 = 4;
/// The most lines one call gives, however wide the range.
const MOST_LINES: usize = 4096;
/// The beat of the stories' fixed meter: 120 beats a minute.
const STORY_BEAT_SECONDS: f64 = 0.5;

/// A fixed meter of four beats to the bar from time zero, an example of the divisions a host gives a `TimelineView`
/// (an app's own grid, such as a song with meter changes, is the app's). Bars are level 0, numbered from 1; beats
/// level 1; quarter beats level 2. A cell is a beat, a major cell a bar, and a phrase four bars, every second one
/// shaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FixedMeter {
    beat: Tick,
}

impl FixedMeter {
    /// A meter of four beats of `beat` each to the bar; a beat of no length is one tick.
    pub(crate) fn new(beat: Tick) -> Self {
        FixedMeter { beat: beat.max(Tick(1)) }
    }

    /// The stories' meter: 120 beats a minute.
    pub(crate) fn story() -> Self {
        FixedMeter::new(Tick::from_seconds_f64(STORY_BEAT_SECONDS))
    }

    fn bar(&self) -> Tick {
        self.beat * BEATS_PER_BAR
    }

    /// The cell of `step` holding `t`.
    fn cell(t: Tick, step: Tick) -> TimeRange {
        let start = Tick(t.0.div_euclid(step.0).saturating_mul(step.0));
        TimeRange::new(start, step)
    }
}

impl TimeDivisions for FixedMeter {
    fn lines(&self, range: TimeRange, points_per_second: f64, min_gap: f32, label_room: f32) -> Vec<Division> {
        if !(points_per_second > 0.0 && points_per_second.is_finite()) || range.is_empty() {
            return Vec::new();
        }
        let points = |step: Tick| (step.seconds() * points_per_second) as f32;
        let (bar, beat) = (self.bar(), self.beat);
        let quarter = (beat / CELLS_PER_BEAT).max(Tick(1));
        // Bars closer than the gap thin out by doubling, as do their numbers under the ruler's label room: closer bars
        // number every second, fourth, ... one.
        let mut bars = 1_i64;
        while points(bar * bars) < min_gap && bars < 1 << 20 {
            bars *= 2;
        }
        let mut numbered = bars;
        while points(bar * numbered) < label_room && numbered < 1 << 20 {
            numbered *= 2;
        }
        let step = if points(quarter) >= min_gap {
            quarter
        } else if points(beat) >= min_gap {
            beat
        } else {
            bar * bars
        };
        let mut lines = Vec::new();
        let mut at = Self::cell(range.start.max(Tick::ZERO), step).start;
        while at <= range.end() && lines.len() < MOST_LINES {
            let level = if at.0.rem_euclid(bar.0) == 0 {
                0
            } else if at.0.rem_euclid(beat.0) == 0 {
                1
            } else {
                2
            };
            let index = at.0.div_euclid(bar.0);
            let line = Division::new(at, level);
            lines.push(if level == 0 && index.rem_euclid(numbered) == 0 { line.label((index + 1).to_string()) } else { line });
            at += step;
        }
        lines
    }

    fn cell_at(&self, t: Tick) -> TimeRange {
        Self::cell(t, self.beat)
    }

    fn major_at(&self, t: Tick) -> TimeRange {
        Self::cell(t, self.bar())
    }

    fn phrases(&self, range: TimeRange) -> Vec<Phrase> {
        let length = self.bar() * BARS_PER_PHRASE;
        let mut phrases = Vec::new();
        let mut phrase = Self::cell(range.start.max(Tick::ZERO), length);
        while phrase.start < range.end() && phrases.len() < MOST_LINES {
            let index = phrase.start.0.div_euclid(length.0);
            phrases.push(Phrase::new(phrase, index.rem_euclid(2) == 1));
            phrase = TimeRange::new(phrase.end(), length);
        }
        phrases
    }
}

/// A time area over the stories' fixed meter under `look`, with a ruler numbering its bars and the view's options
/// `options` sets.
fn musical(
    ui: &mut Ui,
    data: &mut StoryData,
    key: &'static str,
    look: DivisionLook,
    options: impl FnOnce(TimelineView<'_>) -> TimelineView<'_>,
) -> StoryOutput {
    let meter = data.value(key, (Arc::new(FixedMeter::story()), TimeView::new(Tick::ZERO, POINTS_PER_SECOND * 2.0)));
    let (meter, view) = (Arc::clone(&meter.0) as Arc<dyn TimeDivisions>, &mut meter.1);
    let area = TimelineView::new("Time", Bind::bound(view), format(), Tick::from_seconds_f64(END_SECONDS)).divisions(meter).division_look(look);
    let out = options(area).show(ui, |ui, _| {
        TimelineRuler::new("Time ruler", Bind::given(Tick::ZERO)).show(ui);
    });
    out.output.into()
}

/// Bars, beats and quarter beats of a fixed four-beat meter drawn across the time area, finer levels dropping out as
/// the Alt wheel zooms out, with the ruler numbering the bars.
#[story(TimelineView<'static>, covers = [], title = "Musical divisions", drive = Drive::Custom(zoom_the_time_area))]
fn musical_divisions(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    musical(ui, data, "musical", DivisionLook::Lines, |view| view)
}

/// The label of the button that switches the phrase story's look.
const SWITCH_LOOK: &str = "Switch look";

/// A ruler over a time area of four-bar phrases, every second one shaded and its first bar's number larger and
/// brighter on the ruler; the button switches to the plain lines of the same divisions.
#[story(TimelineView<'static>, covers = [], title = "Phrase bands", drive = Drive::Never)]
fn phrase_bands(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    // The stack lays the button out from the reading start, so it mirrors with the time area under it.
    let shown = Stack::new().show(ui, |ui, _| {
        let lines = data.value("phraseLines", false);
        if clicked(&Button::new(SWITCH_LOOK).show(ui)) {
            *lines = !*lines;
        }
        let look = if *lines { DivisionLook::Lines } else { DivisionLook::Phrases };
        musical(ui, data, "phrases", look, |view| view)
    });
    shown.inner.unwrap_or_default()
}

/// A music editor's time area: a [`RulerLook::Music`] ruler numbering every bar over four-bar phrases, a loop region
/// from 4 s to 12 s shaded across the ruler and carried down the time area as an accent band, and a time selection from
/// 16 s to 20 s as a band in the text ink.
#[story(TimelineView<'static>, covers = [], title = "Loop and selection bands", drive = Drive::Never)]
fn loop_and_selection_bands(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let meter = data.value("bands", (Arc::new(FixedMeter::story()), TimeView::new(Tick::ZERO, POINTS_PER_SECOND * 2.0)));
    let (meter, view) = (Arc::clone(&meter.0) as Arc<dyn TimeDivisions>, &mut meter.1);
    let seconds = |from: f64, to: f64| TimeRange::from_bounds(Tick::from_seconds_f64(from), Tick::from_seconds_f64(to));
    let (looped, selected) = (seconds(4.0, 12.0), seconds(16.0, 20.0));
    let bands = [TimeBand::new(looped, TimeBandLook::Loop), TimeBand::new(selected, TimeBandLook::Selection)];
    let area = TimelineView::new("Time", Bind::bound(view), format(), Tick::from_seconds_f64(END_SECONDS))
        .divisions(meter)
        .division_look(DivisionLook::Phrases)
        .bands(&bands);
    let out = area.show(ui, |ui, _| {
        TimelineRuler::new("Time ruler", Bind::given(Tick::ZERO))
            .look(RulerLook::Music)
            .work_area(looped)
            .in_out((Some(selected.start), Some(selected.end())))
            .show(ui);
    });
    out.output.into()
}

/// Under [`AltWheel::Pane`] the Alt wheel over the time area is left to the rows under the pointer: the drive's Alt
/// turn zooms nothing.
#[story(TimelineView<'static>, covers = [], title = "Alt+wheel to the rows", drive = Drive::Custom(zoom_the_time_area))]
fn alt_wheel_to_the_rows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    musical(ui, data, "altPane", DivisionLook::Lines, |view| view.alt_wheel(AltWheel::Pane))
}

/// Under [`TimeKeys::Cells`] the arrows are the hosted cell cursor's: the view keeps Home, End and its zoom commands.
#[story(TimelineView<'static>, covers = [], title = "Cell cursor keys", drive = Drive::Never)]
fn cell_cursor_keys(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    musical(ui, data, "cells", DivisionLook::Lines, |view| view.time_keys(TimeKeys::Cells))
}

/// The label of the button that asks the fit story's view to show its range.
const FIT_RANGE: &str = "Show 8 to 12 seconds";

/// A button asks the view to show 8 s to 12 s across its time area; the request is passed once, on the pass after the
/// click, and the view keeps the fit it wrote.
#[story(TimelineView<'static>, covers = [], title = "Fit a range", drive = Drive::Never)]
fn fit_a_range(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (asked, view) = data.value("fitRange", (None::<TimeRange>, TimeView::new(Tick::ZERO, POINTS_PER_SECOND)));
    // As in the phrase story, the stack mirrors the button with the time area.
    let shown = Stack::new().show(ui, |ui, _| {
        if clicked(&Button::new(FIT_RANGE).show(ui)) {
            *asked = Some(TimeRange::from_bounds(Tick::from_seconds_f64(8.0), Tick::from_seconds_f64(12.0)));
        }
        let area = TimelineView::new("Time", Bind::bound(view), format(), Tick::from_seconds_f64(END_SECONDS));
        let area = match asked.take() {
            Some(range) => area.show_range(range),
            None => area,
        };
        let out = area.show(ui, |ui, _| {
            TimelineRuler::new("Time ruler", Bind::given(Tick::ZERO)).show(ui);
        });
        StoryOutput::from(out.output)
    });
    shown.inner.unwrap_or_default()
}

/// The marks of the host marks story: a step cursor's line at 6 s and a pattern end's flag at 20 s.
fn story_marks() -> [TimeMark; 2] {
    [
        TimeMark::new("step", "Step cursor", Tick::from_seconds_f64(6.0), TimeMarkLook::Line),
        TimeMark::new("end", "Pattern end", Tick::from_seconds_f64(20.0), TimeMarkLook::Flag),
    ]
}

/// A step cursor's line and a pattern end's flag across a ruler and the panes' room under it, drawn by the view's
/// overlay.
#[story(TimelineView<'static>, covers = [], title = "Host marks", drive = Drive::Never)]
fn host_marks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let view = data.value("marks", TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
    let overlay = Overlay::default();
    let marks = story_marks();
    let area = TimelineView::new("Time", Bind::bound(view), format(), Tick::from_seconds_f64(END_SECONDS)).overlay(&overlay).marks(&marks);
    let out = area.show(ui, |ui, _| {
        TimelineRuler::new("Time ruler", Bind::given(Tick::ZERO)).show(ui);
        // The room under the ruler stands for two panes: the overlay takes their union, as the panel reports it, and a
        // mark crosses the boundary between them.
        let room = ui.available_rect_before_wrap();
        let [upper, lower] = drop_rows(room, 0.0).map(|row| row.rect);
        overlay.panes(upper.union(lower), room.left());
    });
    out.output.into()
}

/// The drop layer story's two rows, each half the area high, their lanes starting `header` points in.
fn drop_rows(area: Rect, header: f32) -> [TimelineRow; 2] {
    let half = area.height() / 2.0;
    let row = |index: u64, kind: TrackKind, top: f32| {
        let rect = Rect::from_min_max(Pos2::new(area.left(), top), Pos2::new(area.right(), top + half));
        TimelineRow::new(TrackId(index), kind, rect, rect, area.left() + header)
    };
    [row(1, TrackKind::Video, area.top()), row(2, TrackKind::Audio, area.top() + half)]
}

/// The drop layer over two rows of a time area, its bands drawn into the view's overlay: a payload hovering a lane
/// shows a one-second band on its row; over a header or below the rows it is refused. Its own surface has no parts,
/// so the suite's part cases have nothing of it to reach.
#[story(TimelineDropLayer<'static, u32>, covers = [Default], title = "timeline_drop_layer", drive = Drive::Never)]
fn timeline_drop_layer(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let view = data.value("drops", TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
    let overlay = Overlay::default();
    let targets = SnapTargets::new();
    let rule = |hover: &DropHover<'_, u32>| {
        let track = hover.track.filter(|_| hover.in_lane)?;
        Some(DropPreview::Bands(vec![DropBand::new(TimeRange::new(hover.at, Tick::from_seconds_f64(1.0)), "dropBand").track(track)]))
    };
    let out = TimelineView::new("Time", Bind::bound(view), format(), Tick::from_seconds_f64(END_SECONDS)).overlay(&overlay).show(ui, |ui, _| {
        let area = ui.available_rect_before_wrap();
        let header = craft_ui::runtime::env::Env::of(ui).tokens.size.control.sm;
        let rows = drop_rows(area, header);
        overlay.panes(area, area.left() + header);
        TimelineDropLayer::new(&rule, area, &rows, &targets, &overlay).show_at(ui, area)
    });
    out.inner.map(StoryOutput::from).unwrap_or_default()
}
