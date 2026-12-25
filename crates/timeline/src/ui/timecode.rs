//! The timecode field, its codec and the Timecode panel.

pub(crate) mod readout;
#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::nav::{LARGE_STEPS, ValueAxes, ValueSteps, WheelRule, wheel_notches};
use craft_behavior::{Caret, Codec, IconId, NavMove, NotAValue, PartKey, Proposal, Sense, ValueDrag};
use craft_theme::ControlSize;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, Held, Input, MeasureCx, NoValue, Outcome, PartsCx, Pointer as _,
    Props, Role, Scroll, Scrub, Show as _, ShowContainer as _, clicked,
};
use craft_ui::display::Divider;
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::{Span, TextKey, TextOptions, TextRun};
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{GlyphRole, Ink, StyleCx, TypeRole};
use craft_ui::text::{FieldLook, FieldStyle};
use egui::{Rect, Response, Ui, Vec2};
use std::borrow::Cow;
use std::ops::Deref;
use std::sync::Arc;

use crate::time::Tick;
use crate::timecode::{TimeDisplay, TimeFormat, TimecodeError, format_time, parse_time};
use readout::TimecodeReadout;
pub use readout::{TimecodeScale, toolbar_clock};

/// How the timecode fields and the Timecode panel read, app-wide. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TimecodeLook {
    /// A field keeps the focus after Enter commits; the large field is the timecode face in the accent ink; a panel
    /// row's caption names the kind first ("Current Time \u{b7} Program").
    #[default]
    Standard,
    /// FilmCraft's: Enter commits and gives up the focus, as Escape does; the large field is the large body type with
    /// tabular figures; a panel row's caption names the monitor first ("Program \u{b7} Current Time"); a panel too
    /// short for its rows shows the rows that fit and hides the rest, with no scroll bar, as production's did; the
    /// panel's "+" is a tool glyph (`size.icon.md`), not a small control's.
    Video,
}

/// Frames the Up and Down keys step a field.
const STEP_FRAMES: i64 = 1;
/// The widest time a display writes, for the field's width: 99:59:59 in seconds.
const WIDEST_SECONDS: f64 = 359_999.0;
/// The part key of the field's one text part.
const TEXT: PartKey = PartKey::new("text");

craft_ui::words! {
    /// The words of the timecode field and the Timecode panel, English by default.
    #[non_exhaustive]
    pub struct TimecodeWords {
        timecode: "timeDisplay.timecode" = "Timecode";
        frames: "timeDisplay.frames" = "Frames";
        feet_16: "timeDisplay.feet16" = "Feet + Frames 16mm";
        feet_35: "timeDisplay.feet35" = "Feet + Frames 35mm";
        audio_samples: "timeDisplay.audioSamples" = "Audio Samples";
        seconds: "timeDisplay.seconds" = "Seconds";
        empty: "timecodeField.empty" = "Enter a time.";
        not_a_time: template "timecodeField.notATime" = "\u{201c}{input}\u{201d} is not a time.";
        current_time: "timecodePanel.currentTime" = "Current Time";
        media_time: "timecodePanel.mediaTime" = "Media Time";
        duration: "timecodePanel.duration" = "Duration";
        in_out_duration: "timecodePanel.inOutDuration" = "In/Out Duration";
        remaining: "timecodePanel.remaining" = "Remaining";
        program: "timecodePanel.program" = "Program";
        source: "timecodePanel.source" = "Source";
        active: "timecodePanel.active" = "Active Monitor";
        add_row: "timecodePanel.addRow" = "Add a timecode row";
        remove_row: "timecodePanel.removeRow" = "Remove Row";
        sequence_display: "timecodePanel.sequenceDisplay" = "Sequence Display";
        menu: "timecodePanel.menu" = "Row options";
        caption: template "timecodePanel.caption" = "{kind} \u{b7} {source}";
        /// The caption under `TimecodeLook::Video`: the monitor first.
        caption_source_first: template "timecodePanel.captionSourceFirst" = "{source} \u{b7} {kind}";
        caption_subject: template "timecodePanel.captionSubject" = "{kind} \u{b7} {source} \u{b7} {subject}";
        /// The caption with a subject under `TimecodeLook::Video`: the monitor first.
        caption_subject_source_first: template "timecodePanel.captionSubjectSourceFirst" = "{source} \u{b7} {kind} \u{b7} {subject}";
        /// An Active row that resolved to no monitor (nothing to read): the kind and what is missing.
        caption_unresolved: template "timecodePanel.captionUnresolved" = "{kind} \u{b7} {subject}";
        spoken: template "timecodePanel.spoken" = "{caption}: {value}";
    }
}

