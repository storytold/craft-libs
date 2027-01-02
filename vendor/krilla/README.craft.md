# Local Krilla 0.8.2 fork

This is the crates.io Krilla 0.8.2 package (MIT OR Apache-2.0), upstream commit
`3ffdf0588cf98050aad6edba51ca70162e1fb5b5`, with the patches listed below. Registry
bookkeeping files, `Cargo.lock` and the redundant original manifest are omitted. Upstream
MIT/Apache license texts are retained under `../../licenses/pdf-writer`; the registry package
itself omits those texts. Its examples and four CC0 ICC profiles are retained without changes.

## Patch ledger

| File | Patch | Touches |
|---|---|---|
| `patches/01-unwind-safe-drop.patch` | Unwind-safe drop | `document.rs`, `error.rs`, `lib.rs`, `page.rs`, `serialize.rs`, `surface.rs` |
| `patches/02-group-color-space.patch` | Blending color space | `error.rs`, `graphics/{graphics_state,image,mask,tiling_pattern,xobject}.rs`, `lib.rs`, `page.rs`, `pdf.rs`, `resource.rs`, `serialize.rs`, `text/type3.rs` |
| `patches/03-overprint.patch` | Overprint | `configure/{PDF_A2.md,PDF_A4.md,validate.rs}`, `content.rs`, `graphics/{blend,graphics_state}.rs`, `surface.rs` |
| `patches/04-knockout.patch` | Knockout groups | `content.rs`, `graphics/{blend,xobject}.rs`, `surface.rs` |
| `patches/05-soft-mask-backdrop.patch` | Soft-mask backdrop and transfer function | `configure/{PDF_A2,PDF_A4}.md`, `graphics/mask.rs` |
| `patches/06-device-n.patch` | DeviceN colors | `configure/{PDF_A1.md,PDF_A2.md,PDF_A4.md,validate.rs}`, `graphics/{color,device_n,mod,paint}.rs`, `serialize.rs` |
| `patches/07-device-n-images-shadings.patch` | DeviceN images and shadings | `graphics/{image,paint,shading_function}.rs` |
| `patches/08-print-output-intent.patch` | Print output intent and PDF/X markers | `chunk_container.rs`, `configure/{PDF_A1.md,PDF_A2.md,PDF_A4.md,validate.rs}`, `interchange/metadata.rs`, `lib.rs`, `serialize.rs` |
| `patches/09-rendition-class.patch` | Master rendition in XMP | `chunk_container.rs` |
| `patches/10-mesh-gradients.patch` | Mesh gradients | `content.rs`, `error.rs`, `graphics/{mask,paint,shading_function}.rs`, `serialize.rs`, `surface.rs` |
| `patches/11-png-decode-cap.patch` | PNG decode cap | `graphics/image.rs` |
| `patches/12-optional-content.patch` | Optional content | `chunk_container.rs`, `configure/{PDF_A1,PDF_A2,PDF_A4,PDF_UA1}.md`, `configure/validate.rs`, `content.rs`, `error.rs`, `graphics/{mod,optional_content}.rs`, `lib.rs`, `resource.rs`, `serialize.rs`, `surface.rs` |
| `patches/13-annotation-bounds.patch` | Annotation and destination bounds | `error.rs`, `interactive/{annotation,destination}.rs`, `page.rs`, `serialize.rs` |
| `patches/14-devicen-pdf-version.patch` | DeviceN attributes by PDF version | `graphics/device_n.rs` |
| `patches/15-pdfx-conformance.patch` | PDF/X conformance key | `serialize.rs` |
| `patches/16-modification-date.patch` | Modification date | `interchange/metadata.rs` |
| `patches/17-color-precision.patch` | Color precision | `graphics/{color,shading_function}.rs` |
| `patches/18-subset-os2.patch` | Embedding permissions in TrueType subsets | `text/cid.rs` |
| `patches/19-image-row-prediction.patch` | Sampled-image row prediction | `graphics/image.rs`, `stream.rs` |
| `patches/20-actualtext-latin-combining.patch` | Keep a decomposed Latin accent and its next letter together for extraction | `content.rs`, `text/group.rs` |
| `patches/21-actualtext-interword-space.patch` | Keep a mapped space between forward replacement spans | `content.rs`, `text/group.rs` |
| `patches/22-custom-structure-types.patch` | Application-named structure types with a role-map entry | `interchange/tagging/{fmt,generated,mod,tag}.rs`, `serialize.rs` |
| `patches/23-luma-mask-group-cs.patch` | Grayscale group color space for shading opacity soft masks | `graphics/{mask,xobject}.rs` |
| `patches/26-free-written-chunks.patch` | Each chunk is freed once it is written to the file | `chunk_container.rs`, `pdf.rs` |
| `patches/27-device-n-registration.patch` | DeviceN colors that hold registration | `graphics/{color,device_n,shading_function}.rs` |
| `patches/28-png-palette-length.patch` | PNG palettes that end inside a color | `graphics/image.rs` |
| `patches/29-separation-images.patch` | Images in the tints of one spot color | `graphics/image.rs` |
| `patches/30-replacement-text.patch` | One replacement text for glyphs drawn in several calls | `content.rs`, `error.rs`, `graphics/optional_content.rs`, `surface.rs`, `text/group.rs` |
| `patches/31-actualtext-whole-word.patch` | Whole-word replacement text around a decomposed Latin letter | `text/group.rs` |

Each patch applies with `patch -p1` from this directory, in numeric order, to the pristine
crate. `SOURCE.json` records, for every retained file, the upstream hash (`upstream_sha256`)
and the hash after all patches (`sha256`), plus the hash of the `.crate` download
(`crate_sha256`).

Every change to `src/` updates its patch file, this ledger and `SOURCE.json` in the same
commit. To take a new Krilla release: unpack the crates.io package, apply the patches in
order, drop the ones the release makes unnecessary, regenerate `SOURCE.json`, and rerun the
craft-pdf and plate-test suites.

