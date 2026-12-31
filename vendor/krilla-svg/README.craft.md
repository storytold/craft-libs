# Local krilla-svg 0.8.1 copy

This is the crates.io krilla-svg 0.8.1 package (MIT OR Apache-2.0), upstream commit
`3ffdf0588cf98050aad6edba51ca70162e1fb5b5` in
[LaurenzV/krilla](https://github.com/LaurenzV/krilla/tree/3ffdf0588cf98050aad6edba51ca70162e1fb5b5/crates/krilla-svg),
with the local changes listed below. The registry's bookkeeping files, `Cargo.lock`, the original
manifest and the example, whose drawing is not in the package, are left out. The package has no license files; the texts of the Krilla repository are in
`../../licenses/pdf-writer`.

Every other file here except this one, `SOURCE.json`, `rustfmt.toml` and the files in the table below
is byte for byte the file in the `.crate` archive. `rustfmt.toml` keeps the workspace's
`cargo fmt --all` from changing them. `SOURCE.json` records the hash of the `.crate` download (`crate_sha256`) and, for
every file kept, the hash in the package (`upstream_sha256`) and the hash here (`sha256`).

## Local changes

| File | Change |
|---|---|
| `src/text.rs`, `src/lib.rs` | A font that the database names by file (`Source::File`) is read into memory once for all faces of a collection. These files share a 512 MiB read limit per drawing. `draw_svg` returns `None` if a file can't be read within the limit or contains invalid font data. Already mapped fonts (`Source::SharedFile`) and in-memory fonts (`Source::Binary`) are used as is. Code comments label the change `Craft patch (font data)`. |
| `Cargo.toml` | usvg and resvg are 0.48.1, where they were 0.47.0, and fontdb is 0.24.0, the version of that usvg, where it was 0.23.0. The example is not a target. The PDF writer reads SVG with the usvg that craft-svg uses, `vendor/usvg` in this workspace. |

Every change here updates this table and `SOURCE.json` in the same commit.

## Using it

The directory is excluded from the workspace. craft-pdf depends on it by path, so a project that takes
craft-pdf by git gets this copy without an entry in its own `[patch.crates-io]`. The entries for
`krilla`, `usvg` and `simplecss` still have to be there: without them this copy uses the crates.io
packages. `crates/pdf/README.md` and `vendor/usvg/README.craft.md` describe them.

The usvg and resvg versions here are the ones in `crates/svg/Cargo.toml`. A change of one needs the
same change of the other.

## Tests

The package has no tests. `crates/pdf/tests/svg_writing.rs` and the tests in
`crates/pdf/src/write/svg.rs` draw and parse through this copy:

```sh
cargo test -p craft-pdf --features write-svg --lib svg
```