impl TimecodeWords {
    /// The name of `display`.
    pub fn display_name(&self, display: TimeDisplay) -> &str {
        match display {
            TimeDisplay::Timecode => self.timecode.as_str(),
            TimeDisplay::Frames => self.frames.as_str(),
            TimeDisplay::Feet16 => self.feet_16.as_str(),
            TimeDisplay::Feet35 => self.feet_35.as_str(),
            TimeDisplay::AudioSamples => self.audio_samples.as_str(),
            TimeDisplay::Seconds => self.seconds.as_str(),
        }
    }

    /// The notice for typed text that is not a time.
    pub fn message(&self, error: &TimecodeError) -> String {
        match error {
            TimecodeError::Empty => self.empty.as_str().to_owned(),
            TimecodeError::NotATime(input) => self.not_a_time.fill(&[("input", input)]),
        }
    }

    fn kind_name(&self, kind: TimecodeRowKind) -> &str {
        match kind {
            TimecodeRowKind::CurrentTime => self.current_time.as_str(),
            TimecodeRowKind::MediaTime => self.media_time.as_str(),
            TimecodeRowKind::Duration => self.duration.as_str(),
            TimecodeRowKind::InOutDuration => self.in_out_duration.as_str(),
            TimecodeRowKind::Remaining => self.remaining.as_str(),
        }
    }

    fn source_name(&self, source: TimecodeSource) -> &str {
        match source {
            TimecodeSource::Active => self.active.as_str(),
            TimecodeSource::Program => self.program.as_str(),
            TimecodeSource::Source => self.source.as_str(),
        }
    }
}

/// Writes a time in a display and reads typed text back with [`parse_time`], never before `min`. Text equal to the
/// shown text stands for the time itself, not the first tick of its frame.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TimecodeCodec {
    format: TimeFormat,
    min: Tick,
    max: Option<Tick>,
}

impl TimecodeCodec {
    /// A codec for times shown in `format`, from zero on.
    pub fn new(format: TimeFormat) -> Self {
        TimecodeCodec { format, min: Tick::ZERO, max: None }
    }

    /// The earliest time the codec reads, such as the sequence start.
    #[must_use]
    pub fn min(mut self, min: Tick) -> Self {
        self.min = min;
        self
    }

    /// The latest time the codec reads.
    #[must_use]
    pub fn max(mut self, max: Tick) -> Self {
        self.max = Some(max);
        self
    }

    fn clamp(&self, time: Tick) -> Tick {
        let time = time.max(self.min);
        self.max.map_or(time, |max| time.min(max))
    }
}

impl Codec for TimecodeCodec {
    type Value = Tick;

    fn format(&self, v: &Tick) -> String {
        format_time(*v, &self.format)
    }

    fn parse(&self, text: &str, start: &Tick) -> Result<Tick, NotAValue> {
        if text == self.format(start) {
            return Ok(self.clamp(*start));
        }
        parse_time(text, &self.format, *start).map(|time| self.clamp(time)).map_err(|_| NotAValue)
    }

    fn caret_on_focus(&self, _text: &str) -> Caret {
        Caret::All
    }

    fn sample(&self, current: &Tick) -> Cow<'_, str> {
        let widest = self.format(&Tick::from_seconds_f64(WIDEST_SECONDS));
        let shown = self.format(current);
        Cow::Owned(if shown.chars().count() > widest.chars().count() { shown } else { widest })
    }
}

