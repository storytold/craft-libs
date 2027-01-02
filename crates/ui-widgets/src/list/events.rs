//! `EventLog`, the messages, successes, warnings and errors of commands and background work as an item source, and
//! `EventList`, in one of two layouts: the log's rows, newest first, each a `ListRow` with a level icon, the message
//! and its age; or the console's lines, oldest first, each the message on one unwrapped line in the mono role and the
//! level's ink with an optional strong run, selectable and copyable, announced as they arrive and following the newest
//! line.

use super::view_words::EventWords;
use super::{ListRow, RowEvent, RowInk};
use crate::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, Politeness, Props as _, Role, RowState,
    ScrollAnchor, SelectMode, Sizing,
};
use crate::notices::tone_icon;
use crate::primitives::{IconSpec, Span};
use crate::runtime::env::{Label, WordSet as _};
use crate::style::{ComponentStyle, FocusLook, Stateful, StyleCx, SurfaceKind, SurfaceLook};
use craft_behavior::{DisplayOrder, IconId, ItemSource, Metrics, Selection, SpanLayout};
use craft_i18n::Format;
use craft_theme::TypeRole;
use craft_theme::variant::Tone;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::ops::Range;

/// How bad an event is; ordered, so a filter keeps the levels at or above its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[non_exhaustive]
pub enum EventLevel {
    /// For information.
    #[default]
    Info,
    /// A step that finished well.
    Success,
    /// Worth a look.
    Warning,
    /// Something failed.
    Error,
}

impl EventLevel {
    /// The icon of the level: the mark of its tone, the one tone-to-icon mapping.
    pub fn icon(self) -> IconId {
        // Every level's tone has a mark; the fallback only satisfies the neutral tones, which no level has.
        IconId::new(tone_icon(self.tone()).unwrap_or("info"))
    }

    /// The semantic tone of the level.
    pub fn tone(self) -> Tone {
        match self {
            EventLevel::Info => Tone::Info,
            EventLevel::Success => Tone::Good,
            EventLevel::Warning => Tone::Warn,
            EventLevel::Error => Tone::Bad,
        }
    }

    /// The localized name of the level.
    pub fn word(self, words: &EventWords) -> &str {
        match self {
            EventLevel::Info => words.info.as_str(),
            EventLevel::Success => words.success.as_str(),
            EventLevel::Warning => words.warning.as_str(),
            EventLevel::Error => words.error.as_str(),
        }
    }
}

/// One event, in the app's words.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LogEvent {
    /// The app's id; it keeps the selection while new events arrive.
    pub id: u64,
    /// How serious the event is.
    pub level: EventLevel,
    /// What reported it: "Auto-save", "Render", a command's name.
    pub source: String,
    /// What happened, already translated.
    pub message: String,
    /// How many times in a row it happened (1 for once).
    pub count: u32,
    /// When, in milliseconds since the Unix epoch, from the app's clock.
    pub time_ms: u64,
    /// A byte range of `message` shown in the strong weight.
    pub strong: Option<Range<usize>>,
}

impl LogEvent {
    /// An event `id` of `level` from `source` that says `message`, once, at `time_ms`.
    pub fn new(id: u64, level: EventLevel, source: impl Into<String>, message: impl Into<String>, time_ms: u64) -> Self {
        LogEvent { id, level, source: source.into(), message: message.into(), count: 1, time_ms, strong: None }
    }

    /// A byte range of `message` in the strong weight; an invalid range is ignored.
    #[must_use]
    pub fn strong(mut self, run: Range<usize>) -> Self {
        // `get` is `None` for a range out of bounds, reversed or off a char boundary.
        if self.message.get(run.clone()).is_some_and(|text| !text.is_empty()) {
            self.strong = Some(run);
        }
        self
    }

    /// The event happened `count` times in a row.
    #[must_use]
    pub const fn count(mut self, count: u32) -> Self {
        self.count = count;
        self
    }

    /// The message with its repeat count: "Disk almost full  (\u{d7}3)".
    pub fn message_with_count(&self, words: &EventWords, format: &Format) -> String {
        match self.count {
            0 | 1 => self.message.clone(),
            n => words.repeated.fill(&[("message", self.message.as_str()), ("count", format.integer(n).as_str())]),
        }
    }

