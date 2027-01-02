# Local usvg 0.48.1 copy

This is the crates.io usvg 0.48.1 package (Apache-2.0 OR MIT) with the local patches listed below.
`.cargo_vcs_info.json` names the commit it was packaged from,
`68b14c4c3bccdb60344c777406486b54c36ec1a4`, in
[linebender/resvg](https://github.com/linebender/resvg/tree/68b14c4c3bccdb60344c777406486b54c36ec1a4/crates/usvg).

The patched files are `src/lib.rs`, `src/main.rs`, `src/parser/converter.rs`, `src/parser/mod.rs`,
`src/parser/clippath.rs`, `src/parser/filter.rs`, `src/parser/mask.rs`, `src/parser/options.rs`,
`src/parser/paint_server.rs`, `src/parser/style.rs`, `src/parser/switch.rs`,
`src/parser/units.rs`, `src/parser/use_node.rs`, `src/parser/svgtree/mod.rs`, `src/parser/svgtree/names.rs`, `src/parser/svgtree/parse.rs`,
`src/parser/svgtree/text.rs`, `src/text/layout.rs`, `src/tree/filter.rs`, `src/tree/mod.rs`,
`src/writer.rs`, `docs/spec.adoc`, `Cargo.toml` and `Cargo.lock`. `src/tree/unique.rs`,
`src/parser/svgtree/loops.rs`, `src/parser/svgtree/styles.rs` and `src/craft_tests.rs` are new.
The last holds the tests of the patches, except those in `loops.rs` and `styles.rs`.

Every file here except this one, `SOURCE.json`, the patched files and the new ones is byte for byte
the file in the `.crate` archive. `SOURCE.json` records the hash of the `.crate` download
(`source_archive_sha256`) and, for every file of the package, the hash in the package
(`source_sha256`) and the hash here (`sha256`). `local_patches` describes each local change. No file
of the package is left out.

## Local changes

| File | Change |
|---|---|
| `src/tree/mod.rs`, `src/tree/unique.rs`, `src/parser/converter.rs` | The lists behind `Tree::linear_gradients`, `radial_gradients`, `patterns`, `clip_paths`, `masks` and `filters` are built through a hash set of addresses, where each resource was compared with every one listed before it. The content of a pattern, clip path, mask or filter that many shapes share is read once for each list, where it was read again for every shape. The lists and their order are the same. Code comments label the change `Craft patch (lists of resources)`. |
| `src/parser/options.rs`, `src/parser/mod.rs`, `src/parser/svgtree/mod.rs`, `src/parser/svgtree/parse.rs`, `src/main.rs` | The new field `Options::max_elements` sets the most elements a drawing may have, those that `use` elements copy included. Its default is the 1,000,000 that was fixed before. An SVG image in the drawing gets the same number. Code comments label the change `Craft patch (limit of a drawing)`. |
| `src/parser/converter.rs`, `src/parser/paint_server.rs`, `src/parser/filter.rs`, `src/parser/switch.rs`, `src/parser/options.rs`, `src/parser/mod.rs`, `src/parser/svgtree/mod.rs`, `src/tree/mod.rs`, `src/writer.rs` | `Options::max_elements` is also the most elements that are converted. The content of a pattern, clip path, mask, filter or marker counts each time it is converted or copied for a shape or a viewport, where only the elements of the drawing were counted. A drawing with more gives `Error::ElementsLimitReached`. An element that is converted once counts once, so a drawing within the limit without such copies is read as before. A definition whose content draws nothing is converted again for each shape that uses it, and its content counts each time. The stops of a gradient element are read once and shared by all gradients that use them, where each gradient had a copy. Code comments label the change `Craft patch (limit of a drawing)`. |
| `src/parser/options.rs`, `src/parser/mod.rs`, `src/parser/converter.rs`, `src/parser/svgtree/mod.rs`, `src/parser/svgtree/parse.rs`, `src/tree/mod.rs`, `Cargo.toml`, `Cargo.lock` | The new field `Options::max_style_parts` sets the most rules and declarations the style sheets of a drawing keep together, each declaration counted once for every selector of its rule. Its default is the 4,000,000 that `vendor/simplecss` keeps. An SVG image in the drawing gets the same number. The new method `Tree::styles_truncated` tells whether rules are missing. simplecss is taken from `../simplecss`, because the crates.io package has no such limit. Code comments label the change `Craft patch (limit of a drawing)`. |
| `src/parser/svgtree/styles.rs`, `src/parser/svgtree/mod.rs`, `src/parser/svgtree/parse.rs`, `src/parser/svgtree/text.rs` | An element is matched only with the style sheet rules that `StyleSheet::index` of `vendor/simplecss` finds for it, where it was matched with every rule. The rules of an element are found once, also when `use` elements copy it many times, as long as no more than 4,000,000 are kept for this over the drawing. When several rules have the same selector, the declarations that others of them override are left out before. The styles are the same. Code comments label the change `Craft patch (work on styles)`. |
| `src/text/layout.rs` | When two fonts draw the same text with different clusters or numbers of glyphs, their glyphs are merged by pieces of text that both draw with whole clusters. This applies to a `tspan` in another font and to fallback fonts. Before, the length of a cluster in bytes was taken as a number of glyphs, so a compound emoji or an accented letter in a `tspan` could end in a panic, or lose or repeat glyphs next to it, and a fallback font with another number of glyphs was not used. The search skips a character only when the resolver gives no font or gives one already tried, and retries the same character if a new font fails to load. It continues with later missing characters and ends after 16 skipped ones. A fallback that gives no glyphs leaves the current glyphs in place. When both fonts lack a mark after a letter and accent that they draw as one glyph, the text is shaped once more to find the character that each glyph starts at, and the fallback gives the marks that it has. Code comments label the change `Craft patch (glyphs of several fonts)`. |
| `src/parser/svgtree/loops.rs`, `src/parser/mod.rs`, `src/parser/svgtree/mod.rs`, `src/parser/svgtree/names.rs`, `src/parser/svgtree/parse.rs`, `src/parser/style.rs` | A chain of `href` links ends where it repeats an element, where a chain that led into a loop never ended. A loop of clip paths, masks, patterns, filters, markers and `feImage` elements of any length and mix is cut at the reference that closes it, where only a loop of one or two of the same kind was cut and others overflowed the stack. An inherited paint or marker is cut only at the element in the loop. This is what upstream does since [#1218](https://github.com/linebender/resvg/pull/1218), [#1225](https://github.com/linebender/resvg/pull/1225) and [#1271](https://github.com/linebender/resvg/pull/1271), except where the search there differs from the conversion. Here a reference counts only at an element that is converted and reads it: an element with failed conditions, the other children of a `switch`, the paint of a group, the marker of a hidden shape, the paint and markers of a shape without a size or a line, and the paint of a part of a text that has no characters of its own or is not displayed do not count. The paint of a part that sets a `text-decoration` always counts. The content of a mask, pattern, filter or marker whose own size is zero or negative does not count, because the conversion ends before it. The content of a `tspan`, a `textPath` or a `symbol` that a `use` draws counts also when that element has `display="none"`, because it is still converted. The references of all elements are read in one walk that carries the inherited paint, visibility and markers down, and elements inside one another share them, so the work grows with the size of the drawing also when `feImage` elements name nested groups. Upstream reads the content of each such group again. Code comments label the change `Craft patch (loops of references)`. |
| `src/parser/filter.rs`, `src/tree/filter.rs`, `src/writer.rs`, `docs/spec.adoc` | With `primitiveUnits="objectBoundingBox"`, each of `x`, `y`, `width` and `height` that a filter primitive has is a part of the object's bounding box. Before, `feFlood` and `feImage` took a missing one from the object's box, and the other primitives took parts of the filter region. In both units, each one that a primitive lacks comes from the union of the subregions of the results it reads, or from the filter region when it reads a standard input or nothing, and for `feTile`. Before, it came from the filter region for every primitive. A primitive whose subregion has no area is a transparent `feFlood` that covers the filter region, where it and all primitives after it were left out. An `feTile` of a result with no area in the filter region is such a flood too, because `resvg` clears the whole filter for it. The writer always writes the subregion of a primitive, and the documents say so. Code comments label the change `Craft patch (default subregion)`. |
| `src/parser/filter.rs`, `src/tree/filter.rs` | An `feConvolveMatrix` whose `order` has a product over 32 bits gives a transparent result. Before, reading it panicked in a debug build, and a release build kept a matrix without values. Code comments label the change `Craft patch (order of a convolution)`. |
| `src/parser/converter.rs`, `src/parser/units.rs`, `src/parser/paint_server.rs`, `src/parser/clippath.rs`, `src/parser/mask.rs`, `src/parser/filter.rs` | A gradient, pattern, clip path, mask or filter with percentages in user space is converted once for each size of viewport that elements use it in. Before, elements in all viewports got the lengths of the first. The first one keeps the id of its element, and the others get new ids. A new id is not the id of any element of the drawing, where only the ids of definitions and images were left out before. One without percentages is shared as before. Code comments label the change `Craft patch (shared definitions in several viewports)`. |
| `src/writer.rs` | The input of an `feDiffuseLighting` and an `feSpecularLighting` is written. Before, it was left out, so a drawing read again lit the result of the primitive before it. Code comments label the change `Craft patch (lighting input)`. |
| `src/main.rs` | The command line fails when `--stylesheet` or `--resources-dir` has no value, where it went on without the option. Code comments label the change `Craft patch (options without a value)`. |
| `src/parser/use_node.rs` | A percentage in a `symbol` is of its `viewBox`, or of its size without one, where it was always of the size of the `use` element. That size is taken once, in the viewport around the `use` element, and the symbol's own `width` and `height` count where the `use` element has none. The size of a `use` element that shows an `svg` is not given to the `svg` elements inside that one. A nested `svg` with one of `width` and `height` is clipped, with the other as 100%. A `symbol` or a nested `svg` with a side of 0 shows nothing, where its content was drawn without scale. A negative `width` or `height` of a `use`, `symbol` or nested `svg` element is read as `auto`. Code comments label the change `` Craft patch (viewports of `use` elements) ``. |
| `src/parser/units.rs`, `src/parser/options.rs` | The font sizes `xx-small` to `xx-large` are the parts of `Options::font_size` in the table of CSS Fonts 4, where they were powers of 1.2 of the parent's size. `font-size` also takes `xxx-large`, and the names in any case. Code comments label the change `Craft patch (named font sizes)`. |

`Options::max_elements`, `Options::max_style_parts` and `Tree::styles_truncated` are not in the
crates.io package, so a crate that uses one of them builds only with the entry below. The method
`Options::style_parts_limit` returns `max_style_parts` for a crate that has to build without the entry
too: a trait of its own with a method of the same name answers there. craft-svg reads it this way. Code that makes `Options` with a struct expression has to end it with
`..Options::default()`.

Every change here updates this table and `SOURCE.json` in the same commit.

## Using it

The directory is excluded from the workspace. With the root manifest's `[patch.crates-io]` entry,
every crate here that depends on usvg 0.48, directly or through `resvg`, builds against this copy.
Cargo ignores a dependency's patches, so a consuming workspace adds its own entry:

```toml
[patch.crates-io]
usvg = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
```

The entry applies to usvg 0.48 only. A dependency on another usvg version still resolves to
crates.io. `vendor/krilla-svg`, which craft-pdf draws SVG with, uses 0.48 and so this copy.

## Tests

The package leaves out upstream's `tests` directory, so `src/craft_tests.rs`, `loops.rs` and
`styles.rs` hold the only tests here. No workflow runs them or clippy on this copy. Run them from this directory:

```sh
cargo test --locked
cargo check --locked --no-default-features
```

Cargo writes to `target/` in this directory, which the root `.gitignore` excludes.
