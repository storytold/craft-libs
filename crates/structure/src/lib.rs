#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Grouping and z-order as ordered structure commands.
//!
//! RFC-0020 keeps two models on one protocol: structured commands are relay
//! sequenced and take a scope lock, while text merges lock-free. This crate is
//! the vocabulary for the first model's grouping and stacking operations. It
//! names no document format, no app and no provider; a `.pptx` slide, a vector
//! drawing or any other z-ordered canvas reads the same change set.
//!
//! # The model
//!
//! Every container — the root canvas or a group — holds its children back to
//! front: index `0` is painted first and is covered by everything after it.
//! A child is either a leaf [`ObjectId`] or a [`GroupId`]. Keys are minted by
//! the session, unique across both kinds, and never travel in the file, so a
//! reorder does not retarget an edit and a writer's own renumbering never sees
//! them.
//!
//! A position is an anchor, not an index: [`ZOrder::Before`] and
//! [`ZOrder::After`] name a sibling, and only [`ZOrder::Front`] / [`ZOrder::Back`]
//! name an edge. [`Place`] carries the parent and the position as one value.
//!
//! # Conflict rules
//!
//! The relay sequence is the truth. Two structured commands are never merged:
//! the later sequence replaces the earlier one as a whole.
//!
//! 1. **A placement is atomic.** Parent and z travel in one [`Place`]. A
//!    concurrent reparent and a concurrent reorder of the same node cannot
//!    mix: the later command's placement wins, including its parent.
//! 2. **A moved anchor is refused, not guessed.** If the anchor moved to a
//!    different container before this command in the sequence, the command is
//!    [`Conflict::AnchorMoved`] and the author re-reads the map and resubmits.
//!    It is never silently appended to the target container.
//! 3. **A group is one node substitution.** [`StructureOp::Group`] takes the
//!    topmost member's slot and keeps the members' relative paint order;
//!    non-contiguous members collapse into the group. [`StructureOp::Ungroup`]
//!    splices the children back into the group's slot.
//! 4. **A group id is single-use.** A dissolved id stays a tombstone: it is
//!    never reused for a new group and never resurrects. A replayed later
//!    command naming it is refused.
//! 5. **A set is atomic.** A change set applies every operation or none, and a
//!    refusal names the failing position. Deletion is the app's own structural
//!    command: it removes the node before later sets are applied, and a later
//!    reference is [`Conflict::UnknownNode`], never a resurrection.
//!
//! Applying the same relay order from any replica that saw the same prefix
//! produces the same tree. The resolver is pure and has no clock.

mod tree;

pub use tree::Tree;

use std::fmt;

macro_rules! key {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}

key!(
    /// A leaf the app draws: a shape, a picture, a chart.
    ObjectId
);
key!(
    /// A group that holds children of its own.
    GroupId
);

/// One child of a container: a leaf object or a group.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Node {
    Object(ObjectId),
    Group(GroupId),
}

impl Node {
    /// The key of the node, whichever kind it is.
    pub fn key(&self) -> &str {
        match self {
            Node::Object(id) => id.as_str(),
            Node::Group(id) => id.as_str(),
        }
    }
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Node::Object(id) => write!(f, "object {id}"),
            Node::Group(id) => write!(f, "group {id}"),
        }
    }
}

/// Where a node goes among its new siblings, back to front.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZOrder {
    /// The first child, painted below every sibling.
    Back,
    /// The last child, painted above every sibling.
    Front,
    /// Immediately behind this sibling.
    Before(Node),
    /// Immediately in front of this sibling.
    After(Node),
}

impl fmt::Display for ZOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZOrder::Back => f.write_str("back"),
            ZOrder::Front => f.write_str("front"),
            ZOrder::Before(node) => write!(f, "before {node}"),
            ZOrder::After(node) => write!(f, "after {node}"),
        }
    }
}

