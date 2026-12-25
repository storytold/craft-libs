//! Rows under the canvas that minimize to their tab strip: the canvas takes the height they give up.

use std::hash::Hash;

use crate::flow::Axis;

use super::{
    edit::{leaves, node_at_mut, tree_panels},
    groups::PanelPlace,
    layout::Layout,
    node::Node,
    policy::Permissions,
};

/// Whether the leaf at `path` is a row under the canvas, and whether another row lies below it: `None` for a leaf that
/// is no such row. Rows are stacked with nothing beside them, below the panel `canvas` names.
fn row<P>(root: &Node<P>, path: &[bool], canvas: &dyn Fn(&P) -> bool) -> Option<bool> {
    let holds = |node: &Node<P>| tree_panels(node).into_iter().any(canvas);
    let (mut node, mut under, mut lower) = (root, false, false);
    for &second_child in path {
        let Node::Split { axis, first, second, .. } = node else { return None };
        let stacked = *axis == Axis::Y;
        let (own, other) = if second_child { (second, first) } else { (first, second) };
        if under {
            if !stacked {
                return None;
            }
        } else if !holds(own) {
            if !(stacked && second_child && holds(other)) {
                return None;
            }
            under = true;
        }
        lower |= stacked && !second_child && !holds(other);
        node = own;
    }
    under.then_some(lower)
}

impl<P: Clone + Eq + Hash> Layout<P> {
    /// Whether the group or accordion section of `panel` is minimized to its tab strip. An accordion entry is minimized
    /// while it is closed. A panel the layout does not hold is not.
    pub fn minimized(&self, panel: &P) -> bool {
        let Some(place) = self.place(panel) else { return false };
        match (self.group(&place), self.node_of(&place)) {
            (Some(group), _) => group.minimized,
            (None, Some(Node::Tabs { minimized, .. })) => *minimized,
            (None, Some(Node::Stack { entries })) => entries.iter().any(|entry| &entry.panel == panel && !entry.open),
            _ => false,
        }
    }

    /// Whether [`Action::SetMinimized`](super::Action::SetMinimized) takes the group of `panel`: a group of a column, an
    /// accordion section, and a row under the canvas that has another row below it. A minimized row opens again
    /// wherever it is. `permissions` names the canvas ([`Permissions::is_protected`]).
    pub fn minimizes(&self, panel: &P, permissions: impl Fn(&P) -> Permissions) -> bool {
        self.place(panel).is_some_and(|place| self.minimizes_at(&place, &|p| permissions(p).is_protected()))
    }

    pub(super) fn minimizes_at(&self, place: &PanelPlace, canvas: &dyn Fn(&P) -> bool) -> bool {
        let PanelPlace::Node(path) = place else { return self.group(place).is_some() };
        match self.node_of(place) {
            Some(Node::Stack { .. }) => true,
            Some(Node::Tabs { minimized, .. }) => *minimized || self.root.as_ref().and_then(|root| row(root, path, canvas)) == Some(true),
            _ => false,
        }
    }

    /// Opens every minimized tab group of the docked tree that is no row under the canvas any more, as after a drop
    /// beside it. A layout without a canvas keeps its groups as they are.
    pub(super) fn open_former_rows(&mut self, canvas: &dyn Fn(&P) -> bool) {
        let Some(root) = self.root.as_mut() else { return };
        let minimized = leaves(root).into_iter().filter(|(leaf, _)| matches!(leaf, Node::Tabs { minimized: true, .. }));
        let former: Vec<Vec<bool>> = minimized.filter(|(_, path)| row(root, path, canvas).is_none()).map(|(_, path)| path).collect();
        if former.is_empty() || !tree_panels(root).into_iter().any(canvas) {
            return;
        }
        for path in former {
            if let Some(Node::Tabs { minimized, .. }) = node_at_mut(root, &path) {
                *minimized = false;
            }
        }
    }
}
