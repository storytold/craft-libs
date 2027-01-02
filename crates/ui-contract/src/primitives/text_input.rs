//! The types of text parts and editors (18.2, 18.4): keys, options, completion and the own-caret editor state.

use crate::fonts::FontRef;
use crate::primitives::{ColorRanges, HAlign, TextLayout, Wrap};
use crate::runtime::env::{Label, Message};
use crate::style::{Ink, LetterCase, Stateful, StyleColor, TextLook, TextWeight};
use craft_behavior::{PartKey, TextPos};
use craft_theme::TypeRole;
use egui::Rect;
use std::borrow::Cow;
use std::marker::PhantomData;
use std::ops::Range;
use std::sync::Arc;

/// A text part's key, typed by the value its codec gives.
#[derive(Debug)]
pub struct TextKey<V>(pub(crate) PartKey, PhantomData<fn() -> V>);

impl<V> Clone for TextKey<V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<V> Copy for TextKey<V> {}

impl<V> TextKey<V> {
    /// The key of the text part `key`.
    pub const fn new(key: PartKey) -> Self {
        TextKey(key, PhantomData)
    }

    /// The part key.
    pub const fn key(self) -> PartKey {
        self.0
    }
}

/// What Tab does in a text field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TabKey {
    /// Tab moves focus.
    #[default]
    Moves,
    /// Tab inserts a tab.
    Inserts,
    /// Tab and Shift+Tab rewrite the draft (the text part selects it and refuses); with no draft they move focus.
    Rewrites,
    /// Tab keeps focus and is handed back as `EditResponse::tab`: `Some(true)` for Tab, `Some(false)` for Shift+Tab.
    Reports,
}

/// Whether a pasted text is whole ([`TextOptions::whole_paste`]).
type WholePaste = dyn Fn(&str) -> bool;

