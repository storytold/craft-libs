//! The render (export) queue list.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemSource, Mixed, Selection, SelectionChange};
use craft_theme::{ControlSize, Variant, variant::Tone};
use craft_ui::buttons::{Button, ButtonOutput, IconButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, BodyCx, CollectionEvent, Held, NoValue, Outcome, Pattern, Props, ReorderMove, ReorderRule, SelectMode, Show as _, ShowCollection as _,
    ShowContainer as _, clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow, ProgressLayout, RowProgress};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::GlyphRole;
use egui::{Rect, Response, Ui};

craft_ui::words! {
    /// The queue's words, English by default (FilmCraft's).
    #[non_exhaustive]
    pub struct RenderQueueWords {
        title: "renderQueue.title" = "Destinations";
        empty: "renderQueue.empty" = "Send exports here with Send to Queue, then start the queue.";
        ready: "renderQueue.ready" = "Ready";
        encoding: template "renderQueue.encoding" = "Encoding {n}%";
        done: "renderQueue.done" = "Done";
        failed: template "renderQueue.failed" = "Failed: {e}";
        cancelled: "renderQueue.cancelled" = "Cancelled";
        time_left: template "renderQueue.timeLeft" = "{time} left";
        seconds: count "renderQueue.seconds" = "{n} s" | "{n} s";
        cancel: "renderQueue.cancel" = "Cancel";
        retry: "renderQueue.retry" = "Retry";
        remove: "renderQueue.remove" = "Remove";
        start: "renderQueue.start" = "Start Queue";
        stop: "renderQueue.stop" = "Stop";
        clear_finished: "renderQueue.clearFinished" = "Clear Finished";
        up: "renderQueue.up" = "Up";
        down: "renderQueue.down" = "Down";
        show_finished: "renderQueue.showFinished" = "Show finished jobs";
        no_jobs: "renderQueue.noJobs" = "No background jobs.";
        reveal: "renderQueue.reveal" = "Show in file manager";
        dismiss: "renderQueue.dismiss" = "Dismiss";
    }
}

/// An item's state.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum RenderStatus {
    /// Waiting in the queue.
    Ready,
    /// Progress 0 to 1 and the time left when the encoder knows it.
    #[non_exhaustive]
    Encoding {
        /// The share done, from 0 to 1.
        progress: f32,
        /// The time left; `None` while the encoder cannot tell.
        remaining: Option<Duration>,
    },
    /// Finished.
    Done,
    /// Stopped by an error.
    #[non_exhaustive]
    Failed {
        /// The encoder's message, in the app's words.
        error: String,
        /// The share done when it stopped, from 0 to 1; `None` when it is not known.
        reached: Option<f32>,
    },
    /// Cancelled by the user.
    #[non_exhaustive]
    Cancelled {
        /// The share done when it stopped, from 0 to 1; `None` when it is not known.
        reached: Option<f32>,
    },
    /// A running job that is not an encode: unknown extent when `progress` is `None`.
    #[non_exhaustive]
    Working {
        /// The share done, from 0 to 1; `None` while the extent is unknown.
        progress: Option<f32>,
        /// The host's steady once-a-second text.
        detail: String,
    },
}

impl RenderStatus {
    /// An encoding item `progress` of the way done with `remaining` time left.
    pub fn encoding(progress: f32, remaining: Option<Duration>) -> Self {
        RenderStatus::Encoding { progress, remaining }
    }

    /// A running job that is not an encode, `progress` of the way done when it is known, with the host's `detail` text.
    pub fn working(progress: Option<f32>, detail: impl Into<String>) -> Self {
        RenderStatus::Working { progress, detail: detail.into() }
    }

    /// A job stopped by `error`, `reached` of the way done when that is known.
    pub fn failed(error: impl Into<String>, reached: Option<f32>) -> Self {
        RenderStatus::Failed { error: error.into(), reached }
    }

    /// A job the user cancelled, `reached` of the way done when that is known.
    pub fn cancelled(reached: Option<f32>) -> Self {
        RenderStatus::Cancelled { reached }
    }

    /// Whether the job is running: encoding, or working.
    fn is_running(&self) -> bool {
        matches!(self, RenderStatus::Encoding { .. } | RenderStatus::Working { .. })
    }
}

