//! The Quit menu item, a window close held for unsaved documents, and [`CloseGuard`]: the
//! unsaved-changes decision for closing documents, closing all, quitting and Revert.

#[cfg(feature = "ui")]
use egui::{Context, ViewportCommand, ViewportId};

/// The id of a Quit menu item that asks the app first.
///
/// An app that builds its own native app menu (muda, any version) gives its Quit item this id,
/// instead of using muda's `PredefinedMenuItem::quit`, which ends the process without asking, and
/// passes its menu events to [`on_menu_event`].
pub const QUIT_MENU_ID: &str = "craft-quit.quit";

/// Handle a native menu event by the id of the item chosen. For [`QUIT_MENU_ID`], asks the root
/// window to close (`ViewportCommand::Close`), so the app's unsaved-changes check runs as it does
/// for the close button. With [`set_peer_windows`] on, no window is asked to close: the app reads
/// `craft_ui::runtime::windows::take_peer_quit` in root logic before asking each document (craft-libs#5013).
/// Returns whether the item was Quit;
/// other items are left to the caller. Safe to call from a menu-event handler between frames:
/// egui keeps the command for the next frame.
#[cfg(feature = "ui")]
pub fn on_menu_event(ctx: &Context, id: &str) -> bool {
    if id != QUIT_MENU_ID {
        return false;
    }
    ctx.data_mut(|d| d.insert_temp(quit_id(), true));
    if peer_windows(ctx) {
        ctx.request_repaint_of(ViewportId::ROOT);
    } else {
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
    }
    true
}

#[cfg(feature = "ui")]
fn quit_id() -> egui::Id {
    egui::Id::unique("craft-quit.quit-asked")
}

#[cfg(feature = "ui")]
fn peers_id() -> egui::Id {
    egui::Id::unique("craft-quit.peer-windows")
}

/// Whether the app keeps its documents in peer windows with a hidden root that holds no
/// document (craft-libs#5013): Quit then goes to the app through [`take_quit_asked`], not to the
/// root's close. Set once, when the app starts; off by default (one main window).
#[cfg(feature = "ui")]
pub fn set_peer_windows(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(peers_id(), on));
}

#[cfg(feature = "ui")]
fn peer_windows(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.get_temp::<bool>(peers_id())).unwrap_or(false)
}

/// True once after [`on_menu_event`] handled Quit: an app with several document windows quits the
/// app, rather than closing the main window's document, for the root's close; with
/// [`set_peer_windows`] the runtime consumes this in `take_peer_quit` to check drafts and modals first.
#[cfg(feature = "ui")]
pub fn take_quit_asked(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(quit_id())).unwrap_or(false)
}

/// Holds a window close while the app asks about unsaved documents. Call in `logic` when the
/// root window was asked to close and `unsaved` documents exist: it sends `CancelClose` and
/// returns `true`, and the app starts a [`CloseGuard`] for [`CloseScope::Quit`]. Without unsaved
/// documents it returns `false` and the close goes on.
// pc: crates/ui-egui/src/dialogs/discard_ui.rs:124 `guard_window_close`.
#[cfg(feature = "ui")]
pub fn intercept_close(ctx: &Context, unsaved: bool) -> bool {
    if !unsaved || ctx.viewport_id() != ViewportId::ROOT || !ctx.input(|i| i.viewport().close_requested()) {
        return false;
    }
    if !peer_windows(ctx) {
        let _ = take_quit_asked(ctx);
    }
    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
    ctx.send_viewport_cmd(ViewportCommand::Focus);
    true
}

/// What the user set out to do; it decides the question's wording and what Cancel stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloseScope {
    /// Close one or more documents (a tab's close box, File › Close, Close All).
    Close,
    /// File › Exit / Quit, the window's close box, the Quit menu item.
    Quit,
    /// File › Revert on one document: "Revert … to the last saved version?".
    Revert,
}

/// The user's answer for one document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloseAnswer {
    /// Save the document, then close it.
    Save,
    /// Close the document and discard its changes.
    DontSave,
    /// Keep the document open and end the whole close operation.
    Cancel,
}