/// What a [`TimecodeField`] did this pass.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edit event"]
pub struct TimecodeFieldOutput {
    /// The edit: a changed time as an edit event.
    pub edit: EditResponse<Tick>,
    /// Typed text that is not a time, from Enter, in every pass the text stays marked invalid; word it with [`TimecodeWords::message`].
    /// Nothing is committed: the text stays in the field, marked invalid, until it is fixed or Esc restores the time.
    pub error: Option<TimecodeError>,
}

impl Deref for TimecodeFieldOutput {
    type Target = EditResponse<Tick>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

impl Outcome for TimecodeFieldOutput {
    type Value = Tick;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

/// A time as text: Premiere's timecode field, as wide as the widest time its display writes.
///
/// - Click (or Tab) to type: the text is selected, and Left or Right on it start from its last digit; Enter or a click
///   away commits through [`parse_time`] relative to the current value; Esc cancels, ending the edit and giving up the
///   focus, as Enter does too under `TimecodeLook::Video`. A time that does not parse commits nothing and keeps its
///   text: Enter keeps the focus too, and a click away leaves the text marked as no time. Either is reported on
///   [`TimecodeFieldOutput::error`] until the text is a time or Esc puts the value back.
/// - A drag on the field while it is not in edit, or on its side label, scrubs one frame per point, Shift ten, as a
///   gesture of `EditEvent<Tick>`s; a click without a drag edits, and in edit a drag selects text.
/// - Never before `min` (the sequence start). One Tab stop; Up and Down step one frame, Shift ten.
/// - AccessKit: a spin button whose text is the formatted time.
#[derive(Component, Props)]
pub struct TimecodeField<'a> {
    #[common]
    common: Common,
    value: Bind<'a, Tick>,
    format: TimeFormat,
    /// The earliest time the field accepts, such as the sequence start; zero by default.
    #[prop]
    min: Tick,
    /// The latest time the field accepts; none by default.
    #[prop]
    max: Option<Tick>,
    /// How the field shows itself at rest.
    #[style_key]
    #[prop]
    look: FieldLook,
    /// The large readout ([`large`](Self::large)).
    large: bool,
    /// The wheel over the field steps the time a frame a notch, a turn toward the user forward, as a video editor's
    /// timecode does. Off by default. Like any value field, it takes the wheel only once focused or armed, unless the
    /// host shows it in a `WheelScope::Free` scope.
    #[prop]
    wheel_steps: bool,
    options: TextOptions,
}

impl<'a> TimecodeField<'a> {
    /// A field named `label` that shows and edits `value` in `format`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, Tick>, format: TimeFormat) -> Self {
        let mut options = TextOptions::new();
        options.mono = true;
        options.select_on_focus = true;
        options.submits = true;
        options.keeps_rejected = true;
        options.steps_value = true;
        options.arrows_from_end = true;
        TimecodeField {
            common: Common::new(),
            value,
            format,
            min: Tick::ZERO,
            max: None,
            look: FieldLook::default(),
            large: false,
            wheel_steps: false,
            options,
        }
        .label(label)
    }

    /// The large readout: the timecode face in the accent ink (the large body type with tabular figures under
    /// `TimecodeLook::Video`). Either keeps every digit one width, so the field's widest time is its widest text and
    /// the readout holds still while the time runs.
    #[must_use]
    pub fn large(mut self) -> Self {
        self.options.ink = Some(Ink::Accent);
        self.large = true;
        self
    }

    /// The field's text options in the app's `look`.
    fn options_in(&self, look: TimecodeLook) -> TextOptions {
        let mut options = TextOptions { inline: self.look == FieldLook::Inline, ..self.options.clone() };
        if look == TimecodeLook::Video {
            options.enter_leaves = true;
            if self.large {
                options.role = TypeRole::BodyLarge;
                options.mono = false;
                options.tabular = true;
            }
        }
        options
    }

