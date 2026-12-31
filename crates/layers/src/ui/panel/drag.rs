//! Drag and drop: what a reorder of the list means for layers, effects and Smart Filters, the
//! payload that footer buttons accept, and the stacking commands.

use craft_behavior::{Cursor, DisplayOrder, DropOperation, EditEvent, IconId, Mixed, PaintedCursor};
use craft_keymap::Mods;
use craft_ui::contract::{DragEnd, DropAt, ListDrag, ReorderMove};
use std::collections::HashSet;
use std::sync::Arc;

use super::LayersPanelCommands;
use super::events::{LayerDrop, LayerMove, LayerPosition, LayersEvent, MaskMove, RowTransfer, SubRowMove};
use crate::ui::tree::{LayerPart, LayerRowKey, LayerTree, SubRowGroup};

/// What a drag from the Layers panel carries for the drop targets outside its rows: the footer buttons, the rows
/// that take a mask, and the app's own targets (a document tab that copies the dragged layers into its document).
///
/// An app reads it from the drag session: `craft_ui::runtime::drag::active::<LayersDrag<Id>>(ctx)` while it is held,
/// or a collection's `DropKind::new::<LayersDrag<Id>>` for the drop.
#[derive(Clone, Debug, PartialEq)]
pub struct LayersDrag<K> {
    /// The list the drag started in.
    pub(super) list: egui::Id,
    /// The dragged rows, or the one mask thumbnail.
    pub(super) keys: Vec<LayerRowKey<K>>,
    /// The hash of the document the panel showed when the drag started ([`document_hash`]).
    document: Option<u64>,
}

/// The one hash of a document key: [`LayersPanel::document`](super::LayersPanel::document) stores it and
/// [`LayersDrag::document`] returns it, so an app compares a drag's source document with its own key.
pub fn document_hash(key: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher as _;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

impl<K> LayersDrag<K> {
    /// The hash ([`document_hash`]) of the document the drag started in; `None` when the panel was given no
    /// [`LayersPanel::document`](super::LayersPanel::document).
    pub fn document(&self) -> Option<u64> {
        self.document
    }

    /// The dragged layers, top first; empty when the drag carries effects, Smart Filter rows or a mask.
    pub fn layers(&self) -> Vec<&K> {
        if self.keys.iter().all(LayerRowKey::is_layer) { self.keys.iter().map(LayerRowKey::layer).collect() } else { Vec::new() }
    }

    pub(super) fn new(list: egui::Id, document: Option<u64>, keys: Vec<LayerRowKey<K>>) -> Self {
        Self { list, keys, document }
    }

    /// The payload a row drag carries.
    pub(super) fn of_rows(drag: &ListDrag<LayerRowKey<K>>, document: Option<u64>) -> Self
    where
        K: Clone,
    {
        Self { list: drag.list, keys: drag.keys.clone(), document }
    }
}

fn sub_row_group<K>(key: &LayerRowKey<K>) -> Option<SubRowGroup> {
    key.sub_row().map(|(group, _)| group)
}

/// Whether the items of a layer's sub-row group drag within it: the tree's [`SubRows::reorderable`](crate::ui::tree::SubRows::reorderable).
pub(super) fn reorderable<T: LayerTree>(tree: &T) -> impl Fn(&T::Id, SubRowGroup) -> bool + '_ {
    move |id, group| tree.sub_rows(id, group).is_some_and(|rows| rows.reorderable)
}

/// The layer whose effects or Smart Filter row `key` is, unless `moved` carries that layer.
fn sub_row_owner<'k, K: Clone + PartialEq>(key: Option<&'k LayerRowKey<K>>, moved: &[LayerRowKey<K>]) -> Option<&'k K> {
    key.filter(|key| sub_row_group(key).is_some()).map(LayerRowKey::layer).filter(|owner| !moved.contains(&LayerRowKey::Layer((*owner).clone())))
}

