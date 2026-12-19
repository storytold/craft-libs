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
//!    command naming it is refused, and a join projection carries the
//!    tombstones through [`Tree::with_retired`], so the rule survives a
//!    rebuild.
//! 5. **A group is never empty.** A move that takes a group's last child out
//!    dissolves the group exactly as [`StructureOp::Ungroup`] would, retiring
//!    its id, so every replica can project the result.
//! 6. **A set is atomic.** A change set applies every operation or none, and a
//!    refusal names the failing position.
//!
//! Applying the same relay order from any replica that saw the same prefix
//! produces the same tree. The resolver is pure and has no clock.
//!
//! # The wire surface
//!
//! The `serde` feature (off by default) gives the vocabulary one JSON shape:
//!
//! - a key is its string (`"9"`, `"alice/g2"`), `Node` is
//!   `{"kind":"object"|"group","id":"…"}`;
//! - `ZOrder` is tagged by `anchor`: `{"anchor":"back"}`, `{"anchor":"front"}`,
//!   `{"anchor":"before"|"after","shape":<key>}`;
//! - `Place` is `{"parent"?:<key>,"order":<ZOrder>}`, the parent absent for the
//!   root;
//! - `StructureOp` is tagged by `op` (`move`/`group`/`ungroup`) and `ChangeSet`
//!   is `{"base":<u64>,"ops":[…]}`.
//!
//! `ZOrder<K>` and `Place<K, G>` take the consumer's key types, defaulting to
//! [`Node`] and [`GroupId`]. An app whose keys carry more than the contract's
//! opaque string (a slide beside the object, say) instantiates them with its own
//! key and keeps the same JSON; the resolver always runs on [`Node`].
//!
//! # Who mints a group id
//!
//! The authoring session mints the [`GroupId`] before it submits, and the id
//! travels in [`StructureOp::Group`]; the resolver never mints one, so every
//! replica applies the id the author chose. A session that needs a fresh id
//! uses [`GroupId::mint`]; an app whose engine allocates ids deterministically
//! from the document it applies (a counter over the applied state) may instead
//! name the id the engine will allocate, because the same prefix yields the
//! same id on every replica. Ids are opaque and single-use: a dissolved id is a
//! tombstone and a later op naming it is refused.

mod tree;

pub use tree::Tree;

use std::fmt;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

macro_rules! key {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
        #[cfg_attr(feature = "serde", serde(transparent))]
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

impl GroupId {
    /// Mint an id an author can carry in [`StructureOp::Group`]: `actor` names
    /// the session, `ordinal` is that session's own counter. Two authors never
    /// collide and no coordinator is needed; the format is a recommendation,
    /// because the resolver treats the id as an opaque string.
    pub fn mint(actor: &str, ordinal: u64) -> Self {
        Self(format!("{actor}/g{ordinal}"))
    }
}

/// One child of a container: a leaf object or a group.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "kind", content = "id", rename_all = "camelCase"))]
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
///
/// `K` is the key the consumer addresses a sibling by: [`Node`] for the
/// resolver, an app's own key when its wire carries more than the contract's
/// opaque string. The JSON is tagged by `anchor` and names the sibling in
/// `shape`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "anchor", rename_all = "camelCase"))]
pub enum ZOrder<K = Node> {
    /// The first child, painted below every sibling.
    Back,
    /// The last child, painted above every sibling.
    Front,
    /// Immediately behind this sibling.
    Before { shape: K },
    /// Immediately in front of this sibling.
    After { shape: K },
}

impl<K: fmt::Display> fmt::Display for ZOrder<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZOrder::Back => f.write_str("back"),
            ZOrder::Front => f.write_str("front"),
            ZOrder::Before { shape } => write!(f, "before {shape}"),
            ZOrder::After { shape } => write!(f, "after {shape}"),
        }
    }
}

/// A whole placement: the container and the position among its children.
///
/// Parent and z are one value on purpose. A reparent is always also a z
/// decision, so two concurrent placements of one node cannot leave its parent
/// from one command and its z from another.
///
/// `K` is the sibling key (see [`ZOrder`]) and `G` the parent key, [`GroupId`]
/// for the resolver. Both default to the resolver's types.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct Place<K = Node, G = GroupId> {
    /// `None` is the root container: a slide, a page, the canvas.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub parent: Option<G>,
    pub order: ZOrder<K>,
}

/// One ordered operation of the structured-command path.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "op", rename_all = "camelCase"))]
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
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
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