    fn codec(&self) -> TimecodeCodec {
        let codec = TimecodeCodec::new(self.format).min(self.min);
        self.max.map_or(codec.clone(), |max| codec.max(max))
    }

    /// The time `frames` frames from `from`, never before `min`.
    fn stepped(&self, from: Tick, frames: i64) -> Tick {
        let rate = self.format.rate;
        self.codec().clamp(rate.tick_of(rate.frame_at(from).saturating_add(frames)))
    }
}

impl Component for TimecodeField<'_> {
    const ROLE: Role = Role::SPIN_BUTTON;
    const INPUT: Input = Input::Text;
    const KEYS: KeyUse = KeyUse::of(Input::Text).with_moves();
    const OVERLAYS: bool = false;
    type Style = FieldStyle;
    type Output = TimecodeFieldOutput;

    /// A field as wide as its widest time, as its `measure` gives it.
    fn style(cx: &StyleCx<'_>, key: TimecodeFieldStyleKey) -> FieldStyle {
        FieldStyle::at(cx).sized_by_content().look(cx, key.look)
    }

    /// A drag on the body scrubs a field that is not in edit.
    fn sense(&self) -> Sense {
        let sense = Sense::CLICK | Sense::DRAG | Sense::FOCUS | Sense::TAKE_FOCUS;
        if self.wheel_steps { sense | Sense::WHEEL_Y } else { sense }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let codec = self.codec();
        let sample = codec.sample(cx.value().unwrap_or(&Tick::ZERO));
        let options = self.options_in(cx.env.get::<TimecodeLook>());
        let span = Span::new(sample.as_ref());
        let span = if options.tabular { span.tabular() } else { span };
        let role = if options.mono { TypeRole::Mono } else { options.role };
        cx.field_text(&TextRun::spans(vec![span]).role(role))
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let codec = self.codec();
        let rect = cx.content_rect;
        if let Some(value) = cx.value() {
            let options = self.options_in(cx.env.get::<TimecodeLook>());
            cx.text(TextKey::new(TEXT), rect, &codec, value, &options);
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, Tick>> {
        Some(self.value.reborrow())
    }

    /// A drag on the field while it is not in edit, or on its side label, moves the time a frame per point.
    fn scrub(&self) -> Option<Scrub<Tick>> {
        let (rate, min) = (self.format.rate, self.min);
        let codec = self.codec();
        let frames = rate.frame_at(min) as f64..=rate.frame_at(self.max.unwrap_or(Tick::MAX)) as f64;
        let drag = ValueDrag::relative(1.0, frames).hold_pointer(true).coarse(LARGE_STEPS);
        let scrub =
            Scrub::new(drag, move |time: &Tick| rate.frame_at(*time) as f64, move |frames: f64| codec.clamp(rate.tick_of(frames.round() as i64)));
        Some(scrub.on_field().by_label())
    }

    /// Up and Down step the time by a frame, with Shift by ten; with `wheel_steps`, each wheel notch by a frame.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // A time being typed is not stepped: a notch would drop the typed text. The notch is still taken, or it would
        // step the time once the typing ends.
        let typing = cx.text(&TextKey::<Tick>::new(TEXT)).is_some_and(|text| text.draft.is_some());
        if self.wheel_steps
            && let Some(wheel) = cx.take_value_wheel()
            && !typing
        {
            let steps = ValueSteps::new(0.0, f64::MIN, f64::MAX, 1.0, LARGE_STEPS);
            if let Some(turn) = wheel_notches(&steps, ValueAxes::Vertical, &wheel, false, WheelRule::Scaled) {
                // Scroll up is a turn away from the user, which steps back.
                let frames = -i64::from(turn.direction) * turn.count as i64;
                let from = cx.value().copied().unwrap_or(Tick::ZERO);
                cx.set(self.stepped(from, frames));
            }
        }
        while let Some((mv, mods)) = cx.intents().take_move() {
            let frames = STEP_FRAMES * if mods.extend { LARGE_STEPS as i64 } else { 1 };
            let from = cx.value().copied().unwrap_or(Tick::ZERO);
            match mv {
                NavMove::Up => cx.set(self.stepped(from, frames)),
                NavMove::Down => cx.set(self.stepped(from, -frames)),
                _ => {}
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TimecodeFieldOutput {
        let edit = cx.edit_response();
        let draft = cx.text(&TextKey::<Tick>::new(TEXT)).and_then(|text| text.draft.as_deref());
        // The edit decides what is not a time (a rejected Enter keeps the draft and marks it unparsed); the parse here
        // only words the reason.
        let error = match draft {
            Some(draft) if edit.unparsed => parse_time(draft, &self.format, cx.value().copied().unwrap_or(Tick::ZERO)).err(),
            _ => None,
        };
        TimecodeFieldOutput { edit, error }
    }
}

/// What a Timecode panel row shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TimecodeRowKind {
    /// The playhead time.
    #[default]
    CurrentTime,
    /// The source timecode of the clip under the playhead.
    MediaTime,
    /// The length of the content.
    Duration,
    /// The length between the In and Out marks.
    InOutDuration,
    /// The time left after the playhead.
    Remaining,
}

/// Which monitor a row reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TimecodeSource {
    /// The Source monitor when it has the focus and an item, else the Program.
    #[default]
    Active,
    /// The Program monitor.
    Program,
    /// The Source monitor.
    Source,
}

/// One row of the Timecode panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TimecodeRow {
    /// What the row shows.
    pub kind: TimecodeRowKind,
    /// Which monitor the row reads.
    pub source: TimecodeSource,
    /// `None`: the sequence's own display.
    pub display: Option<TimeDisplay>,
}