/// The rows of `order` that stay once the rows `mv` moves are taken out, and the position `mv` lands at among them.
fn landing<'o, K: PartialEq>(order: &'o [LayerRowKey<K>], mv: &ReorderMove<LayerRowKey<K>>) -> (Vec<&'o LayerRowKey<K>>, usize) {
    let remaining: Vec<&LayerRowKey<K>> = order.iter().filter(|key| !mv.keys.contains(key)).collect();
    let to = mv.to.min(remaining.len());
    (remaining, to)
}

/// The layer and the place a move of layers means on the displayed rows: the one encoding every layer drop reports,
/// as a target and a position. A place is reported one way: into a group at its first slot, else before the next
/// sibling, else after the last sibling. `None` for a place no layer names.
pub(super) fn host_place<K: Clone + PartialEq>(
    mv: &ReorderMove<LayerRowKey<K>>,
    order: &[LayerRowKey<K>],
    parent_of: &dyn Fn(&K) -> Option<K>,
    relaxed: bool,
) -> Option<(K, LayerPosition)> {
    let (remaining, to) = landing(order, mv);
    let parent = mv.parent.as_ref().map(|key| key.layer().clone());
    let (above, below) = (to.checked_sub(1).and_then(|at| remaining.get(at)).copied(), remaining.get(to).copied());
    let sub_row_owner = |key| sub_row_owner(key, &mv.keys);
    // Into a group at its first slot: right below its row (a drop onto a closed group), or below its effects rows when
    // its layers follow them.
    let first_slot = |group: &K| match above {
        Some(LayerRowKey::Layer(id)) => id == group,
        Some(key) => {
            sub_row_owner(Some(key)) == Some(group) && matches!(below, Some(LayerRowKey::Layer(next)) if parent_of(next).as_ref() == Some(group))
        }
        None => false,
    };
    if let Some(group) = parent.clone().filter(first_slot) {
        return Some((group, LayerPosition::Into));
    }
    // A gap among a layer's effects or Smart Filter rows that is in that layer (a stacking key moving up past them
    // reports it; `accepts_drop` refuses it to a pointer) is the place before the layer.
    if let Some(owner) = sub_row_owner(below).filter(|owner| parent.as_ref() == Some(*owner) && sub_row_owner(above) == Some(*owner)) {
        return Some((owner.clone(), LayerPosition::Before));
    }
    // No layer lands above or among a layer's effects or Smart Filter rows: they belong to it.
    if sub_row_owner(below).is_some() {
        return None;
    }
    // The place below them is below that layer. The list lays those rows under the layer as its children, so the place
    // has the layer as `parent` when its indent reaches them.
    if let Some(owner) = sub_row_owner(above).filter(|owner| parent.as_ref() == Some(*owner) || parent == parent_of(owner)) {
        return Some((owner.clone(), LayerPosition::After));
    }
    let fits = |id: &K| relaxed || parent_of(id) == parent;
    let next = remaining.get(to).copied().and_then(|key| match key {
        LayerRowKey::Layer(id) if fits(id) => Some(id.clone()),
        _ => None,
    });
    let previous = remaining[..to].iter().rev().find_map(|key| match key {
        LayerRowKey::Layer(id) if fits(id) => Some(id.clone()),
        _ => None,
    });
    match (next, previous, parent) {
        (Some(next), _, _) => Some((next, LayerPosition::Before)),
        (None, Some(previous), _) => Some((previous, LayerPosition::After)),
        (None, None, Some(parent)) => Some((parent, LayerPosition::Into)),
        (None, None, None) => None,
    }
}

/// The layer and the position a host payload dropped at `at` means: onto a layer row is `Into` it; in the tree view a
/// gap past the last row is `After` the last top-level layer, since the last row shown may be a group's child or a
/// layer's sub-row; any other gap, and every gap of a `filtered` view (which lists nested layers at the top level),
/// goes through [`host_place`] as a move of no rows, matched by neighbours alone because the gap names no group.
/// `None` onto a sub-row and where no layer is near.
pub(super) fn host_drop_place<K: Clone + PartialEq>(
    order: &[LayerRowKey<K>],
    parent_of: &dyn Fn(&K) -> Option<K>,
    filtered: bool,
    at: &DropAt<LayerRowKey<K>>,
) -> Option<(K, LayerPosition)> {
    match at {
        DropAt::Onto(LayerRowKey::Layer(id)) => Some((id.clone(), LayerPosition::Into)),
        DropAt::Gap { insert, .. } if !filtered && *insert >= order.len() => order.iter().rev().find_map(|key| match key {
            LayerRowKey::Layer(id) if parent_of(id).is_none() => Some((id.clone(), LayerPosition::After)),
            _ => None,
        }),
        DropAt::Gap { key: Some(key), insert, .. } => host_place(&ReorderMove::new(key.clone(), Vec::new(), *insert, false), order, parent_of, true),
        _ => None,
    }
}

