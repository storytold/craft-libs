//! A finished AccessKit tree update, read by trials without naming AccessKit.

use super::{NodeRole, node_key};
use crate::runtime::access::{GridPlace, Numeric, Politeness, PopupKind, Role, RunDirection};
use accesskit::{Action, Node, NodeId, TreeUpdate};
use egui::Id;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

/// The accessible name of the node, when it has a non-empty one: its own, else the first non-empty name of the nodes
/// that label it (`labelled_by`).
pub fn name(tree: &AccessTree, key: NodeKey) -> Option<&str> {
    let named = |key: NodeKey| tree.name_of(key).filter(|name| !name.trim().is_empty());
    named(key).or_else(|| tree.labelled_by_key(key).into_iter().find_map(named))
}

/// Whether the node declares an action a user can take: focus, click or a value change.
pub fn is_interactive(tree: &AccessTree, key: NodeKey) -> bool {
    [Declared::Focus, Declared::Click, Declared::Increment, Declared::Decrement, Declared::SetValue, Declared::Expand, Declared::Collapse]
        .into_iter()
        .any(|action| tree.declares_key(key, action))
}

/// Whether the node is a control a user operates: it declares a user action ([`is_interactive`]) and is not the root of
/// a window or a dialog, which takes focus to hold its contents and is not itself operated.
pub fn is_control(tree: &AccessTree, key: NodeKey) -> bool {
    let root = matches!(tree.role_of(key), Some(Role::Node(accesskit::Role::Window | accesskit::Role::Dialog | accesskit::Role::AlertDialog)));
    !root && is_interactive(tree, key)
}

/// A node's number in the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeKey(u64);

impl NodeKey {
    /// The AccessKit node number.
    pub fn raw(self) -> u64 {
        self.0
    }

    /// The key of the node with AccessKit number `raw`.
    pub fn from_raw(raw: u64) -> NodeKey {
        NodeKey(raw)
    }

    /// The key of the node of `id`.
    pub fn of(id: Id) -> NodeKey {
        NodeKey(node_key(id))
    }
}

impl From<NodeKey> for NodeId {
    /// The AccessKit id of the node, for lookups that take what a host test holds (`testing::pointer::part_rect_of_node`).
    fn from(key: NodeKey) -> NodeId {
        NodeId(key.0)
    }
}

/// An action a node declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Declared {
    /// Focus.
    Focus,
    /// Click.
    Click,
    /// Open the node's context menu.
    ContextMenu,
    /// Increment.
    Increment,
    /// Decrement.
    Decrement,
    /// Set a value.
    SetValue,
    /// Set the text selection.
    SetTextSelection,
    /// Expand.
    Expand,
    /// Collapse.
    Collapse,
    /// A custom action.
    Custom,
    /// Scroll up by a page.
    ScrollUp,
    /// Scroll down by a page.
    ScrollDown,
    /// Scroll left by a page.
    ScrollLeft,
    /// Scroll right by a page.
    ScrollRight,
    /// Scroll the node's scroll owners until the node shows.
    ScrollIntoView,
}

impl Declared {
    pub(crate) fn action(self) -> Action {
        match self {
            Declared::Focus => Action::Focus,
            Declared::Click => Action::Click,
            Declared::Increment => Action::Increment,
            Declared::Decrement => Action::Decrement,
            Declared::SetValue => Action::SetValue,
            Declared::SetTextSelection => Action::SetTextSelection,
            Declared::Expand => Action::Expand,
            Declared::Collapse => Action::Collapse,
            Declared::Custom => Action::CustomAction,
            Declared::ContextMenu => Action::ShowContextMenu,
            Declared::ScrollUp => Action::ScrollUp,
            Declared::ScrollDown => Action::ScrollDown,
            Declared::ScrollLeft => Action::ScrollLeft,
            Declared::ScrollRight => Action::ScrollRight,
            Declared::ScrollIntoView => Action::ScrollIntoView,
        }
    }
}

