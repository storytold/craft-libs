# Original HAM6 fixtures

These are original synthetic command/color grids made for the PhotoCraft HAM6
contribution, assisted by OpenAI Codex. All files and scripts are licensed
MIT OR Apache-2.0 with this repository. No external artwork or implementation
source was used. Reproduce them with Python 3's standard library:

```sh
python -I generate.py
```

`manifest.json` records the generator, specification, palette, command rows,
hand-tabulated expected color rows, dimensions, options, and SHA-256 hashes of
each input and expected output. `.rgb` and `.rgba` are row-major interleaved bytes,
with no header, gamma conversion, or alpha premultiplication.

## Specification and source record

Read on 2026-12-11:

- [EA ILBM, January 1986 with October 1988 updates](https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap):
  BMHD, CMAP, CAMG, BODY, Appendix D (ByteRun1), and Appendix F (HAM).
- [Craft clean-room standard](https://github.com/storytold/craft-contrib/blob/main/standards/clean-room.md),
  blob `698713850e079220b82e6299d149c91aa0b96abb`: original generated fixtures
  and external decoder processes are permitted; external decoder source is not used.
- [Craft testing standard](https://github.com/storytold/craft-contrib/blob/main/standards/testing.md):
  format-required pixel values are specifications, and new parser paths belong
  in the shared hostile-input sweep.

The generator writes six interleaved planes and CAMG `0x800`. Planes 0-3 hold
the palette index or component nibble. Plane 4 modifies blue, plane 5 red, and
both modify green. With neither set, the complete color comes from one of 16
palette entries. Each row starts from palette entry 0. Modified nibbles expand
to RGB8 by multiplication by 17, while palette colors retain all eight stored
bits. This records the chosen RGB8 output; it does not certify physical Amiga
DAC, CRT, gamma, or pixel-aspect behavior.

## Cases

- `ham6-stored.iff`: 17 x 4 pixels, uncompressed. The first three rows begin
  with different component modifications of nonblack palette entry 0. They
  exercise chained updates, direct palette resets, and nibble endpoints. The
  fourth row uses every palette entry, including non-replicated RGB8 values.
  Padding bits are deliberately nonzero. The expected colors are a written-out
  table, not the result of running a HAM decoder in the generator.
- `ham6-byterun1.iff`: the same pixels, using per-plane-row ByteRun1 packets,
  including no-ops, repeats and literals.
- `ham6-mask.iff`: compressed, with a separate mask plane. An invisible
  modification still contributes color to the following visible pixel.
- `ham6-transparent.iff`: transparent source code `0x22`. Code `0x02` stays
  opaque despite sharing its low nibble; an invisible modification still
  advances held color. Expected RGB remains unassociated with alpha.
- `ham6-demo.iff`: the original grid enlarged sevenfold to 119 x 28 pixels
  by repeating each idempotent command and row. This keeps an odd width and
  offers a visible original pattern for desktop and independent-decoder checks.

The tests also remove, empty or shorten CMAP and compare against an explicitly
supplied equivalent fallback palette. An absent/empty palette retains the
reader's grayscale fallback over 16 entries; incomplete entries in a supplied
palette retain black. These defaults do not reconstruct missing artist colors.
The tests' modified files are derived from the originals above, in memory.

HAM8 was outside the original HAM6 milestone; its separate fixtures and tests
now live in `../iff-ham8/`. Five-plane HAM, chunky PBM HAM and dual-playfield HAM
remain unsupported. The existing EHB test covers conflicting
HAM + EHB flags. Scanline-palette chunk markers (`PCHG`, `CTBL`, `SHAM`, `DYCP`)
must be rejected; those small in-memory payloads test recognition only and do
not claim support or reference rendering of those extensions. Ordinary indexed
ILBM without a HAM flag is covered by the existing EHB ordinary-control test.

## Verification scope

The committed expectations are synthetic specification evidence. On 2026-12-11,
an external FFmpeg `n8.1.1-7-g3728de467d-20260519` process independently matched
every RGB byte across all five files (3,604 pixels). The stored, ByteRun1, and
demo RGB outputs match their complete expected files. FFmpeg's native output
for both masking cases is `rgb0`; conversion to RGBA makes all alpha opaque.
Thus it verifies those files' colors, including color state through invisible
pixels, but does **not** independently verify transparency. Mask alpha is checked
against BMHD semantics in the hand-tabulated expectations and integration tests.

Reference executable SHA-256:
`958aeaa0ea3e74e5e273157e6f045c94804bb72913261d8ef6c3d772743d13df`.
The check used `ffmpeg -v error -i <input> -f rawvideo -pix_fmt rgb24` (or `rgba`)
`-frames:v 1 -y <output>` as a separate process, without linking, bundling, or
reading its implementation source. Fixture and expected-output hashes are in
the manifest. Regenerating in a separate directory reproduced the manifest and
all ten binary files exactly. The [verification record](VERIFICATION.md) records
a fresh generated-fixture check on 2026-12-12 and withdraws the earlier historical/native acceptance claim
because its archive inputs do not meet the repository sample policy. Eligible
historical and native desktop verification remain separate outstanding tasks.
No physical Amiga has been tested.

## Why these tests exist

| Invariant | Plausible regression | Unique coverage |
| --- | --- | --- |
| HAM color state resets each row and changes only the requested component | State leaks between rows, channel controls swap, or direct colors retain earlier components | The stored/compressed command grid; existing indexed/EHB tests have no held-color state |
| Invisible pixels still update held color | Alpha handling skips the color-state update or compares only a low nibble | Mask and transparent-code variants |
| Missing palette defaults also seed held color | HAM chooses a 64-entry ramp or bypasses palette defaults when initializing a row | Absent/short CMAP equivalence |
| Unsupported HAM interpretations do not become plausible wrong images | A broader plane-count or chunky path silently reaches HAM6 reconstruction | Mode and scanline-extension rejection cases |

The stored and compressed masked fixtures also enter the existing shared
truncation/mutation sweep; there is no new duplicate safety harness.
