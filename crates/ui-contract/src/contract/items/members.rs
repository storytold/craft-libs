//! Items that are members of the collection's run (`Collection::MEMBERS`): sensed with their parts in the collection's
//! arena, updated, painted and finished at their rows, reported as sub-nodes of the collection.

use super::{ITEM_NODE, ItemsHooks, key_hash};
use crate::contract::collection::ShownRow;
use crate::contract::run;
use crate::contract::{Collection, Component as _, Cx, Internal, ItemOpener, ItemOutput as _, Meta as _};
use crate::primitives::sensing::{self, MemberSpec};
use crate::runtime::access::{self, SetPosition};
use crate::runtime::env::{ArenaId, Env};
use crate::style::Flags;
use craft_behavior::Sense;
use egui::{Context, Id, Rect, Ui, ViewportId};
use std::cell::RefCell;
use std::collections::HashMap;

/// A member with its id, whether it is enabled, its sense, its item's automation key and what its run prepared.
type Prepared<K, I> = (Member<K, ()>, Id, bool, Sense, Option<std::sync::Arc<str>>, run::MemberPrep<I>);

/// A visible item of a members collection, built by the row loop and shown once every member has joined the arena.
pub(super) struct Member<K, I> {
    pub at: usize,
    pub key: K,
    pub item: I,
    pub row: Rect,
    /// The row's clip: below the frozen rows.
    pub clip: Rect,
    /// The collection view in the transformed body's coordinates, before any ancestor clip.
    pub body_view: Option<Rect>,
    /// The row's flags: selected, lead, expanded, current, dragging, drop target.
    pub flags: Flags,
    pub position: SetPosition,
    pub renaming: bool,
    pub openers: Vec<ItemOpener>,
    /// The member's place in the pass's shown rows.
    pub shown: usize,
}

impl<'r, C: Collection> ItemsHooks<'_, 'r, C> {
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
            .map(|member| {
                let Member { at, key, mut item, row, clip, body_view, flags, position, renaming, openers, shown } = member;
                let member_id = item_id(ctx, id, &key);
                let on = enabled && item.common_mut(Internal::new()).enabled.unwrap_or(true);
                let item_sense = item.sense();
                // Read before the run takes the item: the member node carries it.
                let automation_key = item.common(Internal::new()).automation_key.clone();
                // Parts align with the same visible area the row gets for input, paint and access, clear of a docked bar.
                let prep = run::member_prepare(ui, env, member_id, (row, clip), hover.find(|hit| hit.owner == member_id).is_some(), item);
                let member = Member { at, key, item: (), row, clip, body_view, flags, position, renaming, openers, shown };
                (member, member_id, on, item_sense, automation_key, prep)
            })
            .collect();
        let specs: Vec<MemberSpec<'_>> = prepared
            .iter()
            .map(|(member, member_id, on, _, _, prep)| MemberSpec {
                id: *member_id,
                rect: member.row,
                sense: prep.sense,
                parts: prep.decls.parts(),
                enabled: *on,
                canvas_control: false,
            })
            .collect();
        let sensed = sensing::sense_members(ui, ArenaId::new(id), &specs);
        drop(specs);
        let clip = ui.clip_rect();
        for ((member, member_id, on, item_sense, automation_key, prep), sensed) in prepared.drain(..).zip(sensed) {
            let Member { at, key, row, clip: row_clip, body_view, flags, position, renaming, openers, shown, .. } = member;
            let node = run::MemberNode {
                owner: id,
                body_view,
                part: ITEM_NODE.at(item_hash(ctx, id, &key)),
                parent,
                position,
                flags,
                enabled: on,
                item_sense,
                reported,
                automation_key,
            };
            ui.set_clip_rect(row_clip);
            let run::MemberShown { output, tip } = run::member_show(ui, env, (member_id, row), prep, sensed, &node, cx.core.memory);
            ui.set_clip_rect(clip);
            if tip.is_some() {
                cx.core.member_tip = tip;
            }
            if let Some(shown) = shown_rows.get_mut(shown) {
                shown.openers = self.item_openers(ui, ctx, id, enabled, openers);
            }
            let label = output.label_rect().unwrap_or(row);
            self.press_label(&key, output.name_rect());
            self.keep_name(comp, &key, output.name_rect());
            self.report_item_output(ctx, id, &key, output);
            if renaming {
                self.rename_row(comp, ui, (ctx, id, rtl), (at, &key), label);
            }
        }
    }
}

