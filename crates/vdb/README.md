# craft-vdb

OpenVDB sparse volumes (`.vdb`) for smoke, fog and fire, read and written in pure Rust. Written
clean-room from the format's public description (the OpenVDB documentation and Museth, "VDB:
High-Resolution Sparse Volumes with Dynamic Topology", ACM Transactions on Graphics 32(3), 2013)
and from bytes produced in code; no OpenVDB code is used or copied. zlib comes from the
workspace's `miniz_oxide`.

```toml
craft-vdb = { git = "https://github.com/storytold/craft-libs", rev = "<commit>" }
```

```rust,ignore
let file = craft_vdb::read(&bytes)?;
if let Some(density) = file.float_grid("density") {
    for (ijk, value) in density.active_voxels() {
        let world = density.transform.index_to_world(ijk.map(f64::from));
        // ...
    }
}
for skipped in &file.skipped {
    eprintln!("{} ({}): {}", skipped.name, skipped.type_name, skipped.reason);
}

let mut grid = craft_vdb::FloatGrid::new("density", 0.0);
grid.class = craft_vdb::GridClass::FogVolume;
grid.transform = craft_vdb::Transform::uniform(0.05);
grid.set([10, 4, -3], 0.8);
let bytes = craft_vdb::write_float_grid(&grid, &craft_vdb::WriteOptions::default())?;
```

| | Read | Write |
|---|---|---|
| File versions | 222 to 224 (older files: `Unsupported`) | 224, with grid offsets |
| Value types | `Tree_float_5_4_3`, `Tree_vec3s_5_4_3`, either with `_HalfFloat` | the same |
| Compression | none, zip (zlib), active-mask; Blosc chunks only where the writer stored them raw | none or zip, always active-mask |
| Inactive values | all seven per-node encodings | background, minus background, one value, or all values |
| Tree | root tiles, internal tiles at both levels, leaf blocks | the same |
| Transforms | (uniform) scale, (uniform) scale and translate, translation, axis-aligned affine | uniform or per-axis scale and translate |
| Grids | instanced grids (they copy their parent's tree) | each grid written in full |
| Metadata | `bool`, `int32`, `int64`, `float`, `double`, `string`, `vec3i`, `vec3s`, `vec3d`; others kept as bytes | the same |

Grids the reader cannot load (other value types or tree layouts, Blosc-compressed chunks,
rotated, sheared or frustum transforms) are listed in `VdbFile::skipped` with an `Unsupported`
reason, and the other grids still load. In a stream without grid offsets an unsupported grid
ends the read.

## Model

A `Grid<T>` (`FloatGrid`, `Vec3Grid`) holds 8³ `LeafBlock`s keyed by origin, `Tile`s for
constant regions of 8³, 128³ or 4096³ voxels, a background value, a `GridClass`, a `Transform`
and the grid's own metadata. A block takes precedence over a tile that covers it; setting a
voxel inside a tile creates a block filled from the tile. `Grid::active_voxels` iterates the
active voxels of the blocks (active tiles are listed by `Grid::tiles` and counted by
`Grid::active_voxel_count`), and `Grid::sample_box` copies a box into a dense, x-fastest array.

## Hostile input

Every count, length and offset is checked against the bytes left and against `Limits` before
anything is allocated: grids, metadata entries, string and metadata value sizes, voxels in leaf
blocks, internal nodes, tiles and the bytes zlib chunks may inflate to. A chunk may not inflate
past the size its node needs. The tree depth is fixed by the type name, so nothing recurses on
input. No `unsafe`, no panics.
