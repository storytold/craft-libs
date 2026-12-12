# First-level tile framing and zlib decoding

## Scope and process

The first-level table reader in [tile_framing.rs](../src/tile_framing.rs) was
already on this branch. I derived the constraints below from the public XCF
document before inspecting that proposed reader and its synthetic table tests.
I added an independent boundary test to [tile_framing/tests.rs](../src/tile_framing/tests.rs).

I wrote [zlib_tile.rs](../src/zlib_tile.rs) in a separate module before replacing
the previous zlib match arm mechanically. A declaration search exposed function
names, including test names. I did not inspect the previous decoder body or use
existing test bodies as design inputs. The existing tests remain in place.
No external implementation source, application observations, captured files or
historic review material informed this work. This record describes this pass
only. It makes no assertion about the origins of earlier work. Independent
maintainer review and sign-off remain outstanding.

## Public sources and derived constraints

- [XCF format documentation](https://developer.gimp.org/core/standards/xcf/)
  (version history through XCF 26), sections “XCF file”, “Basic data types”,
  “Pixel data: Tiles”, “The hierarchy structure” and “Levels”. First-level
  dimensions agree with the hierarchy. Rounding each dimension up in units of
  64 gives the grid dimensions. The table has one absolute big-endian offset
  per tile and a zero terminator. Pointers are four bytes through version 10
  and eight bytes from version 11. Contiguous row-major data permits each next
  pointer to bound the previous tile. The structures may precede or follow the
  tile data.
- The same document's “Header”, “The layer structure”, “Tile data organization”
  and “zlib compressed tile data” establish the largest supported pixel (four
  64-bit components), the unpadded edge dimensions and one interleaved stream
  per tile. The caller supplies the checked product of pixel count and bytes
  per pixel. Decoding preserves byte order.
- [RFC 1950, version 3.3, §§2.2–2.3](https://www.rfc-editor.org/rfc/rfc1950.html#section-2.2)
  defines the zlib wrapper, its Adler-32 check and the end of a stream. Bytes
  after that end can belong to other XCF records.
- The public flate2 1.1.10 documentation for
  [Decompress](https://docs.rs/flate2/1.1.10/flate2/struct.Decompress.html#method.decompress)
  and [Status](https://docs.rs/flate2/1.1.10/flate2/enum.Status.html#variant.StreamEnd)
  supports a single call with the complete input and a buffer large enough for
  the expected output. One spare byte exposes excess output. The maximum
  output buffer is 131,073 bytes. Acceptance requires both verified stream
  completion and the exact byte count. There is no retry loop.

## Compressed input budget

The reader permits 64 KiB plus twice the expected output size as compressed
input per tile. This local work limit can reject otherwise valid streams with
excessive padding. It applies only to the prefix given to the decoder, so long
unrelated records following a short complete stream remain harmless. The
synthetic test inserts 14,000 empty non-final stored blocks, constructed from
[RFC 1951 §§3.2.3–3.2.4](https://www.rfc-editor.org/rfc/rfc1951.html#section-3.2.4),
between a zlib header and the original deflate payload. It checks the stream
is valid independently of the work limit, then moves the same padding after
the trailer to distinguish an oversized stream from a long input slice.

## Validation and limits

The new in-memory cases use original synthetic bytes. The framing test packs
a 65 × 2 grayscale drawable between a level table and a hierarchy with no gaps,
for both pointer widths. The zlib tests use flate2 to encode a three-byte
sequence twice in succession and a full tile of repeated samples. They check
that a subsequent stream cannot complete a short tile, that maximum-size
output round-trips, and that excessive expansion and invalid size requests
fail. No fixture files or dependencies were added.

The table reader bounds the final tile by the nearest known structure ahead
of it or the file end. It checks the supplied hierarchy prefix through its
first level pointer and the first level table. It does not establish ownership
of every file byte, parse the dummy-level list, or prove that a codec used every
byte up to the next pointer. The zlib decoder checks the first complete stream
within its supplied slice. This pass does not validate unrelated XCF records
or independently establish interoperability with other programs.

## Local checks

On Windows, `cargo test -p craft-xcf` passed all 53 tests with none ignored.
`cargo clippy -p craft-xcf --all-targets -- -D warnings` and
`cargo fmt --check -p craft-xcf` both passed. The single workspace-wide
`cargo fmt --check` invocation exceeded the Windows command-line limit
(OS error 206).
Before the input limit change, `cargo fmt --check` in five package batches
covered all 260 workspace members and passed in every batch.