## 01: unwind-safe drop

The patch changes two destructors: `Surface::drop` and `Page::drop` return early
when `std::thread::panicking()` is true. Drawing can panic with an unfinished
transform, clip, isolated group or tagged section. Finalizing that state during
unwind can panic a second time and abort before an outer catch can recover.
Discarding the unfinished state permits native unwind recovery. Cleanup marks the
serialization context poisoned until it completes successfully, preserving any prior
poison. Document::finish returns KrillaError::Poisoned after failed cleanup, including
explicit surface finalization, even if a caller retains the writer after a narrow
catch. A caller must still discard other captured app state after a panic. Normal
finalization, including checks for unbalanced state, remains unchanged.

Public marker constants, `CRAFT_UNWIND_SAFE_DROP` and `CRAFT_UNWIND_POISONING`, let craft-pdf reject an accidentally
unpatched dependency at compile time. Consumers must copy the Krilla root patch
from the craft-pdf README because Cargo ignores dependency workspaces' patches.

The shared writer's native subprocess regression covers the previously aborting
cleanup and a successful fresh export afterward. Native and WASM export tests
cover the unchanged successful path. WASM aborts, aborting panic configurations
and process-wide allocation failures remain outside unwind recovery.

## 02: blending color space

Upstream gives every transparency group an RGB `/CS` and writes no page group, so
transparency over CMYK content blends in RGB and comes back with all four process inks
(K50 over C100 separates as roughly C84 M34 Y33 K37 instead of C50 K50).

`SerializeSettings::group_color_space` chooses the blending space. `GroupColorSpace::Rgb`,
the default, writes the same groups and page dictionaries as upstream. With
`GroupColorSpace::Cmyk`:

- Content groups (`draw_masked`, `draw_opacified`, `draw_isolated`, `Graphic`) write no `/CS`
  and inherit the page group.
- A page that uses transparency gets `/Group <</S/Transparency/CS …>>`: DeviceCMYK, or the
  `cmyk_profile` ICC space when `no_device_cs` is set. Opaque pages get no page group, so
  they stay valid for PDF/X-1a and X-3.
- Soft-mask source groups have no parent, so they name their own space: DeviceCMYK, or
  sGrey when `no_device_cs` is set. Through a CMYK profile K 100% is not black, so an ICC
  CMYK mask group would give the default black backdrop a luminosity above 0, and the masked
  object would show where the mask content paints nothing. The XObject `Repr` carries a
  `GroupRole` (content or mask source) for this.
- Pages placed as XObjects (`draw_pdf_page`) get an isolated group without `/CS`; the RGB
  color space is not registered. The source page's own group is dropped, as before;
  krilla #410 (unreleased, needs hayro-write 0.8) keeps it.
- `no_device_cs` without a `cmyk_profile` fails at `Document::finish` with
  `KrillaError::MissingGroupCmykProfile`.

Which pages blend is tracked by object reference, because cached objects are serialized
once: transparent graphics states (alpha below 1, a blend mode other than Normal, a soft
mask), group XObjects, images with alpha and embedded pages are recorded when written,
and so are forms, tiling patterns and Type 3 fonts whose resources include one of these.
A page blends when its resources name a recorded object.

Tests: `crates/pdf/tests/print_color.rs`, and the plate-test scenes S06, S07, S08, S10,
S15 and D04.

## 03: overprint

Upstream writes no overprint entries, so separated output knocks out every plate under an
object; a [Black] rect over C100 prints K100 instead of C100 K100.

`Surface::push_overprint(Overprint { fill, stroke, nonzero })` pushes overprint settings
like `push_blend_mode`: no group, popped with `Surface::pop`. Paths, text and images drawn
in between get an ExtGState with `/op` (fill), `/OP` (stroke) and `/OPM` (1 when `nonzero`,
otherwise 0). All three entries are always written, so an inner push replaces an outer one
completely and a RIP never inherits OPM 1 from an enclosing state. Groups pushed inside
inherit the settings through the `Do` that paints them. Overprint is not a field of `Fill`
or `Stroke`, because apps build those as struct literals.

The ExtGState `Repr` carries `overprint_fill`, `overprint_stroke` and `overprint_mode`;
`empty`, `combine` and `serialize` handle them like the other entries. Overprint is
not transparency: it marks no page as blending.

Validation: ISO 19005-2 and 19005-4 (6.2.4.2) forbid OPM 1 when an ICCBased CMYK color
space is used for a side that overprints. Validated PDF/A export writes all CMYK as
ICCBased, and the graphics state doesn't know the colors painted under it, so OPM 1 with
`/op` or `/OP` true under `no_device_cs` registers `ValidationError::OverprintModeIccCmyk`,
which PDF/A-2, A-3 and A-4 prohibit. PDF/A-1 and PDF/UA allow it. ISO 32000-1 (8.6.7)
applies OPM 1 to DeviceCMYK only, so under `no_device_cs` it has no effect in a PDF 1.7
reader; `Overprint::nonzero` says so.

Tests: `crates/pdf/tests/print_color.rs`, and the plate-test scenes S01, S03, S04, S12,
S16, D06 and D10.

## 04: knockout groups

Upstream can only push isolated groups, so objects overlapping inside a group always
composite with each other; a knockout group of a 50% cyan and a 50% magenta circle over
yellow separates as C25 M50 Y25 where they overlap instead of M50 Y50.

`Surface::push_group(GroupOptions { isolated, knockout })` pushes a group with `/I` and
`/K` set independently; `push_isolated` is shorthand for `isolated` alone. A knockout
group is a transparency group even when it is not isolated, so it gets patch 02's `/CS`
rules: krilla's RGB `/CS` under `GroupColorSpace::Rgb`, none under `Cmyk`, and it marks
its page as blending. A group with neither attribute is a plain form XObject, as before.

