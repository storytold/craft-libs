//! Requests to a collection's item step from outside it, taken at the collection's next pass. Each request moves the
//! `Requests` input and each take reads it, so a pending request runs the memoized view that takes it.

use crate::runtime::egui::memory as store;
use crate::runtime::inputs::{self, Input};
use egui::{Context, Id};

/// What a rename request asks of a collection.
enum Ask<K> {
    /// Open the rename field of this item.
    Start(K),
    /// Select this item, and open its rename field where it can be renamed: Tab in the rename of another one.
    Pick(K),
    /// End the open rename without a rename.
    Cancel,
    /// End the open rename with the typed name.
    Commit,
}

/// The rename requests not yet taken, per collection.
struct RenameRequests<K>(Vec<(Id, Ask<K>)>);

impl<K> Default for RenameRequests<K> {
    fn default() -> Self {
        RenameRequests(Vec::new())
    }
}

/// Applies `change` to the pending requests, unless the pass only measures, and wakes the collection to take them.
fn post<K: Send + Sync + 'static>(ctx: &Context, effect: &'static str, change: impl FnOnce(&mut Vec<(Id, Ask<K>)>)) {
    if !crate::runtime::measure::effect(ctx, effect) {
        return;
    }
    store::Service::<RenameRequests<K>>::run(ctx, |requests| change(&mut requests.0));
    inputs::bump(ctx, Input::Requests);
    crate::runtime::egui::repaint::request_of(ctx, crate::runtime::egui::pass::current_viewport(ctx));
}

/// Asks the collection `collection` (the id it is built with, `Props::id`) to start renaming the item `key`. At its
/// next item step the lead moves to the item, the item is revealed and its rename field opens, as for the rename
/// key. A request for a key the source lacks, for an item that is not shown (inside a closed group), or for a
/// collection that cannot rename the item, is dropped and not retried; open the item's group first. A second
/// request for the same collection replaces the first start and a pending cancel; a pending commit
/// ([`commit_rename`]) stays and ends the open rename with its typed name before this one opens; when both are of the
/// same item, this one opens a pass later, over the name the app then gives it. A refused commit retains the current
/// draft and drops this start; the host may ask again after that draft ends.
pub fn request_rename<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id, key: &K) {
    post::<K>(ctx, "request_rename", |requests| {
        requests.retain(|(id, ask)| *id != collection || matches!(ask, Ask::Commit));
        requests.push((collection, Ask::Start(key.clone())));
    });
}

/// Asks `collection` to select the item `key` at its next item step and to open its rename field where it can be renamed.
/// It replaces and is replaced as [`request_rename`] is. A pick the user makes, or a move of the current
/// item they make, earlier in that step's pass stands instead, and this one is dropped.
pub(super) fn request_pick<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id, key: &K) {
    post::<K>(ctx, "request_rename", |requests| {
        requests.retain(|(id, ask)| *id != collection || matches!(ask, Ask::Commit));
        requests.push((collection, Ask::Pick(key.clone())));
    });
}

/// Cancels the collection's rename and withdraws any start it has not taken yet. A later start replaces this request.
pub fn cancel_rename<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id) {
    post::<K>(ctx, "cancel_rename", |requests| {
        requests.retain(|(id, _)| *id != collection);
        requests.push((collection, Ask::Cancel));
    });
}

/// Ends the collection's open rename with the name typed in its field, as Enter does, at its next item step: before
/// the step that ends a rename whose item is no longer shown without one. A host calls it before a change of its own
/// that hides or replaces the renamed item, such as closing the group that holds it, so the typed name is kept. With
/// no rename open, or a typed name that is the item's own, it does nothing. A start asked before or after it in the
/// same pass, not taken yet, stays and opens after the commit; a pending cancel is replaced. If the rename validator
/// refuses the name, the current draft stays open and the paired start is dropped.
pub fn commit_rename<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id) {
    post::<K>(ctx, "commit_rename", |requests| {
        requests.retain(|(id, ask)| *id != collection || matches!(ask, Ask::Start(_) | Ask::Pick(_)));
        requests.push((collection, Ask::Commit));
    });
}

pub(super) fn take_cancel_rename<K: Send + Sync + 'static>(ctx: &Context, collection: Id) -> bool {
    take::<K>(ctx, collection, |ask| matches!(ask, Ask::Cancel)).is_some()
}

pub(super) fn take_commit_rename<K: Send + Sync + 'static>(ctx: &Context, collection: Id) -> bool {
    take::<K>(ctx, collection, |ask| matches!(ask, Ask::Commit)).is_some()
}

/// The rename request addressed to `collection`, once, and whether it selects the item too.
pub(super) fn take_rename<K: Send + Sync + 'static>(ctx: &Context, collection: Id) -> Option<(K, bool)> {
    match take::<K>(ctx, collection, |ask| matches!(ask, Ask::Start(_) | Ask::Pick(_)))? {
        Ask::Start(key) => Some((key, false)),
        Ask::Pick(key) => Some((key, true)),
        Ask::Cancel | Ask::Commit => None,
    }
}

/// Removes and returns the first request to `collection` that `kind` accepts.
fn take<K: Send + Sync + 'static>(ctx: &Context, collection: Id, kind: impl Fn(&Ask<K>) -> bool) -> Option<Ask<K>> {
    crate::runtime::replay::note_input(ctx, Input::Requests);
    store::Service::<RenameRequests<K>>::run(ctx, |requests| {
        let at = requests.0.iter().position(|(id, ask)| *id == collection && kind(ask))?;
        Some(requests.0.remove(at).1)
    })
}

/// The rename request addressed to `collection`, left in place for the pass's own step to take. L-154's kept row
/// covers a requested rename too, so a row the filter excludes is still listed while its rename starts. It returns the
/// key and whether the request selects the item too.
pub(super) fn peek_rename<K: Clone + Send + Sync + 'static>(ctx: &Context, collection: Id) -> Option<(K, bool)> {
    store::Service::<RenameRequests<K>>::run(ctx, |requests| {
        requests.0.iter().find_map(|(id, ask)| match ask {
            Ask::Start(key) if *id == collection => Some((key.clone(), false)),
            Ask::Pick(key) if *id == collection => Some((key.clone(), true)),
            _ => None,
        })
    })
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
