//! A standalone clip lane in a timeline view.

use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{StoryData, StoryOutput, story};
use egui::Ui;

use super::ClipLaneHost;
use crate::model::{ClipId, ClipInfo, TrackId};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::{ClipLane, TimelineView};

#[story(ClipLaneHost<'static>, covers = [Default])]
fn clip_lane_host(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let view = data.value("view", TimeView::new(Tick::ZERO, 40.0));
    let clip = ClipInfo {
        id: ClipId(1),
        track: TrackId(1),
        range: TimeRange::from_bounds(Tick::ZERO, Tick::from_seconds_f64(4.0)),
        name: "Clip",
        label: None,
        enabled: true,
        source: None,
    };
    TimelineView::new("Timeline", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), Tick::from_seconds_f64(10.0))
        .strip()
        .show(ui, |ui, _| ClipLaneHost::new("Clips", ClipLane::new(std::slice::from_ref(&clip)), Bind::kept()).show(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}
