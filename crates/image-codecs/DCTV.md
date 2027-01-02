# Recover colour pictures from Amiga DCTV files

You can now read a colour picture saved for DCTV, a video adapter for Amiga
personal computers. On an old disk, a drawing such as `Figure4.dctv` can look
like a striped 16-colour bitmap because its pixels carried a television
signal. The reader turns that signal into an RGB image that can be edited
without the adapter.

## Reading and saving

With the `iff` feature, use the usual `decode` or `decode_with` entry point.
Identification uses the picture data inside an ILBM, the Amiga bitmap form
of an IFF file. It works without a filename. A `.dct` or `.dctv` name alone
cannot select the decoder. `is_iff_dctv` checks the first line for callers
that need to protect the original. A match does not validate the rest.

Keep the original file. The reader reconstructs one opaque RGB8 image.
The IFF writer creates an ordinary 24-plane bitmap and cannot reproduce the
DCTV signal. The result is a digital approximation of the displayed picture.
The adapter, television and capture settings can affect the actual colours.

A single-field picture can open at a height that an ordinary IFF file
cannot store. The reader removes one control line and repeats each picture
line twice for display. For example, 32,769 stored lines become 65,536
rows. The IFF bitmap header allows at most 65,535 rows. Save the full
image as PNG to keep its dimensions. For an ordinary IFF copy of an
unedited single-field image, keeping one row from each identical pair
preserves every distinct line but halves the display height. Interlaced
pictures use both fields, so do not discard their alternating rows.

## How the reconstruction works

- Read the existing ILBM rows, either stored or ByteRun1 compressed. Each of
  two to four bitplanes supplies one bit of the palette index. From the high
  four bits of each palette channel take the low blue bit and the high red,
  blue and green bits, in that order. This preserves palette remapping.
- Look for the complete 256-bit synchronisation pattern on the low blue wire
  at the start of the top row. Every colour used by that pattern must be
  present in the file's palette. A match in the raw bits alone leaves the
  image on the ordinary ILBM path, including grayscale when no palette is
  stored. An interlaced image has a second control row.
  Decode its alternating fields separately. Without interlace, duplicate each
  picture line vertically for display. Check both stored and output dimensions
  against the caller's limits.
- Interleave the bits from consecutive four-bit values to obtain a sample,
  with the first value providing bits 7, 5, 3 and 1. Red-difference lines
  start at column zero. Blue-difference lines start one column later.
  Take the mean of two neighbouring samples for brightness. The change
  between samples alternates sign. Average adjacent changes and halve the
  result for the current colour difference. The preceding line of the same
  field supplies the other colour difference. Start each field with zero
  colour history.
- The output keeps the screen width. A sample spans two screen positions.
  The shifted line starts with black and ends with a zero input sample.
  The left control positions contribute to the output, including edge
  colours. A full-width output does not imply that many independent samples.

This path requires an even width of at least 256, a complete palette, and
no mask or transparent index. A contradictory interlace flag, missing
picture lines, or a recognised scanline palette change is refused. A
missing or damaged signature can leave a file looking like an ordinary
indexed bitmap. Animations and encoding a DCTV signal are outside scope.

## Sources and checks

[Paul Greaves's hardware account](https://retrocomputing.stackexchange.com/questions/2201/how-did-the-amiga-dctv-work)
describes the sample pairs, alternating red and blue lines, half-sample
offset and line memory. Thanks to Joey McDonald for
[The DCTV Post 1.1, 20 August 1996](https://aminet.net/package/docs/misc/DCTVpost),
especially the reduced-plane tutorial and the scrolling discussion. The
control word and palette wiring were checked against the structure of
Figures 4 and 5. These accounts leave numerical RGB conversion open.

The coefficients in `src/codecs/iff/dctv.rs` use generated test signals
calibrated against the standalone [RECOIL 7.0.0 converter](https://recoil.sourceforge.net/).
Constant levels from 0 through 255 give black up to 64 and a rise of eight
output steps per five input steps. Pulses on either phase isolate the
three-sample colour response and the line delay. Alternating samples
around level 128 isolate red or blue gain. Combining both on successive
lines distinguishes rounding each green adjustment from rounding their
sum. Integer ratios reproduce the measured behaviour on the tested range.
RECOIL is a comparison tool only. Agreement with it does not establish a
physical monitor match.

Run `cargo test -p craft-image-codecs --no-default-features --features iff --lib dctv`.
The tests build their own bitmaps and check calculated pixel values,
field isolation, palette remapping, compression, near matches, bounds
and malformed input. No external converter or historical artwork is needed.
