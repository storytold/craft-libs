//! The display order over the layer tree, reveal plan and toggle sweeps.

use craft_behavior::{ColumnKey, DisplayOrder, ItemSource, Selection};
use craft_keymap::Mods;
use craft_ui::contract::{BodyCx, MemoKey, MemoProps, OpenChange, Revision, SweepApply, Tracked};
use craft_ui::list::{ThumbTarget, tree_steps};
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

use super::super::context::PanelContext;
use super::super::events::LayerColumn;
use super::super::row::{EYE, LOCK};
use super::super::{EyeAlt, Groups, LayerRowLook, Session};
use crate::ui::filter::LayerFilter;
use crate::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerTree, SubRowGroup, sub_row_of};

/// One displayed row.
pub(in crate::ui::panel) struct DisplayRow<Id> {
    pub(in crate::ui::panel) key: LayerRowKey<Id>,
    depth: usize,
    /// The depth the row paints at: a filtered view lists rows at their shown depth and paints them at
    /// the true one.
    pub(in crate::ui::panel) paint_depth: usize,
    /// For a sub-row, the indent steps of its eye: one past its layer's for the header, two for an item, as Photoshop
    /// nests them under the layer's thumbnail; one for an item of a group with no header.
    sub_steps: Option<usize>,
    pub(super) has_children: bool,
    pub(super) open: bool,
}

/// What the display order derives from: the tree's tracked source, its [order revision](LayerTree::order_revision),
/// or its tracked revision when it has none or the filter is active, the filter and the groups a reveal opens. A change
/// of any of them builds the rows again; nothing else does.
#[derive(MemoProps)]
pub(in crate::ui::panel) struct RowsKey<'a, Id> {
    pub(in crate::ui::panel) source: u64,
    pub(in crate::ui::panel) order: Option<u64>,
    pub(in crate::ui::panel) tree: Option<Revision>,
    pub(in crate::ui::panel) filter: &'a LayerFilter,
    #[memo_props(hash = "tree ids are plain model ids (LayerTree::Id: PlainData); Hash covers them")]
    pub(in crate::ui::panel) opened: &'a [Id],
}

/// The display order of the tree, derived from a [`RowsKey`] and kept across passes.
pub(in crate::ui::panel) struct RowsModel<Id> {
    pub(in crate::ui::panel) rows: Vec<DisplayRow<Id>>,
    /// The row keys in display order.
    keys: Vec<LayerRowKey<Id>>,
    /// The first displayed position of a row key, for selection and keyboard lead lookups.
    positions: HashMap<LayerRowKey<Id>, usize>,
    /// The filter left a layer out.
    pub(in crate::ui::panel) filtered: bool,
    /// The filter left a layer out and lists a layer it held at a shallower depth: the depths no longer tell which
    /// layer holds a row, so a drop finds its place by its neighbors.
    flattened: bool,
    /// The number the list keeps its display order by: it follows the key.
    revision: u64,
}

impl<Id: Clone + Eq + Hash> RowsModel<Id> {
    /// The rows of `tree` for `filter`, with the groups in `opened` shown open besides the tree's own.
    fn walk<T: LayerTree<Id = Id>>(tree: &T, filter: &LayerFilter, opened: &[Id], revision: u64) -> Self {
        let active = filter.active();
        let mut walk = Walk {
            tree,
            filter,
            active,
            open_all: active && filter.lists_closed_contents(),
            holds: filter.keeps_holders(),
            opened,
            left_out: false,
            promoted: false,
        };
        let mut rows = Vec::new();
        push_level(&mut walk, tree.children(None), Level { shown: 0, true_depth: 0 }, &mut rows);
        let mut keys = Vec::with_capacity(rows.len());
        let mut positions = HashMap::with_capacity(rows.len());
        for (at, row) in rows.iter().enumerate() {
            keys.push(row.key.clone());
            positions.entry(row.key.clone()).or_insert(at);
        }
        RowsModel { rows, keys, positions, filtered: walk.left_out, flattened: walk.promoted, revision }
    }
}

