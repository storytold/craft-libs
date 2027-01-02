//! The IME engine (18.4): who owns the IME this frame, the composing flag, preedit and commit delivery, and the
//! caret rect for the OS. While a framework editor owns the IME, the engine is the one reader of the IME events and
//! the one writer of `PlatformOutput.ime`; otherwise both stay with egui and the app's own widgets.

use crate::runtime::egui::ime as os;
use crate::runtime::egui::input::{Arrived, RawInput};
use crate::runtime::egui::pass;
use crate::runtime::frame::{PerViewport, Stored};
use craft_behavior::{EditorInput, PartKey};
use egui::ime_context::{CommittedText, ImeContextTracker, ImeContextUpdate, ImeMutationStamp, ImeObservation, ImeTarget};
use egui::output::{IMESurroundingText, ImeChangeCause};
use egui::{Context, Event, IMEPurpose, Id, Key, Rect, ViewportId};

/// Frames after a commit in which the keys that end a composition stay guarded.
const GUARD_FRAMES: u8 = 1;

/// The egui widget of component `id`'s editor part `key`, which holds key focus and owns the IME
/// (`primitives::ImeSurface`).
pub(crate) fn editor_widget(id: Id, key: PartKey) -> Id {
    crate::runtime::memory::sub(id, ("editor", key))
}

#[derive(Default)]
struct Engine {
    /// Events taken from raw input, delivered after host composition is declared, each with its place among the
    /// pass's other events (`os::take_events`).
    queue: Vec<(os::Raw, usize)>,
    owner: Option<Id>,
    /// The text stop focus was on at the last end hook: the owner the next begin hook resolves. An editor that took
    /// the focus in that pass owns the next frame's IME events before it is the owner (`input_hook`).
    next: Option<Id>,
    /// The egui fork's input-method context tracker of this viewport: each end hook observes the owner once, and the
    /// tracker gives the output its context generation, its bounded surrounding text and the cause of a change.
    tracker: ImeContextTracker,
    /// The target the owner was observed as at the last end hook, and whether it was a password. A receipt or an
    /// application change names this target, because the tracker accepts one only for the context it last observed;
    /// a pass whose owner reports no caret keeps the purpose, so the context does not change for it.
    observed: Option<(ImeTarget, bool)>,
    /// The context generation of the last output written for an owner. The interrupt the old owner gets in the pass
    /// it lost focus names this context: the one the OS is composing in. A new generation, or none, names a context
    /// the OS never saw.
    published: Option<u64>,
    composing: bool,
    /// An empty preedit ended a composition, the owner's or the app's editor's, in the frame `hooked`, and its commit has
    /// not arrived. It can still come in the next frame: X11 reports the two in events of their own. It lasts longer
    /// while events wait in `HeldInput`, where the commit can be, and ends when the focus moves.
    cleared: bool,
    /// The frame the last input hook ran in.
    hooked: Option<u64>,
    /// The app's editor's `composing` and `cleared` before the last input hook read its events. `defer_after` goes back to
    /// them when the key stage holds some of those events.
    before_hook: (bool, bool),
    /// The framework text stop and the egui widget the focus was on at the last end hook.
    focus: (Option<Id>, Option<Id>),
    /// The number of remaining frames in which keys that can confirm a composition are guarded.
    guard: u8,
    /// The commits queued this pass that have not been dropped; the key guard ends with the last of them.
    guarded_commits: usize,
    /// A reset was asked for; events of the old composition are dropped until its completion arrives.
    stale: bool,
    /// The reset request `stale` waits for, as the pass that published it got it back. `None` before it is published,
    /// and once the integration reports it retired (`Event::ImeResetRetired`): the next pass with an owner asks again.
    reset: Option<egui::ImeResetId>,
    /// Edits for `owner`, in arrival order, each with its event's place, until its run of this pass takes them.
    edits: Vec<(EditorInput, usize)>,
    /// `owner` took its edits this pass; an owner not shown for a pass never does, and its edits are dropped.
    ran: bool,
    /// The preedit of the owner that lost focus, for its adapter to append as typed text.
    leaving: Option<(Id, String)>,
    /// The typed text that ended a composition. A matching commit with nothing marked inserts nothing if it arrives in
    /// the same frame or the next, before another composition starts.
    typed_end: Option<String>,
    /// The number of subsequent frames that can still ignore a matching commit.
    typed_end_frames: u8,
    /// A commit among `edits`, or taken from them, enters text that is also in egui's input as typed text
    /// (`take_typed_twice`).
    typed_twice: bool,
    preedit: String,
    /// The marked text of the composition that the queued `EditorInput::EndComposition` ends.
    ended: String,
    caret: Option<(Id, Rect, Rect, bool)>,
    interrupt: Option<Id>,
    /// An interrupt asked the platform to discard its marked text; `take_discard` reads it once.
    discard: bool,
    /// What the editor that owns the IME reported at its last pass.
    editor: Option<EditorFacts>,
    /// The app's own editor that wrote the IME output of the last pass while no framework editor owned the IME.
    host: Option<HostIme>,
    /// The reset requests of the app's own editor that a published IME output carried, its own or a framework editor's
    /// it interrupted, oldest first, unanswered yet: their completions and retirements are the app's and stay in
    /// egui's input for it, fence or not. The latest one published while the fence is up is the fence's `reset`.
    host_resets: Vec<egui::ImeResetId>,
    /// Those requests answered in the current input hook, or held back with their answers from an earlier one.
    host_answered_now: Vec<egui::ImeResetId>,
    /// The fence that a completion in the current input hook ended with no framework editor owning the IME: its reset
    /// and whether it was stale. When the key stage holds that completion back, the fence stands again until it replays.
    host_fence_ended: Option<(egui::ImeResetId, bool)>,
    /// Those requests whose answers the key stage held back for the next frame (`defer_after`): the next input hook
    /// still leaves the answers in egui's input for the app.
    host_answers: Vec<egui::ImeResetId>,
}

/// An app's own editor holding the IME: the owner and context generation of the IME output it wrote, and whether it
/// is composing, as the IME events left to it in egui's input say.
#[derive(Clone, Copy)]
struct HostIme {
    owner: Id,
    generation: u64,
    composing: bool,
}

impl Stored for Engine {}

#[derive(Clone)]
struct EditorFacts {
    owner: Id,
    composing: bool,
    /// The editor draws marked text (`Composing::shows_marked`), or shows some now.
    draws_marked: bool,
    can_undo: bool,
    can_redo: bool,
    /// The committed text around the caret the owner reported this pass; the end hook takes it, so a pass whose
    /// owner reports nothing observes no text.
    surrounding: Option<Surrounding>,
}

/// An owner's surrounding report as the engine keeps it for one pass: an owned copy of at most
/// `MAX_IME_SURROUNDING_TEXT_BYTES` around the selection, never the whole document, and the epoch of the target.
/// The committed window around the caret that an editor reports to the input method, or why there is none.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum EditorSurrounding<'a> {
    /// The text around the caret, with UTF-8 offsets of the cursor and the selection anchor into it.
    #[non_exhaustive]
    Text {
        /// The committed text.
        text: &'a str,
        /// The cursor's byte offset into `text`.
        cursor: usize,
        /// The selection anchor's byte offset into `text`.
        anchor: usize,
    },
    /// The editor has no text to report.
    #[non_exhaustive]
    Unavailable {
        /// The revision the editor reports it at, if it keeps one.
        revision: Option<u64>,
    },
}

