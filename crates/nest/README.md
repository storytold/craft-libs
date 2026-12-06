# craft-nest

Nesting: packing shapes onto a sheet or a roll of material so they use as little of it as
possible. Plain types in, plain types out: no I/O, no document model, and no units of its own
(the caller's are used throughout). Which shapes to pack, in which order, which rotations to try,
and what happens to a shape that does not fit stay with the app.

| Packer | Module | What it does |
|---|---|---|
| Box skyline | `skyline` | Bottom-left packing of axis-aligned boxes on a strip `width` wide and `height` deep (infinite for a roll). `find` gives the place where a box's bottom edge ends highest, then furthest left; `place` fills it. One `find` is linear in the number of spans. |

From VectorCraft's Nest Shapes (`addon.cutting.nest`). StencilCraft's mat and page nesting use
the same rule.

## Use

```rust
use craft_nest::Skyline;

let mut sky = Skyline::new(100.0, f64::INFINITY);     // a roll 100 wide
if let Some((x, y)) = sky.find(30.0, 20.0) {
    sky.place(x, y, 30.0, 20.0);                      // the box's top-left is (x, y)
}
```

Spacing between boxes is the caller's: grow each box by it (and the strip by the same amount),
as StencilCraft does.
