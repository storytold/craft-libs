//! The text adapter: places the egui text widget at a text part's rect, applies the IME engine's edits and the
//! edit commands to it, and records what happened for the pass's typing run (18.2).

mod completion;

use crate::primitives::{LineBreak, LineBreaks, SubmitKey, TabKey, TextLayout, TextOptions};
use crate::runtime::access::text::{Line, Run, Splice};
use crate::runtime::egui::{clipboard, focus as egui_focus, input as egui_input, memory as egui_memory, repaint, text_edit};
use crate::runtime::focus::{EditSet, KeepKeys, KeyUse};
use crate::runtime::keys::{self, Intents};
use crate::runtime::text_budget::{first_line, utf16_insert};
use crate::runtime::{commands, ime, wheel};
use craft_behavior::{EditCommand, EditorInput, EscapeRule, Intent, MoveMods, NavMove, PartKey, TextPos};
use craft_keymap::Mods;
use egui::{Context, Id, Pos2, Rect, Ui};
use std::any::Any;
use std::borrow::Cow;
use std::sync::{Arc, Weak};

/// How a typing run ended, as the adapter saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// Enter, or the `TextOptions::submit_key` chord in a multi-line field that submits.
    Submit,
    /// A commit-on character was typed.
    Separator,
    /// Focus left the part.
    Blur,
    /// Escape.
    Escape,
    /// The component put the text back as it was before the run (`Cx::set_draft` with `None`): the run ends as
    /// Escape ends it, but the Escape is not the field's.
    Revert,
    /// The draft becomes the codec's normal form of its value and is selected; nothing applies and the run stays
    /// open. `refuses` for a Tab on a `TabKey::Rewrites` part, which alerts; a press that holds the draft does not.
    Rewrite {
        /// The rewrite alerts through `frame::refuse`.
        refuses: bool,
    },
}

/// A change of the draft the component asked for, applied in the next pass (`Cx::set_draft`).
#[derive(Clone, Debug)]
pub(crate) enum DraftChange {
    /// The draft becomes this text, as a change of the typing run.
    Text(String),
    /// The run ends with the text from before it.
    Revert,
}

/// The composing text and where it sits in the draft, in characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Preedit {
    pub at: usize,
    /// How many characters of the draft from `at` the composing text is shown in place of: the selection the
    /// composition started over. The draft keeps them until the composition ends, so the app sees one edit.
    over: usize,
    /// Whether the caret stood before the anchor in that selection.
    backwards: bool,
    /// The draft `at` and `over` count in.
    draft: String,
    pub text: String,
}

impl Preedit {
    /// The characters of `draft` the composing text is shown in place of; empty, at its place, when there are none. The
    /// component or the app can put another text under a running composition: the composing text is then shown in place of
    /// all of it, or of none when it stood in place of a part.
    pub(crate) fn replaced(&self, draft: &str) -> std::ops::Range<usize> {
        if draft == self.draft {
            return self.at..self.at + self.over;
        }
        let end = draft.chars().count();
        if self.over > 0 && self.over == self.draft.chars().count() { 0..end } else { self.at.min(end)..self.at.min(end) }
    }

    fn span(&self, draft: &str) -> CompositionSpan {
        let replaced = self.replaced(draft);
        CompositionSpan { start: replaced.start, over: replaced.len(), len: self.text.chars().count() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CompositionSpan {
    start: usize,
    /// The draft's characters from `start` that the composing text is shown in place of.
    over: usize,
    len: usize,
}

impl CompositionSpan {
    /// Character `at` of the text shown with the composing text in it, in the draft: a position inside the composing
    /// text, or at either end of it, goes to its place.
    fn draft_at(self, at: usize) -> usize {
        if at > self.start + self.len { at - self.len + self.over } else { at.min(self.start) }
    }

    /// Character `at` of the draft in the text shown: a position inside the replaced characters goes after the
    /// composing text.
    fn display_at(self, at: usize) -> usize {
        if at > self.start { at.max(self.start + self.over) - self.over + self.len } else { at }
    }
}

/// A widget selection in composing text, including positions that share one offset in the draft.
#[derive(Clone, Copy)]
struct ComposingSelection {
    span: CompositionSpan,
    caret: usize,
    anchor: usize,
}

impl ComposingSelection {
    fn matches_draft(self, selection: (usize, usize)) -> bool {
        (self.span.draft_at(self.caret), self.span.draft_at(self.anchor)) == selection
    }

    /// Keeps the sides of the replaced marked text distinct and drops positions inside it.
    fn after_preedit_replacement(self, edit: Splice) -> Option<Self> {
        let old = CompositionSpan { start: edit.start, len: edit.removed, ..self.span };
        if self.span != old || edit.removed == 0 || edit.inserted == 0 {
            return None;
        }
        // A range selecting only old marked characters collapses at the insertion point.
        if self.caret != self.anchor && self.matches_draft((old.start, old.start)) {
            return None;
        }
        let span = CompositionSpan { len: edit.inserted, ..old };
        let move_endpoint = |at: usize| if at >= old.start + old.len { at - old.len + span.len } else { at.min(old.start) };
        Some(Self { span, caret: move_endpoint(self.caret), anchor: move_endpoint(self.anchor) })
    }
}

/// A press that can select by a drag (`AdapterIn::drag_select`), from its first pass until it ends.
#[derive(Clone, Default)]
struct SelectingDrag {
    /// The character the press went down at, kept while a long line scrolls under the drag.
    anchor: Option<usize>,
    /// Where the pointer last selected to, and the selection, `(caret, anchor)`, it left.
    reached: Option<(Pos2, (usize, usize))>,
    /// The line as last pass painted it, and its place from the part's rect.
    line: Option<(Arc<egui::Galley>, egui::Vec2)>,
}

/// What the adapter keeps per text part between passes.
#[derive(Clone, Default)]
pub(crate) struct TextState {
    pub edit_target: Option<egui::IdSalt>,
    /// A composition started, changed or ended in this pass (the IME engine gave the part a preedit or a commit), so
    /// the typed text of the pass may be the composition's own payload (the web host can deliver it as typed text). A
    /// deletion alone is no composition.
    pub ime_this_pass: bool,
    pub draft: Option<String>,
    /// The value when the run began (a `K::Value`).
    pub start: Option<Arc<dyn Any + Send + Sync>>,
    /// The value the run last showed or applied (a `K::Value`): a different value at the next pass was set outside
    /// the run, which ends it.
    pub seen: Option<Arc<dyn Any + Send + Sync>>,
    /// The draft changed since the typing run last read it.
    pub dirty: bool,
    pub end: Option<End>,
    /// The modifiers of the Enter that ended the run with `End::Submit`.
    pub submit_mods: Mods,
    pub invalid: bool,
    /// The draft parses to a value that stands in for text the codec cannot read (`Codec::misreads`).
    pub misread: bool,
    /// The text a commit left, shown for the pass after it.
    pub normalised: Option<String>,
    pub preedit: Option<Preedit>,
    composing_selection: Option<ComposingSelection>,
    /// The rows of last pass's text, for mapping an AccessKit selection back to characters; kept only while
    /// AccessKit runs.
    pub rows: Option<Rows>,
    pub access_edits: Option<Arc<crate::runtime::access::text::AccessEdits>>,
    /// `access_edits` as it was when the current edit run started, restored when the run is rejected.
    pub access_start: Option<Arc<crate::runtime::access::text::AccessEdits>>,
    pub caret: Option<usize>,
    /// The pass time the caret last moved or text was typed, for the blink.
    pub caret_moved: f64,
    pub focused: bool,
    /// The component's value when the part took the focus (a `K::Value`), kept while it has the focus for
    /// `TextOptions::restore_on_escape`: `None` until it is recorded, `Some(None)` when the part took the focus while
    /// mixed (a value typed since is not one to put back).
    pub at_focus: Option<Option<Arc<dyn Any + Send + Sync>>>,
    /// Whether an Escape the adapter ended the edit with this pass puts back `at_focus`: off in a dialog that Escape
    /// closes, on a disabled or read-only part, with `EscapeRule::Clear` or `EscapeRule::Keep`, and with `keep_on_escape`.
    pub escape_restores: bool,
    pub completions: completion::Completions,
    /// The draft change `Cx::set_draft` asked for, applied at the start of the next pass.
    pub change: Option<DraftChange>,
    /// `Cx::select_all_text` asked for the whole text to be selected at the start of the next pass.
    pub select_all: bool,
    /// `contract::text::arrive_again` asked for the caret or selection of an arriving focus at the start of the next
    /// pass, though the part keeps the focus.
    pub arrive_again: bool,
    /// Focus arrived on a `select_on_focus` part with a pointer press that is still down: the press keeps the caret or
    /// range the pointer makes, and its release as a plain click selects the whole text, as an address bar does.
    pub select_on_click: bool,
    /// Where the last primary press went down, when it was on the part (`AdapterIn::press`): the focus it brings can
    /// arrive a pass later, with the pointer elsewhere by then.
    pub pressed_at: Option<Pos2>,
    /// The running `AdapterIn::drag_select`, if any.
    drag: Option<SelectingDrag>,
    /// The selection, `(caret, anchor)`, the text part had when its edit menu, or a menu bar or menu the keyboard goes
    /// back to it from, took the focus (`AdapterIn::keeps_selection`): egui collapses the selection of a widget without
    /// focus, and the menu's command acts on it once the focus is back, which reaches the widget the pass after the
    /// menu closes.
    pub held_selection: Option<(usize, usize)>,
    /// The widget's undo history was cleared: the next pass starts it with the text and caret the pass begins with,
    /// before it applies any edit, so an edit in that pass is a step Undo takes back.
    pub seed_history: bool,
}

/// The id of a text part's egui widget, which holds key focus.
pub(crate) fn text_id(id: Id, key: PartKey) -> Id {
    crate::runtime::memory::sub(id, ("text", key))
}

/// Starts the text widget `widget` afresh: it forgets its undo history and its composition, and the input events
/// already queued for it are dropped, so nothing typed for an old target reaches a new one.
pub(crate) fn restart(ctx: &Context, widget: Id) {
    text_edit::discard_display_cursor(ctx, widget);
    text_edit::clear_history(ctx, widget);
    ime::request_interrupt(ctx, widget);
    // Input was folded before the part ran; discard events already queued for the old target too.
    let _ = ime::take(ctx, widget, false);
    // A focus change may already have handed the old composition to this adapter.
    let _ = ime::take_leaving(ctx, widget);
}

/// Discards the undo history of the text widget `widget`, keeping its text, caret and focus. The next pass of `state`'s
/// part starts the history again from the text it begins with (`TextState::seed_history`).
pub(crate) fn clear_history(ctx: &Context, widget: Id, state: &mut TextState) {
    text_edit::clear_history(ctx, widget);
    state.seed_history = true;
}

/// The keys the text part keeps, from its options and whether it holds a draft (`drafting`).
pub(crate) fn keys_of(base: KeyUse, options: &TextOptions, drafting: bool) -> KeyUse {
    // A part whose Tab inserts or reports keeps Tab, so the focus service never moves focus on it. A part whose Tab
    // rewrites keeps it only while it holds a draft to rewrite; with nothing typed, Tab moves focus on.
    let keeps_tab = match options.tab {
        TabKey::Moves => false,
        TabKey::Rewrites => drafting,
        TabKey::Inserts | TabKey::Reports => true,
    };
    // A single-line part that reports Up and Down keeps them, so no roving group or focus move takes them first.
    let keys = match (keeps_tab, reports_up_down(options)) {
        (true, true) => base.with_keep(KeepKeys::TabAndBlockArrows),
        (true, false) => base.with_keep(KeepKeys::Tab),
        (false, true) => base.with_keep(KeepKeys::BlockArrows),
        (false, false) if options.multiline() => base.with_keep(KeepKeys::BlockArrows),
        (false, false) => base,
    };
    let keys = keys.with_value(base.value || options.steps_value);
    let keys = if options.holds_drafts { keys.with_holds_drafts() } else { keys };
    // A multi-line part makes a plain Enter a line break, and a host's line part reports it as one.
    if options.submits || options.multiline() || host_breaks(options) { keys.with_submits() } else { keys }
}

/// `keys`, the text part's, with the edits its widget `widget` cannot run now inactive: with no selection Cut, Copy
/// and Delete, with all the text selected already Select All, and Undo and Redo while the widget has no step for them,
/// so their keys and menu picks still reach the part and the edit menu shows them disabled. Cut, Copy, Delete and
/// Select All then do nothing and never reach the app; an Undo or Redo with no step goes on to the app command
/// (`commands::fall_through`), which the board resolves it to. The board reads the keys the stop registered, which
/// reads them after the part applied the pass's edits, so a Select All of the pass makes Copy active. The selection is
/// the one the part acts on: `held`, the one it kept while its edit menu or a menu bar has the focus (egui collapses
/// the selection of a widget without focus), else its widget's.
/// `text` is the part's current text, which the widget's undo steps are judged against. While text is composed there is
/// always something to undo: the composition.
pub(crate) fn with_idle(ctx: &Context, widget: Id, held: Option<(usize, usize)>, text: &str, keys: KeyUse) -> KeyUse {
    let range = held.or_else(|| selection(ctx, widget));
    let selected = range.is_some_and(|(caret, anchor)| caret != anchor);
    let all = (0, text.chars().count());
    let all_selected = range.is_some_and(|(caret, anchor)| (caret.min(anchor), caret.max(anchor)) == all);
    let (undo, redo) = text_edit::history(ctx, widget, text);
    let idle = [
        (EditCommand::Cut, !selected),
        (EditCommand::Copy, !selected),
        (EditCommand::Delete, !selected),
        (EditCommand::SelectAll, all_selected),
        (EditCommand::Undo, !undo && !ime::composing(ctx, widget)),
        (EditCommand::Redo, !redo),
    ]
    .into_iter()
    .filter(|(command, idle)| *idle && keys.edits.contains(*command))
    .map(|(command, _)| command);
    keys.with_inactive(idle.fold(keys.inactive, EditSet::with))
}

pub(crate) struct AdapterIn<'a> {
    pub ctx: &'a Context,
    pub ui: &'a mut Ui,
    pub id: Id,
    pub key: PartKey,
    pub rect: Rect,
    pub shown: &'a str,
    pub options: &'a TextOptions,
    pub arrow_only_step_separator: bool,
    pub escape_leaves: bool,
    pub filter_draft: &'a dyn Fn(&str) -> String,
    /// Whether a typed key reaches the text (`Codec::takes_key`), for `TextOptions::refuse_keys`.
    pub takes_key: &'a dyn Fn(char) -> bool,
    pub keys: KeyUse,
    pub read_only: bool,
    pub enabled: bool,
    /// The widget can hold key focus: an enabled part, or a disabled one whose reason shows on focus.
    pub focusable: bool,
    /// The widget takes the pointer (`text_edit::Edit::pointer`).
    pub pointer: bool,
    pub rtl: bool,
    /// The text widget holds key focus.
    pub focused: bool,
    /// The text part's own edit menu is open and holds the focus: losing the focus to it ends no typing run, and
    /// getting it back is no new focus.
    pub held: bool,
    /// The part keeps the selection it had for the surface that holds the focus: its own edit menu, or a menu bar or
    /// menu the keyboard goes back to the part from, whose picks act on it.
    pub keeps_selection: bool,
    /// This pass's primary press on the component, on its text or the room around it, while the text takes the pointer.
    pub press: Option<Pos2>,
    /// Where a click that brought the focus in this pass was, for a part that puts its caret there
    /// (`TextOptions::pointer_caret_on_focus`) while the press itself went to the component or the room around the text.
    pub caret_at: Option<Pos2>,
    /// Where a press that can select text by a drag went down, and where the pointer is once it drags, while the press
    /// belongs to the component: the press brought the focus, so the widget did not see it.
    pub drag_select: Option<(Pos2, Option<Pos2>)>,
    /// A press went down on one of the component's step parts (`TextOptions::step_parts`) this pass.
    pub step_press: bool,
    pub ink: egui::Color32,
    pub intents: &'a mut Intents,
    /// A list the component opened on the text is shown (a dropdown, the completions): Escape is the list's, except
    /// in a clearing field that still shows text.
    pub list_open: bool,
    pub placeholder: Option<&'a str>,
    /// Whether the caret stroke shows, from the blink.
    pub caret_visible: bool,
    /// The width of the preedit underline.
    pub underline: f32,
    /// Underline an inline scrub field while hovered or scrubbing, outside edit.
    pub inline_underline: bool,
    pub now: f64,
    /// The app placed the caret this pass ([`place_caret`]): a multi-line part scrolls it into view.
    pub caret_placed: bool,
    /// Something other than the widget set its selection this pass (a bound caret, Select All, an AccessKit request):
    /// the widget runs, which collapses the selection of a part without focus.
    pub selected: bool,
}

pub(crate) struct AdapterOut {
    pub layout: TextLayout,
    /// `(caret, anchor)` in the laid-out text, including any composing text.
    pub selection: Option<(usize, usize)>,
    pub focused: bool,
    /// A `TabKey::Reports` part took Tab (`Some(true)`) or Shift+Tab (`Some(false)`) this pass.
    pub tab: Option<bool>,
    /// An `up_down_reports` part took a plain Up (`Some(true)`) or Down (`Some(false)`) this pass.
    pub up_down: Option<bool>,
    /// A primary click on the text ended this pass.
    pub clicked: bool,
    /// The screen y of the first row's baseline; `None` while the text is empty.
    pub baseline: Option<f32>,
    /// The line break a `LineBreaks::Host` part took this pass instead of applying it.
    pub line_break: Option<LineBreak>,
    /// Where the laid-out text's origin sits on screen, after the multi-line scroll.
    pub origin: Pos2,
}

/// The part hands plain Up and Down back (`TextOptions::up_down_reports`): single-line parts only, as a multi-line
/// part's Up and Down move its caret between lines. The keys it keeps and the key step both read this.
fn reports_up_down(options: &TextOptions) -> bool {
    options.up_down_reports && !options.multiline()
}

/// The part of entered text that `options` take: all of it, or under `LineBreaks::FirstLine` on a single-line part its
/// first line, which never holds a line break.
pub(crate) fn entered<'a>(text: &'a str, options: &TextOptions) -> Cow<'a, str> {
    if options.breaks == LineBreaks::FirstLine && !options.multiline() { first_line(text) } else { Cow::Borrowed(text) }
}

