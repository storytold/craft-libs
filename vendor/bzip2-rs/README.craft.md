# Craft bzip2-rs adapter

Production modules are copied from crates.io `bzip2-rs` 0.1.2 (MIT OR Apache-2.0).
`upstream-source.json` records the exact registry source hashes, before local edits.
Both upstream licence texts and its README are retained. Upstream test sample files
and development dependencies are not bundled; regression inputs live in craft-zip.

The only source extension is `decoder/slice.rs` and its export: a `Read` adapter over
an already-borrowed input slice. It drives the existing block parser directly, avoiding
`Decoder`'s private compressed-byte buffer which incorrectly assumes compressed blocks
fit their nominal uncompressed size. It does not add a guessed expansion allowance.

The adapter preserves the first-stream boundary and existing per-block CRC checks.
Upstream's stream-footer combined CRC is read but not checked (`block/mod.rs`); this
patch does not change that existing behavior. ZIP independently checks its own CRC and
recorded decoded size. The caller still enforces its output cap in fixed-size chunks.
The existing bounded block scratch is retained, with no whole expanded-block buffer
and no copy of the compressed input. No unsafe code, native backend or new runtime
dependency is introduced.

The direct path dependency in craft-zip is deliberate: consumers of a Git dependency
do not inherit this workspace's Cargo patch table.
