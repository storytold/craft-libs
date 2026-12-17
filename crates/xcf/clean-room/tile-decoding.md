# First-level tile framing and zlib decoding

## Current framing and inflater review

The [December 17 isolated derivation](independent-framing.md) supersedes
the proposed framing implementation and fixtures from December 9.
The earlier source lookup cannot be dated or attributed reliably from
the available history. In particular the December 7 disclosure does not
establish the time of exposure. The later compiler diagnostics described
below are a separate event. No earlier tree is claimed as pre-exposure.

1. **Framing.** The replacement session received the callable interface,
   safety requirements and behavioral coverage requests. It used the
   published XCF specification and generated original fixtures outside
   the checkout, without the old implementation, tests or review history.
   The integration step applied workspace formatting and put the raw
   fixture into the crate test module. The hashes in the derivation
   identify the standalone files before formatting and insertion.
   The original caller and its dimension checks remain in place.
   Please assess this replacement independently of the withdrawn framing.
2. **Zlib.** Keep the implementation from `56a9fd307fc7` and fallible
   scratch allocation from `a9267267e962` for separate review under the
   source record below. The framing replacement changes neither. The
   subsequent diagnostic update preserves decoder errors and distinguishes
   an incomplete stream, the input work limit and output size mismatches.
   Pixel comparisons measure interoperability only.

Both decisions remain with the independent reviewer. Neither covers
the wrapper decoder in #3246.

## Historical scope and process at 56a9fd307fc7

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

The in-memory cases at `56a9fd307fc7` used original synthetic bytes. The former framing test packed
a 65 × 2 grayscale drawable between a level table and a hierarchy with no gaps,
for both pointer widths. The zlib tests use flate2 to encode a three-byte
sequence twice in succession and a full tile of repeated samples. They check
that a subsequent stream cannot complete a short tile, that maximum-size
output round-trips, and that excessive expansion and invalid size requests
fail. The synthetic tests generate their inputs in memory. The later
`compare-previews` example adds `png` 0.18 as a development dependency
to read external PNG exports. No image fixtures are bundled.

The table reader bounds the final tile by the nearest known structure ahead
of it or the file end. It checks the supplied hierarchy prefix through its
first level pointer and the first level table. It does not establish ownership
of every file byte, parse the dummy-level list, or prove that a codec used every
byte up to the next pointer. The zlib decoder checks the first complete stream
within its supplied slice. This pass does not validate unrelated XCF records
or independently establish interoperability with other programs.

## Test counts by revision

Windows runs with `cargo test --locked --offline -p craft-xcf`
gave the following results, with no ignored tests.

| Revision | XCF tests passed | Scope |
| --- | ---: | --- |
| `4128a394ff57` | 49 | Initial tile framing |
| `56a9fd307fc7` | 53 | Adds one grayscale boundary test and three zlib tests |
| `a9267267e962` | 54 | Adds the fallible allocation regression |
| `1261c5cdeacd` | 54 | Replaces the framing module and fixtures in an isolated derivation |
| `d5c902c37e3f` | 55 | Distinguishes trailer truncation from decoder failure and checks budget and size diagnostics |

