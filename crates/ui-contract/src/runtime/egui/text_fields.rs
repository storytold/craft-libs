//! How long the state of a text field outlives the field: the caret, the selection and the undo history egui keeps by
//! widget id, and what the text part keeps beside them. egui never drops them, so an app that shows a field under a new
//! id for each document would keep every one of them.

use super::pass;
use crate::runtime::pass_state;
use egui::{Context, Id, IdMap, IdSet, ViewportId};
use std::collections::VecDeque;

/// How many places whose fields left the screen keep the state of those fields. The fields that leave in the same frame
/// (those of one tab) count as one place.
const PLACES: usize = 32;

/// The fewest fields that left the screen that keep their state, however many places they were in: a list that scrolls
/// its fields out of view one by one takes the state of a tab that is not shown only after this many. The last
/// [`PLACES`] can hold more.
const FIELDS: usize = 256;

/// The text widgets of a component whose shown life has not ended.
#[derive(Clone)]
struct Owned {
    /// The last frame the component showed a text widget in.
    frame: u64,
    /// The last frame it showed each of them in.
    widgets: IdMap<u64>,
}

/// The text widgets that have state.
#[derive(Clone, Default)]
pub(crate) struct Fields {
    /// Those of the components whose shown life has not ended, by component. A component that stays while it shows no
    /// text widget keeps those it showed last.
    shown: IdMap<Owned>,
    /// Those that left the screen, place by place, with the frame they left in, the longest ago first. A place copied
    /// from another context has no frame: that one's frames are not those of this context.
    left: VecDeque<(Option<Departure>, IdSet)>,
}

/// The frame of a window that widgets left the screen in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Departure {
    viewport: ViewportId,
    /// The window's own frame, or `None` for a closed window, which counts none.
    frame: Option<u64>,
    /// The frame of the main window. A window that opens again counts its own frames from zero.
    root_frame: u64,
}

impl Departure {
    /// The running frame of the window whose pass runs.
    fn running(ctx: &Context) -> Self {
        let viewport = pass::current_viewport(ctx);
        Self { viewport, frame: Some(pass::frame_nr(ctx, viewport)), root_frame: pass::root_frame_nr(ctx) }
    }
}

impl Fields {
    /// Records that `owner` shows `widget` in `frame`, and gives the widgets `owner` no longer shows.
    fn show(&mut self, owner: Id, widget: Id, frame: u64) -> Vec<Id> {
        let owned = self.shown.entry(owner).or_insert_with(|| Owned { frame, widgets: IdMap::default() });
        let mut missing = Vec::new();
        if owned.frame != frame {
            // The component's first text widget of this frame: the ones it did not show in its frame before are gone.
            let before = std::mem::replace(&mut owned.frame, frame);
            owned.widgets.retain(|&widget, &mut seen| {
                if seen != before {
                    missing.push(widget);
                }
                seen == before
            });
        }
        if owned.widgets.insert(widget, frame).is_none() {
            missing.retain(|gone| *gone != widget);
            for (_, place) in &mut self.left {
                place.remove(&widget);
            }
            self.left.retain(|(_, place)| !place.is_empty());
        }
        missing
    }

    /// Adds `widgets`, which left the screen in `frame`.
    fn leave(&mut self, widgets: &[Id], frame: Departure) {
        if widgets.is_empty() {
            return;
        }
        // Not only the last place: a window that opens in the middle of the frame of another one leaves its own between
        // two of that frame's.
        match self.left.iter_mut().rev().find(|(at, _)| *at == Some(frame)) {
            Some((_, place)) => place.extend(widgets),
            None => self.left.push_back((Some(frame), widgets.iter().copied().collect())),
        }
    }

    /// Takes out the widgets of the places that left the longest ago and are past the limits.
    fn past_limits(&mut self) -> Vec<Id> {
        let mut gone = Vec::new();
        if self.left.len() <= PLACES {
            return gone;
        }
        let mut fields = self.left_len();
        while self.left.len() > PLACES
            && let Some(oldest) = self.left.front().map(|(_, place)| place.len())
            && fields - oldest >= FIELDS
        {
            fields -= oldest;
            gone.extend(self.left.pop_front().into_iter().flat_map(|(_, place)| place));
        }
        gone
    }

    /// How many widgets that left the screen have state.
    fn left_len(&self) -> usize {
        self.left.iter().map(|(_, place)| place.len()).sum()
    }
}

/// Records that the component `owner` shows the text widget `widget` in this pass. A widget that comes back no longer
/// counts as one that left.
pub(super) fn note(ctx: &Context, owner: Id, widget: Id) {
    if crate::runtime::measure::active(ctx) {
        return;
    }
    let frame = Departure::running(ctx);
    let left = pass_state::with::<Fields, _>(ctx, |fields| {
        let left = fields.show(owner, widget, frame.frame.unwrap_or_default());
        fields.leave(&left, frame);
        left
    });
    forget_idle_places(ctx, &left);
}

