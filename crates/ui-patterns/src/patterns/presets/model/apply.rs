//! `PresetLibrary::apply`: the browser's Rename, Delete, MoveTo and Reorder events carried out on the library.

use super::library::{GroupPath, PresetChange, PresetError, PresetGroup, PresetId, PresetItem, PresetKey, PresetLibrary};
use super::{PresetRow, children_end};
use crate::contract::ReorderMove;
use crate::patterns::presets::PresetEvent;
use craft_behavior::EditEvent;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// Where moved rows land relative to the row they are placed against.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Before,
    After,
}

/// Rows of `group`'s deepest chain, counting `group` itself.
fn height<T>(group: &PresetGroup<T>) -> usize {
    looked_up(1);
    1 + group.groups.iter().map(height).max().unwrap_or(0)
}

type Key = PresetKey<PresetId>;

#[cfg(feature = "testing")]
thread_local! {
    /// Row visits and key comparisons made by this thread's reorders and shared lookups (`take_reorder_lookups`).
    static LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `n` row visits or key comparisons.
#[cfg(feature = "testing")]
pub(super) fn looked_up(n: usize) {
    LOOKUPS.with(|count| count.set(count.get() + n));
}

/// Counts `n` row visits or key comparisons: nothing to count without the `testing` feature.
#[cfg(not(feature = "testing"))]
pub(super) fn looked_up(_: usize) {}

/// Returns and resets this thread's count of row visits and key comparisons in reorders and shared lookups.
/// Counts instrumented row scans, equality checks in the sets of moved keys, and preset and folder visits while
/// finding, checking and removing moved rows, adjusting the destination slot, resolving groups, and ancestor trie steps.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn take_reorder_lookups() -> usize {
    LOOKUPS.with(|count| count.replace(0))
}

/// A key whose equality checks are counted (`take_reorder_lookups`).
struct Compared<K>(K);

impl<K: PartialEq> PartialEq for Compared<K> {
    fn eq(&self, other: &Self) -> bool {
        looked_up(1);
        self.0 == other.0
    }
}

impl<K: Eq> Eq for Compared<K> {}

impl<K: Hash> Hash for Compared<K> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

/// The rows of `keys` and the rows inside them, marked in a list as long as `rows`. Keys no row has are skipped.
fn gone_rows(rows: &[PresetRow<Key>], keys: &[Key]) -> Vec<bool> {
    let mut unresolved: HashSet<Compared<&Key>> = keys.iter().map(Compared).collect();
    let mut gone = vec![false; rows.len()];
    for (at, row) in rows.iter().enumerate() {
        if unresolved.is_empty() {
            break;
        }
        looked_up(1);
        // A key leaves the set at its first row, so a later row with the same key is not marked for it. A row already
        // marked has its children marked with it.
        if unresolved.remove(&Compared(&row.key)) && !gone[at] {
            let end = children_end(rows, at);
            looked_up(end - at);
            gone[at..end].fill(true);
        }
    }
    gone
}

/// Whether `path` is a group directly inside `parent`.
fn child_of(path: &GroupPath, parent: &GroupPath) -> bool {
    path.names().split_last().is_some_and(|(_, held_by)| held_by == parent.names())
}

/// A source folder, with its positions and whether its names resolve to those positions.
struct Home {
    path: GroupPath,
    indices: Vec<usize>,
    first_path: bool,
}

/// Source folders shared by the presets whose first home they are.
struct Homes {
    folders: Vec<Home>,
    presets: HashMap<PresetId, usize>,
}

impl Homes {
    fn get(&self, id: &PresetId) -> Option<&Home> {
        self.presets.get(id).and_then(|&at| self.folders.get(at))
    }
}

