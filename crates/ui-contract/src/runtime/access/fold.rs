//! A component shown inside another as the owner's own control (`PaintUi::inner`): the inner root's node folds into
//! the owner's, as the text widget's node does for a text part. The inner component reports no node of its own and
//! its key focus is the owner's node; the owner's node takes the inner value text when it has none, and sends the
//! requests it receives to the inner component. The inner component's sub-nodes attach to the owner's node.

use crate::runtime::egui::{memory as store, pass};
use crate::runtime::frame::{PerViewport, Stamped, Stored};
use crate::runtime::memory::sub;
use egui::{Context, Id, IdMap};

/// The owner the inner component `inner` folds into.
#[derive(Clone, Copy)]
struct Owner(Id);

/// What the inner component tells its owner's report.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Folded {
    /// The inner component: the owner's node stands for its focus stop.
    pub inner: Id,
    /// The inner component's value text.
    pub value: Option<String>,
    /// The inner component, or the text part it shows, is disabled: a request that acts on the owner's node reaches
    /// no one.
    pub disabled: bool,
}

/// The offers awaiting their owners' reports in one viewport's pass.
#[derive(Default)]
struct Offers(IdMap<Folded>);

impl Stored for Offers {}

/// Runs `f` on the current viewport's offers, clearing any left from an earlier pass.
fn with_offers<R>(ctx: &Context, f: impl FnOnce(&mut Offers) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Stamped<Offers>>::with_pass(ctx, viewport, pass::pass_nr(ctx, viewport), |offers, _| offers.0.clear(), f)
}

fn owner_slot(inner: Id) -> Id {
    sub(inner, "fold_owner")
}

fn text_slot(widget: Id) -> Id {
    sub(widget, "fold_text")
}

/// Shows the component `inner` as a control of `owner`.
pub(crate) fn request(ctx: &Context, inner: Id, owner: Id) {
    store::put(ctx, owner_slot(inner), Owner(owner));
}

/// Shows the text widget `widget` as the text control of `owner`.
pub(crate) fn request_text(ctx: &Context, widget: Id, owner: Id) {
    request(ctx, widget, owner);
    store::put(ctx, text_slot(widget), ());
}

/// Whether `id` is a text widget that folds into its owner, as opposed to an inner component.
#[cfg(feature = "testing")]
pub(crate) fn is_text_widget(ctx: &Context, id: Id) -> bool {
    store::peek_clone::<()>(ctx, text_slot(id)).is_some()
}

/// The owner `inner` folds into, if it is shown as an owner's control.
pub(crate) fn owner_of(ctx: &Context, inner: Id) -> Option<Id> {
    store::peek_clone::<Owner>(ctx, owner_slot(inner)).map(|owner| owner.0)
}

/// Offers the inner component's facts to `owner` for the current viewport's pass.
pub(crate) fn offer(ctx: &Context, owner: Id, folded: Folded) {
    with_offers(ctx, |offers| {
        offers.0.insert(owner, folded);
    });
}

/// Removes and returns the facts offered to `owner` in the current viewport's pass.
pub(crate) fn take(ctx: &Context, owner: Id) -> Option<Folded> {
    with_offers(ctx, |offers| offers.0.remove(&owner))
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod tests {
    use super::{Folded, offer, pass, store, sub, take};
    use crate::testing::{Frames, trial};
    use egui::ViewportId;

    /// An owner shown in another viewport cannot take an offer its previous viewport left behind.
    #[trial]
    fn an_offer_stays_in_its_viewports_pass() {
        let mut frames = Frames::new();
        let child = ViewportId::from_hash_of("fold child window");
        let owner = store::unique("fold owner");
        let folded = Folded { inner: sub(owner, "inner"), value: None, disabled: false };
        let mut offered_at = None;
        frames.frame(Vec::new(), |ui| {
            offered_at = Some(pass::pass_nr(ui.ctx(), ViewportId::ROOT));
            offer(ui.ctx(), owner, folded.clone());
        });
        frames.frame_in_viewport(child, Vec::new(), |ui| {
            let ctx = ui.ctx();
            assert_eq!(pass::current_viewport(ctx), child);
            assert_eq!(Some(pass::pass_nr(ctx, child)), offered_at, "both viewports are on the same pass number");
            assert!(take(ctx, owner).is_none(), "the root viewport's offer is unavailable here");
            offer(ctx, owner, folded.clone());
            assert_eq!(take(ctx, owner), Some(folded.clone()), "the owner takes its own viewport's offer");
            assert!(take(ctx, owner).is_none(), "an offer can only be taken once");
        });
        frames.frame(Vec::new(), |ui| {
            assert!(take(ui.ctx(), owner).is_none(), "the root viewport's earlier offer has expired");
        });
    }
}