/// What the app does next after an answer or a save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardStep<D> {
    /// Save `D` (Save As when it has no file); then report [`CloseGuard::saved`],
    /// [`CloseGuard::save_failed`] (a cancelled step) or [`CloseGuard::retry_after_failure`]
    /// (a write that failed).
    Save(D),
    /// Close `D` without saving.
    Discard(D),
    /// Ask about the next document: show the prompt for [`CloseGuard::current`].
    Ask(D),
    /// Cancel stopped the whole operation; nothing more closes and a quit does not happen.
    Cancelled,
    /// Every document is answered and closed: finish the operation (close the window, quit).
    Finished,
}

/// The unsaved-changes decision, one document at a time, egui-free. The app keeps one while
/// the operation runs: it asks the current document's question (craft-ui's
/// `UnsavedChangesDialog` in a pass, or `HostedUnsavedChangesDialog` on a dialog host), feeds the
/// answer in, saves or discards as told, and finishes or stops
/// on the step it gets back. `D` is the app's document id.
///
/// - Documents are asked in the order given. [`CloseAnswer::Cancel`] at any point ends the
///   operation ([`GuardStep::Cancelled`]); documents already closed stay closed.
/// - "Apply to All" (spec question 3): [`answer_all`](CloseGuard::answer_all) applies one answer
///   to every remaining document, Save included: each is saved in turn, and a cancelled Save As
///   or a failed save stops the operation.
/// - A failed save keeps the document open and stops the operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseGuard<D> {
    scope: CloseScope,
    pending: std::collections::VecDeque<D>,
    saving: Option<D>,
    apply_to_all: Option<CloseAnswer>,
    cancelled: bool,
}

impl<D: Clone + PartialEq> CloseGuard<D> {
    /// Starts the decision for `modified`, the documents with unsaved changes in asking order.
    /// An empty list is already [`GuardStep::Finished`].
    pub fn new(scope: CloseScope, modified: impl IntoIterator<Item = D>) -> Self {
        Self { scope, pending: modified.into_iter().collect(), saving: None, apply_to_all: None, cancelled: false }
    }

    /// What the guard was started for.
    pub fn scope(&self) -> CloseScope {
        self.scope
    }

    /// The document whose question is open, if any.
    pub fn current(&self) -> Option<&D> {
        self.pending.front()
    }

    /// How many documents still wait, the current one included; the prompt shows "Apply to All"
    /// when it is more than one.
    pub fn remaining(&self) -> usize {
        self.pending.len()
    }

    /// The user answered for the current document.
    // pc: crates/ui-egui/src/dialogs/discard_ui.rs:343 `apply` and :149 `advance`.
    pub fn answer(&mut self, answer: CloseAnswer) -> GuardStep<D> {
        if self.cancelled {
            return GuardStep::Cancelled;
        }
        // A save is still running: the question is not open.
        if let Some(doc) = &self.saving {
            return GuardStep::Save(doc.clone());
        }
        let Some(doc) = self.pending.front().cloned() else { return GuardStep::Finished };
        match answer {
            CloseAnswer::Save => {
                self.saving = Some(doc.clone());
                GuardStep::Save(doc)
            }
            CloseAnswer::DontSave => GuardStep::Discard(doc),
            CloseAnswer::Cancel => self.cancel(),
        }
    }

    /// The user answered with "Apply to All": the same answer for every remaining document.
    // new: Photoshop's Apply to All; PhotoCraft asks one by one.
    pub fn answer_all(&mut self, answer: CloseAnswer) -> GuardStep<D> {
        self.apply_to_all = Some(answer);
        self.answer(answer)
    }

    /// The document from [`GuardStep::Discard`] is closed without saving: the guard moves on.
    // new: the step after a discard; `saved` is the same for a save.
    pub fn discarded(&mut self) -> GuardStep<D> {
        if self.saving.is_none() {
            self.pending.pop_front();
        }
        self.next_step()
    }

    /// The save of the document from [`GuardStep::Save`] finished: it is closed and the guard
    /// moves on.
    // pc: crates/ui-egui/src/dialogs/discard_ui.rs:244 `saved_document`.
    pub fn saved(&mut self) -> GuardStep<D> {
        if let Some(saved) = self.saving.take()
            && self.pending.front() == Some(&saved)
        {
            self.pending.pop_front();
        }
        self.next_step()
    }

    /// A step of the save was cancelled (Save As, a replace question): the document stays open and
    /// the operation stops. For a write that failed, see [`CloseGuard::retry_after_failure`].
    // pc: crates/ui-egui/src/dialogs/discard_ui.rs:210 `save` (the `false` branch).
    pub fn save_failed(&mut self) -> GuardStep<D> {
        self.cancel()
    }