/// Has the input method's text waiting for `widget` enter as `options` take it ([`entered`]).
pub(crate) fn enter_ime(ctx: &Context, widget: Id, options: &TextOptions) {
    if options.breaks == LineBreaks::FirstLine && !options.multiline() {
        ime::map_waiting(ctx, widget, |text| first_line(text).into_owned());
    }
}

/// The part edits one line of its host's document (`LineBreaks::Host` on a single-line part).
fn host_breaks(options: &TextOptions) -> bool {
    options.breaks == LineBreaks::Host && !options.multiline()
}

/// The rows of a laid-out text as AccessKit lines, with the byte where each starts in the text.
#[derive(Clone)]
pub(crate) struct Rows {
    pub lines: Arc<[Line]>,
    starts: Vec<usize>,
    /// The text the rows were laid out over: the text AccessKit last read.
    text: String,
    galley: Weak<egui::Galley>,
    origin: Pos2,
}

impl Rows {
    /// Reuse the reported row geometry only while its layout, text and placement agree.
    pub(crate) fn keep<'a>(cached: &'a mut Option<Self>, layout: &TextLayout, origin: Pos2) -> &'a Self {
        if cached
            .as_ref()
            .is_some_and(|rows| !Weak::ptr_eq(&rows.galley, &Arc::downgrade(&layout.galley)) || rows.origin != origin || rows.text != layout.full())
        {
            *cached = None;
        }
        cached.get_or_insert_with(|| Self::of(layout, layout.full(), origin))
    }

    /// The rows of `layout` over `text`, placed from `origin`. A newline between two rows belongs to neither.
    fn of(layout: &TextLayout, text: &str, origin: Pos2) -> Rows {
        let (mut lines, mut starts, mut at) = (Vec::new(), Vec::new(), 0);
        for (row, rect, runs) in layout.row_lines() {
            starts.push(at);
            at += row.len();
            if text.get(at..).is_some_and(|rest| rest.starts_with('\n')) {
                at += 1;
            }
            let runs = runs.into_iter().map(|run| Run { bytes: run.bytes, rtl: run.rtl, positions: run.positions, widths: run.widths }).collect();
            lines.push(Line { text: row, rect: rect.translate(origin.to_vec2()), runs });
        }
        Rows { lines: lines.into(), starts, text: text.to_owned(), galley: Arc::downgrade(&layout.galley), origin }
    }

    /// The character index of `pos` in the text the rows were laid out over.
    pub(crate) fn reported_chars(&self, pos: TextPos) -> usize {
        self.chars(&self.text, pos)
    }

    /// The text the rows were laid out over.
    pub(crate) fn reported_text(&self) -> &str {
        &self.text
    }

    /// The position of character `chars` of `text`.
    pub(crate) fn pos(&self, text: &str, chars: usize) -> TextPos {
        let byte = byte_of(text, chars);
        let line = self.starts.iter().rposition(|start| *start <= byte).unwrap_or(0);
        TextPos::new(line, byte.saturating_sub(self.starts.get(line).copied().unwrap_or(0)))
    }

    /// The character index of `pos` in `text`.
    pub(crate) fn chars(&self, text: &str, pos: TextPos) -> usize {
        let byte = self.starts.get(pos.line).copied().unwrap_or(0) + pos.byte;
        text.get(..byte).map_or_else(|| text.chars().count(), |head| head.chars().count())
    }
}

fn byte_of(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |(byte, _)| byte)
}

/// The character index of byte offset `byte` in `text`: an offset past the end is the end, and one inside a character
/// is that character's start.
fn char_of_byte(text: &str, byte: usize) -> usize {
    let mut at = byte.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text.get(..at).map_or(0, |head| head.chars().count())
}

/// The caret of the text widget `widget` showing `text`, as a byte offset into `text`; `None` while the widget has
/// none. It is what a part reports as its caret (`EditResponse::caret`).
pub(crate) fn caret_byte(ctx: &Context, widget: Id, text: &str) -> Option<usize> {
    selection(ctx, widget).map(|(caret, _)| byte_of(text, caret))
}

