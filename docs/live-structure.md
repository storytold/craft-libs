# Grouping and z-order as structured commands

RFC-0020 keeps two models on one protocol: structured commands are relay sequenced and take an
opaque scope lock, while `crdt.*` operations (text) merge lock-free. `craft-structure` is the
vocabulary for the grouping and stacking part of the first model. It is independent of
`craft-live`: a session submits a change set as the `Body::Command` payload once that contract
merges, and the crate itself opens no socket, reads no clock and names no file format.

## Model

Every container — the root canvas or a group — lists its children **back to front**: index `0` is
painted first and is covered by everything after it. A child is a leaf `ObjectId` or a `GroupId`.
Keys are minted by the session and never written into the document, so a reorder does
not retarget an edit and a writer's own renumbering never sees them.

A position is an anchor, not an index. `ZOrder::Before` / `After` name a sibling;
`Front` / `Back` name an edge. `Place` carries the parent **and** the position as one value,
because a reparent is always also a z decision.

## Operations

| operation | effect |
|---|---|
| `Move { node, to }` | Put a node in a whole placement. |
| `Group { group, members }` | Replace the members with a new group at the topmost member's slot. Members are a set; their relative order is their current paint order. Non-contiguous members collapse into the group. |
| `Ungroup { group }` | Dissolve a group and splice its children into the group's slot. |

`Tree` is the resolver. `Tree::new` and `Tree::fill_group` project the document at join, outermost
group first. `Tree::apply` takes one `ChangeSet` and applies every operation or none; a refusal
names the failing position and leaves the tree untouched.

## Conflict rules

The relay sequence is the truth. Two structured commands are never merged; the later sequence
replaces the earlier one as a whole.

1. **A placement is atomic.** Parent and z travel in one `Place`. A concurrent reparent and a
   concurrent reorder of one node cannot mix: the later command's placement wins, including its
   parent and its z.
2. **A moved anchor is refused, not guessed.** If the anchor moved to a different container before
   this command in the sequence, the command is `Conflict::AnchorMoved` and the author re-reads the
   map and resubmits. It is never silently appended to the target container.
3. **A group is one node substitution.** `Group` takes the topmost member's slot and keeps the
   members' relative paint order. `Ungroup` splices the children back into the group's slot.
4. **A group id is single-use.** A dissolved id stays a tombstone (`Conflict::GroupIdRetired`): it
   is never reused for a new group and never resurrects. A join projection must carry the
   tombstones (`Tree::with_retired`), or one replica would accept an id another refuses.
5. **A group is never empty.** A move that takes a group's last child out dissolves the group
   exactly as `Ungroup` would and retires its id, so a joining replica can project the result.
6. **A set is atomic.** A change set applies every operation or none; a refusal names the failing
   position and leaves the tree untouched.

Applying the same relay order from any replica that saw the same prefix produces the same tree.
The resolver has no clock, no replica id and no hash-map order in its output.

## What is not here

- The document model and the `.pptx`/drawing writer: an app projects its own model into `Tree` and
  writes the file itself.
- Insert and delete: this crate has no such operation; it only moves, groups and ungroups existing
  nodes. An app that deletes a node does so in its own model before it hands later sets to `Tree`.
- Wire encoding: the change set is carried as opaque bytes in the session payload. A later
  increment can name the encoding without changing these types.