impl<'a> EditorSurrounding<'a> {
    /// The text around the caret, with byte offsets of the cursor and the selection anchor into `text`.
    pub const fn text(text: &'a str, cursor: usize, anchor: usize) -> Self {
        EditorSurrounding::Text { text, cursor, anchor }
    }

    /// No text to report, at `revision` if the editor keeps one.
    pub const fn unavailable(revision: Option<u64>) -> Self {
        EditorSurrounding::Unavailable { revision }
    }
}

#[derive(Clone)]
struct Surrounding {
    epoch: u64,
    text: IMESurroundingText,
    /// The editor's revision of an unavailable report, which orders two unavailable stamps of one receipt.
    revision: Option<u64>,
}

impl Surrounding {
    /// Copies the bounded window of `report`. Offsets that are not character boundaries give no text.
    fn of(epoch: u64, report: &EditorSurrounding<'_>) -> Surrounding {
        match report {
            EditorSurrounding::Text { text, cursor, anchor, .. } => {
                Surrounding { epoch, text: IMESurroundingText::from_text(text, *cursor, *anchor, None), revision: None }
            }
            EditorSurrounding::Unavailable { revision, .. } => Surrounding { epoch, text: IMESurroundingText::Unavailable, revision: *revision },
        }
    }
}

impl Engine {
    /// Observes this pass's owner on the tracker, once per pass. The owner's target is its id with the epoch of its
    /// report; an owner that reported nothing this pass (a text field, an editor with no surrounding report) keeps its
    /// last epoch (0 before any report) and is observed with no committed text (`committed(None)`). No owner observes `None`, so the next owner
    /// starts a new context.
    ///
    /// A second pass of a frame is the tracker's next pass of the same frame: it applies only the receipts noted in
    /// that pass, and an unchanged snapshot keeps the cause the frame's first pass found.
    fn observe(&mut self, viewport: ViewportId, frame_nr: u64, pass_nr: u64, password: Option<bool>) -> Option<ImeContextUpdate> {
        let Some(owner) = self.owner else {
            self.observed = None;
            return self.tracker.observe(viewport, None);
        };
        let kept = self.observed.is_some_and(|(target, password)| target.owner == owner && password);
        let password = password.unwrap_or(kept);
        let report = self.editor.as_mut().filter(|facts| facts.owner == owner).and_then(|facts| facts.surrounding.take());
        // Only a report moves the epoch: an owner that reports nothing this pass stays the same target.
        let kept_epoch = self.observed.map(|(target, _)| target).filter(|target| target.owner == owner).map_or(0, |target| target.replacement_epoch);
        let target = ImeTarget::new(owner, report.as_ref().map_or(kept_epoch, |report| report.epoch));
        let purpose = if password { IMEPurpose::Password } else { IMEPurpose::Normal };
        let mut observation = ImeObservation::new(frame_nr, pass_nr, target).purpose(purpose);
        if let Some(report) = &report {
            if let Some(payload) = report.text.available() {
                observation = observation.committed(Some(CommittedText::new(&payload.text, payload.cursor, payload.anchor)));
            } else if let Some(revision) = report.revision {
                observation = observation.unavailable_revision(revision);
            }
        }
        self.observed = Some((target, password));
        self.tracker.observe(viewport, Some(observation))
    }

    /// The target `owner` was observed as at the last end hook; `None` when it was not the observed owner.
    fn target_of(&self, owner: Id) -> Option<ImeTarget> {
        self.observed.map(|(target, _)| target).filter(|target| target.owner == owner)
    }

    /// Hands the IME to `owner`. The old owner, if it was composing, keeps its preedit for its adapter and is
    /// interrupted. The tracker starts the new owner's context when the end hook observes it.
    fn set_owner(&mut self, owner: Option<Id>) {
        if self.owner == owner {
            return;
        }
        if self.composing
            && let Some(old) = self.owner
        {
            self.leaving = Some((old, std::mem::take(&mut self.preedit)));
            self.interrupt(old);
        }
        // The input hook read the frame for the text stop the focus was on (`next`). Another owner gets the typed text
        // and no copy of it from the commit that ends the old owner's composition.
        if self.owner.is_some() || self.next != owner {
            for (raw, _) in &mut self.queue {
                if let os::Raw::Commit { text, typed: true, .. } = raw {
                    text.clear();
                }
            }
        }
        self.composing = false;
        self.typed_end = None;
        self.edits.clear();
        self.owner = owner;
    }

    /// Folds this pass's queue after the owner can declare its host composition. Draining here and at the end
    /// hook keeps an event-free second pass from receiving the first pass's edits.
    fn deliver(&mut self) {
        for (raw, place) in std::mem::take(&mut self.queue) {
            let marked = self.composing;
            if !self.stale && self.owner.is_some() {
                follow_marked(&mut self.composing, &mut self.cleared, &raw);
            }
            match raw {
                // A completion of an earlier request is stale: the latest request still fences.
                os::Raw::ResetCompleted(id) => {
                    if self.reset == Some(id) {
                        self.stale = false;
                        self.reset = None;
                    }
                }
                // The integration dropped the request without completing it; the end hook asks again.
                os::Raw::ResetRetired(id) => {
                    if self.reset == Some(id) {
                        self.reset = None;
                    }
                }
                _ if self.stale || self.owner.is_none() => {}
                os::Raw::Preedit { text, cursor_chars } => {
                    let cursor = cursor_chars.map(|range| {
                        let at = |chars: usize| text.char_indices().nth(chars).map_or(text.len(), |(byte, _)| byte);
                        at(range.start)..at(range.end)
                    });
                    if !text.is_empty() {
                        self.typed_end = None;
                    }
                    self.preedit = text.clone();
                    self.edits.push((EditorInput::preedit(text, cursor), place));
                }
                os::Raw::DeleteSurrounding { before, after } => self.edits.push((EditorInput::delete_surrounding(before, after), place)),
                os::Raw::DeleteSurroundingBytes { before, after } => {
                    self.edits.push((EditorInput::delete_surrounding_bytes(before, after), place));
                }
                os::Raw::Commit { text, waited, typed } => {
                    self.preedit.clear();
                    // An empty commit with nothing marked inserts nothing, so it replaces no selection either, and
                    // ends no composition whose confirming key needs the guard.
                    let entered = self.typed_end.take().is_some_and(|typed| typed == text);
                    if (text.is_empty() || entered) && !marked {
                        continue;
                    }
                    self.typed_twice |= typed && !text.is_empty();
                    // The frame after a commit that waited is this one: `held_guards` guarded its keys already.
                    if !waited {
                        self.guard = GUARD_FRAMES;
                    }
                    self.guarded_commits += 1;
                    self.edits.push((EditorInput::ImeCommit, place));
                    self.edits.push((EditorInput::Text(text.into()), place));
                }
                // The composition ends with its text kept as typed, as when the focus leaves the editor. What becomes of
                // it is the platform's choice otherwise: Wayland clears the preedit after the focus, X11 sends nothing.
                // An editor that shows the text inserts it itself: an input the engine does not see (a paste, an
                // AccessKit request, a press) may have ended the composition there earlier in the frame. `take_placed`
                // hands the text to one that shows none.
                os::Raw::WindowLeft => {
                    let Some(owner) = self.owner.filter(|_| self.composing) else { continue };
                    self.ended = std::mem::take(&mut self.preedit);
                    self.edits.push((EditorInput::EndComposition, place));
                    self.interrupt(owner);
                }
            }
        }
    }