/// The id of the item `key` of the collection `id`: a member's owner id in the arena, as a run item's id. A key takes
/// `("key", hash)` until a key that is not equal to it but hashes the same is asked for in the same pass of the
/// viewport or in one of the next [`FIRST_KEY_PASSES`] passes. From then on the keys of that hash are listed for the collection, the earlier key
/// first and the others in the order they came, and the key at place `n` of the list takes `("key", hash)` for `n` 0
/// and `("key", hash, n)` after, in every later pass, whichever of them the pass shows.
pub(super) fn item_id<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ctx: &Context, id: Id, key: &K) -> Id {
    let (hash, slot) = key_slot(ctx, id, key);
    if slot == 0 { crate::runtime::memory::sub(id, ("key", hash)) } else { crate::runtime::memory::sub(id, ("key", hash, slot)) }
}

/// Counts the primary press `start` as one on the item `key` of the collection `collection` and returns how many presses
/// in a row went down on that item, this one included. The item step counts the presses on the rows. A collection whose
/// own part stands for an item that is no row (a tab that peeks out before the overflow button) counts the presses
/// there, so that a double click whose first click brings the item into the rows is one on the item.
pub fn count_item_press<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(
    ctx: &Context,
    collection: Id,
    key: &K,
    start: craft_behavior::PressStart,
) -> u32 {
    crate::runtime::pointer::presses_on(ctx, item_id(ctx, collection, key), start)
}

/// The hash that stands for the item `key` of the collection `id` in its part indexes, access nodes and measures: the
/// hash of the key's hash and its place among the keys of that hash ([`item_id`]), place 0 included, so a key whose own
/// hash equals another key's hash and place does not take that key's parts.
pub(super) fn item_hash<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ctx: &Context, id: Id, key: &K) -> u64 {
    let (hash, slot) = key_slot(ctx, id, key);
    slotted(hash, slot)
}

/// Runs `f` with a reader of [`item_hash`] for keys of the collection `id` that does not record the keys it reads, for
/// the rows a pass places but does not build. Reads refresh existing first-key assignments. The collection's held keys
/// are taken out of memory once for all the reads `f` makes, so `f` hashes only the keys it asks for and does not read
/// key places through [`item_id`] or [`item_hash`]; it may read the collection's other memory.
pub(super) fn with_item_hashes<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static, R>(
    ctx: &Context,
    id: Id,
    f: impl FnOnce(&dyn Fn(&K) -> u64) -> R,
) -> R {
    let stored = crate::runtime::memory::sub(id, "item_key_slots");
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let pass_nr = crate::runtime::egui::pass::pass_nr(ctx, viewport);
    crate::runtime::memory::with_shown::<KeySlots<K>, _>(ctx, id, stored, |slots| {
        slots.count_pass((viewport, pass_nr));
        let slots = RefCell::new(slots);
        f(&|key| {
            let hash = key_hash(key);
            let mut slots = slots.borrow_mut();
            let passes = slots.passes;
            if let Some((first, seen)) = slots.first.get_mut(&hash)
                && &*first == key
            {
                *seen = passes;
            }
            slotted(hash, slots.place(hash, key))
        })
    })
}

