//! The check that a pass's update is one tree, and its repair.
//!
//! A platform adapter panics on an update with a node no other node lists, a child without a node, or a child listed
//! twice, and on Windows that panic ends the process.

use accesskit::{NodeId, TreeUpdate};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// The faults [`join`] describes; it counts the rest.
const SAID: usize = 5;

/// Hashes a node id as itself: egui's ids are hash values already.
#[derive(Default)]
struct NodeIdHasher(u64);

impl Hasher for NodeIdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 << 8) ^ self.0.rotate_right(56) ^ u64::from(*byte);
        }
    }

    fn write_u64(&mut self, id: u64) {
        self.0 = id;
    }
}

type Places = HashMap<NodeId, usize, BuildHasherDefault<NodeIdHasher>>;

/// A walk down the children of an update's nodes, by the nodes' places in it.
struct Walk {
    places: Places,
    /// The nodes the walk has listed or started at.
    seen: Vec<bool>,
    count: usize,
    /// The children to take out, each as its parent's place and its own index there: it has no node, or an earlier
    /// node lists it.
    extra: Vec<(usize, usize)>,
    pending: Vec<usize>,
}

impl Walk {
    fn new(update: &TreeUpdate) -> Self {
        let places = update.nodes.iter().enumerate().map(|(place, (id, _))| (*id, place)).collect();
        Self { places, seen: vec![false; update.nodes.len()], count: 0, extra: Vec::new(), pending: Vec::new() }
    }

    /// Visits what hangs below the node at `start`, which no visited node lists.
    fn from(&mut self, update: &TreeUpdate, start: usize) {
        self.seen[start] = true;
        self.count += 1;
        self.pending.push(start);
        while let Some(parent) = self.pending.pop() {
            for (index, child) in update.nodes[parent].1.children().iter().enumerate() {
                match self.places.get(child) {
                    Some(&place) if !self.seen[place] => {
                        self.seen[place] = true;
                        self.count += 1;
                        self.pending.push(place);
                    }
                    _ => self.extra.push((parent, index)),
                }
            }
        }
    }
}

/// Makes `update` one tree under its root: a node that no other node lists goes under the root with what it holds, as
/// egui places a node without a parent, and a child that has no node or that another node lists already is taken out.
/// Of the nodes with one id, the last stays, as an adapter would read them.
/// Returns what was wrong, the first [`SAID`] faults and the number of others, or `None` for an update that was one
/// tree, which is not written. An update without tree info, or without its root's node, is not checked.
/// The report includes node labels only with the `testing` feature.
pub(super) fn join(update: &mut TreeUpdate) -> Option<String> {
    let root = update.tree.as_ref()?.root;
    let mut walk = Walk::new(update);
    walk.places.get(&root)?;
    let repeated = update.nodes.len() - walk.places.len();
    if repeated > 0 {
        let mut places = 0..;
        update.nodes.retain(|(id, _)| walk.places.get(id).copied() == places.next());
        walk = Walk::new(update);
    }
    let root = *walk.places.get(&root)?;
    walk.from(update, root);
    if repeated == 0 && walk.count == update.nodes.len() && walk.extra.is_empty() {
        return None;
    }
    // A node that lists each node the walk has not reached.
    let mut lister = vec![None; update.nodes.len()];
    for (place, (_, node)) in update.nodes.iter().enumerate() {
        if !walk.seen[place] {
            for child in node.children().iter().filter_map(|child| walk.places.get(child)) {
                lister[*child] = Some(place);
            }
        }
    }
    let mut orphans = Vec::new();
    for (place, lister) in lister.iter().enumerate() {
        if !walk.seen[place] && lister.is_none() {
            orphans.push(place);
            walk.from(update, place);
        }
    }
    // What is left hangs below rings of nodes that only list one another: one node of each ring goes under the root.
    let unlisted = orphans.len();
    let mut climbed = vec![false; update.nodes.len()];
    for place in 0..update.nodes.len() {
        if walk.seen[place] {
            continue;
        }
        let mut at = place;
        while !std::mem::replace(&mut climbed[at], true) {
            at = lister[at].unwrap_or(at);
        }
        orphans.push(at);
        walk.from(update, at);
    }
    let said = |place: usize| {
        let (id, node) = &update.nodes[place];
        let label = node.label().filter(|_| cfg!(feature = "testing")).map(|label| format!(" {label:?}")).unwrap_or_default();
        format!("{:?}{label} (#{})", node.role(), id.0)
    };
    let shared = (repeated > 0).then(|| format!("{repeated} of the nodes have the id of a later one"));
    let apart = orphans.iter().enumerate().map(|(index, &place)| {
        if index < unlisted { format!("no node lists {}", said(place)) } else { format!("only nodes below {} list it", said(place)) }
    });
    let extra = walk.extra.iter().map(|&(parent, index)| {
        let child = update.nodes[parent].1.children()[index];
        match walk.places.get(&child) {
            Some(&place) => format!("{} is listed again by {}", said(place), said(parent)),
            None => format!("{} lists #{}, which has no node", said(parent), child.0),
        }
    });
    let faults = usize::from(repeated > 0) + orphans.len() + walk.extra.len();
    let mut wrong = shared.into_iter().chain(apart).chain(extra).take(SAID).collect::<Vec<_>>().join("; ");
    if faults > SAID {
        wrong.push_str(&format!("; and {} more", faults - SAID));
    }
    // The walk visits a parent once, so its indices lie together, in rising order.
    for extra in walk.extra.chunk_by(|(one, _), (next, _)| one == next) {
        let mut taken = extra.iter().map(|(_, index)| *index).peekable();
        let node = &mut update.nodes[extra[0].0].1;
        let kept: Vec<NodeId> =
            node.children().iter().enumerate().filter(|(index, _)| taken.next_if_eq(index).is_none()).map(|(_, child)| *child).collect();
        node.set_children(kept);
    }
    for place in orphans {
        let id = update.nodes[place].0;
        update.nodes[root].1.push_child(id);
    }
    Some(wrong)
}