/// Places the bound caret `bound` (a byte offset into `text`) in the text widget `widget` when it differs from the
/// widget's own caret: the part reported its caret through the binding last pass, so a different bound value is one
/// the app wrote. The caret lands on the character boundary at or before it and the selection collapses there. Returns
/// whether it moved the caret. The adapter keeps no caret of its own: the widget's caret is the record.
pub(crate) fn place_caret(ctx: &Context, widget: Id, text: &str, bound: Option<usize>) -> bool {
    let Some(bound) = bound else { return false };
    let at = char_of_byte(text, bound);
    // Compared at the boundary the caret would land on, so a bound offset inside a character is placed once.
    if selection(ctx, widget).is_some_and(|(caret, _)| caret == at) {
        return false;
    }
    select(ctx, widget, at, at);
    true
}

// PLAN: S-L186: this multi-line scroll (a private offset in temp data with its own wheel taker) is interim; hosting the
// text part in the scrolling container body is the phase-8 open item.
/// The offset a multi-line part runs its widget at this pass: last pass's, moved by this pass's wheel share and kept
/// inside the text. The share comes only with a frame's first pass (`wheel::begin` splits only the input that pass
/// carries), so a second pass of the frame moves nothing.
fn scroll_before(ctx: &Context, widget: Id) -> f32 {
    let (offset, max) = egui_memory::peek_copy::<(f32, f32)>(ctx, text_edit::scroll_key(widget)).unwrap_or((0.0, 0.0));
    // A positive wheel moves the offset back, as a scroll region's does.
    let moved = wheel::take(ctx, widget).map_or(0.0, |share| share.scroll.y);
    (offset - moved).clamp(0.0, max)
}

/// After the widget ran at `ran`: the offset is kept inside the text it showed and, when `reveal` (the caret moved,
/// text was typed or the app placed the caret), moves just enough for the caret's line to show in `view`. A pass that
/// moves the offset repaints, so the next pass shows the text where the offset now puts it. While the text is taller
/// than `view` the part is the wheel's scroll owner over `view`, with the room it has left either way; a wheel at an
/// end passes on to the region around the field.
fn scroll_after(ui: &Ui, widget: Id, view: Rect, shown: &text_edit::Shown, ran: f32, reveal: bool) {
    let ctx = ui.ctx();
    let max = (shown.content - view.height()).max(0.0);
    let mut next = ran;
    if let Some(caret) = shown.caret.filter(|_| reveal) {
        if caret.min.y < view.min.y {
            next -= view.min.y - caret.min.y;
        } else if caret.max.y > view.max.y {
            next += caret.max.y - view.max.y;
        }
    }
    let next = next.clamp(0.0, max);
    egui_memory::put(ctx, text_edit::scroll_key(widget), (next, max));
    if next != ran {
        repaint::request(ctx);
    }
    if max > 0.0 {
        let rows = shown.galley.rows.len().max(1);
        let line = shown.galley.size().y / rows as f32;
        let gated = crate::runtime::env::Env::of(ui).wheel == crate::runtime::env::WheelScope::Gated;
        wheel::register(
            ctx,
            craft_behavior::WheelTaker::new(widget, view)
                .vertical(true)
                .scrolls(true)
                .gated(gated)
                .notch(craft_behavior::WheelNotch::Points(line))
                .room(craft_behavior::WheelRoom::new(egui::vec2(0.0, next), egui::vec2(0.0, max - next))),
            Some(ui.clip_rect()),
        );
    }
}

/// What text may enter a draft: the limits of the part, and the filter that every draft of it goes through.
pub(crate) struct Room<'a> {
    limit: Option<usize>,
    max_utf16_units: Option<usize>,
    filter_draft: &'a dyn Fn(&str) -> String,
}

impl<'a> Room<'a> {
    pub(crate) fn new(options: &TextOptions, filter_draft: &'a dyn Fn(&str) -> String) -> Self {
        Self { limit: options.limit, max_utf16_units: options.max_utf16_units, filter_draft }
    }

    /// The part of `insert` that enters `text` in the place of `range` (characters). Where the limit has no room for all
    /// of it, the characters the filter drops count neither in `text` nor in `insert`, and the text around `range` stays
    /// whole. `None` when nothing fits: the text and its selection then stay as they are.
    fn accept<'t>(&self, ctx: &Context, text: &str, range: std::ops::Range<usize>, insert: &'t str) -> Option<Cow<'t, str>> {
        let insert = utf16_insert(text, range.clone(), insert, self.max_utf16_units)?;
        let around = text.chars().count() - range.len();
        let Some(limit) = self.limit.filter(|&limit| !insert.is_empty() && around + insert.chars().count() > limit) else {
            return Some(Cow::Borrowed(insert));
        };
        let (start, stop) = (byte_of(text, range.start), byte_of(text, range.end));
        let mut draft = text.to_owned();
        draft.replace_range(start..stop, insert);
        let filtered = (self.filter_draft)(&draft);
        if filtered.len() < draft.len() {
            crate::runtime::frame::refuse(ctx);
        }
        let span = inserted_span(&filtered, &text[..start], &text[stop..]);
        let inserted = &filtered[span.clone()];
        let fits = &inserted[..byte_of(inserted, room_beside(&filtered, &span, limit))];
        (inserted.is_empty() || !fits.is_empty()).then(|| Cow::Owned(fits.to_owned()))
    }
}

/// The bytes of `filtered` that come from an insertion between `before` and `after`. The filter only drops characters.
/// The surrounding text is matched from both ends, so recognized affixes count as surrounding text, and so do characters
/// that the insertion shares with it.
fn inserted_span(filtered: &str, before: &str, after: &str) -> std::ops::Range<usize> {
    let mut middle = filtered.chars();
    for c in before.chars() {
        if middle.clone().next() == Some(c) {
            let _ = middle.next();
        }
    }
    let start = filtered.len() - middle.as_str().len();
    for c in after.chars().rev() {
        if middle.clone().next_back() == Some(c) {
            let _ = middle.next_back();
        }
    }
    start..start + middle.as_str().len()
}

/// How many characters `limit` leaves for the bytes `span` of `text` beside the text around them.
fn room_beside(text: &str, span: &std::ops::Range<usize>, limit: usize) -> usize {
    limit.saturating_sub(text[..span.start].chars().count() + text[span.end..].chars().count())
}

/// Puts the whole of `insert` in the place of `selection` and moves the widget's caret after it.
fn replace_selection(ctx: &Context, widget: Id, text: &mut String, selection: (usize, usize), insert: &str) {
    let len = text.chars().count();
    let (lo, hi) = (selection.0.min(selection.1).min(len), selection.0.max(selection.1).min(len));
    let (start, end) = (byte_of(text, lo), byte_of(text, hi));
    text.replace_range(start..end, insert);
    let caret = lo + insert.chars().count();
    text_edit::select(ctx, widget, caret, caret);
}

/// Puts what `room` accepts of `insert` in the place of `selection` and moves the widget's caret after it. When nothing
/// fits, the text and the widget's selection stay.
fn enter_over(ctx: &Context, widget: Id, text: &mut String, selection: (usize, usize), insert: &str, room: &Room<'_>) {
    let len = text.chars().count();
    let (lo, hi) = (selection.0.min(selection.1).min(len), selection.0.max(selection.1).min(len));
    if let Some(accepted) = room.accept(ctx, text, lo..hi, insert) {
        replace_selection(ctx, widget, text, (lo, hi), &accepted);
    }
}

/// Replaces the widget's selection (or inserts at the end) with the whole of `insert`.
pub(crate) fn replace_selected(ctx: &Context, widget: Id, text: &str, insert: &str) -> String {
    let end = text.chars().count();
    let mut text = text.to_owned();
    replace_selection(ctx, widget, &mut text, text_edit::selection(ctx, widget).unwrap_or((end, end)), insert);
    text
}

/// Replaces a clipboard selection, spending only the room left by the filtered text around the insertion.
fn paste(input: &AdapterIn<'_>, state: &mut TextState, text: &mut String, widget: Id, (a, b): (usize, usize), pasted: &str) {
    let before = text.clone();
    let end = before.chars().count();
    let (lo, hi) = (a.min(b).min(end), a.max(b).min(end));
    // A UTF-16 budget cuts the clipboard text first; the filter below only drops characters, so it stays within it.
    let Some(pasted) = utf16_insert(&before, lo..hi, pasted, input.options.max_utf16_units) else { return };
    let inserted = pasted.chars().count();
    let Some(limit) = input.options.limit.filter(|&limit| end - (hi - lo) + inserted > limit) else {
        replace_selection(input.ctx, widget, text, (lo, hi), pasted);
        record_access_edits(input.ctx, input.id, state, &before, text, &[(lo, hi - lo, inserted)]);
        return;
    };

    let (start, stop) = (byte_of(&before, lo), byte_of(&before, hi));
    let mut draft = before.clone();
    draft.replace_range(start..stop, pasted);
    let mut filtered = (input.filter_draft)(&draft);
    if filtered.len() < draft.len() {
        crate::runtime::frame::refuse(input.ctx);
    }

    let span = inserted_span(&filtered, &before[..start], &before[stop..]);
    let leading = filtered[..span.start].chars().count();
    let middle = &filtered[span.clone()];
    let kept = &middle[..byte_of(middle, room_beside(&filtered, &span, limit))];
    let kept_end = span.start + kept.len();
    let inserted = kept.chars().count();

    // Keep the selection replacement in the edit history. Map any cleanup on the clipped draft, where the
    // clipboard overflow is already gone.
    text.replace_range(start..stop, kept);
    filtered.replace_range(kept_end..span.end, "");
    filtered.truncate(byte_of(&filtered, limit));
    let mut changes = vec![(lo, hi - lo, inserted)];
    changes.extend(Splice::diff(text, &filtered).into_iter().map(|edit| (edit.start, edit.removed, edit.inserted)));
    *text = filtered;
    let caret = (leading + inserted).min(limit);
    text_edit::select(input.ctx, widget, caret, caret);
    record_access_edits(input.ctx, input.id, state, &before, text, &changes);
}

