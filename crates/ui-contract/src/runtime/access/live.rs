//! Announcements: transient text goes through `announce`, flushed at the end of each pass as one status node and
//! returned in `FrameOutput` for tests. The status node keeps an announcement for [`HOLD`] seconds, not only for
//! its own frame: the host may drop the tree of a frame that comes soon after the last one it handed to the platform
//! adapter, and the first tree handed over after that must still carry the text.

use super::Politeness;
use crate::runtime::egui::{access as adapter, focus as egui_focus, pass, repaint};
use crate::runtime::env::Label;
use crate::runtime::frame::{self, PerViewport};
use crate::runtime::memory::global;
use egui::{Context, Id, IdMap, ViewportId};

/// One announcement and the time of the frame that made it.
struct Said {
    text: String,
    politeness: Politeness,
    at: f64,
}

struct FocusEntry {
    group: Id,
    item: Id,
    label: Option<Label>,
    /// The egui widget that held focus when the group reported the item.
    focus: Option<Id>,
    /// Focus moved to another widget before the pass ended, so the pass does not show it where the group saw it.
    left: bool,
}

/// How long the status node keeps an announcement after its frame, in seconds. The host hands the tree to the
/// platform adapter at most every 100 ms and repaints at the end of that interval, so a tree built at least 100 ms
/// after the announcement exists; the rest is for the frame that repaint comes in.
const HOLD: f64 = 0.25;

/// What the frame has announced so far in one viewport.
#[derive(Default)]
pub(crate) struct Announced {
    texts: Vec<Said>,
    /// The announcements of earlier frames that the status node still carries, oldest first.
    held: Vec<Said>,
    /// The announcements of the previous frame, and whether its status text carried the repeat marker.
    previous: String,
    previous_marked: bool,
    /// The same for this frame, as its last pass wrote it.
    current: String,
    current_marked: bool,
    /// Focus on the last accepted pass, keyed by the group that reported it.
    focused: IdMap<Id>,
    pending_focus: Vec<FocusEntry>,
}

/// Ends the text of a status that repeats the previous frame's: some platform adapters raise a live-region event
/// only when the live node's text changes. Alternates, so three equal frames in a row still differ pairwise.
const REPEAT_MARK: char = '\u{200b}';

/// Announces `text`; for code without a context. Components call `cx.announce`. The same announcement made again
/// in the frame (the code ran in a discarded pass too) is kept once.
pub fn announce(ctx: &Context, text: impl Into<String>, politeness: Politeness) {
    if !crate::runtime::measure::effect(ctx, "announce") {
        return;
    }
    record(ctx, pass::current_viewport(ctx), pass::now(ctx), text.into(), politeness);
}

fn record(ctx: &Context, viewport: ViewportId, at: f64, text: String, politeness: Politeness) {
    let new = PerViewport::<Announced>::with(ctx, viewport, |announced| {
        let seen = announced.texts.iter().any(|old| old.text == text && old.politeness == politeness);
        if !seen {
            announced.texts.push(Said { text: text.clone(), politeness, at });
        }
        !seen
    });
    if new {
        frame::announce(ctx, text);
    }
}

/// Reports a group's focused item. Its label is announced when an accepted pass first shows focus on that item: a pass
/// that moves focus on after the report announces nothing for it, and the next pass reports where focus went.
#[doc(hidden)]
pub fn announce_focus_entry(ctx: &Context, group: Id, item: Id, label: Option<Label>) {
    if crate::runtime::measure::effect(ctx, "announce_focus_entry") {
        crate::runtime::replay::journal(
            ctx,
            || (group, item, label.clone()),
            |ctx, (group, item, label)| announce_focus_entry(ctx, *group, *item, label.clone()),
        );
        let focus = egui_focus::focused(ctx);
        let will_announce = PerViewport::<Announced>::with(ctx, pass::current_viewport(ctx), |announced| {
            let will_announce = label.is_some() && announced.focused.get(&group) != Some(&item);
            announced.pending_focus.push(FocusEntry { group, item, label, focus, left: false });
            will_announce
        });
        if will_announce {
            repaint::request(ctx);
        }
    }
}

