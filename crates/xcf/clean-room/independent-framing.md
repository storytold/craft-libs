# Independent XCF tile framing derivation

This record describes the isolated implementation session before integration.

I used the published [GIMP XCF format specification](https://developer.gimp.org/core/standards/xcf/) and Rust's standard library. I also received the helper signature, the expected caller validations, and the repository's general Rust constraints. During this derivation I did not inspect a checkout, implementation, PR, discussion, existing tests or fixtures, implementation search results, or linked source. All test bytes were generated for these tests.

The isolated workspace and toolchain were checked at 2026-12-17 17:19:14 UTC after reading the specification. The first standalone run completed at 2026-12-17 17:20:37 UTC with seven tests. The coverage follow-up began at 2026-12-17 17:22:03 UTC, and the final standalone run completed at 2026-12-17 17:22:14 UTC with ten tests. These times came from the host UTC clock.

## Format rules and derivation

| Specification section | Derivation |
| --- | --- |
| XCF file and Basic data types | Parse absolute byte offsets as 4- or 8-byte big-endian unsigned values, with checked conversion to the platform's slice index type. A general structure order is unspecified, so either header can precede or follow the tile data. |
| Pixel data: Hierarchy and Levels | The active level occupies two 4-byte dimension fields, the expected number of pointer-width tile entries, and a zero entry of the same width. Use checked arithmetic and a slice lookup to bound the entire table, verify the exact terminator position, and reject overlap between the known hierarchy and active-level extents. |
| Pixel data: Tiles | Tiles within the level form an uninterrupted sequence in pointer order. The first tile identifies the containing gap between the known headers or file boundaries. Subsequent pointers must increase strictly and stay within that gap. Each next pointer ends the preceding frame. |
| Tile data organization | The level supplies no final encoded length. The first known header after the tile sequence, or EOF, is an exclusive upper bound for the last frame. Compression-specific code must determine how much of that frame it consumes. |

The caller supplies the validated tile count and the known hierarchy extent through the active-level pointer. Dummy hierarchy entries, other document structures and offsets outside this contract may be unknown, so the final frame can include bytes beyond the encoded tile. The helper checks the two supplied or derived header extents, and cannot establish the location of an unknown structure. The caller still owns validation of dimensions and compression-specific framing. Allocation grows fallibly as validated entries are encountered, with one range per tile slot of the file-backed table. Cancellation is checked before parsing and during range construction.

## Synthetic verification

The fixtures use an opaque byte fill and add only the active-level fields needed to exercise the framing contract. Across each pointer width, they permute the two headers and the tile sequence in all six possible physical orders. Other cases cover exact header adjacency, a one-byte final frame, pointers in headers, attempts to cross a header, duplicates and descending offsets, null and out-of-bounds offsets, a wide offset, header overlap, truncated tables, arithmetic overflow, a nonzero terminator, and cancellation at entry and during scanning.

The follow-up reconstructs the full raster of an original 67-by-3 grayscale sample image from two adjacent tile frames, includes the partial-width edge, and proves that a missing final raw sample cannot be read through the following hierarchy header. It also verifies that bytes resembling dummy pointers after the caller-supplied hierarchy extent do not determine tile boundaries, and that a caller count both below and above the actual count is rejected. The disposable standalone harness supplied only the crate error contract. Rust 1.99.0 compiled it with `rustc --edition 2024 --test -D warnings`. All ten tests passed, and `rustfmt --edition 2024 --check tile_framing.rs` passed. Repository integration and corpus tests were outside this isolated session.

SHA-256 of the verified Rust files:

- `tile_framing.rs` — `FCF79B45096C46CF994EBB15EFA7A5F5502B246E17391296FEF2A31FF8CF796A`
- `tile_framing/tests.rs` — `A39543D1281886A5F48D55A34375E0DAD848E911C357A03BC69FC9DF1C1078D0`

## Raw XCF integration fixture provenance

I derived this original fixture from the [GIMP XCF format specification](https://developer.gimp.org/core/standards/xcf/) and the supplied test-call interface for `Xcf::parse` and `Xcf::hierarchy`. I did not inspect repository files, implementations, existing tests, or existing fixture bytes.

The XCF header, image properties, layer, hierarchy, and first level sections establish the records and their pointers. The “PROP_COMPRESSION” and “Uncompressed tile data” sections establish the raw grayscale bytes. The fixture writes a complete version-zero grayscale image with one layer and one 3×2 tile. The tile begins after the hierarchy's level pointer list and ends where the active level table begins. The complete case expects six normalized samples. The short case rebuilds the file with five samples and adjusts the active-level pointer so a decoder that crosses into metadata can still read a sixth byte. The expected outcome is a hierarchy decode error.

The initial fixture was recorded at 2026-12-17 17:23:20 UTC using the host clock. `rustfmt --edition 2024 --check raw_integration.rs` passed. Compilation and execution require the receiving crate and were left to integration.

At 2026-12-17 17:24:17 UTC I removed the empty path offset list from the version-zero fixture. The specification's general Header table includes a list of pointers to vectors structures. Version history and Vector paths date those structures to version 18 and describe older paths as image properties. The layer pointer and the layer and channel list terminators now follow the image properties. Formatting passed on the revised fixture.

SHA-256 of `raw_integration.rs` is `8F938E5238D6BB2D5139D8008BC44D2A7CCE1D3AA66A8788C1606F40EE7929D4`.