/// How a text part behaves beyond its codec.
#[derive(Clone)]
pub struct TextOptions {
    /// Shown while the text is empty.
    pub placeholder: Option<Label>,
    /// The field's look: a quiet or inline one's placeholder takes the muted text colour instead of the faint one.
    pub look: crate::style::FieldLook,
    /// Lines: 1 is a single-line field.
    pub lines: Option<usize>,
    /// The maximum number of rows a growing field shows before scrolling.
    pub max_lines: Option<usize>,
    /// The text is multi-line at any number of lines: it wraps at the part's width and Enter breaks the line, from one
    /// line up (a paragraph edited in place).
    pub wraps: bool,
    /// The most characters a draft holds.
    pub limit: Option<usize>,
    /// An additional insertion budget in UTF-16 code units. Supplementary characters take two units and stay whole.
    pub max_utf16_units: Option<usize>,
    /// Characters show as dots.
    pub mask: bool,
    /// A parsable draft applies as typed whatever the codec says.
    pub live: bool,
    /// The owner of the current draft, when the same field can edit different values.
    /// A change retires the old draft, editor history and composition while preserving the field's focus.
    pub edit_target: Option<egui::IdSalt>,
    /// Escape keeps the text: an open typing run commits once, editing ends by leaving focus, and the same Escape
    /// goes on to the enclosing scope. A live filter keeps its query this way. Ignored with `EscapeRule::Clear`, and on a
    /// disabled or read-only part.
    pub keep_on_escape: bool,
    /// Escape puts back the value the part had when it took the focus, undoing typed values that applied as they were
    /// typed and steps alike, and the part gives up the focus: an options bar's field, where tool settings have no
    /// undo. Ignored with `EscapeRule::Clear`, `EscapeRule::Keep` or `keep_on_escape`, on a disabled or read-only part,
    /// and in a dialog that Escape closes (the dialog's Cancel discards its edits). On a read-only part and in such a
    /// dialog an Enter also keeps the focus, even with `enter_leaves`, as a plain field's does.
    pub restore_on_escape: bool,
    /// Enter in text the codec does not read ends the edit as leaving the field does: the typing run is cancelled
    /// (`CancelReason::Refused`) and the part shows its value again. Off, the text stays for the user to correct.
    pub cancel_rejected_submit: bool,
    /// Monospace text.
    pub mono: bool,
    /// The type role the text is set in; a monospace text takes the mono role's face and size instead.
    pub role: TypeRole,
    /// The text size in points in place of the role's, for text whose size is the user's to choose (a document
    /// editor's text size); the face stays the role's. `None` takes the role's size. The component sizes the part for
    /// it, since a role's line height no longer measures the text: a single-line part centres that row on the part
    /// rather than on the role's baseline, which a row taller than the role's would leave.
    pub size: Option<f32>,
    /// How heavy the text is set; `None` sets it as the role does. A monospace text has one weight.
    pub weight: Option<TextWeight>,
    /// A factor on the text's size, the role's or [`size`](Self::size).
    pub scale: f32,
    /// The text's colour per state; `None` takes the surface's ink. [`ink`](Self::ink) and a disabled part's colour come
    /// before it. Boxed: every component's run holds its text options on the stack, nested containers' too.
    pub color: Option<Box<Stateful<StyleColor>>>,
    /// How the placeholder's letters are set; `None` shows them as written. The text itself always shows as written: its
    /// letters are the value.
    pub placeholder_case: Option<LetterCase>,
    /// The family the text is set in, in place of the role's face and of `mono`'s, for text whose face is the user's to
    /// choose (a document editor's display font). The size stays what `size`, `mono` and `role` give. A family
    /// that neither the font definitions bind to a face nor a document face stands for falls back to the role's face,
    /// until it has one. A line is no higher than the line height of the role that gives the size, at the text's size.
    /// The placeholder takes the family too. `None` takes the role's face. A component that sizes the part by its text measures it with
    /// [`TextRun::font`](crate::primitives::TextRun::font).
    pub font: Option<FontRef>,
    /// The height of a line as a multiple of the font's own row height, in whole points, with each line's text centred
    /// in it (a document editor's line spacing). A row taller than the role's line height at the text's size counts as
    /// that high. `None`, and a value that is not finite or not above zero, is one row. A component that sizes the part by its text measures it with
    /// [`TextRun::line_spacing`](crate::primitives::TextRun::line_spacing).
    pub line_spacing: Option<f32>,
    /// A multi-line text starts at the top of its part; unset, it is centred on the part's height, as a single line is.
    pub top: bool,
    /// The text colour; `None` takes the surface's ink. A disabled part shows the disabled text colour whatever this is.
    pub ink: Option<Ink>,
    /// What Tab does in this field.
    pub tab: TabKey,
    /// A single-line part keeps plain Up and Down and hands each back in `EditResponse::up_down`; the caret does not
    /// move. Multi-line parts ignore it.
    pub up_down_reports: bool,
    /// The bound caret as a byte offset, read and written through its binding; the adapter keeps no caret of its own.
    pub caret: Option<usize>,
    /// Candidates for the text before the caret.
    pub complete: Option<Arc<dyn Completer>>,
    /// Enter accepts the highlighted candidate, as Tab does; off, Enter stays the field's own (a cell commits on it).
    pub complete_on_enter: bool,
    /// Text that replaces the selection in the pass it is set (the caret inserts it).
    pub replace_selection: Option<String>,
    /// Typing one of these characters commits the draft, as Enter does without submitting; the character is not
    /// inserted. Pasted and composed text is not typing.
    pub commit_on: &'static [char],
    /// Apply a pending draft before a routed value step (an Arrow or Page key, a wheel notch, an AccessKit Increment or
    /// Decrement, or a press on one of `step_parts`) and before a scrub starts, without claiming Alt+Arrow for fine
    /// steps. A part that steps its value (`steps_value`) applies it before a key step, and without
    /// `commit_before_arrow_step` also before a wheel notch and a press on one of `step_parts`; without this its
    /// AccessKit steps and its scrub start from the applied value.
    pub commit_before_step: bool,
    /// Apply a pending draft before an Up or Down key step only, as `commit_before_step` does before every step: Page
    /// keys, the wheel, AccessKit Increment and Decrement and presses on `step_parts` leave the draft open. With
    /// `steps_value` the Page keys apply it too. `commit_before_step` comes before this: with both set, every step
    /// applies the draft.
    pub commit_before_arrow_step: bool,
    /// The parts of the component whose press steps the value (a number field's step halves). A press that goes down on
    /// one applies a pending draft first, as a step key does, with `commit_before_step`, or with `steps_value` and no
    /// `commit_before_arrow_step`.
    pub step_parts: &'static [PartKey],
    /// A typed character the codec's `takes_key` refuses is taken out before it reaches the text, so it neither
    /// replaces the selection nor moves the caret; it goes silently, without refusing the pass, so the app plays no
    /// alert. Off, the character replaces the
    /// selection and the codec's `filter` then drops it. Pasted and composed text is not typing: it meets only the
    /// codec's `filter`.
    pub refuse_keys: bool,
    /// Whether the part edits and takes focus. A disabled part shows its text in the disabled text colour while the
    /// rest of the component stays enabled.
    pub enabled: bool,
    /// The text is a value its arrows step: Alt with Up or Down is a fine move. An Arrow or Page key, a wheel notch and a
    /// press on one of `step_parts` apply a pending draft first; with `commit_before_arrow_step` and no
    /// `commit_before_step` only the keys do. Less than a wheel notch leaves the draft open.
    pub steps_value: bool,
    /// How the component reads the wheel that steps its value, so a draft is applied only before motion that steps it.
    #[doc(hidden)]
    pub wheel_steps: WheelSteps,
    /// The component steps an unapplied draft itself (`Cx::set_draft`): an Arrow or Page key, the wheel, a step part
    /// or an AccessKit step leaves the draft unapplied instead of applying it before the step (`steps_value`,
    /// `commit_before_step`).
    pub steps_draft: bool,
    /// The whole text is selected when the field takes focus, whatever the codec's caret rule says.
    pub select_on_focus: bool,
    /// With `select_on_focus`, only the name is selected, the text before its last dot: a file name's extension stays
    /// as it is while typing replaces the name, as a file browser renames a file. A text with no dot, or with only a
    /// leading one (".hidden"), is selected whole.
    pub select_name_on_focus: bool,
    /// Pointer focus keeps the text adapter's click position instead of the codec's initial caret or selection.
    pub pointer_caret_on_focus: bool,
    /// A double-click anywhere on the part selects its whole text instead of the word under the pointer: a value that
    /// is one token, such as a number, which a word selection splits at a decimal point and misses beside the text.
    pub double_click_selects_all: bool,
    /// A layer that opens on the field (`FocusOrigin::Open`) leaves the caret where the codec's rule puts it instead
    /// of selecting the whole text: a field that opens to add to its text (an edited comment) rather than replace it.
    pub keep_caret_on_open: bool,
    /// A layer that opens on this multi-line field puts the caret at its start with nothing selected, so the text
    /// reads from its first line (a form dialog's multi-line row).
    pub open_at_start: bool,
    /// Selects the current text before this pass's typing, unless an IME composition is active.
    pub select_all: bool,
    /// Enter does something in the field itself (it saves or runs a search): the field takes the `Submit` intent, so the
    /// enclosing dialog's default button does not act on it.
    pub submits: bool,
    /// The Enter that ends an edit (it commits a typed value, or refuses one that does not parse) is the field's, so the
    /// enclosing dialog's default button does not act on it; an Enter with no edit under way goes on to that button. A
    /// field the user types a value into, then presses Enter again to accept the dialog.
    pub submits_edit: bool,
    /// An Enter that commits, and Escape, end the edit and give up the focus, as leaving the field does: a field the
    /// user types one value into and goes back to what they were doing (a timecode). An Enter whose text is no value
    /// keeps the draft and the focus, and Escape then puts the value back. A dialog's own Escape keeps its rule.
    pub enter_leaves: bool,
    /// Leaving the field with a draft that is no value keeps the draft, marked invalid with its typing run open, instead
    /// of putting the value back: a field whose typed text the user must see refused (a timecode in a dialog whose OK
    /// waits for a time). Escape still puts the value back.
    pub keeps_rejected: bool,
    /// The component's value is mixed: the part shows no text, whatever its codec, and typing starts from empty text.
    /// The value handed to the part is the start the codec parses against; committing empty text that the codec
    /// rejects leaves the value mixed.
    pub mixed: bool,
    /// The text sits in the middle of the part instead of at its start (numbers).
    pub centred: bool,
    /// The text sits at the part's end edge, against what follows it (a number and its attached unit sign). Ignored
    /// while `centred`.
    pub end_aligned: bool,
    /// A plain Left or Right with the whole text selected starts from the end of the text, not from the selection's
    /// start: a field whose last digits are what the user edits (a timecode's frames).
    pub arrows_from_end: bool,
    /// Why a draft the codec cannot parse is no value ("Not a hex color"): while such a draft shows, it is the
    /// component's refusing validity message, unless its binding refuses or warns with one of its own.
    pub unparsed: Option<Message>,
    /// The control's caller hangs a context menu of its own on it: a context request opens that menu, not the text
    /// part's edit menu.
    pub own_menu: bool,
    /// A press on a part declared `holds_drafts`, or on a popup layer above the field, leaves the focused draft
    /// unapplied.
    pub holds_drafts: bool,
    /// With `holds_drafts`, a held press leaves the draft and its caret as typed, where it otherwise writes the draft in
    /// the codec's form and selects it: a field whose draft is a search query.
    pub holds_as_typed: bool,
    /// Set from the codec by `PartsCx::text`, never by hosts: a pasted text that this says is whole replaces all the
    /// text instead of the selection. It gets the paste as copied; the codec trims it.
    // PLAN: no `Send + Sync`: `Codec` and `PartsCx::text`'s codec are not `Send`.
    pub whole_paste: Option<Arc<WholePaste>>,
    /// The key that submits a multi-line text: under `Enter`, plain, Cmd and Ctrl+Enter submit and Shift+Enter breaks
    /// the line.
    pub submit_key: SubmitKey,
    /// Inline value: while a scrubbing part not in edit is hovered or scrubbing, the text shows an underline in its ink.
    pub inline: bool,
    /// Digits take tabular figures.
    pub tabular: bool,
    /// What Escape does to a draft: `Clear` clears and commits the empty text, `Keep` commits and gives up focus.
    pub escape: craft_behavior::EscapeRule,
    /// The text shown, and exposed as the part's accessible value, instead of the value's own text while the part has
    /// neither focus nor a draft (a derived number in parentheses). Focus, and any typing, start from the value's own
    /// text: this changes only what an idle part shows, never what the codec formats or parses.
    pub resting: Option<String>,
    /// Colours stretches of the text: the ranges it gives, in order, take their inks and the rest the part's ink. A range
    /// that is empty, overlaps the one before, ends past the text or splits a character is skipped. Colour is display
    /// only: editing, the caret, selection, wrapping and what assistive technology reads are as without it. A masked or
    /// disabled part, and a text past [`COLORED_TEXT_LIMIT`](crate::primitives::COLORED_TEXT_LIMIT), show no colours.
    pub color_ranges: Option<Arc<ColorRanges>>,
    /// How an idle field lays out its line: an elided line is marked cut, so the field's tooltip gives the full text.
    /// Editing shows the whole text whatever this is.
    pub elide: Wrap,
    /// Who splits and joins lines at the field's edges: the field itself, or the host of a document of lines.
    pub breaks: LineBreaks,
}

