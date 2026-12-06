//! Transition lanes inside a timeline view.

use craft_behavior::EditEvent;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::testing::{StoryData, StoryOutput, story};
use egui::Ui;

use super::{TransitionEdit, TransitionEnds, TransitionFace, TransitionInfo, TransitionLane};
use crate::model::{ClipId, ClipInfo, TrackId};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::ClipFill;
use crate::ui::{TimelineRuler, TimelineView};

fn seconds(value: f64) -> Tick {
    Tick::from_seconds_f64(value)
}

fn clip(id: u64, name: &'static str, start: f64, end: f64) -> ClipInfo<'static> {
    ClipInfo {
        id: ClipId(id),
        track: TrackId(1),
        range: TimeRange::from_bounds(seconds(start), seconds(end)),
        name,
        label: None,
        enabled: true,
        source: None,
        ..Default::default()
    }
}

fn lane(ui: &mut Ui, data: &mut StoryData, ends: TransitionEnds, short: bool, inspector: bool) -> StoryOutput {
    let initial = if short { TimeRange::from_bounds(seconds(4.9), seconds(5.1)) } else { TimeRange::from_bounds(seconds(4.0), seconds(6.0)) };
    let (view, playhead, span, cut) = data.value("timeline", (TimeView::new(Tick::ZERO, 40.0), seconds(5.0), initial, seconds(5.0)));
    let transition = TransitionInfo::new(1, *span, *cut)
        .reach(TimeRange::from_bounds(seconds(2.0), seconds(8.0)))
        .roll(TimeRange::from_bounds(seconds(4.0), seconds(6.0)))
        .name("Dissolve")
        .selected(true)
        .ends(ends);
    let a = clip(1, "Outgoing", 1.0, 5.0);
    let b = clip(2, "Incoming", 5.0, 9.0);
    let output = TimelineView::new("Timeline", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
        .strip()
        .show(ui, |ui, _| {
            Stack::new()
                .show(ui, |ui, _| {
                    TimelineRuler::new("Ruler", Bind::bound(&mut *playhead)).show(ui);
                    let lane = TransitionLane::new("Transition", &transition, (ends != TransitionEnds::NoOutgoing).then_some(&a), Some(&b));
                    let lane = if inspector { lane.fill(ClipFill::Neutral).face(TransitionFace::Outlined) } else { lane };
                    lane.show(ui)
                })
                .inner
        })
        .inner
        .flatten();
    if let Some(output) = &output
        && let Some(EditEvent::Commit { after: value, .. } | EditEvent::Set { after: value, .. }) = &output.edit
    {
        match value {
            TransitionEdit::Span { span: next, .. } => *span = *next,
            TransitionEdit::Roll { delta, .. } => *cut = seconds(5.0) + *delta,
        }
    }
    output.map(StoryOutput::from).unwrap_or_default()
}

#[story(TransitionLane<'static>, covers = [Default])]
fn transition_lane(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, TransitionEnds::Both, false, false)
}

#[story(TransitionLane<'static>, covers = [], title = "Fade from nothing")]
fn fade_from_nothing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, TransitionEnds::NoOutgoing, false, false)
}

#[story(TransitionLane<'static>, covers = [], title = "Short")]
fn short_transition(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, TransitionEnds::Both, true, false)
}

/// The mini timeline an inspector shows for its one transition: neutral clips and the span outlined, not crossed.
#[story(TransitionLane<'static>, covers = [], title = "Inspector")]
fn inspector_transition(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, TransitionEnds::Both, false, true)
}
