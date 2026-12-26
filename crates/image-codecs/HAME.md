# Recover color pictures from Amiga HAM-E files

The IFF reader can recover a color picture from the striped screen image
stored on an old Amiga disk. Black Belt Systems' HAM-E was an adapter
between the Amiga computer and its monitor. For example, a 640 × 408
screen can hold eight lines of color tables and a 320 × 400 drawing
that an editor can now open without the adapter.

## What the reader recovers

Call `decode` with the `iff` feature enabled. Both register and extended
hold-and-modify pictures produce one opaque, 8-bit-per-channel RGB image.
Each pair of screen positions becomes one pixel. Interlaced fields supply
alternating lines, each with its own colors. The output omits the color
tables and keeps the picture's sample dimensions. An interlaced picture
may look tall on a square-pixel display.

Keep the original screen data. After decoding, `is_iff_hame` can tell an
editor when to suggest saving a new copy. It tests only the first
control line. The ordinary IFF writer saves the recovered RGB values
in a 24-plane bitmap. It cannot recreate a HAM-E screen.

An ordinary bitmap can contain the exact same trigger. To open the
stored screen regardless of the marker, call `decode_iff_bitmap(bytes,
&DecodeOptions::default())`. For example, a 402 × 1 bitmap can match
the trigger but have no picture below it. Automatic recovery reports an
incomplete HAM-E picture. The explicit bitmap call returns all 402 screen
pixels in their palette colors. It uses the same decoding limits and
does not recover raw indices or change the file.

Custom limits apply to the picture being returned. The packed planes
also have to fit the allocation budget. For example, a 402 × 2 screen
with one control line uses 416 bytes of plane data. Its 201 × 1 recovered
picture fits a 603-byte RGB budget. Reading the full bitmap explicitly
needs 2,412 bytes for its RGB pixels.

## Layout and interpretation

- [Black Belt's technical announcement](https://groups.google.com/g/comp.sys.amiga/c/y0hUJpHRESo/m/Y2tawtsXaLwJ)
  describes a high-resolution four-plane ILBM and a 16-position
  trigger at the start of each control line. Each trigger is followed
  by 64 RGB triples. Consecutive lines supply up to four banks per field.
  See also Steve Tibbett, [*Programming HAM-E*, October 1991, pp. 14–15](https://electronicsandbooks.com/edt/manual/Magazine/A/amigaworld%20tech%20journal/Amiga_World_Tech_Journal_Vol_01_04_1991_Oct.pdf#page=16).
- A screen palette index selects four digital signals. In order from
  most to least significant they are bits 7 of red, green and blue,
  then bit 4 of blue. All 16 signals must be distinct. Take the left
  position of each pair as the upper four bits.
- The [1994 REG listing](https://aminet.net/package/pix/misc/Nishi)
  supplied structural evidence only. The first four plane words
  (`326e e0ac 37cd ab64`) and the screen palette give the trigger
  `a2 f5 84 dc 6d b0 7f 14`. No picture content from that archive
  is part of the tests. Sweeping all 256 final bytes on generated
  screens with [RECOIL 7.0.0](https://recoil.sourceforge.net/formats.html)
  as a separate process identified `14` for register mode and `18`
  for extended mode.
- Register mode uses the whole byte as the color number. Extended mode
  starts each line with black and bank zero. Values 0–59 select a
  color in that bank. Values 60–63 repeat the last color and select
  bank 0–3 for subsequent lookups. Greater values change one component
  to the lower six bits shifted left by two. Generated one-component
  changes gave **blue, red, green** for high bits 01, 10, 11 in RECOIL.
  This differs from the prerelease announcement's red, green, blue.
  The reader follows the measured order. Actual hardware remains untested.

## Limits and tests

One HAM-E palette line needs 16 positions for the trigger and 384 for
the colors. Even a matching trigger leaves a narrower bitmap, an odd
width, a mask plane or a transparent color on the ordinary ILBM path.
For an explicit display mode the reader recognizes the standard high
resolution and interlaced high resolution keys for the default, NTSC
and PAL monitors in [Amiga graphics/modeid.h](https://www.theflatnet.de/pub/cbm/amiga/amigadev.elowar.com/read/ADCD_2.1/Includes_and_Autodocs_3._guide/node0661.html).
Super high resolution uses a different key and has no verified HAM-E
sample here. It stays on the ordinary bitmap path, as do low resolution,
dual playfield and unknown display modes. This applies to stored and
ByteRun1-compressed rows.

Multiple control lines require a high-resolution CAMG viewport to
distinguish interlace from additional banks. In interlace, each bank
needs a pair of palette lines and each field needs at least one picture
line. The reader keeps an extra final picture line in the first field.
For example, three picture lines use the first, second and first palettes.
Missing banks, incomplete palette pairs, mixed modes, a later trigger
and per-line palette changes are rejected once HAM-E is recognized.

A shifted or damaged initial trigger or an incomplete signal palette
can leave an ordinary indexed bitmap. Physical blanking, split screens,
animation and HAM-E Plus interpolation are outside this still reader.

The [generated tests](src/codecs/iff/tests/hame_tests.rs) exercise reversed
screen indices, row padding, alternating field palettes, held color and
bank reset, an ordinary near-match, malformed data and allocation limits.
Run `cargo test -p craft-image-codecs --no-default-features --features iff --lib hame`.
For external comparisons, omit blank control rows and check that each
interlaced display pair is identical before keeping one sample. On a
652-position screen, RECOIL differed from the generated values. Exposing
the unused four padding positions by changing just the header width to
656 restored agreement over the original area. The reader follows ILBM
word padding and the generated values at the original width.