    /// The save failed for real: the saving document returns to the front of the pending ones,
    /// the apply-to-all answer clears, and the guard asks about that document again.
    pub fn retry_after_failure(&mut self) -> GuardStep<D> {
        let Some(doc) = self.saving.take() else { return self.cancel() };
        // A save keeps its document at the front until `saved`; only a document forgotten while
        // the save ran needs putting back.
        if self.pending.front() != Some(&doc) {
            self.pending.push_front(doc.clone());
        }
        self.apply_to_all = None;
        GuardStep::Ask(doc)
    }

    /// A document closed elsewhere while the guard ran (a script): it is no longer asked about.
    pub fn forget(&mut self, doc: &D) {
        self.pending.retain(|d| d != doc);
    }

    /// Whether no document is left to ask about or save, or the operation was cancelled.
    pub fn is_finished(&self) -> bool {
        self.cancelled || (self.pending.is_empty() && self.saving.is_none())
    }

    /// Whether the operation was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Ends the operation; the documents not yet answered stay open.
    fn cancel(&mut self) -> GuardStep<D> {
        self.cancelled = true;
        self.pending.clear();
        self.saving = None;
        GuardStep::Cancelled
    }

    /// The step for the front document once the previous one is settled.
    fn next_step(&mut self) -> GuardStep<D> {
        if self.cancelled {
            return GuardStep::Cancelled;
        }
        let Some(doc) = self.pending.front().cloned() else { return GuardStep::Finished };
        match self.apply_to_all {
            None => GuardStep::Ask(doc),
            Some(CloseAnswer::Save) => {
                self.saving = Some(doc.clone());
                GuardStep::Save(doc)
            }
            Some(CloseAnswer::DontSave) => GuardStep::Discard(doc),
            Some(CloseAnswer::Cancel) => self.cancel(),
        }
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    #[test]
    fn each_answer_moves_to_the_next_document_and_cancel_stops_the_rest() {
        let mut guard = CloseGuard::new(CloseScope::Close, [1, 2, 3, 4]);
        assert_eq!(guard.answer(CloseAnswer::Save), GuardStep::Save(1));
        assert_eq!(guard.saved(), GuardStep::Ask(2));
        assert_eq!(guard.answer(CloseAnswer::DontSave), GuardStep::Discard(2));
        assert_eq!(guard.discarded(), GuardStep::Ask(3));
        assert_eq!(guard.answer(CloseAnswer::Cancel), GuardStep::Cancelled);
        assert!(guard.is_cancelled() && guard.is_finished());
        assert_eq!(guard.current(), None);

        let mut guard = CloseGuard::new(CloseScope::Quit, [7]);
        assert_eq!(guard.answer(CloseAnswer::DontSave), GuardStep::Discard(7));
        assert_eq!(guard.discarded(), GuardStep::Finished);
        assert!(guard.is_finished() && !guard.is_cancelled());
        assert_eq!(CloseGuard::<u32>::new(CloseScope::Close, []).saved(), GuardStep::Finished);
    }

    #[test]
    fn a_cancelled_save_stops_the_operation_and_a_failed_one_asks_again() {
        let mut guard = CloseGuard::new(CloseScope::Close, [1, 2, 3]);
        assert_eq!(guard.answer(CloseAnswer::Save), GuardStep::Save(1));
        assert_eq!(guard.save_failed(), GuardStep::Cancelled);
        assert!(guard.is_finished() && guard.is_cancelled());
        assert_eq!(guard.current(), None);

        let mut guard = CloseGuard::new(CloseScope::Close, [1, 2, 3]);
        assert_eq!(guard.answer_all(CloseAnswer::Save), GuardStep::Save(1));
        assert_eq!(guard.retry_after_failure(), GuardStep::Ask(1));
        assert_eq!(guard.current(), Some(&1));
        assert_eq!(guard.remaining(), 3);
        assert!(!guard.is_cancelled());
        // The apply-to-all answer is gone: the next document is asked about, not saved silently.
        assert_eq!(guard.answer(CloseAnswer::DontSave), GuardStep::Discard(1));
        assert_eq!(guard.discarded(), GuardStep::Ask(2));
        // A retried save that works closes the same document.
        assert_eq!(guard.answer(CloseAnswer::Save), GuardStep::Save(2));
        assert_eq!(guard.saved(), GuardStep::Ask(3));
    }

    #[test]
    fn a_document_forgotten_during_a_failed_save_is_asked_about_again_until_forgotten_again() {
        let mut guard = CloseGuard::new(CloseScope::Close, [1, 2]);
        assert_eq!(guard.answer(CloseAnswer::Save), GuardStep::Save(1));
        guard.forget(&1);
        assert_eq!(guard.current(), Some(&2));
        assert_eq!(guard.retry_after_failure(), GuardStep::Ask(1));
        assert_eq!(guard.current(), Some(&1));
        assert_eq!(guard.remaining(), 2);
        // 1 closed elsewhere: the app forgets it again and asks about the next document.
        guard.forget(&1);
        assert_eq!(guard.current(), Some(&2));
        assert_eq!(guard.answer(CloseAnswer::DontSave), GuardStep::Discard(2));
        assert_eq!(guard.discarded(), GuardStep::Finished);

        let mut guard = CloseGuard::new(CloseScope::Quit, [5]);
        assert_eq!(guard.answer(CloseAnswer::Save), GuardStep::Save(5));
        guard.forget(&5);
        assert_eq!(guard.current(), None);
        assert!(!guard.is_finished(), "the save of 5 is still running");
        assert_eq!(guard.retry_after_failure(), GuardStep::Ask(5));
        guard.forget(&5);
        assert!(guard.is_finished() && !guard.is_cancelled());
        assert_eq!(guard.current(), None);
    }
}

#[cfg(all(test, feature = "ui"))]
mod tests {
    use egui::RawInput;