/// Applies the IME engine's edits to the draft, recording changes in displayed-text coordinates. Committed text
/// takes only what `room` accepts beside the text around it, and its change records that much. The changes already in
/// `changes` stay as they are: callers slice it at the length it had.
pub(crate) fn apply_ime(
    ctx: &Context,
    state: &mut TextState,
    text: &mut String,
    widget: Id,
    edits: Vec<EditorInput>,
    room: &Room<'_>,
    changes: &mut Vec<Splice>,
) -> bool {
    let mut changed = false;
    // Where the changes of a composition that started among `edits` begin, while they are the last ones.
    let mut composed_from = None;
    let selection = |text: &str| {
        let end = text.chars().count();
        text_edit::selection(ctx, widget).map_or((end, end), |(caret, anchor)| (caret.min(end), anchor.min(end)))
    };
    // The characters a composition stood over, where they were and whether the selection ran backwards, once an empty
    // update ended it: some platforms send one right before the commit, which may then be refused.
    let mut cleared: Option<(String, usize, bool)> = None;
    for edit in edits {
        let mut kept = None;
        let edit = match edit {
            // The marked text is committed as it stands.
            EditorInput::EndComposition => {
                let Some(preedit) = &state.preedit else { continue };
                kept = selection_beside(preedit.span(text), state.composing_selection, selection(text));
                EditorInput::Text(preedit.text.as_str().into())
            }
            edit => edit,
        };
        match edit {
            EditorInput::Preedit { text: composing, .. } => {
                // The composing text is shown in place of the selection it starts over, which leaves the draft when the
                // composition ends, committed or cancelled.
                let old = state.preedit.as_ref();
                let (caret, anchor) = selection(text);
                let backwards = old.map_or(caret < anchor, |p| p.backwards);
                let replaced = old.map_or_else(|| caret.min(anchor)..caret.max(anchor), |p| p.replaced(text));
                if old.map_or("", |p| p.text.as_str()) != composing.as_ref() {
                    if old.is_none() {
                        // The widget's history stands still while text is composed (`text_edit::show`).
                        text_edit::add_undo(ctx, widget, text);
                        composed_from = Some(changes.len());
                    }
                    // What the text showed there: the marked text so far, or the selection the composition starts over.
                    let shown = old.map_or(replaced.len(), |p| p.text.chars().count());
                    let change = Splice::replacement(replaced.start, shown, composing.chars().count());
                    changes.push(change);
                    if old.is_none() && !replaced.is_empty() {
                        text_edit::select(ctx, widget, replaced.start, replaced.start);
                    }
                    state.composing_selection = state
                        .composing_selection
                        .filter(|saved| saved.matches_draft(selection(text)))
                        .and_then(|saved| saved.after_preedit_replacement(change));
                    text_edit::discard_display_cursor(ctx, widget);
                }
                cleared = None;
                if composing.is_empty() {
                    if !replaced.is_empty() && old.is_some() {
                        let over = text.chars().skip(replaced.start).take(replaced.len()).collect();
                        cleared = Some((over, replaced.start, backwards));
                    }
                    changed |= state.preedit.take().is_some_and(|preedit| drop_replaced(ctx, &preedit, text, widget));
                } else {
                    state.preedit =
                        Some(Preedit { at: replaced.start, over: replaced.len(), backwards, draft: text.clone(), text: composing.to_string() });
                }
            }
            EditorInput::ImeCommit => {}
            EditorInput::Text(typed) => {
                let first_change = changes.len();
                let composed_from = composed_from.take();
                let cleared = cleared.take();
                let preedit = state.preedit.take();
                let end = text.chars().count();
                let at = preedit.as_ref().map(|p| p.replaced(text)).map_or_else(|| selection(text), |replaced| (replaced.start, replaced.end));
                let (lo, hi) = (at.0.min(at.1).min(end), at.0.max(at.1).min(end));
                let removed = preedit.as_ref().map_or(hi - lo, |p| p.text.chars().count());
                if let Some(accepted) = room.accept(ctx, text, lo..hi, &typed) {
                    let inserted = accepted.chars().count();
                    match preedit.as_ref().map(|p| p.text.as_str()) {
                        // The composing text shown is committed as it stands.
                        Some(marked) if marked == &*accepted => {}
                        // An identical commit cut by a limit keeps its displayed prefix. Only the removed suffix shifts
                        // reported selections, including selections inside that retained prefix.
                        Some(marked) if marked == &*typed && marked.starts_with(&*accepted) => {
                            changes.push(Splice::replacement(lo + inserted, removed.saturating_sub(inserted), 0));
                        }
                        _ => changes.push(Splice::replacement(lo, removed, inserted)),
                    }
                    replace_selection(ctx, widget, text, (lo, hi), &accepted);
                } else if let Some(preedit) = &preedit {
                    let (caret, anchor) = if preedit.backwards { (lo, hi) } else { (hi, lo) };
                    text_edit::select(ctx, widget, anchor, caret);
                    match composed_from.filter(|_| kept.is_none()) {
                        // The composition came and went here and leaves no change: a selection reported for the
                        // characters it was shown in place of keeps them selected.
                        Some(from) => changes.truncate(from),
                        None => changes.push(Splice::replacement(lo, removed, hi - lo)),
                    }
                } else if let Some((over, start, backwards)) = cleared {
                    let (at, end) = (byte_of(text, start), start + over.chars().count());
                    text.insert_str(at, &over);
                    let (caret, anchor) = if backwards { (start, end) } else { (end, start) };
                    text_edit::select(ctx, widget, anchor, caret);
                    match composed_from {
                        Some(from) => changes.truncate(from),
                        None => changes.push(Splice::replacement(start, 0, end - start)),
                    }
                }
                if let Some((caret, anchor)) = kept {
                    let (anchor, caret) = Splice::selection(&changes[first_change..], anchor, caret);
                    text_edit::select(ctx, widget, anchor, caret);
                }
                changed = true;
            }
            // The input method deletes around the caret, or around the marked text while it composes: the characters the
            // reported range covers whole, before the selection's start and after its end. The selection and the
            // marked text keep their place in what is left.
            EditorInput::DeleteSurrounding { before, after, unit, .. } => {
                let (caret, anchor) = selection(text);
                let (lo, hi) = state.preedit.as_ref().map_or((caret.min(anchor), caret.max(anchor)), |p| {
                    let replaced = p.replaced(text);
                    (replaced.start, replaced.end)
                });
                let (lo_byte, hi_byte) = (byte_of(text, lo), byte_of(text, hi));
                let gone_before = unit.chars_before(before, &text[..lo_byte]);
                let gone_after = unit.chars_after(after, &text[hi_byte..]);
                if gone_before + gone_after == 0 {
                    continue;
                }
                let saved = state.composing_selection.filter(|saved| {
                    state.preedit.as_ref().is_some_and(|preedit| saved.span == preedit.span(text)) && saved.matches_draft((caret, anchor))
                });
                composed_from = None;
                cleared = None;
                let first_change = changes.len();
                // The input method deletes two stretches, not one: `[lo - gone_before, lo)` before the selection and
                // `[hi, hi + gone_after)` after it. The characters between the stretches remain selected.
                let (before_from, after_to) = (lo - gone_before, hi + gone_after);
                let end = byte_of(text, after_to);
                text.replace_range(hi_byte..end, "");
                let start = byte_of(text, before_from);
                text.replace_range(start..lo_byte, "");
                // A place in the text moves through both stretches: one before them stays, one in a stretch lands where
                // that stretch began, and one beyond them loses the characters taken. A place from `lo` to `hi`
                // shifts by the deletion before it, keeping the selection and marked text over the same characters.
                let shift = |at: usize| {
                    if at <= before_from {
                        at
                    } else if at < lo {
                        before_from
                    } else if at <= hi {
                        at - gone_before
                    } else if at < after_to {
                        hi - gone_before
                    } else {
                        at - (gone_before + gone_after)
                    }
                };
                if let Some(preedit) = &mut state.preedit {
                    (preedit.at, preedit.over) = (shift(lo), hi - lo);
                    preedit.draft.clone_from(text);
                }
                text_edit::select(ctx, widget, shift(anchor), shift(caret));
                if gone_before > 0 {
                    changes.push(Splice::replacement(before_from, gone_before, 0));
                }
                if gone_after > 0 {
                    let after = state.preedit.as_ref().map_or_else(|| shift(hi), |preedit| shift(lo) + preedit.text.chars().count());
                    changes.push(Splice::replacement(after, gone_after, 0));
                }
                state.composing_selection = saved.map(|mut saved| {
                    // These splices use displayed coordinates, so endpoints inside the marked text keep their offsets.
                    (saved.anchor, saved.caret) = Splice::selection(&changes[first_change..], saved.anchor, saved.caret);
                    saved.span.start = shift(saved.span.start);
                    saved
                });
                changed = true;
            }
            _ => {}
        }
    }
    changed
}

/// Applies `edits` of the input method to the draft and adds what they change to the mapping from the text AccessKit
/// reported; returns whether the draft changed.
fn apply_reported_ime(input: &AdapterIn<'_>, state: &mut TextState, text: &mut String, widget: Id, edits: Vec<EditorInput>) -> bool {
    if edits.is_empty() {
        return false;
    }
    let report = crate::runtime::access::text::reported(input.ctx, crate::runtime::egui::access::node_key(input.id));
    let before = report.as_ref().map(|_| displayed_text(text, state.preedit.as_ref()));
    let mut splices = Vec::new();
    let changed = apply_ime(input.ctx, state, text, widget, edits, &Room::new(input.options, input.filter_draft), &mut splices);
    if let (Some(report), Some(before)) = (report, before)
        && !splices.is_empty()
    {
        let after = displayed_text(text, state.preedit.as_ref());
        record_access_splices(state, &report, &before, &after, &splices);
    }
    changed
}

/// Ends a running composition with its text kept as typed, as leaving the field does, and has the input method drop it;
/// returns whether one was running.
fn settle_composition(input: &AdapterIn<'_>, state: &mut TextState, text: &mut String, widget: Id) -> bool {
    if state.preedit.is_none() {
        return false;
    }
    apply_reported_ime(input, state, text, widget, vec![EditorInput::EndComposition]);
    ime::request_interrupt(input.ctx, widget);
    true
}

/// Puts the first text typed while a composition runs in the place of its marked text, which ends the composition; the
/// web host can end one that way, with an empty commit in a later frame. Later typed text of the pass stays for the
/// widget. Returns whether there was such a text.
fn type_over_marked(input: &AdapterIn<'_>, state: &mut TextState, text: &mut String, widget: Id) -> bool {
    if input.read_only || state.preedit.is_none() {
        return false;
    }
    let Some(typed) = egui_input::take_typed(input.ctx) else { return false };
    let insert = EditorInput::Text(Arc::from(&*entered(&typed, input.options)));
    apply_reported_ime(input, state, text, widget, vec![insert]);
    ime::end_by_typing(input.ctx, widget, typed);
    true
}

