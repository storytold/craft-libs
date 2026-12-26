//! Stories of the events panel with a full log, a selection, a filter and an empty log.

use super::EventsPanel;
use crate::contract::Bind;
use crate::list::{EventLevel, EventLogState, LogEvent};
use crate::runtime::env::{AgeStyle, Env};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_behavior::Selection;
use egui::Ui;

const NOW: u64 = 3_600_000;

fn events() -> Vec<LogEvent> {
    vec![
        LogEvent::new(1, EventLevel::Info, "Document", "Document opened", NOW - 60_000),
        LogEvent::new(2, EventLevel::Warning, "Render", "A frame was skipped", NOW - 30_000),
        LogEvent::new(3, EventLevel::Error, "Save", "Could not save the document", NOW - 5_000),
    ]
}

fn panel(ui: &mut Ui, data: &mut StoryData, events: &[LogEvent], initial: EventLogState, selected: Selection<u64>) -> StoryOutput {
    let env = Env::of(ui);
    let mut state = data.value("level", initial).clone();
    let mut selection = data.value("selection", selected).clone();
    let out = EventsPanel::new("Events", events, Bind::bound(&mut state), Bind::bound(&mut selection), move |time| {
        env.relative_age(NOW.saturating_sub(time) / 1000, AgeStyle::Short)
    })
    .show(ui);
    *data.value("level", EventLogState::default()) = state;
    *data.value("selection", Selection::default()) = selection;
    out.list.map(StoryOutput::from).unwrap_or_default().readout(format!("Clear: {}", out.cleared))
}

#[story(EventsPanel<'static>, covers = [Default, Many], drive = Drive::Never, title = "Events")]
fn events_panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let events: Vec<_> = (0..300).map(|id| LogEvent::new(id, EventLevel::Info, "Document", format!("Event {id}"), NOW - id * 1000)).collect();
    panel(ui, data, &events, EventLogState::default(), Selection::default())
}

#[story(EventsPanel<'static>, covers = [], drive = Drive::Never, title = "Event details")]
fn events_panel_details(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, &events(), EventLogState::default(), Selection::single(2))
}

#[story(EventsPanel<'static>, covers = [], drive = Drive::Never, title = "Errors only")]
fn events_panel_filtered(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut state = EventLogState::default();
    state.min_level = EventLevel::Error;
    panel(ui, data, &events(), state, Selection::default())
}

#[story(EventsPanel<'static>, covers = [], drive = Drive::Never, title = "Empty")]
fn events_panel_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    panel(ui, data, &[], EventLogState::default(), Selection::default())
}