    /// The age of the event at `now_ms`, in whole seconds; an event after `now_ms` is 0 seconds old.
    pub fn age_seconds(&self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.time_ms) / 1000
    }

    /// The event as one console line: its message with the repeat count in the level's ink and the mono role, its
    /// `strong` run in the strong weight, with no icon and no age. The line shows a carriage return or line feed as a
    /// space so the event stays one line; the accessible name keeps the message as it is.
    pub fn console_row(&self, words: &EventWords, format: &Format) -> ListRow<'static> {
        let counted = self.message_with_count(words, format);
        let name = words.console_row_name.fill(&[("level", self.level.word(words)), ("message", counted.as_str())]);
        // Each break is one byte replaced by one byte, so `strong`, a byte range of the message, stays valid.
        let one_line = |text: &str| text.replace(['\r', '\n'], " ");
        let message = one_line(&self.message);
        let (shown, spans) = match &self.strong {
            Some(run) if message.get(run.clone()).is_some_and(|text| !text.is_empty()) => {
                let (before, after) = match self.count {
                    0 | 1 => (String::new(), String::new()),
                    n => words.repeated_around(format.integer(n).as_str()),
                };
                let spans: Vec<Span<'static>> = [
                    Span::new(before),
                    Span::new(message[..run.start].to_owned()),
                    Span::new(message[run.clone()].to_owned()).strong(),
                    Span::new(message[run.end..].to_owned()),
                    Span::new(after),
                ]
                .into_iter()
                .filter(|span| !span.text.is_empty())
                .collect();
                (spans.iter().map(|span| &*span.text).collect::<String>(), spans)
            }
            _ => (one_line(&counted), Vec::new()),
        };
        ListRow::new(shown).label_spans(spans).accessible_name(name).role(TypeRole::Mono).tone(self.level.tone()).ink(RowInk::Tone)
    }

    /// The event as a list row: its level icon, its message with the repeat count and, at the end, `age` in the
    /// caption role. A screen reader reads the message, the level and the age. `striped` is `ItemCx::row.striped`.
    pub fn row(&self, age: &str, words: &EventWords, format: &Format, striped: bool) -> ListRow<'static> {
        let message = self.message_with_count(words, format);
        let name = words.row_name.fill(&[("level", self.level.word(words)), ("message", message.as_str()), ("age", age)]);
        let age = age.to_owned();
        ListRow::new(message).accessible_name(name).icon(IconSpec::svg(self.level.icon())).tone(self.level.tone()).striped(striped).trailing(age)
    }
}

/// What the log keeps between passes; the app stores it with its panel state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EventLogState {
    /// The least level shown.
    pub min_level: EventLevel,
}

/// How many events of each level a log holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LevelCounts {
    /// Events of `Info`.
    pub info: usize,
    /// Events of `Success`.
    pub success: usize,
    /// Events of `Warning`.
    pub warning: usize,
    /// Events of `Error`.
    pub error: usize,
}

/// The events at or above a level, newest first, as an item source keyed by event id.
#[derive(Clone, Debug)]
pub struct EventLog<'a> {
    events: &'a [LogEvent],
    shown: Vec<usize>,
}

impl<'a> EventLog<'a> {
    /// The events of `events`, given in the order they happened (oldest first), that are at or above the level of
    /// `state`.
    pub fn new(events: &'a [LogEvent], state: &EventLogState) -> Self {
        let shown = (0..events.len()).rev().filter(|&at| events[at].level >= state.min_level).collect();
        EventLog { events, shown }
    }

    /// The event shown at position `at`.
    pub fn event(&self, at: usize) -> Option<&'a LogEvent> {
        self.shown.get(at).map(|&index| &self.events[index])
    }

    /// The shown events oldest first, as the console lists them.
    #[must_use]
    pub fn oldest_first(mut self) -> Self {
        self.shown.reverse();
        self
    }

    /// How many events of each level the whole log holds, shown or not.
    pub fn counts(&self) -> LevelCounts {
        self.events.iter().fold(LevelCounts::default(), |mut counts, event| {
            match event.level {
                EventLevel::Info => counts.info += 1,
                EventLevel::Success => counts.success += 1,
                EventLevel::Warning => counts.warning += 1,
                EventLevel::Error => counts.error += 1,
            }
            counts
        })
    }
}