/// Every node that has a hidden node among its ancestors.
fn nodes_below_hidden(snapshot: &TreeSnapshot) -> HashSet<NodeId> {
    let mut below = HashSet::new();
    let mut pending: Vec<NodeId> =
        snapshot.update.nodes.iter().filter(|(_, node)| node.is_hidden() && !node.children().is_empty()).map(|(id, _)| *id).collect();
    if pending.is_empty() {
        return below;
    }
    while let Some(id) = pending.pop() {
        let Some(node) = snapshot.row(id) else { continue };
        for child in node.children() {
            if below.insert(*child) {
                pending.push(*child);
            }
        }
    }
    below
}

/// The AccessKit tree update of one frame.
#[non_exhaustive]
#[derive(Clone)]
pub struct AccessTree {
    snapshot: Arc<TreeSnapshot>,
}

struct TreeSnapshot {
    update: TreeUpdate,
    rows: OnceLock<HashMap<NodeId, usize>>,
    /// The nodes below a hidden node: assistive technology does not report them, so no lookup finds them.
    below_hidden: OnceLock<HashSet<NodeId>>,
    /// The nodes that have a tooltip or a command hint.
    hinted: HashSet<NodeId>,
    /// The clip each node showed under in the pass that made the update, as the platform's bounds are cut to it.
    clips: HashMap<NodeId, egui::Rect>,
    /// The size of its own set for each item whose holder does not have it.
    own_sizes: HashMap<NodeId, usize>,
}

impl TreeSnapshot {
    fn row(&self, id: NodeId) -> Option<&Node> {
        let rows = self.rows.get_or_init(|| {
            let mut rows = HashMap::with_capacity(self.update.nodes.len());
            for (index, (id, _)) in self.update.nodes.iter().enumerate() {
                rows.entry(*id).or_insert(index);
            }
            rows
        });
        self.update.nodes.get(*rows.get(&id)?).map(|(_, node)| node)
    }
}

impl AccessTree {
    /// The tree with the clips its nodes showed under ([`AccessTree::clipped`]).
    pub(crate) fn new(update: TreeUpdate, hinted: HashSet<NodeId>, clips: HashMap<NodeId, egui::Rect>) -> Self {
        let own_sizes = HashMap::new();
        AccessTree { snapshot: Arc::new(TreeSnapshot { update, rows: OnceLock::new(), below_hidden: OnceLock::new(), hinted, clips, own_sizes }) }
    }

    /// The tree with the sizes of the items whose holder does not have them (`sets::size_holders`).
    pub(crate) fn with_own_sizes(mut self, own_sizes: HashMap<NodeId, usize>) -> Self {
        if let Some(snapshot) = Arc::get_mut(&mut self.snapshot) {
            snapshot.own_sizes = own_sizes;
        }
        self
    }

