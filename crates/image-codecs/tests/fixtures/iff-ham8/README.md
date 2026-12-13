# Original HAM8 fixtures

Original synthetic command/color grids, made for the PhotoCraft HAM8 contribution
with OpenAI Codex assistance. All fixtures and scripts are MIT OR Apache-2.0.
Run `python -I generate.py` to reproduce the inputs, expected raw pixel files and
manifest. Expected colors are hand-tabulated, not decoded by the generator.

## Sources and scope

Read 2026-12-11, as public specification documents, never decoder source:

- [EA ILBM](https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap), January
  1986 / October 1988: BMHD, CMAP, CAMG, BODY, ByteRun1 and HAM row initialization.
- [LightWave's published ILBM documentation](https://documentation.help/LightWave/ilbm.html),
  CAMG editorial note: eight-plane file codes use their high two bits as controls
  and remaining six as palette index/component data.
- [Commodore Specification for the Advanced Amiga Chip Set](https://shanson.com/spencer/Amiga-AA-Chipset.pdf),
  printed page 4: HAM8 modifications replace six high component bits and preserve
  the two low bits. Physical hardware uses low control planes, unlike the file
  convention above; an AGA display harness must account for that difference.

These sources differ on RGB reconstruction: LightWave's note recommends
precision expansion and a black scanline start. This contribution instead keeps
AGA's two low component bits and the existing HAM reader's palette-register-0
row start. Independent file-decoder results and AGA rendering are recorded
separately; agreement with a general decoder is not hardware evidence.

The four 17 x 7 cases cover stored and ByteRun1 rows, mask-plane alpha and
transparent source code 0x82. All 64 palette registers are exercised. The first
three rows begin with different component modifications of a nonblack register
0. Chained updates retain low component bits (including 0, 1, 2 and 3), and direct
commands reset all components. Unused word-padding bits are deliberately set.
Invisible modifications must still affect subsequent pixels. RGBA bytes are
unassociated; transparency compares the complete source code, not its six data bits.

## Test rationale

The full-pixel grid catches swapped file controls, lost low component bits,
six-bit rescaling, scanline state leakage and palette truncation to 16 entries.
The alpha variants catch skipped invisible updates or truncated transparent-code
comparisons. Palette replacement equivalences guard the HAM8 64-entry fallback.
An unflagged eight-plane control guards accidental HAM inference from plane count.
Unsupported mode/scanline combinations guard silent misinterpretation.
Stored and compressed masked inputs join the existing shared hostile-input sweep.

The inherited HAM6 test's old eight-plane rejection is superseded by complete
HAM8 positive coverage; five/seven-plane and chunky/dual-playfield rejection
remain. No historical artwork, external executable, ROM, or dependency is included.

## Initial reference discrepancy (2026-12-11)

External FFmpeg `n8.1.1-7-g3728de467d-20260519` decoded all four fixtures but
disagreed with 61 of 357 RGB bytes in each. Its RGB output exactly matches
six-bit replication with palette-0 initialization at each row, rather than
retention of the two low component bits. Its RGBA output makes all pixels opaque.
The original expected table was not adjusted to match it. Generator reproduction
passed for all four inputs, all four expected images and the manifest.

The initial checkpoint was provisional: the release CLI rejected all four
inputs, and AGA rendering and historical desktop verification were outstanding.
That evidence remains unchanged. Follow-up FS-UAE A1200 AGA rendering confirms
retained low bits and palette-0 row initialization, with zero RGB differences
across all four fixtures and three additional calibration/reset runs. No decoder
or expected-color change was needed. This is emulation, not physical hardware;
the display reference does not validate alpha. See [verification](VERIFICATION.md)
for the generated-fixture method, the withdrawal of ineligible historical
acceptance evidence, and remaining limits.