    /// Whether the IME events in `events` that waited from an earlier frame (`defer_after`) guard the keys that arrive in
    /// this one: they commit text or leave a composition running. Without the wait, `deliver` would have set `guard` or
    /// `composing` for them in the frame they arrived in. A commit guards one frame only, however long it waits. An
    /// interrupted composition's events are dropped and guard none; those after the reset's completion do guard.
    fn held_guards(&self, events: &[Arrived]) -> bool {
        let (mut marked, mut cleared, mut stale) = (self.composing, self.cleared, self.stale);
        let mut committed = false;
        for arrived in events.iter().filter(|arrived| arrived.past_ime) {
            let Some(raw) = os::read(arrived) else { continue };
            if stale {
                stale = !matches!(&raw, os::Raw::ResetCompleted(id) if self.reset == Some(*id));
                continue;
            }
            committed |= !arrived.guarded && matches!(&raw, os::Raw::Commit { text, .. } if marked || !text.is_empty());
            follow_marked(&mut marked, &mut cleared, &raw);
        }
        !stale && (committed || marked)
    }

    /// Whether a composition runs behind `queued`, the first events of the queue, and whether one was cleared there and still
    /// waits for its commit. An interrupted composition's events are dropped and start none (`deliver`).
    fn marked_behind(&self, queued: &[(os::Raw, usize)]) -> (bool, bool) {
        let (mut composing, mut cleared, mut stale) = (self.composing, self.cleared, self.stale);
        for (raw, _) in queued {
            if stale {
                stale = !matches!(raw, os::Raw::ResetCompleted(id) if self.reset == Some(*id));
            } else {
                follow_marked(&mut composing, &mut cleared, raw);
            }
        }
        (composing, cleared)
    }

    /// Whether the IME events go to a framework editor or to the fence of a pending reset.
    fn takes(&self) -> bool {
        self.owner.is_some() || self.next.is_some() || self.reset.is_some()
    }

    /// Whether the keys that end a composition are dropped from `events`: a composition runs, one was committed last
    /// frame, or held events do either.
    fn guards(&self, events: &[Arrived]) -> bool {
        self.composing || self.guard > 0 || (self.takes() && self.held_guards(events))
    }

    /// Lifts the guard for the keys of `events` after a new Undo or Redo (`history`) with no composition running: the
    /// Undo parts them from the commit before it, so none of them confirmed it. A composition or a commit after the
    /// Undo guards the keys after it again.
    fn part_keys(&self, events: &mut [Arrived], history: impl Fn(&Event) -> bool) {
        let (mut marked, mut cleared) = (self.composing, self.cleared);
        let mut parted = false;
        for arrived in events {
            if let Some(raw) = os::read(arrived) {
                // An empty commit with nothing marked ends no composition (`deliver`).
                let committed = matches!(&raw, os::Raw::Commit { text, .. } if marked || !text.is_empty());
                follow_marked(&mut marked, &mut cleared, &raw);
                parted &= !marked && !committed;
            } else if parted {
                arrived.past_ime = true;
            } else {
                parted = !marked && !arrived.past_ime && history(&arrived.event);
            }
        }
    }

    /// Adds `raw` to the events queued from `start` on, behind those that arrived before the event at `place`.
    fn queue_at(&mut self, start: usize, place: usize, raw: os::Raw) {
        let start = start.min(self.queue.len());
        let at = start + self.queue[start..].partition_point(|(_, queued)| *queued <= place);
        self.queue.insert(at, (raw, place));
    }

    /// Ends the composition of `owner` here and has the end hook interrupt the OS composition; its late events are
    /// dropped until the reset completes.
    fn interrupt(&mut self, owner: Id) {
        self.composing = false;
        self.cleared = false;
        self.preedit.clear();
        self.stale = true;
        self.reset = None;
        self.interrupt = Some(owner);
        self.discard = true;
    }

    /// Interrupts the owner's input method context: a running composition is ended and fenced (`interrupt`); with none
    /// running there are no late events to drop, and only the interrupt goes out.
    fn interrupt_owner(&mut self, owner: Id) {
        if self.composing {
            self.interrupt(owner);
        } else {
            self.interrupt = Some(owner);
        }
    }

    /// Notes an answer to one of the app's own reset requests. A completion answers that request and every older one,
    /// as completions arrive in request order, and ends the fence when it waits for one of them; a retirement answers
    /// only its own request and, when the fence waits for it, leaves the end hook to ask again. While a framework editor
    /// owns the IME, a completion that ends the fence goes into the queue at its place among the events this hook
    /// queued from `start` on, so the begin hook still drops the interrupted composition's events that arrived before
    /// it. `place` counts the events left in egui's input before the completion. With no framework editor, the fence
    /// ends here, before the hook follows the app's editor.
    fn host_answered(&mut self, event: &Event, start: usize, place: usize) {
        let (Event::ImeResetCompleted { request_id: id } | Event::ImeResetRetired { request_id: id }) = event else { return };
        if self.host_answers.contains(id) {
            self.host_answers.retain(|own| own != id);
            self.host_answered_now.push(*id);
        }
        let Some(at) = self.host_resets.iter().position(|own| own == id) else { return };
        let answered: Vec<_> = match event {
            Event::ImeResetCompleted { .. } => self.host_resets.drain(..=at).collect(),
            _ => vec![self.host_resets.remove(at)],
        };
        self.host_answered_now.extend(answered.iter().copied());
        let Some(reset) = self.reset.filter(|reset| answered.contains(reset)) else { return };
        if !matches!(event, Event::ImeResetCompleted { .. }) {
            self.reset = None;
        } else if self.owner.is_none() {
            self.host_fence_ended = Some((reset, self.stale));
            self.reset = None;
            self.stale = false;
        } else {
            self.queue_at(start, place, os::Raw::ResetCompleted(reset));
        }
    }

    /// Follows the composition of the app's own editor through the IME events left to it in egui's input, and
    /// interrupts it at a pointer press, as a press ends a framework editor's composition. The one-press rule (H0)
    /// holds the events after the press for the next frame, where the fence drops the composition's late deletions and
    /// commits until the reset completes.
    fn watch_host(&mut self, events: &[Arrived]) {
        let Some(host) = self.host.as_mut() else { return };
        for arrived in events {
            match (os::read(arrived), &arrived.event) {
                (Some(raw), _) => follow_marked(&mut host.composing, &mut self.cleared, &raw),
                (None, Event::PointerButton { pressed: true, .. }) if host.composing => {
                    host.composing = false;
                    let owner = host.owner;
                    self.interrupt(owner);
                    return;
                }
                _ => {}
            }
        }
    }
}