/// The rows of the tree as the list shows them: layers, and under each layer the rows of its open sub-row groups.
pub(in crate::ui::panel) struct LayerRows<'t, T: LayerTree> {
    tree: &'t T,
    model: Arc<RowsModel<T::Id>>,
}

impl<'t, T: LayerTree> LayerRows<'t, T> {
    /// The rows for `filter` and `opened`, derived by the body `cx` from the tracked `tree`.
    pub(in crate::ui::panel) fn new(cx: &BodyCx<'_>, tree: &'t Tracked<T>, filter: &LayerFilter, opened: &[T::Id]) -> Self {
        let order = tree.order_revision();
        let tracked = (order.is_none() || filter.active()).then(|| tree.revision());
        let key = RowsKey { source: tree.source(), order, tree: tracked, filter, opened };
        // The low half of the key's hash tells the list when the order changed.
        let revision = MemoKey::of(&key) as u64;
        let model = cx.derived(&key, || RowsModel::walk(&**tree, filter, opened, revision));
        LayerRows { tree: &**tree, model }
    }

    pub(in crate::ui::panel) fn rows(&self) -> &[DisplayRow<T::Id>] {
        &self.model.rows
    }

    pub(in crate::ui::panel) fn filtered(&self) -> bool {
        self.model.filtered
    }

    /// Whether the rows' depths no longer tell which layer holds each ([`RowsModel`]).
    pub(in crate::ui::panel) fn flattened(&self) -> bool {
        self.model.flattened
    }

    pub(in crate::ui::panel) fn keys(&self) -> &[LayerRowKey<T::Id>] {
        &self.model.keys
    }
}

impl<T: LayerTree> DisplayOrder<LayerRowKey<T::Id>> for LayerRows<'_, T> {
    fn len(&self) -> usize {
        self.model.rows.len()
    }

    fn key(&self, at: usize) -> LayerRowKey<T::Id> {
        self.model.rows[at].key.clone()
    }

    fn index_of(&self, key: &LayerRowKey<T::Id>) -> Option<usize> {
        self.model.positions.get(key).copied()
    }

    fn depth(&self, at: usize) -> usize {
        self.model.rows[at].depth
    }

    fn has_children(&self, at: usize) -> bool {
        self.model.rows[at].has_children
    }

    /// A [`LayerKind::Layer`] or [`LayerKind::Group`] row holds other rows, so it takes a drop into itself when it is empty too.
    fn allows_center_drop(&self, at: usize) -> bool {
        let row = &self.model.rows[at];
        // A group takes a drop on its middle band whether or not it holds anything yet; so does a layer, at any depth.
        row.has_children || matches!(&row.key, LayerRowKey::Layer(id) if matches!(self.tree.info(id).kind, LayerKind::Group | LayerKind::Layer))
    }

    fn open(&self, at: usize) -> bool {
        self.model.rows[at].open
    }

    /// Effects and Smart Filter rows are parts of the layer above them, not layers in it.
    fn is_part(&self, at: usize) -> bool {
        matches!(self.model.rows[at].key, LayerRowKey::Effects(..) | LayerRowKey::Filters(..))
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        match &self.model.rows[at].key {
            LayerRowKey::Layer(id) | LayerRowKey::Mask(id, _) => Some(Cow::Owned(self.tree.info(id).name)),
            sub => sub_row_of(self.tree, sub).map(|row| Cow::Owned(row.label)),
        }
    }

    fn revision(&self) -> Option<u64> {
        Some(self.model.revision)
    }
}

