# craft-structure

Grouping and z-order as ordered structure commands, the structured-command half of RFC-0020.

The crate names no document format, no app and no provider. A `.pptx` slide, a vector drawing or
any other z-ordered canvas reads the same change set.

- `Node` is a leaf object or a group, keyed by the session (`ObjectId` / `GroupId`), never by an
  index. An order is addressed by an anchor (`ZOrder::Before` / `After`), never by a number.
- `Place` carries the parent and the z position as **one** value, so a concurrent reparent and a
  concurrent reorder cannot mix.
- `StructureOp::Move` / `Group` / `Ungroup` form the ordered change set. The relay order is the
  truth; `Tree::apply` is the deterministic resolver and refuses an op it cannot place instead of
  guessing.
- The crate has no dependencies and opens no socket. A session submits the change-set bytes as
  `craft-live`'s `Body::Command` payload once that contract merges.
