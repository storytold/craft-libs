# Where the CGM reader comes from

The binary CGM reader (`src/cgm.rs`) reads the encoding that the specifications below define; they
are public. No third-party code, tables or sample files were copied into it: the change that added
it touches only the reader, its tests, `lib.rs`, `Cargo.toml` and the README, and adds no vendored
files or licence notices. Whether the author consulted any other CGM reader's source is not
recorded in the pull request: to confirm with the author. The tests (`tests/it/cgm.rs`, and the
unit tests in `src/cgm.rs`) build their files by hand from elements the tests write out.

Sources:

- **I**: ISO/IEC 8632-3, the binary encoding of the Computer Graphics Metafile. Edition: to
  confirm (the code and the pull request cite the standard without one).
- **W**: WebCGM 2.1, https://www.w3.org/TR/webcgm21/. The code cites it for the RGB-alpha and
  sRGB color models (6 and 8 of COLOUR MODEL) and for the limit of 256 font names in a font list.
  Which sections the code follows: to confirm.
- **F**: ANSI X3.122-1986, the first edition of the standard, published as
  [FIPS PUB 128](https://nvlpubs.nist.gov/nistpubs/Legacy/FIPS/fipspub128.pdf).

What each part of the reader takes from them:

| Part | Source | Clauses |
|---|---|---|
| Element headers (class, id, parameter length), long-form elements in partitions, padding to an even length | I | to confirm |
| Integer, index, color and VDC precisions; fixed point and IEEE reals; strings with a length byte or partitions | I | to confirm |
| Metafile descriptor, METAFILE DEFAULTS REPLACEMENT, picture descriptor (VDC extent, metric scale, specification modes, color selection, background) | I | to confirm |
| Control elements (VDC precisions, clip rectangle and indicator, miter limit) | I | to confirm |
| Graphical primitives (polylines, markers, text, restricted text, append text, polygons, polygon sets, cell arrays, rectangles, circles, arcs, ellipses, polybeziers) and figures | I | to confirm |
| Attributes (lines, markers, text, interior, edges, color table, caps and joins, line and edge type definition) | I | to confirm |
| Character set list and the complete codes for UTF-8 and UTF-16 | I | to confirm |
| Colors in the alpha models, the font list limit | W | to confirm |
| The encoding of font names, and the transparent cell color | W | T.14.5; T.18.16 |
| Which elements belong to the bundled attributes model, which WebCGM prohibits and the reader only notes | W | T.17.11 to T.17.15; T.20.1, T.20.5, T.20.9, T.20.21, T.20.26, T.20.35 |
| A circular arc through three points that ends where it starts | F | Part 1, annex D, CIRCULAR ARC 3 POINT |
| The width of characters by the ratio of the orientation vectors | F | Part 1, 5.7.12 and 5.7.16 |

Choices the reader makes where the file leaves a value to the device (a nominal line width of
1/1000 of the picture's longer side, a nominal marker and a character height of 1/100, the colors
0 to 7 of the default table (color 0 is the background color when the file sets one), the cap
height at 0.7 of the type size) and the limits in `README.md` are this crate's own
and do not come from either source.