/// Reads saved heights by known key on an unchanged indexed source. When the key catalogue is
/// new or the source changes, rediscover any measurements the scroll area kept for other keys.
pub(super) fn indexed_item_heights<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(
    ctx: &Context,
    id: Id,
    source: &dyn craft_behavior::ItemSource<K>,
    revision: u64,
    height: impl Fn(u64) -> Option<f32>,
) -> Vec<(usize, f32)> {
    let stored = crate::runtime::memory::sub(id, "item_key_slots");
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let pass_nr = crate::runtime::egui::pass::pass_nr(ctx, viewport);
    crate::runtime::memory::with_shown::<KeySlots<K>, _>(ctx, id, stored, |slots| {
        slots.count_pass((viewport, pass_nr));
        let passes = slots.passes;
        let mut heights = Vec::new();
        if slots.height_revision != Some(revision) {
            let mut recovered = std::mem::take(&mut slots.recovered_heights);
            recovered.clear();
            for at in 0..source.len() {
                let key = source.key(at);
                let hash = key_hash(&key);
                if let Some((first, seen)) = slots.first.get_mut(&hash)
                    && *first == key
                {
                    *seen = passes;
                }
                if let Some(height) = height(slotted(hash, slots.place(hash, &key))) {
                    heights.push((at, height));
                    if !slots.assigned(hash, &key) {
                        recovered.push((hash, key));
                    }
                }
            }
            slots.height_revision = Some(revision);
            slots.recovered_heights = recovered;
            return heights;
        }
        for (&hash, (key, seen)) in &mut slots.first {
            if let Some(at) = source.index_of(key) {
                *seen = passes;
                if let Some(height) = height(slotted(hash, 0)) {
                    heights.push((at, height));
                }
            }
        }
        for (&hash, keys) in &slots.shared {
            for (slot, key) in keys.iter().enumerate() {
                if let Some(at) = source.index_of(key)
                    && let Some(height) = height(slotted(hash, slot))
                {
                    heights.push((at, height));
                }
            }
        }
        // A scroll area's measurements can outlive the shown key slots. Keep those keys
        // separate so reading their heights does not assign or keep a collision slot.
        let mut recovered = std::mem::take(&mut slots.recovered_heights);
        recovered.retain(|(hash, key)| {
            let Some(at) = source.index_of(key) else { return false };
            if slots.assigned(*hash, key) {
                return false;
            }
            let Some(height) = height(slotted(*hash, slots.place(*hash, key))) else { return false };
            heights.push((at, height));
            true
        });
        slots.recovered_heights = recovered;
        heights
    })
}

/// [`item_hash`] without recording `key`: the place `key` would take among the keys of its hash, read from the
/// collection's held keys without copying them. A key the collection did not ask for in its recent passes reads the
/// place it would take if asked for next.
fn read_item_hash<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ctx: &Context, id: Id, key: &K) -> u64 {
    let hash = key_hash(key);
    let stored = crate::runtime::memory::sub(id, "item_key_slots");
    slotted(hash, crate::runtime::memory::MemoryStage::peek_with::<KeySlots<K>, _>(ctx, stored, |slots| slots.place(hash, key)))
}

fn slotted(hash: u64, slot: usize) -> u64 {
    key_hash(&(hash, slot))
}

/// The hash of `key` and its place among the keys of that hash in the collection `id`, recording the key for this pass.
fn key_slot<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ctx: &Context, id: Id, key: &K) -> (u64, usize) {
    let hash = key_hash(key);
    // Measuring items must not mark the collection itself as shown.
    let stored = crate::runtime::memory::sub(id, "item_key_slots");
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let pass_nr = crate::runtime::egui::pass::pass_nr(ctx, viewport);
    let slot = crate::runtime::memory::with_shown::<KeySlots<K>, _>(ctx, id, stored, |slots| {
        slots.count_pass((viewport, pass_nr));
        slots.slot(hash, key)
    });
    (hash, slot)
}

/// How many passes of the collection without a key keep that key as the first key of its hash.
const FIRST_KEY_PASSES: u64 = 60;

/// The item keys of one collection, by key hash: the first key asked for with each hash, with the pass that last asked
/// for it, kept until [`FIRST_KEY_PASSES`] passes go by without showing or sizing it, and the keys of each hash that two
/// unequal keys shared, in the order they met, kept across passes until the collection's shown state is evicted.
/// Cloning the shown slot copies the keys so forked contexts assign collisions independently.
#[derive(Clone)]
struct KeySlots<K> {
    pass: Option<(ViewportId, u64)>,
    passes: u64,
    first: HashMap<u64, (K, u64)>,
    shared: HashMap<u64, Vec<K>>,
    height_revision: Option<u64>,
    recovered_heights: Vec<(u64, K)>,
}

