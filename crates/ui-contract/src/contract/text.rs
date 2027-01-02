//! The text part of the pipeline (18.2): `PartsCx::text` registers the part with its typing run, and step 8b runs the
//! text adapter, then the typing run over what the adapter recorded, and applies the run's events through `Cx`.
//!
//! Selection parts are read-only text with no typing run, any number per component: `PartsCx::selectable_text`
//! declares one and its press-only stop, step 8b gives the focused one Select All and Copy, and
//! `PaintUi::selectable_text` shows it, so it paints in the state's colours.

use super::cx::{Cx, CxCore, PartsCx, RecordedText, gesture_key};
use super::{Component, Edit as _, EscapeEdit, Focus as _, Overlays as _, ValueOf};
use crate::primitives::text_adapter::{self as adapter, End, TextState};
use crate::primitives::{TextKey, TextOptions, TextOutcome, TextRun, Wrap};
use crate::runtime::access::text::{self as text_access, AccessSource, Splice};
use crate::runtime::env::ScrubDrags;
use crate::runtime::focus::{EditSet, KeepKeys, KeyUse};
use crate::runtime::frame::{PerViewport, Stamped, Stored};
use crate::runtime::keys;
use crate::runtime::memory::{MemoryStage, sub};
use crate::runtime::motion::Animate as _;
use crate::runtime::text_budget::utf16_insert;
use craft_behavior::{
    CancelReason, Caret, Codec, EditCommand, EditEvent, EditRun, Ended, EscapeRule, Escaped, Gesture, Mixed, NotAValue, PartKey, PartRef, PressPhase,
    Typed, TypingRun,
};
use craft_keymap::Mods;
use egui::{Rect, Ui};
use std::any::Any;
use std::sync::Arc;

/// The popup name of a text part's edit menu: step 8b registers it for every text part, and the text control opens
/// and shows it from its `overlay` hook.
pub const EDIT_MENU: &str = "edit";

/// The adapter state and the row responsible for its draft share the component's shown lifetime.
#[derive(Clone, Default)]
struct TextMemory {
    text: TextState,
    owner: Option<egui::Id>,
    /// The part whose editor was shown last.
    part: Option<PartKey>,
}

/// Nested row owners exist only while their bodies run in this pass.
#[derive(Default)]
struct DraftOwners(Vec<egui::Id>);

impl Stored for DraftOwners {}

fn with_owners<R>(ctx: &egui::Context, f: impl FnOnce(&mut DraftOwners) -> R) -> R {
    let facts = crate::runtime::frame::facts(ctx);
    PerViewport::<Stamped<DraftOwners>>::with_pass(ctx, facts.viewport, facts.pass_nr, |owners, _| owners.0.clear(), f)
}

struct DraftOwnerGuard(egui::Context);

impl Drop for DraftOwnerGuard {
    fn drop(&mut self) {
        with_owners(&self.0, |owners| {
            owners.0.pop();
        });
    }
}

/// Attributes text registered inside `f` to `owner`; nested owners take precedence within their bodies. The pass-local
/// owner stack is restored when `f` returns, including an early return.
pub fn with_draft_owner<R>(ctx: &egui::Context, owner: egui::Id, f: impl FnOnce() -> R) -> R {
    if crate::runtime::measure::active(ctx) {
        return f();
    }
    with_owners(ctx, |owners| owners.0.push(owner));
    let _guard = DraftOwnerGuard(ctx.clone());
    f()
}

/// The id of the text adapter's state in the component's memory.
fn state_id(id: egui::Id) -> egui::Id {
    sub(id, "text_state")
}

/// Sets what an Escape puts back in a text part that restores the value it took the focus with
/// (`TextOptions::restore_on_escape`) around a scrub that focuses it. While the scrub is `running` that is nothing of
/// the part's own, so the Escape cancels the scrub; once it ended, the value the part shows in the next pass.
pub(super) fn scrub_sets_escape_value(core: &mut CxCore<'_>, running: bool) {
    core.memory.shown::<TextMemory>(state_id(core.id)).text.at_focus = running.then_some(None);
}

#[cfg(feature = "testing")]
pub(crate) fn access_history_sources(ctx: &egui::Context, id: egui::Id) -> usize {
    let state = MemoryStage::open_peek(ctx, id).recall::<TextMemory>(state_id(id)).text;
    state.access_edits.as_ref().map_or(0, |saved| saved.sources.len())
}

/// Has the text part of the component `id`, which keeps the focus, place its caret at the start of its next pass as it
/// does when focus arrives: with `select_on_focus` its text is selected again. The component has run in this pass.
/// The request does nothing when the focus is gone in that pass, a screen reader makes a selection in it, or a
/// composition is under way.
pub(crate) fn arrive_again(ctx: &egui::Context, id: egui::Id) {
    crate::runtime::memory::edit_shown::<TextMemory>(ctx, state_id(id), |memory| memory.text.arrive_again = true);
    crate::runtime::egui::repaint::request(ctx);
}

/// The selection the text part of the component `id` held when its edit menu took the focus, while the menu is open.
pub(crate) fn held_selection(memory: &mut MemoryStage, id: egui::Id) -> Option<(usize, usize)> {
    memory.shown::<TextMemory>(state_id(id)).text.held_selection
}

/// Whether the text part of the component `id` has a typing run open, as its last pass left it.
pub(crate) fn run_open(memory: &MemoryStage, id: egui::Id) -> bool {
    memory.recall_with(state_id(id), |memory: Option<&TextMemory>| memory.is_some_and(|memory| memory.text.start.is_some()))
}

/// The draft the text part of the component `id` holds while a typing run is open.
pub(crate) fn draft(memory: &mut MemoryStage, id: egui::Id) -> Option<String> {
    memory.shown::<TextMemory>(state_id(id)).text.draft.clone()
}

/// Whether a scrubbing field was in edit before the press that is now down: a press that becomes a drag scrubs and
/// leaves edit as it found it, and only a click without travel enters it.
#[derive(Clone, Default)]
struct InEditBeforePress(bool);

/// Starts of presses on the text widget, which the component and its sensed parts do not see.
#[derive(Clone, Default)]
struct TextPress {
    down: Option<craft_behavior::PressStart>,
    released: Option<(u64, craft_behavior::PressStart)>,
    blocked: Option<craft_behavior::PressStart>,
}

/// Blocks only a text press already held when the edit target changes, without allocating scrub tracking.
pub(crate) fn block_edit_target_press(core: &mut CxCore<'_>) {
    let id = sub(core.id, "text_press");
    if let Some(mut press) = core.memory.recall_press::<TextPress>(id)
        && let Some(start) = press.down
    {
        press.blocked = Some(start);
        *core.memory.press::<TextPress>(id) = Some(press);
    }
}

/// The text press whose click this pass can report, including a rerun of its release pass.
pub(crate) fn click_press(core: &CxCore<'_>) -> Option<craft_behavior::PressStart> {
    let press = core.memory.recall_press::<TextPress>(sub(core.id, "text_press"))?;
    let frame = crate::runtime::egui::pass::frame_nr(&core.ctx, crate::runtime::egui::pass::current_viewport(&core.ctx));
    press.released.filter(|(released, _)| *released == frame).map(|(_, start)| start).or(press.down)
}

/// The text click belongs to a press that went down for an earlier edit target.
pub(crate) fn press_blocked(core: &CxCore<'_>) -> bool {
    let press = click_press(core);
    press.is_some() && core.memory.recall_press::<TextPress>(sub(core.id, "text_press")).is_some_and(|tracked| tracked.blocked == press)
}

/// What `PartsCx::text` leaves for step 8b.
#[derive(Default)]
pub(crate) struct TextStep {
    /// A press elsewhere or another focus loss asks the run to commit now.
    pub commit_now: bool,
    pub decl: Option<TextDecl>,
    pub editor: Option<super::editor::EditorDecl>,
    pub selections: Vec<SelectDecl>,
}

/// A selection part as `PartsCx::selectable_text` declared it.
pub(crate) struct SelectDecl {
    pub part: PartRef,
    pub text: String,
    /// The text wraps: the arrows move the caret between lines.
    pub multiline: bool,
}

impl SelectDecl {
    /// The keys a focused selection part keeps: a read-only text's, with Select All, Copy and Cut its only edit
    /// commands. Cut copies, as in a label's selection: the text removes nothing, and the app's Cut never runs on what
    /// lies behind it.
    pub(crate) fn keys(&self) -> KeyUse {
        let edits = EditSet::NONE.with(EditCommand::SelectAll).with(EditCommand::Copy).with(EditCommand::Cut);
        let keys = KeyUse::of(crate::contract::Input::Text).with_edits(edits);
        if self.multiline { keys.with_keep(KeepKeys::BlockArrows) } else { keys }
    }
}

/// The egui text widget of the selection part `part` of component `id`, which holds key focus.
pub(crate) fn selection_id(id: egui::Id, part: PartRef) -> egui::Id {
    sub(id, ("selection", part.key, part.index))
}

/// Reads the selection part's primary click from its component's response in the running pass.
pub fn selection_click_of(response: &egui::Response, part: impl Into<PartRef>) -> Option<crate::runtime::pointer::SelectionClick> {
    crate::runtime::pointer::reported_text_click(&response.ctx, selection_id(response.id, part.into()))
}

/// Step 8b for selection parts: the focused one takes this pass's Select All, Copy and Cut.
pub(crate) fn run_selections(core: &mut super::cx::CxCore<'_>, selections: &[SelectDecl]) {
    let ctx = core.ctx.clone();
    let Some(focused) = selections.iter().find(|decl| crate::runtime::egui::focus::has_focus(&ctx, selection_id(core.id, decl.part))) else {
        return;
    };
    let widget = selection_id(core.id, focused.part);
    while let Some(command) = core.intents.take_edit() {
        adapter::select_or_copy(&ctx, widget, &focused.text, command);
    }
}

pub(crate) struct TextDecl {
    pub part: TextPart,
    /// A `Resolve<V>` for the component's value type, which the text step takes and invokes after the adapter records
    /// the pass; the part stays declared, so the stops read its keys as the pass's edits left them.
    resolve: Option<Box<dyn Any>>,
    values: ValueOps,
}

pub(crate) struct TextPart {
    pub key: PartKey,
    rect: Rect,
    pub shown: String,
    pub options: TextOptions,
    arrow_only_step_separator: bool,
    escape_leaves: bool,
    caret: Caret,
    filter: Box<dyn Fn(char) -> bool>,
    filter_draft: Box<dyn Fn(&str) -> String>,
    /// Whether a typed key reaches the text (`Codec::takes_key`), for `TextOptions::refuse_keys`.
    takes_key: Box<dyn Fn(char) -> bool>,
}

/// The shown copy of a component's value, type-erased.
pub(crate) type Shown = Arc<dyn Any + Send + Sync>;

