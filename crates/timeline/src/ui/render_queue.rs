//! The render (export) queue list.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemSource, Metrics, Mixed, Selection, SelectionChange, Sense};
use craft_host::target::Caps;
use craft_theme::{ControlSize, Variant, variant::Tone};
use craft_ui::buttons::{Button, ButtonOutput, IconButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, BindMut, BodyCx, CollectionEvent, Common, Component, Container, ContainerProps, Cx, Held, LeastWidth, Mount, NoValue, Outcome, Overlay,
    Pad, Pattern, Props, ReorderMove, ReorderRule, Role, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, TooltipSpec,
    clicked, toast,
};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{List, ListRow, ProgressLayout, RowProgress};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, GlyphRole, StyleCx, SurfaceKind};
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
        /// A job strip's title of a job that failed, over the reason.
        failed_title: template "renderQueue.failedTitle" = "{label} failed";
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
        at_top: "renderQueue.atTop" = "Already first.";
        at_bottom: "renderQueue.atBottom" = "Already last.";
        while_encoding: "renderQueue.whileEncoding" = "Not while it is running.";
        nothing_ready: "renderQueue.nothingReady" = "Nothing is waiting.";
        already_running: "renderQueue.alreadyRunning" = "The queue is already running.";
        not_running: "renderQueue.notRunning" = "The queue is not running.";
        stopping: "renderQueue.stopping" = "The queue is already stopping.";
        nothing_finished: "renderQueue.nothingFinished" = "Nothing has finished.";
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
    /// Whether the output can be shown in the file manager: the Reveal button of the `Strip`, and of an ended row of
    /// the queue.
    pub revealable: bool,
    /// What the app says of how the item ended, shown in place of the status's own words (`Queue` and `Jobs`).
    pub result: Option<String>,
    /// Something in what was made wants a look: a done item's status takes the warning tone.
    pub attention: bool,
    /// Why this ended item cannot run again as things are: its Retry is off and says it.
    pub retry_refused: Option<String>,
    /// The row's automation key, in place of `{list}.item.{id}`; its buttons are `<key>.cancel`, `<key>.reveal` and
    /// `<key>.dismiss`.
    pub key: Option<Arc<str>>,
}

impl RenderQueueItem {
    /// An item `id` that renders `source` to `file` with `preset`, in `status`.
    pub fn new(id: RenderItemId, source: impl Into<String>, file: impl Into<String>, preset: impl Into<String>, status: RenderStatus) -> Self {
        RenderQueueItem {
            id,
            source: source.into(),
            file: file.into(),
            preset: preset.into(),
            status,
            revealable: false,
            result: None,
            attention: false,
            retry_refused: None,
            key: None,
        }
    }

    /// Whether the output can be shown in the file manager.
    pub fn revealable(mut self, on: bool) -> Self {
        self.revealable = on;
        self
    }

    /// The same item, saying `result` of how it ended.
    pub fn with_result(mut self, result: impl Into<String>) -> Self {
        self.result = Some(result.into());
        self
    }

    /// The same item, marked as wanting a look when `attention` is set.
    pub fn needing_attention(mut self, attention: bool) -> Self {
        self.attention = attention;
        self
    }

