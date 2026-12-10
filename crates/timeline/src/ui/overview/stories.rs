//! Stories of `TimelineOverview`: eight tracks of runs, one clip muted, the visible window and the playhead.

use craft_ui::contract::{Bind, Show as _, Validity};
use craft_ui::runtime::env::Message;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use egui::{Pos2, Rect, Ui, Vec2};

use super::{OverviewClip, TimelineOverview, overview_runs};
use crate::time::{Tick, TimeRange, TimeView};
use crate::ui::LabelPalette;

/// The tracks of the story and the clips of each.
const TRACKS: usize = 8;
const CLIPS: usize = 6;
/// The track and the clip of it that is muted.
const MUTED: (usize, usize) = (3, 2);
/// The room the story's caller keeps past the last clip, in seconds: the overview spans it too.
const TAIL: f64 = 10.0;

/// Eight tracks of six clips in the label colours, of uneven lengths and gaps, one of them muted, and the end of the
/// last clip.
fn tracks() -> (Vec<Vec<OverviewClip>>, Tick) {
    let palette = LabelPalette::default();
    let mut end = Tick::ZERO;
    let tracks = (0..TRACKS)
        .map(|track| {
            let mut at = (track % 3) as f64 * 2.0;
            (0..CLIPS)
                .map(|clip| {
                    let length = 6.0 + ((track + clip) % 4) as f64 * 3.0;
                    let range = TimeRange::new(Tick::from_seconds_f64(at), Tick::from_seconds_f64(length));
                    at += length + 1.0 + ((track + 2 * clip) % 3) as f64 * 2.0;
                    end = end.max(range.end());
                    OverviewClip::new(range, palette.0[(track * 2 + clip) % palette.0.len()]).muted((track, clip) == MUTED)
                })
                .collect()
        })
        .collect();
    (tracks, end)
}

/// Where the story's view starts and its zoom, in points per second, and its playhead, in seconds.
const VIEW_START: f64 = 20.0;
const VIEW_ZOOM: f64 = 10.0;
const PLAYHEAD: f64 = 30.0;

/// The closest zoom the invalid story accepts, in points per second.
const CLOSEST_ZOOM: f64 = 100.0;
/// How far the drives drag, as a share of the overview's width.
const DRAG_SHARE: f32 = 0.15;
/// Where inside the window the window drive presses, as a share of the window's width from its start: off its centre.
const GRAB_SHARE: f32 = 0.3;
/// How far inside the window's end edge the end drive presses, in points: inside the end's grab zone.
const END_INSET: f32 = 2.0;

/// Shows the overview of the eight tracks over `view`, over the clips' end and the tail the caller keeps past it.
fn shown(ui: &mut Ui, view: Bind<'_, TimeView>) -> StoryOutput {
    let width = ui.available_width();
    let (tracks, end) = tracks();
    let runs = overview_runs(&tracks, end + Tick::from_seconds_f64(TAIL), width);
    TimelineOverview::new("Overview", &runs, view, end).shown_width(width).playhead(Tick::from_seconds_f64(PLAYHEAD)).show(ui).into()
}

/// Where the window of the eight tracks' story lies on the overview `shown`: the view's seconds over the overview's
/// span, the tail past the clips or the window's end, whichever is later.
fn window(shown: Rect) -> Rect {
    let (_, end) = tracks();
    let seconds = f64::from(shown.width()) / VIEW_ZOOM;
    let span = (end + Tick::from_seconds_f64(TAIL)).seconds().max(VIEW_START + seconds);
    let x = |at: f64| shown.left() + (at / span) as f32 * shown.width();
    Rect::from_x_y_ranges(x(VIEW_START)..=x(VIEW_START + seconds), shown.y_range())
}

/// Presses inside the window off its centre and drags: the window moves with the pointer and keeps its grab.
fn drag_the_window(fixture: &mut Fixture) {
    let shown = fixture.shown();
    let window = window(shown);
    let from = Pos2::new(window.left() + window.width() * GRAB_SHARE, window.center().y);
    fixture.drag_at(from, Vec2::X * (shown.width() * DRAG_SHARE));
}

/// Presses the window's end edge and drags it out: the window widens about its start.
fn drag_an_end(fixture: &mut Fixture) {
    let shown = fixture.shown();
    let window = window(shown);
    let from = Pos2::new(window.right() - END_INSET, window.center().y);
    fixture.drag_at(from, Vec2::X * (shown.width() * DRAG_SHARE));
}

#[story(TimelineOverview<'static>, covers = [Default], drive = Drive::Custom(drag_the_window))]
fn eight_tracks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data.bind("view", TimeView::new(Tick::from_seconds_f64(VIEW_START), VIEW_ZOOM)))
}

#[story(TimelineOverview<'static>, covers = [], drive = Drive::Custom(drag_an_end))]
fn resized_window(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    shown(ui, data.bind("view", TimeView::new(Tick::from_seconds_f64(VIEW_START), VIEW_ZOOM)))
}

#[story(TimelineOverview<'static>, covers = [Invalid], drive = Drive::Never)]
fn window_closer_than_the_limit(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let not_too_close = |view: &TimeView| {
        if view.points_per_second > CLOSEST_ZOOM { Validity::Refuse(Message::new("The window cannot be that narrow")) } else { Validity::Ok }
    };
    shown(ui, data.bind("close", TimeView::new(Tick::ZERO, CLOSEST_ZOOM * 2.0)).check(not_too_close))
}