/// The wheel motion that steps the value of a component with a text part ([`TextOptions::wheel_steps`]).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum WheelSteps {
    /// Whole notches, with part notches added up across a gesture (`Pointer::take_value_wheel`).
    #[default]
    Notches,
    /// The notches of an options bar's field whose step is `step` (`WheelRule::Bar`).
    Bar {
        /// The step of one notch.
        step: f64,
    },
    /// Every turn over the field, part notches included (`CxCore::field_wheel_turns`).
    Turns,
}

impl WheelSteps {
    /// The lines one page of scroll counts as under [`Turns`](Self::Turns).
    pub const PAGE_LINES: f32 = 3.0;
}

/// Who acts on the keys that would break or join a line in a single-line text part.
///
/// A multi-line part breaks its own lines and ignores `Host`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineBreaks {
    /// The field's own rules: Enter commits, Backspace at the start does nothing, a pasted line break becomes a space.
    #[default]
    Field,
    /// The field edits one line of the host's document of lines: Enter, Backspace with the caret at the start and
    /// nothing selected, and a paste holding a line break are reported as an `EditResponse::line_break` and not
    /// applied, so the host splits, joins or inserts lines. The field keeps focus and its typing run.
    Host,
    /// As `Field`, but typed, pasted, composed or dictated text of several lines enters only its first line. Text that
    /// starts with a line break has no first line to keep: its breaks become spaces.
    FirstLine,
}