    /// The same item, whose Retry is off and says `why` when there is a reason.
    pub fn refusing_retry(mut self, why: Option<String>) -> Self {
        self.retry_refused = why;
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
    /// Run an ended item again.
    Retry(RenderItemId),
    /// The row's Remove button, or Delete or Backspace on the selection (one event per item, in order).
    Remove(RenderItemId),
    /// A Reveal button: show the item's output in the file manager.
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

/// The "Encoding n%" status of an item `progress` (0 to 1) of the way done, in the user's digits.
fn encoding_text(env: &Env, words: &RenderQueueWords, progress: f32) -> String {
    let percent = (f64::from(progress.clamp(0.0, 1.0)) * 100.0).round() as u64;
    words.encoding.fill(&[("n", &env.format().integer(percent))])
}

/// Whether the strip shows `item`: a job the user cancelled leaves it, every other one stays until dismissed.
fn in_strip(item: &RenderQueueItem) -> bool {
    !matches!(item.status, RenderStatus::Cancelled { .. })
}

/// The strip's corner layer: it mounts the strip as a toast at the body's corner on the floating panel surface,
/// sized to its rows, and adds nothing to the access tree of its own.
#[derive(craft_ui::contract::Component)]
#[component(container, unregistered)]
struct StripLayer {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// Open while the strip has a row; the list shows the layer each pass, so it closes when the last row leaves.
    open: Bind<'static, bool>,
}

impl StripLayer {
    /// A layer at `toast::corner` of `body`, as the toasts stand, open when `open`.
    fn new(env: &Env, body: Rect, open: bool) -> Self {
        let overlay = Overlay::toast(body, toast::corner(env));
        let props = ContainerProps::new()
            .mount(Mount::Layer(overlay))
            .surface(SurfaceKind::Floating)
            .pad(Pad::Control)
            .sizing(Sizing::Content)
            .least_width(LeastWidth::Card);
        StripLayer { common: Common::new(), props, open: Bind::given(open) }
    }
}

/// The strip layer's style: the surface comes from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "it paints nothing; its surface and padding are its container's")]
struct StripLayerStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl Component for StripLayer {
    const ROLE: Role = Role::None;
    type Style = StripLayerStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: StripLayerStyleKey) -> StripLayerStyle {
        StripLayerStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for StripLayer {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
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
    /// Why nothing can be started now, when the app says so.
    blocked: Option<&'a str>,
}

/// Builds the row of `item`, the `index`th shown, and reports its button actions to the list's events.
fn queue_row<'r>(rows: QueueRows<'_, 'r>, item: &RenderQueueItem, index: usize) -> ListRow<'r> {
    // The item's own key stands in for the list's `{list}.item.{id}`, so a host keeps the automation ids it had.
    let row_key = item.key.as_deref().map(str::to_owned).or_else(|| rows.list_key.map(|key| format!("{key}.item.{}", item.id.0)));
    let key = row_key.as_deref();
    // The strip is its own branch, ahead of `stacked`: the stacked look is the queue's and must not reach it.
    let row = if rows.style == RenderQueueStyle::Strip {
        strip_row(rows, item, key)
    } else if rows.style == RenderQueueStyle::Jobs || rows.env.get::<RenderQueueLook>() == RenderQueueLook::Stacked {
        card_row(rows, item, index, key)
    } else {
        standard_row(rows, item, key)
    };
    match row_key {
        Some(key) => row.automation_key(key),
        None => row,
    }
}

/// A small button of a row showing `text`, keyed `{row key}.{part}` when the row has a key.
fn row_button<'b>(row_key: Option<&str>, text: &Label, part: &str) -> Button<'b> {
    let button = Button::new(text.clone()).size(ControlSize::Sm);
    match row_key {
        Some(key) => button.automation_key(format!("{key}.{part}")),
        None => button,
    }
}

/// Reports `event` to `events` when the button it is given to was clicked.
fn report_click(events: &RefCell<Vec<RenderQueueEvent>>, event: RenderQueueEvent) -> impl FnOnce(ButtonOutput) + '_ {
    move |shown: ButtonOutput| {
        if clicked(&shown) {
            events.borrow_mut().push(event);
        }
    }
}

/// `button`, off and saying `why` on hover and to a screen reader when there is a reason.
fn off_with<'b>(button: Button<'b>, why: Option<&str>) -> Button<'b> {
    match why {
        Some(why) => button.enabled(false).tooltip(TooltipSpec::new(why.to_owned()).disabled_text(why.to_owned())),
        None => button,
    }
}

/// Whether the job is over: done, failed or cancelled.
fn has_ended(status: &RenderStatus) -> bool {
    !matches!(status, RenderStatus::Ready | RenderStatus::Encoding { .. } | RenderStatus::Working { .. })
}

/// Whether the row of `item` offers to show its output: it has ended, made a file, and the host has a file system.
fn offers_reveal(env: &Env, item: &RenderQueueItem) -> bool {
    has_ended(&item.status) && item.revealable && env.view().shell().caps.contains(Caps::FILE_SYSTEM)
}