/// The shown lives of `owners` ended (`memory::evict`, `memory::end_shown`): their widgets keep their state while they
/// are among the last to leave. Each owner comes with the window it was in: one pass can end those of several closed
/// windows, and each window is a place of its own.
pub(crate) fn owners_left(ctx: &Context, owners: &IdMap<ViewportId>) {
    let left = pass_state::with::<Fields, _>(ctx, |fields| {
        owners.iter().filter_map(|(owner, viewport)| Some((*viewport, fields.shown.remove(owner)?.widgets))).collect::<Vec<_>>()
    });
    let running = Departure::running(ctx);
    for (viewport, widgets) in left {
        let frame = if viewport == running.viewport { running } else { Departure { viewport, frame: None, ..running } };
        let widgets: Vec<Id> = widgets.into_keys().collect();
        pass_state::with::<Fields, _>(ctx, |fields| fields.leave(&widgets, frame));
        forget_idle_places(ctx, &widgets);
    }
}

/// Drops where the last idle runs of the widgets that `left` the screen put their lines.
fn forget_idle_places(ctx: &Context, left: &[Id]) {
    for widget in left {
        super::text_edit::forget_idle_place(ctx, *widget);
    }
}

/// Drops everything kept of the widgets that left the longest ago and are past the limits. The begin hook runs it for
/// the frame before (`frame::begin_pass`), so a widget that came back in that frame keeps its state wherever in the
/// frame it was drawn. A pass that runs in place of a discarded one drops nothing: a widget can still come back in it,
/// and until egui begins the next pass no hook knows whether the last one stays. Neither does the pass of a window that
/// another one opened in the middle of its own: a widget can come back in the rest of that one.
pub(crate) fn drop_past_limits(ctx: &Context) {
    if !pass::first_of_frame(ctx) || pass_state::active_passes(ctx).len() > 1 {
        return;
    }
    for widget in pass_state::with::<Fields, _>(ctx, Fields::past_limits) {
        super::text_edit::forget(ctx, widget);
    }
}

/// `to` got a copy of `from`'s memory in place of its own (`memory::fork_into`): the copied widgets' state goes there
/// by the same limits. Returns the components whose widgets show, whose shown lives have to end in `to` as well.
pub(crate) fn adopt_copied(from: &Context, to: &Context) -> Vec<Id> {
    let mut copied = pass_state::with::<Fields, _>(from, |fields| fields.clone());
    for (frame, _) in &mut copied.left {
        *frame = None;
    }
    let owners = copied.shown.keys().copied().collect();
    pass_state::with::<Fields, _>(to, |fields| *fields = copied);
    owners
}