impl<K> Default for KeySlots<K> {
    fn default() -> Self {
        Self { pass: None, passes: 0, first: HashMap::new(), shared: HashMap::new(), height_revision: None, recovered_heights: Vec::new() }
    }
}

impl<K: Clone + Eq> KeySlots<K> {
    fn assigned(&self, hash: u64, key: &K) -> bool {
        self.first.get(&hash).is_some_and(|(first, _)| first == key) || self.shared.get(&hash).is_some_and(|keys| keys.contains(key))
    }

    /// Counts a new pass when `pass` differs from the last one, and forgets the first keys that the last
    /// [`FIRST_KEY_PASSES`] passes did not ask for.
    fn count_pass(&mut self, pass: (ViewportId, u64)) {
        if self.pass == Some(pass) {
            return;
        }
        self.pass = Some(pass);
        self.passes += 1;
        let passes = self.passes;
        self.first.retain(|_, (_, seen)| passes - *seen <= FIRST_KEY_PASSES);
        if self.first.capacity() > 4 * self.first.len() + 64 {
            self.first.shrink_to_fit();
        }
    }

    /// The place `slot` would give `key`, without recording it.
    fn place(&self, hash: u64, key: &K) -> usize {
        if let Some(keys) = self.shared.get(&hash) {
            return keys.iter().position(|held| held == key).unwrap_or(keys.len());
        }
        match self.first.get(&hash) {
            Some((first, _)) if first != key => 1,
            _ => 0,
        }
    }

    /// The place of `key` among the keys of its hash in the collection.
    fn slot(&mut self, hash: u64, key: &K) -> usize {
        if let Some(keys) = self.shared.get_mut(&hash) {
            if let Some(slot) = keys.iter().position(|held| held == key) {
                return slot;
            }
            let next = keys.len();
            keys.push(key.clone());
            return next;
        }
        let passes = self.passes;
        match self.first.remove(&hash) {
            None => {
                self.first.insert(hash, (key.clone(), passes));
                0
            }
            Some((first, _)) if &first == key => {
                self.first.insert(hash, (first, passes));
                0
            }
            Some((first, _)) => {
                self.shared.insert(hash, vec![first, key.clone()]);
                1
            }
        }
    }
}

/// The access node of the item `key` of the members collection `id` (a tab strip, a swatch table): the sub-node of its
/// item part, which [`focused_node`](crate::runtime::access::focused_node) reports while the item is the lead of the
/// focused collection. This is the node of a key that no other key of the collection hashes the same as (place 0 of its
/// hash); [`item_node_in`] also tells apart keys that are not equal but hash the same.
pub fn item_node<K: std::hash::Hash>(id: Id, key: &K) -> Id {
    access::sub_node_id(id, ITEM_NODE.at(slotted(key_hash(key), 0)))
}

/// The access node of the item `key` of the members collection `id`, as [`item_node`]. Keys that are not equal but hash
/// the same get separate nodes, as they get separate item ids. Reading it does not record `key` in the collection, so a
/// key the collection did not show does not take a place among the keys of its hash.
/// Two keys the collection has not yet assigned places can get the same node. Use the node after the collection has
/// shown the key.
pub fn item_node_in<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ctx: &Context, id: Id, key: &K) -> Id {
    access::sub_node_id(id, ITEM_NODE.at(read_item_hash(ctx, id, key)))
}

/// The access node of the item `key` of the collection `id` for the collection's own pass, recording `key` as
/// [`item_hash`] does.
pub(super) fn shown_item_node<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(ctx: &Context, id: Id, key: &K) -> Id {
    access::sub_node_id(id, ITEM_NODE.at(item_hash(ctx, id, key)))
}