/// What the typing run does with the component's value, written once for its type: the run keeps the value it last
/// showed, and a different one at the next pass was set outside the run.
#[derive(Clone, Copy)]
pub(crate) struct ValueOps {
    /// Ends the run when the value is not the one the run last showed, and returns whether it was not.
    resync: fn(&mut TextState, Option<&Shown>) -> bool,
}

impl ValueOps {
    fn of<V: Clone + PartialEq + Send + Sync + 'static>() -> ValueOps {
        ValueOps {
            resync: |state, shown| {
                let (Some(seen), Some(shown)) = (state.seen.as_ref(), shown) else { return false };
                if Arc::ptr_eq(seen, shown) {
                    return false;
                }
                let changed = matches!((seen.downcast_ref::<V>(), shown.downcast_ref::<V>()), (Some(seen), Some(shown)) if seen != shown);
                if changed {
                    state.draft = None;
                    state.start = None;
                    state.normalised = None;
                    state.dirty = false;
                    state.invalid = false;
                }
                changed
            },
        }
    }
}

enum TextEvent<V> {
    Propose(V),
    /// The draft was emptied and does not apply as typed: a running gesture goes back to this value, the one from
    /// before the typing (or to the mixed value it began with), so a host that commits the preview before the field's own commit keeps no deleted number.
    PutBack(V),
    Commit(V),
    Cancel(CancelReason),
    /// An Escape with no typing to drop: it ends a gesture the typing did not begin, as `Component::ESCAPE` says.
    Escape,
}

/// What the typing run decided this pass.
struct Resolved<V> {
    events: Vec<TextEvent<V>>,
    outcome: TextOutcome<V>,
    end: RunEnd,
}

/// How the typing run ended this pass, apart from its value-typed events and outcome.
#[derive(Clone, Copy)]
struct RunEnd {
    submitted: bool,
    /// Enter met an open run: it committed the typed value, or refused it.
    ended_edit: bool,
    /// The modifiers of the submitting Enter; none unless `submitted`.
    submit_mods: Mods,
    escaped: bool,
    /// The run let go of text that does not parse: on leaving the part, or on Enter with `cancel_rejected_submit`.
    rejected: bool,
    /// The draft became the codec's normal form of its value: `run` selects the whole text.
    rewritten: bool,
    /// The pass refused input (a character the codec's filter dropped, a rewriting Tab): `run` calls
    /// `frame::refuse`, since the resolver has no context.
    refused: bool,
}

/// The typing run over the state the adapter recorded this pass, the component's value (`None` while mixed) and
/// whether a commit is due.
type Resolve<V> = Box<dyn FnOnce(&mut TextState, Option<&V>, bool, bool) -> Resolved<V>>;

/// Turns what the adapter recorded this pass into the typing run's events: a parsed draft applies in the pass it
/// is typed, and a commit proposes and commits in one pass. `fallback` is the value the part shows, the run's start
/// while the component's value is mixed. The closure's last argument says whether the part keeps its text on Escape
/// this pass: the option alone is not enough, since a part that went read-only or disabled mid-run takes Escape as a
/// plain field does.
fn resolver<K: Codec + Clone + 'static>(codec: K, options: &TextOptions, rect: Rect, fallback: K::Value) -> Resolve<K::Value> {
    let (live, limit, escape) = (options.live, options.limit, options.escape);
    let (keeps_rejected, cancel_rejected) = (options.keeps_rejected, options.cancel_rejected_submit);
    Box::new(move |state, value, commit_now, keep_on_escape| {
        let value = value.unwrap_or(&fallback);
        let mut typing = TypingRun::new(codec).live(live).escape_rule(escape);
        if let Some(limit) = limit {
            typing = typing.limit(limit);
        }
        let started = state.start.as_ref().and_then(|start| start.downcast_ref::<K::Value>()).cloned();
        let mut run = EditRun::new(started.unwrap_or_else(|| value.clone()));
        run.draft = state.draft.clone();
        if state.invalid {
            run.error = Some(NotAValue);
        }
        let mut events = Vec::new();
        let (mut rewritten, mut refused) = (false, false);
        if std::mem::take(&mut state.dirty)
            && let Some(draft) = state.draft.clone()
        {
            let start = run.start.clone();
            let (typed, dropped) = typing.edit(&mut run, &start, &draft);
            refused |= dropped;
            match typed {
                Typed::Apply(applied) => events.push(TextEvent::Propose(applied)),
                _ if run.draft.as_deref().is_some_and(|draft| typing.codec().is_blank(draft)) => events.push(TextEvent::PutBack(start)),
                _ => {}
            }
        }
        let draft_text = run.draft.clone().unwrap_or_default();
        let (mut submitted, mut escaped, mut rejected, mut submit_rejected) = (false, false, false, false);
        let mut submit_refused = false;
        let mut ended_edit = false;
        let mut committed_note = None;
        let submit_mods = std::mem::take(&mut state.submit_mods);
        // The adapter says whether this pass's Escape restores (not in a dialog that Escape closes); a part that took
        // the focus while mixed has no value to put back and ends its typing as a plain part does.
        let at_focus = std::mem::take(&mut state.escape_restores)
            .then(|| state.at_focus.as_ref().and_then(|at| at.as_ref()).and_then(|at| at.downcast_ref::<K::Value>()).cloned())
            .flatten();
        let end = match state.end.take() {
            None if commit_now && run.is_open() => Some(End::Blur),
            end => end,
        };
        match end {
            Some(End::Revert) => {
                if let Escaped::Restore(_) = typing.escape(&mut run) {
                    state.access_edits = None;
                    events.push(TextEvent::Cancel(CancelReason::Escape));
                }
            }
            Some(End::Escape) if keep_on_escape => {
                // The text stays: an open run commits once, neither submitted nor cancelled.
                escaped = true;
                if let (Ended::Commit(committed), note) = typing.commit_tagged(&mut run) {
                    committed_note = Some(note);
                    state.normalised = Some(typing.codec().normalise(&draft_text, &committed));
                    events.push(TextEvent::Commit(committed));
                }
            }
            // A part that restores on Escape goes back to the value it had when it took the focus, past any value
            // typed or stepped since: an open run ends and commits that value, so a host that takes each reported
            // value (and not the cancel's) has it back too.
            Some(End::Escape) if let Some(at_focus) = at_focus => {
                escaped = true;
                let open = run.is_open();
                if open {
                    typing.cancel(&mut run);
                }
                if open || at_focus != *value {
                    state.normalised = Some(typing.codec().format(&at_focus));
                    events.push(TextEvent::Commit(at_focus));
                }
            }
            Some(End::Escape) => {
                escaped = true;
                if escape == EscapeRule::Clear && !run.is_open() {
                    let start = run.start.clone();
                    typing.open(&mut run, &start);
                }
                match typing.escape(&mut run) {
                    Escaped::Restore(_) => {
                        state.access_edits = None;
                        events.push(TextEvent::Cancel(CancelReason::Escape));
                    }
                    Escaped::Cleared(cleared) => {
                        state.normalised = Some(typing.codec().normalise("", &cleared));
                        events.push(TextEvent::Commit(cleared));
                    }
                    // With no typing to drop, the Escape ends what else edits the field: a wheel run, which the part
                    // would otherwise keep from the component by taking the key.
                    _ if !run.is_open() => events.push(TextEvent::Escape),
                    _ => {}
                }
            }
            Some(End::Rewrite { refuses }) => {
                rewritten = typing.rewrite(&mut run);
                refused |= refuses;
            }
            Some(end @ (End::Submit | End::Separator)) => match typing.commit_tagged(&mut run) {
                (Ended::Commit(committed), note) => {
                    committed_note = Some(note);
                    state.normalised = Some(typing.codec().normalise(&draft_text, &committed));
                    events.push(TextEvent::Commit(committed));
                    submitted = end == End::Submit;
                    ended_edit = submitted;
                }
                (Ended::Rejected, _) if cancel_rejected && end == End::Submit => {
                    typing.cancel(&mut run);
                    state.access_edits = state.access_start.take();
                    events.push(TextEvent::Cancel(CancelReason::Refused));
                    rejected = true;
                    submit_refused = true;
                    ended_edit = true;
                }
                (Ended::Rejected, _) => {
                    submit_rejected = end == End::Submit;
                    ended_edit = submit_rejected;
                }
                (Ended::Idle, _) => submitted = end == End::Submit,
                _ => {}
            },
            Some(End::Blur) => match typing.commit_tagged(&mut run) {
                (Ended::Commit(committed), note) => {
                    committed_note = Some(note);
                    state.normalised = Some(typing.codec().normalise(&draft_text, &committed));
                    events.push(TextEvent::Commit(committed));
                }
                // The run stays open on the refused draft, which shows marked invalid.
                (Ended::Rejected, _) if keeps_rejected => {}
                (Ended::Rejected, _) => {
                    typing.cancel(&mut run);
                    state.access_edits = state.access_start.take();
                    events.push(TextEvent::Cancel(CancelReason::Blur));
                    rejected = true;
                }
                _ => {}
            },
            None => {}
        }
        state.draft = run.draft.clone();
        state.start = run.is_open().then(|| Arc::new(run.start.clone()) as Arc<dyn Any + Send + Sync>);
        state.invalid = run.error.is_some();
        state.misread = run.draft.as_deref().is_some_and(|draft| typing.codec().misreads(draft, &run.start));
        let mut outcome = TextOutcome::new(rect);
        outcome.draft = run.draft.clone();
        outcome.invalid = state.invalid;
        outcome.committed = committed_note;
        outcome.rejected = submit_rejected;
        outcome.refused = submit_refused;
        let submit_mods = if submitted { submit_mods } else { Mods::NONE };
        Resolved { events, outcome, end: RunEnd { submitted, ended_edit, submit_mods, escaped, rejected, rewritten, refused } }
    })
}