/// How a [`RenderQueueList`] shows its items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RenderQueueStyle {
    /// The export queue: reorder, Retry, Remove and the Start, Stop and Clear footer.
    #[default]
    Queue,
    /// Background jobs: each item's source as its name, its status line and progress, and Cancel while it runs.
    Jobs,
    /// A compact strip of background jobs and results: running rows with Cancel, done rows with Reveal and Dismiss,
    /// failed rows with Dismiss; it shows itself as a toast at the corner of [`RenderQueueList::corner`] when given.
    Strip,
}

/// How a [`RenderQueueList`] in the [`Queue`](RenderQueueStyle::Queue) style lays out its rows and footer, app-wide.
/// An app sets it once at its root (`RootEnv::values`); the list reads it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum RenderQueueLook {
    /// Each row's buttons (Cancel or Retry, then Remove outermost) at its end, an encoding item's time left at the row's end, the
    /// status in the detail's own ink, and Start Queue the footer's primary button.
    #[default]
    Standard,
    /// FilmCraft's: each item's name wraps over its status line, Up, Down, Cancel or Retry and Remove stand in a line
    /// under it, the status carries the time left and the status's tone, each item is a card lifted off the column, and
    /// the footer's three buttons are plain alike.
    Stacked,
}

/// How large the cancel glyph at the end of a running job's row (the [`Jobs`](RenderQueueStyle::Jobs) style) is,
/// app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum JobCancelGlyph {
    /// A control's glyph, as the row's other trailing parts.
    #[default]
    Control,
    /// A tool rail's glyph (`size.icon.lg`), resting in the muted ink: FilmCraft's, whose cross stood clearly as a
    /// button at the bar's end.
    Large,
}

/// A queue item's id, the app's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RenderItemId(u64);

impl RenderItemId {
    /// The id `value`.
    pub const fn new(value: u64) -> Self {
        RenderItemId(value)
    }
}

/// A queue row: "Sequence \u{2192} file.mp4", the preset, the status.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RenderQueueItem {
    /// The item's identity.
    pub id: RenderItemId,
    /// The source name, such as the sequence.
    pub source: String,
    /// The output file name under `Jobs` and `Queue`; the host's detail text under `Strip`.
    pub file: String,
    /// The name of the export preset.
    pub preset: String,
    /// The item's state.
    pub status: RenderStatus,
    /// Whether the output can be shown in the file manager (the `Strip`'s Reveal button).
    pub revealable: bool,
    /// The row's automation key, in place of `{list}.item.{id}`; its buttons are `<key>.cancel`, `<key>.reveal` and
    /// `<key>.dismiss`.
    pub key: Option<Arc<str>>,
}

impl RenderQueueItem {
    /// An item `id` that renders `source` to `file` with `preset`, in `status`.
    pub fn new(id: RenderItemId, source: impl Into<String>, file: impl Into<String>, preset: impl Into<String>, status: RenderStatus) -> Self {
        RenderQueueItem { id, source: source.into(), file: file.into(), preset: preset.into(), status, revealable: false, key: None }
    }

    /// Whether the output can be shown in the file manager.
    pub fn revealable(mut self, on: bool) -> Self {
        self.revealable = on;
        self
    }

    /// Keys the row `key`, and its buttons `<key>.cancel`, `<key>.reveal` and `<key>.dismiss`.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }
}

/// What the queue asks of the app, in the order the user did it this pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum RenderQueueEvent {
    /// A drag of rows, or the list's reorder keys on the selected rows, as one gesture.
    Reorder(EditEvent<ReorderMove<RenderItemId>>),
    /// The selection changed.
    Selection(SelectionChange<RenderItemId>),
    /// Cancel the item.
    Cancel(RenderItemId),
    /// Run a failed or cancelled item again.
    Retry(RenderItemId),
    /// The row's Remove button, or Delete or Backspace on the selection (one event per item, in order).
    Remove(RenderItemId),
    /// The `Strip`'s Reveal button: show the item's output in the file manager.
    Reveal(RenderItemId),
    /// Start the queue.
    Start,
    /// Stop the queue.
    Stop,
    /// Remove every finished item.
    ClearFinished,
}

