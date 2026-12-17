//! A clip lane shown on its own in a timeline view.

use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{StoryData, StoryOutput, story};
use egui::Ui;

use super::{ClipFill, ClipLane};
use crate::model::{ClipId, ClipInfo, TrackId};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::TimelineView;

/// One four-second clip in a ten-second view, its lane filled as `fill` says.
fn lane(ui: &mut Ui, data: &mut StoryData, fill: ClipFill) -> StoryOutput {
    let view = data.value("view", TimeView::new(Tick::ZERO, 40.0));
    let clip = ClipInfo {
        id: ClipId(1),
        track: TrackId(1),
        range: TimeRange::from_bounds(Tick::ZERO, Tick::from_seconds_f64(4.0)),
        name: "Clip",
        label: None,
        enabled: true,
        source: None,
        ..Default::default()
    };
    TimelineView::new("Timeline", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), Tick::from_seconds_f64(10.0))
        .strip()
        .show(ui, |ui, _| ClipLane::new(std::slice::from_ref(&clip)).fill(fill).show(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

#[story(ClipLane<'static>, covers = [Default])]
fn clip_lane(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, ClipFill::Label)
}

/// The lane an inspector's header shows: the clip on the raised surface, not in its label colour.
#[story(ClipLane<'static>, covers = [])]
fn clip_lane_neutral(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, ClipFill::Neutral)
}

/// A caption track's lane: the unlabelled caption in the caption clip colour.
#[story(ClipLane<'static>, covers = [])]
fn clip_lane_caption(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, ClipFill::Caption)
}