/// What a reorder of the displayed rows means. `order` is the display order the move was made in,
/// `parent_of` the tree's parent of a layer and `reorderable` whether a layer's sub-row group drags within itself
/// ([`reorderable`]). A filtered view that lists the layers a left-out group holds at that group's depth matches the
/// landing place by neighbors alone (`relaxed`).
pub(super) fn layer_drop<K: Clone + PartialEq>(
    mv: &ReorderMove<LayerRowKey<K>>,
    order: &[LayerRowKey<K>],
    parent_of: &dyn Fn(&K) -> Option<K>,
    reorderable: &dyn Fn(&K, SubRowGroup) -> bool,
    relaxed: bool,
) -> Option<LayerDrop<K>> {
    if mv.keys.is_empty() {
        return None;
    }
    if mv.keys.iter().all(LayerRowKey::is_layer) {
        let layers: Vec<K> = mv.keys.iter().map(|key| key.layer().clone()).collect();
        let (target, position) = host_place(mv, order, parent_of, relaxed)?;
        return Some(LayerDrop::Layers(LayerMove::new(layers, target, position, mv.copy)));
    }
    let (remaining, to) = landing(order, mv);
    // Sub-rows: all of one layer and one group.
    let owner = mv.keys[0].layer();
    let group = sub_row_group(&mv.keys[0])?;
    if mv.keys.iter().any(|key| key.layer() != owner || sub_row_group(key) != Some(group)) {
        return None;
    }
    let landing = remaining[..to].iter().rev().find_map(|key| match key {
        LayerRowKey::Layer(id) => Some(id),
        _ => None,
    });
    if let Some(landing) = landing.filter(|landing| *landing != owner) {
        return Some(LayerDrop::Transfer(RowTransfer { rows: mv.keys.clone(), to: landing.clone(), copy: mv.copy }));
    }
    if !reorderable(owner, group) {
        return None;
    }
    let [moved] = mv.keys.as_slice() else { return None };
    let Some((_, Some(from))) = moved.sub_row() else { return None };
    let in_group = |key: &LayerRowKey<K>| key.layer() == owner && key.sub_row().is_some_and(|(of, _)| of == group);
    // The group's first slot: after its header, or at its first item when it has none. The slots are counted among the
    // group's items left once the moved one is taken out, top first.
    let first = remaining.iter().position(|&key| in_group(key))?;
    let headed = matches!(remaining[first].sub_row(), Some((_, None)));
    if to < first + usize::from(headed) {
        return None;
    }
    let slot = remaining[..to].iter().filter(|&&key| in_group(key) && matches!(key.sub_row(), Some((_, Some(_))))).count();
    (slot != from || mv.copy).then(|| LayerDrop::SubRows(SubRowMove { layer: owner.clone(), group, from, to: slot, copy: mv.copy }))
}

/// Whether a stacking key keeps `rows` in the group that holds them: the tree keeps them off the top level, or only
/// there.
fn stays_in_group<T: LayerTree>(tree: &T, rows: &[LayerRowKey<T::Id>]) -> bool {
    only_on_top(tree, rows) || !tree.top_level_takes(rows)
}

