use std::collections::{BTreeMap, BTreeSet};

use crate::{ChangeSet, Conflict, GroupId, Node, Place, Refused, StructureOp, ZOrder};

/// The stacking tree of one container: root children and every live group.
///
/// Build it at join with [`Tree::new`] and [`Tree::fill_group`], then apply the
/// relay's ordered change sets with [`Tree::apply`]. The tree is pure data: no
/// sockets, no clock, no document format.
///
/// # Determinism
///
/// Every operation resolves against the tree it is applied to, in call order.
/// Two replicas that saw the same prefix and apply the same order hold the
/// same tree, whatever their local history was. No operation reads a wall
/// clock, a replica id or a hash-map order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
    root: Vec<Node>,
    groups: BTreeMap<GroupId, Vec<Node>>,
    /// Group nodes named by the root or by a filled group. A declared group
    /// must be filled before it becomes a placement target.
    declared: BTreeSet<GroupId>,
    /// Dissolved group ids. Single-use: never filled or grouped again.
    retired: BTreeSet<GroupId>,
}

impl Tree {
    /// Project the container a document has at join. The root order names every
    /// child, group nodes included; call [`fill_group`](Tree::fill_group) for
    /// each group, outermost first.
    ///
    /// This starts with no dissolved ids. A document that has already ungrouped
    /// (or dissolved) anything must project those tombstones too, through
    /// [`with_retired`](Tree::with_retired), or a joining replica would accept a
    /// retired id that the others refuse.
    pub fn new(root: Vec<Node>) -> Result<Self, Conflict> {
        let mut seen = BTreeSet::new();
        let mut declared = BTreeSet::new();
        for node in &root {
            if !seen.insert(node.clone()) {
                return Err(Conflict::DuplicateNode(node.clone()));
            }
            if let Node::Group(group) = node {
                declared.insert(group.clone());
            }
        }
        Ok(Self { root, groups: BTreeMap::new(), declared, retired: BTreeSet::new() })
    }

    /// Project the container a document has at join together with the group ids
    /// it has already dissolved. A dissolved id is single-use
    /// ([`Conflict::GroupIdRetired`]): a rebuild that dropped the tombstones
    /// would accept a retired id on one replica and refuse it on another.
    ///
    /// An id that the root still names as a group cannot be retired; that is a
    /// document that resurrected it.
    pub fn with_retired(root: Vec<Node>, retired: impl IntoIterator<Item = GroupId>) -> Result<Self, Conflict> {
        let mut tree = Self::new(root)?;
        for group in retired {
            if tree.declared.contains(&group) {
                return Err(Conflict::GroupIdRetired(group));
            }
            tree.retired.insert(group);
        }
        Ok(tree)
    }

    /// The root container, back to front.
    pub fn root(&self) -> &[Node] {
        &self.root
    }

    /// A group's children, back to front, or `None` while it is not filled.
    pub fn children(&self, group: &GroupId) -> Option<&[Node]> {
        self.groups.get(group).map(Vec::as_slice)
    }

    /// True when the id was dissolved and stays a tombstone.
    pub fn is_retired(&self, group: &GroupId) -> bool {
        self.retired.contains(group)
    }

    /// The dissolved ids this tree carries. Persist them with the document and
    /// pass them back to [`with_retired`](Tree::with_retired) at join.
    pub fn retired(&self) -> &BTreeSet<GroupId> {
        &self.retired
    }

    /// Where a node currently sits: its container (`None` is the root) and its
    /// index among that container's children. Read-only; a change goes through
    /// an anchored [`StructureOp`].
    pub fn find(&self, node: &Node) -> Option<(Option<GroupId>, usize)> {
        if let Some(index) = self.root.iter().position(|child| child == node) {
            return Some((None, index));
        }
        for (group, children) in &self.groups {
            if let Some(index) = children.iter().position(|child| child == node) {
                return Some((Some(group.clone()), index));
            }
        }
        None
    }