The [Ubuntu gate](https://github.com/storytold/craft-libs/actions/runs/48963004936/job/150596447925)
checked out merge commit `8ffd8107b8ee` (head `56a9fd307fc7` over base
`2276bff63e69`). Its 59 passing tests comprise 53 from `craft-xcf` and six
from `craft` covering dependency pins, family boundaries and manifests.
The earlier workspace-wide formatting invocation exceeded the Windows
command-line limit (OS error 206). The five successful formatting batches
predated the input limit change.

## Pixel comparison against GIMP exports

After the implementation, the [pixel comparison](../examples/compare-previews.rs)
ran against `56a9fd307fc7` on Windows with Rust 1.100.0. The six inputs match
the [pinned SHA-256 manifest](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/SHA256SUMS).
The [corpus record](https://github.com/storytold/photocraft-corpus/tree/c08e9b5af6d2d222d8c76582e9549b434fd5932c#gimp-gimp-xcf-oracles)
describes the original procedural assets, stock producers and exported PNGs
(MIT OR Apache-2.0). No corpus files are included here.

| XCF and matching PNG in `gimp/` | GIMP | XCF | Canvas | Exact RGBA8 pixels |
| --- | --- | --- | --- | ---: |
| `historical-2-10-32-legacy-text-path` | 2.10.32 | 0 | 64 x 32 | 2,048 / 2,048 |
| `text-named-markup-colors` | 3.2.6 | 19 | 300 x 70 | 21,000 / 21,000 |
| `paths-fractional-open-closed` | 3.2.6 | 11 | 64 x 48 | 3,071 / 3,072 |

Each file contains one visible, unmasked RGBA layer at full opacity.
The comparison places the stored layer at its offset on transparent black,
clips to the canvas and rounds normalized samples to eight bits. The legacy
layer extends past the right edge. The current text layer spans four tile
columns. Both match every channel of the PNG decoded by `png` 0.18.1.
In the path case only pixel (0, 0) differs. XCF retains (238, 15, 48, 0)
where the PNG stores (0, 0, 0, 0). The check requires that exact difference.
Every alpha value and every RGB value at nonzero alpha matched.

These RLE samples cover both pointer widths. They exercise stored pixels,
without blending layers or rendering text.

To reproduce, check out the pinned corpus and verify the six files against
its manifest. From the craft-libs workspace root, run the example with the
path to the verified fixtures. Cargo builds the example during crate tests
without requiring the external files.

```sh
cargo run --locked -p craft-xcf --example compare-previews -- /path/to/photocraft-corpus/gimp
```

The comparison exits unsuccessfully on any unexpected pixel difference.

## GIMP-saved zlib comparison

On 2026-12-16 the stock Windows GIMP 3.2.4 console saved a 131 by 67,
single-layer RGBA8 image as XCF 8 with internal compression 2. We closed
the image, reopened the saved XCF in GIMP and exported the PNG from that
reopened image. All 8,777 RGBA pixels matched exactly across six tiles,
including the narrow right column and short bottom row. This checks the
normal pixel reader against GIMP's export, including the final tile.
It does not establish byte ownership against unrelated drawable records.

The input is the original [GIMP 2.9.6 U16 zlib corpus witness](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/tools/gimp-xcf/historical_2_9_6_v008_u16.provenance.json)
(MIT OR Apache-2.0). Copy `gimp/historical-2-9-6-v008-u16-asymmetric-zlib.xcf`
to an empty working directory as `input.xcf`. Set `XCF_PROOF` to that
directory. Save the Python block below as `generate.py` beside the input.
In PowerShell, start in that directory and set `$gimp` to the full path of
the GIMP 3.2.4 console executable. Run the batch with an isolated profile.

```powershell
$env:XCF_PROOF = (Get-Location).Path
$env:GIMP3_DIRECTORY = Join-Path $env:XCF_PROOF 'profile'
& $gimp -n -i -s --no-data --no-fonts --quit --batch-interpreter=python-fu-eval -b "import os, runpy; runpy.run_path(os.path.join(os.environ['XCF_PROOF'], 'generate.py'))"
```

The stock writer retained the loaded compression choice. No wire bytes
were edited and no image assets are included in this change.

```python
import os
from gi.repository import Gimp, Gio

def file(name):
    return Gio.File.new_for_path(os.path.join(os.environ["XCF_PROOF"], name))

img = Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, file("input.xcf"))
img.convert_precision(Gimp.Precision.U8_NON_LINEAR)
img.scale(131, 67)
if not Gimp.file_save(Gimp.RunMode.NONINTERACTIVE, img, file("saved.xcf")):
    raise RuntimeError("XCF save failed")
img.delete()
img = Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, file("saved.xcf"))
if not Gimp.file_save(Gimp.RunMode.NONINTERACTIVE, img, file("saved.png")):
    raise RuntimeError("PNG export failed")
img.delete()
```

From the workspace root in the same PowerShell session, pass the corpus
directory and the generated pair to the example.

```powershell
cargo run --locked -p craft-xcf --example compare-previews -- /path/to/photocraft-corpus/gimp "$env:XCF_PROOF"
```

The example accepts the generated pair as its second argument. It checks the XCF version, compression, canvas and pixels.
These SHA-256 values identify the observed run. Metadata can vary on replay.

| Input or output | SHA-256 |
| --- | --- |
| GIMP 3.2.4 console | `8dbb5502c69d63456ab53dc43b5c9baa8e435808a9fcad47d44c44a5e82fa3d4` |
| input.xcf | `9cc3c0733e71e097e04956b462a4d8219891ca122e449a1d10ec9b038e0e5c37` |
| saved.xcf | `17d69079c30bba94a1c9ba8b8df596e7ed1556dafb28c8b999a6c8017ebf112b` |
| saved.png | `8897666f0da21fd31556617a57a114128428ff42d9970487ff6a5824625226cc` |

## Independent review still required

The prior framing author reported seeing existing Craft test excerpts in
compiler diagnostics after writing the module and fixtures. The later
zlib work has its own process record above. These pixel results establish
behavior only. An independent maintainer still needs to record a disposition
on the framing and decoder history, separately from the wrapper work in #3246.

### Historical author assessment before the independent framing replacement

- [Framing, 4128a394](https://github.com/storytold/craft-libs/commit/4128a394ff575aa9c68f7fa5b9038a391fcdecaa).
  The column/row count, absolute ordered offsets and final zero are
  reviewable against the listed XCF sections. Using the nearest known
  structure as a ceiling is a defensive reader policy. The historical
  loader-source exposure described in [the migration history](https://github.com/storytold/craft-libs/blob/c7cc38bc7a6d1bb7a08b07c86d9e510d0dcfaa51/crates/xcf/PROVENANCE.md#tile-reader-review-history)
  predates this review. Its influence cannot be established from the
  available record. Keep the independent framing review open.
- [Inflater, 56a9fd30](https://github.com/storytold/craft-libs/commit/56a9fd307fc77c15f085b4137d8d21394e643156).
  The separate implementation record above supports reviewing this
  replacement on its documented sources. The input work cap and fallible
  output reservation are local resource policies. The capacity-overflow
  test exercises allocation refusal without inducing system memory pressure.

Neither assessment grants independent approval. The specific decision
requested is whether the replacement history suffices for each component
or whether a further independent rewrite is necessary. This does not cover
the outer-file wrappers or admit their dependencies.