/// How many text widgets have state, those that left the screen included, after the frame that ran last.
#[cfg(feature = "testing")]
pub(crate) fn kept(ctx: &Context) -> usize {
    if pass_state::active_passes(ctx).is_empty() {
        // As the next frame does at its beginning.
        drop_past_limits(ctx);
    }
    pass_state::with::<Fields, _>(ctx, |fields| fields.shown.values().map(|owned| owned.widgets.len()).sum::<usize>() + fields.left_len())
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod place_tests {
    use super::{Departure, FIELDS, Fields, PLACES, drop_past_limits, owners_left};
    use crate::runtime::frame::PassFacts;
    use crate::runtime::memory::fork_into;
    use crate::runtime::pass_state::{self, begin_running, end_running, hold, release};
    use crate::testing::{Frames, trial};
    use egui::{Context, Id, IdMap, ViewportId};

    /// The widget `at` of `of`.
    fn widget(of: &str, at: usize) -> Id {
        crate::runtime::memory::global("place tests", (of, at))
    }

    fn places(ctx: &Context) -> usize {
        pass_state::with::<Fields, _>(ctx, |fields| fields.left.len())
    }

    /// The fields that leave in one frame of a window are one place, also around those of a window that opened in the
    /// middle of it.
    #[trial]
    fn a_window_between_two_departures_of_a_frame_leaves_them_one_place() {
        let window = Departure { viewport: ViewportId::ROOT, frame: Some(7), root_frame: 7 };
        let child = Departure { viewport: ViewportId::from_hash_of("child"), frame: Some(3), root_frame: 7 };
        let mut fields = Fields::default();
        for (at, frame) in [window, child, window].into_iter().enumerate() {
            fields.leave(&[widget("left", at)], frame);
        }
        let places: Vec<_> = fields.left.iter().map(|(frame, place)| (*frame, place.len())).collect();
        assert_eq!(places, [(Some(window), 2), (Some(child), 1)]);
    }

    /// A window that opens again counts its frames from zero, so its fields can leave in a frame of the same number as
    /// others long before. They are a place of their own, and so are those of the window once it is closed.
    #[trial]
    fn the_fields_of_a_reopened_window_do_not_join_an_older_place() {
        let viewport = ViewportId::from_hash_of("child");
        let mut fields = Fields::default();
        let departures = [(Some(3), 10), (None, 12), (Some(3), 40), (None, 41)].map(|(frame, root_frame)| Departure { viewport, frame, root_frame });
        for (at, frame) in departures.into_iter().enumerate() {
            fields.leave(&[widget("left", at)], frame);
        }
        let places: Vec<_> = fields.left.iter().map(|(frame, place)| (*frame, place.len())).collect();
        assert_eq!(places, departures.map(|frame| (Some(frame), 1)));
    }

    /// The frames of a context that got a copy of another one's memory can have the numbers of that one's: the fields
    /// that leave in them do not join the copied places.
    #[trial]
    fn a_copied_place_takes_no_field_that_leaves_in_the_copy() {
        let (from, to) = (Context::default(), Context::default());
        let frame = Departure { viewport: ViewportId::ROOT, frame: Some(5), root_frame: 5 };
        pass_state::with::<Fields, _>(&from, |fields| fields.leave(&[widget("left", 0)], frame));
        assert!(fork_into(&from, &to).is_ok(), "the copy runs no pass");
        let left = pass_state::with::<Fields, _>(&to, |fields| {
            fields.leave(&[widget("left", 1)], frame);
            fields.left.iter().map(|(frame, place)| (*frame, place.len())).collect::<Vec<_>>()
        });
        assert_eq!(left, [(None, 1), (Some(frame), 1)]);
    }

    /// One pass that ends the components of several closed windows leaves a place for each window.
    #[trial]
    fn the_fields_of_each_closed_window_are_a_place_of_their_own() {
        let ctx = Context::default();
        let owners: IdMap<ViewportId> = (0..3).map(|at| (widget("owner", at), ViewportId::from_hash_of(at))).collect();
        pass_state::with::<Fields, _>(&ctx, |fields| {
            for (at, owner) in owners.keys().enumerate() {
                fields.show(*owner, widget("field", at), 1);
            }
        });
        owners_left(&ctx, &owners);
        assert_eq!(places(&ctx), 3);
    }

    /// A window that another one opened in the middle of its pass drops no field: the other window can still show it. The
    /// outer window's own pass drops those past the limits.
    #[trial]
    fn a_window_inside_the_pass_of_another_one_drops_no_field() {
        let ctx = Context::default();
        let pass = |viewport| PassFacts { viewport, pass_nr: 1, frame_nr: 1, now: 0.0, elapsed: 0.0 };
        hold(&ctx);
        begin_running(&ctx, pass(ViewportId::ROOT));
        pass_state::with::<Fields, _>(&ctx, |fields| {
            for place in 0..=PLACES {
                let widgets: Vec<_> = (0..FIELDS).map(|at| widget("field", place * FIELDS + at)).collect();
                fields.leave(&widgets, Departure { viewport: ViewportId::ROOT, frame: Some(place as u64), root_frame: place as u64 });
            }
        });
        begin_running(&ctx, pass(ViewportId::from_hash_of("child")));
        drop_past_limits(&ctx);
        end_running(&ctx);
        let inside = places(&ctx);
        drop_past_limits(&ctx);
        let after = places(&ctx);
        end_running(&ctx);
        release(&ctx);
        assert_eq!((inside, after), (PLACES + 1, PLACES));
    }

    /// A component with a text widget and no slot, as one whose first run copies the memory has it, ends in the copy
    /// that never draws it: its widget counts as one that left.
    #[trial]
    fn a_copied_field_of_a_component_with_no_slot_leaves_in_the_copy() {
        let (from, mut to) = (Context::default(), Frames::new());
        pass_state::with::<Fields, _>(&from, |fields| fields.show(widget("owner", 0), widget("field", 0), 1));
        assert!(fork_into(&from, &to.ctx).is_ok(), "the copy runs no pass");
        let shown = |ctx: &Context| pass_state::with::<Fields, _>(ctx, |fields| fields.shown.len());
        assert_eq!((shown(&to.ctx), places(&to.ctx)), (1, 0));
        to.idle(4, |_| {});
        to.advance(1.0);
        to.idle(4, |_| {});
        assert_eq!((shown(&to.ctx), places(&to.ctx)), (0, 1));
    }
}