/// What `raw` makes of an editor's `composing` and of `Engine::cleared`.
fn follow_marked(composing: &mut bool, cleared: &mut bool, raw: &os::Raw) {
    match raw {
        os::Raw::Preedit { text, .. } => {
            *cleared = text.is_empty() && (*composing || *cleared);
            *composing = !text.is_empty();
        }
        os::Raw::Commit { .. } => (*composing, *cleared) = (false, false),
        _ => {}
    }
}

fn with<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut Engine) -> R) -> R {
    PerViewport::<Engine>::with(ctx, viewport, f)
}

fn current<R>(ctx: &Context, f: impl FnOnce(&mut Engine) -> R) -> R {
    with(ctx, pass::current_viewport(ctx), f)
}

/// The input hook: takes the IME events out of raw input while a framework editor owns the IME or holds the focus the
/// begin hook gives it the IME for (`Engine::next`), or while the reset
/// the engine asked for is pending (the late events of the interrupted composition, and the OS's answer), and removes
/// the keys that would end the composition. The window losing the focus is queued among them (`os::Raw::WindowLeft`).
/// With no framework editor, the events after the reset's completion are
/// the app's own editor's again, and the hook follows that editor's composition (`Engine::watch_host`). The answers to
/// the app's own reset requests always stay in egui's input for it; when the fence waits for one of them, its
/// completion ends the fence too. `waiting` is whether events of this frame wait for the next one (`HeldInput::holds`).
pub(crate) fn input_hook(ctx: &Context, input: &RawInput, events: &mut Vec<Arrived>, waiting: bool) -> Vec<(Arrived, usize)> {
    let viewport = input.viewport_id;
    let held_answers = crate::runtime::frame::held_reset_answers(ctx, viewport);
    let frame = pass::frame_nr(ctx, viewport);
    if with(ctx, viewport, |engine| engine.guards(events)) {
        let history = crate::runtime::keys::presses_history(ctx, input);
        with(ctx, viewport, |engine| engine.part_keys(events, history));
    }
    with(ctx, viewport, |engine| {
        engine.typed_twice = false;
        engine.before_hook = (engine.host.is_some_and(|host| host.composing), engine.cleared);
        // A repeated pass of the frame the clear arrived in is not the next frame, and input that waits is still of the
        // frame it arrived in.
        if engine.hooked.replace(frame) != Some(frame) && !waiting {
            engine.cleared = false;
            if engine.typed_end_frames == 0 {
                engine.typed_end = None;
            }
            engine.typed_end_frames = engine.typed_end_frames.saturating_sub(1);
        }
        let take = engine.takes();
        let host_resets = engine.host_resets.clone();
        engine.host_answers.retain(|id| {
            held_answers.contains(id)
                || events.iter().any(|arrived| {
                    matches!(arrived.event, Event::ImeResetCompleted { request_id } | Event::ImeResetRetired { request_id } if request_id == *id)
                })
        });
        let host_answers = engine.host_answers.clone();
        engine.host_answered_now.clear();
        engine.host_fence_ended = None;
        let host_answer = |event: &Event| match event {
            Event::ImeResetCompleted { request_id } | Event::ImeResetRetired { request_id } => {
                host_resets.contains(request_id) || host_answers.contains(request_id)
            }
            _ => false,
        };
        let completed =
            |id: egui::ImeResetId| move |arrived: &Arrived| matches!(arrived.event, Event::ImeResetCompleted { request_id } if request_id == id);
        // The events after the completion are the app's; the completion too when it answers the app's own request.
        let mut after = match engine.reset {
            Some(id) if engine.owner.is_none() => {
                let own = host_resets.contains(&id) || host_answers.contains(&id);
                events.iter().position(completed(id)).map(|at| events.split_off(if own { at } else { at + 1 }))
            }
            _ => None,
        };
        let guarded = engine.guards(events);
        let ends_composition = |event: &Event| {
            matches!(event, Event::Key { key: Key::Enter | Key::Escape | Key::Backspace | Key::Delete | Key::Space, pressed: true, .. })
        };
        let taken = os::take_events(events, |event| take && !host_answer(event), |event| guarded && ends_composition(event));
        let start = engine.queue.len();
        engine.queue.extend(taken.iter().filter_map(|(arrived, place)| os::read(arrived).map(|raw| (raw, *place))));
        engine.guard = engine.guard.saturating_sub(1);
        engine.guarded_commits = 0;
        for (place, arrived) in events.iter().chain(after.iter().flatten()).enumerate() {
            engine.host_answered(&arrived.event, start, place);
            if take && matches!(arrived.event, Event::WindowFocused(false)) {
                engine.queue_at(start, place, os::Raw::WindowLeft);
            }
        }
        if engine.owner.is_none() {
            match &mut after {
                Some(after) => engine.watch_host(after),
                None if !take => engine.watch_host(events),
                None => {}
            }
        }
        events.extend(after.into_iter().flatten());
        taken
    })
}

/// Where the key stage ends the pass: before a raw event, behind one that moves the focus, behind the end of a
/// composition (`split_behind`), or before the input method's edit that follows typed text (`split_after_typed`). What
/// arrived after that waits for the next frame.
#[derive(Clone, Copy)]
pub(crate) struct InputSplit {
    /// The first raw event that waits.
    place: usize,
    /// How many of the IME events that arrived right before that raw event stay in the pass.
    ime: usize,
}

impl InputSplit {
    /// Before the raw event at `place`. The IME events that arrived before it stay.
    pub(crate) fn before(place: usize) -> Self {
        InputSplit { place, ime: usize::MAX }
    }

    /// Behind the raw event at `place`.
    pub(crate) fn behind(place: usize) -> Self {
        InputSplit { place: place + 1, ime: 0 }
    }

    /// Whether the raw event at `place` waits.
    pub(crate) fn holds(self, place: usize) -> bool {
        place >= self.place
    }

    /// Whether an IME event waits, asked for each of them in arrival order with its place.
    fn holds_ime(self) -> impl FnMut(usize) -> bool {
        let mut staying = self.ime;
        move |place| {
            if place != self.place {
                return self.holds(place);
            }
            let waits = staying == 0;
            staying = staying.saturating_sub(1);
            waits
        }
    }
}

