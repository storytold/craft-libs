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
| `jxl-color/src/icc.rs`, `src/icc/decode.rs`, `src/error.rs` | The new functions `read_icc_with_tracker` and `decode_icc_with_tracker` record the encoded profile, the decoded profile and the reordered copies made while decoding. A profile stops at its declared size, where it could grow past it before the final check. `Error` has the new variant `Buffer`. `read_icc` and `decode_icc` keep their signatures and record nothing. |
| `jxl-color/src/icc/parse.rs` | ICC parsing validates every tag range up front and iterates over the borrowed tag list without allocating. Tag lists and tag ranges that exceed the profile size return the existing parse errors, including when their ends exceed 32 bits. |
| `jxl-color/src/convert.rs` | The new function `ColorEncodingWithProfile::with_icc_and_tracker` records the copy it makes of a profile that enum values cannot describe. `with_icc` keeps its signature and records nothing. |
| `jxl-render/src/lib.rs` | The render context records its copy of the embedded profile until another color encoding is requested, and the copy made for a color transform while the transform is built. |
| `jxl-oxide/src/lib.rs` | `UninitializedJxlImage::try_init` reads the profile with the tracker of the builder, and `JxlImage` holds the record of the decoded profile. |
| `jxl-frame/src/data/spline.rs`, `patch.rs`, `lf_global.rs`, `mod.rs` | Splines, start points, control points, patch references, patch targets and blend modes grow as entries are decoded, up to their declared counts. Each allocation is fallible and is recorded before it is attempted, including growth of the list of records. `Splines::parse` and `Patches::parse` take the tracker as the last part of their context. The limits on their number use the 64-bit pixel count of the frame, and a patch count that does not fit in 32 bits is an error. |
| `jxl-frame/src/lib.rs`, `src/error.rs` | For a single-entry TOC, if the next parse hits the same memory limit, it returns the memory error instead of `HadError`. This includes allocation failures reported by modular or VarDCT decoding. |
| `jxl-frame/src/data/spline.rs` | A control point 2^23 pixels or more from the origin is an error, as in libjxl. |
| `jxl-frame/src/data/spline.rs`, `lf_global.rs` | The estimated area of the splines saturates where it overflowed, and a spline without color counts like one of the faintest color, as in libjxl. |
| `jxl-render/src/features/spline.rs`, `mod.rs` | The points and the samples of a spline are recorded. A curve with more samples than twice its length is an error. This happens when the coordinates are so large that a step of one pixel is lost to rounding. |
| `jxl-render/src/features/noise.rs` | The list of noise groups and the list of convolution jobs are recorded. |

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

`bash scripts/test-jxl-decoder.sh` runs the unit tests of the four crates against each other. No
workflow runs that script or clippy on these copies. `crates/jxl/tests/profile_limit.rs`, which runs
with the workspace's tests on targets that support encoding, tests the change in `jxl-oxide` through
the patch entries.