/// The first home of each preset of `ids`, in the order `PresetLibrary::group_of` searches.
fn homes<T>(
    group: &PresetGroup<T>,
    path: &mut Vec<String>,
    indices: &mut Vec<usize>,
    first_path: bool,
    ids: &HashSet<Compared<PresetId>>,
    out: &mut Homes,
) {
    if out.presets.len() == ids.len() {
        return;
    }
    let mut home = None;
    for item in &group.items {
        looked_up(1);
        if ids.contains(&Compared(item.id)) {
            if let Entry::Vacant(entry) = out.presets.entry(item.id) {
                let at = *home.get_or_insert_with(|| {
                    let at = out.folders.len();
                    out.folders.push(Home { path: GroupPath::new(path.iter().cloned()), indices: indices.clone(), first_path });
                    at
                });
                entry.insert(at);
            }
            if out.presets.len() == ids.len() {
                return;
            }
        }
    }
    let mut names = HashSet::new();
    for (at, child) in group.groups.iter().enumerate() {
        looked_up(1);
        let first = names.insert(Compared(child.name.as_str()));
        path.push(child.name.clone());
        indices.push(at);
        homes(child, path, indices, first_path && first, ids, out);
        indices.pop();
        path.pop();
        if out.presets.len() == ids.len() {
            return;
        }
    }
}

/// A needed folder and its positions through the first matching siblings.
struct NamedGroup<'a, T> {
    indices: Vec<usize>,
    group: &'a PresetGroup<T>,
}

/// Requested folder names, sharing common prefixes through numbered nodes.
struct NamePaths<'p> {
    nodes: Vec<HashMap<Compared<&'p str>, usize>>,
    selected: Vec<bool>,
}

impl<'p> NamePaths<'p> {
    fn new() -> Self {
        Self { nodes: vec![HashMap::new()], selected: vec![false] }
    }

    fn insert(&mut self, names: &'p [String]) {
        let mut node = 0;
        for name in names {
            let next = self.nodes.len();
            let child = *self.nodes[node].entry(Compared(name.as_str())).or_insert(next);
            if child == next {
                self.nodes.push(HashMap::new());
                self.selected.push(false);
            }
            node = child;
        }
    }

    fn get(&self, names: &[String]) -> Option<usize> {
        names.iter().try_fold(0, |node, name| self.nodes[node].get(&Compared(name.as_str())).copied())
    }

    /// Walks exact names once, checking selected ancestors and optionally the path itself.
    fn has_selected_ancestor(&self, names: &[String], include_self: bool) -> bool {
        let end = names.len().saturating_sub(usize::from(!include_self));
        let mut node = 0;
        for name in &names[..end] {
            looked_up(1);
            let Some(&child) = self.nodes[node].get(&Compared(name.as_str())) else {
                return false;
            };
            node = child;
            if self.selected[node] {
                return true;
            }
        }
        false
    }
}

/// Resolves requested nodes once, skipping unrelated subtrees and later siblings with the same name.
fn needed_groups<'a, T>(
    group: &'a PresetGroup<T>,
    node: usize,
    indices: &mut Vec<usize>,
    needed: &NamePaths<'_>,
    out: &mut HashMap<usize, NamedGroup<'a, T>>,
) {
    looked_up(1);
    out.insert(node, NamedGroup { indices: indices.clone(), group });
    let mut remaining = needed.nodes[node].len();
    for (at, child) in group.groups.iter().enumerate() {
        if remaining == 0 {
            break;
        }
        looked_up(1);
        if let Some(&next) = needed.nodes[node].get(&Compared(child.name.as_str()))
            && !out.contains_key(&next)
        {
            remaining -= 1;
            indices.push(at);
            needed_groups(child, next, indices, needed, out);
            indices.pop();
        }
    }
}

/// Resolves names through the first matching siblings, counting each folder comparison.
fn named_indices<T>(mut group: &PresetGroup<T>, path: &GroupPath) -> Result<Vec<usize>, PresetError> {
    let mut indices = Vec::with_capacity(path.depth());
    for name in path.names() {
        let at = group
            .groups
            .iter()
            .position(|child| {
                looked_up(1);
                child.name == *name
            })
            .ok_or(PresetError::NoGroup)?;
        indices.push(at);
        group = group.groups.get(at).ok_or(PresetError::NoGroup)?;
    }
    Ok(indices)
}

/// Follows folder positions without searching siblings.
fn indexed_group<'a, T>(group: &'a PresetGroup<T>, indices: &[usize]) -> Option<&'a PresetGroup<T>> {
    indices.iter().try_fold(group, |group, &at| {
        looked_up(1);
        group.groups.get(at)
    })
}