/// Returns extracted IME events after the key stage's split to the held input in arrival order. `events` are the pass's
/// events before the split: the composition of the app's editor stands where those leave it.
pub(crate) fn defer_after(
    ctx: &Context,
    viewport: ViewportId,
    split: InputSplit,
    taken: Vec<(Arrived, usize)>,
    events: &[Arrived],
    later: &mut Vec<Arrived>,
) {
    with(ctx, viewport, |engine| {
        let mut held = Vec::new();
        let mut waits = split.holds_ime();
        engine.queue.retain(|(raw, place)| {
            // The focus event is one of the raw events: it is queued again in the pass it is held for.
            let keep = if matches!(raw, os::Raw::WindowLeft) { !split.holds(*place) } else { !waits(*place) };
            if let (false, os::Raw::ResetCompleted(id)) = (keep, raw) {
                held.push(*id);
            }
            keep
        });
        // A completion of the app's own request that ended the fence and is held for the next frame is the fence's
        // answer there again.
        for id in held.into_iter().rev() {
            if engine.host_answered_now.contains(&id) && !engine.host_resets.contains(&id) {
                engine.host_resets.insert(0, id);
            }
        }
    });
    let mut inserted = 0;
    let mut waits = split.holds_ime();
    for (mut arrived, place) in taken {
        if waits(place) {
            arrived.guarded = arrived.past_ime;
            arrived.past_ime = true;
            // An IME event's place counts the raw events that arrived before it.
            later.insert((place - split.place + inserted).min(later.len()), arrived);
            inserted += 1;
        }
    }
    // The answers to the app's own reset requests held back with the later input stay the app's in the next frame.
    with(ctx, viewport, |engine| {
        let answers: Vec<_> = later
            .iter()
            .filter_map(|arrived| match arrived.event {
                Event::ImeResetCompleted { request_id } | Event::ImeResetRetired { request_id } => Some(request_id),
                _ => None,
            })
            .filter(|id| engine.host_answered_now.contains(id))
            .collect();
        for id in answers {
            if !engine.host_answers.contains(&id) {
                engine.host_answers.push(id);
            }
            // A held completion that ended the fence ends it when it replays: until then the late events before it
            // stay fenced, and its request is the fence's again so that the replayed completion ends it.
            if let Some((reset, stale)) = engine.host_fence_ended.filter(|(reset, _)| *reset == id) {
                engine.host_fence_ended = None;
                engine.reset = Some(reset);
                engine.stale = stale;
                if !engine.host_resets.contains(&reset) {
                    engine.host_resets.insert(0, reset);
                }
            }
        }
        // The hook followed the app's editor through the held events too (`watch_host`), and ended a clear whose commit
        // can be among them. An interrupted composition stays ended. The queue that is left moves a framework editor's.
        if !engine.stale {
            let (mut composing, mut cleared) = engine.before_hook;
            for raw in events.iter().filter_map(os::read) {
                follow_marked(&mut composing, &mut cleared, &raw);
            }
            if let Some(host) = &mut engine.host {
                host.composing = composing;
            }
            engine.cleared = cleared;
        }
    });
}

/// Whether an `interrupt` of the engine of `viewport` asks the platform to discard the marked text: once for each
/// interrupt. The engine is per viewport and the caller runs before any pass, so it names the viewport.
pub(crate) fn take_discard(ctx: &Context, viewport: ViewportId) -> bool {
    with(ctx, viewport, |engine| std::mem::take(&mut engine.discard))
}

/// The begin hook, after pending focus moves are applied: resolves the owner. An owner's queue waits for its
/// declaration and input read; without an owner, reset answers are applied before the app's editor runs.
pub(crate) fn begin(ctx: &Context, owner: Option<Id>) {
    current(ctx, |engine| {
        engine.set_owner(owner);
        if owner.is_none() {
            engine.deliver();
        }
    });
}

/// Declares the existing marked text of component `id`'s editor part `key` before it reads this pass's input.
/// Only the IME owner adopts it, without inserting text or lifting the reset fence. Call from `parts`; measuring
/// runs and declarations after the owner took its input have no effect. A repeated pass declares the host's current
/// composition again and receives only that pass's input.
pub fn adopt_composition(ctx: &Context, id: Id, key: PartKey, marked: &str) {
    if !crate::runtime::measure::effect(ctx, "ime::adopt_composition") {
        return;
    }
    let owner = editor_widget(id, key);
    current(ctx, |engine| {
        if engine.owner == Some(owner) && !engine.ran {
            engine.composing = true;
            engine.preedit.clear();
            engine.preedit.push_str(marked);
        }
    });
}

/// Passes the text that waits for `owner` through `entered`: committed text, marked text and the preedit it left.
pub(crate) fn map_waiting(ctx: &Context, owner: Id, entered: impl Fn(&str) -> String) {
    current(ctx, |engine| {
        if let Some((_, text)) = engine.leaving.as_mut().filter(|(left, _)| *left == owner) {
            *text = entered(text);
        }
        if engine.owner == Some(owner) {
            engine.deliver();
            for (edit, _) in &mut engine.edits {
                if let EditorInput::Text(text) | EditorInput::Preedit { text, .. } = edit {
                    *text = entered(text).into();
                }
            }
        }
    });
}

/// The edits waiting for `owner`, in arrival order; empty for any other component. A read-only owner takes none and
/// never composes: a composition it was in is interrupted.
pub(crate) fn take(ctx: &Context, owner: Id, read_only: bool) -> Vec<EditorInput> {
    take_edits(ctx, owner, read_only).into_iter().map(|(edit, _)| edit).collect()
}

/// Whether any edit is queued from before `place` among the frame's events. The window being left is none: it keeps
/// the text the editor shows.
pub(crate) fn queued_before(ctx: &Context, viewport: ViewportId, place: usize) -> bool {
    with(ctx, viewport, |engine| engine.queue.iter().any(|(event, at)| *at <= place && !matches!(event, os::Raw::WindowLeft)))
}

/// Whether the editor of `viewport` has marked text at the event at `place` among the frame's events.
pub(crate) fn marked_at(ctx: &Context, viewport: ViewportId, place: usize) -> bool {
    with(ctx, viewport, |engine| {
        let before = engine.queue.partition_point(|(_, at)| *at <= place);
        engine.marked_behind(&engine.queue[..before]).0
    })
}

/// Whether a text edit that arrived behind `split` is queued.
pub(crate) fn queued_edits_behind(ctx: &Context, viewport: ViewportId, split: InputSplit) -> bool {
    with(ctx, viewport, |engine| {
        let mut waits = split.holds_ime();
        engine
            .queue
            .iter()
            .any(|(event, at)| waits(*at) && !matches!(event, os::Raw::ResetCompleted(_) | os::Raw::ResetRetired(_) | os::Raw::WindowLeft))
    })
}