The XObject `Repr` carries `knockout`; `XObject::group` builds a content group from
`GroupOptions`.

Tests: `crates/pdf/tests/print_color.rs`, and the plate-test scene S09.
## 05: soft-mask backdrop and transfer function

Upstream writes soft masks with `/S` and `/G` only. A luminosity mask then has the default
black backdrop, so the masked object is hidden wherever the mask content paints nothing, and
there is no transfer curve.

- `Mask::with_backdrop(color)` writes `/BC` on luminosity masks, in the mask group's color
  space: RGB under `GroupColorSpace::Rgb` (DeviceRGB or sRGB); under `GroupColorSpace::Cmyk`,
  four components (DeviceCMYK), or one (sGrey) with `no_device_cs`. Colors from another space
  are converted with the device formulas; luma becomes equal RGB components or black ink only.
  On an alpha mask, where `/BC` has no meaning, the call returns the mask unchanged.
- `Mask::with_transfer(TransferFunction)` writes `/TR`: `/Identity`, or a Type 0 sampled
  function (domain and range 0 to 1, 16-bit samples, linear interpolation) for
  `TransferFunction::Sampled`. An empty curve is written as `/Identity`; one sample is
  repeated to span the domain.

Standards: PDF/A-2 and PDF/A-4 6.2.5 forbid `TR` in graphics states (veraPDF rules test
`PDExtGState` only); nothing restricts the soft-mask dictionary's `/TR`, so no validation
error is added and the PDF/A notes say so. PDF/X (ISO 15930-7) forbids graphics-state transfer
functions; whether it or a PDF/X-4 preflight also flags a soft-mask `/TR` could not be checked
against the standard's text.

Tests: `crates/pdf/tests/print_color.rs`, and the plate-test scenes S11, M1, M2 and D08.
## 06: DeviceN colors

Upstream has only Separation as a special color space, so a color that sets several
inks at once (C60 K40 without touching M and Y, or a process ink with a spot) has to be
written as CMYK, which knocks out or replaces the other plates.

`color::device_n` adds `SpecialColor::DeviceN`:

- `DeviceNSpace::new(colorants)` takes an ordered list of `Colorant::Process(Process)` and
  `Colorant::Spot { name, alternate: cmyk::Color }`. It returns `None` for an empty list,
  more than 32 colorants, a repeated name, or a spot named `All`, `None` or like a process
  ink. `device_n::Color::new(tints, space)` takes one tint per colorant.
- The space is written as `[/DeviceN [names] alternate tint attributes]` and cached like a
  Separation space. The alternate is DeviceCMYK, or the `cmyk_profile` ICC space with
  `no_device_cs`.
- The tint transform is a Type 4 (PostScript calculator) function. Each colorant
  contributes its tint times its CMYK alternate (process inks: 1 on their own component);
  contributions combine as `1 - (1 - a)(1 - b)…`, so process tints pass through unchanged.
  It registers `ValidationError::ContainsPostScript`, which krilla's PDF/A tables forbid for
  PDF/A-1, -2 and -3.
- From PDF 1.6, a space with spots gets an attributes dictionary whose `/Colorants` maps
  each spot to its Separation space. When spots and process inks mix, it is
  `/Subtype /NChannel` with `/Process << /ColorSpace alternate /Components [/Cyan /Magenta
  /Yellow /Black] >>`. Patch 14 changes which of these each PDF version gets.
- Validation: a spot's CMYK alternate counts as its Separation fallback, so one colorant
  name keeps one alternate across Separation and DeviceN spaces
  (`ValidationError::InconsistentSeparationFallback`). `/All` and `/None` are Separation-only
  and checked as before. The PDF/A ledgers state that DeviceN fails export under PDF/A-1, -2
  and -3 and is written under PDF/A-4.
- `Color::to_regular` (annotations, tags) gives the alternate CMYK; `Paint::as_rgb` gives
  `None`, as for CMYK.

Images and shadings use the same `DeviceNSpace` (patch 07).

Tests: `crates/pdf/tests/print_color.rs` (`device_n_*`), and the plate-test scene N1.

## 07: DeviceN images and shadings

Upstream images are RGB, gray or CMYK, so a duotone or a spot-channel image can't name its
inks. Gradient stops must share one color space: a stop that mixes a spot with process
inks, or two spots, has no space to go in, and stops from different spaces fail an
assertion while writing.

- `ImageColorspace::DeviceN` for `CustomImage`, with the space from the new
  `CustomImage::device_n_space` (default `None`): one sample per colorant, in the space's
  colorant order, 0 = no ink. `Image::from_custom` refuses a DeviceN image without a space.
  The image's `/ColorSpace` is the cached DeviceN space from patch 06; an ICC profile is
  ignored. `ImageColorspace` stays `Copy`, so the new variant breaks only exhaustive
  matches.
- Gradient stops (linear, radial, sweep) in different ink-based spaces are rewritten into
  one space when the shading function is created. Ink-based: CMYK, gray (as black), a
  Separation with a named colorant, DeviceN. A process colorant takes part when a stop has
  it at a nonzero tint or a DeviceN stop names it; a spot takes part when a stop names it.
  - One spot and no process colorant: a Separation shading in the spot's own space. A spot
    to paper (CMYK 0 0 0 0, white, or tint 0) stays a Separation shading.
  - Process colorants only (gray to CMYK, for example): DeviceCMYK.
  - Anything else: a DeviceN shading, process colorants in CMYK order, then spots in the
    order the stops name them; the function has one output per colorant. A spot whose
    fallback isn't CMYK can't join a DeviceN space.
  - Stops that already share a space, and mixes with RGB, `All` or `None`, are written as
    upstream does.
- PostScript (sweep) gradient functions get one `/Range` pair per output component;
  upstream always wrote three.

The conversion lives in `shading_function::common_color_space`, which takes a list of
colors, so other shading types (such as mesh gradients) can call it for their colors.

