//! Remove the extra AccessKit level of a named container's placement-only body Ui.

use accesskit::{Node, NodeId, Role, TreeUpdate};
use std::collections::{HashMap, HashSet};

pub(super) fn fold_bodies(update: &mut TreeUpdate, bodies: &HashSet<NodeId>) {
    let Some(root) = update.tree.as_ref().map(|tree| tree.root) else { return };
    if bodies.is_empty() {
        return;
    }
    let generic = Node::new(Role::GenericContainer);
    let mut folded = HashMap::new();
    for (id, node) in &update.nodes {
        if *id == root || *id == update.focus || !bodies.contains(id) || node.role() != Role::GenericContainer {
            continue;
        }
        // Keep a body the host gave a name, action, transform or inherited state.
        let mut shell = node.clone();
        shell.clear_children();
        shell.clear_bounds();
        if shell == generic {
            folded.insert(*id, node.children().to_vec());
        }
    }
    if folded.is_empty() {
        return;
    }
    for (_, node) in &update.nodes {
        for target in relation_targets(node) {
            folded.remove(&target);
        }
    }
    update.nodes.retain_mut(|(id, node)| {
        if folded.contains_key(id) {
            return false;
        }
        if node.children().iter().any(|child| folded.contains_key(child)) {
            let mut children = Vec::new();
            let mut pending: Vec<_> = node.children().iter().rev().copied().collect();
            while let Some(child) = pending.pop() {
                if let Some(nested) = folded.get(&child) {
                    pending.extend(nested.iter().rev().copied());
                } else {
                    children.push(child);
                }
            }
            node.set_children(children);
        }
        true
    });
}

/// Relations and text selections can name a wrapper even when it is empty. The parent-child
/// relation is handled separately so reordered children retain their place in reading order.
fn relation_targets(node: &Node) -> impl Iterator<Item = NodeId> + '_ {
    let lists = [node.controls(), node.details(), node.described_by(), node.flow_to(), node.labelled_by(), node.owns(), node.radio_group()];
    let singles = [
        node.active_descendant(),
        node.error_message(),
        node.in_page_link_target(),
        node.member_of(),
        node.next_on_line(),
        node.previous_on_line(),
        node.popup_for(),
    ];
    lists
        .into_iter()
        .flatten()
        .copied()
        .chain(singles.into_iter().flatten())
        .chain(node.text_selection().into_iter().flat_map(|selection| [selection.anchor.node, selection.focus.node]))
}