/// Where the input behind the raw event at `place`, a press that takes the focus off the editor, starts to wait for the
/// next frame: behind the end of the composition that runs there when this frame has it, else behind that event. The
/// editor takes the end of its composition in the pass of the press.
///
/// The end is what the input method answers to the press: the commit, or the empty update that clears the marked text
/// when no commit follows. Later input is none of it: an update of the marked text, the window being left, or typed text
/// behind the clear (the web host can send composed text that way, but no press during a composition). Nor is a deletion
/// with an empty commit, with which the input method takes text of the editor back into the marked text that follows.
pub(crate) fn split_behind(ctx: &Context, viewport: ViewportId, place: usize) -> InputSplit {
    with(ctx, viewport, |engine| {
        let (before, behind) = engine.queue.split_at(engine.queue.partition_point(|(_, at)| *at <= place));
        let (composing, mut cleared) = engine.marked_behind(before);
        let mut split = InputSplit::behind(place);
        if !composing && !cleared {
            return split;
        }
        let mut deletes = false;
        for (index, (raw, at)) in behind.iter().enumerate() {
            let here = || InputSplit { place: *at, ime: behind[..=index].iter().filter(|(_, other)| other == at).count() };
            match raw {
                os::Raw::Preedit { text, .. } if text.is_empty() => (cleared, split) = (true, here()),
                // Marked text behind a clear is a new composition's.
                os::Raw::Preedit { .. } if cleared => break,
                os::Raw::Commit { text, .. } if deletes && text.is_empty() => break,
                os::Raw::Commit { .. } => return here(),
                os::Raw::DeleteSurrounding { .. } | os::Raw::DeleteSurroundingBytes { .. } => deletes = true,
                _ => {}
            }
        }
        split
    })
}

/// Where the input behind the raw event at `place` starts to wait for the next frame, when that event changes the text of
/// the text field with the focus and the input method edits the text after it: before the first such edit. A text field
/// applies the input method's edits of a pass before the rest of its input. `typed` is the text the event types, empty for
/// a paste or a key that deletes.
///
/// The end of a composition that ran when the event arrived, with no text or with `typed`, is no edit of its own: the host
/// sent the composed text as typed text. A commit of `typed` there is marked as such (`os::Raw::Commit`): it enters the
/// text, and the field takes the typed copy out of its input (`take_typed_twice`), so the text enters once.
pub(crate) fn split_after_typed(ctx: &Context, viewport: ViewportId, place: usize, typed: &str) -> Option<InputSplit> {
    with(ctx, viewport, |engine| {
        let start = engine.queue.partition_point(|(_, at)| *at <= place);
        let (before, behind) = engine.queue.split_at(start);
        if behind.is_empty() {
            return None;
        }
        let (mut composing, mut cleared) = engine.marked_behind(before);
        if typed.is_empty() && composing {
            return None;
        }
        let mut repeated = None;
        let edit = behind.iter().enumerate().find_map(|(index, (raw, at))| {
            let marked = composing || cleared;
            let edits = match raw {
                os::Raw::Preedit { text, .. } => !text.is_empty(),
                os::Raw::Commit { text, .. } if marked && !text.is_empty() && text == typed => {
                    repeated = Some(index);
                    false
                }
                os::Raw::Commit { text, .. } => !text.is_empty(),
                os::Raw::DeleteSurrounding { .. } | os::Raw::DeleteSurroundingBytes { .. } => true,
                os::Raw::ResetCompleted(_) | os::Raw::ResetRetired(_) | os::Raw::WindowLeft => false,
            };
            follow_marked(&mut composing, &mut cleared, raw);
            edits.then(|| InputSplit { place: *at, ime: behind[..index].iter().filter(|(_, other)| other == at).count() })
        });
        if let Some((os::Raw::Commit { typed, .. }, _)) = repeated.and_then(|index| engine.queue.get_mut(start + index)) {
            *typed = true;
        }
        edit
    })
}

/// Whether a commit that `owner` took in this pass enters text that is also in egui's input as typed text. Asked once: the
/// owner takes that typed text out of the input.
pub(crate) fn take_typed_twice(ctx: &Context, owner: Id) -> bool {
    current(ctx, |engine| engine.owner == Some(owner) && std::mem::take(&mut engine.typed_twice))
}

/// Takes the queued edits of `owner` from before `place` among the frame's events, for a replacement of its text there.
/// A later composition update, and an end or an empty commit of the dropped composition, are dropped; later committed
/// text stays queued.
pub(crate) fn take_before_replacement(ctx: &Context, owner: Id, place: usize) -> Vec<EditorInput> {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return Vec::new();
        }
        // The pass's queue is folded into edits only when the owner reads them (`Engine::deliver`).
        engine.deliver();
        let mut before = Vec::new();
        let mut later = Vec::new();
        for (edit, at) in std::mem::take(&mut engine.edits) {
            if at <= place {
                before.push(edit);
            } else {
                later.push((edit, at));
            }
        }
        let mut later = later.into_iter().peekable();
        while let Some((edit, at)) = later.next() {
            match edit {
                EditorInput::Preedit { .. } | EditorInput::EndComposition => {}
                EditorInput::ImeCommit if later.peek().is_some_and(|(next, _)| matches!(next, EditorInput::Text(text) if text.is_empty())) => {
                    later.next();
                    engine.guarded_commits = engine.guarded_commits.saturating_sub(1);
                    if engine.guarded_commits == 0 {
                        engine.guard = 0;
                    }
                }
                edit => engine.edits.push((edit, at)),
            }
        }
        before
    })
}

/// Takes the queued edits of `owner` from before `place` among the frame's events; later edits stay queued.
pub(crate) fn take_before(ctx: &Context, owner: Id, place: usize) -> Vec<EditorInput> {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return Vec::new();
        }
        engine.deliver();
        let mut before = Vec::new();
        engine.edits.retain(|(edit, at)| {
            if *at <= place {
                before.push(edit.clone());
                false
            } else {
                true
            }
        });
        before
    })
}

/// `take` for an editor part, each edit with its place among the frame's other events: the key stage's event places
/// (`keys::Typed`) count the same events, so an editor part reads the edits and the keys in the order they arrived.
///
/// An editor part that has not reported that it draws marked text has none to keep when the window loses the focus: it
/// gets a commit instead of `EditorInput::EndComposition`, also in its first pass as the owner, before any report.
pub(crate) fn take_placed(ctx: &Context, owner: Id, read_only: bool) -> Vec<(EditorInput, usize)> {
    let mut edits = take_edits(ctx, owner, read_only);
    if let Some(at) = edits.iter().position(|(edit, _)| matches!(edit, EditorInput::EndComposition)) {
        let ended = current(ctx, |engine| {
            let draws = engine.editor.as_ref().is_some_and(|facts| facts.owner == owner && facts.draws_marked);
            (!draws).then(|| std::mem::take(&mut engine.ended))
        });
        if let Some(text) = ended {
            let place = edits[at].1;
            edits.splice(at..=at, [(EditorInput::ImeCommit, place), (EditorInput::Text(text.into()), place)]);
        }
    }
    edits
}

fn take_edits(ctx: &Context, owner: Id, read_only: bool) -> Vec<(EditorInput, usize)> {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return Vec::new();
        }
        engine.deliver();
        engine.ran = true;
        if read_only {
            engine.edits.clear();
            if engine.composing {
                engine.interrupt(owner);
            }
            engine.preedit.clear();
            return Vec::new();
        }
        std::mem::take(&mut engine.edits)
    })
}

/// What an editor reports of the input method's composition (`EditorState::composing`, `EditorState::shows_marked`).
#[derive(Clone, Copy)]
pub(crate) struct Composing {
    /// The editor shows marked text now.
    pub(crate) now: bool,
    /// The editor draws the marked text of the pre-edits it is given.
    pub(crate) shows_marked: bool,
}