Tests: `crates/pdf/tests/print_color.rs` (`device_n_image_*`, `device_n_shading_*`), and
the plate-test scene S14.
## 08: print output intent and PDF/X markers

Upstream writes an output intent only for PDF/A, always sRGB, and has no `/Trapped` or PDF/X
version. DesignCraft and VectorCraft added these by rewriting the serialized bytes.

- `SerializeSettings::output_intent: Option<OutputIntent>` writes an `/OutputIntents` entry
  with `/S /GTS_PDFX`: the CMYK profile as `/DestOutputProfile`, `/OutputConditionIdentifier`,
  and optional `/OutputCondition`, `/RegistryName` and `/Info`. With a PDF/A validator, the
  `GTS_PDFA1` entry names the same profile object and condition instead of sRGB, because
  PDF/A requires every output intent to share one destination profile.
- `SerializeSettings::trapped: Option<Trapped>` writes `/Trapped` to the document
  information dictionary and `pdf:Trapped` to XMP, `Unknown` included (the Adobe PDF schema
  allows it, and PDF/A-1 requires the two to match).
- `SerializeSettings::pdfx_version: Option<String>` writes `/GTS_PDFXVersion` to the
  dictionary and `pdfxid:GTS_PDFXVersion` to XMP. PDF/A-1, -2 and -3 require an extension
  schema for the XMP property, which this patch does not write, so the setting registers
  `ValidationError::PdfxVersionWithoutExtensionSchema`, which they prohibit. PDF/A-4 has no
  extension schema requirement and allows it.
- The dictionary entries follow the dictionary's PDF 2.0 deprecation: from PDF 2.0 only XMP
  carries them. The dictionary is written without `Metadata` when it has print markers.
- All three default to `None`, which keeps upstream's output.
- The PDF/A ledgers state the two output intents and the CMYK destination profile; krilla
  checks only that the profile has four components.

krilla does not check PDF/X conformance; callers do. `CRAFT_PRINT_COLOR` marks the fork's
print color patches (02 to 08) so craft-pdf fails to build against an unpatched Krilla.

Tests: `crates/pdf/tests/print_color.rs` and the plate-test print preset over every scene.

## 09: master rendition in XMP

From storytold/craft-libs#183 by Hamza (@Hamza0101). Upstream writes
`xmpMM:RenditionClass` as `proof` on every document, which tells a prepress system that a
print deliverable is a proof copy. XMP Part 2 (Media Management) defines `default` as the
master rendition, so the patch writes `default`. Every document's XMP differs from
upstream's output in this value, whatever the other settings.

## 10: mesh gradients

From storytold/craft-libs#184 by @fastmikey99.

Krilla 0.8.2 paints only flat color, linear, radial and sweep gradients and tiling patterns, so
an app writing a gradient mesh had to cut each patch into flat-color pieces: a VectorCraft
document holding an Illustrator file's 22,850 mesh patches became a 197 MB PDF with stepped
blends. The patch adds `paint::MeshGradient` (and `MeshPatch`): Coons patches with a color and
an opacity at each corner, written as one PDF Type 6 shading (ISO 32000-1, 8.7.4.5.7) through
pdf-writer's `StreamShading`, so the viewer or RIP blends them at its own resolution. Each patch
is an 8-bit flag (no shared edge), its twelve points as 32-bit coordinates over the mesh's
bounds (`Decode`) and its four corner colors at 8 bits a component, Flate-compressed. It goes
through the same path as the other gradients (`GradientProperties::MeshGradient`): a shading
pattern for the fill, and for corner opacities below 1 a luminosity soft mask holding the same
mesh in gray (`use_opacities`), as cairo and Illustrator write transparent meshes.

The corner colors of every patch go through `common_color_space` from patch 07, the rule
gradient stops follow, before the shading is written: process colors alone become
DeviceCMYK, one spot alone a Separation space, and any other mix of inks a DeviceN space with
the process colorants in CMYK order, then the spots. A mesh mixing CMYK and a spot is a
DeviceN mesh with one component per colorant at each corner. Colors the rule can't bring into
one space (RGB with CMYK, `All` or `None` with anything else) would be written with another
space's component count, so the document fails with `KrillaError::MixedMeshColorSpaces`
instead. The soft mask is written in gray from the opacities and is unaffected.

Tests: `crates/pdf/tests/print_color.rs` (`mesh_*`, `rgb_mesh_*`) and the plate-test scene S17.

## 11: PNG decode cap

A PNG whose header implies more than 1 GiB of decoded output is refused by
`Image::from_png` and by the deferred decoder, and the decoded buffer is reserved
fallibly, so a small file (or a bitmap glyph in a font) cannot request an allocation that
ends the process. The color and alpha buffers that PNG, GIF and WebP decoding split an
image into are reserved fallibly too, and a failure there is an image error.
`Image::from_custom` computes the expected channel lengths with checked `usize` arithmetic and
returns an error when they overflow or don't match the data, where upstream multiplied in
`u32` and asserted while writing (32 DeviceN components at 16 bits overflow at about 67
megapixels).

## 12: optional content

Krilla 0.8.2 can't write optional content groups (layers), and it has no hook for raw content
operators or extra catalog and resource entries, so CADCraft's drawing layers can't be added
from outside. The new module `graphics/optional_content.rs` holds the feature; the other files
get small hooks.

- `Document::add_optional_content_group(name, visible) -> OcgId` writes
  `<< /Type /OCG /Name (…) >>` once (a text string, so any Unicode name works).
- `Surface::start_optional_content(OcgId)` and `Surface::end_optional_content()`, both
  returning `KrillaResult<()>`, write `/OC /ocN BDC` … `EMC`, with `/ocN` in the current
  stream's `/Properties` resources (a new resource kind beside `/ExtGState`). Inside a group,
  opacity or mask, the entry goes in that form's resources.