/// The text of a status: in the stacked look an encoding item's time left is part of it.
fn status_text(env: &Env, words: &RenderQueueWords, status: &RenderStatus, stacked: bool) -> String {
    match status {
        RenderStatus::Ready => words.ready.as_str().to_owned(),
        RenderStatus::Encoding { progress, remaining } => {
            let encoding = encoding_text(env, words, *progress);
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
    }
}

/// The row's name and detail line: a job's name over its status, a queue item's "source \u{2192} file" over its preset
/// and status.
fn name_and_detail(rows: QueueRows<'_, '_>, item: &RenderQueueItem, stacked: bool) -> (String, String) {
    let status = match &item.result {
        Some(result) if has_ended(&item.status) => result.clone(),
        _ => status_text(rows.env, rows.words, &item.status, stacked),
    };
    if rows.style == RenderQueueStyle::Jobs {
        (item.source.clone(), status)
    } else if stacked {
        // In the narrow column the state is read first: what is cut off is the end of the preset's name.
        (format!("{} \u{2192} {}", item.source, item.file), format!("{status} \u{b7} {}", item.preset))
    } else {
        (format!("{} \u{2192} {}", item.source, item.file), format!("{} \u{b7} {status}", item.preset))
    }
}

/// The strip's row of `item`: a running job's name and state over its bar, or a result over its buttons.
fn strip_row<'r>(rows: QueueRows<'_, 'r>, item: &RenderQueueItem, row_key: Option<&str>) -> ListRow<'r> {
    let QueueRows { env, words, events, .. } = rows;
    let id = item.id;
    let button = |text: &Label, part: &str| row_button(row_key, text, part);
    let on_click = |event| report_click(events, event);
    let row = ListRow::new(item.source.clone());
    match &item.status {
        // A running job on two lines: its name with its state after it, then its bar with Cancel at the bar's end.
        RenderStatus::Ready | RenderStatus::Encoding { .. } | RenderStatus::Working { .. } => {
            let (state, progress) = match &item.status {
                RenderStatus::Encoding { progress, .. } => (encoding_text(env, words, *progress), RowProgress::new(*progress)),
                RenderStatus::Working { detail, progress } => (detail.clone(), progress.map_or_else(RowProgress::unknown, RowProgress::new)),
                _ => (words.ready.as_str().to_owned(), RowProgress::new(0.0)),
            };
            row.detail(state)
                .detail_after()
                .progress(progress)
                .progress_field(button(&words.cancel, "cancel"), on_click(RenderQueueEvent::Cancel(id)))
        }
        // A result: Done with the host's detail (the folder, or a warning), Show in file manager where the host has
        // one and the app can open this output, then Dismiss.
        RenderStatus::Done => {
            let detail = if item.file.is_empty() { words.done.as_str().to_owned() } else { format!("{} \u{b7} {}", words.done.as_str(), item.file) };
            let mut row = row.detail(detail);
            if item.revealable && env.view().shell().caps.contains(Caps::FILE_SYSTEM) {
                row = row.below(button(&words.reveal, "reveal"), on_click(RenderQueueEvent::Reveal(id)));
            }
            row.below(button(&words.dismiss, "dismiss"), on_click(RenderQueueEvent::Remove(id)))
        }
        // A job that failed names itself failed in the failure tone over the reason, then Dismiss.
        RenderStatus::Failed { error, .. } => ListRow::new(words.failed_title.fill(&[("label", &item.source)]))
            .label_tone(Tone::Bad)
            .detail(error.clone())
            .below(button(&words.dismiss, "dismiss"), on_click(RenderQueueEvent::Remove(id))),
        // `show` leaves a cancelled job out of the strip.
        RenderStatus::Cancelled { .. } => row
            .detail(words.cancelled.as_str().to_owned())
            .detail_tone(Tone::Bad)
            .below(button(&words.dismiss, "dismiss"), on_click(RenderQueueEvent::Remove(id))),
    }
}

/// The standard row: the name with its detail, the buttons at its end (Remove outermost, disabled while running, and
/// Cancel or Retry before it), and an encoding item's progress bar under it with its time left at the end.
fn standard_row<'r>(rows: QueueRows<'_, 'r>, item: &RenderQueueItem, row_key: Option<&str>) -> ListRow<'r> {
    let QueueRows { env, words, events, .. } = rows;
    let id = item.id;
    let (name, detail) = name_and_detail(rows, item, false);
    let why_no_move = item.status.is_running().then_some(words.while_encoding.as_str());
    let mut row = ListRow::new(name)
        .detail(detail)
        .trailing_field(off_with(row_button(row_key, &words.remove, "remove"), why_no_move), report_click(events, RenderQueueEvent::Remove(id)));
    if offers_reveal(env, item) {
        row = row.trailing_field(row_button(row_key, &words.reveal, "reveal"), report_click(events, RenderQueueEvent::Reveal(id)));
    }
    if item.attention && matches!(item.status, RenderStatus::Done) {
        row = row.detail_tone(Tone::Warn);
    }
    let row = match item.status {
        RenderStatus::Ready | RenderStatus::Encoding { .. } | RenderStatus::Working { .. } => {
            row.trailing_field(row_button(row_key, &words.cancel, "cancel"), report_click(events, RenderQueueEvent::Cancel(id)))
        }
        _ => row.trailing_field(
            off_with(row_button(row_key, &words.retry, "retry"), item.retry_refused.as_deref().or(rows.blocked)),
            report_click(events, RenderQueueEvent::Retry(id)),
        ),
    };
    match &item.status {
        RenderStatus::Encoding { progress, remaining: Some(time) } => {
            row.progress(*progress).optional(words.time_left.fill(&[("time", &format_eta(env, *time))]))
        }
        RenderStatus::Encoding { progress, remaining: None } => row.progress(*progress),
        RenderStatus::Working { progress, .. } => row.progress(progress.map_or_else(RowProgress::unknown, RowProgress::new)),
        _ => row,
    }
}

/// The tone of a card's status line. A job list reads a job by its bar, so its percentage and its Done are plain
/// text.
fn card_tone(style: RenderQueueStyle, item: &RenderQueueItem) -> Tone {
    match &item.status {
        RenderStatus::Done if item.attention => Tone::Warn,
        RenderStatus::Encoding { .. } | RenderStatus::Working { .. } | RenderStatus::Done if style == RenderQueueStyle::Jobs => Tone::Neutral,
        RenderStatus::Encoding { .. } | RenderStatus::Working { .. } => Tone::Accent,
        RenderStatus::Done => Tone::Good,
        RenderStatus::Failed { .. } => Tone::Bad,
        // A job list marks a job that stopped short as it marks a failed one.
        RenderStatus::Cancelled { .. } if style == RenderQueueStyle::Jobs => Tone::Bad,
        _ => Tone::Neutral,
    }
}

/// A card: a job's or a stacked queue item's name, its bar, then its status, with the queue's buttons under it or a
/// running job's cancel glyph at its end.
fn card_row<'r>(rows: QueueRows<'_, 'r>, item: &RenderQueueItem, index: usize, row_key: Option<&str>) -> ListRow<'r> {
    let style = rows.style;
    let (name, detail) = name_and_detail(rows, item, true);
    let row = ListRow::new(name.clone()).detail_tone(card_tone(style, item));
    // A stacked queue's failure wraps to a second line, so its reason is not cut off.
    let row = if style == RenderQueueStyle::Queue && matches!(item.status, RenderStatus::Failed { .. }) {
        row.lines(detail).line_limit(2)
    } else {
        row.detail(detail)
    };
    let row = if style == RenderQueueStyle::Jobs {
        row.strong(true).progress_layout(ProgressLayout::Card)
    } else {
        // A queue item's name wraps inside the column, as its buttons stand on their own line under it. Each item is a
        // card lifted off the column with a gap between, as FilmCraft's queue drew it.
        row.label_field(Text::new(name), |_| {}).progress_layout(ProgressLayout::Card)
    };
    let running = matches!(item.status, RenderStatus::Ready | RenderStatus::Encoding { .. } | RenderStatus::Working { .. });
    let row = if style == RenderQueueStyle::Queue {
        queue_buttons(rows, item, index, row_key, row)
    } else if running {
        job_cancel(rows, item, row_key, row)
    } else {
        row
    };
    card_progress(style, &item.status, row)
}

/// The queue's buttons in a line under the item's name and status, so the name keeps the row's width: Up, Down, then
/// Cancel or Retry, then Remove.
fn queue_buttons<'r>(rows: QueueRows<'_, 'r>, item: &RenderQueueItem, index: usize, row_key: Option<&str>, row: ListRow<'r>) -> ListRow<'r> {
    let QueueRows { env, words, len, label, events, blocked, .. } = rows;
    let id = item.id;
    let button = |text: &Label, part: &str| row_button(row_key, text, part);
    let on_click = |event| report_click(events, event);
    let running = matches!(item.status, RenderStatus::Ready | RenderStatus::Encoding { .. } | RenderStatus::Working { .. });
    let reorder = |to| {
        RenderQueueEvent::Reorder(EditEvent::set(
            Mixed::Same(ReorderMove::new(id, vec![id], index, false)),
            ReorderMove::new(id, vec![id], to, false),
            Arc::from(label),
            None,
        ))
    };
    let why_no_move = item.status.is_running().then_some(words.while_encoding.as_str());
    // A row with a file has its button in place of Up and Down: all of them would not fit the narrow column, and the
    // order of an export that is made no longer matters (a drag and the reorder keys still move it).
    let row = if offers_reveal(env, item) {
        row.below(button(&words.reveal, "reveal"), on_click(RenderQueueEvent::Reveal(id)))
    } else {
        let up = why_no_move.or_else(|| (index == 0).then_some(words.at_top.as_str()));
        let down = why_no_move.or_else(|| (index + 1 >= len).then_some(words.at_bottom.as_str()));
        let row = row.below(off_with(button(&words.up, "up"), up), on_click(reorder(index.saturating_sub(1))));
        row.below(off_with(button(&words.down, "down"), down), on_click(reorder(index + 1)))
    };
    let row = if running {
        row.below(button(&words.cancel, "cancel"), on_click(RenderQueueEvent::Cancel(id)))
    } else {
        let why = item.retry_refused.as_deref().or(blocked);
        row.below(off_with(button(&words.retry, "retry"), why), on_click(RenderQueueEvent::Retry(id)))
    };
    row.below(off_with(button(&words.remove, "remove"), why_no_move), on_click(RenderQueueEvent::Remove(id)))
}

