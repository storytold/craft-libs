//! Stories of `TimelineView`: the time area over a 30 s sequence with its bar, the strip chromes and the wheel that
//! scrolls time.

use super::{PressView, TimelineView, WheelScroll};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::ruler::TimelineRuler;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, Validity};
use craft_ui::runtime::env::Message;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, pointer, story};
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Ui, Vec2};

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