/// The layer and the place a stacking key's move `mv` means in a flattened view, named by a listed layer of the group
/// the moved layers share. A gap between the rows of two groups is in the moved layers' own group. Layers that stay in
/// their group ([`stays_in_group`]) go on past the rows of other groups to the next gap beside a layer of their own; a
/// move to the end of the list stops at the last such gap. `None` when no gap on their way is beside one, when the moved
/// layers are of several groups, and when the list names another group for the place than the one it lists them in.
/// The returned gap is counted after removing the moved rows.
pub(super) fn key_place<T: LayerTree>(
    tree: &T,
    mv: &ReorderMove<LayerRowKey<T::Id>>,
    order: &[LayerRowKey<T::Id>],
) -> Option<(T::Id, LayerPosition, usize)> {
    let holder = tree.parent(mv.keys.first()?.layer());
    if !mv.keys.iter().all(|key| key.is_layer() && tree.parent(key.layer()) == holder) {
        return None;
    }
    let stays = stays_in_group(tree, &mv.keys);
    let (remaining, to) = landing(order, mv);
    let listed: HashSet<_> = remaining.iter().filter(|key| key.is_layer()).map(|key| key.layer()).collect();
    let listed_holder = std::iter::successors(holder.clone(), |group| tree.parent(group)).find(|group| listed.contains(group));
    if !stays && mv.parent != listed_holder.map(LayerRowKey::Layer) {
        return None;
    }
    let own = |id: &T::Id| tree.parent(id) == holder;
    // The gaps the first and last moved rows leave.
    let left = |row: usize| order[..row].iter().filter(|key| !mv.keys.contains(key)).count();
    let first = left(order.iter().position(|key| mv.keys.contains(key))?);
    let last = left(order.iter().rposition(|key| mv.keys.contains(key))?);
    let split = remaining[first..last].iter().any(|key| key.is_layer() && own(key.layer()));
    if !split && (first..=last).contains(&to) {
        return None;
    }
    let up_from = |id: &T::Id| std::iter::successors(Some(id.clone()), |id| tree.parent(id));
    let place = |gap: usize| {
        let above = gap.checked_sub(1).and_then(|row| remaining.get(row)).copied();
        let below = remaining.get(gap);
        let next = match below {
            Some(LayerRowKey::Layer(id)) if own(id) => Some(id),
            _ => None,
        };
        if let (Some(group), Some(above)) = (&holder, above)
            && above.layer() == group
            && (above.is_layer() || next.is_some())
        {
            let crossed_row = remaining[gap.min(first)..gap.max(first)].iter().any(|key| key.sub_row().is_none() || key.layer() != group);
            return (split || crossed_row).then(|| (group.clone(), LayerPosition::Into, gap));
        }
        let ends = |id: &T::Id| !below.is_some_and(|key| up_from(key.layer()).any(|held| held == *id));
        if let Some(owner) =
            above.filter(|row| row.sub_row().is_some()).map(LayerRowKey::layer).filter(|id| listed.contains(*id) && own(id) && ends(id))
        {
            return Some((owner.clone(), LayerPosition::After, gap));
        }
        if let Some(next) = next {
            return Some((next.clone(), LayerPosition::Before, gap));
        }
        // The previous sibling can end with rows inside it.
        let previous = up_from(above?.layer()).find(|id| own(id)).filter(|id| listed.contains(id) && ends(id))?;
        Some((previous, LayerPosition::After, gap))
    };
    if let Some(at) = place(to) {
        return Some(at);
    }
    if !stays {
        return None;
    }
    // Only a move to the end of the list turns back to the last place in the group: a step past its edge does nothing.
    if to >= last {
        let start = if split { first } else { last };
        let back = || (to == remaining.len()).then(|| (start + 1..to).rev().find_map(&place)).flatten();
        (to + 1..=remaining.len()).find_map(&place).or_else(back)
    } else if to <= first {
        let end = if split { last } else { first };
        let back = || (to == 0).then(|| (1..end).find_map(&place)).flatten();
        (0..to).rev().find_map(&place).or_else(back)
    } else {
        None
    }
}