impl DisplayOrder<u64> for EventLog<'_> {
    fn len(&self) -> usize {
        self.shown.len()
    }

    fn key(&self, at: usize) -> u64 {
        self.events[self.shown[at]].id
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.event(at).map(|event| Cow::Borrowed(event.message.as_str()))
    }
}

impl ItemSource<u64> for EventLog<'_> {}

/// The ground of the lists an app logs records in: the event list and the findings list. An app sets it once at its
/// root (`RootEnv::values`); the lists read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LogListLook {
    /// The rows lie in a sunken well, set off from the panel around them.
    #[default]
    Well,
    /// FilmCraft's: the rows lie straight on the panel's surface, with no well or edge of their own.
    Plain,
}

impl LogListLook {
    /// The surface a log list paints under its rows in `cx`: the sunken well, or none.
    pub(super) fn surface(cx: &StyleCx<'_>) -> Option<SurfaceLook> {
        match cx.env::<LogListLook>() {
            LogListLook::Well => Some(SurfaceLook::new(Stateful::new(cx.color(cx.tokens.color.surface.sunken))).kind(SurfaceKind::Sunken)),
            LogListLook::Plain => None,
        }
    }
}

/// The style of the event list: the ground its app's [`LogListLook`] names, and the focus ring around the whole list.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct EventListStyle {
    /// Padding around the rows and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
    /// The focus ring.
    #[style(focus)]
    pub focus: Option<FocusLook>,
}

/// The list of events: one selected event in the log layout, several in the console; an empty log says so.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection)]
pub struct EventList<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<u64>>>,
}

impl<'a> EventList<'a> {
    /// An event list named `label`.
    pub fn new(label: impl Into<Label>) -> Self {
        EventList {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            items: CollectionProps::new()
                .select(SelectMode::Single)
                .striped(true)
                .allow_empty(true)
                .empty(EventWords::word(NONE).map_or(Label::Empty, Label::Word)),
            selection: None,
        }
        .label(label)
    }

    /// How the events are laid out ([`EventListLayout::Log`] by default). The console selects several lines, copies
    /// the selected lines in display order, lays each line out unwrapped with sideways scroll for a long one, has no
    /// stripes, is a polite live region so a screen reader reads new lines, and follows the newest line while the user
    /// left the scroll at the end; the caller gives it [`EventLog::oldest_first`] and [`LogEvent::console_row`] rows.
    // The collection step reads `CollectionProps` before `finish`, so the layout writes them here.
    #[must_use]
    pub fn layout(mut self, layout: EventListLayout) -> Self {
        let console = layout == EventListLayout::Console;
        self.items = self
            .items
            .select(if console { SelectMode::Multi } else { SelectMode::Single })
            .striped(!console)
            .copy_rows(console)
            .unwrapped_rows(console);
        self.items.scroll_anchor = if console { ScrollAnchor::End } else { ScrollAnchor::default() };
        self.props.live = console.then_some(Politeness::Polite);
        self
    }
}

impl Component for EventList<'_> {
    const ROLE: Role = Role::LIST;
    const PARTS: bool = false;
    type Style = EventListStyle;
    type Output = CollectionResponse<u64, RowEvent>;

    fn style(cx: &StyleCx<'_>, _: EventListStyleKey) -> EventListStyle {
        EventListStyle { metrics: Metrics::default(), surface: LogListLook::surface(cx), focus: Some(cx.focus_look()) }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for EventList<'_> {
    type Key = u64;
    type ItemLayout = SpanLayout;
    type Selection = Selection<u64>;
    type Item<'r> = ListRow<'r>;
    type ItemEvent = RowEvent;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<u64>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, source: &dyn ItemSource<u64>, width: f32, cx: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::sized(source, width, self.items.row_height.of(cx))
    }

    fn dress<'r>(&self, row: Self::Item<'r>, state: &RowState) -> Self::Item<'r> {
        row.rows(self.items.row_height).ruled_between(state)
    }
}

/// How an [`EventList`] lays its events out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EventListLayout {
    /// The log: newest first, a level icon, the message and the age, one event selected.
    #[default]
    Log,
    /// The console: one unwrapped line per event, oldest first, in the level's ink and the mono role, several lines
    /// selected and copied, announced as they arrive, following the newest line.
    Console,
}

/// The id of the word an empty log shows.
const NONE: &str = "eventLog.none";
