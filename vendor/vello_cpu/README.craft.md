# Local vello_cpu 0.0.8 copy

This is the crates.io vello_cpu 0.0.8 package (Apache-2.0 OR MIT) with the local patches listed below.
`.cargo_vcs_info.json` names the commit it was packaged from, `875f324f21da93019cae9e8e61d4abfd69893206`, in
[linebender/vello](https://github.com/linebender/vello/tree/875f324f21da93019cae9e8e61d4abfd69893206/sparse_strips/vello_cpu).

The patched files are `src/render.rs`, `src/dispatch/mod.rs`, `src/dispatch/single_threaded.rs`, `src/fine/mod.rs`,
`src/fine/lowp/mod.rs`, `src/fine/highp/mod.rs` and `CHANGELOG.md`.

Every other file here except this one, `SOURCE.json` and the marker `.cargo-ok` is byte for byte the file in the
`.crate` archive. `SOURCE.json` records the hash of the `.crate` download (`source_archive_sha256`) and, for every file,
the hash in the package (`source_sha256`) and the hash here (`sha256`). No file of the package is left out.

## Local changes

| File | Change |
|---|---|
| `src/render.rs`, `src/dispatch/mod.rs`, `src/dispatch/single_threaded.rs`, `src/fine/mod.rs`, `src/fine/lowp/mod.rs`, `src/fine/highp/mod.rs` | `RenderContext::start_knockout_group` and `RenderContext::set_alpha_is_shape` draw knockout groups. With worker threads the group stays a regular layer |
| `src/render.rs`, `src/dispatch/mod.rs`, `src/dispatch/single_threaded.rs` | A scene keeps a limited number of coverage values. Later paths are left out, and the scene tells that they were |
| `CHANGELOG.md` | Links to the changelogs of other crates have their full address |