impl<T: LayerTree> ItemSource<LayerRowKey<T::Id>> for LayerRows<'_, T> {
    fn indexed_auto_rows(&self) -> bool {
        self.model.positions.len() == self.model.rows.len()
    }

    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        match &self.model.rows[at].key {
            LayerRowKey::Layer(id) if *column == EYE => self.tree.info(id).visible,
            LayerRowKey::Layer(id) if *column == LOCK => {
                let info = self.tree.info(id);
                info.locks.any() || info.inherited_lock
            }
            LayerRowKey::Layer(_) => false,
            sub if *column == EYE => sub_row_of(self.tree, sub).is_some_and(|row| row.on),
            _ => false,
        }
    }

    fn toggle_enabled(&self, at: usize, column: &ColumnKey) -> bool {
        match &self.model.rows[at].key {
            LayerRowKey::Layer(id) if *column == LOCK => {
                let info = self.tree.info(id);
                !info.inherited_lock || info.locks.any()
            }
            _ => true,
        }
    }

    fn sub_row(&self, at: usize) -> Option<usize> {
        self.model.rows[at].sub_steps
    }
}

#[derive(Clone, Copy)]
struct Level {
    shown: usize,
    true_depth: usize,
}

fn leaf<Id>(key: LayerRowKey<Id>, level: Level) -> DisplayRow<Id> {
    DisplayRow { key, depth: level.shown, paint_depth: level.true_depth, sub_steps: None, has_children: false, open: false }
}

/// A walk of the tree for the display order.
struct Walk<'a, T: LayerTree> {
    tree: &'a T,
    filter: &'a LayerFilter,
    /// The filter is on: each layer is asked whether it is listed.
    active: bool,
    /// The filter lists the contents of closed groups.
    open_all: bool,
    /// A row that holds a listed row stays listed at its own depth ([`LayerFilter::keeps_holders`]).
    holds: bool,
    opened: &'a [T::Id],
    /// A layer was not listed.
    left_out: bool,
    /// A layer that was not listed held a listed one, which lists at a shallower depth than its own.
    promoted: bool,
}

fn push_level<T: LayerTree>(walk: &mut Walk<'_, T>, children: Vec<T::Id>, level: Level, out: &mut Vec<DisplayRow<T::Id>>) {
    let tree = walk.tree;
    for id in children {
        let below = tree.children(Some(&id));
        let shown = !walk.active || tree.listed(&id, walk.filter);
        walk.left_out |= !shown;
        let open = walk.open_all || (!below.is_empty() && (tree.is_open(&id) || walk.opened.contains(&id)));
        if !shown && walk.holds {
            // The holder comes before what it holds, so what it holds is walked into its own buffer first.
            let mut held = Vec::new();
            if open {
                push_level(walk, below, Level { shown: level.shown + 1, true_depth: level.true_depth + 1 }, &mut held);
            }
            if !held.is_empty() {
                let mut row = leaf(LayerRowKey::Layer(id), level);
                row.has_children = true;
                row.open = true;
                out.push(row);
                out.append(&mut held);
            }
            continue;
        }
        let at = out.len();
        if shown {
            let mut row = leaf(LayerRowKey::Layer(id.clone()), level);
            row.has_children = !below.is_empty();
            let row_has_children = row.has_children;
            row.open = row.has_children && open;
            out.push(row);
            let steps = tree_steps(level.true_depth, row_has_children);
            push_sub_rows(tree, &id, Level { shown: level.shown + 1, true_depth: level.true_depth + 1 }, steps, out);
        }
        let after_sub_rows = out.len();
        if open {
            let inner = Level { shown: level.shown + usize::from(shown), true_depth: level.true_depth + 1 };
            push_level(walk, below, inner, out);
            walk.promoted |= !shown && out.len() > after_sub_rows;
        }
        if shown && walk.open_all {
            // A group with no match inside has nothing to open.
            out[at].has_children = out.len() > after_sub_rows;
            out[at].open = out[at].has_children;
        }
    }
}

