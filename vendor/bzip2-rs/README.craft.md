# Craft bzip2-rs adapter

Production modules are copied from crates.io `bzip2-rs` 0.1.2 (MIT OR Apache-2.0).
`SOURCE.json` records the hash of the `.crate` download and, for every file here except itself and this
README, the hash in the package (`source_sha256`, `null` for a new file) and the hash here (`sha256`).
The patched files are `Cargo.toml`, `rustfmt.toml`, `src/bitreader.rs`, `src/block/mod.rs`,
`src/decoder/mod.rs`, `src/decoder/reader.rs` and `src/lib.rs`. `src/decoder/slice.rs` and the files
in `tests/fixtures` are new.
Both upstream licence texts and its README are retained. Upstream test sample files
and development dependencies are not bundled. The block tests and executable low-level decoder example use original deterministic
fixtures under `tests/fixtures`, with generation instructions and hashes there.
The streaming decoder tests also use a small generated stream, and the archive
regression inputs live in craft-zip. The obsolete optional tinyvec
`nightly_const_generics` feature mapping is omitted; default dependencies and
features are unchanged.

`decoder/slice.rs` adds a `Read` adapter over
an already-borrowed input slice. It drives the existing block parser directly, avoiding
`Decoder`'s private compressed-byte buffer which incorrectly assumes compressed blocks
fit their nominal uncompressed size. It does not add a guessed expansion allowance.
`decoder/mod.rs` reports EOF as soon as it consumes the stream footer and discards
compressed bytes after each completed data block.
`bitreader.rs` uses `u64::MAX` in place of the deprecated `u64::max_value()`.

The adapter preserves the first-stream boundary and existing per-block CRC checks.
Upstream's stream-footer combined CRC is read but not checked (`block/mod.rs`); this
patch does not change that existing behavior. ZIP independently checks its own CRC and
recorded decoded size. The caller still enforces its output cap in fixed-size chunks.
The existing bounded block scratch is retained, with no whole expanded-block buffer
and no copy of the compressed input. No unsafe code, native backend or new runtime
dependency is introduced.

The direct path dependency in craft-zip is deliberate: consumers of a Git dependency
do not inherit this workspace's Cargo patch table.

`rustfmt.toml` makes `cargo fmt --all` use rustfmt's defaults for this crate
instead of the workspace's formatting settings.
