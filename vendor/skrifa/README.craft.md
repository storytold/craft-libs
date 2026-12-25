# Local skrifa 0.44.0 copy

This is the crates.io skrifa 0.44.0 package (MIT OR Apache-2.0) with the local patches listed below.
`.cargo_vcs_info.json` names the commit it was packaged from,
`b373cdbc6043a791fb23b3e0f413649458f5e63a`, in
[googlefonts/fontations](https://github.com/googlefonts/fontations/tree/b373cdbc6043a791fb23b3e0f413649458f5e63a/skrifa).

The patched file is `src/outline/autohint/metrics/blues.rs`.

Every file here except this one, `SOURCE.json` and the patched file is byte for byte the file in the
`.crate` archive.
`SOURCE.json` records the hash of the `.crate` download (`source_archive_sha256`) and, for every file
kept, the hash in the package (`source_sha256`) and the hash here (`sha256`). `local_patches`
describes each local change. No file of the package is left out.

## Local changes

| File | Change |
|---|---|
| `src/outline/autohint/metrics/blues.rs` | The automatic hinter's long blue-zone search (the top zone of Hebrew letters such as ב) walks a contour from the extremum's segment and returns to the segment's first point. After a point more than a quarter em from the extremum it went on with `continue` without checking for that point, so the walk could circle the contour forever, and egui's first hinted draw of such a letter in a TrueType face without hinting instructions never returned. The walk now stops there, as it already did after a steep step. This is [googlefonts/fontations d2d296e8](https://github.com/googlefonts/fontations/commit/d2d296e8d94ff5d3983c11293eb844fd66348e6e) ([#1980](https://github.com/googlefonts/fontations/pull/1980)), released in skrifa 0.46.0. Apart from its comment, the patched loop is the same as the loop in skrifa 0.47.0. The craft-ui-contract test `fonts::document::a_face_without_hinting_instructions_lays_out_a_tall_hebrew_letter` covers it. Code comments label the change `Craft patch (long blues exit)`. |

Every change here updates this table and `SOURCE.json` in the same commit.

## Using it

The directory is excluded from the workspace. With the root manifest's `[patch.crates-io]` entry,
every crate here that depends on skrifa 0.44, directly or through `epaint`, `glifo` or `usvg`, builds
against this copy. Cargo ignores a dependency's patches, so a consuming workspace adds its own entry:

```toml
[patch.crates-io]
skrifa = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
```

The entry applies to skrifa 0.44 only. A dependency on another skrifa version, such as 0.42 or 0.47,
still resolves to crates.io. `craft-font-instructions` also has a 0.47 copy with a name of its own, in
`vendor/craft-skrifa`.

## Tests

The package's own tests read fonts from the `font-test-data` crate. `Cargo.toml.orig` names it as a
dev-dependency, but the published `Cargo.toml` leaves it out, so the tests do not build from the
archive. The workspace's tests build against this copy through the patch
entry. No workflow runs clippy on this copy. Check that the copy builds on its own from this
directory:

```sh
cargo check --locked
```

Cargo writes to `target/` in this directory, which the root `.gitignore` excludes.