impl<C: Component> PartsCx<'_, C> {
    /// Whether the text part `key`, declared with `options`, shows their resting text (`TextOptions::resting`) in this
    /// pass, as far as the state the pass begins with tells: not while it has the focus, its edit menu holds it, or it
    /// has a draft or an edit of its own to show. A component that sizes the part for a resting text shorter than the
    /// value's own asks this first.
    #[doc(hidden)]
    pub fn text_rests<V>(&self, key: TextKey<V>, options: &TextOptions) -> bool {
        // A collection's member keeps no text state.
        let Some((stage, id)) = self.stage else { return true };
        let ctx = self.measure.ui.ctx();
        let widget = adapter::text_id(id, key.0);
        if crate::runtime::egui::focus::has_focus(ctx, widget) || crate::contract::overlay::PopupHandle::new(id, EDIT_MENU).is_open_at(stage) {
            return false;
        }
        // The pass starts a part afresh after it was not shown, so what it held before does not count.
        if !crate::runtime::memory::shown_last_pass(ctx, id) {
            return options.replace_selection.is_none();
        }
        stage.recall_with(state_id(id), |memory: Option<&TextMemory>| {
            memory
                .map(|memory| &memory.text)
                .is_none_or(|state| state.draft.is_none() && state.normalised.is_none() && !adapter::edits_idle(ctx, widget, state, options))
        })
    }

    /// Declares `run` as a selection part: read-only text that a press focuses, drag and double click select and Copy
    /// copies, and that Tab and F6 pass over. `paint` shows it with `PaintUi::selectable_text` and the same run in
    /// the state's colours. Its text is the component's own: it has no node of its own, so the component's node
    /// names it. It shows without the capitals its look sets. An elided run cannot be one, since the selection counts the
    /// characters shown.
    pub fn selectable_text(&mut self, part: impl Into<PartRef>, run: &TextRun<'_>) {
        debug_assert!(!(run.wrap.cuts() || matches!(run.wrap, Wrap::Clamp(_))), "a selection part shows its whole text");
        let part = part.into();
        debug_assert!(self.text.selections.iter().all(|decl| decl.part != part), "selection part {part:?} declared twice");
        self.text.selections.push(SelectDecl { part, text: run.as_written().text_shown(self.env.folder()), multiline: run.wrap == Wrap::Wrap });
    }

    /// Sets whether an Escape in the already registered text part leaves its key focus.
    /// Call after `text` with the same key. The text adapter retains its normal cancellation, dialog,
    /// disabled/read-only, open-list and IME rules; Enter and Tab are unchanged. Off by default.
    pub fn text_escape_leaves<V>(&mut self, key: TextKey<V>, on: bool) {
        if let Some(decl) = self.text.decl.as_mut().filter(|decl| decl.part.key == key.0) {
            decl.part.escape_leaves = on;
        }
    }

    /// Registers the component's one text part (`INPUT = Input::Text`).
    pub fn text<K: Codec + Clone + 'static>(&mut self, key: TextKey<K::Value>, rect: Rect, codec: &K, value: &K::Value, options: &TextOptions) {
        self.register_text(key, rect, codec, value, options, false);
    }

    /// Registers a value text part whose pending draft separates on routed Up/Down alone, rather than raw Page
    /// presses. Key routing still comes from `TextOptions`; pointer, wheel and accessibility policies are unchanged.
    pub fn text_with_arrow_step_separator<K: Codec + Clone + 'static>(
        &mut self,
        key: TextKey<K::Value>,
        rect: Rect,
        codec: &K,
        value: &K::Value,
        options: &TextOptions,
    ) {
        self.register_text(key, rect, codec, value, options, true);
    }

    fn register_text<K: Codec + Clone + 'static>(
        &mut self,
        key: TextKey<K::Value>,
        rect: Rect,
        codec: &K,
        value: &K::Value,
        options: &TextOptions,
        arrow_only_step_separator: bool,
    ) {
        debug_assert!(self.text.decl.is_none(), "a component registers one text part");
        let shown = if options.mixed { String::new() } else { codec.format(value) };
        let reads = codec.clone();
        let filters = codec.clone();
        let drafts = codec.clone();
        let keys = codec.clone();
        let declared = TextOptions { whole_paste: Some(Arc::new(move |pasted: &str| reads.whole_paste(pasted))), ..options.clone() };
        let resolve = Box::new(resolver(codec.clone(), &declared, rect, value.clone()));
        self.text.decl = Some(TextDecl {
            part: TextPart {
                key: key.0,
                rect,
                caret: if options.select_on_focus { Caret::All } else { codec.caret_on_focus(&shown) },
                shown,
                options: declared,
                arrow_only_step_separator,
                escape_leaves: false,
                filter: Box::new(move |c| filters.filter(c)),
                filter_draft: Box::new(move |text| drafts.filter_draft(text)),
                takes_key: Box::new(move |c| keys.takes_key(c)),
            },
            resolve: Some(resolve),
            values: ValueOps::of::<K::Value>(),
        });
    }
}

/// Serves the AccessKit requests aimed at the text part: `SetTextSelection` moves the selection, `SetValue` replaces
/// the draft and commits it (a value none of which fits the UTF-16 budget changes nothing), and `ReplaceSelectedText`
/// replaces the selection as typed text does and commits the draft (text none of which fits leaves the edit open). The
/// requests apply in the order they came. A selection's character indices refer to the text AccessKit last read,
/// composing text included; edits made earlier in the same pass (input method edits and replacements, each at the range
/// it changed) shift them onto the draft. Input method edits from before a selection request apply at the selection they
/// were made in. Returns whether a request set the selection or the caret, which focus arriving in this pass then keeps.
fn serve_access(core: &mut CxCore<'_>, state: &mut TextState, widget: egui::Id, decl: &TextPart, read_only: bool) -> bool {
    let (ctx, id) = (core.ctx.clone(), core.id);
    let mut selected = false;
    // `edits` carry a character of the text AccessKit last read onto the text the part shows now, composing text
    // included. They start with any change between the two from before the first request.
    let mut edits: Option<Vec<Splice>> = None;
    let mut reported = None;
    let mut source_report: Option<Arc<text_access::Report>> = None;
    while let Some((request, place, report)) = core.intents.take_access_placed_where(text_access::is_text_request) {
        if report.as_ref().is_some_and(|report| report.edit_target != decl.options.edit_target) {
            continue;
        }
        let before =
            report.as_ref().map(|report| report.text.as_str()).or_else(|| state.rows.as_ref().map(|rows| rows.reported_text())).map(str::to_owned);
        let same_report = match (&source_report, &report) {
            (Some(previous), Some(report)) => Arc::ptr_eq(previous, report),
            (None, None) => true,
            _ => false,
        };
        if reported != before || !same_report {
            edits = None;
            reported = before.clone();
            source_report = report.clone();
        }
        let edits = edits.get_or_insert_with(|| {
            let now = displayed(state, &decl.shown);
            if let Some(saved) = state.access_edits.as_ref().and_then(|saved| saved.find(report.as_ref(), before.as_deref())) {
                let mut edits = saved.splices.clone();
                edits.extend(Splice::diff(&saved.current, &now));
                return edits;
            }
            before.as_deref().map_or_else(Vec::new, |before| Splice::diff(before, &now))
        });
        let previous = displayed(state, &decl.shown);
        let change_start = edits.len();
        if let Some((anchor, focus)) = text_access::requested_selection(&ctx, id, &request, report.as_deref()) {
            if !read_only {
                apply_ime_before(&ctx, state, widget, decl, place, false, edits);
            }
            let chars = report
                .as_ref()
                .and_then(|report| report.selection_chars(&request))
                .or_else(|| state.rows.as_ref().map(|rows| (rows.reported_chars(anchor), rows.reported_chars(focus))));
            if let Some((anchor, focus)) = chars {
                // A selection keeps out text inserted at either of its ends; a caret goes after it. A selection of the
                // whole resting text, which AccessKit read in place of the value's own text, is the whole of that text
                // however the two differ, in either direction.
                let (anchor, focus) = match whole_resting(report.as_deref(), &displayed(state, &decl.shown), anchor, focus) {
                    Some(whole) => whole,
                    None => Splice::selection(edits, anchor, focus),
                };
                adapter::select_displayed(&ctx, state, widget, &decl.shown, anchor, focus);
                selected = true;
            }
        } else if let Some(text) = text_access::requested_value(&request)
            && !read_only
            // A value none of which fits the UTF-16 budget is refused: the request changes nothing.
            && let Some(text) = utf16_insert("", 0..0, &adapter::entered(&text, &decl.options), decl.options.max_utf16_units).map(str::to_owned)
        {
            end_composition(&ctx, state, widget, decl, place, edits, false);
            edits.extend(Splice::diff(state.draft.as_deref().unwrap_or(&decl.shown), &text));
            state.draft = Some(text);
            state.dirty = true;
            state.end = Some(End::Blur);
        } else if let Some(text) = text_access::requested_insert(&request)
            && !read_only
        {
            selected |= insert_access(&ctx, state, widget, decl, place, edits, &text);
        }
        let current = displayed(state, &decl.shown);
        let mut saved = state.access_edits.as_deref().cloned().unwrap_or_default();
        saved.advance(&previous, &current, &edits[change_start..]);
        saved.sources.retain(|saved| !saved.matches(report.as_ref(), before.as_deref()));
        saved.sources.push(AccessSource { report: report.as_ref().map(Arc::downgrade), reported: before, current, splices: edits.clone() });
        state.access_edits = Some(Arc::new(saved));
    }
    // A selection kept for the edit menu gives way to the one a request set, which focus coming back then restores.
    if selected && state.held_selection.is_some() {
        state.held_selection = adapter::selection(&ctx, widget);
    }
    selected
}

/// The selection that takes the whole of `now`, from `anchor` to `focus` in the direction the request gave, when the
/// request selects the whole of the text AccessKit read and that text was the part's resting text, drawn in place of the
/// value's own text, which `now` still is. A resting text that leaves digits out of the value's text (a number fitted to
/// its field) then cannot leave them outside the selection a replacement acts on.
fn whole_resting(report: Option<&text_access::Report>, now: &str, anchor: usize, focus: usize) -> Option<(usize, usize)> {
    let report = report?;
    // A caret selects nothing, so it is no selection of the whole reading, not even of an empty one.
    if anchor == focus || report.edit_text.as_deref() != Some(now) || (anchor.min(focus), anchor.max(focus)) != (0, report.text.chars().count()) {
        return None;
    }
    let end = now.chars().count();
    Some(if anchor <= focus { (0, end) } else { (end, 0) })
}