/// The open groups of `id`'s sub-rows, Smart Filters, effects, then the mask's effects: a group's header one indent
/// step past its layer's eye and its items one further, or its items at the header's step when it has no header.
fn push_sub_rows<T: LayerTree>(tree: &T, id: &T::Id, level: Level, steps: usize, out: &mut Vec<DisplayRow<T::Id>>) {
    let row = |key, at: usize| DisplayRow { sub_steps: Some(steps + at), ..leaf(key, level) };
    for group in [SubRowGroup::SmartFilters, SubRowGroup::Effects, SubRowGroup::MaskEffects] {
        if !tree.sub_rows_open(id, group) {
            continue;
        }
        let Some(sub) = tree.sub_rows(id, group) else { continue };
        let headed = sub.header.is_some();
        if headed {
            out.push(row(LayerRowKey::of_sub_row(id.clone(), group, None), 1));
        }
        let items_at = 1 + usize::from(headed);
        (0..sub.items.len()).for_each(|i| out.push(row(LayerRowKey::of_sub_row(id.clone(), group, Some(i)), items_at)));
    }
}

/// The closed ancestors of `id`, outermost first, as the opens that reveal it.
fn closed_ancestor_opens<T: LayerTree>(tree: &T, id: &T::Id) -> Vec<OpenChange<T::Id>> {
    let mut opens = Vec::new();
    let mut current = tree.parent(id);
    while let Some(parent) = current {
        if !tree.is_open(&parent) {
            opens.push(OpenChange::new(parent.clone(), true));
        }
        current = tree.parent(&parent);
    }
    opens.reverse();
    opens
}

/// What the pass reveals: the layer to scroll to and the groups to open on the way.
pub(in crate::ui::panel) struct RevealPlan<Id> {
    pub(in crate::ui::panel) target: Option<Id>,
    pub(in crate::ui::panel) opens: Vec<OpenChange<Id>>,
}

impl<Id: Clone> RevealPlan<Id> {
    pub(in crate::ui::panel) fn opened(&self) -> Vec<Id> {
        self.opens.iter().map(|open| open.key.clone()).collect()
    }
}

/// The reveal the app named: with [`Groups::Open`] the layer, past its closed ancestors opened; with [`Groups::Keep`]
/// its outermost closed ancestor, else the layer.
pub(in crate::ui::panel) fn reveal_plan<T: LayerTree>(tree: &T, named: Option<(T::Id, Groups)>) -> RevealPlan<T::Id> {
    let Some((id, groups)) = named else { return RevealPlan { target: None, opens: Vec::new() } };
    let opens = closed_ancestor_opens(tree, &id);
    match groups {
        Groups::Open => RevealPlan { target: Some(id), opens },
        Groups::Keep => RevealPlan { target: Some(opens.into_iter().next().map_or(id, |open| open.key)), opens: Vec::new() },
    }
}

/// The app's selected sub-row, in a pass that has to take the list's lead back to it. A sub-row key is a position, so
/// once rows move, the lead the list kept names another one. That is after a move of sub-rows, and when the app's
/// selected sub-rows or the one that leads them changed without a pick of the list (its own command, an undo); any other
/// lead stays where it is.
pub(super) fn lead_back<T: LayerTree>(cx: &PanelContext<'_, T>, session: &mut Session<T::Id>) -> Option<LayerRowKey<T::Id>> {
    let selected: Vec<_> = cx.selection.sub_row.iter().chain(&cx.selection.sub_rows).cloned().collect();
    // The set alone would miss a lead that went to another of its rows.
    let changed = cx.selection.sub_row != session.sub_row
        || selected.len() != session.sub_rows.len()
        || !selected.iter().all(|row| session.sub_rows.contains(row));
    session.sub_row.clone_from(&cx.selection.sub_row);
    session.sub_rows = selected;
    let picked = std::mem::take(&mut session.picked);
    let moved = std::mem::take(&mut session.moved);
    cx.selection.sub_row.clone().filter(|_| moved || (changed && !picked))
}