- Marks nest, and nest independently of tagging, whose single marked-content level is
  unchanged. An end with nothing open, or one that would close a tagged section started inside
  the mark, returns `KrillaError::UnbalancedOptionalContent` and writes nothing. An `OcgId` index
  the document doesn't have returns `KrillaError::UnknownOptionalContentGroup`. Marks still open
  when their stream finishes (surface finish, or a pop of a group, opacity or mask), and a
  tagged section ended while a mark started inside it is open, are closed with `EMC` and make
  `Document::finish` fail with `KrillaError::UnbalancedOptionalContent`. Nothing panics.
- When any group exists, the catalog gets `/OCProperties << /OCGs [all] /D << /Name (Layers)
  /Order [all] /OFF [hidden] >> >>`, listing groups that no page uses too; `/OFF` is omitted
  when every group is shown. `Document::set_optional_content_page_mode(true)` adds
  `/PageMode /UseOC`, written only when groups exist.
- Validation: adding a group registers `ValidationError::OptionalContent`, which PDF/A-1
  prohibits (6.1.13), and below PDF 1.5 also
  `ValidationError::RequiresNewerPdfVersion(VersionedFeature::OptionalContent)`, which PDF/UA-1
  prohibits. Without a validator a PDF 1.4 document still gets the groups, as with krilla's
  other versioned features. The PDF/A-2, A-4 and UA-1 ledgers record that the one
  configuration has a `Name`, an `Order` listing every group and no `AS`.

`CRAFT_OPTIONAL_CONTENT` marks the patch; craft-pdf requires it at compile time.

Tests: `crates/pdf/tests/optional_content.rs`.

## 13: annotation and destination bounds

Upstream panics on link geometry that has no finite place on the page, which aborts a WASM
app. `Document::finish` returns an error instead and writes nothing for the object:

| Input | Upstream | Error |
|---|---|---|
| `LinkAnnotation::new_with_quad_points` with no quads, a non-finite point, or a bounding box whose width or height overflows | `assert!` or `unwrap` | `InvalidAnnotationGeometry(location)` |
| A link rect or quad bounding box that overflows when flipped into PDF coordinates (`page_height - y`) | `unwrap` | `InvalidAnnotationGeometry(location)` |
| A media, crop, bleed, trim or art box that overflows the same way | `unwrap` | `InvalidPageBox(page_index)` |
| An `XyzDestination` page index past the last page | `panic!` | `InvalidDestination(page_index)` |
| An `XyzDestination` point that maps to a non-finite coordinate | writes `inf` or `NaN` | `InvalidDestination(page_index)` |

The constructors keep their signatures: `LinkAnnotation` holds an `Option<Rect>` and the check
runs at serialization, before the annotation object starts. Refusing a single annotation
instead of skipping it keeps the indices of tagged annotations in the structure tree valid.

Tests: `crates/pdf/tests/link_annotations.rs`.

## 14: DeviceN attributes by PDF version

Patch 06 writes the DeviceN attributes dictionary only from PDF 1.6. A PDF/X-1a file is PDF
1.3 or 1.4, so its spots then had no `/Colorants`, and a file written at 1.6 or later and
relabeled 1.4 kept `/Subtype /NChannel` and `/Process`, which preflight tools flag in a 1.4
file.

ISO 32000-1, 8.6.6.5 (Table 71) marks the attributes dictionary and its `/Colorants` entry
PDF 1.3, and `/Subtype`, `/Process` and `/MixingHints` PDF 1.6; the PDF Reference for 1.3 and
1.4 lists `/Colorants` as the dictionary's only entry. The spec was checked from memory, not
against the text.

- Every version krilla writes (1.4 and later): a space with spots gets an attributes
  dictionary with `/Colorants`, each spot mapped to its Separation space.
- From PDF 1.6, a space that mixes spots and process inks also gets `/Subtype /NChannel` and
  `/Process`, as patch 06 writes them.
- A space of process inks only gets no attributes, as before.

Tests: `crates/pdf/tests/print_color.rs` (`device_n_attributes_follow_the_pdf_version`) and
`crates/prepress/tests/flatten_document.rs` (`pdf_x1a_output_is_pdf_14_without_nchannel`).

## 15: PDF/X conformance key

Patch 08 writes only `GTS_PDFXVersion`. PDF/X-1a and X-3 also need `GTS_PDFXConformance` in
the document information dictionary: a PDF/X-1a:2003 file carries `GTS_PDFXVersion
(PDF/X-1:2003)` and `GTS_PDFXConformance (PDF/X-1a:2003)` (ISO 15930-4). Later parts (X-4
and on) have no conformance key.

- `SerializeSettings::pdfx_conformance: Option<String>` writes `/GTS_PDFXConformance` to the
  dictionary, under the same PDF 2.0 rule as patch 08's entries. It defaults to `None`.
- There is no XMP property for it: the `pdfxid` schema (ISO 15930-7) defines only
  `GTS_PDFXVersion`. A PDF 2.0 file therefore omits the key.

Tests: `crates/pdf/tests/print_color.rs` (`trapped_and_pdfx_version_are_written_to_info_and_xmp`)
and `crates/prepress/tests/flatten_document.rs` (`pdf_x1a_output_is_pdf_14_without_nchannel`).

## 16: modification date

Upstream has only a creation date and writes it as the modification date too (`/ModDate` and
`xmp:ModifyDate`), so a document rewritten from another, such as a flattened copy, can't keep
its source's modification date.

- `Metadata::modification_date(DateTime)` sets the date written as `/ModDate` and
  `xmp:ModifyDate`. Without it, the creation date is written there, as upstream does.
- The XMP history events keep the creation date.

Tests: `crates/pdf/tests/writing.rs` (`writes_pages_metadata_and_selected_version_without_a_renderer`,
`the_creation_date_is_the_modification_date_when_none_is_given`) and
`crates/prepress/tests/flatten_document.rs`
(`a_document_flattens_page_by_page_and_keeps_boxes_metadata_and_shared_fonts`).

