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
- The author of a grouping mints the `GroupId` before submitting (`GroupId::mint`); the id travels
  in the op, the resolver never mints one, and a dissolved id stays retired. A session whose
  engine allocates ids deterministically from the document may name the id the engine will
  allocate instead.
- The `serde` feature gives one JSON shape: a key is its string, `Node` is
  `{"kind":"object"|"group","id":"…"}`, `ZOrder` is tagged by `anchor` with the sibling in `shape`,
  `Place` is `{"parent"?,"order"}`, an op is tagged by `op` and the change set carries `base`.
  `ZOrder<K>` / `Place<K, G>` take a consumer's key types (default `Node` / `GroupId`), so an app
  whose wire carries more than the opaque string keeps the same JSON.
- Without the feature the crate has no dependencies and opens no socket. A session submits the
  change-set bytes as `craft-live`'s `Body::Command` payload once that contract merges.