/// Applies the IME engine's edits and this pass's edit commands to the draft; returns whether the text changed. A
/// host's line part leaves a paste that holds a line break to its host, in `line_break`.
fn apply(input: &mut AdapterIn<'_>, state: &mut TextState, text: &mut String, widget: Id, line_break: &mut Option<LineBreak>) -> bool {
    let ctx = input.ctx;
    let mut changed = false;
    let selection = |text: &str| text_edit::selection(ctx, widget).unwrap_or((text.chars().count(), text.chars().count()));
    if let Some(preedit) = ime::take_leaving(ctx, widget).filter(|preedit| !preedit.is_empty() && !input.read_only) {
        let end = text.chars().count();
        let at = state.preedit.take().map_or(end..end, |p| p.replaced(text));
        enter_over(ctx, widget, text, (at.start, at.end), &preedit, &Room::new(input.options, input.filter_draft));
        changed = true;
    }
    let mut edits = ime::take(ctx, widget, input.read_only);
    if input.read_only {
        // `ime::take` interrupted a composition the field was in: the field shows its value again.
        state.preedit = None;
    }
    state.ime_this_pass = edits.iter().any(|edit| matches!(edit, EditorInput::Preedit { .. } | EditorInput::ImeCommit | EditorInput::EndComposition));
    if let Some(insert) = &input.options.replace_selection {
        if state.preedit.is_some() {
            // The replacement ends the running composition, whose last edits these are.
            apply_reported_ime(input, state, text, widget, std::mem::take(&mut edits));
            settle_composition(input, state, text, widget);
        }
        let over = selection(text);
        enter_over(ctx, widget, text, over, insert, &Room::new(input.options, input.filter_draft));
        changed = true;
    }
    // The part had the focus when these arrived, also where a press of the pass has moved it on since.
    changed |= apply_reported_ime(input, state, text, widget, edits);
    if ime::take_typed_twice(ctx, widget) {
        // The commit has entered this text, or the field has refused it.
        let _ = egui_input::take_typed(ctx);
    }
    if !input.focused {
        return changed;
    }
    changed |= type_over_marked(input, state, text, widget);
    if input.press.is_some() {
        // The press moves the caret, and the widget has the platform end the composition without a word of what becomes
        // of its text.
        changed |= settle_composition(input, state, text, widget);
    }
    while let Some((command, origin)) = input.intents.take_edit_from() {
        if input.read_only && !EditorInput::Edit(command).is_read_only_safe() {
            continue;
        }
        match command {
            // Composing text is the last thing done to the text. Undo takes back that alone: the composition ends, and the
            // characters it was shown in place of are back, selected. Redo has nothing after it to bring back.
            EditCommand::Undo if let Some(preedit) = state.preedit.take() => {
                let replaced = preedit.replaced(text);
                text_edit::select(ctx, widget, replaced.start, replaced.end);
                ime::request_interrupt(ctx, widget);
                continue;
            }
            EditCommand::Redo if state.preedit.is_some() => continue,
            EditCommand::Copy => {}
            // The others act on the text as shown, so the composition ends first.
            _ => changed |= settle_composition(input, state, text, widget),
        }
        match command {
            EditCommand::SelectAll | EditCommand::Copy => select_or_copy(ctx, widget, text, command),
            EditCommand::Cut => {
                let (a, b) = selection(text);
                if a != b {
                    let (lo, hi) = (a.min(b), a.max(b));
                    clipboard::copy_text(ctx, text[byte_of(text, lo)..byte_of(text, hi)].to_owned());
                    let before = text.clone();
                    replace_selection(ctx, widget, text, (lo, hi), "");
                    record_access_edits(ctx, input.id, state, &before, text, &[(lo, hi - lo, 0)]);
                    changed = true;
                }
            }
            EditCommand::Delete => {
                let (a, b) = selection(text);
                if a != b {
                    replace_selection(ctx, widget, text, (a.min(b), a.max(b)), "");
                    changed = true;
                }
            }
            EditCommand::Paste => {
                if let Some(pasted) = keys::pasted_text(ctx, input.id) {
                    if host_breaks(input.options) && pasted.contains(['\n', '\r']) {
                        // A host's line part leaves a paste that holds a line break to its host.
                        let (a, b) = selection(text);
                        let selection = byte_of(text, a.min(b))..byte_of(text, a.max(b));
                        *line_break = Some(LineBreak::Paste { text: pasted.to_string(), selection });
                        continue;
                    }
                    let pasted = entered(&pasted, input.options);
                    let (range, pasted) = if input.options.whole_paste.as_ref().is_some_and(|whole| whole(&pasted)) {
                        ((0, text.chars().count()), pasted.trim().to_owned())
                    } else {
                        let pasted = if input.options.multiline() { pasted.to_string() } else { pasted.replace(['\n', '\r'], " ") };
                        (selection(text), pasted)
                    };
                    paste(input, state, text, widget, range, &pasted);
                    changed = true;
                }
            }
            EditCommand::Undo | EditCommand::Redo => {
                let redo = command == EditCommand::Redo;
                match text_edit::undo(ctx, widget, text, redo) {
                    Some(previous) => {
                        *text = previous;
                        changed = true;
                    }
                    None => commands::fall_through(ctx, command, None, origin),
                }
            }
            _ => {}
        }
    }
    changed
}

/// Select All or Copy on the text widget `widget` showing `text`: the edit commands read-only text takes. A Cut that
/// reaches it copies, as read-only text removes nothing.
pub(crate) fn select_or_copy(ctx: &Context, widget: Id, text: &str, command: EditCommand) {
    match command {
        EditCommand::SelectAll => text_edit::select(ctx, widget, 0, text.chars().count()),
        EditCommand::Copy | EditCommand::Cut => {
            let Some((a, b)) = text_edit::selection(ctx, widget).filter(|(a, b)| a != b) else { return };
            let (lo, hi) = (a.min(b), a.max(b));
            clipboard::copy_text(ctx, text[byte_of(text, lo)..byte_of(text, hi)].to_owned());
        }
        _ => {}
    }
}

/// The selection of the text widget `id` as character indices, `(caret, anchor)`.
pub(crate) fn selection(ctx: &Context, id: Id) -> Option<(usize, usize)> {
    text_edit::selection(ctx, id)
}

/// Sets the selection of the text widget `id`: `anchor` and `caret` are character indices.
pub(crate) fn select(ctx: &Context, id: Id, anchor: usize, caret: usize) {
    text_edit::select(ctx, id, anchor, caret);
}

/// Selects characters in the text the part displays. While composing, keep the exact visual endpoints for drawing
/// and put their draft offsets into the widget for any edits the part applies before drawing.
pub(crate) fn select_displayed(ctx: &Context, state: &mut TextState, widget: Id, shown: &str, anchor: usize, caret: usize) {
    let Some(span) = state.preedit.as_ref().map(|preedit| preedit.span(state.draft.as_deref().unwrap_or(shown))) else {
        select(ctx, widget, anchor, caret);
        return;
    };
    state.composing_selection = Some(ComposingSelection { span, caret, anchor });
    select(ctx, widget, span.draft_at(anchor), span.draft_at(caret));
}

fn place_composing_selection(ctx: &Context, widget: Id, display: &str, span: CompositionSpan, kept: Option<ComposingSelection>) {
    text_edit::place_display_selection(ctx, widget, display, |selection| selection_shown(span, kept, selection));
}

/// The draft's `selection`, `(caret, anchor)`, in the text shown with `span` composed in it, and whether it is `kept`, the
/// one shown before over the same composition. A range that is not was of other text, which the app has replaced: what
/// stands there now was never selected, so the caret goes to the composing text.
fn selection_shown(span: CompositionSpan, kept: Option<ComposingSelection>, selection: (usize, usize)) -> ((usize, usize), bool) {
    let kept = kept.filter(|kept| kept.span == span && kept.matches_draft(selection));
    let at = |end: usize| span.display_at(if selection.0 == selection.1 { end } else { span.start });
    kept.map_or_else(|| ((at(selection.0), at(selection.1)), false), |kept| ((kept.caret, kept.anchor), true))
}

/// What is selected in the text shown while composing, `(caret, anchor)`, when an AccessKit request or a key moved the
/// selection there since the composition started: it stays on its characters as the composition ends with its text kept.
/// `None` for a caret at the composing text, which goes behind it.
fn selection_beside(span: CompositionSpan, kept: Option<ComposingSelection>, selection: (usize, usize)) -> Option<(usize, usize)> {
    let ((caret, anchor), _) = selection_shown(span, kept, selection);
    (caret != anchor || !(span.start..=span.start + span.len).contains(&caret)).then_some((caret, anchor))
}

/// Takes the typed characters the codec's `takes_key` refuses out of this pass's input before the widget sees them,
/// when the part asks for it (`TextOptions::refuse_keys`). The keys go silently: the pass is not refused, so the app
/// plays no alert (photocraft#17610 measured none). A composition and a paste keep their text.
fn refuse_keys(ctx: &Context, input: &AdapterIn<'_>, composing: bool) {
    if input.focused && !input.read_only && input.options.refuse_keys && !composing {
        let _ = egui_input::take_refused(ctx, input.takes_key);
    }
}

/// `TextOptions::arrows_from_end`: before the widget reads a plain Left or Right, a selection of the whole text
/// collapses to its end.
fn arrows_from_end(ctx: &Context, widget: Id, len: usize) {
    let arrow = egui_input::plain_horizontal_arrow_pressed(ctx);
    let whole = selection(ctx, widget).is_some_and(|(caret, anchor)| caret.min(anchor) == 0 && caret.max(anchor) == len);
    if arrow && len > 0 && whole {
        select(ctx, widget, len, len);
    }
}

/// Rewrites plain Page keys as Command+Up / Command+Down before the widget runs, preserving their order among the
/// pass's other caret keys. Takes the matching moves so they do not also scroll the body around the field.
fn page_keys(ctx: &Context, intents: &mut Intents) {
    egui_input::translate_plain_pages_to_text_bounds(ctx);
    while intents.take_move_where(|mv, mods| mods == MoveMods::PLAIN && matches!(mv, NavMove::PageUp | NavMove::PageDown)).is_some() {}
}

/// Whether a Page on this part moves its caret: a focused multiline field with no list, completion, step value or
/// live composition. The Page's own event decides whether it is plain; every other part keeps its own behavior.
fn pages_move_caret(input: &AdapterIn<'_>, state: &TextState, multiline: bool) -> bool {
    input.focused && multiline && state.preedit.is_none() && !input.list_open && !state.completions.open && !input.options.steps_value
}

/// A secondary press inside the selection keeps it for the edit menu it opens: egui's widget moves the caret to
/// any press, so the selection from before the press is put back once the widget has run.
fn restore_kept_selection(ctx: &Context, widget: Id, kept: Option<(usize, usize)>) {
    let Some((caret, anchor)) = kept else { return };
    if selection(ctx, widget).is_some_and(|(at, _)| (caret.min(anchor)..=caret.max(anchor)).contains(&at)) {
        select(ctx, widget, anchor, caret);
    }
}

/// The modifiers held in this pass, which are the Enter press's.
fn held_mods(ctx: &Context) -> Mods {
    let os = crate::runtime::windows::os_of(ctx);
    ctx.input(|input| Mods::from_egui(&input.modifiers, os))
}

/// The point of `rect` nearest `at`; the edges of a text rect that a wider padding turned inside out hold nothing.
fn nearest(rect: Rect, at: Pos2) -> Pos2 {
    at.clamp(rect.min, rect.max.max(rect.min))
}

/// After egui's text edit ran: a focused widget keeps the runtime's rule that egui never surrenders its focus (egui's
/// text edit asks for the focus again on its own click, which hands its surrender back to the app's rule, so a click in
/// the field's padding would take the focus the runtime keeps, 8.3), and a primary press in the room around the text (the
/// field's padding) on a field that was focused (`placing`) places the caret at the nearest character, as a press on the
/// text would: egui's widget takes only presses on itself.
fn keep_focus_and_place_caret(ctx: &Context, widget: Id, input: &AdapterIn<'_>, shown: &text_edit::Shown, placing: bool) {
    if !shown.focused {
        return;
    }
    crate::runtime::egui::focus::hold(ctx, widget);
    if let Some(at) = input.press.filter(|at| !input.rect.contains(*at))
        && placing
    {
        let near = nearest(input.rect, at);
        let caret = shown.galley.cursor_from_pos(near - shown.galley_pos).index.0;
        // Shift extends the selection from its anchor, as it does on the text: only a plain press moves the anchor too.
        let anchor = match selection(ctx, widget).filter(|_| held_mods(ctx).shift) {
            Some((_, anchor)) => anchor,
            None => caret,
        };
        select(ctx, widget, anchor, caret);
    }
}