    /// The size of its own set for each item whose holder does not have it.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn own_sizes(&self) -> &HashMap<NodeId, usize> {
        &self.snapshot.own_sizes
    }

    /// Whether the clip the node showed under cuts its laid-out bounds: a scrolling body hides part of it. A node
    /// the tree has no clip for, or none finds, answers false.
    pub fn clipped(&self, key: NodeKey) -> bool {
        let id = NodeId(key.0);
        let Some(bounds) = self.lookup(id).and_then(Node::bounds) else { return false };
        self.snapshot.clips.get(&id).is_some_and(|clip| super::node::clipped(bounds, *clip) != bounds)
    }

    /// Whether the node has a tooltip or a command hint, read apart from the merged description.
    /// A node no lookup finds (below a hidden node, or not in this update) answers false.
    pub fn hinted(&self, key: NodeKey) -> bool {
        let id = NodeId(key.0);
        self.snapshot.hinted.contains(&id) && self.lookup(id).is_some()
    }

    /// The AccessKit update the tree reads, hidden nodes included.
    pub fn update(&self) -> &TreeUpdate {
        &self.snapshot.update
    }

    fn below_hidden(&self) -> &HashSet<NodeId> {
        self.snapshot.below_hidden.get_or_init(|| nodes_below_hidden(&self.snapshot))
    }

    /// The tree of a frame that made none.
    #[cfg(feature = "testing")]
    pub(crate) fn none() -> Self {
        AccessTree::new(
            TreeUpdate { nodes: Vec::new(), tree: None, tree_id: accesskit::TreeId::ROOT, focus: NodeId(0) },
            HashSet::new(),
            HashMap::new(),
        )
    }

    fn node(&self, id: Id) -> Option<&Node> {
        self.lookup(NodeId(node_key(id)))
    }

    fn lookup(&self, id: NodeId) -> Option<&Node> {
        if self.below_hidden().contains(&id) {
            return None;
        }
        self.snapshot.row(id)
    }

    /// Whether the node of `id` exists.
    pub fn has(&self, id: Id) -> bool {
        self.node(id).is_some()
    }

    /// The role of the node of `id`.
    pub fn role(&self, id: Id) -> Option<Role> {
        self.node(id).map(|node| Role::Node(node.role()))
    }

    /// The name of the node of `id`.
    pub fn name(&self, id: Id) -> Option<&str> {
        self.node(id)?.label()
    }

    /// The description of the node of `id`.
    pub fn description(&self, id: Id) -> Option<&str> {
        self.node(id)?.description()
    }

    /// The state a node reports in words (AccessKit's state description), by key.
    pub fn state_description_of(&self, key: NodeKey) -> Option<&str> {
        self.lookup(NodeId(key.0))?.state_description()
    }

    /// The description of a node by key.
    pub fn description_of(&self, key: NodeKey) -> Option<&str> {
        self.lookup(NodeId(key.0))?.description()
    }

    /// The author id (automation key) of a node by key.
    pub fn key_of(&self, node: NodeKey) -> Option<&str> {
        self.lookup(NodeId(node.0))?.author_id()
    }

    /// The nodes whose author id is `key` that assistive technology reports: not hidden, and not below a hidden node.
    pub fn find_key(&self, key: &str) -> Vec<NodeKey> {
        self.reported().filter(|(_, node)| node.author_id() == Some(key)).map(|(id, _)| id).collect()
    }

    // fwk-subnode
    /// The keyboard shortcut a node by key lists.
    pub fn shortcut_of(&self, key: NodeKey) -> Option<&str> {
        self.lookup(NodeId(key.0))?.keyboard_shortcut()
    }
    // End of fwk-subnode.

    /// The text value of a node by key.
    pub fn value_of(&self, key: NodeKey) -> Option<&str> {
        self.lookup(NodeId(key.0))?.value()
    }

    /// The placeholder of a node by key: the hint an empty input shows.
    pub fn placeholder_of(&self, key: NodeKey) -> Option<&str> {
        self.lookup(NodeId(key.0))?.placeholder()
    }

    /// The text value of the node of `id`.
    pub fn value(&self, id: Id) -> Option<&str> {
        self.node(id)?.value()
    }

    /// The numeric value and range of the node of `id`.
    pub fn numeric(&self, id: Id) -> Option<Numeric> {
        self.numeric_of(NodeKey::of(id))
    }

    /// The numeric value and range of a node by key.
    pub fn numeric_of(&self, key: NodeKey) -> Option<Numeric> {
        let node = self.lookup(NodeId(key.0))?;
        let range = node.min_numeric_value()?..=node.max_numeric_value()?;
        Some(Numeric {
            value: node.numeric_value(),
            range,
            step: node.numeric_value_step(),
            wraps: false,
            text: node.value().map(str::to_owned),
            settable: node.supports_action(Action::SetValue),
        })
    }

    /// Whether the node of `id` is reported as disabled.
    pub fn is_disabled(&self, id: Id) -> bool {
        self.node(id).is_some_and(Node::is_disabled)
    }

    /// Whether the node of `id` declares `action`.
    pub fn declares(&self, id: Id, action: Declared) -> bool {
        self.node(id).is_some_and(|node| node.supports_action(action.action()))
    }

    /// The nodes that name the node of `id`.
    pub fn labelled_by(&self, id: Id) -> Vec<NodeKey> {
        self.labelled_by_key(NodeKey::of(id))
    }

    /// [`AccessTree::labelled_by`] for a node by key.
    pub fn labelled_by_key(&self, key: NodeKey) -> Vec<NodeKey> {
        self.lookup(NodeId(key.0)).map_or_else(Vec::new, |node| node.labelled_by().iter().map(|key| NodeKey(key.0)).collect())
    }

    /// The nodes that describe the node of `id`.
    pub fn described_by(&self, id: Id) -> Vec<NodeKey> {
        self.node(id).map_or_else(Vec::new, |node| node.described_by().iter().map(|key| NodeKey(key.0)).collect())
    }

    /// The place of the node of `id` in its set: its zero-based index and the size of the set.
    pub fn position(&self, id: Id) -> Option<(usize, usize)> {
        self.position_of(NodeKey::of(id))
    }

    /// [`AccessTree::position`] for a node by key.
    pub fn position_of(&self, key: NodeKey) -> Option<(usize, usize)> {
        let node = self.lookup(NodeId(key.0))?;
        let index = node.position_in_set()?;
        // The node that holds the set has the size; items it holds that state another one keep theirs.
        if let Some(size) = self.snapshot.own_sizes.get(&NodeId(key.0)) {
            return Some((index, *size));
        }
        let held = self.parent_of_key(key).and_then(|holder| self.set_size_of(holder));
        Some((index, held.or_else(|| node.size_of_set())?))
    }

    /// The size of the set whose items the node of `key` holds.
    pub fn set_size_of(&self, key: NodeKey) -> Option<usize> {
        self.lookup(NodeId(key.0))?.size_of_set()
    }

    /// The row and column indexes and counts of a node by key.
    pub fn grid_of(&self, key: NodeKey) -> GridPlace {
        self.lookup(NodeId(key.0)).map_or_else(GridPlace::default, |node| GridPlace {
            row_index: node.row_index(),
            row_count: node.row_count(),
            column_index: node.column_index(),
            column_count: node.column_count(),
        })
    }

    /// The sort order a column header node by key shows: `true` descending.
    pub fn sort_of(&self, key: NodeKey) -> Option<bool> {
        match self.lookup(NodeId(key.0))?.sort_direction()? {
            accesskit::SortDirection::Descending => Some(true),
            accesskit::SortDirection::Ascending => Some(false),
            _ => None,
        }
    }

    /// Whether a column header node declares a sort direction: it sorts when activated, sorted now or not.
    pub fn declares_sort(&self, key: NodeKey) -> bool {
        self.lookup(NodeId(key.0)).is_some_and(|node| node.sort_direction().is_some())
    }

    /// The expanded state of the node of `id`.
    pub fn expanded(&self, id: Id) -> Option<bool> {
        self.node(id)?.is_expanded()
    }

    /// The kind of popup the node of `id` opens.
    pub fn has_popup(&self, id: Id) -> Option<PopupKind> {
        match self.node(id)?.has_popup()? {
            accesskit::HasPopup::Menu => Some(PopupKind::Menu),
            accesskit::HasPopup::Listbox => Some(PopupKind::Listbox),
            accesskit::HasPopup::Tree => Some(PopupKind::Tree),
            accesskit::HasPopup::Grid => Some(PopupKind::Grid),
            accesskit::HasPopup::Dialog => Some(PopupKind::Dialog),
        }
    }

    /// The nodes the node of `id` controls.
    pub fn controls(&self, id: Id) -> Vec<NodeKey> {
        self.node(id).map_or_else(Vec::new, |node| node.controls().iter().map(|key| NodeKey(key.0)).collect())
    }

    /// Whether the node of `key` is modal.
    pub fn is_modal(&self, key: NodeKey) -> bool {
        self.lookup(NodeId(key.0)).is_some_and(Node::is_modal)
    }

    /// The live politeness of the node of `id`.
    pub fn live(&self, id: Id) -> Option<Politeness> {
        match self.node(id)?.live()? {
            accesskit::Live::Assertive => Some(Politeness::Assertive),
            accesskit::Live::Polite => Some(Politeness::Polite),
            accesskit::Live::Off => None,
        }
    }

    /// Whether the node of `id` is marked invalid.
    pub fn invalid(&self, id: Id) -> bool {
        self.node(id).is_some_and(|node| node.invalid().is_some())
    }

    /// The text of each `TextRun` node below `id`, in order.
    pub fn run_texts(&self, id: Id) -> Vec<String> {
        self.run_texts_of(NodeKey::of(id))
    }

    /// The text of each `TextRun` node below the node `key`, in order: a text node's editable text, which its value
    /// may read with more (a number field's unit).
    pub fn run_texts_of(&self, key: NodeKey) -> Vec<String> {
        let Some(node) = self.lookup(NodeId(key.0)) else { return Vec::new() };
        node.children()
            .iter()
            .filter_map(|child| self.lookup(*child))
            .filter(|child| child.role() == accesskit::Role::TextRun)
            .filter_map(|child| child.value().map(str::to_owned))
            .collect()
    }

    /// A text run's direction, character positions and widths, as AccessKit has them.
    pub fn run_of(&self, key: NodeKey) -> Option<(RunDirection, Vec<f32>, Vec<f32>)> {
        let node = self.lookup(NodeId(key.0)).filter(|node| node.role() == accesskit::Role::TextRun)?;
        let direction = match node.text_direction()? {
            accesskit::TextDirection::LeftToRight => RunDirection::LeftToRight,
            accesskit::TextDirection::RightToLeft => RunDirection::RightToLeft,
            accesskit::TextDirection::TopToBottom => RunDirection::TopToBottom,
            accesskit::TextDirection::BottomToTop => RunDirection::BottomToTop,
        };
        Some((direction, node.character_positions()?.to_vec(), node.character_widths()?.to_vec()))
    }

    /// The selection of the text node `id` as the run node and character index of its anchor and focus.
    pub fn text_selection(&self, id: Id) -> Option<((NodeKey, usize), (NodeKey, usize))> {
        let selection = self.node(id)?.text_selection()?;
        let end = |position: accesskit::TextPosition| (NodeKey(position.node.0), position.character_index);
        Some((end(selection.anchor), end(selection.focus)))
    }

    /// The nodes of `role` that assistive technology reports: not hidden, and not below a hidden node.
    pub fn with_role(&self, role: Role) -> Vec<NodeKey> {
        let Role::Node(role) = role else { return Vec::new() };
        let hidden = self.below_hidden();
        self.update()
            .nodes
            .iter()
            .filter(|(key, node)| node.role() == role && !node.is_hidden() && !hidden.contains(key))
            .map(|(key, _)| NodeKey(key.0))
            .collect()
    }

    /// The name of a node by key.
    pub fn name_of(&self, key: NodeKey) -> Option<&str> {
        self.lookup(NodeId(key.0))?.label()
    }

    /// The toggled state of a node by key.
    pub fn toggled_of(&self, key: NodeKey) -> Option<craft_behavior::Mixed<bool>> {
        Some(match self.lookup(NodeId(key.0))?.toggled()? {
            accesskit::Toggled::False => craft_behavior::Mixed::Same(false),
            accesskit::Toggled::True => craft_behavior::Mixed::Same(true),
            accesskit::Toggled::Mixed => craft_behavior::Mixed::Mixed,
        })
    }

    /// The expanded state of a node by key.
    pub fn expanded_of(&self, key: NodeKey) -> Option<bool> {
        self.lookup(NodeId(key.0))?.is_expanded()
    }

    /// The kind of popup the node of `key` opens.
    pub fn has_popup_of(&self, key: NodeKey) -> Option<PopupKind> {
        match self.lookup(NodeId(key.0))?.has_popup()? {
            accesskit::HasPopup::Menu => Some(PopupKind::Menu),
            accesskit::HasPopup::Listbox => Some(PopupKind::Listbox),
            accesskit::HasPopup::Tree => Some(PopupKind::Tree),
            accesskit::HasPopup::Grid => Some(PopupKind::Grid),
            accesskit::HasPopup::Dialog => Some(PopupKind::Dialog),
        }
    }

    /// The access key of the node of `key`.
    pub fn access_key_of(&self, key: NodeKey) -> Option<char> {
        self.lookup(NodeId(key.0))?.access_key()?.chars().next()
    }

    /// Whether the node of `key` is the current item of its set (the current page).
    pub fn current_of(&self, key: NodeKey) -> bool {
        self.lookup(NodeId(key.0)).and_then(Node::aria_current).is_some_and(|current| current != accesskit::AriaCurrent::False)
    }

    /// The level a node by key states, counted from zero as AccessKit does: a heading's outline level, a list item's
    /// list level, a tree item's depth.
    pub fn level_of(&self, key: NodeKey) -> Option<usize> {
        self.lookup(NodeId(key.0))?.level()
    }

    /// The address a link node by key goes to.
    pub fn url_of(&self, key: NodeKey) -> Option<&str> {
        self.lookup(NodeId(key.0))?.url()
    }

    /// The nearest ancestor of `id` that screen readers see: AccessKit's consumer drops generic containers.
    pub fn parent_of(&self, id: Id) -> Option<NodeKey> {
        self.parent_of_key(NodeKey::of(id))
    }

    /// [`AccessTree::parent_of`] for a node by key.
    pub fn parent_of_key(&self, key: NodeKey) -> Option<NodeKey> {
        let mut at = NodeId(key.0);
        loop {
            let (parent, _) = self.update().nodes.iter().find(|(_, node)| node.children().contains(&at))?;
            if self.lookup(*parent)?.role() != NodeRole::GenericContainer {
                return Some(NodeKey(parent.0));
            }
            at = *parent;
        }
    }
}

