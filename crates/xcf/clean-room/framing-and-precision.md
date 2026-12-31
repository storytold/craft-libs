# XCF first-level framing and source precision

## Inputs and source log

This record covers the records-stage integration on 2026-12-12. It makes no
claim about the reading history of earlier authors. The earlier exposure
and unresolved evidence are recorded in [PROVENANCE.md](../PROVENANCE.md).

- 10:13 UTC, local repository rules and [Craft clean-room standard](https://raw.githubusercontent.com/storytold/craft-contrib/main/standards/clean-room.md).
  Checked the permitted sources and fixture rules.
- 10:13–10:14 UTC, local [craft-libs #3247 baseline](https://github.com/storytold/craft-libs/tree/be34168ef1bca7582d9bbc4e9161b4a77534ba8a/crates/xcf).
  Used its `src/tile_framing.rs` and tests, `Precision::from_header`,
  `source_precision`, sample accessors, visitor and float conversion paths.
  That baseline records the independent #7169 framing work. Existing #3248
  signatures, generic records and synthetic tests supplied compatibility
  requirements. Test expectations do not establish format facts.
- 10:14 UTC, [public XCF format description](https://developer.gimp.org/core/standards/xcf/),
  online edition consulted on that date. Searched in sequence for “dummy”,
  “level structure” and “coverage”. The first two returned the sections
  below. The third had no match. No implementation source was consulted
  for the format rules.
- 10:15 UTC, [Craft testing standard](https://raw.githubusercontent.com/storytold/craft-contrib/main/standards/testing.md).
  Checked the rules for retaining existing coverage when the contract changes.
- 10:22 UTC, checked the existing synthetic #3249 case
  `raw_tile_suffix_does_not_define_framing_for_the_next_primary_tile`
  for consistency of the raw-span policy across the two stages.

## Framing

“Pixel data: Tiles” requires a contiguous row-major stream for a level.
“The hierarchy structure” and “Levels” specify two terminated pointer lists
and the dimensions associated with each. The range reader uses the ordered
tile starts as boundaries. The final tile is bounded by the next known
structure or the file end. The header, complete owner record, hierarchy
pointer list and primary table cannot supply tile bytes. A stream cannot
cross an owner record. A tile may abut it on either side. Both public
pixel paths use this framing.

“Pixel data: Levels of detail hierarchy” describes unused levels with
successively halved dimensions, rounded down. “Levels” gives a 32-bit
null field for a dummy even with wide file pointers. The following are
reader policies for ambiguous or inconsistent input.

- Scan at most 32 level pointers plus the terminator. An addressable dummy
  contributes a boundary only when both dimensions and the null field
  match. No pixels are read from it.
- Ignore candidates overlapping the primary table, hierarchy or owner
  record. A candidate that begins inside a complete raw tile after its
  first byte is also ignored when the next primary pointer fixes the
  exact tile length. A matching pattern at the end of that tile can
  extend across the next tile start without establishing a boundary.
- Bound each intersected tile at the start of a corroborated dummy. A
  dummy crossing a tile start must also bound the preceding tile. A short
  payload then fails decoding. Earlier complete tiles may have been delivered.
- A zero first pointer yields explicitly synthesized zero tiles only in
  the source visitor. The legacy float API requires stored tiles.

## Precision and transfer

The [#3247 evidence](https://github.com/storytold/craft-libs/blob/be34168ef1bca7582d9bbc4e9161b4a77534ba8a/crates/xcf/PROVENANCE.md)
records version 12 code 675 for perceptual F32. This integration inherits
that exact pair and rejects the wider, unverified mappings. It performed
no new corpus measurements. “Tile data organization” describes the
historical byte-order issue for versions 7 through 11. #3247 also offers
an explicit choice for development versions 4 through 6 as reader policy.

“Channel”, “Layer” and “Layer mask” describe roles and sample layout.
They do not establish a comprehensive transfer mapping for those roles.
The visitor reports the image header unchanged, including `storage.linear`,
and sets `transfer_is_assumed` on every channel, selection, mask and
floating layer. Neither a structurally valid attachment nor an empty
selection marker establishes a sample curve. No transfer conversion is
performed. Typed text remains outside this work.

## Checks and limits

All added cases are original in-memory byte sequences built with this
crate’s synthetic writers and released under the workspace licence.
`src/tile_framing/tests.rs` covers both pointer widths, ordering,
overlap, termination, cancellation and a dummy spanning two tile frames.
`src/samples/tests.rs` exercises owner-record adjacency, complete and
truncated dummy headers, raw sample identity, budget and cancellation
behavior, and the supported and rejected version/code pairs on saved
channels and selections. The role tests check uncertainty even when a
valid target exists. These are reader-contract tests. They do not qualify
further precision codes or any role-specific transfer interpretation.
