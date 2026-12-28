# craft-jxl

JPEG XL decoding and encoding for still raster images.

The decoder reads a codestream incrementally, checks its dimensions before loading the remainder,
and applies a caller-selected compressed-input, pixel-count, and tracked-decoder-allocation budget.
`jxl-oxide`'s allocation tracker cannot account for every allocation made by the decoder, and the
input slice is already owned by the caller. The decoder returns the first frame as interleaved
`f32` samples together with source and rendered color metadata. It does not perform an external
ICC transform; callers that need color-managed output should use the returned profiles with their
CMS. CMYK output is rejected because this crate does not bundle an external CMS.

`decode_with_color` can request linear Rec. 2020 for enum-encoded images. XYB is rendered through
linear sRGB and converted to Rec. 2020 to avoid the known wide-gamut XYB rendering issue in
`jxl-oxide`. If a source embeds an ICC profile, the decoder keeps the source-profile samples and
returns the profile; it does not claim to transform ICC data without a CMS. `decode` retains the
decoder's default rendering target.

`jxl-oxide` receives only the signature and codestream boxes. It would store other boxes, including
the file type and level, and unpack Brotli-compressed boxes (`brob`) and
JPEG reconstruction data (`jbrd`), outside its allocation tracker (a 54-byte box can expand to 64 MiB
and more). The `container` feature provides `pixel_boxes` without building a decoder. Use its output
with a decoder that accepts a container without `ftyp`, such as jxl-oxide. Do not save the output as
a JPEG XL file.

The crate reads the first Exif box and the first XMP box with valid UTF-8 that fit within a separate
budget equal to the tracked decoder allocation limit. Plain and inflated payloads share that budget
for the file. When no valid XMP box fits, the crate returns the bytes of the first damaged one that
does. That box counts toward the budget while the search for a valid one goes on.
A box that exceeds either applicable budget or fails to inflate is skipped.
Inflated bytes from skipped boxes count toward the shared 8 MiB Brotli budget, and a later
compressed box is read only if some of that budget remains. After eight compressed boxes that could
not be inflated, the crate skips the remaining compressed ones.

The rendered frame is read a row at a time. Only the color channels and the first alpha channel are
returned; the other extra channels take memory inside the decoder's budget but not in the result.

The encoder accepts interleaved 8-bit, 16-bit, or HDR floating-point samples. Floating-point input
is linear-light and is currently available only with the Rec. 2020 PQ option; one input unit maps
to 203 cd/m². Gray input is expanded to RGB, and opaque alpha is omitted. ICC data is embedded in
lossless output; Exif and XMP boxes are written when provided. Encoding is unavailable on
`wasm32` targets.

The workspace builds against patched copies of four `jxl-oxide` crates that count the ICC profile,
splines, patches and noise lists of a file toward the budget
([vendor/README.craft-jxl.md](../../vendor/README.craft-jxl.md)). Cargo ignores a dependency's
patches, so a workspace that takes this crate from git adds the entries listed there. The crate also
builds without them, and then those buffers are not counted.

`jxl-oxide` is MIT OR Apache-2.0. `jixel` is BSD-3-Clause OR Apache-2.0.