## 17: color precision

Upstream stores gray, CMYK, Separation and DeviceN components as `u8`, so every ink is written
as a multiple of 1/255: C75 becomes 0.7490196 and C4 M4 Y4 K4 becomes 0.039215688.

- `cmyk::Color::new_f32`, `luma::Color::new_f32`, `separation::Color::new_f32` and
  `device_n::Color::new_f32` take components from 0 to 1 and write them as given. Values
  outside 0 to 1 are clamped and NaN is 0.
- The `u8` constructors keep their signatures and write `value / 255`, as upstream does.
- The colors store each component as an `f32` whose bits `Eq` and `Hash` compare; -0 is
  stored as 0, so equal components compare equal. `RegularColor::as_rgb` rounds gray to the
  nearest 8-bit value.
- Gradient stops that are rewritten into one DeviceCMYK, Separation or DeviceN space keep
  their components, and a DeviceN color's CMYK alternate (annotations, tags) is no longer
  rounded.
- A gray stop rewritten into a CMYK space becomes the black ink `1 - gray`, subtracted from the
  shortest decimal that writes the gray, so gray 0.96 is K 0.04. An 8-bit gray `n` is K
  `(255 - n) / 255`, as `cmyk::Color::new` writes it.
- Mesh gradients write their corner colors and opacities at 16 bits a component instead of 8.

Tests: `crates/pdf/tests/print_color.rs` (`f32_colors_*`, `gray_stops_keep_their_exact_black_in_cmyk_shadings`,
`mesh_*`, `rgb_mesh_is_a_device_rgb_shading`).

## 18: embedding permissions in TrueType subsets