    /// Fill a group node that the root or another filled group already names,
    /// in paint order. Projection only: a live grouping change is
    /// [`StructureOp::Group`], which also takes the topmost member's slot.
    ///
    /// A child must not already have a place, and the id must be neither live
    /// nor retired. Outer groups are filled before nested ones.
    pub fn fill_group(&mut self, group: &GroupId, children: Vec<Node>) -> Result<(), Conflict> {
        if self.retired.contains(group) {
            return Err(Conflict::GroupIdRetired(group.clone()));
        }
        if !self.declared.contains(group) {
            return Err(Conflict::UnknownGroup(group.clone()));
        }
        if self.groups.contains_key(group) {
            return Err(Conflict::GroupIdInUse(group.clone()));
        }
        if children.is_empty() {
            return Err(Conflict::EmptyGroup);
        }
        let mut distinct = BTreeSet::new();
        for child in &children {
            if !distinct.insert(child.clone()) {
                return Err(Conflict::DuplicateMember(child.clone()));
            }
            if self.find(child).is_some() {
                return Err(Conflict::AlreadyPlaced(child.clone()));
            }
        }
        for child in &children {
            if let Node::Group(nested) = child {
                self.declared.insert(nested.clone());
            }
        }
        self.groups.insert(group.clone(), children);
        Ok(())
    }

    /// Apply one ordered change set: every operation or none. A refusal names
    /// the failing position and leaves the tree untouched.
    pub fn apply(&mut self, set: &ChangeSet) -> Result<(), Refused> {
        let mut next = self.clone();
        for (index, op) in set.ops.iter().enumerate() {
            next.apply_op(op).map_err(|conflict| Refused { index, conflict })?;
        }
        *self = next;
        Ok(())
    }

    fn apply_op(&mut self, op: &StructureOp) -> Result<(), Conflict> {
        match op {
            StructureOp::Move { node, to } => self.move_node(node, to),
            StructureOp::Group { group, members } => self.group(group, members),
            StructureOp::Ungroup { group } => self.ungroup(group),
        }
    }

    fn move_node(&mut self, node: &Node, to: &Place) -> Result<(), Conflict> {
        self.find(node).ok_or_else(|| Conflict::UnknownNode(node.clone()))?;
        if let Some(parent) = &to.parent {
            if !self.groups.contains_key(parent) {
                return Err(Conflict::UnknownGroup(parent.clone()));
            }
            if let Node::Group(group) = node
                && self.is_within(parent, group)
            {
                return Err(Conflict::Cycle);
            }
        }
        match &to.order {
            ZOrder::Before { shape: anchor } | ZOrder::After { shape: anchor } => {
                if anchor == node {
                    return Err(Conflict::AnchorIsNode(anchor.clone()));
                }
                match self.find(anchor) {
                    None => return Err(Conflict::UnknownAnchor(anchor.clone())),
                    Some((found, _)) if found != to.parent => {
                        return Err(Conflict::AnchorMoved { anchor: anchor.clone(), expected: to.parent.clone(), found });
                    }
                    Some(_) => {}
                }
            }
            ZOrder::Back | ZOrder::Front => {}
        }
        let source = self.take(node).ok_or_else(|| Conflict::UnknownNode(node.clone()))?.0;
        let index = {
            let children = self.container(&to.parent)?;
            match &to.order {
                ZOrder::Back => 0,
                ZOrder::Front => children.len(),
                ZOrder::Before { shape: anchor } => {
                    children.iter().position(|child| child == anchor).ok_or_else(|| Conflict::UnknownAnchor(anchor.clone()))?
                }
                ZOrder::After { shape: anchor } => {
                    children.iter().position(|child| child == anchor).ok_or_else(|| Conflict::UnknownAnchor(anchor.clone()))? + 1
                }
            }
        };
        self.insert_at(&to.parent, index, node.clone())?;
        // A move that took the last child out of its group leaves no empty
        // group behind: it dissolves the same way `Ungroup` does, so every
        // replica can project the result with `fill_group`.
        self.dissolve_empty(source);
        Ok(())
    }