/// Replaces the selection with `text` for an AccessKit request and commits the draft. Returns false when none of `text`
/// fits the UTF-16 budget: the draft and its selection stay, and a composition ends with the text it started over selected.
fn insert_access(
    ctx: &egui::Context,
    state: &mut TextState,
    widget: egui::Id,
    decl: &TextPart,
    place: Option<usize>,
    edits: &mut Vec<Splice>,
    text: &str,
) -> bool {
    end_composition(ctx, state, widget, decl, place, edits, true);
    let text = adapter::entered(text, &decl.options);
    let insert = if decl.options.multiline() { text.into_owned() } else { text.replace(['\n', '\r'], " ") };
    let filtered: String = insert.chars().filter(|c| (decl.filter)(*c)).collect();
    if filtered != insert {
        crate::runtime::frame::refuse(ctx);
    }
    let base = state.draft.as_deref().unwrap_or(&decl.shown);
    let end = base.chars().count();
    let (caret, anchor) = adapter::selection(ctx, widget).unwrap_or((end, end));
    if utf16_insert(base, caret.min(anchor)..caret.max(anchor), &filtered, decl.options.max_utf16_units).is_none() {
        return false;
    }
    if let Some(limit) = decl.options.limit {
        // The resolver drops the characters the codec rejects, so they take no room under the limit. The
        // selection moves with the characters the cleanup keeps.
        let base = state.draft.as_deref().unwrap_or(&decl.shown);
        let rejects = !base.chars().all(|c| (decl.filter)(c));
        if base.chars().nth(limit).is_some() || rejects {
            // A rejected character the replacement removes with the selection is no refusal, as in typing.
            let end = base.chars().count();
            let (caret, anchor) = adapter::selection(ctx, widget).unwrap_or((end, end));
            let replaced = caret.min(anchor)..caret.max(anchor);
            if base.chars().enumerate().any(|(at, c)| !(decl.filter)(c) && !replaced.contains(&at)) {
                crate::runtime::frame::refuse(ctx);
            }
            let selected = base.chars().enumerate().filter(|(at, c)| replaced.contains(at) && (decl.filter)(*c)).count();
            // The accepted characters outside the selection stay whole when they fit under the limit, and the
            // insertion then takes only the room they leave.
            let outside = base.chars().enumerate().filter(|(at, c)| !replaced.contains(at) && (decl.filter)(*c)).count();
            let mut kept = limit.saturating_add(selected.saturating_sub(filtered.chars().count()));
            if outside <= limit {
                kept = kept.max(outside + selected);
            }
            let limit = kept;
            let (limited, cleanup) = Splice::cleanup(base, |c| (decl.filter)(c), limit);
            if let Some((caret, anchor)) = adapter::selection(ctx, widget) {
                let (anchor, caret) = Splice::selection(&cleanup, anchor, caret);
                adapter::select(ctx, widget, anchor, caret);
            }
            edits.extend(cleanup);
            state.draft = Some(limited);
        }
    }
    let base = state.draft.as_deref().unwrap_or(&decl.shown);
    let end = base.chars().count();
    let (caret, anchor) = adapter::selection(ctx, widget).unwrap_or((end, end));
    let (lo, hi) = (caret.min(anchor).min(end), caret.max(anchor).min(end));
    let room = decl.options.limit.map_or(usize::MAX, |limit| limit.saturating_sub(end - (hi - lo)));
    let insert: String = filtered.chars().take(room).collect();
    let Some(insert) = utf16_insert(base, lo..hi, &insert, decl.options.max_utf16_units) else { return false };
    edits.push(Splice { start: lo, removed: hi - lo, inserted: insert.chars().count() });
    state.draft = Some(adapter::replace_selected(ctx, widget, base, insert, decl.options.max_utf16_units));
    state.dirty = true;
    state.end = Some(End::Blur);
    true
}

/// The text the part shows over the draft (or `shown`, the value's own text): the composing text of the input method
/// stands at its place, as in the rows AccessKit reads.
fn displayed(state: &TextState, shown: &str) -> String {
    adapter::displayed_text(state.draft.as_deref().unwrap_or(shown), state.preedit.as_ref())
}

/// Applies the input method's edits to the text part's widget `widget` from before `place` among the frame's events to
/// the draft over `shown` (the value's own text), adding the change each one makes to `changes`. `replacing`: a request
/// at `place` replaces the text, so a later composition update is dropped as well.
fn apply_ime_before(
    ctx: &egui::Context,
    state: &mut TextState,
    widget: egui::Id,
    decl: &TextPart,
    place: Option<usize>,
    replacing: bool,
    changes: &mut Vec<Splice>,
) {
    let place = place.unwrap_or(usize::MAX);
    adapter::enter_ime(ctx, widget, &decl.options);
    let edits = if replacing {
        crate::runtime::ime::take_before_replacement(ctx, widget, place)
    } else {
        crate::runtime::ime::take_before(ctx, widget, place)
    };
    let mut text = state.draft.clone().unwrap_or_else(|| decl.shown.clone());
    if adapter::apply_ime(ctx, state, &mut text, widget, edits, decl.options.max_utf16_units, changes) {
        state.draft = Some(text);
        state.dirty = true;
    }
}

/// Ends the composition of the text part's widget `widget` before an AccessKit request at `place` among the frame's
/// events replaces its text: the input method's edits from before the request apply to the draft over `shown` (the
/// value's own text), the composing text is not put into the new text, and the input method is told to end the
/// composition. Committed text the input method sent after the request stays queued for the adapter.
///
/// The characters the composing text was shown in place of are deleted with it. With `keep_replaced` they stay, selected
/// as the composition started over them, for the text the request enters to replace: a request whose text is refused
/// then leaves them in place.
fn end_composition(
    ctx: &egui::Context,
    state: &mut TextState,
    widget: egui::Id,
    decl: &TextPart,
    place: Option<usize>,
    changes: &mut Vec<Splice>,
    keep_replaced: bool,
) {
    apply_ime_before(ctx, state, widget, decl, place, true, changes);
    let _ = crate::runtime::ime::take_leaving(ctx, widget);
    let dropped = state.preedit.take();
    if let Some(preedit) = &dropped {
        let removed = preedit.text.chars().count();
        if keep_replaced {
            let replaced = adapter::select_replaced(ctx, preedit, state.draft.as_deref().unwrap_or(&decl.shown), widget);
            changes.push(Splice { start: replaced.start, removed, inserted: replaced.len() });
        } else {
            let mut text = state.draft.clone().unwrap_or_else(|| decl.shown.clone());
            if adapter::drop_replaced(ctx, preedit, &mut text, widget) {
                state.draft = Some(text);
            }
            let start = preedit.at.min(state.draft.as_deref().unwrap_or(&decl.shown).chars().count());
            changes.push(Splice { start, removed, inserted: 0 });
        }
    }
    if dropped.is_some() || crate::runtime::ime::composing(ctx, widget) {
        crate::runtime::ime::request_interrupt(ctx, widget);
    }
}

/// What a field says about itself to AccessKit besides its text.
struct FieldFacts {
    /// The value's own text, when the text shown is the part's resting text in its place.
    edit_text: Option<String>,
    masked: bool,
    read_only: bool,
    enabled: bool,
}

/// The text facts AccessKit reads this pass, built only while AccessKit runs.
fn facts(core: &CxCore<'_>, state: &mut TextState, widget: egui::Id, out: &adapter::AdapterOut, field: FieldFacts) {
    let FieldFacts { edit_text, masked, read_only, enabled } = field;
    if !text_access::exposed(&core.ctx, widget) {
        state.rows = None;
        return;
    }
    let rows = adapter::Rows::keep(&mut state.rows, &out.layout, out.origin);
    let text = out.layout.full().to_owned();
    let selection = if state.preedit.is_some() { out.selection } else { adapter::selection(&core.ctx, widget) };
    let selection = selection.map(|(caret, anchor)| (rows.pos(&text, anchor), rows.pos(&text, caret)));
    *core.text_access.borrow_mut() = Some(text_access::TextFacts {
        editor_edits: None,
        edit_target: state.edit_target,
        edit_text,
        editor: false,
        widget,
        text,
        masked,
        editable: !read_only,
        disabled: !enabled,
        lines: rows.lines.clone(),
        selection,
    });
}

/// The component's shown copy of its value, shared.
fn shown_copy<C: Component>(cx: &Cx<'_, C>) -> Option<Shown> {
    cx.shown.clone().map(|shown| shown as Shown)
}

/// Opens the completion list's popup while the adapter holds candidates and closes it otherwise. A popup the host
/// closed (Escape, a press outside) hides the list until the draft changes.
fn drive_completions<C: Component>(cx: &mut Cx<'_, C>, state: &mut TextState) {
    let list = cx.popup("completions");
    let shown = list.is_open(cx);
    if state.completions.sync(shown) {
        list.open(cx);
    } else {
        list.close(cx);
    }
}

/// Applies the typing run's events to the component's value: a parsed draft reaches the binding in the pass it is
/// typed, and a commit proposes and commits in one pass. Returns whether a commit changed the value, after the
/// parts of this pass were declared.
fn apply_events<C: Component>(cx: &mut Cx<'_, C>, events: Vec<TextEvent<ValueOf<C>>>) -> bool {
    let id = cx.core.id;
    let mut committed = false;
    for event in events {
        let running = cx.core.memory.recall::<Gesture<ValueOf<C>>>(gesture_key(id)).is_running();
        match event {
            TextEvent::Propose(value) => cx.propose(value),
            // A mixed value cannot be proposed, so the gesture that typed over it is dropped instead.
            TextEvent::PutBack(_) if running && matches!(cx.gesture_before(), Some(Mixed::Mixed)) => cx.cancel(CancelReason::Dismissed),
            TextEvent::PutBack(start) if running && cx.value() != Some(&start) => cx.propose(start),
            TextEvent::PutBack(_) => {}
            TextEvent::Commit(value) => {
                committed |= cx.value() != Some(&value);
                if running {
                    cx.propose(value);
                    cx.commit();
                } else if cx.value() != Some(&value) {
                    cx.set(value);
                }
            }
            TextEvent::Cancel(reason) if running => cx.cancel(reason),
            TextEvent::Cancel(_) => {}
            TextEvent::Escape if C::ESCAPE == EscapeEdit::Commit => cx.commit(),
            TextEvent::Escape => cx.cancel(CancelReason::Escape),
        }
    }
    committed
}

struct AdapterSettings {
    keys: KeyUse,
    rtl: bool,
    ink: egui::Color32,
    underline: f32,
}

/// What the text step's pass starts from besides the part and its state.
#[derive(Clone, Copy)]
struct PassStart<'s> {
    /// A press elsewhere or another focus loss asks the run to commit now (`TextStep::commit_now`).
    commit_now: bool,
    /// The sources of the component's scrub: a drag that starts on one applies a draft first (`commit_before_step`).
    scrub: Option<&'s super::steps::ScrubSources<'s>>,
}

struct PreparedText {
    widget: egui::Id,
    out: adapter::AdapterOut,
    read_only: bool,
    list_open: bool,
    caret_visible: bool,
    commit_now: bool,
    was_focused: bool,
    /// The window lost focus in this pass while the text part had it.
    window_blur: bool,
    /// The part's edit menu is open and holds its editing focus.
    menu_open: bool,
    /// Focus moved from the text part to another part of its component in this pass.
    left_for_part: bool,
}

