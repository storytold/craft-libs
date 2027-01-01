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
///
/// A holder that has a size already got it from a host, which keeps it. Its items keep theirs where they state another
/// one.
///
/// Returns the size of its own set for each item whose holder does not have it. The size of any other node is the one of
/// what it holds.
pub(super) fn size_holders(update: &mut TreeUpdate, items: &HashSet<NodeId>) -> HashMap<NodeId, usize> {
    let stated: HashMap<NodeId, Option<usize>> =
        update.nodes.iter().filter(|(id, _)| items.contains(id)).map(|(id, node)| (*id, node.size_of_set())).collect();
    if stated.values().all(Option::is_none) {
        return HashMap::new();
    }
    let mut parents: HashMap<NodeId, NodeId> = HashMap::new();
    let mut generic: HashSet<NodeId> = HashSet::new();
    let mut hosted: HashMap<NodeId, usize> = HashMap::new();
    for (id, node) in &update.nodes {
        parents.extend(node.children().iter().map(|child| (*child, *id)));
        // The adapters pass over a generic container, also over one with a size.
        if node.role() == Role::GenericContainer {
            generic.insert(*id);
        } else if let Some(size) = node.size_of_set().filter(|_| !items.contains(id)) {
            hosted.insert(*id, size);
        }
    }
    let holder_of = |item: &NodeId| std::iter::successors(parents.get(item), |at| parents.get(at)).find(|at| !generic.contains(at)).copied();
    let holders: HashMap<NodeId, NodeId> = stated.keys().filter_map(|item| Some((*item, holder_of(item)?))).collect();
    let agreed = agreed_sizes(&stated, &holders);
    let bare = without_size(&agreed, &holders, &parents, &hosted);
    // The size a node gets from the items it holds.
    let given = |id: &NodeId| agreed.get(id).copied().flatten().filter(|_| !bare.contains(id) && !hosted.contains_key(id));
    let speaks_for_its_items = |holder: &NodeId| match hosted.get(holder) {
        Some(size) => agreed.get(holder) == Some(&Some(*size)),
        None => !bare.contains(holder),
    };
    let mut own = HashMap::new();
    for (id, node) in &mut update.nodes {
        let Some(size) = stated.get(id) else {
            if let Some(size) = given(id) {
                node.set_size_of_set(size);
            }
            continue;
        };
        let holder = holders.get(id);
        let spoken_for = holder.is_some_and(speaks_for_its_items);
        // An item without room for its size states none, unless its list says a size that is not its set's.
        if let Some(size) = size.filter(|_| !spoken_for && (!bare.contains(id) || holder.is_some_and(|holder| hosted.contains_key(holder)))) {
            own.insert(*id, size);
        }
        if let Some(size) = given(id) {
            // An item can hold a set of its own: the size of that one takes the place of its own set's.
            node.set_size_of_set(size);
        } else if bare.contains(id) || spoken_for {
            node.clear_size_of_set();
        }
    }
    own
}

/// The size the items of each holder agree on, by the size each item stated.
fn agreed_sizes(stated: &HashMap<NodeId, Option<usize>>, holders: &HashMap<NodeId, NodeId>) -> HashMap<NodeId, Option<usize>> {
    let mut agreed: HashMap<NodeId, Option<usize>> = HashMap::new();
    for (item, holder) in holders {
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
    agreed
}

/// The nodes that must have no size: each holder whose items agree on none, and every ancestor of one, whose size an
/// adapter would give to those items. The items of a holder that loses its size this way keep theirs, and one of them
/// that holds a set too has no room for both, so it joins them. A holder in `hosted` keeps the size a host gave it, and
/// the adapters look no farther than that.
fn without_size(
    agreed: &HashMap<NodeId, Option<usize>>,
    holders: &HashMap<NodeId, NodeId>,
    parents: &HashMap<NodeId, NodeId>,
    hosted: &HashMap<NodeId, usize>,
) -> HashSet<NodeId> {
    // The items of each holder that hold a set too, read once per holder below.
    let mut nested: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for (item, holder) in holders.iter().filter(|(item, _)| agreed.contains_key(item)) {
        nested.entry(*holder).or_default().push(*item);
    }
    let mut bare = HashSet::new();
    let mut pending: Vec<NodeId> = agreed.iter().filter(|(_, size)| size.is_none()).map(|(holder, _)| *holder).collect();
    while let Some(holder) = pending.pop() {
        for at in std::iter::successors(Some(holder), |at| parents.get(at).copied()) {
            if hosted.contains_key(&at) || !bare.insert(at) {
                break;
            }
            pending.extend(nested.remove(&at).into_iter().flatten());
        }
    }
    bare
}