    use super::*;

    #[test]
    fn quit_from_a_child_viewport_still_asks_the_root_to_close() {
        let ctx = Context::default();
        let child = ViewportId::from_hash_of("document-child");
        let mut input = RawInput { viewport_id: child, ..RawInput::default() };
        input.viewports.entry(child).or_default().parent = Some(ViewportId::ROOT);
        let mut out = ctx.run_ui(input, |ui| {
            assert_eq!(ui.ctx().viewport_id(), child);
            assert!(on_menu_event(ui.ctx(), QUIT_MENU_ID));
        });
        out.textures_delta.clear(); // not painted
        let root_commands = out.viewport_output.get(&ViewportId::ROOT).map(|o| o.commands.as_slice()).unwrap_or_default();
        let child_commands = out.viewport_output.get(&child).map(|o| o.commands.as_slice()).unwrap_or_default();
        assert!(root_commands.contains(&ViewportCommand::Close), "root unsaved handling decides whether the app exits");
        assert!(!child_commands.contains(&ViewportCommand::Close), "Quit must not just close the current child");
    }

    #[test]
    fn refusing_a_root_quit_does_not_turn_the_next_close_into_quit() {
        let ctx = Context::default();
        assert!(on_menu_event(&ctx, QUIT_MENU_ID));
        for first in [true, false] {
            let mut input = RawInput::default();
            input.viewports.entry(ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            let mut out = ctx.run_ui(input, |ui| {
                if first {
                    assert!(intercept_close(ui.ctx(), true));
                } else {
                    assert!(!take_quit_asked(ui.ctx()), "closing a document after Cancel must not quit the app");
                }
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn with_peer_windows_quit_closes_no_window() {
        let ctx = Context::default();
        set_peer_windows(&ctx, true);
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            assert!(on_menu_event(ui.ctx(), QUIT_MENU_ID));
        });
        out.textures_delta.clear(); // not painted
        let closes = out.viewport_output.values().any(|o| o.commands.contains(&ViewportCommand::Close));
        assert!(!closes, "the hidden root holds no document; the app asks each window itself");
        assert!(take_quit_asked(&ctx));
    }

    #[test]
    fn the_app_learns_once_that_a_root_close_is_a_quit() {
        let ctx = Context::default();
        assert!(!take_quit_asked(&ctx), "a close box is not a quit");
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            on_menu_event(ui.ctx(), QUIT_MENU_ID);
        });
        out.textures_delta.clear(); // not painted
        assert!(take_quit_asked(&ctx));
        assert!(!take_quit_asked(&ctx), "reported once");
    }
}