/// Puts the caret of a focused part at `input.caret_at`, the click that brought the focus to a part that keeps a clicked
/// caret (`TextOptions::pointer_caret_on_focus`) while the press itself went to its component or the room around the text.
fn place_clicked_caret(ctx: &Context, widget: Id, input: &AdapterIn<'_>, shown: &text_edit::Shown) {
    if let Some(at) = input.caret_at.filter(|_| shown.focused) {
        let near = nearest(input.rect, at);
        let caret = shown.galley.cursor_from_pos(near - shown.galley_pos).index.0;
        select(ctx, widget, caret, caret);
    }
}

/// Selects by `input.drag_select` before this pass's edits and keys apply, on the line last pass painted over `text`: text
/// typed in the frame of the drag's last move then replaces what the pointer passed. Returns `false` with no such line.
fn drag_before_edits(ctx: &Context, widget: Id, state: &mut TextState, input: &AdapterIn<'_>, text: &str) -> bool {
    if input.drag_select.is_none() {
        state.drag = None;
    }
    let line = state.drag.as_mut().and_then(|drag| drag.line.take());
    let Some((galley, offset)) = line.filter(|(galley, _)| input.focused && state.preedit.is_none() && galley.text() == text) else {
        return false;
    };
    select_dragged(ctx, widget, state, input, &galley, input.rect.min + offset);
    true
}

/// Puts the caret at the character `input.drag_select` went down at, then selects from it to the one under the pointer, on
/// the line `galley` at `galley_pos`. Once the selection changed otherwise (typing replaced it, a key moved it), it stays
/// until the pointer moves on.
fn select_dragged(ctx: &Context, widget: Id, state: &mut TextState, input: &AdapterIn<'_>, galley: &egui::Galley, galley_pos: Pos2) {
    let Some((from, to)) = input.drag_select else { return };
    let drag = state.drag.get_or_insert_default();
    let now = selection(ctx, widget);
    let moved_on = drag.reached.is_none_or(|(at, left)| to != Some(at) || now == Some(left));
    if (to.is_none() && drag.anchor.is_some()) || !moved_on {
        return;
    }
    let char_at = |at: Pos2| galley.cursor_from_pos(at - galley_pos).index.0;
    let rect = input.rect;
    let anchor = *drag.anchor.get_or_insert_with(|| char_at(nearest(rect, from)));
    // Past the field's left or right edge the drag reaches the characters that do not show.
    let caret = to.map_or(anchor, |to| char_at(Pos2::new(to.x, nearest(rect, to).y)));
    drag.reached = to.map(|to| (to, (caret, anchor)));
    if now != Some((caret, anchor)) {
        select(ctx, widget, anchor, caret);
        // The line may scroll to the new caret, under a pointer that rests.
        crate::runtime::egui::repaint::request(ctx);
    }
}

fn restore_held_selection(state: &mut TextState, input: &AdapterIn<'_>, widget: egui::Id) {
    let ctx = input.ctx;
    if input.keeps_selection {
        if state.held_selection.is_none() {
            state.held_selection = selection(ctx, widget);
        }
    } else if input.focused {
        if let Some((caret, anchor)) = state.held_selection.take() {
            select(ctx, widget, anchor, caret);
        }
    } else if !state.focused {
        // The menu closed a pass ago and the focus went elsewhere: nothing comes back to the held selection.
        state.held_selection = None;
    }
}

/// Applies the field and dialog Escape rules before the widget consumes input.
fn handle_escape(state: &mut TextState, input: &mut AdapterIn<'_>, base: &str, widget: egui::Id, focused_before: bool) {
    let ctx = input.ctx;
    // A clearing field takes Escape while it shows text, with or without a draft, and passes it on once it is empty:
    // a list open on it (a search box's results) then gets the Escape that finds the field empty and closes.
    // A draft in a dialog whose Escape closes it does not take the Escape: the one Escape cancels the dialog and
    // the typing with it (Word, and the old apps). Outside dialogs Escape reverts the draft first. In any modal dialog
    // a draft leaves Escape to the dialog's Cancel, which discards it with the dialog's other edits. A field that keeps
    // its text on Escape takes every Escape while editable and hands it on after committing (`keep_on_escape`).
    let clear = input.options.escape == EscapeRule::Clear;
    let keep = input.options.escape == EscapeRule::Keep;
    let keep_on_escape = input.options.keep_on_escape && !clear && input.enabled && !input.read_only;
    // A dialog whose fields Escape leaves first (`FocusPolicy::escape_leaves_fields`) leaves its fields' Escape to them.
    let dialog_leaves = focused_before && crate::runtime::focus::escape_leaves_dialog_fields(ctx);
    let closes_dialog = focused_before
        && !dialog_leaves
        && !keep_on_escape
        && state.preedit.is_none()
        && !clear
        && input.intents.untaken(&Intent::Cancel)
        && crate::runtime::focus::escape_closes_dialog(ctx);
    let dialog_escape = closes_dialog && state.draft.is_some();
    if dialog_escape {
        // The draft ends as for Escape (its typing is dropped), and the Escape stays for the dialog. A dialog that keeps
        // typing on Escape (`FocusPolicy::escape_keeps_typing`) commits the draft as leaving the field does.
        state.end = Some(if keep || crate::runtime::focus::escape_keeps_typing(ctx) { End::Blur } else { End::Escape });
    }
    let draft_takes = state.draft.is_some() && !dialog_escape && !(focused_before && keys::focus_in_modal_dialog(ctx));
    // With `RootEnv::escape_leaves_fields` a field takes Escape with nothing to revert too, and gives up the focus;
    // A dialog reached by Escape keeps the field's focus, whether modal or modeless. A dialog that opts in
    // (`FocusPolicy::escape_leaves_fields`) has its fields leave on Escape whatever the root says.
    let in_closing_dialog = focused_before && !dialog_leaves && crate::runtime::focus::escape_reaches_dialog(ctx);
    let leaves = !clear
        && !in_closing_dialog
        && (dialog_leaves
            || keep
            || input.options.enter_leaves
            || (input.escape_leaves && input.enabled && !input.read_only && state.preedit.is_none())
            || crate::runtime::env::Env::of(input.ui).escape_leaves_fields);
    // A part that restores its value on Escape takes Escape with nothing typed too (after steps), and leaves.
    let restores = input.options.restore_on_escape && !clear && !keep && !keep_on_escape && !in_closing_dialog && input.enabled && !input.read_only;
    state.escape_restores = restores;
    let leaves = leaves || restores;
    let takes_escape =
        keep_on_escape || if clear { !base.is_empty() || state.preedit.is_some() } else { draft_takes || state.preedit.is_some() || leaves };
    let list_first = input.list_open && !clear;
    // An opted-in field (`text_escape_leaves`) leaves the Escape to its open list, which closes on it, and gives up the
    // focus on the same press, dropping its typing (committing it under `EscapeRule::Keep`).
    if list_first
        && input.escape_leaves
        && input.enabled
        && !input.read_only
        && !in_closing_dialog
        && focused_before
        && !state.completions.open
        && state.preedit.is_none()
        && input.intents.untaken(&Intent::Cancel)
    {
        if state.draft.is_some() {
            state.end = Some(if keep { End::Blur } else { End::Escape });
        }
        crate::runtime::focus::apply(ctx, vec![crate::runtime::focus::Act::Surrender(widget)]);
    }
    if focused_before && takes_escape && !state.completions.open && !list_first && input.intents.take(Intent::Cancel) {
        // Escape over a composition alone ends the composition and leaves the text.
        if state.draft.is_some() || state.preedit.is_none() {
            state.end = Some(if keep { End::Blur } else { End::Escape });
            if leaves {
                crate::runtime::focus::apply(ctx, vec![crate::runtime::focus::Act::Surrender(widget)]);
            }
        }
        state.preedit = None;
    }
}

/// Whether this pass edits the text of a part that does not have the focus, which then shows the value's own text: the
/// host replaces its selection or puts a draft in, or a composition ends.
pub(crate) fn edits_idle(ctx: &Context, widget: Id, state: &TextState, options: &TextOptions) -> bool {
    options.replace_selection.is_some() || state.change.is_some() || state.preedit.is_some() || ime::waits_for(ctx, widget)
}