/// What the queue did this pass.
#[derive(Debug)]
#[non_exhaustive]
#[must_use]
pub struct RenderQueueListOutput {
    /// The list's response, for hover and focus.
    pub response: Response,
    /// What the user asked for this pass, in order.
    pub events: Vec<RenderQueueEvent>,
}

impl Outcome for RenderQueueListOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The items as a collection source, keyed by id.
struct Items<'a> {
    items: &'a [RenderQueueItem],
}

impl DisplayOrder<RenderItemId> for Items<'_> {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn key(&self, at: usize) -> RenderItemId {
        self.items[at].id
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Owned(format!("{} \u{2192} {}", self.items[at].source, self.items[at].file)))
    }
}

impl ItemSource<RenderItemId> for Items<'_> {}

/// A time left, rounded up to the second, in the user's digits: `45 s`, `2:05`, `1:02:05`.
pub fn format_eta(env: &Env, time: Duration) -> String {
    let words = env.words::<RenderQueueWords>();
    let format = env.format();
    let seconds = time.as_secs().saturating_add(u64::from(time.subsec_nanos() > 0));
    let digits = |n: u64| format.integer(n);
    let two = |n: u64| if n < 10 { format!("{}{}", digits(0), digits(n)) } else { digits(n) };
    match seconds {
        0..60 => words.seconds.text(seconds, &digits(seconds)),
        60..3600 => format!("{}:{}", digits(seconds / 60), two(seconds % 60)),
        _ => format!("{}:{}:{}", digits(seconds / 3600), two(seconds % 3600 / 60), two(seconds % 60)),
    }
}

/// What every row of one list shares.
#[derive(Clone, Copy)]
struct QueueRows<'a, 'r> {
    env: &'a Env,
    words: &'a RenderQueueWords,
    /// How many rows the list shows.
    len: usize,
    list_key: Option<&'a Arc<str>>,
    style: RenderQueueStyle,
    /// The list's name, which a reorder's undo step is named by.
    label: &'a str,
    /// Where the rows' button actions go.
    events: &'r RefCell<Vec<RenderQueueEvent>>,
}

