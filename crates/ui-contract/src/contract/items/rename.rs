//! Renaming an item: the rename field opened by the rename command or by `request_rename`.

use super::lead::PickBy;
use super::request;
use super::{ItemsHooks, Renaming};
use crate::contract::collection::{CollectionEvent, LeadSource, Rename, RenameTab};
use crate::contract::{Collection, Cx};
use crate::runtime::focus;
use craft_behavior::{EditEvent, ItemLayout as _, Mixed};
use std::sync::Arc;

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Section identity stays intact while a collection explicitly opts its title into renaming.
    pub(super) fn can_rename_at(&self, comp: &C, at: usize) -> bool {
        let key = self.source.key(at);
        self.source.enabled(at)
            && if self.source.is_section(at) { comp.can_rename_section(&key) } else { comp.items().rename && comp.can_rename(&key) }
    }

    /// What Tab in an open rename does at the item at `at` when it stops there: `None` where the collection does not say, for
    /// an item it passes, and for one that is not shown or does not take what the collection says. The collection is not
    /// asked about an item that is not shown.
    pub(super) fn rename_tab_at(&self, comp: &C, layout: &C::ItemLayout, at: usize) -> Option<RenameTab> {
        if !layout.shown(at) {
            return None;
        }
        let tab = comp.rename_tab(&self.source.key(at))?;
        let stops = match tab {
            RenameTab::Skip => false,
            RenameTab::Rename => self.can_rename_at(comp, at),
            RenameTab::Select => self.pickable(at),
        };
        stops.then_some(tab)
    }

    /// Section titles come from the rename hook so they stay outside text-based collection navigation.
    pub(super) fn rename_name(&self, comp: &C, at: usize) -> Option<String> {
        match self.source.text(at) {
            Some(text) => Some(text.into_owned()),
            None if self.source.is_section(at) => comp.rename_draft(&self.source.key(at)),
            None => None,
        }
    }

    /// Opens the rename field of the item at `at`, with the draft the collection gives for it, else the item's text. A
    /// disabled collection opens none: its field would be disabled too, and nothing could end the rename.
    pub(super) fn begin_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, at: usize) {
        if !cx.core.resolved.enabled {
            return;
        }
        let key = self.source.key(at);
        let text = self.rename_name(comp, at);
        let proposal = comp.rename_draft(&key);
        let proposed = proposal.as_ref().is_some_and(|draft| text.as_ref() != Some(draft));
        let draft = proposal.or_else(|| text.clone()).unwrap_or_default();
        let gesture = crate::runtime::edit::next_gesture_id(&cx.core.ctx);
        let before = Rename { key: key.clone(), name: draft.clone() };
        let label = cx.core.label_arc();
        self.events.push(CollectionEvent::Rename(EditEvent::begin(gesture, Mixed::Same(before), Arc::clone(&label), None)));
        // The keys pressed in the field of the rename this one continues (Tab, a host's commit and start) count as keyboard
        // use, so the answer that rename began with counts too.
        let ring = self.renaming.ring.unwrap_or(true) && focus::request_rings(&cx.core.ctx);
        self.renaming = Renaming { key: Some(key), draft, original: text, gesture, proposed, label, ring: Some(ring), ..Renaming::default() };
        // A host's commit in this pass ended the rename before this one, which takes the focus instead of the collection.
        self.ended_rename = false;
        self.refocus = false;
    }

    /// The end of the pass's rename work: a rename that ended closes its field and gives the focus back to the
    /// collection, with no ring when the pointer started the rename.
    pub(super) fn settle_rename(&mut self, ctx: &egui::Context, id: egui::Id) {
        if self.ended_rename {
            self.renaming.close();
            if self.refocus {
                let give = if self.renaming.ring == Some(false) { focus::request_ringless } else { focus::request_now };
                give(ctx, focus::FocusTarget::Id(id));
            }
            self.refocus = false;
        }
        // With no rename open, only one already asked for continues the one that ended.
        if self.renaming.key.is_none() && self.renaming.ring.is_some() && !request::rename_pending::<C::Key>(ctx, id) {
            self.renaming.ring = None;
        }
    }

    /// Ends the open rename, if any, without a rename, for a change the host made; `refocus` gives the focus back to the
    /// collection.
    fn cancel_open_rename(&mut self, refocus: bool) {
        if let Some(key) = self.renaming.key.take() {
            let before = Rename { key, name: self.renaming.draft.clone() };
            self.events.push(CollectionEvent::Rename(EditEvent::cancel(
                self.renaming.gesture,
                craft_behavior::CancelReason::HostChanged,
                Some(Mixed::Same(before)),
            )));
            self.renaming.close();
            self.ended_rename = true;
            self.refocus = refocus;
        }
    }

    /// A rename requested from outside (`request_rename`): the lead moves to the item, the item is revealed and its
    /// rename field opens. A request for an item that is not shown, or to a disabled collection, does nothing. A
    /// collection disabled while a rename is open ends it without a rename, unless the host commits it in that pass.
    pub(super) fn requested_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, layout: &C::ItemLayout) {
        if request::take_cancel_rename::<C::Key>(&cx.core.ctx, cx.core.id) {
            self.cancel_open_rename(cx.core.resolved.enabled);
            return;
        }
        // A host's commit (`commit_rename`) ends the rename with the typed name, as Enter does, even when the item is
        // no longer shown: it is taken before the step that would end such a rename without one.
        let mut committed = None;
        if request::take_commit_rename::<C::Key>(&cx.core.ctx, cx.core.id) {
            if let Some(key) = &self.renaming.key
                && (self.renaming.proposed || self.renaming.original.as_deref() != Some(self.renaming.draft.as_str()))
                && let Some(problem) = comp.rename_problem(key, &self.renaming.draft)
            {
                let message = cx.core.env.resolve(&problem);
                crate::runtime::access::announce(&cx.core.ctx, message.as_str(), crate::contract::Politeness::Polite);
                self.renaming.proposed = true;
                self.renaming.focused = false;
                self.refocus = false;
                // A start paired with this refused commit must not discard the retained draft.
                let _ = request::take_rename::<C::Key>(&cx.core.ctx, cx.core.id);
                return;
            }
            if let Some(key) = self.renaming.key.take() {
                committed = Some(key.clone());
                let name = self.renaming.original.take();
                let draft = std::mem::take(&mut self.renaming.draft);
                if self.renaming.proposed || name.as_deref() != Some(draft.as_str()) {
                    let before = Mixed::Same(Rename { key: key.clone(), name: name.unwrap_or_default() });
                    let after = Rename { key, name: draft };
                    self.events.push(CollectionEvent::Rename(EditEvent::commit(self.renaming.gesture, before, after)));
                }
                self.renaming.close();
                self.ended_rename = true;
                // The field that held the focus goes: the focus comes back to the collection, as on a cancel or Enter,
                // unless the host disabled it.
                self.refocus = cx.core.resolved.enabled;
            }
        }
        if !cx.core.resolved.enabled {
            let _ = request::take_rename::<C::Key>(&cx.core.ctx, cx.core.id);
            self.cancel_open_rename(false);
            return;
        }
        let Some((key, picks)) = request::take_rename::<C::Key>(&cx.core.ctx, cx.core.id) else { return };
        // The app applies the commit after this pass, and the field shown now holds the edit it ended. A start of the
        // same item waits for the next pass, whose field is a new one over the name the app then gives.
        if committed.as_ref() == Some(&key) {
            let again = if picks { request::request_pick } else { request::request_rename };
            again(&cx.core.ctx, cx.core.id, &key);
            return;
        }
        // A selection the user made, a row they picked or a lead they moved earlier in this pass is newer than the Tab, which
        // gives way to it. The lead's move counts too: with picks kept beside the current item and nothing picked, a click
        // changes nothing but the current item. The lead settling on the rows the host changed does not count.
        let overtaken = picks
            && (self.events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. } | CollectionEvent::Picked { .. }))
                || self.events.iter().skip(self.user_events_from).any(|event| matches!(event, CollectionEvent::LeadMoved { .. })));
        // An item in a closed group has no editor, so the request opens no rename and leaves the lead where it is. The host
        // may have changed the item since Tab asked for it, so what Tab does there is asked again.
        let shown = self.index_of(&key).filter(|&at| !overtaken && layout.shown(at));
        let tab = shown.filter(|_| picks).and_then(|at| self.rename_tab_at(comp, layout, at));
        let Some(at) = shown.filter(|&at| if picks { tab.is_some() } else { self.can_rename_at(comp, at) }) else {
            // A rename the newer input opened in this pass stays.
            if picks && self.renaming.key.is_none() {
                // The field Tab left is gone, so the focus comes back to the collection, as past the last item.
                self.ended_rename = true;
                self.refocus = true;
            }
            return;
        };
        self.move_lead(at, LeadSource::Keys);
        self.reveal_with(layout, at);
        // A section whose title is only renamable gets the field and stays out of the selection. Where the selection is a
        // pick kept beside the current item, the lead's move is the whole selection: a plain pick would empty the user's
        // picks.
        if picks && self.pickable(at) && !comp.items().picks_beside_current {
            self.pick_by(comp, at, false, false, PickBy::Keys);
        }
        if tab != Some(RenameTab::Select) {
            self.begin_rename(comp, cx, at);
        }
    }
}
