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
