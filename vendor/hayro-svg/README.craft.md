# Local hayro-svg 0.7.0 copy

This is the crates.io hayro-svg 0.7.0 package (Apache-2.0 OR MIT) with the local patches listed below.
`.cargo_vcs_info.json` names the commit it was packaged from,
`0c98904d2ced8e37b63ed2bd1e60f95bc0c7c774`, of
[LaurenzV/hayro](https://github.com/LaurenzV/hayro/tree/0c98904d2ced8e37b63ed2bd1e60f95bc0c7c774/hayro-svg).

The patched files are `src/glyph.rs`, `src/paint.rs` and `src/lib.rs`; `src/region.rs` is new.

Every file here except this one, `SOURCE.json`, the patched files and `src/region.rs` is byte for byte
the file in the `.crate` archive. `SOURCE.json` records the hash of the `.crate` download
(`source_archive_sha256`) and, for every file kept, the hash in the package (`source_sha256`, `null`
for the new file) and the hash here (`sha256`). `local_patches` describes each local change. Only the
archive's `.cargo-ok` marker is left out.

## Local changes

| File | Change |
|---|---|
| `src/glyph.rs` | A glyph drawn in `GlyphDrawMode::Clip` (clipping text, `7 Tr`, in the patched interpreter) paints nothing, like `Invisible`; the interpreter applies the clip. Without it the glyph code reached a branch it treats as impossible and panicked. craft-pdf's `svg_export_of_clipping_text_paints_no_glyphs` fails without it. |
| `src/paint.rs` | `write_paint` registers a tiling cell's resources with the transform `write_tiling_pattern_defs` draws the cell with (a translation by the cell's BBox origin), not the identity. A shading's key includes its box, so a cell whose BBox does not start at 0,0 named a shading definition that was never written. craft-pdf's `svg_export_defines_every_paint_a_tiling_cell_uses` fails without it. |
| `src/lib.rs`, `src/region.rs` | `convert_region` writes one rectangle of a page: the root's view box is the rectangle, its size in `pt`, everything sits under a clip to it, an opaque background is a `<rect>`, and top-level paths, outline glyphs and images whose device box misses the rectangle are left out. Draws inside patterns, masks and Type 3 glyphs are never left out. `convert` is unchanged. craft-pdf's `svg_region_*` tests cover it; two fail without the cull. |

Code comments label each change `PdfCraft patch`, after the app the changes were first made in.
Every change here updates this table and `SOURCE.json` in the same commit.

## Using it

The directory is excluded from the workspace. With the root manifest's `[patch.crates-io]` entry,
craft-pdf's `svg` feature builds against this copy. Cargo ignores a dependency's patches, so a
consuming workspace adds its own entry:

```toml
[patch.crates-io]
hayro-svg = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
```

## Tests

The package has no tests of its own. craft-pdf's `svg::tests` (feature `svg`) exercise every patch
through `craft_pdf::svg::page_to_svg`. No workflow runs clippy on this copy.

Cargo writes to `target/` in this directory, which the root `.gitignore` excludes.