/// A whole placement: the container and the position among its children.
///
/// Parent and z are one value on purpose. A reparent is always also a z
/// decision, so two concurrent placements of one node cannot leave its parent
/// from one command and its z from another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// `None` is the root container: a slide, a page, the canvas.
    pub parent: Option<GroupId>,
    pub order: ZOrder,
}

/// One ordered operation of the structured-command path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StructureOp {
    /// Put a node in a whole placement.
    Move { node: Node, to: Place },
    /// Replace the given siblings with a new group at the topmost member's
    /// slot. Members are a set: their relative order is their current paint
    /// order, back to front. Every member must be a sibling in one container.
    Group { group: GroupId, members: Vec<Node> },
    /// Dissolve a group and splice its children into the group's slot.
    Ungroup { group: GroupId },
}

/// One ordered change set, as the relay sequences it.
///
/// `base` is the relay position the author saw. The session uses it for its
/// stale-base check before submitting; the resolver orders by call order and
/// does not compare it, because the relay has already done that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeSet {
    pub base: u64,
    pub ops: Vec<StructureOp>,
}

/// Why a change set was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// No live node has this key.
    UnknownNode(Node),
    /// No live group has this key. A declared but not yet filled group is
    /// included: only [`Tree::fill_group`] may fill it.
    UnknownGroup(GroupId),
    /// The anchor does not exist in the tree.
    UnknownAnchor(Node),
    /// The anchor moved to another container since the author saw it. The
    /// author re-reads the map and resubmits; the resolver never guesses.
    AnchorMoved { anchor: Node, expected: Option<GroupId>, found: Option<GroupId> },
    /// A grouping member is not a sibling of the first member.
    NotSiblings { member: Node, parent: Option<GroupId> },
    /// The same node appears twice in one grouping.
    DuplicateMember(Node),
    /// The same node appears twice in the tree, or twice in one container.
    DuplicateNode(Node),
    /// A node already has a place, so projection cannot place it again.
    AlreadyPlaced(Node),
    /// A group cannot be empty.
    EmptyGroup,
    /// A live group already uses this id.
    GroupIdInUse(GroupId),
    /// The id belonged to a dissolved group; ids are single-use.
    GroupIdRetired(GroupId),
    /// The placement would put a group inside itself or its own subtree.
    Cycle,
    /// The z anchor is the node being moved.
    AnchorIsNode(Node),
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Conflict::UnknownNode(node) => write!(f, "no live node for {node}"),
            Conflict::UnknownGroup(group) => write!(f, "no live group for {group}"),
            Conflict::UnknownAnchor(anchor) => write!(f, "no node for anchor {anchor}"),
            Conflict::AnchorMoved { anchor, expected, found } => {
                write!(f, "anchor {anchor} moved from {} to {}", parent_name(expected), parent_name(found))
            }
            Conflict::NotSiblings { member, parent } => {
                write!(f, "{member} is not a sibling in {}", parent_name(parent))
            }
            Conflict::DuplicateMember(node) => write!(f, "{node} appears twice in the group"),
            Conflict::DuplicateNode(node) => write!(f, "{node} appears twice in the tree"),
            Conflict::AlreadyPlaced(node) => write!(f, "{node} already has a place"),
            Conflict::EmptyGroup => f.write_str("a group cannot be empty"),
            Conflict::GroupIdInUse(group) => write!(f, "group {group} already exists"),
            Conflict::GroupIdRetired(group) => write!(f, "group {group} was dissolved and its id is single-use"),
            Conflict::Cycle => f.write_str("a group cannot be placed inside itself"),
            Conflict::AnchorIsNode(node) => write!(f, "the anchor of {node} is the node itself"),
        }
    }
}

fn parent_name(parent: &Option<GroupId>) -> String {
    match parent {
        None => "the root".to_owned(),
        Some(group) => format!("group {group}"),
    }
}

impl std::error::Error for Conflict {}

/// A refused change set: the position that failed and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub index: usize,
    pub conflict: Conflict,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "operation {}: {}", self.index, self.conflict)
    }
}

impl std::error::Error for Refused {}