/// Run the text adapter and adjust focus before the component's typed resolver handles its value.
fn prepare(
    core: &mut CxCore<'_>,
    ui: &mut Ui,
    decl: &TextPart,
    state: &mut TextState,
    settings: AdapterSettings,
    start: PassStart<'_>,
) -> PreparedText {
    let PassStart { commit_now, scrub } = start;
    let (ctx, id) = (core.ctx.clone(), core.id);
    let AdapterSettings { keys, rtl, ink, underline } = settings;
    let widget = adapter::text_id(id, decl.key);
    // A list the component opened on the text (a dropdown, the completions) takes Escape before the text does.
    let list_open = crate::runtime::focus::holds_anchored_layer(&ctx, id);
    let mut focused = crate::runtime::egui::focus::has_focus(&ctx, widget);
    let was_focused = state.focused;
    let now = core.now();
    let caret_visible = !focused || core.blink(state.caret_moved);
    let enabled = core.resolved.enabled && decl.options.enabled;
    let focusable = super::steps::takes_focus(core.resolved) && decl.options.enabled;
    // A component that senses a drag on its root takes the press that enters the field: that press arms the wheel, and
    // Escape cancels it. The field takes the pointer only once it is in edit, a press that begins in edit stays the
    // text's (a drag selects), and a click that enters it selects as focus does (`decl.caret`).
    let takes_press = core.root_sense.contains(craft_behavior::Sense::DRAG) && !super::steps::scrub_press_blocked(core, core.press);
    // The drag of that press scrubs the value only when the host permits body scrubs; otherwise it selects text.
    let scrubs = takes_press && core.env.get::<ScrubDrags>() == ScrubDrags::FieldAndLabel;
    let mut in_edit_before = false;
    let mut drag_select = None;
    if takes_press {
        let before = core.memory.shown::<InEditBeforePress>(sub(id, "in_edit_before_press"));
        // A split field declares text only in edit. Its stored flag can outlive the text on blur.
        // A press that brought the text back is a fresh press, even when the field itself never left.
        if before.0 && core.press.phase.button_down() && !crate::runtime::egui::focus::had_focus(&ctx, widget) {
            before.0 = false;
        }
        if !before.0 && !scrubs {
            drag_select = match core.press.phase {
                PressPhase::Down { start, .. } | PressPhase::Held { start, .. } => Some((start, None)),
                PressPhase::DragStart { start, pos, .. }
                | PressPhase::Drag { start, pos, .. }
                | PressPhase::Release { start, pos, click: false, .. } => Some((start, Some(pos))),
                _ => None,
            }
            .filter(|(start, _)| start.button == craft_behavior::PointerButton::Primary)
            .map(|(start, to)| (start.origin, to));
        }
        if core.press.phase.is_drag() {
            // The root press focused the field; a press that travelled is a scrub, so the field is given back.
            if !before.0 && scrubs {
                crate::runtime::egui::focus::surrender(&ctx, widget);
                focused = false;
            }
        } else if !core.press.phase.button_down() {
            before.0 = focused;
        }
        in_edit_before = before.0;
    }
    let pointer = !takes_press || in_edit_before || (focused && !(scrubs && core.press.phase.is_drag()));
    core.text_takes_pointer = pointer;
    let over_text = || crate::runtime::pointer::frame_raw(&ctx).pos.is_some_and(|at| decl.rect.contains(at));
    if takes_press && !scrubs && !pointer && enabled && core.response.hovered() && over_text() {
        // A drag here selects text, so the pointer shows what it shows over a field in edit.
        let cursor = crate::runtime::cursor::text_field_cursor(&crate::runtime::env::Env::of(ui));
        crate::runtime::cursor::request(&ctx, cursor, craft_behavior::CursorPriority::Hover);
    }
    let read_only = core.resolved.read_only || !enabled;
    // The tokens of the place the field is shown in, read only for an ink of its own or a disabled field.
    let place = (decl.options.ink.is_some() || !enabled).then(|| crate::runtime::env::Env::of(ui));
    let ink = decl.options.color.as_ref().map_or(ink, |color| core.state.resolve(color).egui());
    let ink = match (decl.options.ink, &place) {
        (Some(own), Some(place)) => crate::style::ink_color(&place.tokens, own),
        _ => ink,
    };
    let ink = match &place {
        Some(place) if !enabled => crate::style::rgba_color(place.tokens.color.text.disabled),
        _ => ink,
    };
    let held = core.popup(EDIT_MENU).is_open_in(core);
    // The text the part shows now: its resting text while it is idle and has one, else the value's own.
    let current = decl.options.resting.as_deref().filter(|_| !focused && !held && state.draft.is_none()).unwrap_or(&decl.shown);
    // A menu bar or a menu the keyboard goes back to the part from has the focus: their Cut and Copy act on the
    // selection the part keeps for them. A part that lent its focus keeps its selection too. Only a part that had the
    // focus last pass, or keeps a selection already, can be gone back to: asking reads the focus, which a part that
    // never held it has not read, so its replay stays true.
    let returns_here = (state.focused || state.held_selection.is_some())
        .then(|| crate::runtime::focus::focused_stop(&ctx))
        .flatten()
        .filter(|(focused, _)| *focused != id)
        .and_then(|(focused, _)| crate::runtime::focus::returning(&ctx, focused).map(|(to, _)| to).or_else(|| crate::runtime::focus::lender(&ctx)))
        .is_some_and(|(to, _)| to == id);
    // The bound caret is compared with the widget's before anything else this pass moves it (AccessKit, Select All,
    // the typing): last pass reported the widget's caret, so only an app write differs here. A composition keeps its
    // caret.
    let caret_placed =
        state.preedit.is_none() && adapter::place_caret(&ctx, widget, state.draft.as_deref().unwrap_or(&decl.shown), decl.options.caret);
    // A text request on a part without the focus also focuses it (`route_access`): the arriving focus keeps the
    // selection or the caret the request left.
    let access_selected = serve_access(core, state, widget, decl, read_only);
    let select_all = (std::mem::take(&mut state.select_all) || decl.options.select_all) && !crate::runtime::ime::composing(&ctx, widget);
    if select_all {
        let len = state.draft.as_deref().unwrap_or(current).chars().count();
        adapter::select(&ctx, widget, 0, len);
    }
    core.surface_slot = Some(ui.painter().add(egui::Shape::Noop));
    let menu_held = state.held_selection.is_some();
    // Focus that arrived between passes (a request after the field was drawn, which takes effect at the end of that
    // pass) places the caret before this pass's input is applied, so the first text typed replaces a selection. Focus
    // back from the edit menu is no arrival.
    let arrived_before = focused && !was_focused && !held && !menu_held && core.active_part().is_none();
    // Focus that arrives while a button is down over the field came with a press on it.
    let frame = crate::runtime::pointer::frame_raw(&ctx);
    let by_pointer = !frame.buttons.is_empty() && frame.pos.is_some_and(|at| core.visible.contains(at));
    // This pass's primary press on the field, its text or the room around it, while the text takes the pointer; not one
    // on another part of the component (a clear button, a chevron).
    let on_part = core.results.iter().any(|(&(key, _), result)| key != decl.key && result.hovered);
    let press = frame
        .press
        .filter(|press| press.button == craft_behavior::PointerButton::Primary && pointer && !on_part)
        .map(|press| press.origin)
        .filter(|at| core.visible.contains(*at));
    let by_pointer = by_pointer || (decl.options.pointer_caret_on_focus && press.is_some());
    if frame.press.is_some_and(|press| press.button == craft_behavior::PointerButton::Primary) {
        state.pressed_at = press;
    }
    // A press that went down this pass on a part that steps the value (`TextOptions::step_parts`).
    let step_press = core
        .results
        .iter()
        .any(|(&(key, _), result)| decl.options.step_parts.contains(&key) && matches!(result.press.phase, craft_behavior::PressPhase::Down { .. }))
        // A scrub that starts in this pass steps from the applied value, so a draft applies first (`commit_before_step`).
        || super::steps::scrub_drag_started(scrub, core);
    let caret_at = (arrived_before && !access_selected && !select_all)
        .then(|| clicked_caret(&ctx, decl, state.pressed_at.or(frame.pos), core.visible))
        .flatten();
    let by_pointer = by_pointer || caret_at.is_some();
    // The press that may select keeps the line unscrolled, so the characters stay under the pointer.
    let may_drag = drag_select.is_some() && !select_all;
    if arrived_before && !access_selected && !(may_drag && arrive_under_press(&ctx, widget, decl, state)) {
        arrive(&ctx, widget, decl, state, (by_pointer, press.is_some()), select_all);
    }
    // Asked for by the host that goes on with the field (`arrive_again`), before this pass's typing and press apply. A
    // selection a screen reader made in this pass is kept, as for an arriving focus, and a composition that began before
    // the pass goes on where it began.
    let again = std::mem::take(&mut state.arrive_again) && focused && !arrived_before;
    if again && !access_selected && state.preedit.is_none() {
        arrive(&ctx, widget, decl, state, (false, false), select_all);
    }
    // The component's click ends here (`takes_press`): the text typed in the pass of its release replaces the selection.
    if state.select_on_click && focused && takes_press && core.press.phase.is_click() {
        let text = state.draft.as_deref().unwrap_or(current);
        let len = if decl.options.select_name_on_focus { name_len(text) } else { text.chars().count() };
        adapter::select(&ctx, widget, 0, len);
        state.select_on_click = false;
    }
    let inline_underline = decl.options.inline && scrubs && !focused && (core.response.hovered() || core.press.phase.is_drag());
    let placeholder = decl.options.placeholder_shown(&ctx);
    let mut out = adapter::run(
        state,
        adapter::AdapterIn {
            ctx: &ctx,
            ui,
            id,
            key: decl.key,
            rect: decl.rect,
            shown: &decl.shown,
            options: &decl.options,
            arrow_only_step_separator: decl.arrow_only_step_separator,
            escape_leaves: decl.escape_leaves,
            filter_draft: &*decl.filter_draft,
            takes_key: &*decl.takes_key,
            keys,
            read_only,
            enabled,
            focusable,
            pointer,
            rtl,
            focused,
            held,
            keeps_selection: held || returns_here,
            press,
            caret_at,
            drag_select,
            step_press,
            ink,
            intents: &mut core.intents,
            list_open,
            placeholder: placeholder.as_deref(),
            caret_visible,
            underline,
            inline_underline,
            now,
            caret_placed,
            selected: caret_placed || access_selected || select_all,
        },
    );
    let text_press_id = sub(id, "text_press");
    let previous = core.memory.recall_press::<TextPress>(text_press_id);
    let tracked = previous.is_some();
    let mut text_press = previous.unwrap_or_default();
    let frame_nr = crate::runtime::egui::pass::frame_nr(&ctx, crate::runtime::egui::pass::current_viewport(&ctx));
    let owns_press = ctx
        .read_response(widget)
        .is_some_and(|response| crate::runtime::egui::response::is_pressed(&response) || crate::runtime::egui::response::clicked(&response));
    text_press.released = text_press.released.filter(|(released, _)| *released == frame_nr);
    // A double press this pass on the field, its text or the room around it, while the text takes the pointer.
    let mut double_press = false;
    // Apply each edge in order: a complete fresh click after the old release belongs to the new target.
    // Keep the final released identity through reruns, which have no pointer events.
    crate::runtime::pointer::with_pass_raw(&ctx, |raw| {
        for event in &raw.events {
            match event {
                craft_behavior::PointerEvent::Pressed { button: craft_behavior::PointerButton::Primary, pos, time, clicks, .. } => {
                    double_press |= *clicks == 2 && pointer && !on_part && core.visible.contains(*pos);
                    text_press.down = (owns_press && pointer && !on_part && core.visible.contains(*pos))
                        .then(|| craft_behavior::PressStart::new(*pos, craft_behavior::PointerButton::Primary, *time, *clicks));
                }
                craft_behavior::PointerEvent::Released { button: craft_behavior::PointerButton::Primary, .. } => {
                    text_press.released = text_press.down.take().map(|start| (frame_nr, start));
                }
                _ => {}
            }
        }
    });
    if !frame.buttons.contains(craft_behavior::Buttons::PRIMARY) {
        text_press.down = None;
    }
    // `TextOptions::double_click_selects_all`: a double press beside the text (the unit, the room around it) selects
    // the whole text at once; one on the text when it is released, after the widget's own word selection ran.
    let double_released = text_press.released.is_some_and(|(released, start)| released == frame_nr && start.clicks == 2);
    if decl.options.double_click_selects_all && out.focused && ((double_press && !owns_press) || double_released) {
        select_all_after_pointer(&ctx, state, widget, current, &mut out, false);
    }
    text_press.blocked = text_press
        .blocked
        .filter(|blocked| text_press.down == Some(*blocked) || text_press.released.is_some_and(|(_, released)| released == *blocked));
    let active = text_press.down.is_some() || text_press.released.is_some() || text_press.blocked.is_some();
    if tracked || active {
        *core.memory.press::<TextPress>(text_press_id) = active.then_some(text_press);
    }
    if super::steps::click_blocked(core) {
        out.clicked = false;
    }
    // Focus that moved to another part of the component leaves the text part like a focus loss: the draft commits.
    let left_for_part = out.focused && core.active_part().is_some();
    if left_for_part {
        state.focused = false;
    }
    // A window deactivation is no edit's end: the draft stays for the next Enter or a press elsewhere.
    let window_blur = was_focused && crate::runtime::pointer::with_pass_raw(&ctx, |pointer| pointer.focus_lost);
    // A close, chord or drop that asked for the commit reads the committed value next, so a blur in its pass keeps it.
    let asked = commit_now && crate::runtime::focus::commit_asked(&ctx);
    let commit_now = asked || ((commit_now || (was_focused && left_for_part)) && !window_blur);
    // Focus back from the edit menu finds the selection the part held for it, which the adapter put back.
    let back_from_menu = menu_held && state.held_selection.is_none();
    // A caller can request focus after showing the field. Retry the selection in the next pass so that focus gain
    // cannot replace it with the default caret, while still selecting before typing in this pass.
    if decl.options.select_all && select_all && !out.focused {
        state.select_all = true;
        crate::runtime::egui::repaint::request(&ctx);
    }
    // A select asked for in the pass that brings focus (`Cx::select_all_text`) is kept, as `select_on_focus` keeps it.
    if out.focused
        && !left_for_part
        && !was_focused
        && !back_from_menu
        && !arrived_before
        && !(may_drag && arrive_under_press(&ctx, widget, decl, state))
    {
        arrive(&ctx, widget, decl, state, (by_pointer, press.is_some()), select_all);
    }
    if state.select_on_click {
        // The component's click (`takes_press`) selects here when the focus arrived in this pass, after the typing above.
        if (out.clicked || (takes_press && core.press.phase.is_click())) && out.focused {
            select_all_after_pointer(&ctx, state, widget, current, &mut out, decl.options.select_name_on_focus);
            state.select_on_click = false;
        } else if !out.focused || frame.buttons.is_empty() {
            // A drag, or a press that ended elsewhere: the pointer's caret or range stays.
            state.select_on_click = false;
        }
    }
    PreparedText { widget, out, read_only, list_open, caret_visible, commit_now, was_focused, window_blur, menu_open: held, left_for_part }
}