The subsetter writes only the tables it subsets (`glyf`/`loca`, `head`, `hmtx`, `maxp`, `name`,
`post`, and `cvt `, `fpgm`, `prep` unchanged), so a `FontFile2` program had no `OS/2` table and
the font's embedding permissions (`OS/2.fsType`) never reached the PDF: a Preview & Print or
Restricted font looked unrestricted to anything reading the file later (storytold/designcraft#1781).

`CIDFont` now adds the source font's `OS/2` table, byte for byte, to a TrueType subset that lacks
one. `with_table` rewrites the table directory in tag order with its binary-search fields,
aligns each table to four bytes with its checksum, and recomputes `head.checkSumAdjustment`. A
font with no `OS/2` is embedded as before. CFF programs are still embedded bare (`FontFile3`
`/CIDFontType0C`), which has no table directory to carry it.

craft-pdf's `font_tables` test embeds a TrueType font with `fsType` 4 and checks the program's
`OS/2` matches the source, its table order and checksums, and that it still parses.

## 19: sampled-image row prediction

Sampled colour and independent grayscale alpha planes retain raw Flate encoding as a fallback.
The optional encoding uses byte-wise PNG Up with a tag of 2 on every row and a zero previous
row initially, including the individual bytes of 16-bit samples. A single row has no previous-row
signal, so it keeps the raw path without allocating predictor scratch or recompressing. Width,
component count and bit depth are carried for gray, RGB, CMYK and DeviceN images. Existing opaque
8-bit alpha omission, 16-bit alpha retention, ICC/colorant order, image identity and interpolation
are unchanged; JPEG remains DCT encoded.

[Adobe PDF Reference 1.7, section 3.3.3, Table 3.8](https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/pdfreference1.7old.pdf)
assigns Predictor 12 to PNG Up. The equivalent predictor and filter-parameter rules are in
[ISO 32000-1:2008, sections 7.3.8 and 7.4.4](https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf).
The [PNG Up definition](https://www.w3.org/TR/png/#9Filter-type-2-Up) operates on bytes modulo 256.
Flate's DecodeParms dictionary includes Predictor, Columns, Colors and BitsPerComponent. When
ASCIIHex wraps Flate, DecodeParms is `[null, dictionary]` in the same decoding order as the filters.

The encoder streams one fallibly reserved row through the existing flate2 dependency. Optional
output is fallible and bounded below the raw compressed length; failed optional allocation or
compression falls back to raw output. Selection waits for the actual ASCII and pdf-writer settings
and compares serialized filter/parameter bytes, Length digits and encoded payload length, including
ASCII newlines. It selects prediction only when the whole stream is smaller. No public API,
dependency, accepted-input limit or global deflate/hex implementation changes.

Validation uses the public craft-pdf Writer image path, full decoded sample bytes and PDF filter
metadata for the original synthetic gradient, all sampled layouts/depths and masks, ASCII wrapping,
raw fallback. JPEG DCT data and inversion remain unchanged by source review. The original #561 investigation is by OPUZZLES; no unpublished
patch or historical measurement is used as new validation. Execution results are recorded by the
consumer test run rather than inferred from this ledger.

## 20: Latin combining marks in replacement text

With a forward decomposed Latin letter, some positional extractors mistake the end of
the combining mark's ActualText span for a word break. The span may include the next
standalone ASCII letter when the font identifies the cluster as a base and a zero-advance
mark and the next glyph as a positive-advance base. This keeps real spaces and subsequent
clusters separate. The extra glyph retains its own drawing operation and mapping.

## 21: interword space between replacement spans

Krilla wraps a shaped cluster of several glyphs in a marked-content span with `/ActualText`, so
the cluster copies and searches as its original characters (for example `e` plus a combining
accent shaped as two glyphs, mapped to `é`). The writer also draws the space between two words
and maps its glyph to U+0020. PDFium can drop that space when it falls between two separate
`/ActualText` spans: the line `á é ñ ä x` shows its spaces but PDFium copies `á éñä x`, and a
search for `é ñ` finds nothing. Text outside such spans, such as an ASCII line or an ordinary
accented sentence, extracts correctly.

The patch moves the space into the replacement text of the span before it. The span's text then
reads `é ` (U+00E9, U+0020), so the separator survives extraction without relying on the
space's own mapping. The rule is narrow:

- The next glyph maps to exactly U+0020, and its text range starts where the preceding cluster
  ends.
- The run is forward. Reversed (right-to-left) runs keep upstream's grouping.
- The preceding cluster and the cluster after the space each have more than one glyph. A space
  before a single-glyph cluster or ordinary text stays outside the replacement, and the space
  before such text keeps its regular Unicode mapping.
- The glyphs are not split by an incompatible change (font, Type 3 font, y shift) at the space.

When patch 20 has extended the span over a standalone letter, the letter ends the span, so the
space after the letter would fall between two spans. The same rule then applies to that space:
it joins the span when it precedes another multi-glyph cluster, and it is mapped here as the
glyph loop would map it. For `ão ã o` the first span reads `ão ` and the space before the lone
`o` stays outside. An incompatible space stays outside the span.

The space keeps its own drawing operation. `GlyphSpan::Spanned` carries the glyphs after the
cluster as `trailing_glyph` (one letter, one space, or both; patch 31 replaces this with `runs`), and `GlyphSpan::glyph_runs`
yields the cluster glyphs and then each trailing glyph as a separate run, which
`ContentBuilder` feeds to `GlyphGrouper` one at a time. Glyph positions, advances and the
page's rendering do not change; only the text payload of the span differs. Output without a
qualifying space is the same as upstream's.

Test: `crates/pdf/tests/unicode_writing.rs`
(`actual_text_keeps_the_space_between_forward_multi_glyph_clusters`) serializes a synthetic
glyph run and checks the `/ActualText` payloads: the first includes the space, and the space
before ordinary text stays outside the second. The letter case is checked by
`actual_text_keeps_a_combining_cluster_with_its_next_letter`, which serializes `ão ã o`: its
first span reads `ão ` and the space after the letter keeps its own drawing operation. Both tests
check the serialized spans, not what PDFium returns. A PDFium copy and search check on the rebuilt
output remains pending.

Dropping the patch: remove it once a Krilla release keeps the space itself, or once the PDFium
versions the apps ship extract a space between adjacent `/ActualText` spans. To check, export a
line such as `á é ñ ä x` without the patch, copy it from PDFium, and search for `é ñ`; if both
return the original spaces exactly once, the patch is no longer needed.

## 22: custom structure types

`TagKind::custom(name, role)` makes a structure type with the application's own `name`
(for example `Story`) that stands for a standard kind (`role`, for example `Section`). The
element is written as `/S /<name>`; a PDF before 2.0 gets `/RoleMap <</<name> /Sect>>`, and a
PDF 2.0 gets the element in the krilla namespace with a `RoleMapNS` entry to the standard
structure namespace, the way `Datetime` and `Terms` already are. Names that are standard or
built-in types, and roles with no PDF 2.0 type (`Article`, `TOC`, ...), are refused with
`CustomTagError`. Nothing changes for documents that don't use `TagKind::custom`.

`generated.rs` has no generator in this vendored copy, so the `Custom` variant is added by
hand beside the generated ones.

Tests: `crates/pdf/tests/structure_types.rs`.

Dropping the patch: remove it once Krilla can write application-named structure types.

## 23: grayscale group color space for shading opacity soft masks

`Mask::new_from_shading` encodes a gradient's stop or corner opacities as a `/Luminosity` soft
mask whose stream draws a single `ShadingFunction` in `luma::color_space(no_device_cs)`
(`/DeviceGray`, or sGrey when `no_device_cs` is set). Previously, the soft mask's `/G` Form
XObject used the document's blending color space (`/DeviceRGB` under `GroupColorSpace::Rgb`, or
`/DeviceCMYK` under `GroupColorSpace::Cmyk` without `no_device_cs`). Readers that apply color
management between the shading's `/DeviceGray` space and the group's `/DeviceRGB` space (such as
Illustrator) brighten the opacity gradient significantly.

This patch records `luma_group: true` on masks created by `Mask::new_from_shading`, maps them to
`GroupRole::GradientOpacity`, and writes `luma::color_space(no_device_cs)` (`/DeviceGray`, or
sGrey when `no_device_cs` is set) as the mask group's `/CS` so it matches the opacity shading.
Explicit masks created via `Mask::new` keep their existing group color space role.

Tests: `crates/pdf/tests/print_color.rs`
(`gradient_opacity_mask_uses_gray_group_colorspace`,
`gradient_opacity_mask_renders_linear_ramp`).

Dropping the patch: remove it once Krilla writes a matching grayscale `/CS` for
`Mask::new_from_shading`'s soft-mask group.

## 26: chunks freed as they are written

`ChunkContainer::finish` numbers all objects first and then copies every chunk into the output
buffer. Upstream keeps all chunks until the function returns, so the chunks and the finished file
are in memory together. With the patch, `take_sources` moves the chunks into one list in the order
they are written, and `write_chunks` drops each one before it writes the next, so only one chunk at
a time is in memory next to its written copy. A file that is mostly one large chunk still needs
room for that chunk twice. With `rayon`, a worker thread that has just finished a chunk can hold it
until its closure returns. The output buffer is reserved in one step at its estimated size, so the
saving is in the memory the process touches, and a sum of the allocated sizes does not show it.

A placed PDF (`draw_pdf_page`, feature `pdf`) is renumbered twice. Its first chunk is dropped after
the first renumbering; upstream keeps both copies until `finish` returns.

The written bytes do not change.

Tests: the unit tests of `src/chunk_container.rs`, which `scripts/test-pdf-backends.sh` runs, and
`an_attached_file_is_listed_in_the_catalog` in `crates/pdf/tests/writing.rs`.

Dropping the patch: remove it once Krilla frees the chunks while it writes the file.

## 27: DeviceN colors that hold registration

A DeviceN space can't name the colorant `All` (ISO 32000-1, 8.6.6.5), so a gradient between
registration and a spot names every ink, and registration is one tint of all of them. The tint
transform of patch 06 then combines the CMYK alternate of every spot with the process inks:
where the plates aren't shown, 50% registration is darker than 50% of each process ink.

- `DeviceNSpace::with_registration()` returns the same colorants with another tint transform,
  and `None` for a space without all four process inks. The transform takes the least tint of a
  color from the tint of each spot. Registration shows as its tint of the process inks, and a
  mix of registration and a spot shows both without counting the spot twice. The tints in the
  file, and so the plates, are the same.
- Such a space keeps `/Colorants` and has no `/Subtype /NChannel` or `/Process` entry. A reader
  of an NChannel space may mix the colorants itself instead of using the tint transform.
- A gradient keeps registration only when all of its stops share one space. When patch 07
  rewrites stops in different spaces into one DeviceN space, that space has no registration.
- `DeviceNSpace::new` gives a space without it, whose bytes don't change.

Tests: `crates/pdf/tests/print_color.rs` (`a_registration_space_has_no_nchannel_entries`,
`a_gradient_keeps_registration_when_its_stops_share_the_space`,
`registration_shows_as_its_tint_of_the_process_inks`).

Dropping the patch: remove it once Krilla has DeviceN colors with registration.

## 28: PNG palettes that end inside a color

`png` 0.18 panics when it expands a palette that ends inside a color. `Image::from_png` returns an error for an indexed PNG with such a palette, so the
deferred decoder and the bitmap glyphs of a font don't get to it.

Test: `a_png_with_a_cut_palette_is_refused` in `crates/pdf/tests/writing.rs`.

Dropping the patch: remove it once the `png` release Krilla uses returns an error.

## 29: images in the tints of one spot color

The tint transform of a DeviceN space (patch 06) is a PostScript calculator function, which PDF/A
export refuses, so a PDF/A file can't have the images of patch 07. A Separation space has an
exponential function, and its fallback color can be RGB or gray as well as CMYK.

- `CustomImage::separation_space` (default `None`) gives an `ImageColorspace::DeviceN` image a
  Separation space: one sample per pixel, 0 = no ink. `CustomImage::device_n_space` is then not
  read. `ImageColorspace` has no new variant, so exhaustive matches still compile.
- Images without it are written as before.

Tests: `crates/pdf/tests/print_color.rs` (`a_separation_image_*`).

Dropping the patch: remove it once Krilla has images in Separation spaces.

## 30: replacement text over several draws

`Surface::draw_glyphs` writes `/ActualText` for a cluster of several glyphs only when one call draws
them all. The parts of a cluster that are turned by different angles, as on a curved path, need a
call each. Each call wrote the text of the whole cluster, so readers repeated it for every part.

- `Surface::start_replacement_text(text)` and `Surface::end_replacement_text()`, both returning
  `KrillaResult<()>`, write `/Span << /ActualText (…) >> BDC` … `EMC` around the calls.
- The calls inside, also those in a group, opacity or mask pushed there, write no `/ActualText` and
  no `/ReversedChars`. They still set the character mappings of their glyphs
  (`map_replaced_glyphs`), but a glyph with an empty text range gets none, so that a use of it
  outside the replacement text can set one. The validators that require a mapping for every glyph
  report a glyph without one.
- The marks share the stack of the optional content marks (patch 12) and its rules, and return
  `KrillaError::UnbalancedOptionalContent`. A replacement text inside another is refused too.
- Text drawn without them is written as before.

Tests: `crates/pdf/tests/unicode_writing.rs` (`a_cluster_drawn_in_turned_parts_has_one_replacement_text`,
`a_replacement_text_left_open_is_an_error`).

Dropping the patch: remove it once Krilla can write one replacement text around several draws.

## 31: whole-word replacement text around a Latin letter

Patch 20 and 21 wrap only the letter and the space after it in `/ActualText`. A decomposed accent
then falls inside a span that ends mid-word. PDFium inserts a space at that boundary: `jurídica`
reads `juríd ica`, and whole-word search fails, while `ação` reads `ação ,` before its comma.

`GlyphSpanner` now first tries a span over the whole word at the start of the slice, when that word
has a qualifying cluster (the rules of patch 20: a single Latin letter, exactly two glyphs, a mark
of GDEF class 3 with zero advance, and an ASCII letter after it in the same word):

- The span starts at the slice start, which is the word start or the first glyph drawn. It covers
  the word to its end, including the letters before the cluster and those after it.
- Closing punctuation directly after the word (`, . ; : ! ?` and `) ] }`), one glyph each, joins the
  span, so PDFium writes no space before it.
- One space directly after that joins the span when the next word is spanned too or starts with a
  multi-glyph cluster. Otherwise the space stays outside, as before.
- The glyphs are drawn in runs that split at each cluster: the prefix, the cluster, the letter after
  it, and the remainder (`jur | í | d | ica`, `ó | r | g | ã | o`). Each run has its own drawing
  operation. `GlyphSpan::Spanned` carries these runs as `runs`.
- A glyph with a codepoint mapping that differs from its text falls back to the patch 20 and 21
  logic for that fragment. Reversed runs never use the whole-word span.
- An unspanned run stops before a word whose Latin cluster it would otherwise take letters from, so
  the next fragment spans that word whole.

Glyph origins and advances are unchanged. Each consumed glyph is mapped once, in order, as the loop
maps it.

Test: `crates/pdf/tests/unicode_writing.rs` (`actual_text_covers_a_whole_word_with_a_combining_cluster`)
checks the replacement texts `oáoa ` and `áo`, the drawing operations inside each, and the same word
after a leading space. The trailing punctuation rule has no fixture in the tests: the synthetic font
has no punctuation glyph, so that rule is checked by reading only.

Dropping the patch: remove it once PDFium extracts and searches whole words that contain a
decomposed accent in the form the patch 20 span gives, or once Krilla writes whole-word spans itself.
