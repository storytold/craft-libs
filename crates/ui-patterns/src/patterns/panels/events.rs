//! `EventsPanel`: the event log with its level filter, per-level counts, Clear All and a details pane.

use crate::contract::{Bind, CollectionResponse, EditResponse};
use crate::list::{EventLogState, LogEvent, RowEvent};
use crate::runtime::env::Label;
use craft_behavior::Selection;
use egui::Ui;

/// What [`EventsPanel`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct EventsPanelOutput {
    /// The event list's response: selection and row events.
    pub list: CollectionResponse<u64, RowEvent>,
    /// The edit of the least-level filter.
    pub level: EditResponse<EventLogState>,
    /// Clear All was pressed this pass; the host clears its log.
    pub cleared: bool,
}

/// The events panel: a header bar with the least-level select, the per-level counts over the whole log and Clear All;
/// an event list; and a details pane for the selected shown event. The counts draw each level's icon through
/// `EventLevel::icon`, the icon the list rows show. Keys: `k.filter`, `k.filter.<level>`, `k.clearAll`, `k.details`,
/// `k.row.<id>`.
#[must_use = "show the panel with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct EventsPanel<'a> {
    label: Label,
    events: &'a [LogEvent],
    state: Bind<'a, EventLogState>,
    selection: Bind<'a, Selection<u64>>,
    age: Box<dyn Fn(u64) -> String + 'a>,
}

impl<'a> EventsPanel<'a> {
    /// A panel named `label` over `events` (oldest first), keeping its filter in `state` and its selection in
    /// `selection`; `age` says how long ago the event with the given id happened.
    pub fn new(
        label: impl Into<Label>,
        events: &'a [LogEvent],
        state: Bind<'a, EventLogState>,
        selection: Bind<'a, Selection<u64>>,
        age: impl Fn(u64) -> String + 'a,
    ) -> Self {
        EventsPanel { label: label.into(), events, state, selection, age: Box::new(age) }
    }

    /// Shows the panel across the room offered.
    pub fn show(self, ui: &mut Ui) -> EventsPanelOutput {
        let EventsPanel { label, events, state, selection, age } = self;
        let _ = (ui, label, events, state, selection, age);
        todo!("pn.K23")
    }
}