impl TimecodeRow {
    /// A row of `kind` on the Active monitor in the sequence's display.
    pub fn new(kind: TimecodeRowKind) -> Self {
        TimecodeRow { kind, ..TimecodeRow::default() }
    }

    /// The monitor the row reads.
    #[must_use]
    pub fn source(mut self, source: TimecodeSource) -> Self {
        self.source = source;
        self
    }

    /// The display the row shows; `None` follows the sequence.
    #[must_use]
    pub fn display(mut self, display: Option<TimeDisplay>) -> Self {
        self.display = display;
        self
    }
}

/// The Timecode panel's rows, saved by the app with its panel state.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TimecodePanelSettings {
    /// The rows, the first one emphasised.
    pub rows: Vec<TimecodeRow>,
    /// Whether each row shows its caption under the value; off shows the value only.
    pub captions: bool,
}

impl Default for TimecodePanelSettings {
    fn default() -> Self {
        TimecodePanelSettings { rows: Vec::new(), captions: true }
    }
}

impl TimecodePanelSettings {
    /// Settings with `rows`.
    pub fn new(rows: Vec<TimecodeRow>) -> Self {
        TimecodePanelSettings { rows, captions: true }
    }
}

/// What a row of the Timecode panel shows: its value, and what it reads beside the caption.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TimecodeShown {
    /// The row's value.
    pub value: String,
    /// What the value belongs to, for the caption's `{subject}`; none by default.
    pub subject: Option<String>,
    /// The monitor the app read the row from: `Some(Some(m))` names `m` (an Active row resolved to Program or
    /// Source), `Some(None)` says an Active row resolved to nothing; `None` names the row's own source.
    pub monitor: Option<Option<TimecodeSource>>,
}

impl TimecodeShown {
    /// A value with no subject.
    pub fn new(value: impl Into<String>) -> Self {
        Self { value: value.into(), subject: None, monitor: None }
    }

    /// What the value belongs to.
    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// The monitor the row was read from, `None` when there was nothing to read; the caption names it first.
    #[must_use]
    pub fn monitor(mut self, monitor: Option<TimecodeSource>) -> Self {
        self.monitor = Some(monitor);
        self
    }
}

impl From<String> for TimecodeShown {
    /// The same as [`TimecodeShown::new`]: a closure that gives a `String` keeps working.
    fn from(value: String) -> Self {
        TimecodeShown::new(value)
    }
}