/// Builds the row of `item`, the `index`th shown, and reports its button actions to the list's events.
fn queue_row<'r>(rows: QueueRows<'_, 'r>, item: &RenderQueueItem, index: usize) -> ListRow<'r> {
    let QueueRows { env, words, len, list_key, style, label, events } = rows;
    let stacked = style == RenderQueueStyle::Jobs || env.get::<RenderQueueLook>() == RenderQueueLook::Stacked;
    let format = env.format();
    let status = match &item.status {
        RenderStatus::Ready => words.ready.as_str().to_owned(),
        RenderStatus::Encoding { progress, remaining } => {
            let percent = (f64::from(progress.clamp(0.0, 1.0)) * 100.0).round() as u64;
            let encoding = words.encoding.fill(&[("n", &format.integer(percent))]);
            // The time left is part of the status, which the row keeps in any width: "Encoding 25% · 15 s left". The
            // standard row shows it at its end instead.
            match remaining {
                Some(time) if stacked => format!("{encoding} \u{b7} {}", words.time_left.fill(&[("time", &format_eta(env, *time))])),
                _ => encoding,
            }
        }
        RenderStatus::Done => words.done.as_str().to_owned(),
        RenderStatus::Failed { error, .. } => words.failed.fill(&[("e", error)]),
        RenderStatus::Cancelled { .. } => words.cancelled.as_str().to_owned(),
        RenderStatus::Working { detail, .. } => detail.clone(),
    };
    let id = item.id;
    let row_key = list_key.map(|key| format!("{key}.item.{}", id.0));
    let button = |text: &Label, part: &str| {
        let button = Button::new(text.clone()).size(ControlSize::Sm);
        match &row_key {
            Some(key) => button.automation_key(format!("{key}.{part}")),
            None => button,
        }
    };
    let on_click = move |event: RenderQueueEvent| {
        move |shown: ButtonOutput| {
            if clicked(&shown) {
                events.borrow_mut().push(event);
            }
        }
    };
    let (name, detail) = if style == RenderQueueStyle::Jobs {
        (item.source.clone(), status)
    } else {
        (format!("{} \u{2192} {}", item.source, item.file), format!("{} \u{b7} {status}", item.preset))
    };
    // A job list reads a job by its bar, so its percentage and its Done are plain text.
    let tone = match item.status {
        RenderStatus::Encoding { .. } | RenderStatus::Working { .. } | RenderStatus::Done if style == RenderQueueStyle::Jobs => Tone::Neutral,
        RenderStatus::Encoding { .. } | RenderStatus::Working { .. } => Tone::Accent,
        RenderStatus::Done => Tone::Good,
        RenderStatus::Failed { .. } => Tone::Bad,
        // A job list marks a job that stopped short as it marks a failed one.
        RenderStatus::Cancelled { .. } if style == RenderQueueStyle::Jobs => Tone::Bad,
        _ => Tone::Neutral,
    };
    if !stacked {
        // The standard row: the name with its detail, the buttons at its end (Remove outermost, disabled while running,
        // and Cancel or Retry before it), and an encoding item's progress bar under it with its time left at the end.
        let mut row = ListRow::new(name)
            .detail(detail)
            .trailing_field(button(&words.remove, "remove").enabled(!item.status.is_running()), on_click(RenderQueueEvent::Remove(id)));
        row = match item.status {
            RenderStatus::Ready | RenderStatus::Encoding { .. } | RenderStatus::Working { .. } => {
                row.trailing_field(button(&words.cancel, "cancel"), on_click(RenderQueueEvent::Cancel(id)))
            }
            _ => row.trailing_field(button(&words.retry, "retry"), on_click(RenderQueueEvent::Retry(id))),
        };
        if let Some(key) = &row_key {
            row = row.automation_key(key.clone());
        }
        match &item.status {
            RenderStatus::Encoding { progress, remaining } => {
                row = row.progress(*progress);
                if let Some(time) = remaining {
                    row = row.optional(words.time_left.fill(&[("time", &format_eta(env, *time))]));
                }
            }
            RenderStatus::Working { progress, .. } => row = row.progress(progress.map_or_else(RowProgress::unknown, RowProgress::new)),
            _ => {}
        }
        return row;
    }
    // A job is a card: its name, its bar, then its status.
    let mut row = ListRow::new(name.clone()).detail(detail).detail_tone(tone);
    if style == RenderQueueStyle::Jobs {
        row = row.strong(true).progress_layout(ProgressLayout::Card);
    } else {
        // A queue item's name wraps inside the column, as its buttons stand on their own line under it.
        row = row.label_field(Text::new(name), |_| {});
        // In the stacked look each item is a card lifted off the column with a gap between, as FilmCraft's queue drew it.
        if stacked {
            row = row.progress_layout(ProgressLayout::Card);
        }
    }
    if let Some(key) = &row_key {
        row = row.automation_key(key.clone());
    }
    let running = matches!(item.status, RenderStatus::Ready | RenderStatus::Encoding { .. } | RenderStatus::Working { .. });
    if style == RenderQueueStyle::Queue {
        // The queue's buttons stand in a line under the item's name and status, so the name keeps the row's width:
        // Up, Down, then Cancel or Retry, then Remove.
        let reorder = |to| {
            RenderQueueEvent::Reorder(EditEvent::set(
                Mixed::Same(ReorderMove::new(id, vec![id], index, false)),
                ReorderMove::new(id, vec![id], to, false),
                Arc::from(label),
                None,
            ))
        };
        row = row.below(button(&words.up, "up").enabled(index > 0 && !item.status.is_running()), on_click(reorder(index.saturating_sub(1))));
        row = row.below(button(&words.down, "down").enabled(index + 1 < len), on_click(reorder(index + 1)));
        row = if running {
            row.below(button(&words.cancel, "cancel"), on_click(RenderQueueEvent::Cancel(id)))
        } else {
            row.below(button(&words.retry, "retry"), on_click(RenderQueueEvent::Retry(id)))
        };
        row = row.below(button(&words.remove, "remove").enabled(!item.status.is_running()), on_click(RenderQueueEvent::Remove(id)));
    } else if running {
        // A job ends its row with a cancel glyph named Cancel.
        let glyph = IconButton::new(IconId::new("close")).label(words.cancel.clone());
        let glyph = match env.get::<JobCancelGlyph>() {
            JobCancelGlyph::Large => glyph.glyphs(GlyphRole::ToolRail),
            _ => glyph,
        };
        let glyph = match &row_key {
            Some(key) => glyph.automation_key(format!("{key}.cancel")),
            None => glyph,
        };
        row = row.trailing_field(glyph, on_click(RenderQueueEvent::Cancel(id)));
    }
    match &item.status {
        RenderStatus::Encoding { progress, .. } => {
            // The status's time left counts down once a second: its digits keep one width.
            row = row.progress(*progress).detail_tabular();
        }
        RenderStatus::Working { progress, .. } => {
            row = row.progress(progress.map_or_else(RowProgress::unknown, RowProgress::new)).detail_tabular();
        }
        // A finished job keeps its bar, full.
        RenderStatus::Done if style == RenderQueueStyle::Jobs => row = row.progress(1.0),
        // A job that stopped short keeps its bar at the share it reached, in the failure tone.
        RenderStatus::Failed { reached: Some(reached), .. } | RenderStatus::Cancelled { reached: Some(reached) }
            if style == RenderQueueStyle::Jobs =>
        {
            row = row.progress(RowProgress::new(*reached).tone(Tone::Bad));
        }
        _ => {}
    }
    row
}

