# Shared Hayro reader snapshot

The `hayro`, `hayro-interpret`, `hayro-syntax` and `hayro-jbig2` directories are transferred
from [PdfCraft revision ec0a965074f376a5bf610435948e4e5184bf3299](https://github.com/storytold/pdfcraft/tree/ec0a965074f376a5bf610435948e4e5184bf3299/vendor)
(`main`, 2026-10-19). The upstream [patch ledger](https://github.com/storytold/pdfcraft/blob/ec0a965074f376a5bf610435948e4e5184bf3299/vendor/README.md)
describes the inherited patches. Source manifests record every transferred Git blob and
SHA-256 alongside the local hash. The source manifests themselves are not self-hashed.

The first transfer was from PdfCraft revision 7437bde378f43856eada40af25b983812e615e8a.
The snapshot was then re-synced to ec0a965 by a three-way merge (base 7437bde, PdfCraft's
current tree, this tree), so every local patch described below is carried unchanged. The
re-sync brings these PdfCraft changes:

| PdfCraft PR | Crate | Change |
|---|---|---|
| #1691 | hayro-interpret | Patch 28: images with few possible pixel values convert each value once (spot-color images) |
| #1903, #3316 | hayro-syntax | CCITT images that declare `/Rows 0`, or fewer `/Rows` than `/Height`, decode to their height |
| #1954 | hayro-syntax | ASCII85 decoding stops at the stream's decode limit (here the per-document limit) |
| #1982 | hayro-syntax | `Page::base_dimensions` keeps a one-point floor after `/UserUnit` |
| #2027 | hayro-interpret | Reads a transparency group's `/I` and `/K`; a group that is neither isolated nor knockout composites directly onto its backdrop |
| #2132 | hayro | A soft mask fades a gradient fill |
| #1557 | hayro-interpret, hayro | Patch 29: devices are told where annotation drawing begins and ends |
| 13e3154 | hayro-interpret | Annex D.2 alias codes in standard, TrueType, Type 1 and Type 3 fonts read as the glyphs they draw |
| #2436 | hayro-interpret | Patches 31–33: faster sampled functions, image decodes reused across zoom levels, patch meshes interpolated once per grid point |
| #2812 | hayro-interpret | Patch 34: a per-thread tint-transform counter for deterministic tests |
| #2035 | hayro-syntax | Flate back-references are copied in runs |
| #3356 | hayro | A tiling pattern drawn once shows its cell at full scale |
| #3378 | hayro-syntax | Patch 20: spaces or tabs between `stream` and its line break are accepted |
| #3363 | hayro-syntax | A JP2 image in a color space the decoder refuses is drawn by its component count |
| #3412 | hayro-interpret | Type 3 glyph bounding boxes are transformed to device space before shading bounds are intersected |

PdfCraft's vendored `vello_common` patch (clip-intersection performance) is not part of this
reader snapshot.

`hayro-cmap` 0.1.0 is transferred from [PdfCraft revision a2ec27b4775f53c40cad3456936d9406611e3a8d](https://github.com/storytold/pdfcraft/tree/a2ec27b4775f53c40cad3456936d9406611e3a8d/vendor/hayro-cmap)
with its malformed-CMap patch (PdfCraft #3177): bad `bfchar` or `bfrange` entries, an
unresolvable `usecmap` and an unparseable tail are skipped instead of discarding the whole
CMap. Its tests `tests::bad_bfchar_entry_is_skipped` and `tests::unresolvable_usecmap_is_skipped`
come with it. One local patch: a binary `usecmap` counts against the 16-level nesting limit
as a text one does, so a self-referencing binary CMap stops instead of overflowing the stack.
Consuming workspaces need a `hayro-cmap` patch entry beside the other Hayro entries.

`hayro-postscript` 0.1.0 is the crates.io package (upstream revision
a2354aebaf86f5ab13e5fd6b6b0521306488bf9d), the PostScript token scanner `hayro-cmap` uses
to parse the CMap streams PDFs embed. Three local patches. The scanner, which does not parse
dictionaries yet, skips runs of `<<` and `>>` in a loop and returns the next object, instead
of recursing once per delimiter, so a long run of `<` or `>` bytes no longer overflows the
stack. Tests: `object::tests::long_open_dict_run_does_not_overflow`,
`object::tests::long_close_dict_run_does_not_overflow`, `object::tests::dict_delimiters_are_skipped`
and `object::tests::nested_dict_delimiters_are_skipped`. A literal string's `\ddd` escape keeps
the low eight bits of its value, as ISO 32000-2 §7.3.4.2 asks ("high-order overflow shall be
ignored"), so `\737` decodes to `0xDF` instead of being dropped; code comments label it
`Craft patch (octal overflow, craft-libs #2321)`. Tests:
`string::tests::literal_octal_overflow_keeps_the_low_eight_bits` and
`string::tests::literal_octal_short_escape_stops_at_a_non_octal_byte`. A `<~ ~>` string also ends
at a `~` and `>` with white space between them, as when a line ends there; code comments label it
`Craft patch (split ASCII85 end mark)`. Tests: `string::tests::ascii85_end_mark_split_by_whitespace`,
`string::tests::ascii85_split_end_mark_leaves_the_next_object` and
`string::tests::ascii85_without_a_whole_end_mark_is_an_error`. Its `SOURCE.json` records the
registry hashes. Consuming workspaces need a `hayro-postscript` patch entry beside the other
Hayro entries.

Changes ported from PdfCraft pull requests that were open when they were ported, under the
same MIT OR Apache-2.0 license. Code comments keep the pull request's patch numbers, except
where noted below.

| PdfCraft PR | Author | Source commit | Files | Change |
|---|---|---|---|---|
| [#2770](https://github.com/storytold/pdfcraft/pull/2770) | Guillem Hermida (guillehr2) | [6fcf2a4](https://github.com/guillehr2/pdfcraft/commit/6fcf2a4aca29e943e28cb69017ff8f87d00656c6) | hayro-interpret `color.rs`, `interpret/mod.rs`, `interpret/path.rs`, `interpret/state.rs`, `pattern.rs`, `shading.rs`, `soft_mask.rs`, `x_object.rs` | Patches 35 and 36, plate mode: `InterpreterSettings::plate` draws one ink's separation as a gray film (`color::Plate`, `ColorSpace::ink_use`/`ink_tint`); the graphics state reads `OP`, `op` and `OPM` and an overprinting paint that doesn't specify the plate's ink leaves the plate as it is (ISO 32000-2 §8.6.7); `InterpreterSettings::ink_sink` reports spot inks; `color::CmykSimulation` converts process color to an output intent's CMYK. Only the vendored interpreter part is ported; PdfCraft's `separations.rs` and Output Preview UI are not |
| [#2974](https://github.com/storytold/pdfcraft/pull/2974) | mtlcl410 | [bae6981](https://github.com/mtlcl410/pdfcraft/commit/bae69819594a6385a027fec1f67e6b3c36c259b4) | hayro-interpret `device.rs`, `x_object.rs`; hayro `renderer.rs` | Knockout groups (`/K true`) knock out: while one is innermost, fills, strokes, glyph outlines and shadings are drawn with `Compose::Copy` (weighted by coverage); an unmasked image's rectangle (`Device::knockout_image`) and a nested group's shape (an erase pass between `Device::begin_knockout_erase` and `end_knockout_erase`) are cleared before their layer composites; a transparency group drawn in a knockout group always gets a layer of its own. Masked images and stencils composite as before |
| [#4898](https://github.com/storytold/pdfcraft/pull/4898) | KenM76 | [6a76d28](https://github.com/KenM76/pdfcraft/commit/6a76d280168ebad42198de184d03ac11bf31f647) | hayro-interpret `device.rs`, `ocg.rs`, `x_object.rs`; hayro `renderer.rs` | A non-isolated knockout group entered at full opacity, without a soft mask and with Normal blending, composites each element with the backdrop in the element's own blend mode: the group is drawn once per blend mode its elements use (`Device::begin_knockout_pass`, `end_knockout_pass`), each pass a layer composited in its mode, in which elements of other modes clear their shape; a shading in a knockout group clears only where it paints (`Compose::DestOut`), so a mesh or a `/BBox` no longer clears its whole path |
| [#7292](https://github.com/storytold/pdfcraft/pull/7292) | jayzed80 | [209e73c](https://github.com/jayzed80/pdfcraft/commit/209e73cb47444c47f3b7a7b222049f3b33a24d5b) | hayro-interpret `x_object.rs`; hayro-syntax `filter/jpx.rs`, `object/stream.rs` | A JPX image with `/SMaskInData 2` (PdfCraft #7250) takes its opacity channel as its soft mask, and its color samples are divided by it again in their own color space, before `/Decode`, the transfer function and the color conversion. Opacity in the data replaces the image's `/SMask` and its `/Matte` |
| [#7665](https://github.com/storytold/pdfcraft/pull/7665) | alehel | [6276f86](https://github.com/alehel/pdfcraft/commit/6276f8665c87f830c3f950aa47f5af41f25f9558) | hayro-interpret `font/cid.rs` | Patch 107, vertical forms (PdfCraft #7167): for a font of an Adobe CJK collection (Japan1, GB1, CNS1, Korea1) that the PDF doesn't embed, a CID that is its character's vertical form draws the substitute's vertical glyph. A CID counts when the collection's UTF-16 `-V` CMap gives it for its character and the `-H` CMap gives another, or, for the few vertical forms only they name (Adobe-Japan1 CIDs 8270, 8279 and 8281), the UCS-2 `-V` and `-H` CMaps do. The glyph comes from the substitute's GSUB `vert` lookups (`vrt2` when it has no `vert`): single substitutions, directly or through an extension lookup, from the collection's script (`kana`, `hani`, `hang`), else `DFLT`, including a language system's required feature. A face without vertical forms draws the ordinary glyph; embedded fonts and text extraction are unchanged |
| [#7291](https://github.com/storytold/pdfcraft/pull/7291) | jayzed80 | [e3fe7a7](https://github.com/jayzed80/pdfcraft/commit/e3fe7a7dc96a1ba223474869c958d3d4f6732f01) | hayro-interpret `color.rs`, `x_object.rs` | Matte in the source space (PdfCraft #7251): a soft mask's `/Matte` preblending is removed from the image's own decoded components before they are converted (ISO 32000-1 §11.6.5.3), not from the converted RGB, for every space but DeviceGray, DeviceRGB and Indexed (`unpremultiply_components`, each component kept within its range); a matted Separation or DeviceN image converts each distinct colour once (`get_rgb_data_converted_once`, at most 4096 kept), as patch 28's table did. An ICC `/Lab` space reads its `/Range`: decoded components in the profile's unit encoding are scaled to the physical L\*a\*b\* `ICCProfile::convert_f32` takes, the matte with them, and a physical `/Range` takes the image off the byte path |

Code comments label #2974's changes `Knockout patch (pdfcraft #2974)` instead of a number: the
pull request numbers them hayro-interpret patch 39 and hayro patch 19, and PdfCraft may
renumber them when it merges. `crates/pdf/tests/knockout.rs` adapts its test; a plate-mode
test in `crates/pdf/tests/plates.rs` checks that a knockout group separates with only the top
object where two objects overlap. The erase pass of #2974 and the blend-mode passes of #4898 are
no longer in this tree: see "Knockout groups: shape and opacity" at the end.

#4898 was merged in PdfCraft (b0555cb) after this tree's snapshot. Its comments keep the label
`Knockout patch (pdfcraft #4898)`, beside #2974's. `crates/pdf/tests/knockout_backdrop.rs`
adapts its tests; a plate-mode test in `crates/pdf/tests/plates.rs` checks the case of craft-libs
#870, a Multiply knockout group over a yellow page.

#7292 was open in PdfCraft when it was ported, at 209e73c. PdfCraft numbers it hayro-interpret patch 107 and
hayro-syntax patch 48; here `PdfCraft patch (107)` already labels #7665, so its comments are
labeled `JPX opacity patch (pdfcraft #7292)` instead. Its renderer tests are adapted at the
interpreter in `jpx_opacity_tests.rs` in hayro-interpret, which checks the decoded color and
opacity instead of the composited page. Changes that are not in #7292:

- hayro-syntax's `filter::jpx::decode` divides the 8-bit samples of a stream with `/SMaskInData 2`,
  so the drawn colors and the inks of `RasterImage::with_inks` are recovered alike. The
  indices of an Indexed image are not divided.
- Color recovery for a CIELab JPEG 2000 image with `/SMaskInData 2` is approximate because the
  decoder converts it to RGB before dividing by opacity.
- `/SMaskInData 1` also replaces an `/SMask` with a `/Matte`, and `/SMaskInData` on data without
  opacity leaves the image its `/SMask` or `/Mask`.
- A JP2 channel definition box that names one premultiplied opacity channel for the whole image is
  read as one with opacity. The decoder ignores the original box, so the filter passes it a copy
  with opacity type 1, and the decoder applies the channel order. For images without a palette,
  if `/BitsPerComponent` is absent, the colors keep the bit depth of the first color channel even
  when opacity comes before it. Test:
  `filter::jpx::tests::premultiplied_opacity_is_split_off_in_the_order_of_its_box`.
- Without channel definitions, an image with as many components as its `/ColorSpace` has no opacity.
  The decoder takes the fourth component of a raw codestream for opacity, so a DeviceCMYK image was
  drawn from three of its four components. Test:
  `filter::jpx::tests::components_that_match_the_color_space_are_not_opacity`.
- The opacity of a file with a palette is kept when the `/ColorSpace` takes the palette indices,
  from a component of its own or from a palette column. For indices of more than 8 bits the
  decoder runs a second time, with a palette of the opacity alone, because it writes the indices
  themselves in 8 bits. When that fails, as for an index past the 65535 rows a palette can have,
  the image is refused. Tests:
  `filter::jpx::tests::palette_indices_are_drawn_without_the_other_components`,
  `filter::jpx::tests::a_palette_column_gives_the_opacity_of_indices`,
  `filter::jpx::tests::the_opacity_of_palette_indices_deeper_than_8_bits_is_read_at_their_depth` and
  `filter::jpx::tests::indices_that_pass_the_output_limit_with_their_opacity_are_refused`.
- The indices of an image in an Indexed color space are read at their own depth when it is more than
  8 bits, with a second decode through a palette of their high and low bytes. They were scaled from
  the decoder's 8-bit samples, so neighboring indices became one. When the second decode fails, as for
  an index of 65535, they stay rounded and the log has a warning. `/BitsPerComponent` does not scale
  indices of any depth, as JPXDecode ignores it (ISO 32000-2 §7.4.9), and an Indexed image is not
  decoded at a reduced resolution, which averages indices. Indices of more than 16 bits are given in
  16, the most that the interpreter reads. Tests:
  `filter::jpx::tests::indices_deeper_than_8_bits_keep_their_values`,
  `filter::jpx::tests::indices_deeper_than_16_bits_are_given_in_16`,
  `filter::jpx::tests::a_dictionary_depth_does_not_scale_indices`,
  `filter::jpx::tests::deep_indices_that_cannot_be_read_stay_rounded` and
  `jpx_opacity_tests::palette_indices_deeper_than_8_bits_choose_their_own_color`.
- A color-key `/Mask` is matched against the samples before `/Decode` for the drawn image as for its
  inks. An inverted `/Decode` array of an 8-bit image was applied first, for every image format.
  Test: `jpx_opacity_tests::a_color_key_is_matched_before_the_decode_array`.
- An image whose JBIG2 mask a limit refuses has no inks, as it is not drawn. `with_inks` gave it
  opaque inks, for every image format. Test:
  `jpx_opacity_tests::a_mask_that_a_limit_refuses_takes_the_image_and_its_inks`.
- The samples of a JBIG2 stream that decoded are kept, one bit each and at most 66 MiB for a
  document (`DecodedImageCache::jbig2_samples` in `cache.rs`), so neither the inks, a plate nor
  another draw of the image spends the page's JBIG2 allowance on it again. An image that was still
  drawn from the decoded-image cache lost its inks once other images had spent the allowance, and
  one drawn again on a plate was left out. Samples dropped for that limit are decoded again, from
  the page's allowance. Tests:
  `jpx_opacity_tests::an_image_drawn_past_the_jbig2_allowance_keeps_its_inks`,
  `jpx_opacity_tests::an_image_drawn_past_the_jbig2_allowance_stays_on_its_plate` and
  `cache::jbig2_samples_tests`.

#7665 was open in PdfCraft when it was ported. Its comments keep the label `PdfCraft patch (107)`.
Its tests are adapted in `crates/pdf/tests/interpretation/vertical_forms.rs`, with the fonts-build
fixture `Tiny-glyf.ttf` as the substitute instead of PdfCraft's bundled Inter. Two changes
are not in #7665: the UCS-2 CMaps alone decide when a resolver lacks the UTF-16 ones, and a script
that lists no vertical feature leaves the lookups to `DFLT`, then to every script of the face.

#7291 was open in PdfCraft when it was ported, at e3fe7a7. The pull request numbers it hayro-interpret
patch 107, which #7665 already holds here, so code comments label it
`Matte patch (pdfcraft #7291)`. Two changes are not in #7291, both from its review: whether an
ICC `/Lab` image's decoded components are physical L\*a\*b\* is decided by the profile's
`/Range` and by the image's `/Decode` giving a\* or b\* below zero (`ColorSpace::decodes_unit_lab`),
not by every endpoint lying within [0, 1], so an extended unit `/Decode` such as
`[0 2 0 2 0 2]` is still scaled from the unit encoding; and patch 28's lookup table
(`rgb_via_lookup`) brings its entries and the decoded samples past them into the same units as
the direct path, padding staying 0. On a plate, the space a plate wraps answers whether it is
tinted and which units its components take, so a matted image there keeps both; and an ICC
`/Lab` space takes bytes only when its `/Range` is the whole unit encoding, so a part of it
such as L\* `[0 .5]` maps 8-bit samples through the decode path, while a single colour in such
a space is scaled from the unit encoding before the float conversion (`ColorSpace::convert_sample`),
so it draws as the same image sample does. A matted spot-colour image's converted-once cache
keeps at most 4096 colours; past that, each new colour replaces one kept colour picked
pseudo-randomly, so a colour repeated after them is converted about once and colours recurring
in rows longer than the cache mostly stay kept. Tests: `x_object::tests::matte_source_space`. PdfCraft's
renderer-level tests of #7291 (`raster::tests::matte_source_space`) stay in PdfCraft.

A craft-libs patch, labeled `Craft patch (CMYK masks)` in code comments,
takes a luminosity soft mask whose group is DeviceCMYK from the group's inks: ISO 32000-2
§11.6.5.2 and §10.4.2.2 give `1 - min(1, 0.3c + 0.59m + 0.11y + k)`, where the colors as
drawn through the CMYK profile leave K 100% at about a tenth. hayro's `renderer.rs` draws
the group's four process plates over the backdrop's film (`SoftMask::plate`,
`SoftMask::interpret_plate`, `Plate::tint`) and applies the formula. On those plates spot
colorants paint through their alternate space (`Plate::spots_as_process`) and nothing
overprints. Masks in other color spaces are unchanged. A test in
`crates/pdf/tests/plates.rs` checks process, spot, RGB and backdrop colors.

A craft-libs patch, labeled `Craft patch (hard edges)` in code comments, adds
`RenderSettings::hard_edges` and `RenderSettings::output_pixel` to hayro. With `hard_edges`, the
page's renderer, its tiling cells and its ink passes draw fills, strokes, glyph outlines and clips
through vello_cpu's aliasing threshold (a coverage of 127 of 255 or more is covered, one below
half so float error at an exact half can't leave both sides short), so two shapes that share an
edge leave no anti-aliasing seam (three or more meeting inside one pixel can leave it
uncovered); images and soft masks are drawn as before, and the image path restores the renderer's
threshold instead of clearing it. `output_pixel` scales the thinnest-stroke floor for a caller
that reduces the render, in soft masks as on the page. Both default to the unpatched
behaviour. `craft_pdf::raster::render_supersampled_into` uses them; its tests are in
`crates/pdf/tests/hard_edges.rs`.

The self-draw check of hayro-interpret patch 89 runs a soft mask's group, a tiling pattern's
cell and a Type 3 glyph's procedure inside the forms being drawn where the mask or pattern was
set or the glyph was shown (`context::forms_drawing`, `context::drawing_within`), not inside the
forms the device is drawing when it calls `SoftMask::interpret`, `SoftMask::interpret_plate`,
`TilingPattern::interpret` or `Type3Glyph::interpret`. A tiling pattern or Type 3 glyph set on
the page and interpreted by a device while it draws a form draws that form; before, its copy of
the form was skipped. A form that draws itself through a soft mask, tiling pattern or Type 3
glyph set inside it is still skipped. Tests: `self_draw_tests.rs` in hayro-interpret.

A craft-libs patch, labeled `Craft patch (re start)` in code comments (craft-libs #4614), sets
the current point and the subpath's start to `re`'s corner (x, y), as ISO 32000-2 Table 59
defines `re` as `x y m`, three `l` and `h`. Patch 61 starts a segment after a closed subpath
from the current point, which `re` left where the last `m` or `l` put it, or at the origin, so
a line drawn straight after a rectangle ran from there. Tests: `path_tests.rs` in
hayro-interpret.

The output-intent conversion of patch 36 goes through a `color::CmykConversion` trait, so
that callers can convert with their own color management. `CmykSimulation::new` keeps
#2770's moxcms conversion as the default, and `CmykSimulation::with_conversion` takes a
caller's. Lab and ICCBased colors reach the conversion as CIE XYZ relative to the D50 PCS
white (`color::PCS_WHITE`); the moxcms conversion takes them on through #2770's ProPhoto hub.
`crates/pdf/tests/plates.rs` adapts #2770's plate tests to the raster path, with its
synthetic ICC profiles in `crates/pdf/tests/support/synthetic_icc.rs`.

The shared snapshot adds immutable per-document ordinary decode limits, threaded through
initial xrefs, object streams, fallback and repair. Existing constructors retain their
previous default. Known-size image budgets and streaming content budgets remain distinct.
ContentReader now reports omitted or failed whole streams and incomplete Flate blocks as
known incomplete content. A content stream with no bytes (`/Length 0`) and only whitespace
before a whole `endstream` token adds no content and is not reported, whatever its filters:
an empty Flate stream has no final block, but no content is missing. A filtered stream whose
decryption fails, or whose payload is recovered as empty under a larger or missing
`/Length` or an unverified boundary, is still reported. The interpreter also reports failed
or budget-reaching nested forms, patterns and Type 3 procedures. A stream exposes its
immutable document limit so callers can use the same conservative completion check. This
diagnostic does not cover structural repair or every omitted object and is not a rendering-completeness guarantee.
The syntax manifest pins JBIG2 exactly to 0.3.0 so a newer registry release cannot bypass
the transferred decoder patches.
Synthetic unit tests cover these boundaries; two version tests and the introductory doctest
use synthetic PDFs so they do not rely on the absent upstream corpus. No corpus is copied.

`DecodeLimits` also carries the two image limits: `with_max_decoded_image` sets the most bytes
the last filter of an image of known size, not counting `/Crypt`, may produce (1 GiB by default), and
`with_max_image_pixels` sets the most pixels an image or mask may have for the interpreter to
decode it (2^28 by default, at most 2^32), before and after its codec decodes it. With 64-bit
pointers a caller may raise either one; elsewhere a raise is clamped to the default.
`with_decoded_image_raise` and `with_image_pixels_raise` let an image go past those two limits
when its own stored data is long enough: its limit is the higher of the document's and `per_byte`
bytes or pixels for each byte of that data, the latter at most `max`. A short stream that declares
a huge size keeps the document's limit in a file of any length, and so does a stream without an
`endstream` right after its `/Length` bytes (whitespace apart).
`Stream::image_limits` gives the limits that apply to one image. Neither raise is set by default.
An inline image has its document's limits without a raise, in page, form, pattern and Type 3
content: the interpreter and `Page::operations` pass them to the content iterator with
`set_decode_limits`, and the interpreter keeps limits a caller set on its iterator. An iterator
made from bytes gives its images the default limits until limits are set.
The `hayro` renderer skips an image of more than 2^28 pixels, whatever a caller sets.
The CCITT, JBIG2 and JPEG 2000 decoders hold an image to its pixel limit.
`image_size_ok` and `ccitt_size_ok` keep the 2^28 default. An 8-bit `DeviceRGB` image with the default or inverted `/Decode` and no transfer function keeps its decoded samples as its
RGB data instead of copying them into a second buffer. Tests:
`decode_limits_tests::image_limits_default_and_caller_figures`,
`decode_limits_tests::encoded_data_raises_the_image_limits_by_its_length`,
`decode_limits_tests::a_long_file_does_not_raise_the_pixel_limit_of_a_short_image`,
`decode_limits_tests::a_crypt_filter_does_not_change_which_filter_is_the_last` and
`decode_limits_tests::inline_images_have_the_limits_of_their_document` in
hayro-syntax and `image_limits` in `crates/pdf/tests/interpretation.rs`.

An image or mask that lacks samples because a filter stopped at a decode limit is reported as
`InterpreterWarning::ContentTruncated` and is drawn from what was decoded (`Craft patch (cut
images)` in code comments). `Stream::decoded_image_and_cut` says whether a limit left out data the
stream holds: a stream that ends at the limit is not cut, and an image that has all of its samples
is not reported. Neither is an image whose data was cut only after the end marker of a later
filter's stream. When a limit cuts the input of a JPEG, JPEG 2000 or JBIG2 decoder, or a JBIG2
image's globals, the image is always reported. An image that cannot be decoded from cut data is
reported the same way, instead of as `ImageDecodeFailure`. The decoded-image cache reports a kept
image's warnings again each time the image is drawn. Tests: the
`only_a_limit_that_leaves_*_out_cuts` tests of the filters and
`a_cut_before_the_last_filter_is_told` in hayro-syntax, and `image_limits` in
`crates/pdf/tests/interpretation.rs`.

Compatibility patches follow the resource scopes and text-showing order in
[Hayro 0.8.0, revision ea9c81dc70cde40c64205986fdcfcd481fe934d8](https://github.com/LaurenzV/hayro/tree/ea9c81dc70cde40c64205986fdcfcd481fe934d8),
under the same MIT OR Apache-2.0 licence. Explicit page and nested-object resource
dictionaries replace the enclosing dictionary as a whole. Missing Form resources inherit
the caller; tiling patterns use only their own resources. Direct arrays and dictionaries
are limited to 64 levels in raw and decoded content. Page-tree traversal is iterative,
retains cycle detection and inheritance, and fails closed when its 100,000-entry work
budget or a fallible frame/page allocation fails. Text-showing operations fill the
whole run before stroking it, including strings separated by adjustments in `TJ`.
The implementation replays bounded source operands without allocating a glyph buffer.
The existing Type 3 single-paint behavior and incomplete-content diagnostics remain.
Raw array iteration now ends safely if validation and object parsing disagree;
standalone sign tokens retain the reader's zero tolerance.
`Dict::entries` and a dictionary's `Debug` output skip an entry whose value does not parse,
as in [Hayro #1501](https://github.com/LaurenzV/hayro/pull/1501).
The `Debug` output of an array ends with its closing bracket, and that of a dictionary
with entries ends with its closing brace; an empty dictionary prints as `Dict`.
Byte transfer-function samples use rounded 8-bit values; failed or non-finite evaluations
leave the sample unchanged. Historical source hashes remain in each `SOURCE.json`,
alongside local hashes and the compatibility reference.

The JBIG2 segment parser caps the long-form referred-to-segment count at `u16::MAX`
and rejects a larger claim as an invalid count before any retention-flag or
referred-to-number bytes are consumed, so a crafted header cannot turn
`Vec::with_capacity` into a multi-gigabyte reservation that aborts on allocation
failure.

Hostile-input bounds (CodeRabbit findings):

- An xref-stream subsection must be backed by its decoded bytes: all-zero `/W` widths
  are refused, and a declared count longer than the data is refused before any entry is
  inserted, so a tiny stream cannot declare billions of entries.
- Each object stream's `/N` header pairs are parsed once per document and cached beside its
  decoded data, instead of on every compressed-object lookup. Both are kept by the number of the
  stream and the offset that the table has for it, so after a repair the copy that the rebuilt table
  found is read, and an object whose read repairs the table is looked up again in the rebuilt one
  (`Craft patch (repaired object streams)`).
- An embedded JBIG2 page over the document's pixel limit (2^28 by default) is refused before the output buffer is allocated,
  and that buffer is reserved fallibly (`Bitmap::reinitialize` allocates before touching the
  existing bitmap, so a failed reservation leaves it intact). A `JBIG2Globals` stream with an image filter is
  ignored, so globals cannot recurse through further globals.
- At most 4096 graphics states, holding at most 64 MiB together, are saved; a `q` past
  either limit is counted but not copied, and its `Q` still removes the clips added since.
- An xref-stream `/W` type field wider than one byte is read at its full width (big-endian)
  instead of only its first byte, and `/W[0]` over 8 bytes is refused like `/W[1]`.
  A dash array over 256 entries strokes solid.
- An xref-stream subsection running past object number `i32::MAX` is refused instead of
  overflowing or turning negative.
- A CID font's `/W2` run that starts past CID 65535 is skipped as in `/W`, instead of
  overflowing and discarding the whole table.
- CCITT images: `ccitt_size_ok` (inherited PdfCraft ledger item 2) allows at most 2^20
  columns and 2^28 pixels (columns × rows) before the decoder allocates; the decoder applies
  the document's pixel limit in place of 2^28. A `/Columns` past
  `u32::MAX` is refused rather than wrapped to a small width. `/Rows` follows PdfCraft (17)
  and (19): `/Rows 0` or a value below `/Height` decodes to the image height, and decoding
  still stops where the data ends.

Reader limits from the [PdfCraft revision a2ec27b4775f53c40cad3456936d9406611e3a8d ledger](https://github.com/storytold/pdfcraft/blob/a2ec27b4775f53c40cad3456936d9406611e3a8d/vendor/README.md),
by its item ids: hayro-interpret (31) comes with the ec0a965 re-sync (patches 31–33 above):
its flat sample array computes the largest 32-bit Type 0 sample in 64 bits instead of
overflowing `2_u32.pow(32)`. hayro-syntax (7), (22) and (25) are covered by the local bounds
above: ASCII85 output stops at the decode limit, object-stream indexes are parsed once with
checked offsets, and direct objects nest at most 64 levels, stricter than PdfCraft's 128. Test:
`function::type0::tests::thirty_two_bit_samples_do_not_overflow`.

Fixes from the same [PdfCraft revision a2ec27b4775f53c40cad3456936d9406611e3a8d ledger](https://github.com/storytold/pdfcraft/blob/a2ec27b4775f53c40cad3456936d9406611e3a8d/vendor/README.md),
by its item ids, each marked `PdfCraft patch` in the source. The ec0a965 re-sync brings
hayro-syntax (17) and (19), CCITT `/Rows 0` or fewer `/Rows` than `/Height` decode to the
image height; (20), spaces or tabs between `stream` and its line break; the `base_dimensions`
one-point floor after `/UserUnit`; and in hayro-interpret (30), the Annex D.2 alias codes
(WinAnsi 0xA0 and 0xAD, MacRoman 0xCA) read as an ordinary space and hyphen unless
`/Differences` names them, and (P2), a Type 3 glyph's `/FontBBox` is taken to device space
before it bounds the glyph's clip and shadings. Ported from the ledger on top of it: in
hayro-syntax, the `EI` extension of (4), `EI` followed by a delimiter ends an inline image;
(23), bytes above 0x7F after an `EI` candidate don't reject it; the unledgered #3565 fix, a
doubled sign (`--280`) is one number in both read and skip, beside the local zero-tolerance
sign tokens; in hayro-interpret, (44), a `/ToUnicode /Identity-H` or `/Identity-V` name reads
two-byte codes as Unicode; (P6), glyph names outside the Adobe Glyph List (`f_i`,
`hyphen.case`, `uniXXXXXXXX`) read by the glyph list specification's full mapping; (P8), a
substitute without a spacing character draws its ordinary space; and the extension of (26),
comma-below letters (ș ț ķ ļ ņ ŗ Ģ) in the standard-font stand-ins are built from the font's
comma. The unit tests of all these items come with them; the CCITT, Type 3 and comma-below
raster tests are adapted in `tests/upstream_raster.rs` and the text contracts in
`tests/upstream_text.rs`. (P8)'s PdfCraft test needs a Japanese substitute font and is not
ported.
- A CCITT image with `/Rows 0` (unknown height) decodes at most the rows that fit the stream's
  output limit (counted in 1-bit rows) and the document's pixel limit (2^28 by default); a
  known height is clamped the same way. Before, it decoded to the end of the data, and a bit of
  2D code can repeat a whole row.
- A JPEG 2000 image over the document's pixel limit (2^28 by default), or over its output limit (at least 64 MiB), by the
  codestream's own dimensions is refused before decoding, and its buffer is reserved fallibly:
  the image dictionary's smaller size no longer stands in for the size the decoder allocates.
  Without a `/ColorSpace` or a `/BitsPerComponent` its output limit is the document's image limit
  (1 GiB by default), not the 256 MiB of an ordinary stream, and a `/BitsPerComponent` below 8
  counts as 8 for the limit (`Filter::output_limit`). With 32-bit pointers neither applies. The
  size of the samples repacked to another depth is also checked before decoding. An alpha channel
  keeps its 8-bit samples at every depth, as the interpreter reads them. Tests:
  `filter::output_limit_tests`,
  `filter::jpx::tests::samples_repacked_past_the_limit_are_refused`,
  `filter::jpx::tests::repacked_samples_are_counted_with_one_alpha_byte_per_pixel`,
  `filter::jpx::tests::alpha_keeps_eight_bit_samples_at_every_depth` and
  `filter::jpx::tests::a_stream_without_a_color_space_follows_the_image_limit` in hayro-syntax.
- A JPEG 2000 image is refused before decoding when the decoder's buffer for a tile, which holds
  all components at full resolution with 4 bytes for each sample, would take more than
  `isize::MAX` bytes, because the decoder allocates it infallibly. Images reach that size only with
  32-bit pointers. The check includes the capacity a `Vec` takes when it grows for a larger tile.
  An image with a tile that ends past the 32-bit reference grid is refused on every platform. The
  image area's offset and the tile sizes are read from the last codestream of a JP2 file, the one
  the decoder reads. Tests:
  `filter::jpx::tests::a_tile_larger_than_one_allocation_is_refused`,
  `filter::jpx::tests::the_largest_tile_is_measured_inside_the_image_area`,
  `filter::jpx::tests::a_buffer_that_grows_for_a_later_tile_is_counted_at_its_new_capacity`,
  `filter::jpx::tests::a_tile_size_that_cannot_be_read_is_not_measured`,
  `filter::jpx::tests::a_tile_that_ends_past_the_reference_grid_is_refused` and
  `filter::jpx::tests::the_last_codestream_of_a_jp2_file_is_the_one_checked` in hayro-syntax.
- A JPEG 2000 image is refused before decoding when the decoder would need far more memory than its
  samples to keep track of its tiles, precincts, code blocks and layers. The estimate
  (`Bookkeeping`) is read from the marker segments of the main header and of every tile-part header.
  The most it may be is 16 bytes for each sample of all components, or 64 MiB when that is more.
  With 32-bit pointers the budget is also at most half of `isize::MAX` bytes.
  An image with more than 255 components is refused, and so is one whose components, or the
  channels its palette's component mapping box gives, have more samples than the output limit. Tests:
  `filter::jpx::tests::an_image_with_far_more_tiles_layers_or_precincts_than_samples_is_refused`,
  `filter::jpx::tests::a_small_image_of_one_sample_tiles_is_decoded`,
  `filter::jpx::tests::coding_parameters_are_read_wherever_the_decoder_reads_them`,
  `filter::jpx::tests::tile_part_coding_counts_at_the_size_of_its_tile`,
  `filter::jpx::tests::long_quantization_segments_count_for_every_tile`,
  `filter::jpx::tests::more_components_than_the_decoder_can_count_are_refused`,
  `filter::jpx::tests::a_truncated_palette_does_not_hide_an_earlier_palette` and
  `filter::jpx::tests::planes_past_the_output_limit_are_refused` in hayro-syntax.
- A JPEG 2000 image drawn at a smaller size skips no more resolutions than every tile has. The
  decoder chooses how many to skip from the main header alone, and panicked when a tile-part header
  gives fewer decomposition levels. Test:
  `filter::jpx::tests::a_size_hint_skips_no_more_resolutions_than_every_tile_has` in hayro-syntax.
- A JPEG 2000 image is refused before decoding when a precinct of the largest size in its headers
  would end past the 32-bit reference grid. Only an image area that ends within one precinct of
  2^32 can do that. The decoder computes those ends in 32 bits, and a wrapped one is a panic in
  debug builds and can mean billions of code blocks in release builds. Test:
  `filter::jpx::tests::an_image_whose_precincts_pass_the_end_of_the_reference_grid_is_refused` in
  hayro-syntax.
- A panic in the JPEG 2000 decoder counts as an error of the decoder, so the image is refused and the
  rest of the page is drawn. Only the second decode of deep palette indices keeps the image, with its
  indices rounded to 8 bits. This needs the `std` feature and a target where panics unwind. Test:
  `filter::jpx::tests::an_image_that_makes_the_decoder_panic_is_refused` in hayro-syntax.
- A JPEG 2000 file with a palette no longer panics when it has more channels than its color space.
  With a `/ColorSpace`, the full-size codestream supplies the indices alone or the matching color
  components, with at most four components. Otherwise the palette output uses the channel count
  when the header color space is unknown or does not fit. A channel definition box can mark the
  last written channel as opacity. The decoder needs at least three channels for sYCC or CIELab
  conversion. Unsupported channel layouts and palette columns of 31 bits or more used by written
  channels are refused. Tests:
  `filter::jpx::tests::indexed_palette_keeps_full_resolution_with_a_size_hint`,
  `filter::jpx::tests::palette_indices_are_drawn_without_the_other_components`,
  `filter::jpx::tests::palette_indices_are_not_converted_from_the_header_color_space`,
  `filter::jpx::tests::a_color_space_of_several_components_takes_those_of_a_file_with_a_palette`,
  `filter::jpx::tests::repacked_palette_indices_are_counted_without_the_other_components`,
  `filter::jpx::tests::palette_channels_that_do_not_match_the_color_space_give_their_own`,
  `filter::jpx::tests::palette_channels_without_a_color_space_are_refused`,
  `filter::jpx::tests::palette_with_unknown_color_space_uses_the_channel_count`,
  `filter::jpx::tests::a_palette_column_of_31_bits_is_refused_when_a_channel_uses_it`,
  `filter::jpx::tests::a_fourth_color_channel_of_an_rgb_image_is_opacity`,
  `filter::jpx::tests::components_past_the_channel_definition_box_are_left_out`,
  `filter::jpx::tests::a_palette_box_the_decoder_ignores_gives_no_channels` and
  `filter::jpx::tests::a_channel_definition_box_the_decoder_ignores_gives_no_count` in hayro-syntax.

Paint fixes from the [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e ledger](https://github.com/storytold/pdfcraft/blob/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor/README.md),
each marked `PdfCraft patch` in the source: hayro-interpret (46) with its hayro counterpart
(PdfCraft #2977), a stencil mask is painted with the fill paint, not the stroke paint, at the
fill opacity once, and a pattern paint drops the opacity it captured at `scn`
(`Pattern::without_opacity`); the unledgered PdfCraft #3246, a shading pattern takes the alpha
current when it is painted (`Pattern::set_alpha`, also on a plate), so a `gs` after `scn` or
`SCN` still applies; (36), marked `PdfCraft patch (#3035)` because the plate-mode code uses
(35) and (36) for #2770's own numbers, a mesh pixel whose corner no triangle holds takes the
triangle covering its center (`Triangle::covers`), so shared edges leave no seam; and (51),
the saved-state byte and count sums saturate, so a huge dash array or clip list stays over
the bound on 32-bit targets instead of wrapping. The PdfCraft raster tests for (46), #3246 and
(36) are adapted in `tests/upstream_raster.rs`.

Font and text fixes from the [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e ledger](https://github.com/storytold/pdfcraft/blob/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor/README.md),
each marked `PdfCraft patch` in the source: hayro-interpret (49) (PdfCraft #2949 and its
follow-up), `OpenTypeFontBlob::new` accepts a `post` table version 1.0, 2.0 or 3.0 written
with its 16-bit halves swapped (`00 00 00 03`, as ScanSoft PDF Create! embeds every font), and
`glyph_names` reads such a table from a copy with the version written correctly, so a 2.0
table's names serve `/Differences`; any other unknown version is still refused; (50)
(PdfCraft #3958), `CffFontBlob::glyph_index_by_name` looks names up in a map built on first
use and shared between clones instead of searching the charset for every character code, and
the first glyph with a name still wins; and the unledgered PdfCraft #3116 (#3109), marked
`PdfCraft patch (#3116)`, text in mode 7 (clip only) installs its clip and reaches the device
as `GlyphDrawMode::Clip`, which hayro does not paint, so extraction that leaves out invisible
OCR text (mode 3) keeps a heading drawn through its clip. The unit tests
`font::blob::tests::{a_post_version_with_swapped_halves_is_read_as_the_version_it_means,
glyph_names_resolve_to_the_first_glyph_with_that_name}` come with (49) and (50); the #3116
contract is in `tests/upstream_text.rs`.

Fixes from the [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e ledger](https://github.com/storytold/pdfcraft/blob/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor/README.md),
by its item ids, each marked `PdfCraft patch` in the source. hayro-syntax (24), PdfCraft
#2400: `xref::prev_offset` reads a trailer `/Prev` written as a reference `N G R` as the
offset that object holds when the section's own entries place it (iText's
`indirectPrev.pdf`), and otherwise as offset N (tiff2pdf), so the earlier sections' pages
are seen. Each section's entries are read before its `Prev` is followed; the local
xref-stream bounds above apply to them unchanged. Tests:
`xref::tests::prev_as_reference_reaches_the_earlier_section` and
`xref::tests::prev_as_reference_to_an_object_holding_the_offset_reads_that_offset`.
hayro-syntax (P5), PdfCraft #3184: `filter::jpx::decode` applies a JP2 palette (`pclr`) when
the image dictionary has no `/ColorSpace`, or one that does not resolve, since the colors then
come from the JP2 header (ISO 32000-2 §7.4.9). With a `/ColorSpace` the raw indices are kept,
as an `/Indexed` space needs. Resolved palette colors are 8-bit samples whatever the
precision of the indices; an image without a palette keeps its own. Tests:
`filter::jpx::tests::jpx_palette_is_applied_without_a_color_space`,
`filter::jpx::tests::jpx_palette_indices_stay_raw_for_an_indexed_color_space` and
`filter::jpx::tests::palette_colours_are_eight_bit_and_other_samples_keep_their_precision`.
PdfCraft's raster test `a_jp2_palette_keeps_its_colours_whatever_the_index_precision` is not
ported: the unit tests show the same behavior.

The JPX reader drops an unused `alloc::vec` import; its test macros already use
`alloc::vec!`. The local source hash records this build-only cleanup.

From [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e](https://github.com/storytold/pdfcraft/tree/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor),
unledgered and marked `PdfCraft patch` in the source: hayro-syntax #3438 (issue #3107), with
its look-ahead bound from 01af6cba3. An inline image without a filter ends at the byte
length its `/W`, `/H`, `/CS`, `/BPC` and `/IM` give (rows padded to whole bytes) when white
space and `EI` follow there, so an `EI` inside its samples does not end it. Conflicting
long and short keys, filters and other color spaces keep the `EI` look-ahead. When the
computed end lies past the content window, the tokenizer asks for more data only while the
image, its header and the terminator fit within `MAX_DECODED_STREAM`, and otherwise falls
back to the look-ahead. Its unit tests in `content::tests` come with it. PdfCraft's raster
test is not ported: the windowed tokenizer tests cover the same content streams.

Rendering fixes from the [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e ledger](https://github.com/storytold/pdfcraft/blob/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor/README.md),
each marked `PdfCraft patch` in the source: hayro-interpret (40) (PdfCraft #2987), an optional
content membership dictionary with a visibility expression (`/VE`: `/And`, `/Or` and `/Not`
over groups the document lists in `/OCProperties /OCGs`) shows its content when the
expression is true, ahead of `/OCGs` and `/P`; a malformed expression, or one nested deeper
than 32 levels, is ignored and `/OCGs` and `/P` decide; and hayro (18) (PdfCraft #2972), the
page renders as one transparency group over a transparent backdrop that is then put on the
background, so a blend mode over an empty part of the page keeps its color; with a color
replacement (reading colors) the background stays inside the group as its backdrop. A plate
render (`InterpreterSettings::plate`) also keeps the background inside, marked `Craft patch`,
so blend modes on a separation's film blend with the paper. The PdfCraft raster tests of both
are adapted in `tests/upstream_raster.rs`.

Default color spaces from the [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e ledger](https://github.com/storytold/pdfcraft/blob/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor/README.md):
hayro-interpret (38) (PdfCraft #3018), marked `PdfCraft patch (#3018)` because the plate-mode
code labels #2770's changes by that pull request's own patch numbers. The `/DefaultGray`,
`/DefaultRGB` and `/DefaultCMYK` color spaces of the resources in scope (ISO 32000-2
§8.6.5.6) replace the device space that `g`/`G`, `rg`/`RG`, `k`/`K` and `cs`/`CS` select (by
name, or through a `/ColorSpace` resource that is a device space), and the device
`/ColorSpace` of an image XObject, an inline image or a shading painted by `sh` or as a
shading pattern (`DefaultColorSpaces`, looked up once per content window). A default that is
a device, Lab, Indexed or Pattern space, or has the wrong number of components, is ignored.
Decoded images and shadings are cached per default. Two local differences: a form XObject
with `/Resources` of its own sees only its own defaults, as it sees only its own other
resources here (`Resources::from_scope`), where PdfCraft falls back to the page's; and on a
plate (patch 35) no default applies, so DeviceCMYK still separates as its components with
the nonzero overprint mode, and DeviceGray on black alone, rather than through a DefaultCMYK
or DefaultGray profile and the CMYK simulation of patch 36. PdfCraft's eight raster tests are
adapted in `tests/upstream_raster.rs` (`default_color_spaces`); the plate case is
`default_color_spaces_leave_device_color_on_its_plates` in `tests/plates.rs`.

A craft-libs patch on top of it, labeled `Craft patch (default spaces)` in code comments:
`RasterImage::default_color_space` returns the default color space that one draw of an image
uses in place of its device space, with the cache key of the object it was read from, or `None`
when the draw uses the image's own space. The same image XObject drawn inside and outside a
default's scope reports each draw by its own scope. An inline image that names a `/ColorSpace`
resource that is a device space reports the default substituted for it too
(`named_color_space_and_default` in hayro-interpret `interpret/mod.rs`). Tests:
`crates/pdf/tests/image_default_spaces.rs`.

Alpha is shape, marked `Craft patch (alpha is shape)` in hayro-interpret `types.rs`,
`x_object.rs`, `context.rs`, `pattern.rs` and `interpret/state.rs`: `RasterImage::alpha_is_shape`
returns the alpha source parameter (`AIS` of a graphics state parameter dictionary, ISO 32000-2
§11.6.4.3) of one draw of an image. When it is `true`, the image's soft mask is a shape rather than
an opacity. The cell of a tiling pattern starts with the value at the start of the content that set
the pattern (§8.7.3.1). `hayro`'s renderer reads it in knockout groups (see the last section). Tests:
`crates/pdf/tests/image_alpha_is_shape.rs`.

A rendering speedup from the [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e ledger](https://github.com/storytold/pdfcraft/blob/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor/README.md),
hayro-interpret (35) with hayro (19), PdfCraft #3296, marked `PdfCraft patch (#3296)` because
the plate-mode code uses (35) for #2770's own numbers. `EncodedShadingPattern::extent` is the
device-space rectangle of the pixels a mesh shading's triangles touched when it was encoded
(`None` for function-based, axial and radial shadings, and for a mesh with a `/Background`).
`Renderer::set_paint` returns `PaintSetup`: a mesh texture covers that extent (and a
transparent pixel around it, padded instead of repeated) rather than the whole path, and a
mesh with no triangle on the canvas returns `PaintSetup::Nothing`, which the fill, stroke,
rect and stencil callers skip. The rendered output is the same. Tests:
`mesh_extent_tests::{a_mesh_paints_its_triangles_alone, a_mesh_keeps_the_graphics_state_alpha,
a_mesh_off_the_canvas_paints_nothing}` in hayro.

An ICC profile cache fix from the [PdfCraft revision 0b670caf4a090e9d83a7f41a84b4cb2144a2d33e ledger](https://github.com/storytold/pdfcraft/blob/0b670caf4a090e9d83a7f41a84b4cb2144a2d33e/vendor/README.md):
hayro-interpret (48) (PdfCraft #3020), marked `PdfCraft patch (#3020)`. The color space read
from an `/ICCBased` profile stream is cached by `IccProfileKey`, not by the stream
dictionary's bytes alone, so two profiles with the same `/N` and `/Length` no longer share
whichever was read first. A stream object is looked up by its object identifier without
reading it, and on a miss by its dictionary key and raw (decrypted, undecoded) bytes, so
copies of a profile are read once; a stream written directly in its array has only the
content key. `InterpreterCache::icc_profile_reads` counts the reads. The CMYK simulation of
patch 36 doesn't use this cache: it is built from the output intent's bytes by the caller,
and the digest that tells its profile from a document profile is still a hash of the
decoded profile bytes. PdfCraft's two raster tests are adapted in `tests/upstream_raster.rs`
(`icc_profile_cache`).

The same kind of collision for inline images, local to this repository and marked
`PdfCraft patch` at `impl CacheKey for ImageXObject`: an image's key was its stream
dictionary's bytes, which tell image XObjects apart by `/Length` and object, but an inline
image has neither of its own, so inline images of the same size and encoding (the bitmap
glyphs of a Type 3 font, as PScript5 with Ghostscript writes them) shared one key, and a device
that reuses images by key drew them all with the first one's samples. An inline image's key
now also hashes its raw samples; an image XObject's key is unchanged. Tests:
`inline_images::{inline_images_with_equal_dictionaries_are_told_apart_by_their_samples,
an_image_xobject_drawn_twice_keeps_one_key}` in `crates/pdf/tests/interpretation.rs`.

From [PdfCraft #3327](https://github.com/storytold/pdfcraft/pull/3327) (merged as
b84121e978e13168caeaf86a63824111f16cdb99), hayro-interpret (35), marked `PdfCraft patch (35)` in
the source: `path_as_rect` takes a five-element path as a rectangle only when its four points are
distinct, each step from one to the next runs along a single axis, and the last returns to the
first (with ClosePath, or a fourth line back to the exact start). Before, the length test also
admitted one MoveTo and four LineTo, and the corner test only asked that every corner of the
bounding box was visited, so a five-point open polyline whose ends reached the corners was drawn
as that box (VectorCraft #2920: an open zigzag in an `.ai` file opened as a closed rectangle), and
a clip of that shape was dropped. Tests: `context::path_as_rect_tests` and the `rectangles`
module of `crates/pdf/tests/interpretation.rs`, which fails without the change.

Local fixes on top of these ports, marked `Craft patch` or in the comments of the ported
code: an inflated patch-mesh triangle is rebuilt with `Triangle::new`, so its stored dot
products match its vertices (moving the points alone skewed barycentric coordinates by about
5 %, in `covers` and in interpolation); a stencil image puts the fill alpha back itself, since
`restore_state` doesn't when the saved-state bound skipped the save; and a resolved JP2
palette decodes to 8 bits whatever `/BitsPerComponent` the dictionary gives.

hayro-interpret, marked `Craft patch (ICC fallback)`: an `/ICCBased` space that does not use its
embedded profile reports why through `extended_warning_sink`, as
`ExtendedWarning::IccProfileFallback(IccFallback)`. The reasons are `ProfileUnreadable` (the
stream does not decode or the profile does not parse), `UnsupportedComponents` (`/N` other than
1, 3 or 4) and `TransformRefused` (the colour transform is refused, e.g. `/N` disagrees with the
profile). It is reported once per profile per page, also when a later page takes the space, or the
failed read of a space it left unreadable, from a shared cache; the record is capped at 64
profiles. The record is per thread, reset in `Context::new`
and `interpret_page`.
`IccFallback` is `#[non_exhaustive]`, so a later reason does not break callers. `ExtendedWarning` is
exhaustive and gains the `IccProfileFallback` variant: a caller that matches it without a wildcard arm
must add one (pdfcraft's `crates/render/src/raster.rs` does, on its next craft-libs pin bump).
Tests: `color::icc_fallback_tests`.

`hayro-syntax` compiles `filter::ccitt_max_rows` and its unit tests only with the
`images` feature, matching `filter::ccitt`.

This remains the patched 0.7 backend. It retains the existing Bradford Lab conversion,
floating component precision and codec versions, rather than claiming full 0.8
equivalence. The independent color oracles, backend tests and facade contracts cover
these retained policies separately from the compatibility changes.

All other source and asset files remain unchanged. Upstream licence texts, Foxit/PDFium
standard-14 fonts and the CMYK ICC profile are retained. Attribution is in the root NOTICE
and ATTRIBUTION.md. The removed LAB.icc profile remains absent. Lopdf is not part of this
snapshot: applications that need its editing or inspection compatibility keep owning it.

Root Cargo patch entries are required in consuming workspaces. The writer-only feature
remains independent; vendoring reader sources does not make them a writer dependency.

The transferred snapshot includes the latest Lab Bradford adaptation, Type 3 rendering-mode
handling and filtered shrinking of oversized soft masks. `tests/upstream_raster.rs` adapts
the corresponding portable PdfCraft rendering contracts for native and WASM.
The snapshot also preserves PdfCraft #1477 (WinAnsi Unicode fallback for TrueType
fonts without Encoding) and #1499 (byte-aligned packed TIFF predictor rows).
Synthetic tests cover 1/2/4/8-bit RGB rows and rendering, plus embedded TrueType
text with absent or partial ToUnicode maps and explicit encoding precedence.

## Cooperative opening cancellation

The syntax reader also supports cooperative cancellation scoped to one open operation through
`Cancellation` and `Pdf::new_with_password_limits_and_cancel`. Checks cover xref searches and
recovery, object/byte scans, ordinary ASCIIHex/ASCII85/RunLength/LZW/Flate decoding and predictors,
and initial page-tree construction. A cancellation request stays latched and prevents repair or
partial success. The operation releases callback captures when it returns, including unwinding;
deferred reads on a loaded PDF do not poll the completed operation. Existing loading errors and
constructors, decode limits, and object sizes are preserved. Cryptographic and image-codec calls
run to completion between checkpoints. Synthetic API and backend tests cover interruption inside
the supported stages.

## Craft patches for the flattener

Local changes for craft-prepress's PDF-in adapter (`craft_prepress::flatten::pdf`), which reads
pages through a `Device` that keeps colors as inks and embeds the source fonts again. Code
comments label them `Craft patch (flatten)`.

| Files | Change |
|---|---|
| hayro-interpret `font/outline.rs`, `font/cid.rs` | `OutlineFontData::embedded`: true when the bytes come from the PDF's `FontFile*`, false for a non-embedded CID font's substitute from the font resolver |
| hayro-interpret `font/outline.rs`, `font/cid.rs`, `font/blob.rs` | `OutlineFontData::index`: the face index of the bytes in a font collection, as the resolver returned it |
| hayro-interpret `font/outline.rs`, `font/type1.rs`, `font/mod.rs` | `OutlineGlyph::font_data` returns the bare CFF bytes of a simple `FontFile3/Type1C` font, with `embedded: true`; its glyph ids index the CFF. The descriptive fields (`postscript_name`, `weight`, flags) are left empty |
| hayro-interpret `device.rs` | `Device::set_overprint(fill, stroke, mode)`: the `op`, `OP` and `OPM` for the paints that follow. `Device::set_isolated`: the group just pushed is isolated (`/I true`). Both default to no-ops |
| hayro-interpret `interpret/path.rs`, `interpret/text.rs`, `x_object.rs` | `set_overprint` is called where `set_blend_mode` is for fills, strokes (the `sh` operator included), glyphs and images; `set_isolated` after an isolated group is pushed |
| hayro-interpret `color.rs` | `Color::ink_paint`: the inks a color paints, as plate mode separates it (`color::InkPaint`). `Color::spot_alternate`: a spot ink at 100% (`color::SpotAlternate`), CMYK when the alternate space is DeviceCMYK. `Color::opacity` and `Color::is_device_cmyk` |
| hayro-interpret `color.rs` | `color::InkSpace`, `ColorSpace::ink_space` and `ColorSpace::ink_values`: how a space's colors are kept as inks (gray, CMYK, its colorants, `All`, `None`) and colors converted in batches, process color as `Color::ink_paint` converts it. `ColorSpace::components`; `ColorSpace::is_device_cmyk` and `ColorSpace::spot_alternate` public |
| hayro-interpret `types.rs`, `x_object.rs` | `RasterImage::with_inks`: an image's samples in its own space's inks (`InkImage`), `/Decode` and `/Matte` applied, transfer functions left out, with its alpha at the alpha's own size |
| hayro-interpret `interpret/mod.rs` | The `sh` operator drops the shading's `/Background`, which only a shading pattern paints (ISO 32000-2 §8.7.4.5.1) |

Optional content of XObjects, marked `Craft patch (XObject groups)` in hayro-interpret `device.rs`
and `x_object.rs`: `Device::begin_xobject_optional_content` and `end_xobject_optional_content` are
called round a form, image XObject or inline image that is drawn and has an `/OC` entry of its own
(ISO 32000-2 §8.11.3.3), with its dictionary. Both default to no-ops. Tests:
`marked_content_tests::an_xobject_with_a_group_of_its_own_reaches_the_device` and
`a_form_ends_after_its_clip_and_group`.

Marked content language, marked `Craft patch (language)` in hayro-interpret `device.rs` and
`interpret/mod.rs`: `Device::language` receives the `/Lang` text string of a `BDC` sequence's
property list (ISO 32000-2 §14.9.2), inline or named in the resources' `/Properties`, right after
`begin_marked_content` and `actual_text`. It defaults to a no-op. Test:
`marked_content_tests::a_sequences_language_reaches_the_device`.

Text operators, marked `Craft patch (text operators)` in hayro-interpret `context.rs`, `device.rs`,
`interpret/{mod,state,text}.rs`, `font/{mod,type3}.rs` and `pattern.rs`: `Device::begin_text_object`
and `end_text_object` are called at `BT` and `ET` (a text object without an `ET` ends at the next
`BT` or with its content stream), and `begin_text_show` and `end_text_show` round
the glyphs of each `Tj`, `TJ`, `'` and `"`. `TextShow` holds the operator's text knockout (`TK` of a
graphics state parameter dictionary, ISO 32000-2 §9.3.8) and the constant alpha that it fills with
and that it strokes with, if it does. All four default to no-ops. Tests: `text_operator_tests`.
A device whose `groups_text_fill_and_stroke` returns `true` gets text of rendering modes 2 and 6 in
the implicit knockout group of a fill and a stroke (ISO 32000-2 §11.7.4.4): one
group for the operator with text knockout on, and one for each glyph with it off. `hayro`'s renderer
and the PDF reader of `craft-prepress` do. The default is `false`, for a device that composites the
two itself. A fill and a stroke of which one paints nothing (`paints_nothing` in
`interpret/path.rs`: the `None` colorant, or overprinting on a plate it has no ink for) have no group
for paths or with text knockout off. With text knockout on, all glyphs of the operator share a group
for the passes that mark the page. A pass that paints nothing runs outside the group, and there is
no group when neither pass marks the page. A color of an `Indexed` space over the `None` colorant
paints nothing either (`ColorSpace::is_none`).
Tests: `text_operator_tests`, `crates/pdf/tests/text_fill_stroke.rs`, `crates/pdf/tests/plates.rs`
and `crates/prepress/tests/flatten_pdf.rs`.

Repair scan, ported from PdfCraft [4a0b1dd1](https://github.com/storytold/pdfcraft/commit/4a0b1dd15)
(hayro-syntax patch 34, `xref.rs`, #5580): in a table rebuilt by scanning the file, an object whose
header names a generation the reference does not (`3 99999 obj`, or `3 18446744073709551616 obj` as in
poppler-85140-0.pdf) is found by its object number: the header is read leniently (an unreadable
generation is 0), each scanned object is also filed under generation 0 (a real `N 0 obj` is never
displaced, a later header replaces a stand-in), the object is read back behind the same lenient header,
and enumeration yields one object per location and number. Tests:
`xref::tests::a_rebuilt_table_finds_an_object_whose_header_names_another_generation` and
`a_rebuilt_tables_generation_0_stand_in_is_not_a_second_object`.
Cross-reference offsets past 2 GiB (`xref.rs`): the offset after the last `startxref`, and a trailer's
`/Prev` (also when it is a reference to an object that holds the offset), were read as `i32`, so in a
file larger than 2147483647 bytes an offset past that was refused, the file was taken for damaged and
its table was rebuilt by scanning all of it (about three minutes for a 2.6 GiB file). They are read as
`usize` (`/Prev` and a hybrid file's `/XRefStm` as `i64` first, then `usize`). Tests:
`xref::tests::find_last_xref_reads_an_offset_past_2_gib`,
`xref::tests::prev_reads_an_offset_past_2_gib`,
`xref::tests::prev_as_reference_to_an_object_holding_an_offset_past_2_gib_reads_that_offset`,
`xref::tests::xref_stm_reads_an_offset_past_2_gib` and
`xref::tests::xref_stm_that_is_negative_is_out_of_range`.
Streams without a readable `endstream`, ported from PdfCraft
[bfaa20db](https://github.com/storytold/pdfcraft/commit/bfaa20db2) and
[9e29af78](https://github.com/storytold/pdfcraft/commit/9e29af784) (hayro-syntax patch 36, in
`object/stream.rs`): a stream with no `endstream` after it (a producer that writes `endstrea`) is the
bytes its `/Length` gives (ISO 32000-2 7.3.8.2), tried before the search for `endstream` so that the
search cannot run on into a later object and take its header and data as this stream's, and only when
the `/Length` ends where the stream would (before `endstream`, a misspelt one or `endobj` where the
object ends too, or the end of the data). `endstream` and the search for it are whole tokens, so
`endstreamer` in the payload does not end a stream. The search keeps this tree's cancellation checks.
Tests: `object::stream::tests::a_stream_without_endstream_is_its_length_before_a_later_one` and
`a_stream_does_not_end_inside_a_longer_word`.
Legacy encryption key length, ported from [PdfCraft #1882](https://github.com/storytold/pdfcraft/pull/1882)
(commit 344ba9f8, marked `PdfCraft patch` in `hayro-syntax/src/crypto/mod.rs`): an encryption
dictionary of revision 2–4 whose `/Length` is above 128 bits is refused with `InvalidEncryption`.
Those revisions take the file key from a 16-byte MD5 hash, so `/V 2 /R 3 /Length 256` sliced past
the hash and panicked on open. Test:
`crypto::pdfcraft_password_tests::legacy_key_length_above_128_bits_is_refused_not_a_panic`.

JBIG2 decode bounds, ported from PdfCraft commits
[85c10051](https://github.com/storytold/pdfcraft/commit/85c100514) (hayro-jbig2 patches 5 to 9),
[82439525](https://github.com/storytold/pdfcraft/commit/824395256) (patch 10) and
[10107d94](https://github.com/storytold/pdfcraft/commit/10107d943) (patch 12), marked `PdfCraft patch`
in `hayro-jbig2`: a page's segments may hold at most 64 MiB (`MAX_RETAINED_WORDS`; regions,
dictionaries, Huffman tables, retained coding contexts), a segment may refer to at most 2^20 symbols
(`MAX_REFERRED_SYMBOLS`), a halftone grid has at most 2^25 cells, a custom Huffman table 2^16 lines,
a stream with its globals 2^20 segments and 2^22 references; a stream may ask for 2^30 units of
decoding work in total (`MAX_WORK`, charged item by item before each is decoded), and an image past a
bound is refused (not drawn) like the other caps; region locations, refinement offsets, symbol corners,
Huffman range lines and integers at the end of an `i32` no longer overflow. The `/JBIG2Globals` change
of 85c10051 for hayro-syntax was already carried here. PdfCraft's raster tests are adapted in
`hayro-jbig2/src/pdfcraft_tests.rs` (`jbig2_decoding_work_is_counted_item_by_item`,
`jbig2_placements_at_the_end_of_an_i32_draw_nothing`); the unit tests in `lib.rs`, `bitmap.rs` and
`decode/symbol.rs` come with the patches. PdfCraft's later JBIG2 follow-ups (b7ec3669, 72e763ad,
e3bc4e85, patch 13 and later) are not part of this port.

JBIG2 follow-ups, ported from PdfCraft after the decode-bound patches above, each marked
`PdfCraft patch` in `hayro-jbig2`: [72e763ad](https://github.com/storytold/pdfcraft/commit/72e763ad1)
(a symbol with no rows costs a step; a refined instance is charged first),
[b7ec3669](https://github.com/storytold/pdfcraft/commit/b7ec3669c) (what an item reads is charged),
[e3bc4e85](https://github.com/storytold/pdfcraft/commit/e3bc4e855) (a height class of no symbols
decodes no bitmap), [0ed33990](https://github.com/storytold/pdfcraft/commit/0ed339901) (only its
`hayro-jbig2` part: `Image::decode_within` takes the work left, so callers can share one allowance),
[01d3479f](https://github.com/storytold/pdfcraft/commit/01d3479f2), [b9e068aa](https://github.com/storytold/pdfcraft/commit/b9e068aa3),
[858ce960](https://github.com/storytold/pdfcraft/commit/858ce9608),
[07f44038](https://github.com/storytold/pdfcraft/commit/07f440388),
[e38b9d18](https://github.com/storytold/pdfcraft/commit/e38b9d182) and
[8717a085](https://github.com/storytold/pdfcraft/commit/8717a085f) (a region past `i32::MAX` is off the page; a
refinement refines the bitmap it is placed on, the page only in its area, and reads 0 past its
reference's width and a reference right of it from its first column),
[58c30af3](https://github.com/storytold/pdfcraft/commit/58c30af31) (a stream that starts with a JBIG2
file header draws) and the `hayro-jbig2` part of
[e2464e14](https://github.com/storytold/pdfcraft/commit/e2464e144) (a dictionary may hold 2^28 symbol
pixels, as a real 14,642 x 8,879 scan needs; `OverflowError::BitmapLimit` and `DecodeError::is_limit` tell
a decoder's limit from damage). Not ported from those commits: the page-wide allowance and the
refused-mask handling in `hayro-syntax` and `hayro-interpret` (0ed33990, 4aa732ea, e2464e14), which rest on
the decoded-image cache of 558ffd7f (a performance change). Tests: those that came with the patches in
`hayro-jbig2`, and PdfCraft's raster tests adapted in `hayro-jbig2/src/pdfcraft_tests.rs`.

A craft-libs patch, labeled `Craft patch` in `hayro-jbig2`, derives these bounds from one figure,
`Limits::max_pixels` (2^28 by default): the pixels of one bitmap (the page, a region, a symbol),
the decoding work of one image (4 × the pixels, 2^30 by default, and never less than the work of
decoding one bitmap within the limit as a refined text instance, with its copy, its text region
and a reference symbol of width 0 in a height class of up to 65535 rows),
a dictionary's symbol pixels, the cells of a halftone grid
(an eighth of the pixels rounded up, 2^25 by default) and the words a page's
segments may hold (two bitmaps of the pixels, 64 MiB by default, plus up to 31 bits of row padding
for each of a bitmap's rows, so a narrow or row-padded region within the limit can be stored).
`Image::new_embedded_with_limits`
opens and decodes an image within a caller's `Limits`; `Image::new` and `Image::new_embedded`
keep the defaults. hayro-syntax's JBIG2 filter passes the document's
`DecodeLimits::max_image_pixels`, and its manifest takes `hayro-jbig2` from `../hayro-jbig2`, so
`cargo test --manifest-path vendor/hayro-syntax/Cargo.toml` builds against the patched decoder.
Each side of a bitmap is still at most 65535. A halftone grid whose array of gray-scale values
would take more than `isize::MAX` bytes is refused with `OverflowError::BitmapLimit` before the
array is allocated; with 32-bit pointers a raised `Limits` can reach that size. The words of a
bitmap (the page included), a gray-scale image's values and a halftone's skip mask are reserved
fallibly, and memory that cannot be reserved is refused with `OverflowError::BitmapLimit`. Tests:
`bitmap::pdfcraft_limit_tests::the_pixel_bound_follows_the_limits`,
`bitmap::pdfcraft_limit_tests::memory_that_cannot_be_reserved_is_refused`,
`bitmap::pdfcraft_limit_tests::a_low_limit_pays_for_a_bitmap_it_allows`,
`pdfcraft_tests::jbig2_a_low_limit_decodes_a_refined_instance_it_allows`,
`pdfcraft_tests::jbig2_a_low_limit_decodes_a_refined_instance_of_a_tall_reference`,
`bitmap::pdfcraft_limit_tests::a_low_limit_allows_a_grid_of_one_cell`,
`gray_scale::pdfcraft_limit_tests::gray_scale_values_past_one_allocation_are_refused_by_a_limit`,
`tests::the_page_and_its_regions_follow_the_limits`,
`tests::a_narrow_region_within_a_low_limit_can_be_stored`,
`tests::two_row_padded_regions_within_the_limit_can_be_stored` and
`tests::a_page_past_the_bounds_is_refused_when_opened` in hayro-jbig2;
`filter::jbig2::tests::the_pixel_limit_given_is_the_one_applied` and
`decode_limits_tests::a_documents_pixel_limit_reaches_the_jbig2_decoder` in hayro-syntax.

A second `Craft patch` in `hayro-jbig2` drops upstream's fixed limit of 10,000 symbol instances a text
region (`SymbolError::TooManyInstances`), which left dense scans blank (storytold/pdfcraft#10667). Each
instance is charged to the decoding work, which bounds them. Test:
`pdfcraft_tests::jbig2_a_text_region_draws_as_many_marks_as_its_work_allows`.

Image-decoding and decryption fixes, ported from PdfCraft pull requests by mtlcl410 that were
open when they were ported (craft-libs #2673). Only their `hayro-syntax`, `hayro-jbig2` and
`hayro-interpret` parts are ported. Code comments keep each pull request's `PdfCraft patch` label
and number. The tests are in the files they name.

| PdfCraft PR | Files | Change | Tests |
|---|---|---|---|
| [#7323](https://github.com/storytold/pdfcraft/pull/7323) | hayro-syntax `filter/dct.rs` | Patch 56: DCTDecode data is read from its first start-of-image marker (`FF D8 FF`), so bytes before it are skipped (ISO 32000-2 §7.4.8): an inline image with more white space after `ID` than §8.9.7's one character, or an XObject whose data starts with a newline. Data with no marker is read as before and still fails | `filter::dct::pdfcraft_tests::bytes_before_the_start_of_image_marker_are_skipped`, `an_inline_jpeg_after_more_white_space_than_one_decodes`, `data_without_a_start_of_image_marker_does_not_decode` |
| [#7060](https://github.com/storytold/pdfcraft/pull/7060) | hayro-syntax `crypto/mod.rs` | Patches 48, 49 and 57, the renderer side of reading encrypted files as craft-pdf's `cos` and `crypt` read them (craft-libs #1343; code comments name them `pdfcraft-cos` and `pdfcraft-crypt`, as before the move). Patch 48: `/V`, `/R`, `/Length` and `/P` are read as integers or reals with no fraction; no `/V` is RC4 with `/Length` and no `/P` is -1; the `/V 4` key length comes from the crypt filter in use, and a revision 2–4 length outside 40–128 bits is clamped (ISO 32000-2 Table 20); a revision 2–4 password also tries its PDFDocEncoding bytes with the characters it lacks dropped; `/EncryptMetadata false` also tries the key derived with metadata; a longer revision 2 `/U` and R5/R6 `/OE` and `/UE` are read on their first 32 bytes (Table 21). Patch 49: a `/CFM` other than `None`, `V2`, `AESV2` or `AESV3` (`Identity` included) that strings, streams or embedded files use is reported as an unsupported algorithm (Table 25), and no `/CFM` is `None`. Patch 57: `/CFM /AESV3` with a 128-bit key derives each object's key as for `AESV2` (§7.6.3.2, §7.6.3.3). Craft patch: the zero padding a `/V 4` file key shorter than 16 bytes gets for AES (pdf.js issue 19484) is applied only where AES decrypts, so a `/CFM /V2` filter with a 40-bit key decrypts with RC4 and the key as authenticated (§7.6.3.2, Algorithm 1) | `crypto::pdfcraft_password_tests::legacy_passwords_are_tried_as_given_then_in_pdf_doc_encoding`, `an_oe_and_ue_of_48_bytes_unlock_with_their_first_32`, `legacy_key_lengths_outside_40_to_128_bits_are_clamped_not_a_panic`, `a_crypt_filter_method_that_cannot_be_decrypted_is_reported`, `aesv3_with_a_128_bit_key_derives_each_objects_key_as_for_aesv2`, `encryption_entries_are_read_as_the_document_model_reads_them`, `keys_the_document_model_accepts_open`, `a_v4_rc4_filter_with_a_40_bit_key_decrypts_with_that_key`, `a_v4_key_length_comes_from_the_filter_in_use` |
| [#7316](https://github.com/storytold/pdfcraft/pull/7316) | hayro-jbig2 `bitmap.rs`, `decode/symbol.rs`, `lib.rs`; hayro-interpret `x_object.rs`, `cache.rs`, `interpret/mod.rs` | A symbol dictionary may hold more than 65,535 symbols (T.88 gives SDNUMEXSYMS and SDNUMNEWSYMS 32 bits): its counts are held to the words the page may still retain before anything is reserved, and its lists reserve at most 65,536 entries up front. A dictionary's symbol pixels have no bound of their own any more (the `Limits::max_pixels` figure above still bounds each bitmap it makes): the decoding work and the retained words bound them. A height class collective bitmap is bounded by its pixels and height, not by the 65,535 bound on a bitmap's width (`Bitmap::new_collective`). Its other change, no fixed count of a text region's instances, reached `main` separately and is described above this table. A JBIG2 image drawn on its own, a stencil mask included, that one of the decoder's limits refuses is reported as `ContentTruncated`, as a picture's mask so refused is (ISO 32000-2 §7.4.7), and its failure is kept by the decoded-image cache as its stream's own | `decode::symbol::tests::symbol_counts_are_held_to_what_the_page_retains`, `bitmap::pdfcraft_limit_tests::a_collective_bitmap_is_bounded_by_its_pixels_not_its_width`, `pdfcraft_tests::jbig2_a_symbol_dictionary_holds_as_many_pixels_as_its_work_and_words_allow`, `jbig2_a_symbol_dictionary_holds_more_than_65535_symbols`, `jbig2_a_collective_bitmap_is_as_wide_as_its_symbols_together` in hayro-jbig2; `a_jbig2_image_drawn_on_its_own_that_a_decoder_limit_refuses_is_content_left_out` in `crates/pdf/tests/jbig2_images.rs` |
| [#7440](https://github.com/storytold/pdfcraft/pull/7440) | hayro-jbig2 `bitmap.rs`, `lib.rs`; hayro-syntax `filter/jbig2.rs`, `filter/mod.rs`, `object/stream.rs`; hayro-interpret `x_object.rs`, `cache.rs`, `interpret/mod.rs` | hayro-jbig2 patch 19, hayro-syntax patch 53, hayro-interpret patch 113. A JBIG2 image past the document's pixel limit (`DecodeLimits::max_image_pixels`, 2^28 by default) and of up to 2^29 pixels (`MAX_REDUCED_JBIG2_PIXELS`) is decoded at a reduced size when its caller asks (`Stream::decoded_image_reduced`, or `decoded_image_reduced_and_cut`, which the interpreter calls to learn of a decode limit's cut too; a method rather than a field of `ImageDecodeParams`, so callers that build that struct field by field keep compiling): each block of the smallest whole factor that brings it within 2^25 pixels, or within a lower document pixel limit (a page no factor up to 64 brings there is refused as content left out, taking a masked picture with it), is averaged into an 8-bit gray sample as the page is read out, and drawn over the same area (ISO 32000-2 §8.9.5). This builds on the `Limits` above rather than adding a second pixel limit: `Limits::with_max_page_pixels` lets the page bitmap alone reach 2^29, while every other bitmap, the decoding work and the retained words keep `Limits::max_pixels`. Not an indexed image, a colour-keyed one, or one with a side past 65,535. The reduced samples are held to the stream's byte limit, as the filter's other outputs are, and an image refused at it is recorded as refused at its stream's own limit. An image refused for its size before decoding, in any filter, is reported as `ContentTruncated` instead of `ImageDecodeFailure`, and so is a reduced image a decoder limit refuses. A soft mask between the reduced and the full size is averaged to the drawn size, and one larger than a reduced image's actual page is kept whole, so the alpha of one draw isn't reused for another. The JBIG2 samples cache keeps a reduced decode apart from a full-size one (`Jbig2Key::reduced`) | `bitmap::pdfcraft_limit_tests::a_page_bound_raises_the_page_alone`, `tests::a_page_read_reduced_may_pass_the_bound_on_a_bitmap`, `tests::a_region_keeps_the_bound_on_a_bitmap_when_the_page_passes_it` in hayro-jbig2; `filter::jbig2::tests::a_reduced_size_is_the_smallest_whole_factor_within_2_to_the_25_pixels`, `the_reducer_averages_each_block_into_its_share_of_white`, `a_jbig2_image_past_the_pixel_limit_is_decoded_reduced_when_asked`, `a_reduced_size_keeps_a_lower_document_pixel_limit` in hayro-syntax; `jbig2_images_past_the_full_size_bound_are_drawn_reduced`, `a_jbig2_image_is_reduced_within_a_lower_document_pixel_limit`, `a_jbig2_soft_mask_past_the_full_size_bound_is_drawn_reduced`, `a_jbig2_soft_mask_no_reduction_brings_within_the_pixel_limit_takes_its_picture`, `images_too_large_to_decode_are_reported_as_content_left_out`, `a_reduced_jbig2_image_averages_each_block_of_pixels`, `a_reduced_jbig2_image_keeps_a_soft_mask_for_each_size_it_is_drawn_at`, `a_reduced_jbig2_image_of_another_size_than_its_dictionary_keeps_its_soft_mask`, `decodes::a_reduced_jbig2_image_is_decoded_once_for_every_size_it_is_drawn_at`, `decodes::a_reduced_jbig2_image_its_stream_refuses_is_decoded_once` in `crates/pdf/tests/jbig2_images.rs` |

## Craft review note: the one direct `unsafe`

`hayro-syntax/src/page.rs` holds the snapshot's only direct `unsafe` block: a
`core::mem::transmute` of `&XRef` to `&'static XRef` in the page cache. The vendored crates are
outside the workspace's `forbid(unsafe_code)`, so it compiles. Its safety argument is the field
order of the owning struct together with the `Arc<XRef>` outliving the borrow. Treat it as an
audited exception, not a pattern to copy: if the caching code is re-synced, re-read that
invariant and re-run the PDF tests that drop pages while a cache entry is live.

`hayro-syntax` also has an `unsafe` cargo feature that pulls in `flate2`, `memchr` and
SIMD-capable decoders. `craft-pdf/read` depends on it with `default-features = false,
features = ["std"]`, so the feature stays off; a review of the resolved graph should keep it
that way. The CI check for that resolved feature set is a CI change under AGENTS.md rule 11 and
is proposed separately rather than in a fix pull request.

## Viewport cull (craft-libs #3434)

A craft-libs patch, labeled `Craft patch (viewport cull)` in code comments, adapted from pdfcer
(MIT, same author as the change) commits e36f96e0 (forms) and 8d787709 (images), rewritten to
hayro's device and context types. `hayro-interpret` adds `Device::culls_outside_view` (default
`false`) in `device.rs`; `Do` in `interpret/mod.rs` asks it, and `x_object.rs` decides whether the
XObject's box lies wholly outside the context area, before `XObject::new` decodes it. `hayro`'s
`Renderer` opts in for a page's own content, not during an ink pass, in a Type 3 glyph, a tiling
cell or a soft mask. Nothing is skipped while an `ink_sink` is set. The same change restores
`in_type3_glyph` after a glyph that shows another glyph, instead of clearing it, so the rest of the
outer glyph keeps glyph rules. Tests: `crates/pdf/tests/interpretation.rs`, `plates.rs` and
`upstream_raster.rs`.

## Overdeep dictionary entries (PdfCraft #5320)

Content-stream operands pass a nesting refusal back to the tokenizer so callers can detect incomplete content. The recovery described below applies to document dictionaries.

Ported PdfCraft hayro-syntax patch 29 from approved head `656e07aeedd9a215740b9f08f930c8a2d456b8a4` of #5320 (MIT OR Apache-2.0). Only an object’s outermost dictionary can omit a wholly unparsed value after a nesting refusal; malformed or unclosed values still fail. The shared 64-level cap, reader cancellation checkpoints and decode limits stay in effect. The iterative skip records delimiter kinds in a bit vector bounded by the input length and continues to read through the cancellable reader. Unit regressions cover arrays, dictionaries and mixed containers at 10,000 levels, whole direct-resource omission versus independently parsed resource objects, rotation/appearance omission, matching parse/skip acceptance, malformed values, strings/comments and the existing cap. Synthetic data only. Recovery rejects unmatched closing delimiters. Duplicate keys follow last-entry semantics in eager and lazy indexes, including when the last value is omitted.

Related open #2538 separately repairs content arrays and tracks nesting refusal for that purpose. Neither PR depends on the other; when combining, reconcile the refusal flag/accessors so both recovery paths see depth failures without accepting malformed content.

## Paint-time tiling opacity (PdfCraft #5318)

Ported from approved PdfCraft head `8b1d5f96a8f293e7280169b2d57fbbc8d93c7e41` (MIT OR Apache-2.0). `hayro-interpret` patch 107 stores `ca`/`CA` at paint time; `hayro` patch 79 fades the rendered cell and keys its cache by opacity, including the single-cell path. Stencil and knockout shape paints clear the opacity. Two synthetic renderer regressions in `hayro/src/lib.rs` preserve the original fill/stroke, differing `ca`/`CA`, ordering and single-cell checks; no external fixture was added.

## Packed grayscale images

The interpreter expands complete, unmasked one-bit DeviceGray rows directly to grayscale samples for the default or inverted Decode array. It avoids the intermediate component and RGB buffers. Images with masks, transfer functions, other Decode arrays or incomplete samples keep their existing decoding path. A synthetic PDF regression in `crates/pdf/tests/interpretation.rs` exercises the actual interpreter and checks row padding, inversion and the existing masked and truncated cases.

If the grayscale buffer cannot be reserved, the interpreter reports an image decoding failure and permits a later request to retry. Vendor unit tests exercise the warning and the successful retry followed by a cache hit using a deterministic reservation failure.

## Image masks and the soft mask of the graphics state

A craft-libs patch, labeled `Craft patch (image masks and the soft mask)` in code comments (storytold/vectorcraft#14502, craft-libs #11556). An image with a color key `/Mask` is drawn through the soft mask of the graphics state as well. ISO 32000-1 §11.6.4.3 has either form of mask in the image dictionary replace that soft mask, but Ghostscript, PDFium, MuPDF and Poppler apply both for a color key. An image's `/SMask`, the opacity in JPEG 2000 data that `/SMaskInData` 1 or 2 selects, and a stencil `/Mask` still replace it. `/SMaskInData 0`, the default, no longer counts as a mask, and neither does the key on data that is not JPEG 2000 (Table 89) or that has no opacity. The headers of the data tell the last case before the image is drawn (`Stream::image_has_opacity` in `hayro-syntax`), and are read only for an image under a soft mask or in a knockout group. The headers of an image whose dictionary gives more pixels than `DecodeLimits::max_image_pixels` are not read, since that image is not drawn. In these cases, an image with no other mask keeps the graphics state's soft mask and replaces the artwork beneath it in a knockout group.

In a knockout group, a color keyed image that is faded by the soft mask or the fill opacity replaces the artwork beneath the part its key leaves, and keeps the artwork beneath the rest. With `/AIS true` the soft mask and the fill opacity are shape as well, so an unmasked or color keyed image keeps the artwork where they hide it. `Device::knockout_image_shape` receives the opacity, soft mask and blend mode for this, and `RasterImage::is_color_keyed` tells the two kinds of image apart. A device that has only `knockout_image` still gets the unmasked images there. `hayro`'s renderer has shapes and needs neither method (see the last section). An image or a group in a knockout group no longer blends with what the group drew before it. `RenderSettings::max_coverage` counts the whole 4 × 4 tiles in which coverage is stored. Tests: `crates/pdf/tests/image_soft_masks.rs`.

An uncolored Type 3 glyph (`d1`) keeps the soft mask of the text for all that its procedure draws (`Type3ShapeGlyphDevice` in `font/type3.rs`). A stencil or a transparency group in the glyph used to lose it, and so did a fill-and-stroke operator with `/AIS true` or in a knockout group. A stencil or a group in such a glyph is drawn in a transparency group with the text's fill opacity, soft mask and blend mode, as one outside a glyph is, when one of them has an effect or the glyph is in a knockout group. In a knockout group the fill opacity of a stencil counted as shape before, whatever `AIS` said. A device whose `collects_type3_glyph_shapes` is `true` still gets what is drawn without the group. Tests: `crates/pdf/tests/knockout_shape.rs`.

## Images the renderer leaves out

A craft-libs patch, labeled `Craft patch (skipped images)` in code comments. `hayro`'s renderer draws images of at most 2^28 pixels (`MAX_IMAGE_PIXELS`), whatever `DecodeLimits` allows, and its pixmaps hold at most 65,535 pixels a side. An image past the pixel limit, one that does not fit a pixmap at the size it is drawn, or one whose sample buffers can't be allocated is left out and reported as `InterpreterWarning::ImageDecodeFailure`; before, it was only logged. `Renderer` holds the page's `warning_sink` and passes it to the renderers of alpha masks, soft masks, tiling cells and ink passes. A stencil's color buffer and the staging image of an alpha mask are allocated only when the stencil or mask passes the limits at the size it is drawn (`raster_plan`). An image that is skipped before it is decoded, because it lies off the canvas or is collapsed to no area, is not reported. The collapse test (`is_flat`) allows for the rounding of dividing the image's matrix by the image's size. The off-canvas test has a margin of a few pixels, so an image just outside the canvas can be reported, as one that fails to decode there already was. In a knockout group an image left out because it exceeds a limit or its sample buffers can't be allocated replaces nothing. An image that is drawn replaces the device pixels it paints: those of its snapped rectangle when it is snapped, and every pixel its edges touch otherwise. The image of a Type 3 glyph has a transparent frame, which replaces nothing. Tests: the `skipped_image_tests` modules in `hayro/src/lib.rs` and `hayro/src/renderer.rs`.

## Knockout groups: shape and opacity

A craft-libs patch, labeled `Craft patch (knockout groups)` in code comments of `vello_common`, `vello_cpu`, `hayro-interpret` and `hayro`. It replaces the clears of PdfCraft #2974 and #4898, which emptied the shape of an element first and then drew the element over it. An element of shape `f` now leaves `1 - f` of what its knockout group holds and adds the element drawn over the group's initial backdrop, in one step (ISO 32000-2 §11.4.6), so partial coverage applies once.

`vello_cpu` keeps the shape of an element in a second buffer with the layout of a blend buffer (`Fine::shape_buf`), whose alpha channel is the shape. The kernels that draw the blend buffers draw it too, and `FineKernel::knock_out` is the one new kernel. The buffers of a wide tile exist only from the element that is drawn inward (`LayerKind::Shaped` and `LayerKind::ShapedFiltered`); a scene without a knockout group allocates none and has none of the new commands (`Cmd::Shape`). They are 4 KiB each in the 8-bit pipeline, reused from tile to tile, and there is one for each layer nested in the element, as there is one blend buffer for each layer. `RenderContext::start_knockout_group` makes the layer just pushed a knockout group, and with `over_backdrop` starts it as a copy of what is under it. `RenderContext::set_alpha_is_shape` tells whether the alpha of the paints and the opacity and mask of the layers that follow are part of their shape. Only the single-threaded dispatcher supports both. The clip path of an element bounds its shape. The shape of a layer with a filter, in an element or as one, is the alpha that the filter leaves (`Fine::unpack`), so an opacity in such a layer counts as shape. A knockout group itself can't have a clip path or a filter.

`hayro-interpret` tells a device the alpha source parameter (`AIS`, §11.6.4.3) of every paint and group (`Device::set_alpha_is_shape`), and `RasterImage::with_rgba_and_shape` tells with the decoded image whether its own alpha is shape: that of an explicit mask or a color key always is, and a soft mask only with `AIS`. `/SMaskInData` selects a soft mask only when the data has an opacity, which the decode finds out. `Device::push_knockout_over_backdrop` replaces the passes, one for each blend mode, of a knockout group that is not isolated: the content is interpreted once. It is called for a group that is entered at full opacity, without a soft mask and in Normal mode, and that is not an element of a knockout group itself. Any other group that is not isolated starts transparent, as before, so its elements don't blend with what is under it. `Device::knockout_shape`, `begin_knockout_erase`, `end_knockout_erase`, `begin_knockout_pass`, `end_knockout_pass`, `begin_nested_content` and `end_nested_content` are gone. `Device::knockout_erase_wanted` stays, since VectorCraft's importer uses it: it is asked before each transparency group, and `true` gives the group a layer of its own.

`hayro`'s renderer draws each element once (`Renderer::paint_path`), so a render budget (`RenderSettings::max_coverage`) has room for all of an element or for none. A path goes straight into the group where that gives the same pixels. A group that blends in DeviceCMYK is drawn on canvases of its own, and inside a knockout group a third pass there finds its shape; the bands it is drawn in are a third smaller for that. Its color and its shape are two draws, so `RenderContext::room_to_draw_twice` tells first whether both fit the budget. 

The shape of a tiling pattern is that of what its cell draws (§8.7.3): nothing in a gap, and all of a paint that has an opacity in the cell. Inside a knockout group the cell is drawn a second time, over an opaque fill that it knocks out, which gives its shape less its alpha (`Renderer::tiling_cell` with `rest`). `Renderer::add_tiling_shape` adds that to the shape of the pattern in a second draw, which is left out where every paint of the cell is opaque. The render budget must have room for two draws in both cases. A paint in the `None` colorant is not drawn at all (`is_none_color`), so it has no shape in a group or in a cell (§8.6.6.4). That includes the text of an uncolored cell: `StencilPatternDevice` in `hayro-interpret` hands on glyphs in the paint of the pattern (`Craft patch (uncolored cells)`), as it does paths. Before, they had the initial black (`crates/pdf/tests/text_fill_stroke.rs`).

The transparent frame of a Type 3 glyph's image (`GLYPH_IMAGE_FRAME`) is told from the image by its alpha alone. In a knockout group an image whose alpha is not shape is therefore drawn without the frame, as it is outside a glyph (`Renderer::prepare_raster`).

Tests: `crates/pdf/tests/knockout_shape.rs` (expected colors computed from the formula), in `hayro/src/lib.rs` the bytes that a band of a DeviceCMYK group holds with and without its shape, and in `vello_cpu`'s `dispatch/single_threaded.rs` the formula, the same pixels from the scalar and the SIMD code, elements with a clip path or a filter, and the number of shape buffers.

## What stays in a content stream

A craft-libs patch, labeled `Craft patch (stream state)` in code comments of `hayro-interpret`. `Context::enter_stream` and `leave_stream` keep the state of a page, form, pattern cell or glyph procedure that `q` and `Q` do not save apart from that of its caller. They did so for the pending text clip, the text object, `AIS` and the unmatched `Q`. They now also do it for the current path, for the clip that a `W` or `W*` leaves pending, and for marked content: an `EMC` without a sequence in the same stream is ignored, and a sequence that is still open at the end of its stream ends there, also for the device (ISO 32000-2 §14.6.1). Hidden content that a form left open hid the rest of the page before. This replaces the copy of the visibility stack that #4898 kept for its knockout groups. Tests: `hayro-interpret/src/marked_content_tests.rs`.

## Codes a CMap leaves unmapped

A craft-libs patch, labeled `Craft patch (unmapped codes)` in code comments of `hayro-cmap` and `hayro-interpret` (`font/cid.rs` and `font/mod.rs`, PdfCraft #11907). A character code that lies in the CMap's codespace but has no CID takes all its bytes and draws `.notdef` (ISO 32000-2 §9.7.6.3); `CMap::in_codespace` tells whether a code of a length is in a codespace range. Before, it was stepped over by one byte, and its other bytes joined the next code. A code that has a CID is read whether or not a codespace range holds it, and a byte that starts neither kind of code is still stepped over alone. A code keeps its length after it is read (`CharCode`), so `<41>` and `<0041>` each have their own CID and width. For a character-code-indexed `/ToUnicode` map, `CMap::lookup_bf_string_of_len` first reads bf entries of the code's length. If another length has the same code value and a CID, the fallback uses `CMap::lookup_cid_code_in_ranges` to read numeric destinations of the code's own length from CID and `.notdef` ranges, including inherited ranges. Otherwise, the fallback uses the length-independent lookup. Tests: `crates/pdf/tests/interpretation/unmapped_codes.rs`.

## CMaps that use another CMap

A craft-libs patch, labeled `Craft patch (used CMaps)` in code comments of `hayro-cmap` and `hayro-interpret` (`font/mod.rs` and `font/cid.rs`). `read_cmap` reads the CMap that the `/UseCMap` entry of an embedded CMap's stream dictionary names or holds (ISO 32000-2 §9.7.5.3), for `/Encoding` and for `/ToUnicode` (§9.10.3). That CMap gives the codes, and where its user has no codespace ranges also the ranges, that the user leaves out. Its writing mode does not count. A CMap that the data of the stream names with `usecmap` counts where the dictionary gives none, or one that can't be read or has no entries. With the `logging` feature of `hayro-interpret`, a `/UseCMap` entry that can't be used is logged as a warning. A stream that uses itself through the `/UseCMap` entries of other streams is read once. Any chain is read up to `hayro_cmap::MAX_NESTING_DEPTH` CMaps, and a binary CMap that uses one past that limit is left out too. A CID above 65535 has no glyph. Its code draws `.notdef`, except in a substitute font that has a glyph for the text of the code. Bytes of a `/CIDToGIDMap` stream after the entry of CID 65535 are ignored. `CMap::parse_with_base` takes the used CMap, and `CMap::is_empty` tells one that gives nothing. A `.notdef` range is for the codes that no CMap of the chain maps (§9.7.6.3), so it does not hide a CID of the used CMap. Tests: `crates/pdf/tests/interpretation/used_cmaps.rs`.

## Glyphs that several codes show with different widths

A craft-libs patch, labeled `Craft patch (outline widths)` in code comments of `hayro-interpret` (`font/`). A font that stands in for one the PDF doesn't embed fits a glyph to the width of the character code that it is drawn for. In one of the 14 standard fonts that is the width in the standard metrics, in another simple font the `/Widths` entry where it is narrower than the glyph, and in a composite font with an OpenType substitute the `/W` entry of the CID. All other glyphs keep their own width. `OutlineFont::outline_width` returns the width given for a code, and `OutlineGlyph::identifier` includes it, so the renderer's outline cache keeps an outline for each of these widths. Tests: `crates/pdf/tests/interpretation/outline_widths.rs`.

## PNG palettes that end inside a color

A craft-libs patch, labeled `Craft patch (PNG palettes)` in code comments of `vello_common`. `png` 0.18 panics when it expands a palette that ends inside a color. `Pixmap::from_png` returns an error for an indexed PNG with such a palette. The `vello_cpu` paints example calls this function to load an image for a pattern. Test: `pixmap::pdfcraft_tests::a_png_with_a_cut_palette_is_an_error` in `vello_common`.
