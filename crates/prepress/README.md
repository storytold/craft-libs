# craft-prepress

Prepress for the Craft apps: separations, ink limits and the ink manager.

- `ink`: the ink model the writers and previews share. `InkSet` holds the four process inks
  (always first, in plate order) and the spot inks of a job, and is the job's ink manager
  (aliases, spots to process); `InkColor` is a color as ink tints (`Separation`, `DeviceN`,
  registration or none); `Overprint` holds `op`, `OP` and `OPM`. Spot names are compared as
  PDF names: `/Gold#20Foil` and `Gold Foil` are one ink. `to_pdf_color` writes an `InkColor`
  as a krilla color for export.
- `plates`: one 8-bit plane per ink (255 = 100% ink) rendered from a PDF page.
- `density`: ink neutral density for trapping: `Process::neutral_density` (the process
  defaults), `neutral_density_from_l` (a solid's L\* to a density) and `checked_neutral_density`
  (a user's value, range-checked and rounded to three decimals).
- `coverage`: ink coverage at a pixel and over a page, total area coverage (TAC) per pixel,
  and the pixels and regions over a TAC limit.
- `composite`: an sRGB preview of chosen plates.
- `output`: the chosen plates as they print, in an output profile (a printer's RGB, gray or CMYK).
- `cms`: process color conversion into a CMYK printing condition through craft-cms.
- `marks`: printer's marks for a page with a slug. `Marks::new(trim, bleed, &MarkOptions)` lays
  out crop marks, bleed marks (when the bleed passes the trim), a registration target on each
  side and process color bars along the top, and returns the sheet (the media box that holds
  them) and where a page-information line fits. `Marks::draw` paints them with craft-pdf's
  writer: lines in the registration color, so they print on every plate, and the bars in
  DeviceCMYK. It tags nothing; in a tagged document, call it inside a page artifact. The text of
  the information line is the app's.

- `flatten` (feature `flatten`): the display list a transparency flattener reads and writes:
  fills, text runs, images and transparency groups in page space, with ink colors and overprint
  per item. Text runs keep their font (bytes, face index, a dedup key), glyph ids and positions,
  and Unicode text, so text without transparency stays live text; outlines are kept as the
  fallback for fonts that can't be embedded again. `flatten` turns the transparent parts into
  opaque region fills, compositing one value per ink (process and spot) with blend modes, group
  opacity, isolated and knockout groups, and overprint per plate. Items without transparency
  come back unchanged (JPEG images in DeviceGray or DeviceCMYK keep their DCT data; other images
  are written as 8-bit Flate samples); regions a gradient, image or soft mask reaches are listed
  for rasterizing. `flatten::raster` rasterizes them: each region's items are written alone,
  separated with `plates` and written back as a DeviceN image of the page's inks, clipped to the
  region, snapped to the device grid and a pixel larger than the clip so no paper shows at its
  edges. `flatten_document` flattens every page of a PDF, or a range of pages, into one PDF with
  the source's output intent, page boxes, title, author, creation date and modification date; a
  font used on several pages is embedded once. The caller sets the PDF version and the PDF/X
  version and conformance keys (for PDF/X-1a:2003, 1.4, `PDF/X-1:2003` and `PDF/X-1a:2003`);
  krilla has no PDF/X validator, so the app keeps its own PDF/X checks. `flatten_page` is its
  one-page case.
- `ps` (feature `ps`): PostScript and EPS from the print PDF. See
  [PostScript from a print PDF](#postscript-from-a-print-pdf).

## Plates from an exported PDF

An app exports its PDF as usual, then separates a page of it:

```rust
use craft_prepress::{plates, InkId, Options, Process};

let p = plates(&pdf, 0, 150.0, &Options::default())?;
for (id, ink) in p.inks.iter() {
    let plane = p.plane(id); // p.width × p.height tints, row-major
    println!("{}: {} pixels inked", ink.name(), plane.map_or(0, |t| t.iter().filter(|v| **v > 0).count()));
}
let black = p.tint(InkId::process(Process::Black), 10, 10);
let gold = p.inks.lookup("Gold").and_then(|id| p.tint(id, 10, 10));
```

At print resolution, separate in bands. Each band holds every ink for a run of rows, at most
`MAX_PLATE_PIXELS`, so memory stays bounded however high the resolution:

```rust
use std::ops::ControlFlow;
use craft_prepress::{plates_in_bands, Options};

plates_in_bands(&pdf, 0, 600.0, &Options::default(), |band| {
    // band.plates is page-wide and band.plates.height rows tall, from row band.top.
    ControlFlow::Continue(())
})?;
```

Each band renders the page again once per ink, so time grows with the number of bands: a
Letter page at 900 dpi makes 19 bands. Across the page the renderer's side limit
(`craft_pdf::raster::MAX_SIDE`, 8192 pixels) still applies, about 960 dpi on Letter or A4; down
the page it doesn't.

The plates are the PDF as printed, so a preview built on them shows what the writer produced,
not what the document model intended.

How a plate is made: the page renders once per ink through craft-pdf's `raster` with
hayro-interpret's plate mode (`InterpreterSettings::plate`). Every paint draws its tint of
that ink as gray film. A paint that overprints (`op`/`OP`, and `OPM 1` for zero DeviceCMYK
components) without naming the ink leaves the film as it is; with `Options::overprint` off,
every paint knocks out. Clipping, anti-aliasing, soft masks, transparency and knockout groups
stay the renderer's own. `Separation` and `DeviceN` colorants paint their own plates (`All`
every plate, `None` none), DeviceCMYK its components, DeviceGray black only.

Inks are found by a low-resolution pass that records each spot ink a paint uses, in the order
first painted. Spot inks used only inside soft masks are left out. Each spot gets a Lab
alternate measured from its sRGB appearance at 100%, so out-of-sRGB spots are clipped.

### Process color

RGB, CIE-based and ICCBased colors become CMYK through, in order:

1. the CMYK profile of the page's or the document's output intent (a `GTS_PDFX` intent first),
   when craft-cms can convert into it;
2. `Options::fallback`: craft-cms's Coated FOGRA39 profile (the default), a profile the caller
   gives, or the ISO 32000-2 §10.4.2.4 device formulas.

`Plates::conversion` says which was used. Conversions are relative colorimetric without black
point compensation. DeviceCMYK, and ICCBased CMYK in the printing condition's own profile,
separate as they are.

### Caps

| Constant | Value | Why |
|---|---|---|
| `MAX_SPOT_INKS` | 32 spot inks per page | A `DeviceN` space has at most 32 colorants, and each plate costs a render and a byte per pixel. Further spots are listed in `Plates::unseparated`. |
| `MAX_PLATE_PIXELS` | 4 MP per plate (2000 × 2000) | A page with many inks stays within a few hundred megabytes. `plates` lowers the resolution to fit, and `plates_in_bands` makes bands this size; `Plates::dpi` reports the one used. |
| `MAX_BANDED_PIXELS` | 256 MP per plate of a page separated in bands | Bounds the pixels a banded page adds up to; the resolution is lowered to fit. It does not bound the band count: a very thin, tall page makes one band per 8192 rows. |

The renderer's side limit (`craft_pdf::raster::MAX_SIDE`) also lowers the resolution.

### Approximations

- Non-separable blend modes and groups that blend in RGB are approximated per ink.
- The graphics state's rendering intent is not read; transfer functions and halftones are not
  applied.

## Coverage and TAC

Every reading takes `enabled`, indexed by `InkId::index` like a Separations Preview's
toggles: inks past its end count, so `&[]` counts every ink. Values are percent of one ink at
100%, so TAC runs to 100 × the number of inks.

| Call | Gives |
|---|---|
| `coverage_at(x, y, enabled)` | `Coverage`: each ink's tint and the TAC of the enabled inks at a pixel |
| `pixel_at(u, v)` | The pixel under a point given as fractions of the page, for a pointer readout |
| `tac(enabled)` | TAC per pixel, row-major |
| `stats(enabled)` | `Stats`: per ink `InkStats { max, mean, area }`; the page's highest TAC, where, and its mean |
| `above(limit, enabled)` | `Above`: a mask of the pixels over `limit` and their `count`; `regions()` lists connected regions with bounding boxes, largest first (at most `MAX_REGIONS`); `paint(rgb, color)` marks them on a preview |
| `rich_black(black_start, enabled)` | `Above`: the rich-black pixels, where Black is at or above `black_start` with any Cyan, Magenta or Yellow under it (spot inks don't count; a 0 start still needs some Black) |

## Composite preview

`Plates::composite(enabled, &cms)` returns sRGB8 (three bytes per pixel, row-major) of the
enabled inks:

- the process plates convert through `cms` (a `CmsConversion` for the plates' printing
  condition, `Plates::conversion` names it), relative colorimetric with black point
  compensation, or through the bundled CMYK profile when `cms` can't convert;
- each enabled spot plate multiplies over them by the spot's appearance at its tint: a Lab
  alternate interpolated from paper white to the solid, or a CMYK alternate scaled by the tint.

Overprint is already in the plates (the renderer decides per plate what overprints and what
knocks out), so the preview shows it without rewriting any paint as a blend mode.

```rust
use craft_prepress::{CmsConversion, InkId};

let cms = CmsConversion::fogra39();
let mut enabled = vec![true; p.inks.len()];
enabled[InkId::process(craft_prepress::Process::Black).index()] = false; // hide Black
let mut rgb = p.composite(&enabled, &cms);
let over = p.above(300.0, &enabled);
over.paint(&mut rgb, [255, 0, 255]); // TAC warning
let worst = over.regions().first().copied();
```

## Composite in an output profile

`Plates::composite_to(enabled, &output)` returns the enabled inks in an output profile, for a
print or a proof. `Output::new(press, output, intent, bpc)` takes the press's CMYK profile
(`CmsConversion::profile`) and a gray, RGB or CMYK output profile. `press_profile(pdf, page,
&opts)` returns the press a page's plates separate through (its output intent's profile, else
the fallback's; `None` for the device formulas), so the composite converts from the same one:

- the process plates convert from the press straight to the output (CMYK to PCS to output),
  not through sRGB, at `intent`, with black point compensation when `bpc`. Relative
  colorimetric with `bpc` prints the press's paper as the output's paper and its black as the
  output's black; absolute colorimetric keeps the press paper's tint;
- each enabled spot plate combines over them, as in the preview, with its appearance converted
  into the output: a multiply in a gray or RGB output, a multiply of the complements in a CMYK
  output, so inks add.

A CMYK output re-separates through its own tables, so a black-only press colour comes back as
the output's black generation, as it would on that printer.

```rust
use craft_cms::{Intent, Profile};
use craft_prepress::{CmsConversion, Output};

let press = CmsConversion::fogra39();
let printer = Profile::parse(&printer_icc)?;
let output = Output::new(press.profile(), &printer, Intent::RelativeColorimetric, true)?;
let bytes = p.composite_to(&[], &output); // output.channels() bytes per pixel
```

## Ink manager

`InkSet` carries the job's ink settings next to its inks:

| Call | Effect |
|---|---|
| `alias(from, to)` | Spot `from` prints on `to`'s plate (a process ink or another spot, chains followed); `alias(from, from)` removes it. Loops and process `from` are refused. |
| `set_to_process(ink, on)` | Spot `ink` prints as process color, from its alternate (`spot_cmyk`). |
| `set_all_to_process(on)` | All Spots to Process; aliases still apply first. |
| `plate_of(ink)` | The plate a tint of `ink` lands on, `None` when it prints as process. |
| `resolve(&color, &cms)` | `color` with both applied. Tints landing on one plate combine as `1 − (1 − a)(1 − b)`; a converted color lists the four process inks first, and `InkColor::as_cmyk` gives the CMYK when no spot is left. |

`resolve` takes a `CmykConversion` (such as `CmsConversion`) because a spot with a Lab
alternate needs the printing condition to become CMYK.

Apply it in two places:

- **Export.** The writer calls `resolve` on every color it emits, then
  `to_pdf_color(&resolved, &inks, &cms)` for the krilla color to paint with (see
  [Export](#export)). An overprinting color that became CMYK is written with `OPM 1`, so its
  zero components leave the plates under it as they are.
- **Preview.** The preview separates that exported PDF with `plates` and shows
  `composite` and the coverage readings. Plates are the truth: an ink manager change shows
  after the next export, and the preview never recomputes overprint from the document.

## Export

`to_pdf_color(&color, &inks, &cms)` gives the krilla color (`craft_pdf::write::backend::color::Color`)
for an `InkColor`, choosing the color space from the inks it names:

| Color | Written as |
|---|---|
| Tints of process inks only | DeviceCMYK; unlisted process inks are 0 |
| One spot ink | `Separation` with the spot's alternate as DeviceCMYK fallback |
| Any other mix | `DeviceN`: process inks first in plate order, then spots in `InkSet` order |
| `All` | `Separation /All` (registration) |
| `None` | `Separation /None` (marks no plate) |

A spot's alternate is `spot_cmyk`: a CMYK alternate as given, a Lab one converted through
`cms` into the printing condition, so a spot has one alternate in every space that names it.
`None` when the color names an ink not in the set or a `DeviceN` space would need more than
32 colorants.

```rust
use craft_prepress::{CmsConversion, InkColor, to_pdf_color};

let cms = CmsConversion::fogra39();
let printed = inks.resolve(&InkColor::Tints(vec![(gold, 1.0), (black, 0.5)]), &cms);
if let Some(color) = to_pdf_color(&printed, &inks, &cms) {
    surface.set_fill(Some(Fill { paint: color.into(), ..Default::default() })); // DeviceN [Black Gold]
}
```

## PostScript from a print PDF

`ps::ps_document(pdf, &opts)` writes the print PDF an app already exports as PostScript, and
`ps::eps_document` writes one page of it as an EPS. The PDF is the source because placements,
flattening, each placement's output intent, overprint and ink aliases only exist in those bytes.
Each page is read, flattened and rasterized as `flatten_document` does, then written as
PostScript instead of PDF.

```rust
use craft_prepress::ps::{PsColor, PsLevel, PsOptions, ps_document};

let opts = PsOptions { level: PsLevel::Level3, color: PsColor::Separations, ..PsOptions::default() };
let (files, report) = ps_document(&pdf, &opts)?;
for file in &files {
    // file.plate: Some("Cyan"), … Some("Gold"); file.bytes: the plate's PostScript.
}
// report.outlined_runs, converted_to_process, approximated_overprints: say what wasn't exact.
```

| Option | Values |
|---|---|
| `level` | `Level3` (default) or `Level2` |
| `data_format` | `Ascii` (ASCII85, 7-bit clean; default) or `Binary` (inside `%%BeginData`) |
| `fonts` | `TrueType42` (Type 42, default) or `Cid` (CIDFontType 2 under `Identity-H`; LanguageLevel 3) |
| `color` | `Composite` (one file) or `Separations` (one file per plate) |
| `preview` | `eps_document` only: a TIFF preview at `dpi`, behind the binary header, showing annotations only when `read.annotations` puts them in the program |

- **Composite**: process colors are DeviceCMYK, a spot ink alone a `Separation` space with its
  CMYK alternate, a mix a `DeviceN` space. Overprint is `setoverprint`; an overprinting process
  color that names fewer than four inks is a `Separation` or `DeviceN` color of just those inks,
  as the PDF writer writes it.
- **Separations**: one file per plate, the four process inks and each spot ink printing on its
  own plate, each painting that plate's tint in DeviceGray. Overprint is decided per plate as
  `plates` decides it, so each file prints what the Separations Preview shows for that ink.
- **Pages** keep their full visible area (marks and bleed included) as the PostScript page, and
  their TrimBox and BleedBox as `/PAGE` pdfmarks (in an EPS, only where `pdfmark` is defined).
- **Text** in TrueType fonts stays text: a subset of the glyphs a page shows, written as Type 42
  or CIDFontType 2 fonts. Other fonts, and text painted with a gradient, are drawn from their
  outlines (`outlined_runs`).
- **Images**: baseline JPEGs in DeviceGray or DeviceCMYK keep their DCT data in a composite
  (Adobe CMYK JPEGs are read inverted); other images, progressive JPEGs included, are 8-bit
  samples, Flate at LanguageLevel 3 and RunLength at LanguageLevel 2.
- **LanguageLevel 2** has no `DeviceN` spaces and no smooth shadings: a mix of inks including a
  spot is written as its CMYK appearance (`converted_to_process`), an overprinting color of two
  or three process inks as DeviceCMYK with `setoverprint` (`approximated_overprints`), and
  gradients are rasterized at `FlattenOptions::raster_dpi` (`rasterized_gradients`). TrueType
  text is written as Type 42 fonts, which need an interpreter of version 2013 or later.

Not written yet: CFF and Type 1 fonts as fonts (they are drawn from outlines), 1-bit CCITT image
data (the reader hands over 8-bit samples), PICT previews, and fonts shared across pages (each
page defines its own, so pages stay independent). Gradients that don't extend at both ends are
refused, as the PDF writer refuses them.

## In DesignCraft and VectorCraft

- **Separations Preview**: export the spread to PDF
  in memory, `plates(pdf, 0, dpi, &Options::default())` at the zoom's resolution, then
  `composite(enabled, &cms)` for the canvas. The panel lists `p.inks` with a toggle per row
  feeding `enabled`, each row's percentage from `coverage_at` under the pointer
  (`pixel_at`), and the TAC and rich-black modes from `above(limit, enabled)` and
  `rich_black(black_start, enabled)` with `paint`. Single-plate view
  shows `p.plane(id)` as gray film. It would replace VectorCraft's `proof.rs`, which
  recolors the document and draws overprint as Darken.
- **Ink Manager** (DesignCraft's `InkManager` aliases and convert-to-process, VectorCraft's
  `inks.rs` plates): keep one `InkSet` per document, add each spot swatch with its Lab or
  CMYK alternate, and map the dialog's rows onto `alias`, `set_to_process` and
  `set_all_to_process`. The PDF writer resolves swatch colors through it; the Separations
  Preview then lists the plates the export produced.
- **Preflight**: `stats(&[])` gives per-ink max and mean coverage and the page's highest TAC
  and its position for a report line such as "TAC 340% at …, limit 300%".

## Credits

- Plate mode, ink discovery, the output-intent handling and the coverage readings and
  composite (`Separations::above`, `stats`, `composite`) come from
  [storytold/pdfcraft#2770](https://github.com/storytold/pdfcraft/pull/2770) by Guillem Hermida
  (guillehr2), with craft-cms in place of moxcms.
- Knockout groups in the renderer come from
  [storytold/pdfcraft#2974](https://github.com/storytold/pdfcraft/pull/2974) by mtlcl410.
- The flattener's planar regions (`flatten::geom`) are ported from VectorCraft at commit
  `c2b15982` by the VectorCraft contributors: `crates/pathops/src/pathfinder.rs`,
  `crates/pathops/src/boolean.rs` and `crates/engine/src/cmd/flatten.rs`.
- The flattener's compositor (`flatten::compose`) is ported from VectorCraft at commit
  `c2b15982` by the VectorCraft contributors: `Composer`, `region_fill` and the raster/vector
  balance in `crates/engine/src/cmd/flatten.rs`, and the blend formulas in
  `crates/color/src/blend.rs`.
- The flattener's raster step (`flatten::raster`) follows VectorCraft's `render_raster` in
  `crates/engine/src/cmd/flatten.rs` at commit `c2b15982`: the image reaching a pixel past its
  area, and the coverage of the art drawn opaque as the image's alpha.

All MIT OR Apache-2.0, as this crate.