/// FilmCraft's export queue: a `List` of the items, each row "source \u{2192}
/// file" with the preset and status as its detail line and, while encoding, the time left. Row buttons: Cancel (Ready
/// or Encoding) or Retry (Failed or Cancelled), and Remove (not while encoding). Under the list: Start Queue (when
/// something is Ready and the queue is stopped), Stop (while running) and Clear Finished (when an item is Done,
/// Failed or Cancelled). The empty queue shows the empty text.
///
/// Keys are the list's: one Tab stop, arrows move, Shift and Cmd/Ctrl select, the reorder keys move the selected
/// rows, Delete and Backspace remove them (not the encoding rows).
#[derive(Pattern, Props)]
pub struct RenderQueueList<'a> {
    label: Label,
    items: &'a [RenderQueueItem],
    selection: Bind<'a, Selection<RenderItemId>>,
    /// Whether the queue is encoding: it enables Stop and disables Start.
    #[prop]
    running: bool,
    /// How the list shows its items.
    #[prop]
    style: RenderQueueStyle,
    /// The `Jobs` style's "Show finished jobs" checkbox binding.
    #[prop(into)]
    show_finished: Option<Bind<'a, bool>>,
    /// The prefix of the list's automation keys; none: nothing is keyed.
    /// The prefix of the list's automation keys.
    #[prop(into, name = "automation_key")]
    key: Option<Arc<str>>,
    /// The body the `Strip` style lays itself over as a toast at its end-bottom corner; none: it lays out in place.
    #[prop(into)]
    corner: Option<Rect>,
}

impl<'a> RenderQueueList<'a> {
    /// A list named `label` of `items` with the app's `selection`.
    pub fn new(label: impl Into<Label>, items: &'a [RenderQueueItem], selection: Bind<'a, Selection<RenderItemId>>) -> Self {
        RenderQueueList {
            label: label.into(),
            items,
            selection,
            running: false,
            style: RenderQueueStyle::Queue,
            show_finished: None,
            key: None,
            corner: None,
        }
    }

