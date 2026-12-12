//! Requests to a collection's item step from outside it, taken at the collection's next pass. Each request moves the
//! `Requests` input and each take reads it, so a pending request runs the memoized view that takes it.

use crate::runtime::egui::memory as store;
use crate::runtime::inputs::{self, Input};
use egui::{Context, Id};

/// The rename requests not yet taken: the collection and the key to rename.
struct RenameRequests<K>(Vec<(Id, Option<K>)>);

impl<K> Default for RenameRequests<K> {
    fn default() -> Self {
        RenameRequests(Vec::new())
    }
}

/// Asks the collection `collection` (the id it is built with, `Props::id`) to start renaming the item `key`. At its
/// next item step the lead moves to the item, the item is revealed and its rename field opens, as for the rename
/// key. A request for a key the source lacks, for an item that is not shown (inside a closed group), or for a
/// collection that cannot rename the item, is dropped and not retried; open the item's group first. A second
/// request for the same collection replaces the first.
pub fn request_rename<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id, key: &K) {
    if !crate::runtime::measure::effect(ctx, "request_rename") {
        return;
    }
    store::Service::<RenameRequests<K>>::run(ctx, |requests| {
        requests.0.retain(|(id, _)| *id != collection);
        requests.0.push((collection, Some(key.clone())));
    });
    inputs::bump(ctx, Input::Requests);
    crate::runtime::egui::repaint::request_of(ctx, crate::runtime::egui::pass::current_viewport(ctx));
}

/// Cancels the collection's rename and withdraws any start it has not taken yet. A later start replaces this request.
pub fn cancel_rename<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id) {
    if !crate::runtime::measure::effect(ctx, "cancel_rename") {
        return;
    }
    store::Service::<RenameRequests<K>>::run(ctx, |requests| {
        requests.0.retain(|(id, _)| *id != collection);
        requests.0.push((collection, None));
    });
    inputs::bump(ctx, Input::Requests);
    crate::runtime::egui::repaint::request_of(ctx, crate::runtime::egui::pass::current_viewport(ctx));
}

pub(super) fn take_cancel_rename<K: Send + Sync + 'static>(ctx: &Context, collection: Id) -> bool {
    crate::runtime::replay::note_input(ctx, Input::Requests);
    store::Service::<RenameRequests<K>>::run(ctx, |requests| {
        let Some(at) = requests.0.iter().position(|(id, key)| *id == collection && key.is_none()) else { return false };
        requests.0.remove(at);
        true
    })
}

/// The rename request addressed to `collection`, once.
pub(super) fn take_rename<K: Send + Sync + 'static>(ctx: &Context, collection: Id) -> Option<K> {
    crate::runtime::replay::note_input(ctx, Input::Requests);
    store::Service::<RenameRequests<K>>::run(ctx, |requests| {
        let at = requests.0.iter().position(|(id, _)| *id == collection)?;
        requests.0.remove(at).1
    })
}

/// The rename request addressed to `collection`, left in place for the pass's own step to take. L-154's kept row
/// covers a requested rename too, so a row the filter excludes is still listed while its rename starts.
pub(super) fn peek_rename<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id) -> Option<K> {
    store::Service::<RenameRequests<K>>::run(ctx, |requests| requests.0.iter().find(|(id, _)| *id == collection).and_then(|(_, key)| key.clone()))
}

/// Whether a rename asked of `collection` (`request_rename` with a key of type `K`) waits for the collection to take
/// it: the collection's item step has not run since (one left no room shows nothing and runs none).
pub fn rename_pending<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id) -> bool {
    peek_rename::<K>(ctx, collection).is_some()
}

/// The lead's position as the item step left it at the end of its last pass, the room the rows' view had to spare
/// around the row it keeps in view (`lead_slack`), and the pass that recorded them.
#[derive(Clone, Copy)]
struct LeadFact {
    at: Option<usize>,
    slack: Option<f32>,
    pass: u64,
}

fn lead_slot(collection: Id) -> Id {
    crate::runtime::memory::sub(collection, "lead_position")
}

pub(super) fn record_lead(ctx: &Context, collection: Id, at: Option<usize>, slack: Option<f32>) {
    let slot = lead_slot(collection);
    store::put(ctx, slot, LeadFact { at, slack, pass: crate::runtime::pointer::pass_of(ctx) });
    crate::runtime::memory::adopt::<LeadFact>(ctx, collection, slot);
}

/// The position in display order of the collection lead of collection `collection` after its last item step, `None` while it has
/// none. It reads what the collection recorded, so code outside a pass (an inspector, an automation query) reads it
/// too.
pub fn lead_position(ctx: &Context, collection: Id) -> Option<usize> {
    store::peek_clone::<LeadFact>(ctx, lead_slot(collection)).and_then(|fact| fact.at)
}

/// How much taller the view of the scrolling collection `collection` was in this pass than the row it keeps in view
/// (the row being renamed, else the lead, else the first row), negative by as much as the view fell short of showing
/// it whole. `None` for a collection that does not scroll or has no rows, and for one whose item step has not run in
/// this pass (one left no room shows nothing and runs none). A host that squeezes the collection (a capped layer whose
/// fixed parts take its room) gives it what it lacks, so a rename or a reveal has its row to show and focus.
pub fn lead_slack(ctx: &Context, collection: Id) -> Option<f32> {
    store::peek_clone::<LeadFact>(ctx, lead_slot(collection))
        .filter(|fact| fact.pass == crate::runtime::pointer::pass_of(ctx))
        .and_then(|fact| fact.slack)
}