impl AccessTree {
    /// The root node, when the frame made a tree: where reading order starts.
    pub fn root_key(&self) -> Option<NodeKey> {
        self.update().tree.as_ref().map(|tree| NodeKey(tree.root.0))
    }

    /// The node AccessKit reports as focused.
    pub fn focused_key(&self) -> NodeKey {
        NodeKey(self.update().focus.0)
    }

    /// The AccessKit data of a node by key.
    pub(crate) fn data_of(&self, key: NodeKey) -> Option<&Node> {
        self.lookup(NodeId(key.0))
    }

    /// Whether the node is, or lies inside, a component whose horizontal axis keeps its left-to-right order
    /// (`Props::ltr_axis`), or is a body part of a collection whose body is document content
    /// (`Collection::body_is_document`): it or an ancestor declares left-to-right text direction on a node that is not a text run,
    /// which only that declaration does.
    pub fn in_ltr_axis(&self, key: NodeKey) -> bool {
        // Every node above counts, generic containers included: a component that reports `Role::PASS_THROUGH` still
        // declares the direction of the parts under it.
        let nodes = &self.update().nodes;
        let mut at = Some(NodeId(key.0));
        while let Some(id) = at {
            if self
                .lookup(id)
                .is_some_and(|data| data.role() != accesskit::Role::TextRun && data.text_direction() == Some(accesskit::TextDirection::LeftToRight))
            {
                return true;
            }
            at = nodes.iter().find(|(_, node)| node.children().contains(&id)).map(|(parent, _)| *parent);
        }
        false
    }