/// A key or paste that would break or join a line, which a single-line text part under `LineBreaks::Host` reports
/// for its host to apply. Offsets are byte offsets into the part's text, as the bound caret is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineBreak {
    /// Enter: the line splits at `at`.
    #[non_exhaustive]
    Split {
        /// The caret.
        at: usize,
    },
    /// Backspace with the caret at the start and nothing selected: the line joins the one before it.
    JoinPrevious,
    /// A paste whose text holds a line break, in place of `selection`.
    #[non_exhaustive]
    Paste {
        /// The pasted text, as copied.
        text: String,
        /// The selection the paste replaces; empty at the caret.
        selection: std::ops::Range<usize>,
    },
}

/// Which Enter chord submits a multi-line text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubmitKey {
    /// Cmd or Ctrl+Enter submits; plain Enter breaks the line.
    #[default]
    CommandEnter,
    /// Plain, Cmd and Ctrl+Enter submit; Shift+Enter breaks the line.
    Enter,
}

impl Default for TextOptions {
    fn default() -> Self {
        TextOptions {
            placeholder: None,
            look: crate::style::FieldLook::Normal,
            lines: None,
            max_lines: None,
            wraps: false,
            limit: None,
            max_utf16_units: None,
            mask: false,
            live: false,
            edit_target: None,
            keep_on_escape: false,
            restore_on_escape: false,
            cancel_rejected_submit: false,
            mono: false,
            role: TypeRole::Body,
            size: None,
            weight: None,
            scale: 1.0,
            color: None,
            placeholder_case: None,
            font: None,
            line_spacing: None,
            top: false,
            ink: None,
            tab: TabKey::default(),
            up_down_reports: false,
            caret: None,
            complete: None,
            complete_on_enter: false,
            replace_selection: None,
            commit_on: &[],
            commit_before_step: false,
            commit_before_arrow_step: false,
            step_parts: &[],
            refuse_keys: false,
            enabled: true,
            steps_value: false,
            wheel_steps: WheelSteps::Notches,
            steps_draft: false,
            select_on_focus: false,
            select_name_on_focus: false,
            pointer_caret_on_focus: false,
            double_click_selects_all: false,
            keep_caret_on_open: false,
            open_at_start: false,
            select_all: false,
            submits: false,
            submits_edit: false,
            enter_leaves: false,
            keeps_rejected: false,
            mixed: false,
            centred: false,
            end_aligned: false,
            arrows_from_end: false,
            unparsed: None,
            own_menu: false,
            holds_drafts: false,
            holds_as_typed: false,
            whole_paste: None,
            submit_key: SubmitKey::CommandEnter,
            inline: false,
            tabular: false,
            escape: craft_behavior::EscapeRule::Restore,
            resting: None,
            color_ranges: None,
            elide: Wrap::Wrap,
            breaks: LineBreaks::Field,
        }
    }
}