    fn group(&mut self, group: &GroupId, members: &[Node]) -> Result<(), Conflict> {
        if self.groups.contains_key(group) || self.declared.contains(group) {
            return Err(Conflict::GroupIdInUse(group.clone()));
        }
        if self.retired.contains(group) {
            return Err(Conflict::GroupIdRetired(group.clone()));
        }
        if members.is_empty() {
            return Err(Conflict::EmptyGroup);
        }
        let mut distinct = BTreeSet::new();
        for member in members {
            if !distinct.insert(member.clone()) {
                return Err(Conflict::DuplicateMember(member.clone()));
            }
        }
        let mut parent: Option<Option<GroupId>> = None;
        for member in members {
            let (found, _) = self.find(member).ok_or_else(|| Conflict::UnknownNode(member.clone()))?;
            match &parent {
                None => parent = Some(found),
                Some(first) if *first != found => {
                    return Err(Conflict::NotSiblings { member: member.clone(), parent: found });
                }
                Some(_) => {}
            }
        }
        let parent = parent.ok_or(Conflict::EmptyGroup)?;
        let ordered = {
            let children = self.container(&parent)?;
            let mut ordered = members.to_vec();
            ordered.sort_by_key(|member| children.iter().position(|child| child == member).unwrap_or(usize::MAX));
            ordered
        };
        let insert_at = {
            let children = self.container(&parent)?;
            let top = members.iter().filter_map(|member| children.iter().position(|child| child == member)).max().ok_or(Conflict::EmptyGroup)?;
            children.iter().take(top).filter(|child| !distinct.contains(*child)).count()
        };
        for member in members {
            self.take(member);
        }
        self.insert_at(&parent, insert_at, Node::Group(group.clone()))?;
        self.declared.insert(group.clone());
        self.groups.insert(group.clone(), ordered);
        Ok(())
    }

    fn ungroup(&mut self, group: &GroupId) -> Result<(), Conflict> {
        if self.retired.contains(group) {
            return Err(Conflict::GroupIdRetired(group.clone()));
        }
        let children = self.groups.remove(group).ok_or_else(|| Conflict::UnknownGroup(group.clone()))?;
        let (parent, index) = self.take(&Node::Group(group.clone())).ok_or_else(|| Conflict::UnknownGroup(group.clone()))?;
        for (offset, child) in children.into_iter().enumerate() {
            self.insert_at(&parent, index + offset, child)?;
        }
        self.declared.remove(group);
        self.retired.insert(group.clone());
        Ok(())
    }

    fn container(&self, parent: &Option<GroupId>) -> Result<&[Node], Conflict> {
        match parent {
            None => Ok(&self.root),
            Some(group) => self.groups.get(group).map(Vec::as_slice).ok_or_else(|| Conflict::UnknownGroup(group.clone())),
        }
    }

    /// Remove a node and report its old container and index.
    fn take(&mut self, node: &Node) -> Option<(Option<GroupId>, usize)> {
        if let Some(index) = self.root.iter().position(|child| child == node) {
            self.root.remove(index);
            return Some((None, index));
        }
        for (group, children) in &mut self.groups {
            if let Some(index) = children.iter().position(|child| child == node) {
                let parent = Some(group.clone());
                children.remove(index);
                return Some((parent, index));
            }
        }
        None
    }

    /// Dissolve every group up a vacated container chain that no longer holds a
    /// child, exactly as [`ungroup`](Tree::ungroup) would: the group node leaves
    /// its parent and the id is retired. The resolver therefore never holds an
    /// empty live group, and a join projection always sees the same tombstones.
    fn dissolve_empty(&mut self, parent: Option<GroupId>) {
        let mut cursor = parent;
        while let Some(group) = cursor {
            let empty = match self.groups.get(&group) {
                Some(children) => children.is_empty(),
                None => break,
            };
            if !empty {
                break;
            }
            self.groups.remove(&group);
            cursor = self.take(&Node::Group(group.clone())).and_then(|(parent, _)| parent);
            self.declared.remove(&group);
            self.retired.insert(group);
        }
    }

    fn insert_at(&mut self, parent: &Option<GroupId>, index: usize, node: Node) -> Result<(), Conflict> {
        match parent {
            None => {
                let index = index.min(self.root.len());
                self.root.insert(index, node);
                Ok(())
            }
            Some(group) => {
                let children = self.groups.get_mut(group).ok_or_else(|| Conflict::UnknownGroup(group.clone()))?;
                let index = index.min(children.len());
                children.insert(index, node);
                Ok(())
            }
        }
    }

    /// True when `candidate` is `group` itself or sits inside its subtree.
    fn is_within(&self, candidate: &GroupId, group: &GroupId) -> bool {
        let mut cursor = Some(candidate.clone());
        let mut seen = BTreeSet::new();
        while let Some(current) = cursor {
            if &current == group {
                return true;
            }
            if !seen.insert(current.clone()) {
                return false;
            }
            cursor = self.find(&Node::Group(current)).and_then(|(parent, _)| parent);
        }
        false
    }
}
