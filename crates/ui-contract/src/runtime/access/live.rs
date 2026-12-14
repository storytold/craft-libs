//! Announcements: transient text goes through `announce`, flushed at the end of each pass as one status node and
//! returned in `FrameOutput` for tests. The status node keeps an announcement for [`HOLD`] seconds, not only for
//! its own frame: the host may drop the tree of a frame that comes soon after the last one it handed to the platform
//! adapter, and the first tree handed over after that must still carry the text.

use super::Politeness;
use crate::runtime::egui::{access as adapter, pass, sizing};
use crate::runtime::env::Label;
use crate::runtime::frame::{self, PerViewport};
use crate::runtime::memory::global;
use egui::{Context, FullOutput, Id, IdMap, ViewportId};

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
}

/// How long the status node keeps an announcement after its frame, in seconds. The host hands the tree to the
/// platform adapter at most every 100 ms and repaints at the end of that interval, so a tree built at least 100 ms
/// after the announcement exists; the rest is for the frame that repaint comes in.
const HOLD: f64 = 0.25;

/// What the frame has announced so far in one viewport.
#[derive(Default)]
pub(crate) struct Announced {
    frame: u64,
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
    pass_limit: usize,
    pass_time: f64,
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

/// Reports a group's focused item. Its label is announced when an accepted pass first shows focus on that item.
#[doc(hidden)]
pub fn announce_focus_entry(ctx: &Context, group: Id, item: Id, label: Option<Label>) {
    if crate::runtime::measure::effect(ctx, "announce_focus_entry") {
        crate::runtime::replay::journal(
            ctx,
            || (group, item, label.clone()),
            |ctx, (group, item, label)| announce_focus_entry(ctx, *group, *item, label.clone()),
        );
        PerViewport::<Announced>::with(ctx, pass::current_viewport(ctx), |announced| {
            announced.pending_focus.push(FocusEntry { group, item, label });
        });
    }
}

/// The begin hook: the first pass of a frame starts with no announcements of its own and drops the held ones that are
/// older than [`HOLD`]; a discarded pass of the frame keeps them, so the pass that is shown still carries the status
/// node.
pub(crate) fn begin_pass(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let frame = pass::frame_nr(ctx, viewport);
    let now = pass::now(ctx);
    let pass_limit = pass::first_of_frame(ctx).then(|| ctx.options(|options| options.max_passes.get()));
    PerViewport::<Announced>::with(ctx, viewport, |announced| {
        announced.pending_focus.clear();
        announced.pass_time = now;
        if let Some(limit) = pass_limit {
            announced.pass_limit = limit;
        }
        if announced.frame != frame {
            announced.frame = frame;
            for said in std::mem::take(&mut announced.texts) {
                announced.held.retain(|old| old.text != said.text || old.politeness != said.politeness);
                announced.held.push(said);
            }
            announced.held.retain(|said| (0.0..HOLD).contains(&(now - said.at)));
            announced.previous = std::mem::take(&mut announced.current);
            announced.previous_marked = std::mem::take(&mut announced.current_marked);
        }
    });
}

/// The end hook: the status node of the viewport, one live node every frame that holds the frame's announcements and
/// the held ones, empty when there are none. A frame without announcements of its own writes the text of the frame
/// before it again, repeat marker included, so a held announcement is not read twice.
pub(crate) fn end_pass(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let (text, assertive) = status_text(ctx, viewport);
    adapter::write_status(ctx, status_id(viewport), &text, assertive);
}

/// Publishes focus entries after egui runs every end hook and collects the pass's discard requests.
pub(crate) fn finish_pass(ctx: &Context, viewport: ViewportId, output: &mut FullOutput) {
    let accepted = PerViewport::<Announced>::with(ctx, viewport, |announced| {
        if sizing::output_will_rerun(output, announced.pass_limit) {
            return None;
        }
        announced.focused.retain(|group, _| announced.pending_focus.iter().any(|entry| entry.group == *group));
        let mut labels = Vec::new();
        for entry in announced.pending_focus.drain(..) {
            let previous = announced.focused.insert(entry.group, entry.item);
            if previous != Some(entry.item)
                && let Some(label) = entry.label
            {
                labels.push(label);
            }
        }
        Some((announced.pass_time, labels))
    });
    let Some((at, entries)) = accepted else { return };
    if entries.is_empty() {
        return;
    }
    for label in entries {
        record(ctx, viewport, at, label.as_str().to_owned(), Politeness::Polite);
    }
    let (text, assertive) = status_text(ctx, viewport);
    adapter::write_output_status(output, status_id(viewport), &text, assertive);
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
