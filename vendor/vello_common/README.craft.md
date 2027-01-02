# Local vello_common 0.0.8 copy

This is the crates.io vello_common 0.0.8 package (Apache-2.0 OR MIT) with the local patches listed below.
`.cargo_vcs_info.json` names the commit it was packaged from, `875f324f21da93019cae9e8e61d4abfd69893206`, in
[linebender/vello](https://github.com/linebender/vello/tree/875f324f21da93019cae9e8e61d4abfd69893206/sparse_strips/vello_common).

The patched files are `src/coarse.rs`, `src/flatten_simd.rs`, `src/pixmap.rs`, `src/strip_generator.rs` and
`CHANGELOG.md`.

Every other file here except this one, `SOURCE.json` and the marker `.cargo-ok` is byte for byte the file in the
`.crate` archive. `SOURCE.json` records the hash of the `.crate` download (`source_archive_sha256`) and, for every file,
the hash in the package (`source_sha256`) and the hash here (`sha256`). No file of the package is left out.

## Local changes

| File | Change |
|---|---|
| `src/coarse.rs` | `Wide::start_knockout_group` and `Wide::set_alpha_is_shape`, and the layer kinds and commands that keep the shape of an element apart from its opacity |
| `src/strip_generator.rs` | `covers_surface` tells whether the strips of a path cover a part of the surface. `room_for_path`, `room_for_path_within` and `room_for_paths_within` tell whether a scene has room for the coverage of more paths |
| `src/flatten_simd.rs` | The output of a flattened cubic stays within its buffer when rounding puts the last boundary past the end |
| `src/pixmap.rs` | A PNG whose palette ends inside a color is an error |
| `CHANGELOG.md` | Links to the changelogs of other crates have their full address |
