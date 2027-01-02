//! Resetting and interrupting the OS composition, and the IME events and output.

use super::input::Arrived;
use egui::{Context, Event, ImeEvent, Rect, ViewportId};

/// An IME event as the engine reads it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Raw {
    Preedit {
        text: String,
        cursor_chars: Option<std::ops::Range<usize>>,
    },
    /// `waited` is whether the key stage held the event from an earlier frame (`Arrived::past_ime`), so the keys of the
    /// frame after it arrived come no later than this event does. `typed` is whether the host also sent the text as typed
    /// text before this event of the same frame (`ime::split_after_typed`).
    Commit {
        text: String,
        waited: bool,
        typed: bool,
    },
    /// The input method deletes characters around the caret or the marked text.
    DeleteSurrounding {
        before: usize,
        after: usize,
    },
    /// The same, counted in bytes of UTF-8 text (winit on macOS and Wayland).
    DeleteSurroundingBytes {
        before: usize,
        after: usize,
    },
    /// The OS finished the reset with this request id.
    ResetCompleted(egui::ImeResetId),
    /// The integration dropped the reset request with this id; no completion follows.
    ResetRetired(egui::ImeResetId),
    /// The window lost the focus, which ends a composition. The event stays in egui's input; the engine queues this at
    /// its place.
    WindowLeft,
}

/// Removes the IME events `take` names from `events`, and the other events `drop` names, and returns the IME events the
/// engine reads (`read`) in order, each with its place: how many of the events left in `events` arrived before it. The key
/// stage numbers the events it reads by the same places (`keys::input_hook`), so an editor gets the two in the order they
/// arrived. `drop` is asked once for each event, in the frame it first comes here: one the key stage then holds for the
/// next frame, as after an Undo, is not the key that confirmed a commit before it.
pub(crate) fn take_events(events: &mut Vec<Arrived>, take: impl Fn(&Event) -> bool, drop: impl Fn(&Event) -> bool) -> Vec<(Arrived, usize)> {
    let mut taken = Vec::new();
    let mut kept = 0;
    events.retain_mut(|arrived| {
        let event = &arrived.event;
        if take(event)
            && let Some(raw) = raw_of(arrived)
        {
            if raw.is_some() {
                taken.push((arrived.clone(), kept));
            }
            return false;
        }
        let keep = arrived.past_ime || !drop(event);
        arrived.past_ime = true;
        kept += usize::from(keep);
        keep
    });
    taken
}

/// The IME event `arrived` is, as the engine reads it, for the engine to follow an app's own editor through the events
/// it leaves to egui.
pub(crate) fn read(arrived: &Arrived) -> Option<Raw> {
    raw_of(arrived).flatten()
}

/// What the IME engine reads from `arrived`: `None` for an event that is not the engine's, `Some(None)` for one it takes
/// and ignores.
fn raw_of(arrived: &Arrived) -> Option<Option<Raw>> {
    let raw = match &arrived.event {
        Event::Ime(ime) => match ime {
            ImeEvent::Preedit { text, active_range_chars } => Some(Raw::Preedit { text: text.clone(), cursor_chars: active_range_chars.clone() }),
            ImeEvent::Commit(text) => Some(Raw::Commit { text: text.clone(), waited: arrived.past_ime, typed: false }),
            ImeEvent::DeleteSurrounding { before_chars, after_chars } => Some(Raw::DeleteSurrounding { before: *before_chars, after: *after_chars }),
            ImeEvent::DeleteSurroundingBytes { before_bytes, after_bytes } => {
                Some(Raw::DeleteSurroundingBytes { before: *before_bytes, after: *after_bytes })
            }
            _ => None,
        },
        Event::ImeResetCompleted { request_id } => Some(Raw::ResetCompleted(*request_id)),
        Event::ImeResetRetired { request_id } => Some(Raw::ResetRetired(*request_id)),
        _ => return None,
    };
    Some(raw)
}

/// What the engine writes into `PlatformOutput.ime`.
pub(crate) struct Output {
    pub owner: egui::Id,
    pub field: Rect,
    pub caret: Rect,
    /// Interrupt the OS composition and ask for a reset.
    pub interrupt: bool,
    /// The reset request the app's own editor asked for this pass (`app_reset`), which an interrupt publishes instead
    /// of asking a new one: egui keeps one unpublished request per viewport, so a new one would replace the app's.
    pub app_reset: Option<egui::ImeResetId>,
    /// The context generation the tracker gave the owner: it changes when the owner, its epoch, its focus or its
    /// purpose changes, and stays for ordinary edits.
    pub generation: u64,
    pub password: bool,
    /// The bounded committed text around the caret, or `Unavailable`.
    pub surrounding: egui::output::IMESurroundingText,
    /// Whether the input method made the change to `surrounding`, as the tracker proved it from the receipts.
    pub cause: egui::output::ImeChangeCause,
}

/// Writes the pass's IME output; egui reads it only when it is `Some` at the end of the pass. Returns the reset
/// request an interrupt published, the app's own when it asked for one: its completion is the one that matches
/// (`None` when the ids ran out).
pub(crate) fn write(ctx: &Context, viewport: ViewportId, out: Output) -> Option<egui::ImeResetId> {
    let reset = out.interrupt.then(|| out.app_reset.or_else(|| ctx.request_ime_reset(viewport))).flatten();
    ctx.output_mut(|output| {
        let mut ime = egui::output::IMEOutput::new(
            out.owner,
            out.generation,
            if out.password { egui::IMEPurpose::Password } else { egui::IMEPurpose::Normal },
            out.field,
            out.caret,
        );
        ime.should_interrupt_composition = out.interrupt;
        ime.reset_request = reset;
        ime.surrounding_text = out.surrounding;
        ime.change_cause = out.cause;
        output.ime = Some(ime);
    });
    reset
}

/// The reset request the app asked for this pass, as egui publishes it at the end of the pass: one asked through
/// `Context::request_ime_reset`, which replaces the IME output's own `reset_request`, or else the one the app wrote
/// there.
pub(crate) fn app_reset(ctx: &Context, viewport: ViewportId) -> Option<egui::ImeResetId> {
    ctx.pending_ime_reset(viewport).or_else(|| ctx.output(|output| output.ime.as_ref().and_then(|ime| ime.reset_request)))
}

/// Interrupts the composition of the IME output the app's own editor wrote this pass, in its context, and asks for a
/// reset. An editor that asked for its own reset this pass (`app`, from `app_reset`) keeps its request, so the platform
/// answers the app's id and the app gets its completion. Returns the reset request the output carries, as `write` does.
pub(crate) fn interrupt_written(ctx: &Context, viewport: ViewportId, app: Option<egui::ImeResetId>) -> Option<egui::ImeResetId> {
    let reset = app.or_else(|| ctx.request_ime_reset(viewport));
    ctx.output_mut(|output| {
        if let Some(ime) = &mut output.ime {
            ime.should_interrupt_composition = true;
            ime.reset_request = reset;
        }
    });
    reset
}

/// Drops what `TextEdit` wrote in a pass whose IME output the engine writes.
pub(crate) fn clear(ctx: &Context) {
    ctx.output_mut(|output| output.ime = None);
}