/// The layer drop the list's move `mv` means: [`layer_drop`], or for a copy that no other row can name a place for,
/// [`copy_beside_itself`]. `gap` is the position in `order` of the gap the list landed the drag in. In a flattened view
/// (`relaxed`) a stacking key's move (`by_key`) lands in the moved layers' own group where it can ([`key_place`]). The
/// host's rule is applied to the layer destination either names; effects and Smart Filter moves keep their existing
/// acceptance rules. Returns the drop and its index after removing the moved rows.
pub(super) fn accepted_layer_drop<T: LayerTree>(
    tree: &T,
    mv: &ReorderMove<LayerRowKey<T::Id>>,
    order: &[LayerRowKey<T::Id>],
    gap: usize,
    (relaxed, by_key): (bool, bool),
) -> Option<(LayerDrop<T::Id>, usize)> {
    let key_layers = relaxed && by_key && mv.keys.iter().all(LayerRowKey::is_layer);
    let (drop, to) = copy_beside_itself(tree, mv, order, gap)
        .map(|movement| (LayerDrop::Layers(movement), mv.to))
        .or_else(|| {
            let (target, position, to) = key_layers.then(|| key_place(tree, mv, order)).flatten()?;
            let movement = LayerMove::new(mv.keys.iter().map(|key| key.layer().clone()).collect(), target, position, mv.copy);
            Some((LayerDrop::Layers(movement), to))
        })
        .or_else(|| {
            let drop = layer_drop(mv, order, &|id| tree.parent(id), &reorderable(tree), relaxed)?;
            // A flattened key must find a new gap to move rows into their own group.
            if key_layers
                && let LayerDrop::Layers(movement) = &drop
                && movement.position == LayerPosition::Into
                && mv.keys.iter().all(|key| tree.parent(key.layer()).as_ref() == Some(&movement.target))
            {
                return None;
            }
            Some((drop, mv.to))
        })?;
    match &drop {
        LayerDrop::Layers(movement) if !tree.accepts_layer_move(movement) => None,
        _ => Some((drop, to)),
    }
}

/// Where a copy of every layer the list shows lands, such as the only layer of a document: beside the dragged layer at
/// `gap`, since [`landing`] leaves no row to name the place by, and its position is the same above and below. Never below
/// a Background. `None` for a move and when the list shows a layer the drag does not carry.
fn copy_beside_itself<T: LayerTree>(
    tree: &T,
    mv: &ReorderMove<LayerRowKey<T::Id>>,
    order: &[LayerRowKey<T::Id>],
    gap: usize,
) -> Option<LayerMove<T::Id>> {
    if !mv.copy || !mv.keys.iter().all(LayerRowKey::is_layer) {
        return None;
    }
    let dragged = |id: &T::Id| mv.keys.iter().any(|key| key.layer() == id);
    let inside_dragged = |id: &T::Id| std::iter::successors(tree.parent(id), |group| tree.parent(group)).any(|group| dragged(&group));
    if !order.iter().all(|key| dragged(key.layer()) || inside_dragged(key.layer())) {
        return None;
    }
    let beside = |key: &&LayerRowKey<T::Id>| key.is_layer() && !inside_dragged(key.layer());
    let (above, below) = order.split_at(gap.min(order.len()));
    let (target, position) = match (below.iter().find(beside), above.iter().rev().find(beside)) {
        (Some(next), _) => (next.layer(), LayerPosition::Before),
        (None, Some(previous)) if tree.info(previous.layer()).background => (previous.layer(), LayerPosition::Before),
        (None, Some(previous)) => (previous.layer(), LayerPosition::After),
        (None, None) => return None,
    };
    Some(LayerMove::new(mv.keys.iter().map(|key| key.layer().clone()).collect(), target.clone(), position, true))
}

/// Whether dragged rows may land before position `insert` of `order`, the keys of the displayed `rows`. A pointer
/// lands above or among a layer's effects or Smart Filter rows only over that layer's own row, which goes into it.
/// A stacking key that takes effects or Smart Filter rows from the top level to a layer's first slot also sets `over` to
/// that layer's row. Otherwise
/// (`over` is `None`), it may land right below the owner's row only when it has children and is open; a gap among its
/// later effects or Smart Filter rows lands before the owner (see `host_place`). Smart Filter rows released on the
/// top half of their own layer's row stay there: that gap would hand them to the layer above.
pub(super) fn accepts_gap<K: Clone + PartialEq>(
    drag: &ListDrag<LayerRowKey<K>>,
    rows: &dyn DisplayOrder<LayerRowKey<K>>,
    order: &[LayerRowKey<K>],
    (over, insert): (Option<&LayerRowKey<K>>, usize),
) -> bool {
    if let (Some(LayerRowKey::Layer(on)), Some(LayerRowKey::Filters(owner, _))) = (over, drag.keys.first())
        && on == owner
        && order.get(insert) == over
    {
        return false;
    }
    let owner = sub_row_owner(order.get(insert), &drag.keys).filter(|_| drag.keys.iter().all(LayerRowKey::is_layer));
    owner.is_none_or(|owner| match over {
        Some(over) => *over == LayerRowKey::Layer(owner.clone()),
        None => insert.checked_sub(1).is_some_and(|row| {
            sub_row_owner(order.get(row), &drag.keys) == Some(owner)
                || (order[row] == LayerRowKey::Layer(owner.clone()) && rows.has_children(row) && rows.open(row))
        }),
    })
}