/// Runs the text widget for one pass.
pub(crate) fn run(state: &mut TextState, mut input: AdapterIn<'_>) -> AdapterOut {
    let (ctx, widget) = (input.ctx, text_id(input.id, input.key));
    let focused_before = input.focused;
    restore_held_selection(state, &input, widget);
    // An idle part shows its resting text, if it has one; focus (or the edit menu holding it) and any draft show the
    // value's own text. A pass that edits an idle part's text (the host replacing its selection or putting a draft in, or
    // the end of a composition the focus left) edits the value's own text, not the resting text drawn in its place.
    let resting = input.options.resting.as_deref().filter(|_| !input.focused && !input.held && !edits_idle(ctx, widget, state, input.options));
    let mut base =
        state.draft.clone().or_else(|| state.normalised.take()).or_else(|| resting.map(str::to_owned)).unwrap_or_else(|| input.shown.to_owned());
    // A cleared history starts at the text this pass begins with, so a paste or a typed text applied below, before the
    // widget first records a step, is still a step Undo takes back. Resting text is not the value's, so the history
    // waits for a pass that shows the value's own text.
    if state.seed_history && resting.is_none() {
        state.seed_history = false;
        text_edit::seed_history(ctx, widget, &base);
    }
    // A part that reports Up and Down keeps them (`keys_of`) and takes the plain one from the pass's key intents; its
    // widget reads no vertical arrow (the filter below), so the caret stays where it was. The intents are this pass's
    // own input: a second pass of the frame has none to take.
    let up_down = (input.focused && reports_up_down(input.options) && state.preedit.is_none() && !input.read_only)
        .then(|| {
            input.intents.take_move_where(|mv, mods| {
                matches!(mv, NavMove::Up | NavMove::Down)
                    && !mods.extend
                    && !mods.lead
                    && !mods.fine
                    && matches!(mods.by, craft_behavior::Granularity::Unit)
            })
        })
        .flatten()
        .map(|(mv, _)| mv == NavMove::Up);
    let dragged = drag_before_edits(ctx, widget, state, &input, &base);
    enter_ime(ctx, widget, input.options);
    let mut line_break = None;
    let mut edited = apply(&mut input, state, &mut base, widget, &mut line_break);
    if let Some((range, insert)) = state.completions.take(&base) {
        let chars = |byte: usize| base.get(..byte).map_or_else(|| base.chars().count(), |head| head.chars().count());
        let selection = (chars(range.start), chars(range.end));
        enter_over(ctx, widget, &mut base, selection, &insert, &Room::new(input.options, input.filter_draft));
        edited = true;
    }
    match state.change.take() {
        Some(DraftChange::Text(text)) => {
            let all = (0, base.chars().count());
            enter_over(ctx, widget, &mut base, all, &text, &Room::new(input.options, input.filter_draft));
            edited = true;
        }
        Some(DraftChange::Revert) => state.end = Some(End::Revert),
        None => {}
    }
    handle_escape(state, &mut input, &base, widget, focused_before);
    let mut display = base.clone();
    let composition = state.preedit.as_ref().map(|preedit| preedit.span(&base));
    if composition.is_none() && state.composing_selection.take().is_some() {
        text_edit::discard_display_cursor(ctx, widget);
    }
    let preedit = state.preedit.as_ref().map(|p| {
        display = displayed_text(&base, Some(p));
        let at = byte_of(&display, p.replaced(&base).start);
        at..at + p.text.len()
    });
    if input.focused && input.options.arrows_from_end {
        arrows_from_end(ctx, widget, base.chars().count());
    }
    let separated = input.focused && !input.read_only && state.preedit.is_none() && egui_input::take_separator(ctx, input.options.commit_on);
    // A composition that starts or ends in this pass may deliver its text as a typed text (the web host can): that text
    // is composed, so it is kept whole.
    refuse_keys(ctx, &input, state.preedit.is_some() || state.ime_this_pass);
    // The part keeps Tab (`keys_of`), so the focus service left it here; it is taken before the widget would insert it.
    // Shift+Tab is `Some(false)` from the take itself, never read from held modifiers. The take reads the frame's
    // events, which only its first pass carries, so a second pass takes no Tab.
    let mut tab = None;
    if input.focused && state.preedit.is_none() {
        match input.options.tab {
            TabKey::Rewrites if !input.read_only && state.draft.is_some() => {
                if egui_input::take_tab(ctx).is_some() {
                    state.end = Some(End::Rewrite { refuses: true });
                }
            }
            TabKey::Reports => tab = egui_input::take_tab(ctx),
            _ => {}
        }
    }
    // A host's line part takes Enter, and Backspace at the start with nothing selected, before the widget reads them:
    // the host splits or joins the lines, so the widget neither commits nor loses focus. As for Tab, the take reads
    // the frame's events, which only its first pass carries, so a second pass reports no break.
    if host_breaks(input.options) && input.focused && !input.read_only && state.preedit.is_none() && line_break.is_none() {
        let held = selection(ctx, widget);
        if egui_input::take_line_key(ctx, egui::Key::Enter) {
            let caret = held.map_or_else(|| base.chars().count(), |(caret, _)| caret);
            line_break = Some(LineBreak::Split { at: byte_of(&base, caret) });
        } else if held.map_or(base.is_empty(), |(caret, anchor)| caret == 0 && anchor == 0) && egui_input::take_line_key(ctx, egui::Key::Backspace) {
            line_break = Some(LineBreak::JoinPrevious);
        }
    }
    let env = crate::runtime::env::Env::of(input.ui);
    let multiline = input.options.multiline();
    let scroll = if multiline { scroll_before(ctx, widget) } else { 0.0 };
    // `KeepKeys::Tab` sets both arrow flags false, but the caret of a part that keeps Tab still takes Left and Right,
    // and a multi-line one's Up and Down too. BlockArrows already has them true.
    let mut filter = egui_focus::event_filter(input.keys.keep, false);
    filter.horizontal_arrows |= multiline || filter.tab;
    filter.vertical_arrows |= multiline;
    // A part that reports Up and Down keeps them for the report, not for its caret: its widget never reads them, or
    // the widget's single line would take Up and Down to its start and end.
    filter.vertical_arrows &= !reports_up_down(input.options);
    // A single line sits on the baseline of its control's line, whatever its face: a number field's mono digits on
    // the body text's. A text whose size is the caller's own is centred on the part instead: its row is taller than the
    // role's, so the role's baseline would lift the row and its clip out of the top of the part.
    let baseline = (!input.options.multiline() && input.options.size.is_none()).then(|| {
        let text_env = super::text::TextEnv { tokens: &env.tokens, direction: env.direction, ink: input.ink, fonts: crate::fonts::stack_facts(ctx) };
        super::text::line_baseline(ctx, &text_env, input.options.role, input.options.scale, input.rect.center().y)
    });
    let before_widget = display.clone();
    // A single line no one was editing: no focus last pass, no draft, composition, edit or selection set this pass.
    let quiet = !multiline
        && !state.focused
        && !input.held
        && !input.keeps_selection
        && state.draft.is_none()
        && state.preedit.is_none()
        && state.end.is_none()
        && !edited
        && !input.selected;
    // A part with nothing going on is drawn without running egui's widget: quiet, no focus this pass, no press on it,
    // and no AccessKit nodes to build.
    let idle = quiet && !focused_before && input.press.is_none() && !crate::runtime::egui::access::builds_nodes(ctx);
    // A quiet line is cut where its options say; editing shows the whole text. Unlike `idle`, this holds while
    // AccessKit builds nodes, so a screen reader's user sees the same line as everyone else.
    // PLAN: the pass of a press on the text keeps the cut, though the review's gate leaves it out: the whole line,
    // not yet scrolled, would put the caret under the pointer near its start. The widget maps the caret it places on
    // the cut line to the same character of the whole text.
    let pressed_on_text = input.press.is_some_and(|at| input.rect.contains(at));
    let cut = (quiet && (!focused_before || pressed_on_text)).then_some(input.options.elide).filter(|wrap| super::text::cuts_line(*wrap));
    let cut_line = cut.map(|wrap| {
        move |job: &egui::text::LayoutJob, width: f32, rtl: bool, lay: &dyn Fn(egui::text::LayoutJob) -> Arc<egui::Galley>| {
            super::text::cut_line_job(job, wrap, width, rtl, lay)
        }
    });
    let edit = text_edit::Edit {
        id: widget,
        owner: input.id,
        rect: input.rect,
        text: &mut display,
        read_only: input.read_only,
        enabled: input.enabled,
        focusable: input.focusable,
        pointer: input.pointer,
        multiline: input.options.multiline(),
        password: input.options.mask,
        hint: input.placeholder,
        muted_hint: input.options.look != crate::style::FieldLook::Normal,
        mono: input.options.mono,
        tabular: input.options.tabular,
        inline_underline: input.inline_underline,
        role: input.options.role,
        size: input.options.size,
        weight: input.options.weight,
        scale: input.options.scale,
        font: input.options.font.as_ref(),
        line_spacing: input.options.line_spacing,
        top: input.options.top,
        ink: input.ink,
        filter,
        char_limit: input.options.limit,
        max_utf16_units: input.options.max_utf16_units,
        first_line: input.options.breaks == LineBreaks::FirstLine && !input.options.multiline(),
        preedit: preedit.clone(),
        rtl: input.rtl,
        centred: input.options.centred,
        end_aligned: input.options.end_aligned,
        caret_visible: input.caret_visible,
        underline: input.underline,
        galley: None,
        baseline,
        scroll,
        line_break: self::line_break(input.options.submit_key),
        colors: input.options.color_ranges.as_deref(),
        cut: cut_line.as_ref().map(|cut| cut as text_edit::LineCut<'_>),
        idle,
    };
    // A secondary press inside the selection keeps the selection for the edit menu it opens, as native fields do.
    let secondary = crate::runtime::pointer::frame_raw(ctx).press.is_some_and(|press| press.button == craft_behavior::PointerButton::Secondary);
    if let Some(span) = composition {
        place_composing_selection(ctx, widget, &before_widget, span, state.composing_selection);
    }
    let kept = selection(ctx, widget).filter(|(caret, anchor)| secondary && caret != anchor);
    // Page Up/Down move a multiline field's caret to the start/end, as the framework's own text editor does.
    // egui's TextEdit has no Page handler, so a plain Page is rewritten as Command+Up / Command+Down before the
    // widget runs; the widget's own caret handling then applies it in event order with the pass's other keys. A
    // list, a step field, a live composition, or a modified Page (which belongs to the app/framework) keeps its behavior.
    if pages_move_caret(&input, state, multiline) {
        page_keys(ctx, input.intents);
    }
    let shown = text_edit::show(input.ui, &env, edit);
    record_access_edits(ctx, input.id, state, &before_widget, &display, &shown.edits);
    crate::runtime::pointer::record_text_widget(ctx, widget, input.id);
    keep_focus_and_place_caret(ctx, widget, &input, &shown, focused_before && state.preedit.is_none());
    if !dragged {
        place_clicked_caret(ctx, widget, &input, &shown);
        if shown.focused && state.preedit.is_none() {
            select_dragged(ctx, widget, state, &input, &shown.galley, shown.galley_pos);
        }
    }
    if input.drag_select.is_some() {
        state.drag.get_or_insert_default().line = Some((shown.galley.clone(), shown.galley_pos - input.rect.min));
    }
    restore_kept_selection(ctx, widget, kept);
    // A single line keeps its caret in view through egui's own line offset; a multi-line part scrolls its text itself.
    // The caret is revealed only when it moved (against last pass's, `state.caret`), so a wheel that scrolled it out of
    // view stays where it put the text.
    if multiline {
        let moved = selection(ctx, widget).map(|(caret, _)| caret) != state.caret;
        let reveal = input.caret_placed || shown.changed || edited || moved;
        scroll_after(input.ui, widget, input.rect, &shown, scroll, reveal);
    }
    // egui's own IME output is dropped: the engine writes the pass's.
    if let Some(caret) = shown.caret.filter(|_| shown.focused) {
        ime::note_caret(ctx, widget, input.rect, caret, input.options.mask);
    }
    let typed = shown.changed && state.preedit.is_none();
    if typed || edited {
        state.draft = Some(if typed { display.clone() } else { base });
        state.dirty = true;
        state.caret_moved = input.now;
    }
    let selection = text_edit::selection(ctx, widget);
    state.composing_selection = match (composition, selection) {
        (Some(span), Some((caret, anchor))) => {
            let unchanged = (before_widget == display).then_some(before_widget);
            text_edit::project_draft_selection(ctx, widget, unchanged, |(caret, anchor)| (span.draft_at(caret), span.draft_at(anchor)));
            Some(ComposingSelection { span, caret, anchor })
        }
        _ => None,
    };
    let caret = selection.map(|(caret, _)| caret);
    if caret != state.caret {
        state.caret = caret;
        state.caret_moved = input.now;
    }
    let typing = shown.focused && state.preedit.is_none() && !input.read_only;
    let at = state.draft.as_deref().filter(|_| typing).map(|text| (text, caret.unwrap_or_else(|| text.chars().count())));
    state.completions.refresh(input.options.complete.as_deref(), at);
    // Apply the draft before the component steps. Fields with a popup can opt in without changing key routing:
    // Alt+Down arrives as Open, so it does not count as a value step.
    let key_steps = || {
        egui_input::step_key_pressed(ctx)
            && (!input.arrow_only_step_separator
                || input.intents.clone().take_move_where(|mv, _| matches!(mv, NavMove::Up | NavMove::Down)).is_some())
            && (input.options.steps_value
                || (input.options.commit_before_step
                    && input
                        .intents
                        .clone()
                        .take_move_where(|mv, _| matches!(mv, NavMove::Up | NavMove::Down | NavMove::PageUp | NavMove::PageDown))
                        .is_some())
                || (input.options.commit_before_arrow_step
                    && input.intents.clone().take_move_where(|mv, _| matches!(mv, NavMove::Up | NavMove::Down)).is_some()))
    };
    // On a part that opts in (`commit_before_step`), a wheel notch on the component applies the draft first too, as an
    // Arrow key does; the share with no scroll that ends a wheel run steps nothing and leaves the draft. Elsewhere the
    // wheel steps the applied value under an open draft (photocraft#17612).
    let wheel_steps = || {
        input.options.commit_before_step
            && wheel::peek(ctx, input.id).is_some_and(|share| share.scroll != egui::Vec2::ZERO || share.lines != egui::Vec2::ZERO)
    };
    // On a part that opts in, the other step sources apply the draft first as well: a press on a step part
    // (`step_parts`) and an AccessKit Increment or Decrement, the Forward or Back move no Left or Right key gave.
    let other_steps = || {
        input.options.commit_before_step
            && (input.step_press || {
                let mut intents = input.intents.clone();
                std::iter::from_fn(|| intents.take_keyed_move()).any(|(mv, _, keyed)| !keyed && matches!(mv, NavMove::Forward | NavMove::Back))
            })
    };
    // A field that steps its draft itself (`steps_draft`) keeps the draft unapplied under every step source.
    let stepped = shown.focused
        && !input.read_only
        && !input.options.steps_draft
        && !input.options.multiline()
        && state.preedit.is_none()
        && state.draft.is_some()
        && (key_steps() || wheel_steps() || other_steps());
    // `entered` is any Enter; which chord submits a multi-line text is decided here, from the held modifiers. Under
    // `Enter` the widget broke no line on a submitting chord (`text_edit::show` gives it Shift+Enter alone).
    let submit_key = input.options.submit_key;
    let submitted = (shown.entered && shown.focused).then(|| held_mods(ctx)).filter(|mods| {
        !input.options.multiline()
            || (input.options.submits
                && match submit_key {
                    SubmitKey::CommandEnter => mods.cmd,
                    SubmitKey::Enter => !mods.shift,
                })
    });
    if let Some(mods) = submitted {
        state.end = Some(End::Submit);
        state.submit_mods = mods;
        if input.options.multiline() {
            input.intents.take(Intent::SubmitForce);
        }
    } else if separated || (stepped && state.end.is_none()) {
        state.end = Some(End::Separator);
    } else if shown.lost_focus && !input.held && state.draft.is_some() && state.end.is_none() {
        state.end = Some(End::Blur);
    }
    state.focused = shown.focused || input.held;
    let full = display;
    // A cut line keeps the whole text as the layout's full text, which the field's access value reads.
    let layout = TextLayout::new(shown.galley, shown.elided, full);
    // The widget painted the line already, a cut one with a galley of its own (`text_edit::show`).
    super::text::note_full_text(ctx, &layout.galley, &layout);
    let baseline = (!layout.full().is_empty()).then_some(shown.galley_pos.y + layout.first_baseline);
    AdapterOut { layout, selection, focused: shown.focused, tab, up_down, clicked: shown.clicked, baseline, line_break, origin: shown.galley_pos }
}

/// What [`show_selectable`] shows: the read-only text of a selection part.
pub(crate) struct Selectable<'a> {
    /// The id of the selection widget.
    pub widget: Id,
    /// The component the widget's access node folds into.
    pub owner: Id,
    /// The room the text is painted in; a line wider than it is cut at its edge.
    pub rect: Rect,
    /// The laid-out text and the point it was placed at.
    pub layout: &'a TextLayout,
    pub at: Pos2,
    pub run: &'a crate::primitives::TextRun<'a>,
    pub enabled: bool,
    /// The component is enabled and not read-only: a primary click on the text activates it.
    pub can_activate: bool,
    /// The text colour.
    pub ink: egui::Color32,
}