impl TextOptions {
    /// Options with every default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the text in `look`: its role (the monospace role as [`mono`](Self::mono) text on the line of the role set
    /// before), weight, size and colour. Its letter case goes to the placeholder alone.
    #[must_use]
    pub fn set_in(mut self, look: &TextLook) -> Self {
        self.set_look(look);
        self
    }

    /// [`set_in`](Self::set_in) in place, for a field that keeps its options and settles them more than once a pass.
    #[doc(hidden)]
    pub fn set_look(&mut self, look: &TextLook) {
        // design: allow[style/text-role](the editor takes the look apart, as `TextRun::look` does for a run)
        match look.role {
            TypeRole::Mono => self.mono = true,
            role => self.role = role,
        }
        self.weight = look.weight;
        self.scale = look.factor();
        if let Some(align) = look.align {
            self.centred = align == HAlign::Center;
            self.end_aligned = align == HAlign::End;
        }
        if let Some(font) = &look.font {
            self.font = Some(font.clone());
        }
        self.line_spacing = look.line_spacing.or(self.line_spacing);
        if self.color.as_deref() != Some(&look.color) {
            self.color = Some(Box::new(look.color.clone()));
        }
        self.placeholder_case = Some(look.letter_case());
    }

    /// The placeholder in its letter case, by the rules of the interface's language.
    pub(crate) fn placeholder_shown(&self, ctx: &egui::Context) -> Option<Cow<'_, str>> {
        self.placeholder.as_ref().map(|text| match self.placeholder_case {
            Some(LetterCase::Upper) => Cow::Owned(crate::runtime::env::Env::folder_of(ctx).to_upper(text.as_str())),
            _ => Cow::Borrowed(text.as_str()),
        })
    }

    /// Whether a wheel notch and a press on one of `step_parts` apply a pending draft before they step the value.
    pub(crate) fn applies_before_pointer_step(&self) -> bool {
        self.commit_before_step || (self.steps_value && !self.commit_before_arrow_step)
    }

    #[doc(hidden)]
    pub fn multiline(&self) -> bool {
        self.wraps || self.lines.is_some_and(|lines| lines > 1) || self.max_lines.is_some_and(|lines| lines > 1)
    }
}