/// How many characters of the part's text `select_on_focus` selects from its start: all of them, or with
/// `select_name_on_focus` the name, those before its last dot ([`name_len`]).
fn focus_selection(decl: &TextPart) -> usize {
    if decl.options.select_name_on_focus { name_len(&decl.shown) } else { decl.shown.chars().count() }
}

/// The characters of `text` before its last dot, a file name without its extension; all of them when it has no dot
/// past its first character (".hidden" is all name).
fn name_len(text: &str) -> usize {
    match text.rfind('.') {
        Some(at) if at > 0 => text[..at].chars().count(),
        _ => text.chars().count(),
    }
}

/// Selects the text a pointer press focused, or all of it for a double click: all of it, or with `name_only` the name
/// ([`name_len`]).
fn select_all_after_pointer(
    ctx: &egui::Context,
    state: &mut TextState,
    widget: egui::Id,
    current: &str,
    out: &mut adapter::AdapterOut,
    name_only: bool,
) {
    let full = out.layout.full();
    let len = if name_only { name_len(full) } else { full.chars().count() };
    adapter::select_displayed(ctx, state, widget, current, 0, len);
    let selection = Some((len, 0));
    if out.selection != selection {
        // Report the applied range this pass. The widget already painted, so redraw as soon as the pass budget allows.
        out.selection = selection;
        use crate::runtime::egui::{repaint, sizing};
        if sizing::discardable(ctx) {
            sizing::request_discard(ctx, sizing::Rerun::Input("craft_ui: pointer selected all text"));
        } else {
            repaint::request(ctx);
        }
    }
}

/// Where a click that brought the focus to a `pointer_caret_on_focus` part before this pass puts its caret: `at`, inside
/// the part's `visible` rect. A press in the room around the text focuses the field a pass after it, so `at` is where it
/// went down (`TextState::pressed_at`); a scrubbing field takes the press itself and the focus when the click is released,
/// so `at` is the pointer.
fn clicked_caret(ctx: &egui::Context, decl: &TextPart, at: Option<egui::Pos2>, visible: egui::Rect) -> Option<egui::Pos2> {
    at.filter(|at| decl.options.pointer_caret_on_focus && focus_by_press(ctx) && visible.contains(*at))
}

/// Whether a pointer press brought the focus the part holds.
fn focus_by_press(ctx: &egui::Context) -> bool {
    crate::runtime::focus::focused_rec(ctx)
        .and_then(|rec| crate::runtime::focus::origin(ctx, &rec))
        .is_some_and(|origin| origin == crate::runtime::focus::FocusOrigin::Press)
}

/// Arrives on a part whose press went to its component and may still select by a drag (`AdapterIn::drag_select`), where
/// the part selects its whole text on focus: the line stays at its start, as it showed before the press, and the release
/// of a plain click selects the text (`TextState::select_on_click`). Returns whether it did.
fn arrive_under_press(ctx: &egui::Context, widget: egui::Id, decl: &TextPart, state: &mut TextState) -> bool {
    let options = &decl.options;
    let selects_all = options.select_on_focus || matches!(decl.caret, Caret::All);
    let applies = selects_all && options.caret.is_none() && !options.pointer_caret_on_focus && focus_by_press(ctx);
    if applies {
        adapter::select(ctx, widget, 0, 0);
        state.select_on_click = true;
    }
    applies
}

/// Places the caret of the text part's widget `widget` as focus arrives on the part: where the codec puts it, or over
/// the whole text for `select_on_focus`, or when a select was asked for (`select_all`). `select_on_focus` is for focus
/// by key or request: focus a pointer press brings (`by_pointer`) keeps the caret or range the pointer makes, and a
/// plain click selects the whole text once it is released (`TextState::select_on_click`). `pressed` is a press on the
/// part in this pass: egui gives the text its focus while the part runs, before the focus service notes a press brought it.
fn arrive(ctx: &egui::Context, widget: egui::Id, decl: &TextPart, state: &mut TextState, (by_pointer, pressed): (bool, bool), select_all: bool) {
    // The noted origin can still be the opening of the part's dialog here, so this pass's press counts first. A press of
    // an earlier pass counts wherever the pointer is by now. Focus a request moves here (Tab from a field that hands its
    // Tab on) while a button is held over the part arrives as by key, with the codec's selection.
    if decl.options.pointer_caret_on_focus && !select_all && (pressed || focus_by_press(ctx)) {
        return;
    }
    let len = decl.shown.chars().count();
    // A dialog that opens on this single-line field selects its whole text whatever the codec's caret, so typing
    // replaces it (photocraft#15540).
    let opened = !decl.options.keep_caret_on_open
        && crate::runtime::focus::focused_rec(ctx)
            .and_then(|rec| crate::runtime::focus::origin(ctx, &rec))
            .is_some_and(|origin| origin == crate::runtime::focus::FocusOrigin::Open);
    if by_pointer && !opened && !select_all && decl.options.select_on_focus {
        state.select_on_click = true;
        return;
    }
    // A multi-line field that asks for it (`open_at_start`) opens on its first line with nothing selected, so the text
    // reads from its start.
    if opened && !select_all && decl.options.open_at_start && decl.options.multiline() {
        adapter::select(ctx, widget, 0, 0);
        return;
    }
    // A dialog that opens on a single line selects it with the caret at the start, so a text longer than the field
    // reads from its start, as a field the user has not touched shows it; typing still replaces the whole text.
    if opened && !select_all {
        adapter::select(ctx, widget, focus_selection(decl), 0);
        return;
    }
    match if select_all { Caret::All } else { decl.caret } {
        // A name field selects the name, not its extension, unless Select All asked for all of it.
        Caret::All if !select_all => adapter::select(ctx, widget, 0, focus_selection(decl)),
        Caret::All => adapter::select(ctx, widget, 0, len),
        // A bound caret is where the app put it: focus arriving keeps it.
        _ if decl.options.caret.is_some() => {}
        _ => adapter::select(ctx, widget, len, len),
    }
}

