# Local copies of four jxl-oxide crates

`jxl-color` 0.11.0, `jxl-frame` 0.13.3, `jxl-render` 0.12.4 and `jxl-oxide` 0.12.6 are the crates.io
packages (MIT OR Apache-2.0) with the local patches listed below. `.cargo_vcs_info.json` in each
directory names the commit of [tirr-c/jxl-oxide](https://github.com/tirr-c/jxl-oxide) it was packaged
from. The other crates of the decoder come from crates.io.

Every file is byte for byte the file in the `.crate` archive, except `SOURCE.json`, the patched files
and the new file `jxl-frame/src/data/tests.rs`. `SOURCE.json` records the hash of the `.crate`
download (`source_archive_sha256`) and, for every file, the hash in the package (`source_sha256`) and
the hash here (`sha256`). `local_patches` describes each local change. No file of a package is left
out.

## Local changes

`AllocTracker` holds the memory limit a caller gives the decoder. The published crates allocate the
buffers below without recording them in it.

| File | Change |
|---|---|
| `jxl-color/src/icc.rs`, `src/icc/decode.rs`, `src/error.rs` | The new functions `read_icc_with_tracker` and `decode_icc_with_tracker` record the encoded profile, the decoded profile and the reordered copies made while decoding. The decoder checks tag offsets and sizes, command lengths and predictor strides before narrowing them. The output must match its declared size even when the stream ends in the tag section. `Error` has the new variant `Buffer`. `read_icc` and `decode_icc` keep their signatures and record nothing. |
| `jxl-color/src/icc/parse.rs` | ICC parsing validates every tag range up front and iterates over the borrowed tag list without allocating. Tag lists and tag ranges that exceed the profile size return the existing parse errors, including when their ends exceed 32 bits. |
| `jxl-color/src/convert.rs` | The new function `ColorEncodingWithProfile::with_icc_and_tracker` records the copy it makes of a profile that enum values cannot describe. `with_icc` keeps its signature and records nothing. |
| `jxl-render/src/lib.rs` | The render context records its copy of the embedded or requested profile until the next successful request for a color encoding. A failed profile request preserves the current encoding and its charge. The copy made for a color transform counts while the transform is built. The builder substitutes sRGB or gray sRGB for a malformed embedded profile. |
| `jxl-oxide/src/lib.rs` | `UninitializedJxlImage::try_init` reads the profile with the builder's tracker, and `JxlImage` holds the record of the decoded profile. `JxlImage::request_icc` delegates to the tracked render context method. |
| `jxl-frame/src/data/spline.rs`, `patch.rs`, `lf_global.rs`, `mod.rs` | Splines, start points, control points, patch references, patch targets and blend modes grow as entries are decoded, up to their declared counts. Each allocation is fallible and is recorded before it is attempted, including growth of the list of records. `Splines::parse` and `Patches::parse` accept an optional tracker in an additional context form. The published forms parse without tracking. The limits on the number of features use the 64-bit pixel count of the frame. A patch count, width or height that does not fit in 32 bits is an error. |
| `jxl-frame/src/lib.rs`, `src/error.rs` | For a single-entry TOC, if the next parse hits the same memory limit, it returns the memory error instead of `HadError`. This includes allocation failures reported by modular or VarDCT decoding. The return type of `Frame::pass_group_bitstream` names its elided lifetime, which the `mismatched_lifetime_syntaxes` lint asks for. |
| `jxl-frame/src/data/spline.rs` | Each control point coordinate must be less than 2^23 in magnitude, as in libjxl. |
| `jxl-frame/src/data/spline.rs`, `lf_global.rs` | The estimated area of the splines saturates where it overflowed, and a spline without color counts like one of the faintest color, as in libjxl. |
| `jxl-render/src/features/spline.rs`, `mod.rs` | The points and the samples of a spline are recorded. A curve allows at most `floor(2 × length) + 16` samples. It can exceed that limit when a one-pixel step is lost to rounding. |
| `jxl-render/src/features/noise.rs` | The list of noise groups and the list of convolution jobs are recorded. |
| `jxl-render/src/state.rs`, `image.rs`, `error.rs` | Every reader of a frame that ran out of memory gets a memory error. Only the first one did, and later ones got `FailedReference` or `IncompleteFrame`. A frame that fails while it is blended keeps the failure too. It stayed in the state `Rendering`, and the next reader waited for it without end. |
| `jxl-render/src/util.rs`, `modular.rs`, `vardct/mod.rs`, `jxl-frame/src/lib.rs` | An LF group or a pass group whose data is incomplete returns a memory error. It was ignored like the other errors of incomplete data. When several groups of a frame fail, the error of another group no longer replaces a memory error. |
| `jxl-color/src/tf/pq.rs` | The tests of the PQ transfer function check their samples. Their lists were empty. |

Code comments label the changes `Craft patch`. Every change here updates this table and `SOURCE.json`
in the same commit.

## Using them

The directories are excluded from the workspace. With the root manifest's `[patch.crates-io]`
entries, every crate here that depends on jxl-oxide 0.12 builds against these copies. Cargo ignores a
dependency's patches, so a consuming workspace adds its own entries, all four at the same revision:

```toml
[patch.crates-io]
jxl-color = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
jxl-frame = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
jxl-oxide = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
jxl-render = { git = "https://github.com/storytold/craft-libs", rev = "<rev>" }
```

The patched `jxl-oxide` does not build with the published `jxl-color`.

## Tests

`bash scripts/test-jxl-decoder.sh` runs the unit tests of the four crates against each other. The
"JPEG XL decoder unit tests" job in `.github/workflows/jxl.yml` runs that script. No workflow
runs clippy on these copies. `crates/jxl/tests/profile_limit.rs`, which runs with the workspace's
tests on targets that support encoding, tests the change in `jxl-oxide` through the patch entries.
