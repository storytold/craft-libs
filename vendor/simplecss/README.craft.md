# Local simplecss 0.2.2 copy

This is the crates.io simplecss 0.2.2 package (MIT OR Apache-2.0) with the local patches listed below.
`.cargo_vcs_info.json` names the commit it was packaged from,
`6eacb39ca5c4c2390bfde374ed0651f0e35c9d8d`, in
[linebender/simplecss](https://github.com/linebender/simplecss/tree/6eacb39ca5c4c2390bfde374ed0651f0e35c9d8d).

The patched files are `src/lib.rs`, `src/selector.rs`, `src/stream.rs` and `tests/warnings.rs`.
`src/index.rs` and `src/craft_tests.rs` are new. The second holds the tests of the patches.

Every file here except this one, `SOURCE.json`, the patched files and the new ones is byte for byte
the file in the `.crate` archive. `SOURCE.json` records the hash of the `.crate` download
(`source_archive_sha256`) and, for every file of the package, the hash in the package
(`source_sha256`) and the hash here (`sha256`). `local_patches` describes each local change. No file
of the package is left out.

## Local changes

| File | Change |
|---|---|
| `src/lib.rs`, `src/stream.rs` | Long styles are read in time that grows with their length. Every value ends in a parse error, and an error works out its line and column by a walk from the start of the text. `StyleSheet::parse_more` and `DeclarationTokenizer`, which do not pass their errors on, now leave the position out. `Selector::parse` still logs it and `SelectorTokenizer` still returns it. Code comments label the change `Craft patch (errors without positions)`. |
| `src/lib.rs` | A sheet keeps at most 4,000,000 rules and declarations over all the texts it parses, each declaration counted once for every selector of its rule. The new method `StyleSheet::with_limit` makes a sheet that keeps another number. The first rule set that does not fit is left out whole and nothing after it is read. The new method `StyleSheet::truncated` then returns `true`, so a caller can tell that rules are missing. Code comments label the change `Craft patch (limit of a sheet)`. |
| `src/lib.rs`, `src/selector.rs` | `StyleSheet::parse_more` sorts the new rules and the ones that belong after the first of them, where it sorted the whole sheet for every text. A selector works out its specificity once, when it is parsed. The order is the same. When the number of rules differs from what the last call left, it sorts the whole sheet. A caller that changes `rules` and leaves their number as it was has to keep them in order of specificity. Code comments label the change `Craft patch (order of a sheet)`. |
| `src/selector.rs` | A run of comments in a selector is skipped in a loop, where each comment was one more nested call. Code comments label the change `Craft patch (runs of comments)`. |
| `src/selector.rs` | `Selector::matches` follows the `>` and `+` steps of a selector in a loop, where each step was one more nested call, and stops looking for an ancestor once no farther one can match, where it tried the rest of the selector again from every ancestor. What matches is the same. Code comments label the change `Craft patch (steps of a selector)`. |
| `src/index.rs`, `src/lib.rs`, `src/selector.rs` | The new method `StyleSheet::index` makes a `RuleIndex` of the rules, by one thing that each asks of the element it styles: the value of an attribute or a word in it (an id and a class among them), an attribute or a name. `RuleIndex::candidates` gives the rules that an element may match, so a caller need not try all of them. The types of a selector are `Eq` and `Hash`. Code comments label the change `Craft patch (index of a sheet)`. |
| `tests/warnings.rs` | The tests read the logged warnings themselves, so they work with any target folder and build target. The tests of the package start the example `parse` from a fixed path. A code comment labels the change `Craft patch (warnings read in the test)`. |

`StyleSheet` has private fields for the second and third change, so code outside the crate makes one
with `StyleSheet::new`, `StyleSheet::with_limit` or `StyleSheet::parse` and not with a struct
expression.

Every change here updates this table and `SOURCE.json` in the same commit.

## Using it

The directory is excluded from the workspace. With the root manifest's `[patch.crates-io]` entry,
every crate here that depends on simplecss 0.2, directly or through `usvg`, builds against this copy.
Cargo ignores a dependency's patches, so a consuming workspace adds its own entry:

```toml
[patch.crates-io]
simplecss = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
```

`StyleSheet::truncated`, `StyleSheet::with_limit` and `StyleSheet::index` are not in the crates.io
package, so a crate that calls one of them builds only with the entry.

## Tests

The `svg` part of `scripts/test-pdf-backends.sh` runs the two commands below on a copy of this
directory, and `pdf.yml` runs the script for a pull request that changes files here. No workflow runs
clippy on this copy. Run the commands from this directory:

```sh
cargo test --locked
cargo check --locked --no-default-features
```

Cargo writes to `target/` in this directory, which the root `.gitignore` excludes.
