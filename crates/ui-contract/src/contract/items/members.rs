//! Items that are members of the collection's run (`Collection::MEMBERS`): sensed with their parts in the collection's
//! arena, updated, painted and finished at their rows, reported as sub-nodes of the collection.

use super::measure::RowMeasure;
use super::{ITEM_NODE, ItemsHooks, MembersSource, Source, key_hash};
use crate::contract::collection::ShownRow;
use crate::contract::run;
use crate::contract::{Collection, Component as _, Cx, Internal, ItemOpener, ItemOutput as _, Meta as _};
use crate::primitives::sensing::{self, MemberSpec};
use crate::runtime::access::{self, SetPosition};
use crate::runtime::env::{ArenaId, Env};
use crate::style::Flags;
use craft_behavior::{ItemLayout as _, ScrollPos, Sense};
use egui::{Context, Id, Rect, Ui};

/// A member with its id, whether it is enabled, its sense and what its run prepared.
type Prepared<K, I> = (Member<K, ()>, Id, bool, Sense, run::MemberPrep<I>);

/// A visible item of a members collection, built by the row loop and shown once every member has joined the arena.
pub(super) struct Member<K, I> {
    pub at: usize,
    pub key: K,
    pub item: I,
    pub row: Rect,
    /// The row's clip: below the frozen rows.
    pub clip: Rect,
    /// The row's flags: selected, lead, expanded, current, dragging, drop target.
    pub flags: Flags,
    pub position: SetPosition,
    pub renaming: bool,
    pub openers: Vec<ItemOpener>,
    /// The member's place in the pass's shown rows.
    pub shown: usize,
}

impl<'r, C: Collection> ItemsHooks<'_, 'r, C> {
    pub(super) fn check_members(&mut self, comp: &C, measuring: &run::Measuring<'_, '_>, id: Id, layout: &C::ItemLayout) {
        if !C::MEMBERS {
            return;
        }
        let mut memory = crate::runtime::memory::MemoryStage::open_peek(measuring.ui.ctx(), id);
        let env = Self::rows_env(comp, measuring.env, id, measuring.resolved.size, comp.props(Internal::new()).surface);
        let known = self.known(comp, true);
        let mut inert = std::collections::HashSet::new();
        crate::contract::steps::measuring(measuring.ui.ctx(), || {
            for at in 0..self.source.len() {
                if self.source.section_stop(at) {
                    continue;
                }
                let mut cells = Vec::new();
                layout.cells(at, ScrollPos::default(), &mut cells);
                let (state, flags) = self.known_row(at, &known, false);
                let row = RowMeasure { at, rect: layout.rect(at, ScrollPos::default()), cells, state, flags, tree: false };
                let is_inert = self.measure_row(comp, measuring.ui, (id, env.view(), &env), &mut memory, row, |_, _, _, inert| inert);
                if is_inert {
                    inert.insert(at);
                }
            }
        });
        let source = std::mem::replace(&mut self.source, Source::Filtered(Box::new(craft_behavior::keyed(&[] as &[C::Key], Clone::clone))));
        let source = match source {
            Source::Members(view) => view.source,
            source => Box::new(source),
        };
        self.source = Source::Members(MembersSource { source, inert });
    }

    /// Runs each member's parts step, joins the members to the collection's arena in one read, then runs each member's
    /// update, paint, report and finish at its row; leaves the hovered member's tooltip for step 16 and reports its
    /// output as the collection's item events.
    pub(super) fn show_members(
        &mut self,
        comp: &mut C,
        ui: &mut Ui,
        cx: &mut Cx<'_, C>,
        ((ctx, id, rtl), env): ((&Context, Id, bool), &Env),
        members: Vec<Member<C::Key, C::Item<'r>>>,
        shown_rows: &mut [ShownRow<C::Key>],
    ) {
        let enabled = cx.core.resolved.enabled;
        let reported = cx.core.node;
        let parent = access::fold::owner_of(ctx, id).unwrap_or(id);
        let hover = sensing::read_outcome(ctx, ArenaId::new(id)).hover;
        let mut prepared: Vec<Prepared<C::Key, C::Item<'r>>> = members
            .into_iter()
            .filter(|member| !member.item.inert())
            .map(|member| {
                let Member { at, key, mut item, row, clip, flags, position, renaming, openers, shown } = member;
                let member_id = item_id(id, &key);
                let on = enabled && item.common_mut(Internal::new()).enabled.unwrap_or(true);
                let item_sense = item.sense();
                let prep = run::member_prepare(ui, env, member_id, row, hover.find(|hit| hit.owner == member_id).is_some(), item);
                let member = Member { at, key, item: (), row, clip, flags, position, renaming, openers, shown };
                (member, member_id, on, item_sense, prep)
            })
            .collect();
        let specs: Vec<MemberSpec<'_>> = prepared
            .iter()
            .map(|(member, member_id, on, _, prep)| MemberSpec {
                id: *member_id,
                rect: member.row,
                sense: prep.sense,
                parts: prep.decls.parts(),
                enabled: *on,
            })
            .collect();
        let sensed = sensing::sense_members(ui, ArenaId::new(id), &specs);
        drop(specs);
        let clip = ui.clip_rect();
        for ((member, member_id, on, item_sense, prep), sensed) in prepared.drain(..).zip(sensed) {
            let Member { at, key, row, clip: row_clip, flags, position, renaming, openers, shown, .. } = member;
            let node = run::MemberNode { owner: id, part: ITEM_NODE.at(key_hash(&key)), parent, position, flags, enabled: on, item_sense, reported };
            ui.set_clip_rect(row_clip);
            let run::MemberShown { output, tip } = run::member_show(ui, env, (member_id, row), prep, sensed, &node);
            ui.set_clip_rect(clip);
            if tip.is_some() {
                cx.core.member_tip = tip;
            }
            if let Some(shown) = shown_rows.get_mut(shown) {
                shown.openers = self.item_openers(ui, ctx, id, enabled, openers);
            }
            let label = output.label_rect().unwrap_or(row);
            self.report_item_output(ctx, id, &key, output);
            if renaming {
                self.rename_row(comp, ui, (ctx, id, rtl), (at, &key), label);
            }
        }
    }
}

/// The id of the item `key` of the collection `id`: a member's owner id in the arena, as a run item's id.
pub(super) fn item_id<K: std::hash::Hash>(id: Id, key: &K) -> Id {
    crate::runtime::memory::sub(id, ("key", key_hash(key)))
}

/// The access node of the item `key` of the members collection `id` (a tab strip, a swatch table): the sub-node of its
/// item part, which [`focused_node`](crate::runtime::access::focused_node) reports while the item is the lead of the
/// focused collection.
pub fn item_node<K: std::hash::Hash>(id: Id, key: &K) -> Id {
    access::sub_node_id(id, ITEM_NODE.at(key_hash(key)))
}