/// Follows folder positions to change a group without searching siblings.
fn indexed_group_mut<'a, T>(group: &'a mut PresetGroup<T>, indices: &[usize]) -> Option<&'a mut PresetGroup<T>> {
    indices.iter().try_fold(group, |group, &at| {
        looked_up(1);
        group.groups.get_mut(at)
    })
}

impl<T> PresetLibrary<T> {
    /// Carries out one browser event and returns what changed (empty when nothing did):
    ///
    /// - `Rename` of a preset or group ([`rename`](Self::rename), [`rename_group`](Self::rename_group));
    ///   a refused name changes nothing.
    /// - `Delete` of a preset or group.
    /// - `MoveTo { key, group }` with a preset key and a group key.
    /// - `Reorder` when it is a `Commit` or a `Set` ([`reorder`](Self::reorder)); a copy is ignored, and so are
    ///   `Begin`, `Update` and `Cancel`.
    /// - Every other event returns nothing.
    ///
    /// The browser's reorder rule already refused what the library refuses; the library checks again and ignores
    /// a refused move.
    pub fn apply(&mut self, event: &PresetEvent<Key>) -> Vec<PresetChange> {
        let change = match event {
            PresetEvent::Rename { key: PresetKey::Item(id), text } => self.rename(*id, text),
            PresetEvent::Rename { key: PresetKey::Group(path), text } => self.rename_group(path, text),
            PresetEvent::Delete(PresetKey::Item(id)) => self.delete(*id),
            PresetEvent::Delete(PresetKey::Group(path)) => self.delete_group(path),
            PresetEvent::MoveTo { key: PresetKey::Item(id), group: PresetKey::Group(path) } => self.move_to(*id, path),
            PresetEvent::Reorder(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => {
                return self.reorder_move(after).unwrap_or_default();
            }
            _ => return Vec::new(),
        };
        change.into_iter().collect()
    }

    /// [`apply`](Self::apply) for each event in order, the changes concatenated.
    pub fn apply_all(&mut self, events: &[PresetEvent<Key>]) -> Vec<PresetChange> {
        events.iter().flat_map(|event| self.apply(event)).collect()
    }

    /// [`reorder`](Self::reorder) for the move a browser reports.
    pub fn reorder_move(&mut self, mv: &ReorderMove<Key>) -> Result<Vec<PresetChange>, PresetError> {
        if mv.copy {
            return Ok(Vec::new());
        }
        match &mv.parent {
            Some(PresetKey::Group(parent)) => self.reorder_into(&mv.keys, parent, mv.to),
            _ => self.reorder(&mv.keys, mv.to),
        }
    }

    /// [`reorder`](Self::reorder) for a move into the group `parent`: the moved rows go before the row at `to` when
    /// that row is a child of `parent`, else after the last child of `parent`.
    pub fn reorder_into(&mut self, keys: &[Key], parent: &GroupPath, to: usize) -> Result<Vec<PresetChange>, PresetError> {
        self.group(parent).ok_or(PresetError::NoGroup)?;
        let rows = self.rows();
        let gone = gone_rows(&rows, keys);
        let rest: Vec<&PresetRow<Key>> = rows.iter().zip(&gone).filter(|(_, gone)| !**gone).map(|(row, _)| row).collect();
        let child_of_parent = |key: &Key| match key {
            PresetKey::Item(id) => self.group_of(*id).as_ref() == Some(parent),
            PresetKey::Group(path) => path.parent().as_ref() == Some(parent),
        };
        match rest.get(to).filter(|row| child_of_parent(&row.key)) {
            Some(row) => self.reorder_against(keys, &row.key.clone(), Place::Before),
            None => {
                let group = self.group(parent).ok_or(PresetError::NoGroup)?;
                let (items, groups) = (group.items.len(), group.groups.len());
                self.reorder_to(keys, parent.clone(), items, groups)
            }
        }
    }

    /// Moves `keys` so that they sit together at display position `to`, counted in the display order that remains once
    /// the moved rows (and the rows inside moved groups) are taken out; they keep their display order. They go before
    /// the row now at `to`, or after the last row when `to` is past the end. Presets next to a preset of another
    /// group change group (`Moved`), groups next to another group change parent (`GroupMoved`), and the order inside
    /// each group touched changes (`Reordered`). A group moved into itself or one of its folders, or deeper than
    /// the nesting, is refused ([`PresetError::TooDeep`]), and so is a group whose name a new sibling already has
    /// ([`PresetError::NameTaken`]); nothing changes then.
    pub fn reorder(&mut self, keys: &[Key], to: usize) -> Result<Vec<PresetChange>, PresetError> {
        let rows = self.rows();
        let gone = gone_rows(&rows, keys);
        let rest: Vec<&PresetRow<Key>> = rows.iter().zip(&gone).filter(|(_, gone)| !**gone).map(|(row, _)| row).collect();
        let (target, place) = match rest.get(to) {
            Some(row) => (row.key.clone(), Place::Before),
            None => (rest.last().ok_or(PresetError::NoGroup)?.key.clone(), Place::After),
        };
        self.reorder_against(keys, &target, place)
    }

    fn reorder_against(&mut self, items: &[Key], target: &Key, place: Place) -> Result<Vec<PresetChange>, PresetError> {
        // The destination group and the slots in it, as indices into its lists before any row is
        // taken out. Items sit before groups, so a preset next to a group goes to the end of the
        // items and a group next to a preset to the start of the groups.
        let (dest, item_slot, group_slot) = match target {
            PresetKey::Item(id) => {
                let dest = self.group_of(*id).ok_or(PresetError::NoPreset)?;
                let at = self.group(&dest).and_then(|g| g.items.iter().position(|i| i.id == *id)).ok_or(PresetError::NoPreset)?;
                match place {
                    Place::Before => (dest, at, 0),
                    Place::After => (dest, at + 1, 0),
                }
            }
            PresetKey::Group(path) => {
                self.group(path).filter(|_| path.depth() > 0).ok_or(PresetError::NoGroup)?;
                let parent = path.parent().ok_or(PresetError::NoGroup)?;
                let siblings = self.group(&parent).ok_or(PresetError::NoGroup)?;
                let at = siblings.groups.iter().position(|g| g.name == path.name()).ok_or(PresetError::NoGroup)?;
                let at = if place == Place::After { at + 1 } else { at };
                let items = siblings.items.len();
                (parent, items, at)
            }
        };

        self.reorder_to(items, dest, item_slot, group_slot)
    }

    /// Moves `items` into `dest`, their presets at `item_slot` of its items and their groups at `group_slot` of its
    /// groups, both counted before any row is taken out.
    fn reorder_to(&mut self, items: &[Key], dest: GroupPath, item_slot: usize, group_slot: usize) -> Result<Vec<PresetChange>, PresetError> {
        let nesting_limit = self.nesting + 1;

        // The rows moved: a row inside another moved group goes with that group.
        let mut group_paths: Vec<&GroupPath> = Vec::new();
        let mut named_paths: HashSet<Compared<&GroupPath>> = HashSet::new();
        let mut needed = NamePaths::new();
        for key in items {
            if let PresetKey::Group(path) = key {
                needed.insert(path.names());
            }
        }
        let mut groups_by_path = HashMap::new();
        if needed.nodes.len() > 1 {
            needed_groups(&self.root, 0, &mut Vec::new(), &needed, &mut groups_by_path);
        }
        for key in items {
            if let PresetKey::Group(path) = key {
                looked_up(1);
                let node = needed.get(path.names()).ok_or(PresetError::NoGroup)?;
                groups_by_path.get(&node).filter(|_| path.depth() > 0).ok_or(PresetError::NoGroup)?;
                if named_paths.insert(Compared(path)) {
                    group_paths.push(path);
                    needed.selected[node] = true;
                }
            }
        }
        // A path is inside a moved group when one of its shorter prefixes is a moved group's path.
        let top_paths: Vec<&GroupPath> = group_paths.iter().copied().filter(|g| !needed.has_selected_ancestor(g.names(), false)).collect();
        let wanted: HashSet<Compared<PresetId>> = items
            .iter()
            .filter_map(|key| match key {
                PresetKey::Item(id) => Some(Compared(*id)),
                PresetKey::Group(_) => None,
            })
            .collect();
        let mut homes_of = Homes { folders: Vec::new(), presets: HashMap::with_capacity(wanted.len()) };
        homes(&self.root, &mut Vec::new(), &mut Vec::new(), true, &wanted, &mut homes_of);
        let mut preset_ids: Vec<PresetId> = Vec::new();
        let mut taken_ids: HashSet<Compared<PresetId>> = HashSet::new();
        for key in items {
            if let PresetKey::Item(id) = key {
                let from = &homes_of.get(id).ok_or(PresetError::NoPreset)?.path;
                // A preset goes with its group when the group or one of the groups holding it is moved.
                let goes_with_group = needed.has_selected_ancestor(from.names(), true);
                if !goes_with_group && taken_ids.insert(Compared(*id)) {
                    preset_ids.push(*id);
                }
            }
        }

        // Refuse before changing anything.
        let dest_indices = named_indices(&self.root, &dest)?;
        let dest_group = indexed_group(&self.root, &dest_indices).ok_or(PresetError::NoGroup)?;
        let moving_out: HashSet<&str> = top_paths.iter().filter(|p| child_of(p, &dest)).map(|p| p.name()).collect();
        let staying: HashSet<String> = if top_paths.is_empty() {
            HashSet::new()
        } else {
            looked_up(dest_group.groups.len());
            dest_group.groups.iter().filter(|g| !moving_out.contains(g.name.as_str())).map(|g| g.name.to_lowercase()).collect()
        };
        let mut new_names: HashSet<String> = HashSet::new();
        for path in &top_paths {
            if dest.names().starts_with(path.names()) {
                return Err(PresetError::TooDeep);
            }
            looked_up(1);
            let source = needed.get(path.names()).and_then(|node| groups_by_path.get(&node)).ok_or(PresetError::NoGroup)?;
            let height = height(source.group);
            let new_deepest = dest.depth() + height;
            let old_deepest = path.depth() + height - 1;
            if new_deepest > nesting_limit && new_deepest > old_deepest {
                return Err(PresetError::TooDeep);
            }
            // Names match ignoring case, as `same_name` compares them.
            let name = path.name().to_lowercase();
            let clash = staying.contains(&name);
            let doubled = !new_names.insert(name);
            if clash || doubled {
                return Err(PresetError::NameTaken);
            }
        }

        let order = |group: &PresetGroup<T>| {
            looked_up(group.groups.len());
            (group.items.iter().map(|i| i.id).collect::<Vec<_>>(), group.groups.iter().map(|g| g.name.clone()).collect::<Vec<_>>())
        };
        let before = order(dest_group);
        let item_slot = item_slot
            - dest_group
                .items
                .iter()
                .take(item_slot)
                .filter(|i| {
                    looked_up(1);
                    taken_ids.contains(&Compared(i.id))
                })
                .count();
        looked_up(group_slot.min(dest_group.groups.len()));
        let group_slot = group_slot - dest_group.groups.iter().take(group_slot).filter(|g| moving_out.contains(g.name.as_str())).count();

        // Take the moved presets out of each group that holds one, in one pass over its presets: the first preset with
        // each id, as `group_of` finds it.
        let mut leaving_items: HashMap<&GroupPath, HashSet<Compared<PresetId>>> = HashMap::new();
        for id in &preset_ids {
            let from = &homes_of.get(id).ok_or(PresetError::NoPreset)?.path;
            leaving_items.entry(from).or_default().insert(Compared(*id));
        }
        // A path names the first of two sibling folders with one name, so a preset of the second one is not found
        // there: refuse before any preset is taken out. Check errors in key order, scanning each source once and
        // recording the end of the range that holds its first matches.
        let mut source_ends = HashMap::new();
        let mut found = HashSet::new();
        for id in &preset_ids {
            let home = homes_of.get(id).ok_or(PresetError::NoPreset)?;
            let from = &home.path;
            if let Entry::Vacant(entry) = source_ends.entry(from) {
                // Later duplicate siblings still resolve by name through the first sibling, including nested paths.
                let indices = if home.first_path { home.indices.clone() } else { named_indices(&self.root, from)? };
                let source = indexed_group(&self.root, &indices).ok_or(PresetError::NoGroup)?;
                let ids = leaving_items.get(from).ok_or(PresetError::NoPreset)?;
                let mut remaining = ids.len();
                let mut end = 0;
                for item in &source.items {
                    looked_up(1);
                    end += 1;
                    if ids.contains(&Compared(item.id)) && found.insert(Compared(item.id)) {
                        remaining -= 1;
                        if remaining == 0 {
                            break;
                        }
                    }
                }
                entry.insert((end, indices));
            }
            if !found.contains(&Compared(*id)) {
                return Err(PresetError::NoPreset);
            }
        }
        // Record parent positions before any folders are removed.
        let mut leaving_groups: HashMap<&[String], (Vec<usize>, HashSet<&str>)> = HashMap::new();
        for path in &top_paths {
            let (_, parent) = path.names().split_last().ok_or(PresetError::NoGroup)?;
            let source = needed.get(parent).and_then(|node| groups_by_path.get(&node)).ok_or(PresetError::NoGroup)?;
            leaving_groups.entry(parent).or_insert_with(|| (source.indices.clone(), HashSet::new())).1.insert(path.name());
        }
        let mut taken: HashMap<PresetId, PresetItem<T>> = HashMap::with_capacity(preset_ids.len());
        // Removing presets leaves folder positions intact until all preset sources have been processed.
        for (from, mut ids) in leaving_items {
            let (end, indices) = source_ends.get(from).ok_or(PresetError::NoPreset)?;
            let source = indexed_group_mut(&mut self.root, indices).ok_or(PresetError::NoGroup)?;
            taken.extend(
                source
                    .items
                    .extract_if(..*end, |i| {
                        looked_up(1);
                        ids.remove(&Compared(i.id))
                    })
                    .map(|i| (i.id, i)),
            );
        }
        let mut changes = Vec::new();
        let mut taken_items = Vec::with_capacity(preset_ids.len());
        for id in &preset_ids {
            taken_items.push(taken.remove(id).ok_or(PresetError::NoPreset)?);
            if homes_of.get(id).is_some_and(|home| home.path != dest) {
                changes.push(PresetChange::Moved { id: *id, to: dest.clone() });
            }
        }

        // Take the moved groups out of each group that holds one, in one pass over its folders: the first folder with each
        // name, as `group` finds it.
        let mut taken: HashMap<GroupPath, PresetGroup<T>> = HashMap::with_capacity(top_paths.len());
        // Deeper and later parents go first, so removing folders cannot shift a parent still to be visited.
        let mut leaving_groups: Vec<_> = leaving_groups.into_iter().collect();
        leaving_groups.sort_unstable_by(|(_, (left, _)), (_, (right, _))| right.cmp(left));
        for (parent, (indices, mut names)) in leaving_groups {
            let count = names.len();
            let parent = GroupPath::new(parent.iter().cloned());
            let source = indexed_group_mut(&mut self.root, &indices).ok_or(PresetError::NoGroup)?;
            taken.extend(
                source
                    .groups
                    .extract_if(.., |g| {
                        looked_up(1);
                        names.remove(g.name.as_str())
                    })
                    .take(count)
                    .map(|g| (parent.child(g.name.clone()), g)),
            );
        }
        let mut taken_groups = Vec::with_capacity(top_paths.len());
        for path in &top_paths {
            taken_groups.push(taken.remove(*path).ok_or(PresetError::NoGroup)?);
            if !child_of(path, &dest) {
                changes.push(PresetChange::GroupMoved { from: (*path).clone(), to: dest.child(path.name()) });
            }
        }
        let indices = named_indices(&self.root, &dest)?;
        let target = indexed_group_mut(&mut self.root, &indices).ok_or(PresetError::NoGroup)?;
        let at = item_slot.min(target.items.len());
        target.items.splice(at..at, taken_items);
        let at = group_slot.min(target.groups.len());
        target.groups.splice(at..at, taken_groups);
        if order(target) != before {
            changes.push(PresetChange::Reordered(dest));
        }
        Ok(changes)
    }
}