/// Gives the text of a [`TimecodeRow`]: the app knows the clip under the playhead.
pub struct TimecodeText<'a>(Box<dyn Fn(&TimecodeRow) -> TimecodeShown + 'a>);

impl<'a> TimecodeText<'a> {
    /// The text `text` gives for a row.
    pub fn new<T: Into<TimecodeShown>>(text: impl Fn(&TimecodeRow) -> T + 'a) -> Self {
        TimecodeText(Box::new(move |row| text(row).into()))
    }

    fn of(&self, row: &TimecodeRow) -> TimecodeShown {
        (self.0)(row)
    }
}

/// What the Timecode panel did this pass.
#[derive(Debug)]
#[non_exhaustive]
#[must_use]
pub struct TimecodePanelOutput {
    /// The panel's response, for hover and focus.
    pub response: Response,
    /// A row was added, removed or changed; the app saves [`TimecodePanelSettings`].
    pub settings_changed: bool,
}

impl Outcome for TimecodePanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What a row's menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowCommand {
    Kind(TimecodeRowKind),
    Source(TimecodeSource),
    Display(Option<TimeDisplay>),
    Remove,
}

/// What a row shows and says.
struct RowText {
    value: String,
    caption: String,
    spoken: String,
}

/// A row's menu: its kind, its monitor, its display, and Remove Row while another row is left.
fn row_menu(ui: &mut Ui, words: &TimecodeWords, row: &TimecodeRow, removable: bool, key: Option<&str>) -> Option<RowCommand> {
    let mut ran = None;
    // A choice carries the radio mark; a command (`on` none) carries no mark.
    let mut item = |ui: &mut Ui, label: &str, on: Option<bool>, command: RowCommand, suffix: &str| {
        let mut item = MenuItem::new(label.to_owned());
        if let Some(on) = on {
            item = item.radio_mark(on);
        }
        if let Some(key) = key {
            item = item.automation_key(part_key(key, suffix));
        }
        if item.show(ui).ran {
            ran = Some(command);
        }
    };
    for kind in [
        TimecodeRowKind::CurrentTime,
        TimecodeRowKind::MediaTime,
        TimecodeRowKind::Duration,
        TimecodeRowKind::InOutDuration,
        TimecodeRowKind::Remaining,
    ] {
        let suffix = match kind {
            TimecodeRowKind::CurrentTime => "mode.current",
            TimecodeRowKind::MediaTime => "mode.media",
            TimecodeRowKind::Duration => "mode.duration",
            TimecodeRowKind::InOutDuration => "mode.inOut",
            TimecodeRowKind::Remaining => "mode.remaining",
        };
        item(ui, words.kind_name(kind), Some(row.kind == kind), RowCommand::Kind(kind), suffix);
    }
    Divider::horizontal().show(ui);
    for source in [TimecodeSource::Active, TimecodeSource::Program, TimecodeSource::Source] {
        let suffix = match source {
            TimecodeSource::Active => "source.active",
            TimecodeSource::Program => "source.program",
            TimecodeSource::Source => "source.source",
        };
        item(ui, words.source_name(source), Some(row.source == source), RowCommand::Source(source), suffix);
    }
    Divider::horizontal().show(ui);
    item(ui, words.sequence_display.as_str(), Some(row.display.is_none()), RowCommand::Display(None), "display.sequence");
    for display in TimeDisplay::ALL {
        let suffix = match display {
            TimeDisplay::Timecode => "display.timecode",
            TimeDisplay::Frames => "display.frames",
            TimeDisplay::Feet16 => "display.feet16",
            TimeDisplay::Feet35 => "display.feet35",
            TimeDisplay::AudioSamples => "display.audioSamples",
            TimeDisplay::Seconds => "display.seconds",
        };
        item(ui, words.display_name(display), Some(row.display == Some(display)), RowCommand::Display(Some(display)), suffix);
    }
    if removable {
        Divider::horizontal().show(ui);
        item(ui, words.remove_row.as_str(), None, RowCommand::Remove, "remove");
    }
    ran
}

