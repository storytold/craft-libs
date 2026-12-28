//! Moves the size of a set from its items to the node that holds them, where AccessKit wants it.

use accesskit::{NodeId, Role, TreeUpdate};
use std::collections::{HashMap, HashSet};

/// Moves the size each of `items` was written with to the node that holds the item: AccessKit has
/// `Node::set_size_of_set` for the container, and its Windows and AT-SPI adapters look for the size on the ancestors of
/// an item only (`accesskit_consumer`'s `size_of_set_from_container`). The holder is the nearest ancestor that is not a
/// generic container, since those adapters pass over one. It is known once the tree is finished, so this runs on the
/// finished update.
///
/// A node holds one size. Where the items of one holder state different sizes, or one of them states none, the holder
/// gets no size and the items keep theirs, which the web page still reads. The adapters look past such a holder, so
/// nothing above it has a size either ([`without_size`]).
pub(super) fn size_holders(update: &mut TreeUpdate, items: &HashSet<NodeId>) {
    let stated: HashMap<NodeId, Option<usize>> =
        update.nodes.iter().filter(|(id, _)| items.contains(id)).map(|(id, node)| (*id, node.size_of_set())).collect();
    if stated.values().all(Option::is_none) {
        return;
    }
    let mut parents: HashMap<NodeId, NodeId> = HashMap::new();
    let mut generic: HashSet<NodeId> = HashSet::new();
    for (id, node) in &update.nodes {
        parents.extend(node.children().iter().map(|child| (*child, *id)));
        if node.role() == Role::GenericContainer {
            generic.insert(*id);
        }
    }
    let holder_of = |item: &NodeId| std::iter::successors(parents.get(item), |at| parents.get(at)).find(|at| !generic.contains(at)).copied();
    let holders: HashMap<NodeId, NodeId> = stated.keys().filter_map(|item| Some((*item, holder_of(item)?))).collect();
    // The size the items of each holder agree on.
    let mut agreed: HashMap<NodeId, Option<usize>> = HashMap::new();
    for (item, holder) in &holders {
        let size = stated.get(item).copied().flatten();
        agreed
            .entry(*holder)
            .and_modify(|held| {
                if *held != size {
                    *held = None;
                }
            })
            .or_insert(size);
    }
    let bare = without_size(&agreed, &holders, &parents);
    for (id, node) in &mut update.nodes {
        let keeps = !bare.contains(id) && holders.get(id).is_none_or(|holder| bare.contains(holder));
        // An item can hold a set of its own, so its size goes before it gets the one of what it holds.
        if stated.contains_key(id) && !keeps {
            node.clear_size_of_set();
        }
        if let Some(size) = agreed.get(id).copied().flatten().filter(|_| !bare.contains(id)) {
            node.set_size_of_set(size);
        }
    }
}

/// The nodes that must have no size: each holder whose items agree on none, and every ancestor of one, whose size an
/// adapter would give to those items. The items of a holder that loses its size this way keep theirs, and one of them
/// that holds a set too has no room for both, so it joins them.
fn without_size(agreed: &HashMap<NodeId, Option<usize>>, holders: &HashMap<NodeId, NodeId>, parents: &HashMap<NodeId, NodeId>) -> HashSet<NodeId> {
    let mut bare = HashSet::new();
    let mut pending: Vec<NodeId> = agreed.iter().filter(|(_, size)| size.is_none()).map(|(holder, _)| *holder).collect();
    while let Some(holder) = pending.pop() {
        for at in std::iter::successors(Some(holder), |at| parents.get(at).copied()) {
            if !bare.insert(at) {
                break;
            }
            if agreed.contains_key(&at) {
                pending.extend(holders.iter().filter(|(item, of)| **of == at && agreed.contains_key(item)).map(|(item, _)| *item));
            }
        }
    }
    bare
}