/// Shows `text` as a read-only selectable widget over its painted lines: the selection behind the characters, the copy
/// command and the pointer's selecting, without a caret. Returns the primary click reported in this pass, if any.
pub(crate) fn show_selectable(ui: &mut Ui, text: Selectable<'_>) -> Option<crate::runtime::pointer::SelectionClick> {
    let Selectable { widget, owner, rect, layout, at, run, enabled, can_activate, ink } = text;
    let ctx = ui.ctx().clone();
    let multiline = run.wrap == crate::primitives::Wrap::Wrap;
    let keep = if multiline { KeepKeys::BlockArrows } else { KeepKeys::InlineArrows };
    let mut shown = layout.full().to_owned();
    let env = crate::runtime::env::Env::of(ui);
    // Keep the prelaid galley's origin in the scrolled content, but clip its paint and
    // hit region to the widget's room and the scroll viewport. A wrapped galley can
    // overflow the viewport vertically even when every line fits horizontally.
    let mut clip = rect.intersect(ui.clip_rect());
    if multiline && let Some(view) = env.lazy {
        let visible = crate::runtime::egui::areas::between_layers(&ctx, view.layer, ui.layer_id(), view.rect);
        clip = clip.intersect(visible);
    }
    let mut cut = (multiline || layout.size().x > rect.width()).then(|| {
        let mut cut = crate::runtime::egui::alloc::child(ui, egui::UiBuilder::new().max_rect(rect));
        cut.set_clip_rect(clip);
        cut
    });
    let selection_before = text_edit::selection(&ctx, widget);
    text_edit::show(
        cut.as_mut().unwrap_or(&mut *ui),
        &env,
        text_edit::Edit {
            id: widget,
            owner,
            rect: layout.galley.rect.translate(at.to_vec2()),
            text: &mut shown,
            read_only: true,
            enabled,
            focusable: enabled,
            pointer: true,
            multiline,
            password: false,
            hint: None,
            muted_hint: false,
            mono: false,
            tabular: false,
            inline_underline: false,
            role: run.role,
            size: None,
            weight: if run.spans.iter().all(|span| span.strong) { Some(crate::style::TextWeight::Semibold) } else { run.weight },
            scale: run.scale(),
            font: run.font.as_ref(),
            line_spacing: run.line_spacing,
            top: false,
            ink,
            filter: egui_focus::event_filter(keep, false),
            char_limit: None,
            max_utf16_units: None,
            first_line: false,
            preedit: None,
            rtl: false,
            centred: false,
            end_aligned: false,
            caret_visible: false,
            underline: 0.0,
            galley: Some(layout.galley.clone()),
            baseline: None,
            scroll: 0.0,
            line_break: line_break(SubmitKey::default()),
            colors: None,
            cut: None,
            idle: false,
        },
    );
    crate::runtime::pointer::record_text_widget(&ctx, widget, owner);
    if crate::runtime::egui::access::enabled(&ctx, widget) {
        crate::runtime::egui::access::fold_widget(&ctx, widget, owner);
    }
    let selection = text_edit::selection(&ctx, widget);
    crate::runtime::pointer::text_click(&ctx, widget, ui.layer_id(), can_activate, selection_before, selection)
}

/// The modifiers of the Enter chord that breaks the line under `submit_key`. egui inserts the line break itself before
/// the adapter sees the Enter, so the chord that submits must not be the one egui breaks the line on: under `Enter` the
/// line break is Shift+Enter and plain Enter reaches `entered` untaken.
fn line_break(submit_key: SubmitKey) -> egui::Modifiers {
    match submit_key {
        SubmitKey::Enter => egui::Modifiers::SHIFT,
        SubmitKey::CommandEnter => egui::Modifiers::NONE,
    }
}

/// Adds the widget's own typed `changes` (characters) to the mapping from the reported text; does nothing while a
/// composition is open.
fn record_access_edits(ctx: &egui::Context, owner: egui::Id, state: &mut TextState, before: &str, after: &str, changes: &[(usize, usize, usize)]) {
    if changes.is_empty() || state.preedit.is_some() {
        return;
    }
    let Some(report) = crate::runtime::access::text::reported(ctx, crate::runtime::egui::access::node_key(owner)) else { return };
    let changes: Vec<_> = changes.iter().map(|&(start, removed, inserted)| Splice::replacement(start, removed, inserted)).collect();
    record_access_splices(state, &report, before, after, &changes);
}

fn record_access_splices(state: &mut TextState, report: &Arc<crate::runtime::access::text::Report>, before: &str, after: &str, changes: &[Splice]) {
    let mut saved = state.access_edits.as_deref().cloned().unwrap_or_default();
    saved.record(report, before, after, changes);
    state.access_edits = Some(Arc::new(saved));
}

/// Deletes from the draft `text` the characters the composing text of the ended composition `preedit` was shown in place
/// of, and moves the selection of `widget` with the text after them. Returns whether there were any.
pub(crate) fn drop_replaced(ctx: &Context, preedit: &Preedit, text: &mut String, widget: Id) -> bool {
    let replaced = preedit.replaced(text);
    if replaced.is_empty() {
        return false;
    }
    text.replace_range(byte_of(text, replaced.start)..byte_of(text, replaced.end), "");
    if let Some((caret, anchor)) = text_edit::selection(ctx, widget) {
        let shift = |at: usize| if at > replaced.start { at.max(replaced.end) - replaced.len() } else { at };
        text_edit::select(ctx, widget, shift(anchor), shift(caret));
    }
    true
}

/// Selects again in `widget` the characters of the draft `text` the composing text of the ended composition `preedit` was
/// shown in place of, with the direction the composition started over, and returns them. The draft keeps them: what is
/// entered next replaces them, or leaves them selected when it is refused.
pub(crate) fn select_replaced(ctx: &Context, preedit: &Preedit, text: &str, widget: Id) -> std::ops::Range<usize> {
    let replaced = preedit.replaced(text);
    if !replaced.is_empty() {
        let (caret, anchor) = if preedit.backwards { (replaced.start, replaced.end) } else { (replaced.end, replaced.start) };
        text_edit::select(ctx, widget, anchor, caret);
    }
    replaced
}

/// The draft with the composing text at its place, instead of the characters it is shown in place of.
pub(crate) fn displayed_text(draft: &str, preedit: Option<&Preedit>) -> String {
    let mut display = draft.to_owned();
    if let Some(preedit) = preedit {
        let replaced = preedit.replaced(draft);
        display.replace_range(byte_of(draft, replaced.start)..byte_of(draft, replaced.end), &preedit.text);
    }
    display
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod tests {
    use super::{Arc, Context, Pos2, Rows, TextLayout, TextPos};
    use crate::testing::trial;

    #[trial]
    fn accessible_rows_reuse_geometry_until_text_layout_or_origin_changes() {
        let ctx = Context::default();
        let mut output = ctx.run_pass(Default::default(), |ctx| {
            let full = "First line\nمرحبا";
            let galley = |width| ctx.fonts_mut(|fonts| fonts.layout(full.to_owned(), egui::FontId::default(), egui::Color32::PLACEHOLDER, width));
            let layout = TextLayout::new(galley(f32::INFINITY), false, full.to_owned());
            let mut cached = None;
            let original = Rows::keep(&mut cached, &layout, Pos2::ZERO).lines.clone();
            let repeated = Rows::keep(&mut cached, &layout, Pos2::ZERO);
            assert!(Arc::ptr_eq(&original, &repeated.lines), "unchanged layout should reuse the same row geometry");
            assert_eq!(repeated.reported_text(), full);
            assert_eq!(repeated.reported_chars(TextPos::new(1, 'م'.len_utf8())), 12);

            let origin = Pos2::new(10.0, 24.0);
            let moved = Rows::keep(&mut cached, &layout, origin);
            assert_eq!(moved.lines[0].rect.min, original[0].rect.min + origin.to_vec2());

            let wrapped = TextLayout::new(galley(25.0), false, full.to_owned());
            let reflowed = Rows::keep(&mut cached, &wrapped, Pos2::ZERO);
            assert!(reflowed.lines.len() > original.len() && !Arc::ptr_eq(&original, &reflowed.lines));

            let replaced = TextLayout::new(layout.galley.clone(), true, "Changed source".to_owned());
            assert_eq!(Rows::keep(&mut cached, &replaced, Pos2::ZERO).reported_text(), "Changed source");
        });
        output.textures_delta.clear();
    }
}
