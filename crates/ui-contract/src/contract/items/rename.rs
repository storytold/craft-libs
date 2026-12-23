//! Renaming an item: the rename field opened by the rename command or by `request_rename`.

use super::request;
use super::{ItemsHooks, Renaming};
use crate::contract::collection::{CollectionEvent, LeadSource, Rename};
use crate::contract::{Collection, Cx};
use craft_behavior::{EditEvent, ItemLayout as _, Mixed};

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Section identity stays intact while a collection explicitly opts its title into renaming.
    pub(super) fn can_rename_at(&self, comp: &C, at: usize) -> bool {
        let key = self.source.key(at);
        self.source.enabled(at)
            && if self.source.is_section(at) { comp.can_rename_section(&key) } else { comp.items().rename && comp.can_rename(&key) }
    }

    /// Section titles come from the rename hook so they stay outside text-based collection navigation.
    pub(super) fn rename_name(&self, comp: &C, at: usize) -> Option<String> {
        match self.source.text(at) {
            Some(text) => Some(text.into_owned()),
            None if self.source.is_section(at) => comp.rename_draft(&self.source.key(at)),
            None => None,
        }
    }

    /// Opens the rename field of the item at `at`, with the draft the collection gives for it, else the item's text.
    pub(super) fn begin_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, at: usize) {
        let key = self.source.key(at);
        let text = self.rename_name(comp, at);
        let proposal = comp.rename_draft(&key);
        let proposed = proposal.as_ref().is_some_and(|draft| text.as_ref() != Some(draft));
        let draft = proposal.or_else(|| text.clone()).unwrap_or_default();
        let gesture = crate::runtime::edit::next_gesture_id(&cx.core.ctx);
        let before = Rename { key: key.clone(), name: draft.clone() };
        self.events.push(CollectionEvent::Rename(EditEvent::begin(gesture, Mixed::Same(before), cx.core.label_arc(), None)));
        self.renaming = Renaming { key: Some(key), draft, original: text, gesture, focused: false, held: false, proposed };
    }

    /// A rename requested from outside (`request_rename`): the lead moves to the item, the item is revealed and its
    /// rename field opens. A request for an item that is not shown does nothing.
    pub(super) fn requested_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, layout: &C::ItemLayout) {
        if request::take_cancel_rename::<C::Key>(&cx.core.ctx, cx.core.id) {
            if let Some(key) = self.renaming.key.take() {
                let before = Rename { key, name: self.renaming.draft.clone() };
                self.events.push(CollectionEvent::Rename(EditEvent::cancel(
                    self.renaming.gesture,
                    craft_behavior::CancelReason::HostChanged,
                    Some(Mixed::Same(before)),
                )));
                self.renaming = Renaming::default();
                self.ended_rename = true;
                self.refocus = true;
            }
            return;
        }
        // A host's commit (`commit_rename`) ends the rename with the typed name, as Enter does, even when the item is
        // no longer shown: it is taken before the step that would end such a rename without one.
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
                let name = self.renaming.original.take();
                let draft = std::mem::take(&mut self.renaming.draft);
                if self.renaming.proposed || name.as_deref() != Some(draft.as_str()) {
                    let before = Mixed::Same(Rename { key: key.clone(), name: name.unwrap_or_default() });
                    let after = Rename { key, name: draft };
                    self.events.push(CollectionEvent::Rename(EditEvent::commit(self.renaming.gesture, before, after)));
                }
                self.renaming = Renaming::default();
                self.ended_rename = true;
                // The field that held the focus goes: the focus comes back to the collection, as on a cancel or Enter.
                self.refocus = true;
            }
        }
        let Some(key) = request::take_rename::<C::Key>(&cx.core.ctx, cx.core.id) else { return };
        // An item in a closed group has no editor, so the request opens no rename and leaves the lead where it is.
        if let Some(at) = self.index_of(&key)
            && layout.shown(at)
            && self.can_rename_at(comp, at)
        {
            self.move_lead(at, LeadSource::Keys);
            self.reveal_with(layout, at);
            self.begin_rename(comp, cx, at);
        }
    }
}