/// Whether the dragged `rows` are layers that lie only at the top level. Effects and Smart Filters belong to a layer and
/// move between layers, so the tree is not asked about them.
pub(super) fn only_on_top<T: LayerTree>(tree: &T, rows: &[LayerRowKey<T::Id>]) -> bool {
    rows.iter().all(LayerRowKey::is_layer) && tree.top_level_only(rows)
}

/// Whether two rows lie in the same group of the tree: layers with one parent, or sub-rows of one layer.
pub(super) fn share_group<T: LayerTree>(tree: &T, a: &LayerRowKey<T::Id>, b: &LayerRowKey<T::Id>) -> bool {
    if a.is_layer() && b.is_layer() { tree.parent(a.layer()) == tree.parent(b.layer()) } else { a.layer() == b.layer() }
}

/// Whether the tree takes the drop the list would report as `mv`, with the modifiers held during the hover. The tree is
/// asked about the layer drop `mv` means ([`accepted_layer_drop`], with the same `order`, `gap`, `relaxed` and `by_key`),
/// in the group it lands in.
/// A move `by_key` leaves rows the tree keeps off the top level in the group that holds them, also where a filter lists
/// them without it.
pub(super) fn accepts_drop<T: LayerTree>(
    tree: &T,
    mv: &ReorderMove<LayerRowKey<T::Id>>,
    order: &[LayerRowKey<T::Id>],
    gap: usize,
    (relaxed, by_key): (bool, bool),
    mods: Mods,
) -> bool {
    match accepted_layer_drop(tree, mv, order, gap, (relaxed, by_key)) {
        Some((LayerDrop::Layers(layers), to)) => {
            let parent = match layers.position {
                LayerPosition::Into => Some(layers.target),
                LayerPosition::Before | LayerPosition::After => tree.parent(&layers.target),
            };
            // Check the resolved parent even when a flattened view matches neighbors alone: a drop beside a top-level
            // layer must still obey the tree's top-level restrictions, as must a gap below its effects.
            let leaves_group = || mv.keys.iter().any(|row| tree.parent(row.layer()) != parent);
            if (parent.is_none() || (by_key && leaves_group())) && !tree.top_level_takes(&mv.keys) || parent.is_some() && only_on_top(tree, &mv.keys)
            {
                return false;
            }
            let mut resolved = mv.clone().in_group(parent.map(LayerRowKey::Layer));
            resolved.to = to;
            tree.accepts_drop(&resolved, mods)
        }
        // Smart Filters go only onto the layers the tree takes them on (by default a smart object); effects onto any. The
        // tree rules on every transfer too, as the rows of the layer they go to.
        Some((LayerDrop::Transfer(transfer), _)) => {
            let fits = transfer.rows.iter().all(|row| !matches!(row, LayerRowKey::Filters(..))) || tree.accepts_filter_drop(&transfer);
            fits && tree.accepts_drop(&mv.clone().in_group(Some(LayerRowKey::Layer(transfer.to.clone()))), mods)
        }
        Some((LayerDrop::SubRows(_), _)) => true,
        Some((LayerDrop::Mask(_), _)) | None => false,
    }
}