    fn reported(&self) -> impl Iterator<Item = (NodeKey, &Node)> + '_ {
        let hidden = self.below_hidden();
        self.update().nodes.iter().filter(move |(key, node)| !node.is_hidden() && !hidden.contains(key)).map(|(key, node)| (NodeKey(key.0), node))
    }

    /// Every node that assistive technology reports, in document order: depth first from the root, each node before
    /// its children and children in their order. A reported node no path from the root reaches follows, in the
    /// update's order.
    pub fn keys(&self) -> Vec<NodeKey> {
        let hidden = self.below_hidden();
        let reported: HashMap<NodeId, &Node> =
            self.update().nodes.iter().filter(|(key, node)| !node.is_hidden() && !hidden.contains(key)).map(|(key, node)| (*key, node)).collect();
        let mut ordered = Vec::with_capacity(reported.len());
        let mut walked = HashSet::with_capacity(reported.len());
        // A stack, not recursion: the tree comes from the app and may be deep. `walked` keeps a node listed twice from
        // being listed twice or looping.
        let mut pending: Vec<NodeId> = self.update().tree.as_ref().map(|tree| tree.root).into_iter().collect();
        while let Some(id) = pending.pop() {
            let Some(node) = reported.get(&id) else { continue };
            if !walked.insert(id) {
                continue;
            }
            ordered.push(NodeKey(id.0));
            pending.extend(node.children().iter().rev());
        }
        ordered.extend(self.reported().map(|(key, _)| key).filter(|key| !walked.contains(&NodeId(key.0))));
        ordered
    }

    /// The number of nodes that assistive technology reports.
    pub fn node_count(&self) -> usize {
        self.reported().count()
    }

    /// The role of a node by key.
    pub fn role_of(&self, key: NodeKey) -> Option<Role> {
        self.lookup(NodeId(key.0)).map(|node| Role::Node(node.role()))
    }

    /// Whether a node by key is reported as selected: `None` for a node that reports no selected state.
    pub fn selected_of(&self, key: NodeKey) -> Option<bool> {
        self.lookup(NodeId(key.0))?.is_selected()
    }

    /// The bounds of a node by key, in points.
    pub fn bounds_of(&self, key: NodeKey) -> Option<egui::Rect> {
        let bounds = self.lookup(NodeId(key.0))?.bounds()?;
        Some(egui::Rect::from_min_max(egui::pos2(bounds.x0 as f32, bounds.y0 as f32), egui::pos2(bounds.x1 as f32, bounds.y1 as f32)))
    }

    /// Whether a node by key is hidden from assistive technology.
    pub fn is_hidden(&self, key: NodeKey) -> bool {
        self.lookup(NodeId(key.0)).is_some_and(|node| node.is_hidden())
    }

    /// Whether a node by key is reported as disabled.
    pub fn is_disabled_key(&self, key: NodeKey) -> bool {
        self.lookup(NodeId(key.0)).is_some_and(Node::is_disabled)
    }

    /// Whether a node by key declares `action`.
    pub fn declares_key(&self, key: NodeKey, action: Declared) -> bool {
        self.lookup(NodeId(key.0)).is_some_and(|node| node.supports_action(action.action()))
    }

    /// The children of a node by key.
    pub fn children_of(&self, key: NodeKey) -> Vec<NodeKey> {
        self.lookup(NodeId(key.0)).map_or_else(Vec::new, |node| node.children().iter().map(|child| NodeKey(child.0)).collect())
    }

    /// The nodes screen readers report directly under the node of `key`, in order: AccessKit's consumer drops a
    /// generic container and reports its children in its place, and drops a hidden node with what lies below it.
    pub fn seen_children_of(&self, key: NodeKey) -> Vec<NodeKey> {
        let mut seen = Vec::new();
        let mut pending: Vec<NodeKey> = self.children_of(key).into_iter().rev().collect();
        while let Some(child) = pending.pop() {
            let Some(node) = self.lookup(NodeId(child.0)) else { continue };
            if node.is_hidden() {
                continue;
            }
            if node.role() == NodeRole::GenericContainer {
                pending.extend(self.children_of(child).into_iter().rev());
            } else {
                seen.push(child);
            }
        }
        seen
    }
}