/// A running job's row ends with a cancel glyph named Cancel.
fn job_cancel<'r>(rows: QueueRows<'_, 'r>, item: &RenderQueueItem, row_key: Option<&str>, row: ListRow<'r>) -> ListRow<'r> {
    let glyph = IconButton::new(IconId::new("close")).label(rows.words.cancel.clone());
    let glyph = match rows.env.get::<JobCancelGlyph>() {
        JobCancelGlyph::Large => glyph.glyphs(GlyphRole::ToolRail),
        _ => glyph,
    };
    let glyph = match row_key {
        Some(key) => glyph.automation_key(format!("{key}.cancel")),
        None => glyph,
    };
    row.trailing_field(glyph, report_click(rows.events, RenderQueueEvent::Cancel(item.id)))
}

/// A card's bar: a running item's progress, a finished job's full bar, a job that stopped short at the share it
/// reached.
fn card_progress<'r>(style: RenderQueueStyle, status: &RenderStatus, row: ListRow<'r>) -> ListRow<'r> {
    match status {
        // The status's time left counts down once a second: its digits keep one width.
        RenderStatus::Encoding { progress, .. } => row.progress(*progress).detail_tabular(),
        RenderStatus::Working { progress, .. } => row.progress(progress.map_or_else(RowProgress::unknown, RowProgress::new)).detail_tabular(),
        // A finished job keeps its bar, full.
        RenderStatus::Done if style == RenderQueueStyle::Jobs => row.progress(1.0),
        // A job that stopped short keeps its bar at the share it reached, in the failure tone.
        RenderStatus::Failed { reached: Some(reached), .. } | RenderStatus::Cancelled { reached: Some(reached) }
            if style == RenderQueueStyle::Jobs =>
        {
            row.progress(RowProgress::new(*reached).tone(Tone::Bad))
        }
        _ => row,
    }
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
    /// Why nothing can be started now: Start Queue and Retry are off and say it.
    #[prop(into)]
    blocked: Option<String>,
    /// The queue was told to stop and the export it was writing is still finishing: Stop is off and says that rather
    /// than that nothing runs.
    #[prop]
    stopping: bool,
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
            blocked: None,
            stopping: false,
            style: RenderQueueStyle::Queue,
            show_finished: None,
            key: None,
            corner: None,
        }
    }

    /// Shows the list and reports what the user did.
    pub fn show(self, ui: &mut Ui) -> RenderQueueListOutput {
        let RenderQueueList { label, items, selection, running, blocked, stopping, style, show_finished, key, corner } = self;
        let strip = style == RenderQueueStyle::Strip;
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

        let mut body = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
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
                .filter(|item| match style {
                    RenderQueueStyle::Strip => in_strip(item),
                    RenderQueueStyle::Jobs => {
                        show_all || !matches!(item.status, RenderStatus::Done | RenderStatus::Failed { .. } | RenderStatus::Cancelled { .. })
                    }
                    RenderQueueStyle::Queue => true,
                })
                .cloned()
                .collect();
            // The strip selects nothing, so it leaves the host's selection unread.
            let before = if strip { Selection::default() } else { held.read(cx).unwrap_or_default() };
            let mut selected = before.clone();
            if visible.is_empty() {
                // An empty strip paints nothing; the other styles say why the list is empty.
                if !strip {
                    Text::new(if style == RenderQueueStyle::Jobs { words.no_jobs.clone() } else { words.empty.clone() }).shade(Shade::Muted).show(ui);
                }
            } else {
                let source = Items { items: &visible };
                let mut list = List::<RenderItemId>::new(words.title.clone()).deletable(style == RenderQueueStyle::Queue);
                list = if strip { list.select(SelectMode::None) } else { list.select(SelectMode::Multi).selection(Bind::bound(&mut selected)) };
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
                    let rows = QueueRows {
                        env: &env,
                        words: &words,
                        len: visible.len(),
                        list_key: key.as_ref(),
                        style,
                        label: &name,
                        events: &events,
                        blocked: blocked.as_deref(),
                    };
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
            // A narrow queue puts the buttons on further lines.
            Row::new().wrap(true).show(ui, |ui, _| {
                let mut out_events = events.borrow_mut();
                // Start Queue is the footer's primary button; in the stacked look the three are plain alike, as the
                // queue's commands are peers.
                let start_why = blocked
                    .as_deref()
                    .or_else(|| running.then_some(words.already_running.as_str()))
                    .or_else(|| (!ready).then_some(words.nothing_ready.as_str()));
                let start = off_with(Button::new(words.start.clone()), start_why);
                let start = if stacked { start } else { start.variant(Variant::PRIMARY) };
                let start = keyed(start, key.as_ref(), "start").show(ui);
                if clicked(&start) {
                    out_events.push(RenderQueueEvent::Start);
                }
                let why_not = if stopping { &words.stopping } else { &words.not_running };
                let stop = off_with(Button::new(words.stop.clone()), (!running || stopping).then_some(why_not.as_str()));
                if clicked(&keyed(stop, key.as_ref(), "stop").show(ui)) {
                    out_events.push(RenderQueueEvent::Stop);
                }
                let clear = off_with(Button::new(words.clear_finished.clone()), (!finished).then_some(words.nothing_finished.as_str()));
                if clicked(&keyed(clear, key.as_ref(), "clear").show(ui)) {
                    out_events.push(RenderQueueEvent::ClearFinished);
                }
            });
        };

        let response = match corner {
            // Over a body the strip is a toast-cornered layer sized from its rows, at least a toast card wide, and its
            // rows take its width.
            Some(body_rect) if strip => {
                let layer = StripLayer::new(&env, body_rect, items.iter().any(in_strip))
                    .show(ui, |ui, _| Stack::new().fill().label(label.clone()).show(ui, &mut body).output);
                layer.inner.unwrap_or(layer.output)
            }
            _ => {
                let stack = Stack::new().fill().label(label.clone());
                let shown = if style == RenderQueueStyle::Queue { stack.footer(footer).show(ui, body) } else { stack.show(ui, body) };
                shown.output
            }
        };
        RenderQueueListOutput { response, events: events.into_inner() }
    }
}