/// What a drag of the panel's own part (a mask thumbnail, the `fx` badge) means over the row `at`: the drop it makes
/// there, `None` unless the row is another layer's and the drag started in `list`.
fn part_drop<K: Clone + PartialEq>(list: egui::Id, drag: &LayersDrag<K>, at: &DropAt<LayerRowKey<K>>, copy: bool) -> Option<LayerDrop<K>> {
    let DropAt::Onto(LayerRowKey::Layer(to)) = at else { return None };
    if drag.list != list {
        return None;
    }
    match drag.keys.as_slice() {
        [LayerRowKey::Mask(from, part)] if from != to => Some(LayerDrop::Mask(MaskMove::new(from.clone(), *part, to.clone(), copy))),
        [effects @ LayerRowKey::Effects(from, None)] if from != to => {
            Some(LayerDrop::Transfer(RowTransfer { rows: vec![effects.clone()], to: to.clone(), copy }))
        }
        _ => None,
    }
}

/// Whether the row under the pointer takes a drag of the rows' list `list` that is not a row drag: a mask thumbnail
/// where the tree takes the mask, the `fx` badge on any other layer.
pub(super) fn accepts_part_drop<T: LayerTree>(tree: &T, list: egui::Id, drag: &LayersDrag<T::Id>, at: &DropAt<LayerRowKey<T::Id>>) -> bool {
    match part_drop(list, drag, at, false) {
        Some(LayerDrop::Mask(mv)) => tree.accepts_mask_drop(&mv.layer, mv.part, &mv.to),
        Some(_) => true,
        None => false,
    }
}

/// The drop a mask thumbnail or the `fx` badge makes on the row it was released over, one `Set` named `label`.
pub(super) fn part_drop_event<K: Clone + PartialEq>(
    list: egui::Id,
    drag: &LayersDrag<K>,
    at: &DropAt<LayerRowKey<K>>,
    op: DropOperation,
    label: Arc<str>,
) -> Option<LayersEvent<K>> {
    let drop = part_drop(list, drag, at, op == DropOperation::Copy)?;
    Some(LayersEvent::Drop(EditEvent::set(Mixed::Mixed, drop, label, None)))
}

/// The mask thumbnail a drag started in the rows' list `list` carries, if it carries one.
pub(super) fn own_mask<K>(list: egui::Id, drag: &LayersDrag<K>) -> Option<(&K, LayerPart)> {
    match drag.keys.as_slice() {
        [LayerRowKey::Mask(layer, part)] if drag.list == list => Some((layer, *part)),
        _ => None,
    }
}

/// What the end of a drag `released` in the previous frame means for the rows' list `list`, whose `rows` showed at
/// their rects in the drag's last pass: a mask thumbnail of `list` that no target took, released over one of them, is a
/// `MaskReleased`.
pub(super) fn mask_release_event<K: Clone>(
    list: egui::Id,
    released: Option<DragEnd<LayersDrag<K>>>,
    rows: &[(K, egui::Rect)],
) -> Option<LayersEvent<K>> {
    let end = released?;
    if end.op.is_some() {
        return None;
    }
    let (layer, part) = own_mask(list, &end.payload)?;
    let (over, _) = rows.iter().find(|(_, rect)| rect.contains(end.at))?;
    Some(LayersEvent::mask_released(layer.clone(), part, over.clone()))
}

/// The cursor of the line between the rows `above` and `below` while Alt is held, where a click there clips the upper
/// layer to the lower or releases it: both are layers of one parent, next to each other in its stack, so the line is
/// not inside an open group, under a group's last layer or across layers a filter hides. `None` elsewhere.
pub(super) fn clip_cursor<T: LayerTree>(tree: &T, above: &LayerRowKey<T::Id>, below: &LayerRowKey<T::Id>) -> Option<Cursor> {
    let (LayerRowKey::Layer(upper), LayerRowKey::Layer(lower)) = (above, below) else { return None };
    let parent = tree.parent(upper);
    if tree.parent(lower) != parent {
        return None;
    }
    let siblings = tree.children(parent.as_ref());
    let at = siblings.iter().position(|id| id == upper)?;
    if siblings.get(at + 1) != Some(lower) {
        return None;
    }
    let icon = if tree.info(upper).clipped { "clip_release" } else { "clip_below" };
    Some(Cursor::Painted(PaintedCursor::tool(IconId::new(icon), egui::Vec2::from(CLIP_HOTSPOT), None)))
}