impl std::fmt::Debug for TextOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextOptions")
            .field("lines", &self.lines)
            .field("wraps", &self.wraps)
            .field("live", &self.live)
            .field("complete", &self.complete.is_some())
            .field("tab", &self.tab)
            .field("up_down_reports", &self.up_down_reports)
            .field("caret", &self.caret)
            .field("holds_drafts", &self.holds_drafts)
            .field("holds_as_typed", &self.holds_as_typed)
            .finish_non_exhaustive()
    }
}

/// Completion candidates for a text part.
pub trait Completer: Send + Sync {
    /// The candidates for the text before the caret, and the byte range they replace.
    fn complete(&self, text: &str, caret: usize, out: &mut Vec<Completion>) -> Option<Range<usize>>;
}

/// One completion candidate.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Completion {
    /// The text shown in the list.
    pub label: Label,
    /// The text that replaces the range.
    pub insert: String,
    /// A short mark before the label (GridCraft's "ƒ" for a function).
    pub mark: Option<Label>,
    /// What the candidate is, shown under the list while its row is highlighted.
    pub description: Option<Label>,
}

impl Completion {
    /// A candidate shown as `label` that inserts `insert`.
    pub fn new(label: impl Into<Label>, insert: impl Into<String>) -> Self {
        Completion { label: label.into(), insert: insert.into(), mark: None, description: None }
    }

    /// Sets the mark before the label.
    #[must_use]
    pub fn mark(mut self, mark: impl Into<Label>) -> Self {
        self.mark = Some(mark.into());
        self
    }

    /// Sets the description shown while the candidate is highlighted.
    #[must_use]
    pub fn description(mut self, description: impl Into<Label>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// What an editor part edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditorPurpose {
    /// Prose.
    Text,
    /// Source code.
    Code,
    /// A number.
    Number,
    /// A secret: the OS shows no suggestions.
    Password,
}

/// One bidi run of a line: its bytes, direction, each character's start offset and advance.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct EditorRun<'a> {
    /// The run's bytes in the line's text.
    pub bytes: Range<usize>,
    /// The run reads right to left.
    pub rtl: bool,
    /// Each character's start offset, relative to the line's rect.
    pub positions: &'a [f32],
    /// Each character's advance.
    pub widths: &'a [f32],
}

impl<'a> EditorRun<'a> {
    /// A run over `bytes`.
    pub const fn new(bytes: Range<usize>, rtl: bool, positions: &'a [f32], widths: &'a [f32]) -> Self {
        EditorRun { bytes, rtl, positions, widths }
    }
}

/// One visible line of an own-caret editor.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct EditorLine<'a> {
    /// The line's text.
    pub text: &'a str,
    /// Where it is drawn.
    pub rect: Rect,
    /// The baseline's y.
    pub baseline: f32,
    /// The bidi runs; a single-direction line is one run.
    pub runs: &'a [EditorRun<'a>],
}

