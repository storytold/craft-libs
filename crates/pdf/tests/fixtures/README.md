# PDF test fixtures

## `Tiny-combining.ttf`

A 1,176-byte synthetic TrueType font for
`actual_text_keeps_a_combining_cluster_with_its_next_letter` in `../unicode_writing.rs`.
It is our own work: a derivative of the synthetic `Tiny` font at
`crates/fonts-build/tests/fixture/subset/Tiny-glyf.ttf` (SHA-256
`c73a4ffc39388a4d66bea347f39f36ffa6686e6eb8e928bfb0737a6faf41917e`), which is
stored in this repository under the repository's licence (`MIT OR Apache-2.0`). It contains no
third-party font data. SHA-256 of the result:
`4fcfa05435291cb4035e2b91c3cb49df327bd48a33bd36a6e221d81da57b4098`.

The glyphs, GSUB, OS/2, loca, glyf, name and post tables are unchanged. Three edits:

- `cmap` (both the Unicode and Windows subtables) maps `a` (U+0061), U+0303 and `o` (U+006F)
  to the existing glyphs 2 (`A`), 3 (`、`) and 9 (`！`).
- `hmtx` and `hhea` give glyph 3 an advance of 0 (`numberOfHMetrics` becomes 5, and glyphs 0
  to 4 each get a metric record; glyph 3 is the only one with advance 0, the others keep 1000).
- A new `GDEF` table has a class definition: glyphs 2 and 9 are base glyphs (class 1) and glyph 3
  is a mark (class 3).

To rebuild it from the repository root (Python 3, standard library only; the output is
byte-identical to the stored file):

```sh
python3 -I crates/pdf/tests/fixtures/make-tiny-combining.py \
  crates/fonts-build/tests/fixture/subset/Tiny-glyf.ttf /tmp/Tiny-combining.ttf
cmp /tmp/Tiny-combining.ttf crates/pdf/tests/fixtures/Tiny-combining.ttf
```