/// Step 8b: runs the text adapter at the part's rect, then the typing run over what it recorded, and applies the
/// run's events: a typed value reaches the binding in the pass it is typed.
pub(crate) fn run<C: Component>(
    cx: &mut Cx<'_, C>,
    ui: &mut Ui,
    step: &mut TextStep,
    keys: crate::runtime::focus::KeyUse,
    rtl: bool,
    (ink, underline): (egui::Color32, f32),
    scrub: Option<crate::contract::Scrub<ValueOf<C>>>,
) {
    let Some(decl) = step.decl.as_mut() else { return };
    let Some(resolve) = decl.resolve.take() else { return };
    let Ok(resolve) = resolve.downcast::<Resolve<ValueOf<C>>>() else {
        debug_assert!(false, "the text part's codec value is the component's value");
        return;
    };
    let resolve = *resolve;
    let part = &decl.part;
    let (memory, mut state) = take_state(cx.core, part);
    // A value set outside the run (a step, the app's Undo, another control) ends the run, and the field's undo history
    // goes with it: undoing there would put back text the app has replaced, as a new edit. The history starts again at
    // the new text, so an edit in this pass is still the field's to undo.
    if (decl.values.resync)(&mut state, shown_copy(cx).as_ref()) {
        adapter::clear_history(&cx.core.ctx, adapter::text_id(cx.core.id, part.key), &mut state);
    }
    adapter::end_typing(&cx.core.ctx, adapter::text_id(cx.core.id, part.key), &mut state);
    if state.start.is_none() {
        state.access_start = state.access_edits.clone();
    }
    let settings = AdapterSettings { keys, rtl, ink, underline };
    let scrub = scrub.as_ref().map(super::steps::ScrubSources::of);
    let start = PassStart { commit_now: step.commit_now, scrub: scrub.as_ref() };
    let mut pass = begin_pass(cx.core, ui, part, memory, state, settings, start);
    if part.options.complete.is_some() {
        drive_completions(cx, &mut pass.state);
    }
    // The value the part took the focus with, which Escape puts back (`restore_on_escape`): recorded once per visit,
    // mixed or not, so a value typed since never takes its place.
    if part.options.restore_on_escape && (pass.text.out.focused || pass.text.was_focused) {
        if pass.state.at_focus.is_none() {
            pass.state.at_focus = Some(shown_copy(cx));
        }
    } else {
        pass.state.at_focus = None;
    }
    let resolved = resolve(&mut pass.state, cx.value(), pass.text.commit_now, pass.keeps_escape);
    // Enter hands the typed value to the app, and the app's Undo takes it back. The typing that led to it leaves the
    // field's own history, so Undo and Redo pressed while the field keeps the focus go on to the app's commands
    // instead of putting an earlier draft back into the field. A commit on a focus loss keeps the history: a menu
    // that took the focus for a moment gives it back to the field, and its Undo still takes back the typing there.
    // The history starts again at the committed text in the next pass, so an edit made after Enter is the field's to
    // undo.
    if resolved.end.submitted && resolved.outcome.committed.is_some() {
        adapter::clear_history(&cx.core.ctx, pass.text.widget, &mut pass.state);
    }
    let done = after_resolve(cx.core, part, pass, resolved.end);
    let mut outcome = resolved.outcome;
    outcome.origin = done.origin;
    outcome.layout = Some(done.layout);
    outcome.caret_visible = done.caret_visible;
    outcome.composing = done.composing;
    outcome.completions = done.completions;
    outcome.clicked = done.clicked;
    let recorded = RecordedText {
        outcome,
        submit_mods: resolved.end.submit_mods,
        left_by_tab: done.left_by_tab,
        tab: done.tab,
        up_down: done.up_down,
        caret: done.caret,
        text_lost_focus: done.text_lost_focus,
        line_break: done.line_break,
    };
    cx.core.texts = Some((part.key, Box::new(recorded)));
    apply_events(cx, resolved.events);
    cx.core.memory.shown::<TextMemory>(done.state_id).text.seen = shown_copy(cx);
    end_pass(cx.core, part, keys, done.read_only, resolved.end);
}

/// Whether the declared text part belongs to a different target than the previous pass.
pub(crate) fn target_changed(core: &mut CxCore<'_>, step: &TextStep) -> bool {
    let Some(decl) = step.decl.as_ref() else { return false };
    let previous = core.memory.shown::<TextMemory>(state_id(core.id)).text.edit_target;
    crate::runtime::memory::shown_last_pass(&core.ctx, core.id) && previous != decl.part.options.edit_target
}

/// Cancels the previous target's gesture and reloads the binding before its text declaration is rebuilt.
/// Returns whether the target changed.
pub(crate) fn refresh_target<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>, step: &TextStep) -> bool {
    let Some(decl) = step.decl.as_ref() else {
        // The host turned the value into one the component shows without an editor, which canceled the typing's gesture.
        // The draft goes with it, so an editor that returns shows the binding.
        let cancelled = cx.events.iter().any(|event| matches!(event, EditEvent::Cancel { .. }));
        if cancelled && run_open(cx.core.memory, cx.core.id) {
            discard_target_requests(cx.core);
            let memory = cx.core.memory.shown::<TextMemory>(state_id(cx.core.id));
            let ended = std::mem::take(&mut memory.text);
            memory.text.edit_target = ended.edit_target;
            if let Some(key) = memory.part {
                adapter::restart(&cx.core.ctx, adapter::text_id(cx.core.id, key));
            }
        }
        return false;
    };
    // A field with an edit target that was hidden last pass kept no record of its target, so a swipe it owned before
    // it was hidden may belong to another target: momentum that resumes the swipe edits nothing.
    if decl.part.options.edit_target.is_some() && !crate::runtime::memory::shown_last_pass(&cx.core.ctx, cx.core.id) {
        cx.core.block_wheel_run();
    }
    if !target_changed(cx.core, step) {
        return false;
    }
    cx.drop_edit(comp);
    clear_target_state(cx.core, decl.part.key);
    cx.core.memory.shown::<TextMemory>(state_id(cx.core.id)).text.edit_target = decl.part.options.edit_target;
    true
}

/// Clears the target's draft, editor history, composition and queued text requests.
fn clear_target_state(core: &mut CxCore<'_>, key: PartKey) {
    let (ctx, id) = (&core.ctx, core.id);
    adapter::restart(ctx, adapter::text_id(id, key));
    discard_target_requests(core);
    core.memory.shown::<TextMemory>(state_id(id)).text = TextState::default();
}

/// Drops queued and held text requests for the previous target, including requests read after its state was cleared.
pub(crate) fn discard_target_requests(core: &mut CxCore<'_>) {
    while core.intents.take_access_placed_where(text_access::is_text_request).is_some() {}
    let ctx = &core.ctx;
    crate::runtime::frame::discard_held_text_edits(ctx, crate::runtime::egui::pass::current_viewport(ctx), core.id);
}

/// Takes the text part's memory out of the component's for this pass, and its adapter state out of that.
fn take_state(core: &mut CxCore<'_>, part: &TextPart) -> (TextMemory, TextState) {
    let (ctx, id) = (core.ctx.clone(), core.id);
    let mut memory = std::mem::take(core.memory.shown::<TextMemory>(state_id(id)));
    memory.owner = Some(with_owners(&ctx, |owners| owners.0.last().copied()).unwrap_or(id));
    let mut state = std::mem::take(&mut memory.text);
    memory.part = Some(part.key);
    // A part that was not shown last pass lost its focus, and its typing run with it: the run is forgotten (step 4
    // ended its gesture without putting back the value from before it), and the part starts afresh from its value.
    let shown_last_pass = crate::runtime::memory::shown_last_pass(&ctx, id);
    if !shown_last_pass || state.edit_target != part.options.edit_target {
        clear_target_state(core, part.key);
        state = TextState::default();
    }
    state.edit_target = part.options.edit_target;
    (memory, state)
}

/// The text step's pass between the calls that need the component's value type.
struct TextPass {
    memory: TextMemory,
    state: TextState,
    text: PreparedText,
    keeps_escape: bool,
}

/// Runs the text adapter over the part's state and settles how the typing run may end this pass.
fn begin_pass(
    core: &mut CxCore<'_>,
    ui: &mut Ui,
    part: &TextPart,
    memory: TextMemory,
    mut state: TextState,
    settings: AdapterSettings,
    start: PassStart<'_>,
) -> TextPass {
    let text = prepare(core, ui, part, &mut state, settings, start);
    if text.window_blur && state.end == Some(End::Blur) {
        state.end = None;
    }
    if part.options.holds_drafts && !part.options.holds_as_typed {
        // A press the focus service held for this part keeps focus; the draft shows as its value would.
        if state.end.is_none() && crate::runtime::focus::held_draft(&core.ctx) == Some(core.id) {
            state.end = Some(End::Rewrite { refuses: false });
        }
    }
    let keeps_escape =
        part.options.keep_on_escape && part.options.escape != EscapeRule::Clear && !text.read_only && core.resolved.enabled && part.options.enabled;
    TextPass { memory, state, text, keeps_escape }
}

/// What the text step's pass leaves for the part's outcome and its recorded result, once the typing run has run.
struct AfterResolve {
    state_id: egui::Id,
    read_only: bool,
    origin: egui::Pos2,
    layout: crate::primitives::TextLayout,
    caret_visible: bool,
    composing: bool,
    completions: Vec<crate::primitives::Completion>,
    clicked: bool,
    left_by_tab: Option<bool>,
    tab: Option<bool>,
    up_down: Option<bool>,
    caret: Option<usize>,
    text_lost_focus: bool,
    /// A line break a host's line part left to its host this pass (`RecordedText::line_break`).
    line_break: Option<crate::primitives::LineBreak>,
}

/// Acts on how the typing run ended, gives AccessKit the text facts, and puts the part's state back in memory.
fn after_resolve(core: &mut CxCore<'_>, part: &TextPart, pass: TextPass, end: RunEnd) -> AfterResolve {
    let (ctx, id) = (core.ctx.clone(), core.id);
    let TextPass { mut memory, mut state, text, keeps_escape } = pass;
    let PreparedText { widget, out, read_only, list_open, caret_visible, was_focused, menu_open, left_for_part, .. } = text;
    // A visit that ended (Tab, a click elsewhere) is forgotten in its own pass, so a focus that comes back in the next
    // records its own value; the edit menu holding the part's editing focus does not end it.
    if was_focused && !menu_open && (!out.focused || left_for_part) {
        state.at_focus = None;
    }
    if end.escaped && keeps_escape && !state.invalid {
        // The same Escape goes on to the enclosing scope in this pass, which still finds this focused stop; the field
        // lets focus go once the scopes have run.
        core.intents.pass_on(craft_behavior::Intent::Cancel);
        crate::runtime::focus::surrender_after_scopes(&ctx, widget);
    }
    // An Enter the run took (it committed, or found nothing to commit) ends the edit; a rejected one is not submitted.
    // The visit ends in this pass too, so a focus that comes back in the next records its own value. A part that
    // restores on Escape (an options bar's field) keeps the focus on Enter where its Escape is off: read-only (no edit
    // to end) and in a dialog that Escape closes (the dialog keeps today's keys), as a plain field does.
    let bar_stays = part.options.restore_on_escape && (read_only || (out.focused && crate::runtime::focus::escape_reaches_dialog(&ctx)));
    if end.submitted && part.options.enter_leaves && !bar_stays {
        crate::runtime::focus::apply(&ctx, vec![crate::runtime::focus::Act::Surrender(widget)]);
        state.at_focus = None;
    }
    if end.refused {
        crate::runtime::frame::refuse(&ctx);
    }
    if end.rewritten {
        let len = state.draft.as_deref().map_or(0, |draft| draft.chars().count());
        adapter::select(&ctx, widget, 0, len);
        crate::runtime::egui::repaint::request(&ctx);
    }
    // The value step follows this text step, so select its displayed result on the next pass. The key reader sees
    // only this pass's events: a second pass in the same frame does not schedule the selection again.
    if part.options.inline
        && part.options.steps_value
        && out.focused
        && !read_only
        && !state.invalid
        && crate::runtime::egui::input::step_key_pressed(&ctx)
    {
        state.select_all = true;
        crate::runtime::egui::repaint::request(&ctx);
    }
    if let Some(baseline) = out.baseline {
        core.paint.borrow_mut().baseline.get_or_insert(baseline);
    }
    // A cut line's whole text is the field's tooltip; a masked one's never leaves the field.
    if out.layout.elided && !part.options.mask {
        core.paint.borrow_mut().elided.get_or_insert_with(|| out.layout.full().to_owned());
    }
    // The edit menu holds the part's editing focus while it is open: its draft is the one a close must commit.
    if state.draft.is_some() && (out.focused || menu_open) {
        crate::runtime::focus::note_draft(&ctx, id);
    }
    let enabled = core.resolved.enabled && part.options.enabled;
    let edit_text =
        part.options.resting.as_deref().filter(|resting| state.draft.is_none() && out.layout.full() == *resting).map(|_| part.shown.clone());
    facts(core, &mut state, widget, &out, FieldFacts { edit_text, masked: part.options.mask, read_only, enabled });
    core.text_invalid = state.invalid;
    core.text_misread = state.misread;
    core.text_unparsed = part.options.unparsed.clone().filter(|_| state.invalid);
    core.escape_to_list = state.completions.open || list_open;
    if state.draft.is_some() || (part.options.escape == EscapeRule::Clear && !out.layout.full().is_empty()) || (keeps_escape && out.focused) {
        keys::hold_escape(&ctx, id);
    }
    let completions = state.completions.items.clone();
    // The caret after every move of this pass, which a bound caret is written back from.
    let caret = adapter::caret_byte(&ctx, widget, state.draft.as_deref().unwrap_or(out.layout.full()));
    let state_id = state_id(id);
    memory.text = state;
    *core.memory.shown::<TextMemory>(state_id) = memory;
    let composing = crate::runtime::ime::composing(&ctx, widget);
    // An AccessKit Click on the field (a screen reader's, an automation client's) is a click on its text.
    let clicked = out.clicked || core.intents.take_access_click_on(part.key.into());
    // The focus service moved focus off the widget with Tab before this pass's widgets ran.
    let left_by_tab = if was_focused && !out.focused { crate::runtime::focus::tabbed_off(&ctx, widget) } else { None };
    // The edit menu holds the part's editing focus while it is open (`was_focused` stays true through it): key focus
    // that is with the menu is not lost until the menu is gone and focus is not back.
    let text_lost_focus = was_focused && !menu_open && (!out.focused || left_for_part);
    AfterResolve {
        state_id,
        read_only,
        origin: out.origin,
        layout: out.layout,
        caret_visible,
        composing,
        completions,
        clicked,
        left_by_tab,
        tab: out.tab,
        up_down: out.up_down,
        caret,
        text_lost_focus,
        line_break: out.line_break,
    }
}