/// What an editor that draws its own caret reports once per pass; only the report of the editor that owns the IME
/// counts. An editor that reported composing and now does not ended the composition itself (a press in its text, a
/// selection, an app edit over the marked text): the OS composition is interrupted and its late events are dropped.
/// An editor that says it draws marked text (`Composing::shows_marked`) and reports none while the engine composes
/// ended it too, in the pass its pre-edit arrived in as well (a pre-edit and a refused deletion in one frame). An editor
/// that shows no marked text reports `false` throughout and the OS composes for it until the commit, or until the window
/// loses the focus.
///
/// `surrounding` is the committed text around the caret with its target's epoch; the engine copies its bounded window
/// here, once per pass, for the end hook's observation.
pub(crate) fn note_editor(ctx: &Context, owner: Id, composing: Composing, history: (bool, bool), surrounding: Option<(u64, &EditorSurrounding<'_>)>) {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return;
        }
        let was_composing = engine.editor.as_ref().is_some_and(|last| last.owner == owner && last.composing);
        let ended = !composing.now && (was_composing || composing.shows_marked);
        let draws_marked = composing.now || composing.shows_marked;
        let composing = composing.now;
        if ended && engine.composing {
            engine.interrupt(owner);
        }
        let surrounding = surrounding.map(|(epoch, report)| Surrounding::of(epoch, report));
        engine.editor = Some(EditorFacts { owner, composing, draws_marked, can_undo: history.0, can_redo: history.1, surrounding });
    });
}

/// The editor `owner` asks for the OS composition to be interrupted this pass: it refused an input method's edit, so
/// the input method's view of the text is stale. The engine folds a frame's events before the editor runs, so a refused
/// deletion followed by commits in one batch ends with nothing composing, and only the editor knows it refused one.
///
/// The end hook writes the interrupt beside this pass's change cause, so a commit the editor applied after the refusal
/// keeps its receipt (`InputMethod`). A composition still running is ended and fenced as when the editor stops showing
/// it (`note_editor`); with none running there are no late events to drop, so the editor's later input is not fenced.
/// Nothing happens for an editor that does not own the IME.
pub(crate) fn request_interrupt(ctx: &Context, owner: Id) {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return;
        }
        engine.interrupt_owner(owner);
    });
}

/// The editor `owner` ends the composition by replacing its marked text with `typed`. If `typed` matches the marked text,
/// it confirms the composition and guards the confirming key. A matching commit can still follow in the same frame or
/// the next and inserts nothing while there is no marked text. This applies only to the editor that owns the IME.
pub(crate) fn end_by_typing(ctx: &Context, owner: Id, typed: String) {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return;
        }
        engine.composing = false;
        engine.cleared = false;
        if typed == engine.preedit {
            engine.guard = GUARD_FRAMES;
        }
        engine.preedit.clear();
        engine.typed_end = Some(typed);
        engine.typed_end_frames = 1;
    });
}

/// Whether the editor `owner` had something to undo and to redo at its last report as the IME owner.
pub(crate) fn editor_history(ctx: &Context, owner: Id) -> (bool, bool) {
    current(ctx, |engine| {
        engine.editor.as_ref().filter(|facts| facts.owner == owner).map_or((false, false), |facts| (facts.can_undo, facts.can_redo))
    })
}

/// Whether the editor that owns the IME in `viewport` had something to undo, or to redo with `redo`, at its last report.
/// False when a text field owns it.
pub(crate) fn editor_has_step(ctx: &Context, viewport: ViewportId, redo: bool) -> bool {
    with(ctx, viewport, |engine| {
        let facts = engine.editor.as_ref().filter(|facts| engine.owner == Some(facts.owner));
        facts.is_some_and(|facts| if redo { facts.can_redo } else { facts.can_undo })
    })
}

/// Notes that the editor `owner` applied an input-method commit or deletion, which took its committed text from
/// `before` to `after`. True when the tracker accepted the receipt: `owner` is the context it last observed and the
/// stamps prove the change. Only the pass that applied the input notes it; a second pass of the frame gets no input
/// and notes none.
pub(crate) fn note_receipt(ctx: &Context, owner: Id, before: ImeMutationStamp, after: ImeMutationStamp) -> bool {
    let viewport = pass::current_viewport(ctx);
    let frame_nr = ctx.cumulative_frame_nr_for(viewport);
    with(ctx, viewport, |engine| {
        let Some(target) = engine.target_of(owner) else { return false };
        engine.tracker.note_input_method_apply(viewport, frame_nr, target, before, after)
    })
}

/// Notes that the editor `owner` changed its committed text for a reason other than the input method (typing, a
/// paste, undo, an app edit): the frame's change cause is `Other`.
pub(crate) fn note_application_change(ctx: &Context, owner: Id) {
    let viewport = pass::current_viewport(ctx);
    let frame_nr = ctx.cumulative_frame_nr_for(viewport);
    with(ctx, viewport, |engine| {
        if let Some(target) = engine.target_of(owner) {
            engine.tracker.note_application_change(viewport, frame_nr, target);
        }
    });
}

/// The preedit of `owner` when it lost focus while composing, once: its adapter appends it to the draft.
pub(crate) fn take_leaving(ctx: &Context, owner: Id) -> Option<String> {
    current(ctx, |engine| match &engine.leaving {
        Some((old, _)) if *old == owner => engine.leaving.take().map(|(_, text)| text),
        _ => None,
    })
}

/// Whether the input method's edits, or the preedit it had when it lost focus, wait for `owner`'s run of this pass.
pub(crate) fn waits_for(ctx: &Context, owner: Id) -> bool {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return engine.leaving.as_ref().is_some_and(|(old, _)| *old == owner);
        }
        engine.deliver();
        !engine.edits.is_empty()
    })
}

/// Whether the editor that owns the input method in this viewport is composing. A text part drops a select-all asked
/// for meanwhile, so a dialog that wants its field selected waits until this is `false`.
///
/// Call it after the owning editor has run in this pass (after showing its field). Before that the pass's input is not
/// folded in yet, since the owner has not declared its composition, and this reports the state as the pass began.
pub fn is_composing(ctx: &Context) -> bool {
    current(ctx, |engine| {
        if engine.owner.is_none() {
            return false;
        }
        if engine.ran {
            engine.deliver();
        }
        engine.composing
    })
}

/// Whether `owner` is composing.
pub(crate) fn composing(ctx: &Context, owner: Id) -> bool {
    current(ctx, |engine| {
        if engine.owner != Some(owner) {
            return false;
        }
        engine.deliver();
        engine.composing
    })
}

/// How the last pass of a viewport left its editor's composition.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeftComposition {
    /// None is open.
    None,
    /// The editor composes.
    Open,
    /// An empty preedit cleared the marked text in the last frame, and the commit for it can still come.
    Cleared,
}

