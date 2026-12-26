# Effect mask sample delivery

This record covers the change to effect mask sample delivery and the tests
that exercise it. It makes no claim about the origin of older work.

## Public documents consulted

Times are UTC on 2026-12-12. The format source was the published
[XCF format description](https://developer.gimp.org/core/standards/xcf/).

| Time | Lookup | Result used |
| --- | --- | --- |
| 10:14 | [Craft clean-room standard](https://raw.githubusercontent.com/storytold/craft-contrib/main/standards/clean-room.md) | Permitted documents and original synthetic inputs. |
| 10:14 | XCF, find “effect mask”, “contiguous”, “mask pointer” | “The effect structure” identifies an optional channel. “Pixel data: Tiles” requires a single contiguous tile sequence per level. The last query had no match. |
| 10:15 | [Craft testing standard](https://raw.githubusercontent.com/storytold/craft-contrib/main/standards/testing.md) | Preserve tests for structural validity independently of transfer assumptions. |
| 10:15 | XCF, find “precision” and “The channel structure” | The hierarchy records bytes per pixel. The channel has a name, dimensions, properties and a hierarchy reference. These sections establish no mask-specific transfer. |
| 10:15 | XCF, “The image structure”, “Header” | For the versions exercised here, codes 100 and 150 distinguish linear and gamma-encoded eight-bit image samples. The table also documents the wider integer and floating-point precisions used by the synthetic tests. |

## Decision and limits

The effect reference establishes the channel's role. The image header
supplies the precision reported with its bytes. The earlier assertion that
an effect mask always has a confirmed linear transfer lacks support in
these sections. The visitor now marks transfer as assumed, including when
the header itself says linear. Sample delivery applies no curve.

The reader protects the authenticated effect envelope and the channel
record as separate byte ranges. A contiguous two-tile stream can end at
the first byte of the effect. Moving that stream one byte later would
source its last sample from the effect, so the table must be rejected
before the first callback. This is a reader safety check on the identified
records. It does not establish the layout of unrelated records.

The two-tile example in `src/samples/effect_masks/tests.rs` is original Rust
test data generated in memory from the layouts above and a 66-byte ramp.
The final two-byte tile fits exactly, straddles the boundary by one byte,
or starts in the protected record. Both invalid cases must fail before
delivery. This tests the reader contract independently of transfer.

## Transfer assessment

The [stock GIMP readback](../PROVENANCE.md#transfer-disposition-and-public-api-replay)
reported different selection formats on images with the same header
precision. For `effect-brightness-contrast-owner.xcf` the public API
exposed the brightness/contrast filter but no mask accessor in this run.
The observed selection format therefore cannot establish the effect
mask's encoding. Retain `transfer_is_assumed` and deliver the decoded
samples without applying a curve. Keep independent transfer admission
open until a direct, permitted observation or specification supports it.

## Effect-mask opacity controls

On 2026-12-16 UTC I tested whether an intermediate mask byte renders like
direct opacity or opacity after inverse sRGB transfer. This measures the
output of one filter, without relying on selection or layer-mask formats.
I used the stock GIMP 3.2.4 Windows console as a black box. No implementation
source or new format reference was consulted.

Use the MIT OR Apache-2.0 corpus file `gimp/effect-brightness-contrast-owner.xcf`
from the [pinned manifest](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/SHA256SUMS)
(SHA-256 `2b468049d3366c8cb2aa061cbf1f36b9840319c9274b61b61a6e2a94d75ef36a`).
This is XCF 22, precision 150, with one brightness/contrast filter.
Start each run from the original. Offsets are zero-based, numbers big-endian.

* Check effect opacity at 2312 is f32 0.65, the u64 tile pointer at 2736
  is 2752 and the four mask tile bytes there are `7f 06 00 ff`.
* For each byte v, set opacity to 1 and replace byte 2755 with v.
  For control exports leave the mask at 255 and write opacity x = v/255
  or f(x) as f32, where f(x) = x/12.92 for x <= 0.04045 and
  ((x + 0.055)/1.055)^2.4 otherwise.
* Use noninteractive `Gimp.file_load`, verify two layers and one filter
  on the first layer, export PNG with `Gimp.file_save`, then delete the
  image. Compare all 48 x 32 decoded pixels by ARGB value.

| Uniform v | Pixels differing from x control | Pixels differing from f(x) control |
| ---: | ---: | ---: |
| 0 | 246 | 246 |
| 64 | 246 | 0 |
| 128 | 246 | 0 |
| 192 | 246 | 0 |
| 255 | 0 | 0 |

The all-zero export unexpectedly equalled the full-mask export. To test
whether zero coverage behaves differently inside a nonempty mask, redirect
the tile pointer to the original file length and append `00 ff 7f 05 ff vv`
where vv is v. This leaves the first sample white and the other 1,535 at v.
Compare opacity 1 against the same layout with vv = 255 and opacity f(x).
For v = 0, 1, 32, 64, 128, 192, 254 and 255, each pair matched at every
pixel. The mixed zero case differed from the full-mask, full-opacity export
at 246 pixels. The reason for the all-zero exception remains unknown.

At `0b46b824c2ba` read the effect at 2207 with layer owner 871, call
`effect_mask_header` and collect `visit_effect_mask_tiles` bytes with default
options. All five uniform and eight mixed inputs returned exactly the
1,536 expected bytes each and set `transfer_is_assumed`. The exported
intermediate values support the inverse-sRGB control for this particular
composition. They do not isolate the stage applying a curve or generalize
to other precisions, profiles or operations. Keep raw delivery and the
assumption flag. No universal transfer or empty-mask rule follows.