/// The tip of the clip cursors' arrow in their 24-unit icon box.
const CLIP_HOTSPOT: [f32; 2] = [15.0, 16.0];

/// The drop a move of the list means ([`accepted_layer_drop`]).
pub(super) type DropOf<'a, K> = dyn Fn(&ReorderMove<LayerRowKey<K>>) -> Option<LayerDrop<K>> + 'a;

/// The reorder event of the list as the panel reports it: one `Set` per drop.
pub(super) fn drop_event<K>(edit: EditEvent<ReorderMove<LayerRowKey<K>>>, drop_of: &DropOf<'_, K>) -> Option<LayersEvent<K>> {
    match edit {
        EditEvent::Set { after, label, .. } => {
            let drop = drop_of(&after)?;
            Some(LayersEvent::Drop(EditEvent::set(Mixed::Mixed, drop, label, None)))
        }
        _ => None,
    }
}

/// Whether the rows shown for `id` end in its own effects or Smart Filter rows: some show, and no layer it holds
/// shows below them.
fn ends_in_sub_rows<T: LayerTree>(tree: &T, id: &T::Id) -> bool {
    let shows = |group| tree.sub_rows_open(id, group) && tree.sub_rows(id, group).is_some_and(|rows| rows.header.is_some() || !rows.items.is_empty());
    let holds_shown_layers = !tree.children(Some(id)).is_empty() && tree.is_open(id);
    !holds_shown_layers && [SubRowGroup::SmartFilters, SubRowGroup::Effects, SubRowGroup::MaskEffects].into_iter().any(shows)
}

/// The drop a stacking command makes of the selected layers, `None` when they cannot move that way,
/// the tree refuses the place or they do not share a parent. `label` names the undo step.
pub(super) fn stacking_event<T: LayerTree>(tree: &T, command: LayersPanelCommands, label: Arc<str>) -> Option<LayersEvent<T::Id>> {
    let selected = tree.selection().layers;
    let first = selected.first()?;
    let parent = tree.parent(first);
    if selected.iter().any(|id| tree.parent(id) != parent) {
        return None;
    }
    let siblings = tree.children(parent.as_ref());
    let places: Vec<usize> = siblings.iter().enumerate().filter(|(_, id)| selected.contains(id)).map(|(at, _)| at).collect();
    let (lowest, highest) = (*places.first()?, *places.last()?);
    let block = places.len();
    let (at, position) = match command {
        LayersPanelCommands::MoveUp if lowest > 0 => (lowest - 1, LayerPosition::Before),
        LayersPanelCommands::MoveDown if highest + 1 < siblings.len() => (highest + 1, LayerPosition::After),
        LayersPanelCommands::MoveToTop if !(lowest == 0 && highest + 1 == block) => (0, LayerPosition::Before),
        LayersPanelCommands::MoveToBottom if !(highest + 1 == siblings.len() && lowest + block == siblings.len()) => {
            (siblings.len() - 1, LayerPosition::After)
        }
        _ => return None,
    };
    let layers: Vec<T::Id> = places.iter().map(|&at| siblings[at].clone()).collect();
    if layers.contains(&siblings[at]) {
        return None;
    }
    // The one encoding of a place that a drag reports too ([`LayerMove`]).
    let above = if position == LayerPosition::Before { at.checked_sub(1) } else { Some(at) };
    let below = siblings.get(above.map_or(0, |above| above + 1));
    let (target, position) = match (above.map(|above| &siblings[above]), below, parent) {
        (None, _, Some(group)) => (group, LayerPosition::Into),
        (Some(owner), _, _) if ends_in_sub_rows(tree, owner) => (owner.clone(), LayerPosition::After),
        (_, Some(next), _) => (next.clone(), LayerPosition::Before),
        _ => (siblings[at].clone(), position),
    };
    let movement = LayerMove::new(layers, target, position, false);
    tree.accepts_layer_move(&movement).then(|| LayersEvent::Drop(EditEvent::set(Mixed::Mixed, LayerDrop::Layers(movement), label, None)))
}