/// The end hook, once the pass's focus moves are made: marks the focus entries that focus left after they were reported.
/// The next pass reports them again if focus is still on their item.
pub(crate) fn end_focus(ctx: &Context) {
    let focus = egui_focus::focused(ctx);
    let left = PerViewport::<Announced>::with(ctx, pass::current_viewport(ctx), |announced| {
        let mut any = false;
        for entry in announced.pending_focus.iter_mut().filter(|entry| entry.focus != focus) {
            entry.left = true;
            any = true;
        }
        any
    });
    if left {
        repaint::request(ctx);
    }
}

/// At a new frame, announce focus entries from the preceding frame's last pass and expire held announcements.
/// On a rerun, drop the discarded pass's focus entries and keep the frame's announcements.
pub(crate) fn begin_pass(ctx: &Context, restarted: bool) {
    let viewport = pass::current_viewport(ctx);
    let now = pass::now(ctx);
    let new_frame = pass::first_of_frame(ctx);
    let entries = PerViewport::<Announced>::with(ctx, viewport, |announced| {
        let mut pending_focus = std::mem::take(&mut announced.pending_focus);
        if restarted {
            pending_focus.clear();
            announced.focused.clear();
        }
        if !new_frame {
            return Vec::new();
        }
        for said in std::mem::take(&mut announced.texts) {
            announced.held.retain(|old| old.text != said.text || old.politeness != said.politeness);
            announced.held.push(said);
        }
        announced.held.retain(|said| (0.0..HOLD).contains(&(now - said.at)));
        announced.previous = std::mem::take(&mut announced.current);
        announced.previous_marked = std::mem::take(&mut announced.current_marked);
        announced.focused.retain(|group, _| pending_focus.iter().any(|entry| entry.group == *group));
        let mut labels = Vec::new();
        // An entry focus left keeps its group's last item, so focus that moved within the item announces it no second time.
        for entry in pending_focus.into_iter().filter(|entry| !entry.left) {
            let previous = announced.focused.insert(entry.group, entry.item);
            if previous != Some(entry.item)
                && let Some(label) = entry.label
            {
                labels.push(label);
            }
        }
        labels
    });
    for label in entries {
        record(ctx, viewport, now, label.as_str().to_owned(), Politeness::Polite);
    }
}

/// The end hook: the status node of the viewport, one live node every frame that holds the frame's announcements and
/// the held ones, empty when there are none. A frame without announcements of its own writes the text of the frame
/// before it again, repeat marker included, so a held announcement is not read twice.
pub(crate) fn end_pass(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let (text, assertive) = status_text(ctx, viewport);
    adapter::write_status(ctx, status_id(viewport), &text, assertive);
}

fn status_text(ctx: &Context, viewport: ViewportId) -> (String, bool) {
    PerViewport::<Announced>::with(ctx, viewport, |announced| {
        // Held announcements first; one the frame makes again moves to its own place.
        let held = announced.held.iter().filter(|old| !announced.texts.iter().any(|new| new.text == old.text && new.politeness == old.politeness));
        let said: Vec<&Said> = held.chain(announced.texts.iter()).collect();
        let assertive = said.iter().any(|said| said.politeness == Politeness::Assertive);
        let plain = said.iter().map(|said| said.text.as_str()).collect::<Vec<_>>().join(". ");
        let repeats = !plain.is_empty() && plain == announced.previous;
        let marked = repeats && (announced.previous_marked != !announced.texts.is_empty());
        let mut text = plain.clone();
        if marked {
            text.push(REPEAT_MARK);
        }
        announced.current = plain;
        announced.current_marked = marked;
        (text, assertive)
    })
}

fn status_id(viewport: ViewportId) -> egui::Id {
    global("access.status", viewport)
}