    /// Shows the list and reports what the user did.
    pub fn show(self, ui: &mut Ui) -> RenderQueueListOutput {
        let RenderQueueList { label, items, selection, running, style, show_finished, key, corner } = self;
        let _ = corner; // P3(browser-w3): br.F12
        let env = Env::of(ui);
        let words = env.words::<RenderQueueWords>();
        let stacked = env.get::<RenderQueueLook>() == RenderQueueLook::Stacked;
        let name = label.as_str().to_owned();
        let events: RefCell<Vec<RenderQueueEvent>> = RefCell::new(Vec::new());
        let ready = items.iter().any(|item| item.status == RenderStatus::Ready);
        let finished =
            items.iter().any(|item| matches!(item.status, RenderStatus::Done | RenderStatus::Failed { .. } | RenderStatus::Cancelled { .. }));
        let mut held = Held::new(selection);
        let mut held_finished = show_finished.map(Held::new);

        let body = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            let mut show_all = true;
            if style == RenderQueueStyle::Jobs
                && let Some(held_finished) = &mut held_finished
            {
                let before = held_finished.read(cx).unwrap_or(false);
                show_all = before;
                let mut checkbox = Checkbox::new(Bind::bound(&mut show_all)).label(words.show_finished.clone());
                if let Some(key) = &key {
                    checkbox = checkbox.automation_key(format!("{key}.showFinished"));
                }
                checkbox.show(ui);
                if show_all != before {
                    held_finished.write(cx, &before, show_all, &name);
                }
            }
            let visible: Vec<_> = items
                .iter()
                .filter(|item| {
                    style != RenderQueueStyle::Jobs
                        || show_all
                        || !matches!(item.status, RenderStatus::Done | RenderStatus::Failed { .. } | RenderStatus::Cancelled { .. })
                })
                .cloned()
                .collect();
            let before = held.read(cx).unwrap_or_default();
            let mut selected = before.clone();
            if visible.is_empty() {
                Text::new(if style == RenderQueueStyle::Jobs { words.no_jobs.clone() } else { words.empty.clone() }).shade(Shade::Muted).show(ui);
            } else {
                let source = Items { items: &visible };
                let mut list = List::<RenderItemId>::new(words.title.clone())
                    .select(SelectMode::Multi)
                    .deletable(style == RenderQueueStyle::Queue)
                    .selection(Bind::bound(&mut selected));
                if let Some(key) = &key {
                    list = list.automation_key(key.clone());
                }
                if style == RenderQueueStyle::Queue {
                    // The queue's items take the list's alternate rows, so each reads as its own block.
                    list = list.reorder(ReorderRule::new());
                    if stacked {
                        list = list.striped(true);
                    }
                }
                let out = list.show_items(ui, &source, &mut |item_key, _| {
                    let index = visible.iter().position(|item| item.id == *item_key).unwrap_or(0);
                    let item = &visible[index];
                    let rows =
                        QueueRows { env: &env, words: &words, len: visible.len(), list_key: key.as_ref(), style, label: &name, events: &events };
                    queue_row(rows, item, index)
                });
                let mut out_events = events.borrow_mut();
                for event in out.events {
                    match event {
                        CollectionEvent::Selection { change, .. } => out_events.push(RenderQueueEvent::Selection(change)),
                        CollectionEvent::Reorder(edit) => out_events.push(RenderQueueEvent::Reorder(edit)),
                        CollectionEvent::Delete(keys) => {
                            let removable = |key: &RenderItemId| items.iter().any(|item| item.id == *key && !item.status.is_running());
                            out_events.extend(keys.into_iter().filter(removable).map(RenderQueueEvent::Remove));
                        }
                        _ => {}
                    }
                }
            }
            if selected != before {
                held.write(cx, &before, selected, &name);
            }
        };

        fn keyed<'a>(button: Button<'a>, key: Option<&Arc<str>>, part: &str) -> Button<'a> {
            match key {
                Some(key) => button.automation_key(format!("{key}.{part}")),
                None => button,
            }
        }
        let footer = |ui: &mut Ui, _: &mut BodyCx<'_>| {
            Row::new().show(ui, |ui, _| {
                let mut out_events = events.borrow_mut();
                // Start Queue is the footer's primary button; in the stacked look the three are plain alike, as the
                // queue's commands are peers.
                let start = Button::new(words.start.clone()).enabled(!running && ready);
                let start = if stacked { start } else { start.variant(Variant::PRIMARY) };
                let start = keyed(start, key.as_ref(), "start").show(ui);
                if clicked(&start) {
                    out_events.push(RenderQueueEvent::Start);
                }
                if clicked(&keyed(Button::new(words.stop.clone()).enabled(running), key.as_ref(), "stop").show(ui)) {
                    out_events.push(RenderQueueEvent::Stop);
                }
                if clicked(&keyed(Button::new(words.clear_finished.clone()).enabled(finished), key.as_ref(), "clear").show(ui)) {
                    out_events.push(RenderQueueEvent::ClearFinished);
                }
            });
        };

        let stack = Stack::new().fill().label(label.clone());
        let shown = if style == RenderQueueStyle::Queue { stack.footer(footer).show(ui, body) } else { stack.show(ui, body) };
        RenderQueueListOutput { response: shown.output, events: events.into_inner() }
    }
}