impl<'a> EditorLine<'a> {
    /// A line of `text` at `rect`.
    pub const fn new(text: &'a str, rect: Rect, baseline: f32, runs: &'a [EditorRun<'a>]) -> Self {
        EditorLine { text, rect, baseline, runs }
    }
}

/// What an own-caret editor reports once per frame for the IME and AccessKit.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct EditorState<'a> {
    /// The caret, for the IME candidate window.
    pub caret: Rect,
    /// The visible lines in document order.
    pub lines: &'a [EditorLine<'a>],
    /// The caret's line (an index into `lines`) and byte offset.
    pub caret_at: TextPos,
    /// The selection.
    pub selection: Option<(TextPos, TextPos)>,
    /// The edits since the previous text report, in application order. Each tuple gives the character offset,
    /// removed character count and inserted character count. The text is the report's visible `lines` joined with
    /// `\n`: a line break counts as one character, and hidden lines are not counted. The first edit applies to the
    /// previous report's text, each later edit to the text the edit before it produced, and the result must equal
    /// this report's text.
    /// An omitted or empty list uses a text diff for accessibility selections.
    pub text_edits: Option<&'a [(usize, usize, usize)]>,
    /// The editor shows marked text of an input method. An editor that ends the composition itself (a press in its
    /// text, a selection, an app edit over the marked text) reports `false` and the OS composition is interrupted;
    /// an editor that shows no marked text reports `false` throughout.
    pub composing: bool,
    /// The editor draws the marked text of the pre-edits it is given ([`EditorState::marked`]). Such an editor that
    /// reports `composing: false` while the input method still composes ended the composition itself, even in the pass
    /// the pre-edit arrived in (a pre-edit and a refused deletion in one frame), and the OS composition is interrupted.
    /// An editor that shows no marked text leaves it `false`, so the OS composes for it until the commit. When the
    /// window loses the focus first, it gets the pre-edit as a commit, and an editor that draws marked text gets
    /// `EditorInput::EndComposition`.
    pub shows_marked: bool,
    /// Whether undo and redo have something to do; false sends them to the app command (11.3).
    pub can_undo: bool,
    /// Whether redo has something to do.
    pub can_redo: bool,
    /// The committed text around the caret, or why there is none, with the input-method target's epoch.
    pub surrounding: Option<(u64, EditorSurrounding<'a>)>,
}

pub use crate::runtime::ime::EditorSurrounding;

/// The input method's mutation stamp, which an editor compares to tell its own edits from the input method's.
pub use egui::ime_context::ImeMutationStamp as ImeStamp;

impl<'a> EditorState<'a> {
    /// Reports `s` as the committed text around the caret, for the input-method target at `epoch`.
    #[must_use]
    pub fn surrounding(mut self, epoch: u64, s: EditorSurrounding<'a>) -> Self {
        self.surrounding = Some((epoch, s));
        self
    }

    /// A state with no selection, no marked text and nothing to undo.
    pub const fn new(caret: Rect, lines: &'a [EditorLine<'a>], caret_at: TextPos) -> Self {
        EditorState {
            caret,
            lines,
            caret_at,
            selection: None,
            text_edits: None,
            composing: false,
            shows_marked: false,
            can_undo: false,
            can_redo: false,
            surrounding: None,
        }
    }

    /// Reports an editor that draws the input method's marked text, `composing` while it shows some
    /// ([`EditorState::shows_marked`]).
    #[must_use]
    pub const fn marked(mut self, composing: bool) -> Self {
        self.shows_marked = true;
        self.composing = composing;
        self
    }

    /// Reports the applied edits since the previous text report, using character offsets and counts.
    #[must_use]
    pub const fn text_edits(mut self, edits: &'a [(usize, usize, usize)]) -> Self {
        self.text_edits = Some(edits);
        self
    }
}

impl TextLayout {
    /// The layout's runs as the borrowed runs an editor line takes.
    pub fn editor_runs(&self) -> Vec<EditorRun<'_>> {
        self.runs().iter().map(|run| EditorRun::new(run.bytes.clone(), run.rtl, &run.positions, &run.widths)).collect()
    }
}