/// Premiere's Timecode panel: each row's time centred over its caption ("Current Time \u{b7} Program", the monitor first
/// under `TimecodeLook::Video`), the first row
/// in the accent ink. The app gives each row's text. Rows are read-only readouts, each one Tab stop; a secondary click,
/// the Menu key or Shift+F10 on a row opens its menu (kind, source, display with "Sequence Display" to follow the
/// sequence again, Remove Row); a small "+" at the end edge under the rows adds a row.
#[derive(craft_ui::contract::Pattern)]
pub struct TimecodePanel<'a> {
    label: Label,
    settings: Bind<'a, TimecodePanelSettings>,
    text: TimecodeText<'a>,
    /// The prefix of the panel's automation keys; none: nothing is keyed.
    key: Option<Arc<str>>,
    /// How the panel sizes its times.
    scale: TimecodeScale,
}

impl<'a> TimecodePanel<'a> {
    /// A panel named `label` over `settings`, with `text` giving each row's text.
    pub fn new(label: impl Into<Label>, settings: Bind<'a, TimecodePanelSettings>, text: TimecodeText<'a>) -> Self {
        TimecodePanel { label: label.into(), settings, text, key: None, scale: TimecodeScale::Fixed }
    }

    /// How the panel sizes its times ([`TimecodeScale`]).
    #[must_use]
    pub fn scale(mut self, scale: TimecodeScale) -> Self {
        self.scale = scale;
        self
    }

