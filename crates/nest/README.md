# craft-nest

Nesting: packing shapes onto a sheet or a roll of material so they use as little of it as
possible. Plain types in, plain types out: no I/O, no document model, and no units of its own
(the caller's are used throughout). Which shapes to pack, in which order, which rotations to try,
and what happens to a shape that does not fit stay with the app.

| Packer | Module | What it does |
|---|---|---|
| Box skyline | `skyline` | Bottom-left packing of axis-aligned boxes on a strip `width` wide and `height` deep (infinite for a roll). `find` gives the place where a box's bottom edge ends highest, then furthest left; `place` fills it. One `find` is linear in the number of spans. |
| Voxel skyline | `voxel` (feature `voxel`, default) | `pack(parts, area, &Options)`; `Part::new` and `Options::new(cell)` (with `with_angles`, `with_spacing`) build the inputs, and `Part`, `Options` and the results can grow without a break. Each part rasterised (at each angle tried) to a mask of `cell`-sized cells, grown by half the spacing, and packed by column heights, so a concave part settles into another's gap. Parts are placed in the caller's order, each at the lowest top then furthest left. Each placement gives the angle (clockwise in y-down coordinates), the offset of the rotated bounds, and an `affine` that does both. Bounded: at most 8 million cells in the area or in one mask, a 64 million cell preparation budget split evenly between parts, and 500 million column checks in the search. With spacing, each part also keeps `r`, half the spacing rounded up to whole cells, clear at the area's edges; to let parts reach them, pass the area grown by `r` on every side and subtract `r` from the placements. `None` when `cell` is not a positive finite size, the area is not a finite size of at least one cell each way, the grid is too large, or a part's preparation or the search would pass its limit, so the caller can fall back to the box skyline. |

To fill sheet after sheet from one set of parts, make the masks once with
`voxel::PreparedParts::new(parts, &Options)` and call its `pack(order, area)` for each sheet, passing
the `unplaced` parts of the sheet before as the next `order`. The preparation budget then covers the
whole set, and the search limit each sheet.

Turn off default features to use the box skyline without tiny-skia. craft-plotter's
`hpgl::write::nest` is not a packer: it orders a pen's cut paths by containment, inner first.

The box skyline is from VectorCraft's Nest Shapes (`addon.cutting.nest`); StencilCraft's mat and
page nesting use the same rule. The voxel skyline is by Jorge Robles, from StencilCraft's Nesting
panel ([stencilcraft#199](https://github.com/storytold/stencilcraft/pull/199)).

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
