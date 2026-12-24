//! `EventsPanel`: the event log with its level filter, per-level counts, Clear All and a details pane.

use crate::bars::{Bar, BarKind};
use crate::buttons::Button;
use crate::contract::{Bind, CollectionResponse, EditResponse, Entry, Gap, Pad, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use crate::display::{Icon, Shade, Text};
use crate::layout_components::Stack;
use crate::list::{EventLevel, EventList, EventLog, EventLogState, EventWords, LogEvent, RowEvent};
use crate::pickers::Select;
use crate::primitives::{IconSpec, Span};
use crate::runtime::env::{Env, Label};
use crate::style::SurfaceKind;
use crate::text::SelectableText;
use craft_behavior::Selection;
use egui::Ui;
use std::cell::Cell;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// What [`EventsPanel`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct EventsPanelOutput {
    /// The event list's response: selection and row events.
    pub list: Option<CollectionResponse<u64, RowEvent>>,
    /// The edit of the least-level filter.
    pub level: Option<EditResponse<EventLogState>>,
    /// Clear All was pressed this pass; the host clears its log.
    pub cleared: bool,
}

/// The events panel: a header bar with the least-level select, the per-level counts over the whole log and Clear All;
/// an event list; and a details pane for the selected shown event. The counts draw each level's icon through
/// `EventLevel::icon`, the icon the list rows show. Keys: `k.filter`, `k.filter.<level>`, `k.clearAll`, `k.details`,
/// `k.row.<id>`.
#[must_use = "show the panel with `show`"]
#[derive(crate::contract::Pattern)]
pub struct EventsPanel<'a> {
    label: Label,
    events: &'a [LogEvent],
    state: Bind<'a, EventLogState>,
    selection: Bind<'a, Selection<u64>>,
    age: Box<dyn Fn(u64) -> String + 'a>,
    key: Option<Arc<str>>,
}

impl<'a> EventsPanel<'a> {
    /// A panel named `label` over `events` (oldest first), keeping its filter in `state` and its selection in
    /// `selection`; `age` turns an event's timestamp in milliseconds into its age text.
    pub fn new(
        label: impl Into<Label>,
        events: &'a [LogEvent],
        state: Bind<'a, EventLogState>,
        selection: Bind<'a, Selection<u64>>,
        age: impl Fn(u64) -> String + 'a,
    ) -> Self {
        EventsPanel { label: label.into(), events, state, selection, age: Box::new(age), key: None }
    }

    /// Names the panel's controls and rows for automation.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows the panel across the room offered.
    pub fn show(self, ui: &mut Ui) -> EventsPanelOutput {
        let EventsPanel { label, events, mut state, mut selection, age, key } = self;
        let env = Env::of(ui);
        let words = env.words::<EventWords>();
        let entries = [
            Entry::new(EventLevel::Info, words.all_events.clone()).key("info"),
            Entry::new(EventLevel::Warning, words.warnings_and_errors.clone()).key("warning"),
            Entry::new(EventLevel::Error, words.errors_only.clone()).key("error"),
        ];
        let cleared = Cell::new(false);
        let shown = Stack::new().fill().show(ui, |ui, root| {
            // A measuring run reports no action; each pass handles only the input it receives.
            cleared.set(false);
            let before = state.reborrow().read(root).and_then(|held| held.same().cloned()).unwrap_or_default();
            let selected = selection.reborrow().read(root).and_then(|held| held.same().cloned()).unwrap_or_default();
            let counts = EventLog::new(events, &before).counts();
            // The bar's members stand the control gap apart (`Gap::Item`), not a tool bar's tight one: at the tight gap
            // each count touches the next level's glyph ('1⚠1'), so a count reads as belonging to either glyph.
            let mut bar = Bar::new(label.clone(), BarKind::Tool).tab_stops().gap(Gap::Item);
            bar = bar.trailing(|ui, _| {
                let mut button = Button::new(words.clear_all.clone());
                if let Some(key) = &key {
                    button = button.automation_key(format!("{key}.clearAll"));
                }
                if crate::contract::clicked(&button.show(ui)) {
                    cleared.set(true);
                }
            });
            let bar = bar.show(ui, |ui, _| {
                let mut filter = Select::new(words.filter.clone(), Bind::given(before.min_level), &entries);
                if let Some(key) = &key {
                    filter = filter.automation_key(format!("{key}.filter"));
                }
                let edit = filter.show(ui).map(|min_level| {
                    let mut state = before.clone();
                    state.min_level = min_level;
                    state
                });
                for (level, count, name) in [
                    (EventLevel::Error, counts.error, &words.error_count),
                    (EventLevel::Warning, counts.warning, &words.warning_count),
                    (EventLevel::Success, counts.success, &words.success_count),
                    (EventLevel::Info, counts.info, &words.message_count),
                ] {
                    Icon::new(IconSpec::svg(level.icon())).tone(level.tone()).show(ui);
                    let n = count as u64;
                    let digits = env.format().integer(n);
                    Text::styled(vec![Span::new(digits.clone()).tabular()])
                        .label(name.text(n, &digits))
                        .numeric(n as f64)
                        .shade(Shade::Muted)
                        .show(ui);
                }
                edit
            });
            let level = bar.inner;
            if let Some(level) = &level {
                for event in level.events.iter() {
                    let _ = state.reborrow().write(root, event);
                }
            }
            let current = level.as_ref().and_then(|level| level.value().cloned()).unwrap_or(before);
            let log = EventLog::new(events, &current);
            let details = (0..events.len()).filter_map(|at| log.event(at)).find(|event| selected.contains(&event.id));
            let mut stack = Stack::new().fill();
            if let Some(event) = details {
                let words = &words;
                let age = &age;
                let key = &key;
                stack = stack.footer(move |ui, _| {
                    let level = event.level.word(words);
                    let time = age(event.time_ms);
                    let heading = words.details.fill(&[("level", level), ("source", event.source.as_str()), ("time", time.as_str())]);
                    Stack::new().fill_width().surface(SurfaceKind::Sunken).pad(Pad::Control).show(ui, |ui, _| {
                        Text::new(heading.clone()).shade(Shade::Muted).show(ui);
                        let mut text = SelectableText::new(event.message.clone(), &event.message).multiline();
                        if let Some(key) = key {
                            text = text.automation_key(format!("{key}.details"));
                        }
                        text.show(ui);
                    });
                });
            }
            let list = stack.show(ui, |ui, _| {
                EventList::new(label.clone()).selection(selection.reborrowed()).show_items(ui, &log, &mut |_, icx| {
                    let Some(event) = log.event(icx.at) else { return crate::list::ListRow::spacer() };
                    let mut row = event.row(&age(event.time_ms), &words, env.format(), icx.row.striped);
                    if let Some(key) = &key {
                        row = row.automation_key(format!("{key}.row.{}", event.id));
                    }
                    row
                })
            });
            (level, list.inner)
        });
        let (level, list) = shown.inner.unwrap_or((None, None));
        EventsPanelOutput { list, level, cleared: cleared.get() }
    }
}