/// The tree's selection as the list holds it: the selected layers and the sub-rows selected on their own, the leading one or
/// else the active layer as the lead, and the anchor the last pick left while the selection is still what that pick
/// produced.
pub(super) fn list_selection<T: LayerTree>(cx: &PanelContext<'_, T>, session: &Session<T::Id>) -> Selection<LayerRowKey<T::Id>> {
    let mut items: Vec<LayerRowKey<T::Id>> = cx.selection.layers.iter().cloned().map(LayerRowKey::Layer).collect();
    items.extend(cx.selection.sub_row.iter().chain(&cx.selection.sub_rows).cloned());
    let lead = cx.selection.sub_row.clone().or_else(|| cx.selection.active.clone().map(LayerRowKey::Layer));
    let same = session.produced.len() == cx.selection.layers.len() && session.produced.iter().all(|id| cx.selection.layers.contains(id));
    let anchor = session.anchor.clone().filter(|_| same).or_else(|| lead.clone());
    Selection::new(items, lead, anchor)
}

/// Whether a thumbnail click acts on its own and does not select the row. A frame's thumbnails take the clicks a
/// layer thumbnail takes.
pub(in crate::ui::panel) fn thumb_click_replaces_select(part: LayerPart, mods: Mods, info: &LayerInfo) -> bool {
    let on_mask = matches!(part, LayerPart::LayerMask | LayerPart::VectorMask | LayerPart::FilterMask);
    if mods.cmd {
        return on_mask || info.thumb_loads_selection;
    }
    if on_mask { mods.shift || mods.alt } else { mods.alt && !mods.shift }
}

/// The part of the layer the thumbnail `which` of the row `key` shows: a layer row's from its thumbnails, a Smart
/// Filters header's the filter mask. A sub-row's picture shows no part of the layer (`None`).
pub(super) fn thumb_part<Id>(key: &LayerRowKey<Id>, info: &LayerInfo, which: ThumbTarget) -> Option<LayerPart> {
    match key {
        LayerRowKey::Layer(_) => Some(info.thumb_shows(which).unwrap_or(LayerPart::Pixels)),
        LayerRowKey::Filters(_, None) if which == ThumbTarget::First => Some(LayerPart::FilterMask),
        _ => None,
    }
}

/// The readers of the eye and lock sweeps, kept across passes while the pointer is held.
#[derive(Clone)]
pub(in crate::ui::panel) struct ToggleSweeps {
    eye: SweepApply,
    lock: SweepApply,
}

impl ToggleSweeps {
    /// The readers for `look` and `eye_alt`. The eye shows only the pressed layer on Alt; the lock column ignores Alt.
    /// Under `ColorBar` the eye claims Cmd and Cmd+Alt and the lock claims Alt, for the host's Outline, Outline Others
    /// and Lock Others. With [`EyeAlt::Host`] the eye claims Alt and Alt+Shift as well, for the host's own rule.
    pub(in crate::ui::panel) fn for_look(look: LayerRowLook, eye_alt: EyeAlt) -> Self {
        let mut sweeps = match look {
            LayerRowLook::EyeLabel => ToggleSweeps { eye: SweepApply::show_only(), lock: SweepApply::new() },
            LayerRowLook::ColorBar => ToggleSweeps {
                eye: SweepApply::show_only().claims(Mods::CMD).claims(Mods { cmd: true, alt: true, ..Mods::NONE }),
                lock: SweepApply::new().claims(Mods::ALT),
            },
        };
        if eye_alt == EyeAlt::Host {
            sweeps.eye = sweeps.eye.claims(Mods::ALT).claims(Mods { alt: true, shift: true, ..Mods::NONE });
        }
        sweeps
    }

    /// The sweep reader of `column`.
    pub(super) fn of(&mut self, column: LayerColumn) -> &mut SweepApply {
        if column == LayerColumn::Visibility { &mut self.eye } else { &mut self.lock }
    }
}