    /// The prefix of the panel's automation keys: `k.row.<i>` for a readout, `k.row.<i>.mode.*`, `.source.*`,
    /// `.display.*` and `.remove` for its menu, and `k.addRow`.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows the panel and reports whether the settings changed.
    pub fn show(self, ui: &mut Ui) -> TimecodePanelOutput {
        let TimecodePanel { label, settings, text, key, scale } = self;
        let words = Env::of(ui).words::<TimecodeWords>();
        let source_first = Env::of(ui).get::<TimecodeLook>() == TimecodeLook::Video;
        // Under the video look rows past the panel's height hide instead of scrolling into view.
        let drop_past_room = source_first;
        let name = label.as_str().to_owned();
        let mut changed = false;
        let mut held = Held::new(settings);
        let shown = Stack::new().fill().label(label.clone()).show(ui, |ui, root| {
            let before = held.read(root).unwrap_or_default();
            let mut next = before.clone();
            let texts: Vec<RowText> = before
                .rows
                .iter()
                .map(|row| {
                    let shown = text.of(row);
                    let value = shown.value;
                    let kind = words.kind_name(row.kind);
                    // The caption names the monitor first: the one an Active row resolved to, else the row's own. An
                    // Active row the app resolved to nothing names no monitor.
                    let monitor = match (row.source, shown.monitor) {
                        (_, Some(Some(resolved))) => Some(resolved),
                        (TimecodeSource::Active, Some(None)) => None,
                        (source, _) => Some(source),
                    };
                    let caption = match (monitor.map(|source| words.source_name(source)), shown.subject.as_deref()) {
                        (Some(source), Some(subject)) if source_first => {
                            words.caption_subject_source_first.fill(&[("kind", kind), ("source", source), ("subject", subject)])
                        }
                        (Some(source), Some(subject)) => words.caption_subject.fill(&[("kind", kind), ("source", source), ("subject", subject)]),
                        (Some(source), None) if source_first => words.caption_source_first.fill(&[("kind", kind), ("source", source)]),
                        (Some(source), None) => words.caption.fill(&[("kind", kind), ("source", source)]),
                        (None, Some(subject)) => words.caption_unresolved.fill(&[("kind", kind), ("subject", subject)]),
                        (None, None) => kind.to_owned(),
                    };
                    let spoken = words.spoken.fill(&[("caption", &caption), ("value", &value)]);
                    RowText { value, caption, spoken }
                })
                .collect();
            let removable = before.rows.len() > 1;
            let env = Env::of(ui);
            let gap = env.tokens.space.gap.row;
            let add_button = |ui: &mut Ui| {
                let mut button = IconButton::new(IconId::new("plus")).label(words.add_row.clone()).size(ControlSize::Sm);
                if env.get::<TimecodeLook>() == TimecodeLook::Video {
                    button = button.glyphs(GlyphRole::Tool);
                }
                if let Some(key) = &key {
                    button = button.automation_key(part_key(key, "addRow"));
                }
                button.show(ui).response
            };
            let add_height = Row::new().fill_width().align(RowAlign::End).measure_in(ui, Proposal::Min, |ui, _| add_button(ui)).y;
            // A filling first row leaves the room of the row under it, as production's short panel kept two rows.
            let second = texts.get(1).map_or(0.0, |shown| {
                gap + TimecodeReadout::new(shown.spoken.clone(), &shown.value, &shown.caption)
                    .captions(before.captions)
                    .scale(scale)
                    .measure_in(ui, Proposal::Min)
                    .y
            });
            // The rows stack from the top of a view that scrolls: rows past the panel's height stay reachable, each with
            // its readout and its menu. The "+" keeps to the panel's bottom end corner under them.
            let room = ui.max_rect();
            let split = (room.bottom() - add_height).max(room.top());
            let rows_room = Rect::from_min_max(room.min, egui::pos2(room.right(), split));
            // A filling first row leaves the room of the row under it in the rows' view.
            let first_most = (rows_room.height() - second).max(0.0);
            Stack::new().scroll(Scroll::vertical()).id_salt("timecodeRows").show_at(ui, rows_room, |ui, _| {
                let mut bottom = rows_room.top();
                for (at, (row, shown)) in before.rows.iter().zip(&texts).enumerate() {
                    let mut readout = TimecodeReadout::new(shown.spoken.clone(), &shown.value, &shown.caption)
                        .captions(before.captions)
                        .accent(at == 0)
                        .scale(scale);
                    if at == 0 && scale == TimecodeScale::FillWidth {
                        readout = readout.max_height(first_most);
                    }
                    // Under the video look the rows show while they fit the view, as production's: each row after the
                    // first shows only while its least height still fits under the rows before it (half a point of
                    // slack, as a filling first row leaves exactly the second row's room).
                    if drop_past_room && at > 0 && bottom + gap + readout.measure_in(ui, Proposal::Min).y > rows_room.bottom() + 0.5 {
                        break;
                    }
                    let row_key = key.as_ref().map(|key| part_key(key, &format!("row.{at}")));
                    if let Some(key) = &row_key {
                        readout = readout.automation_key(key.clone());
                    }
                    let readout = readout.show(ui);
                    bottom = readout.rect.bottom();
                    let ran = Menu::context(words.menu.clone(), &readout)
                        .show(ui, |ui, _| row_menu(ui, &words, row, removable, row_key.as_deref()))
                        .inner
                        .flatten();
                    if let Some(command) = ran
                        && let Some(row) = next.rows.get_mut(at)
                    {
                        match command {
                            RowCommand::Kind(kind) => row.kind = kind,
                            RowCommand::Source(source) => row.source = source,
                            RowCommand::Display(display) => row.display = display,
                            RowCommand::Remove => {
                                next.rows.remove(at);
                            }
                        }
                    }
                }
            });
            let bottom = Rect::from_min_max(egui::pos2(room.left(), split), room.max);
            let add = Row::new().fill_width().align(RowAlign::End).show_at_taking_room(ui, bottom, |ui, _| add_button(ui));
            if add.inner.as_ref().is_some_and(clicked) {
                let from = next.rows.last().copied().unwrap_or_default();
                next.rows.push(TimecodeRow { kind: TimecodeRowKind::Duration, ..from });
            }
            if next != before {
                changed = true;
                held.write(root, &before, next, &name);
            }
        });
        TimecodePanelOutput { response: shown.output, settings_changed: changed }
    }
}