/// How the last pass of `viewport` left the composition of its editor, the framework's or the app's own. Call it before
/// this pass's `input_hook`.
pub(crate) fn left_composition(ctx: &Context, viewport: ViewportId) -> LeftComposition {
    if any_composing(ctx, viewport) {
        return LeftComposition::Open;
    }
    with(ctx, viewport, |engine| if engine.cleared { LeftComposition::Cleared } else { LeftComposition::None })
}

/// Whether an editor of `viewport` is composing, the framework's or the app's own, once it has read the IME events that
/// `input_hook` took so far.
pub(crate) fn any_composing(ctx: &Context, viewport: ViewportId) -> bool {
    with(ctx, viewport, |engine| {
        let arriving = engine.queue.iter().rev().find_map(|(raw, _)| match raw {
            os::Raw::Preedit { text, .. } => Some(!text.is_empty()),
            os::Raw::Commit { .. } => Some(false),
            _ => None,
        });
        arriving.unwrap_or(engine.composing) || engine.host.is_some_and(|host| host.composing)
    })
}

/// Records the caret rect for the OS candidate window. A replay of the run that recorded it records it again, so the
/// pass writes the IME output and the OS keeps the IME open for a focused field that replays.
pub(crate) fn note_caret(ctx: &Context, owner: Id, field: Rect, caret: Rect, password: bool) {
    crate::runtime::replay::journal(
        ctx,
        || (owner, field, caret, password),
        |ctx, &(owner, field, caret, password)| note_caret(ctx, owner, field, caret, password),
    );
    current(ctx, |engine| engine.caret = Some((owner, field, caret, password)));
}

/// The end hook: observes the owner on the tracker, then writes the pass's IME output while a framework editor owns the
/// IME or an interrupt is due. Otherwise the output is egui's: an app's own `TextEdit` or IME reader writes it, and the
/// engine records that editor (`Engine::host`). An interrupt of the app's editor rides on the output it wrote this
/// pass, so its context does not change.
pub(crate) fn end_pass(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let (frame_nr, pass_nr) = (ctx.cumulative_frame_nr_for(viewport), ctx.cumulative_pass_nr_for(viewport));
    let app_wrote = ctx.output(|output| output.ime.as_ref().map(|ime| (ime.owner, ime.context_generation)));
    // egui publishes the app's request only in a pass that has an IME output.
    let app_reset = app_wrote.and(os::app_reset(ctx, viewport));
    let next = crate::runtime::focus::text_root(ctx);
    let focus = (next, crate::runtime::egui::focus::focused(ctx));
    let (owner, interrupt, caret, update, published, host) = with(ctx, viewport, |engine| {
        engine.next = next;
        // Unshown owners still retire this pass's queue, including reset answers; their edits cannot leak to a later pass.
        engine.deliver();
        // The commit of a cleared composition is not for the editor the focus moved to.
        engine.cleared &= std::mem::replace(&mut engine.focus, focus) == focus;
        let ran = std::mem::take(&mut engine.ran);
        if !ran {
            engine.edits.clear();
        }
        // An owner that neither took its edits nor noted its caret was not shown this pass (a replay notes the caret
        // again). egui keeps its focus until after this hook, so it loses the IME here: the interrupt goes out in the
        // pass it vanished, not at the next begin.
        if let Some(owner) = engine.owner
            && !ran
            && engine.caret.is_none_or(|(id, ..)| id != owner)
        {
            engine.set_owner(None);
        }
        // The app's editor as the last pass recorded it: an interrupt in a pass it wrote nothing names its context.
        let last_host = engine.host;
        let kept = engine.host.filter(|host| app_wrote.is_some_and(|(owner, _)| owner == host.owner)).is_some_and(|host| host.composing);
        engine.host = app_wrote.filter(|_| engine.owner.is_none()).map(|(owner, generation)| HostIme { owner, generation, composing: kept });
        // The app's request: every output this pass publishes carries it, the app's own or the engine's, and a new one
        // becomes the fence's request after the write. While a framework editor owns the IME, egui publishes it on that
        // editor's output as an interrupt, so the engine takes it as its own interrupt of the owner.
        let fresh = app_reset.filter(|id| !engine.host_resets.contains(id));
        if fresh.is_some()
            && let Some(owner) = engine.owner
        {
            engine.interrupt_owner(owner);
        }
        // The fence has no request the integration can answer: the owner's output asks again, a framework editor's
        // or the app's own.
        if engine.stale
            && engine.reset.is_none()
            && fresh.is_none()
            && let Some(owner) = engine.owner.or(engine.host.map(|host| host.owner))
        {
            engine.interrupt.get_or_insert(owner);
        }
        let caret = engine.caret.take();
        let password = caret.filter(|(id, ..)| Some(*id) == engine.owner).map(|(.., password)| password);
        let update = engine.observe(viewport, frame_nr, pass_nr, password);
        (engine.owner, engine.interrupt.take(), caret, update, engine.published, last_host)
    });
    let host_interrupt = interrupt.filter(|old| owner.is_none() && app_wrote.is_some_and(|(id, _)| id == *old));
    let written = if owner.is_none() && interrupt.is_none() {
        None
    } else if host_interrupt.is_some() {
        Some((os::interrupt_written(ctx, viewport, app_reset), None))
    } else {
        os::clear(ctx);
        match (caret, interrupt, update) {
            (Some((id, field, caret, password)), interrupt, Some(update)) if Some(id) == owner => {
                let generation = update.context_generation;
                let out = os::Output {
                    owner: id,
                    field,
                    caret,
                    interrupt: interrupt.is_some(),
                    app_reset,
                    generation,
                    password,
                    surrounding: update.surrounding_text,
                    cause: update.change_cause,
                };
                Some((os::write(ctx, viewport, out), Some(generation)))
            }
            // The old owner still gets an output in the pass it lost focus, or the OS never interrupts. It names the
            // context the OS composes in: the last one published, or the one the app's editor wrote last.
            (_, Some(old), _) => {
                let generation = host.filter(|host| host.owner == old).map_or(published.unwrap_or_default(), |host| host.generation);
                let out = os::Output {
                    owner: old,
                    field: Rect::NOTHING,
                    caret: Rect::NOTHING,
                    interrupt: true,
                    app_reset,
                    generation,
                    password: false,
                    surrounding: IMESurroundingText::Unavailable,
                    cause: ImeChangeCause::Other,
                };
                Some((os::write(ctx, viewport, out), None))
            }
            _ => None,
        }
    };
    // The app's request counts as its own only when the published output carries it: egui's own output when the
    // engine wrote none, else the engine's.
    let carried = app_reset.filter(|id| written.as_ref().is_none_or(|(reset, _)| *reset == Some(*id)));
    with(ctx, viewport, |engine| {
        if let Some((reset, generation)) = written {
            if generation.is_some() {
                engine.published = generation;
            }
            if interrupt.is_some() {
                engine.reset = reset;
            }
        }
        if let Some(id) = carried
            && !engine.host_resets.contains(&id)
        {
            engine.host_resets.push(id);
            // Completions arrive in request order: the latest request's completion ends the interrupted composition,
            // whichever request the fence waited for.
            if engine.stale {
                engine.reset = Some(id);
            }
        }
    });
}