/// The end of step 8b, after the run's events reached the binding: the pass's submit and Escape.
fn end_pass(core: &mut CxCore<'_>, part: &TextPart, keys: KeyUse, read_only: bool, end: RunEnd) {
    core.submitted |= end.submitted;
    // A read-only multi-line part makes no line break, so its Enter goes on to the default button.
    let takes = keys.submits || (part.options.submits_edit && end.ended_edit);
    if takes && !(read_only && part.options.multiline()) {
        core.intents.take(craft_behavior::Intent::Submit);
        // With `submits` every Enter of the pass is the part's: a held key sends more than one in a slow pass.
        while keys.submits && core.intents.take(craft_behavior::Intent::Submit) {}
    }
    core.escaped |= end.escaped;
    core.rejected |= end.rejected;
}

impl<C: Component> Cx<'_, C> {
    /// The primary click reported by `part` in this pass, after `paint` shows it. A single press can click at any
    /// duration if it stays within slop and does not extend the selection.
    pub fn selection_click(&self, part: impl Into<PartRef>) -> Option<crate::runtime::pointer::SelectionClick> {
        let part = part.into();
        self.core.paint.borrow().selection_clicks.iter().find(|(clicked, _)| *clicked == part).map(|&(_, click)| click)
    }

    /// Changes the text part's draft in the next pass: `Some(text)` puts `text` in as a change of the typing run (one
    /// that begins the run when none is under way), the caret at its end; `None` ends the run with the text from
    /// before it, without the run's Escape reaching the host. A combo box's keys in its open list put the active
    /// option's text in, and its list's Escape puts the typed text back.
    pub fn set_draft(&mut self, text: Option<String>) {
        self.core.memory.shown::<TextMemory>(state_id(self.core.id)).text.change =
            Some(text.map_or(adapter::DraftChange::Revert, adapter::DraftChange::Text));
        crate::runtime::egui::repaint::request(&self.core.ctx);
    }

    /// Selects the whole text of the text part at the start of the next pass, as a field that takes focus with
    /// `select_on_focus` does: a font field's click that opens its list selects the name, so typing replaces it.
    pub fn select_all_text(&mut self) {
        self.core.memory.shown::<TextMemory>(state_id(self.core.id)).text.select_all = true;
        crate::runtime::egui::repaint::request(&self.core.ctx);
    }

    /// Says whether the text part's draft is typed text, which keeps a focus the component has on loan
    /// (`PartBuilder::borrows_focus`) after the popup closed. A draft is typed text unless the component says otherwise:
    /// `false` is for a draft the popup's list put in and for one a pick ends, in each pass that holds it, and `true` for
    /// typed text that comes back in place of such a draft (`set_draft`). The last call of a pass counts.
    pub fn set_draft_typed(&mut self, typed: bool) {
        crate::runtime::focus::set_draft_typed(&self.core.ctx, self.core.id, typed);
    }

    /// Ends the typing in the text part without a commit: the draft goes, and so does the text an input method composes, whose
    /// composition is interrupted. What the draft had applied stays. The next pass starts from the value before it reads its
    /// own input. A `set_draft` after it in the same pass puts its text over the value, and one before it is dropped.
    pub fn end_typing(&mut self) {
        let memory = self.core.memory.shown::<TextMemory>(state_id(self.core.id));
        memory.text.ends_typing = true;
        memory.text.change = None;
        let composes = memory.part.filter(|_| memory.text.preedit.is_some());
        if let Some(part) = composes {
            // Now, and not with the next pass's input: that may bring the commit the input method makes of a press.
            crate::runtime::ime::request_interrupt(&self.core.ctx, adapter::text_id(self.core.id, part));
        }
        self.set_draft_typed(false);
        crate::runtime::egui::repaint::request(&self.core.ctx);
    }

    /// Sets the value picked in the component's list, in place of what is typed in its text part. A pick over typed text is
    /// the one commit of that typing: it takes the place of what applied as it was typed, and the rest goes without a commit
    /// of its own ([`end_typing`](Self::end_typing)), also where the pick is the value from before the typing. Without typed
    /// text this is [`Edit::set`](super::Edit::set).
    pub fn set_picked(&mut self, value: ValueOf<C>) {
        let drafting = self.core.memory.shown::<TextMemory>(state_id(self.core.id)).text.draft.is_some();
        if drafting && self.core.memory.recall::<Gesture<ValueOf<C>>>(gesture_key(self.core.id)).is_running() {
            self.propose(value);
            self.commit();
        } else {
            self.set(value);
        }
        self.end_typing();
    }

    /// Whether the key focus is on loan for an open list (`PartBuilder::borrows_focus`). A focused component that it is
    /// true for got the focus from the arrow of its list, nobody has clicked into it or asked for it since, and it holds no
    /// typed text.
    pub fn focus_on_loan(&self) -> bool {
        crate::runtime::focus::on_loan(&self.core.ctx)
    }

    /// Accepts candidate `at` of the text part's completion list in the next pass: a click on a row of the list.
    #[doc(hidden)]
    pub fn pick_completion(&mut self, at: usize) {
        self.core.memory.shown::<TextMemory>(state_id(self.core.id)).text.completions.picked = Some(at);
        crate::runtime::egui::repaint::request(&self.core.ctx);
    }

    /// The key of the text part step 8b ran in this pass; `None` for a component that declared none.
    pub fn text_part(&self) -> Option<PartKey> {
        self.core.texts.as_ref().map(|(part, _)| *part)
    }

    /// The result of the text part `key` this pass: the draft, the laid-out text and the caret blink. `None` while
    /// the text service has not produced one (a part first registered this pass), and for a key `parts` never
    /// registered, which is a debug assertion.
    pub fn text<V: 'static>(&self, key: &TextKey<V>) -> Option<&TextOutcome<V>> {
        let outcome =
            self.core.texts.as_ref().filter(|(part, _)| *part == key.key()).and_then(|(_, text)| text.as_any().downcast_ref::<RecordedText<V>>());
        let outcome = outcome.map(|recorded| &recorded.outcome);
        debug_assert!(outcome.is_some() || self.core.texts.is_none(), "the text part {:?} was never registered by `parts`", key.key());
        outcome
    }
}

/// Text fields in the scope's focus registrations. Retirement includes the preceding pass so hiding a row
/// can clear its draft after its current stop has gone; validity reads only the scope's current registrations.
fn scope_texts(ctx: &egui::Context, scope: egui::Id, retiring: bool) -> Vec<egui::Id> {
    crate::runtime::focus::with(ctx, |focus| {
        let mut fields = egui::IdSet::default();
        let current = focus.scopes.contains_key(&scope);
        for (scopes, stops, use_records) in
            [(&focus.scopes, &focus.stops, current || retiring), (&focus.last_scopes, &focus.last_stops, !current || retiring)]
        {
            if !use_records || scopes.get(&scope).is_none_or(|record| !retiring && record.closing) {
                continue;
            }
            for stop in stops.iter().filter(|stop| stop.stop.text && !stop.stop.host) {
                let mut at = stop.scope;
                while let Some(id) = at {
                    if id == scope {
                        fields.insert(stop.stop.key().0);
                        break;
                    }
                    at = scopes.get(&id).and_then(|record| record.parent);
                }
            }
        }
        fields.into_iter().collect()
    })
}

/// Whether every currently registered text draft in `scope` (a dialog's) parses, including replayed components.
pub fn drafts_parse(ctx: &egui::Context, scope: egui::Id) -> bool {
    scope_texts(ctx, scope, false).into_iter().all(|field| {
        let memory = MemoryStage::peek::<TextMemory>(ctx, state_id(field));
        memory.text.draft.is_none() || !memory.text.invalid
    })
}

/// Retires the scope's drafts, or only drafts attributed to `owners`, without disturbing sibling scopes.
pub fn retire_drafts(ctx: &egui::Context, scope: egui::Id, owners: Option<&[egui::Id]>) {
    if !crate::runtime::measure::effect(ctx, "text::retire_drafts") {
        return;
    }
    for field in scope_texts(ctx, scope, true) {
        let memory = MemoryStage::peek::<TextMemory>(ctx, state_id(field));
        if owners.is_some_and(|owners| !owners.contains(&memory.owner.unwrap_or(field))) {
            continue;
        }
        let mut stage = MemoryStage::open_after(ctx, field, field);
        *stage.shown::<TextMemory>(state_id(field)) = TextMemory::default();
        stage.write_back();
    }
}
