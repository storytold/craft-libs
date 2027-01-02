# craft-metafile

Metafiles for the Craft apps: one reader for WMF, EMF and EMF+, readers for QuickDraw PICT and binary
CGM, and writers for EMF, WMF and QuickDraw pictures (PICT).

- `parse(bytes) -> Picture` plays a file's records on a model of the GDI device context and
  returns what was drawn: paths, pattern fills, bitmaps and text, each with its clip.
- `parse_blended(bytes) -> Blended` also gives the blend each item needs, for a caller that can blend
  (see [Mix modes](#mix-modes)). It reads QuickDraw pictures as `parse_pict_blended` does.
- `size(bytes)` gives the picture's size from the header alone when the header decides it.
- `sniff(bytes) -> Option<Kind>` and `is_metafile(bytes)` recognise the formats.
- `Picture::fit` and `Picture::place` fit a picture (with crop fractions) into a rectangle for
  callers that draw it; `crop_window` is the crop rule they share with bitmaps (a negative crop
  side pads the picture).
- `write::emf` and `write::wmf` (feature `write`) write a list of drawing operations, and
  `write::PictWriter` writes a QuickDraw picture's polygons and pixel maps.
- `parse_pict(bytes)` reads QuickDraw pictures, and `parse_cgm(bytes, abstract_side)` and
  `is_cgm(bytes)` read binary Computer Graphics Metafiles (see [CGM](#cgm)), into the same
  `Picture`. `parse_pict_blended(bytes)` also gives the blend each item of a QuickDraw picture
  needs (see [QuickDraw pictures](#quickdraw-pictures)).
- `PartReader::new(source)` reads a metafile from a source that can seek (`Read + Seek`), such as a
  file on disk. Its `parse`, `parse_blended`, `parse_pict`, `parse_pict_blended`, `parse_cgm`, `unit_facts`,
  `ends_early` and `sniff` give what the functions of those names give for the same bytes. It holds
  the first 64 KiB of the file and one part of it, which is 64 KiB or the largest record. An EMF
  inside a WMF (at most 16 MiB) and the parameters of a CGM element are put together in memory.
  The source must not change while the reader is in use. An error of the source is returned as it
  is, also in place of a picture that was partly read. A source that returns `ErrorKind::Interrupted` is read again.
  A source that ends before its length is an error of the kind `UnexpectedEof`, also when only
  bytes that are passed over are missing.
- `Limits::for_chunks(chunks)` has the same `parse` methods for a file whose caller takes it as
  several chunks, each with the limits of a whole file (see [Files of several
  chunks](#files-of-several-chunks)). `PartReader::with_limits` takes it too.

The crate depends on `kurbo`, `thiserror`, `encoding_rs` (the code pages of 8-bit text), `image`
(PNG, JPEG, GIF, TIFF and BMP decoders, for the image files that EMF+ and `BI_JPEG`/`BI_PNG`
bitmaps carry), and `craft-tiff`, `craft-stream-codecs` and `craft-jpeg` for TIFF images with fax
(compression 2, 3 and 4) or JPEG (7) compression. It knows no fonts, no file system
and no application.

The feature `clip-ops` adds `craft-geom` and `craft-pathops`, which merge the outlines of clip shapes
that overlap (`RGN_OR` on clip paths, EMF+ unions, and cutting with a path that crosses itself under
the winding fill mode). `craft-pathops` needs the `linesweeper` patch of
this workspace, so an app that turns the feature on repeats that patch. Without the feature such a
clip stays as it was, or an EMF+ union becomes the rectangle around both areas, and the change is
counted in `ignored_clips`. Every other combination works without it.

## The model

A `Picture` has a size (points when the file states one: the EMF frame, the placeable WMF box, a
CGM picture's frame; device or logical units otherwise) and `items` in paint order, in `0..width` by `0..height`, y down:

| Item | What it holds |
|---|---|
| `Item::Path` | Segments (`Seg`: move, line, cubic, close), a fill colour, a stroke colour and width (0 is a hairline), the stroke's `LineStyle` (cap, join, miter limit, dashes), the fill rule. |
| `Item::Pattern` | A path filled with a repeating RGBA `Tile`: hatch and bitmap brushes, EMF+ gradients and textures. Fills with the same brush share one tile. |
| `Item::Bitmap` | RGBA8 pixels (straight alpha, rows top-down), the rectangle they fill and a `transform` that also holds a turn or a skew (then the rectangle is the box around it). |
| `Item::Text` | The string, the font the file asks for (family, height, weight, italic, underline, strike, character set), per-character advances, colours, alignment and a transform from text space. |

Every item carries the clip it was drawn under: `region` (the GDI clip region as rectangles) and
`clips` (clip paths from `SELECTCLIPPATH`, combined regions and EMF+ clips, outermost first; items
under the same clip share one `Arc<ClipPath>`). An item shows inside its region and inside each of its
clip paths. A clip that is everything outside a path is that path inside a rectangle around the whole
drawing, under the even-odd rule.

`Picture::skipped_records` counts records of a type the reader does not play, and region paints and
gradients whose data it cannot read or that are past a limit, so a caller can say that part of a file
was not read. The other fields report what the reader left out or drew differently:

| Field | Reports |
|---|---|
| `truncated` | The reader returned partial artwork after a limit stopped the parse or discarded an operation from a full path bracket. Truncation in a nested metafile also sets this flag. |
| `dropped_images` | Images that were not read: bitmaps past a size, item, byte or decode limit or not decodable, EMF+ metafile images that do not parse or are nested too deep, and pattern or texture brushes whose bitmap was not read, a pen's brush included (counted when the brush or pen is created). An image with no pixels, or drawn from a source rectangle that selects none, is not counted. |
| `ignored_clips` | Clip changes not applied as the file asks: a region of more rectangles than the limit or that cannot be read, and a combination whose outlines could not be merged (too many path operations, no work budget left, or the `clip-ops` feature is off). The clip then stays as it was, except that an EMF+ union becomes the rectangle around both areas. A change that cannot alter the clip is not counted. |
| `unplayed_raster_ops` | Shapes drawn as a copy under a mix mode that is not played (see [Mix modes](#mix-modes)). Raster operations that invert what is below, which a picture does not hold, such as `DSTINVERT`, a region inversion, or `PATINVERT` with a brush that is not black (the bits an operation takes from the source and the brush are drawn, and the inverted ones are read over white), and operations that read the brush when none is selected (the bitmap, if the operation reads it, is drawn as a plain copy). In a QuickDraw picture, drawings whose transfer mode is unknown or whose result can differ from QuickDraw's (see [QuickDraw pictures](#quickdraw-pictures)). |

An EMF+ metafile image adds its own counts, `skipped_records` included, once, the first time it is
drawn. A metafile image that the byte limit refuses is counted in `dropped_images`, and its own
counts are not added.

### Why this model

The three apps had two output models. WordCraft's and DeckCraft's readers produced a picture of
paths, bitmaps and text to draw. VectorCraft's reader built VectorCraft document nodes directly,
and kept what an editor needs and a renderer can lose: the pen's caps, joins and dashes, clip
paths as clips, and the turn of an image. The shared model is the picture, extended with exactly
those three things (`LineStyle`, `ClipPath`, `Item::Bitmap::transform`), so an editor can rebuild
objects from it and a renderer can draw it. Bitmaps are decoded RGBA rather than raw DIB bytes
because every caller needs pixels (two draw them, one re-encodes them as PNG), and because the
decoder is where the size, pixel and work limits have to be enforced.

## Records read

### WMF (MS-WMF)

| Group | Records |
|---|---|
| Headers | Placeable header, memory and disk metafile headers. |
| Embedded EMF | The EMF a WMF was converted from, in `META_ESCAPE_ENHANCED_METAFILE` records. It is played in place of the WMF when the WMF draws nothing. It is also played when it has an `ALPHABLEND` picture and the WMF states a size and has no bitmap, not even one that cannot be read. The EMF must then reach its end record without a limit, a dropped image, a skipped record or a record that is not read in full (cut short, with a list or string longer than its limit, with an EMF+ object that misses a piece, or with text by glyph number), and with no more ignored clips or unplayed raster operations than the WMF. In a WMF without a placeable header the EMF fills the window, so the size stays in the WMF's logical units. When such a WMF has no window and draws nothing, the picture has the EMF's size. |
| Mapping | `SETMAPMODE`, `SETWINDOWORG`, `SETWINDOWEXT`, `SETVIEWPORTORG`, `SETVIEWPORTEXT`, `OFFSETWINDOWORG`, `OFFSETVIEWPORTORG`, `SCALEWINDOWEXT`, `SCALEVIEWPORTEXT`, all map modes (text, metric, isotropic, anisotropic). A placeable file is played into its box the way Office plays it. |
| State | `SAVEDC`, `RESTOREDC`, `SETPOLYFILLMODE`, `SETROP2`, `SETBKMODE`, `SETBKCOLOR`, `SETTEXTCOLOR`, `SETTEXTALIGN`. |
| Objects | `CREATEPENINDIRECT` (style, cap and join bits), `CREATEBRUSHINDIRECT` (solid, null, hatched), `DIBCREATEPATTERNBRUSH`, `CREATEPATTERNBRUSH` (bitmaps of 1, 24 and 32 bits a pixel), `CREATEFONTINDIRECT`, `SELECTOBJECT`, `DELETEOBJECT`, stock objects, `CREATEREGION`. `CREATEPALETTE` takes its handle slot. |
| Drawing | `MOVETO`, `LINETO`, `POLYLINE`, `POLYGON`, `POLYPOLYGON`, `RECTANGLE`, `ROUNDRECT`, `ELLIPSE`, `ARC`, `PIE`, `CHORD`, `PATBLT`, `FILLREGION`, `FRAMEREGION`, `PAINTREGION`; `INVERTREGION` is counted in `unplayed_raster_ops`. |
| Bitmaps | `STRETCHDIB`, `DIBSTRETCHBLT`, `DIBBITBLT` (with or without a source). |
| Text | `EXTTEXTOUT` (rectangle, opaque, clipped, dx), `TEXTOUT`, decoded in the selected font's character set: code pages 1250 to 1258 and 874, Shift_JIS, UHC, GBK and Big5 (a double-byte character takes the advances of both its bytes), and the symbol character set (also the Symbol font under `DEFAULT_CHARSET`), whose codes stay in the private-use area at U+F000. Face names are read in the font's code page. Johab pairs are blanks. |
| Clipping | `INTERSECTCLIPRECT`, `EXCLUDECLIPRECT`, `SELECTCLIPREGION`, `OFFSETCLIPRGN`. |
| Not read | Flood fills, `SETPIXEL`, the device-dependent `BITBLT`, `STRETCHBLT` and `SETDIBTODEV`. They are counted in `skipped_records`. |

### EMF (MS-EMF)

| Group | Records |
|---|---|
| Header | Frame, device size in pixels, millimetres and (when present) micrometres. |
| Mapping | `SETMAPMODE`, window and viewport origin and extent, `SCALEVIEWPORTEXTEX`, `SCALEWINDOWEXTEX`, `SETWORLDTRANSFORM`, `MODIFYWORLDTRANSFORM`. |
| State | `SAVEDC`, `RESTOREDC`, `SETPOLYFILLMODE`, `SETROP2`, `SETBKMODE`, `SETBKCOLOR`, `SETTEXTCOLOR`, `SETTEXTALIGN`, `SETMITERLIMIT`, `SETARCDIRECTION`. |
| Objects | `CREATEPEN`, `EXTCREATEPEN` (cosmetic and geometric, cap, join, user-style dashes), `CREATEBRUSHINDIRECT`, `CREATEMONOBRUSH`, `CREATEDIBPATTERNBRUSHPT`, `EXTCREATEFONTINDIRECTW`, `SELECTOBJECT`, `DELETEOBJECT`, stock objects. |
| Drawing | `MOVETOEX`, `LINETO`, `POLYLINE(16)`, `POLYLINETO(16)`, `POLYGON(16)`, `POLYBEZIER(16)`, `POLYBEZIERTO(16)`, `POLYPOLYLINE(16)`, `POLYPOLYGON(16)`, `RECTANGLE`, `ROUNDRECT`, `ELLIPSE`, `ARC`, `CHORD`, `PIE`, `FILLRGN`, `FRAMERGN`, `PAINTRGN`; `INVERTRGN` is counted in `unplayed_raster_ops`. |
| Gradients | `GRADIENTFILL`, rectangles and triangles, as an `Item::Pattern` with a sampled tile (a shape of one color is an `Item::Path`). The alpha of its colors is not used. |
| Paths | `BEGINPATH`, `ENDPATH`, `CLOSEFIGURE`, `FILLPATH`, `STROKEPATH`, `STROKEANDFILLPATH`, `ABORTPATH`, `SELECTCLIPPATH` (all five modes). |
| Bitmaps | `BITBLT`, `STRETCHBLT`, `STRETCHDIBITS`, `SETDIBITSTODEVICE`, `ALPHABLEND` (constant and per-pixel alpha), `TRANSPARENTBLT`, `MASKBLT` and `PLGBLT` (the mask repeats when it is smaller than the drawing). |
| Raster operations | All 256, in WMF too. The source, the brush and the operation's truth table give each pixel; pixels that keep what is below are transparent. A pattern brush is read once for each source pixel. Source-less operations fill with the brush, black or white. `SRCAND`, `SRCPAINT` and `SRCINVERT` are drawn as they look over white. |
| Text | `EXTTEXTOUTA`, `EXTTEXTOUTW`, `SMALLTEXTOUT`; 8-bit strings are decoded as WMF text is; glyph-index strings are left out. |
| Clipping | `INTERSECTCLIPRECT`, `EXCLUDECLIPRECT`, `EXTSELECTCLIPRGN` (all five modes), `SELECTCLIPPATH`, `OFFSETCLIPRGN`, `SETMETARGN`. |
| Not read | `ANGLEARC`, `ARCTO`, `POLYDRAW(16)`, `SETPIXELV`, flood fills, `POLYTEXTOUT`, `WIDENPATH`, `SETLAYOUT`. Unknown types are counted in `skipped_records`. |

### Mix modes

The mix mode of `SETROP2` holds for the shapes, lines and painted regions of WMF and EMF records. Text
and gradients do not use it.

| Mode | Drawn as |
|---|---|
| `R2_COPYPEN` | A copy. |
| `R2_NOP` | Nothing. |
| `R2_NOT` | `parse_blended` gives a white item with `Difference`, over white paper: a white item of the same shape below all others. The colors of the pen and the brush are not used; a null pen or brush still draws nothing, and the gaps of a hatch stay gaps. `parse` draws a copy and counts it. |
| `R2_XORPEN`, `R2_MASKPEN` | The see-through shadow: a shape under `R2_XORPEN` gives its color to the black pixels of a pattern under `R2_MASKPEN`, whose white pixels keep what is below. Under `R2_MASKPEN`, a pen, a solid brush or a hatch is drawn as a copy, which is counted unless the pen or solid brush is black. |
| The others | A copy, counted. |

Each counted shape adds one to `unplayed_raster_ops`. `parse_blended` also gives a region inversion and
`DSTINVERT` as white with `Difference`, also a `MASKBLT` that inverts one side of its mask and leaves
the other alone; `parse` leaves them out and counts them. A hatch with gaps and
its outline under `R2_NOT` are two items that invert twice where they overlap, which is counted. In a
metafile image of an EMF+ file, `parse_blended` draws and counts what is inverted as `parse` does.
EMF+ records are drawn without a mix mode. A `SETROP2` record with a mode outside 1 to 16 leaves the
mode before it in place and is counted in `skipped_records`.

### EMF+ (MS-EMFPLUS)

A file with EMF+ records is played from them, as GDI+ plays it. In a dual file (one that also
draws the picture with plain EMF records, as a fallback for GDI) the plain records are skipped,
except those between an `EmfPlusGetDC` record and the next EMF+ record. What the EMF+ reader does
not read (the table's last row) is therefore lost in a dual file even where its EMF records carry it.

| Feature | Read |
|---|---|
| Objects | Brushes (solid, hatch, texture, linear gradient with preset colours or blend factors, path gradient), pens (colour and width), paths, regions, images, fonts, string formats; objects continued over several records. |
| Drawing | `FillRects`, `DrawRects`, `FillPolygon`, `DrawLines`, `FillEllipse`, `DrawEllipse`, `FillPie`, `DrawPie`, `DrawArc`, `FillPath`, `DrawPath`, `DrawBeziers`, `DrawCurve`, `DrawClosedCurve`, `FillClosedCurve`, `FillRegion`, `Clear`. |
| Images | `DrawImage`, `DrawImagePoints`: raw pixel formats, PNG, JPEG, GIF, TIFF and BMP payloads, and nested metafiles (three levels). |
| Text | `DrawString` (alignment, wrapping to the layout width), `DrawDriverString` with character codes, and with glyph indices in the Windows core fonts. |
| State | World and page transforms, `Save`, `Restore`, containers. |
| Clipping | `SetClipRect`, `SetClipPath`, `SetClipRegion`, `ResetClip`, `OffsetClip`, in all six combine modes, as are region nodes: rectangles and convex shapes cut the drawing itself, except a turned or skewed image that crosses one, which gets it as a clip path; other shapes are clip paths. |
| Hatch styles | The six basic and twelve percentage styles, and those that [the documentation](https://learn.microsoft.com/en-us/windows/win32/api/gdiplusenums/ne-gdiplusenums-hatchstyle) gives by spacing, width or square size: light, dark, wide and narrow lines, the small grid, both checkerboards and the outlined diamond. The others fill with the blend of their two colors. |
| Not read | Pen caps, joins and dashes (EMF+ strokes have the default line style), image attributes and effects, glyph indices of other fonts, rendering hints, `SetRenderingOrigin`, the terminal-server records. |

### Bitmaps (DIB)

`BITMAPINFOHEADER` and larger headers at 1, 4, 8, 16, 24 and 32 bits with `BI_RGB` or
`BI_BITFIELDS`; `BITMAPCOREHEADER` at 1, 4, 8 and 24 bits; `BI_JPEG` and `BI_PNG`. Bottom-up and
top-down rows, source rectangles (only the rows and columns a record draws are decoded), mirrored
destinations. RLE compression is not decoded.

## Writers (feature `write`)

`write::emf(ops, region, app, title)` and `write::wmf(ops, region)` take `write::Op`s in points,
y down, in paint order: `Fill` (path, fill rule, colour), `Invert` (path, fill rule: what is below
the path's interior, inverted), `Stroke` (path and `Pen`: colour, width, cap, join, miter limit,
dashes), `Image` (RGBA pixels, an affine placement, an opacity), `Clip` and `Unclip`. `region` is
the part of that space the picture covers. `Invert` is a white fill under
[`SETROP2` `R2_NOT`](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-setrop2)
in both formats, so a reader that plays no mix modes paints it white.

- EMF keeps curves, writes geometric pens (`EXTCREATEPEN`; dashes as `PS_USERSTYLE` when the pen
  can draw them, else one line per dash), path clips inside `SAVEDC`/`RESTOREDC`, opaque images as
  `STRETCHDIBITS` and translucent ones as `ALPHABLEND`, each under a world transform.
- WMF flattens curves, writes 16-bit coordinates behind a placeable header (at most 1440 units an
  inch, fewer for large pictures), and returns what it could not hold in `write::Wmf`
  (`translucent_images`, `turned_images`, `clips_ignored`, `oversized_images`,
  `oversized_inversions`). An inverted path is written as one record of at most 65,535 polygons,
  65,535 points a polygon and 2,000,000 points in all. Figures past the count of polygons are joined
  to others, and a path that still does not fit is left out.

`write::PictWriter` writes a QuickDraw version 2 picture (PICT) record by record, in device units
of 1 to 16 a point. `PictWriter::new(width, height, units)` starts a picture of `width` × `height`
points with the extended version 2 header, whose device frame is the frame in points times
`units`. `paint_poly(rgb, figures)` writes one `PaintPoly` of several figures joined into one
polygon (QuickDraw fills it even-odd), at most `PICT_MAX_POLY_POINTS` (8,189) points, and
`invert_poly(figures)` one `InvertPoly` of the same kind.
`direct_bits(width, height, pixels, dst)` writes one `DirectBitsRect` of 24-bit colour in 32-bit
pixels, rows packed with PackBits, at most `PICT_MAX_PIXMAP_SIDE` (4,095) pixels a side. A record
the format cannot hold returns false and writes nothing. `finish()` ends the picture and returns
the file with its 512 bytes of application data. Flattening curves, filling non-zero paths,
outlining strokes and compositing transparency are the caller's.

The reader reads back what the writers write; the tests round-trip EMF and WMF through `parse` and
PICT through `parse_pict`. `parse` gives an inverted path of an EMF or a WMF as a white one and counts
it in `unplayed_raster_ops`. `parse` and `parse_pict` leave an inverted polygon of a PICT out and
count it in `skipped_records`. `parse_blended` gives all of them as white with `Difference`, and
`parse_pict_blended` those of a PICT.

## QuickDraw pictures

`parse_pict` reads a PICT file, version 1 or 2, or a picture on its own into a `Picture` in points.
`parse_pict_blended` returns a `Blended`: the same picture, and in `blends` how each item mixes
with the items before it (`None` draws over them). A `Blend` works on each RGB channel from 0 to 1,
with `s` the item's color and `d` what is below: `Darken` is `min(s, d)`, `Lighten` `max(s, d)`,
`Multiply` `s·d`, `Screen` `s + d - s·d` and `Difference` `|s - d|`.

Pen, text and source transfer modes are played by *Imaging With QuickDraw*
([opcodes](https://dev.os9.ca/techpubs/mac/QuickDraw/QuickDraw-461.html),
[pattern modes](https://dev.os9.ca/techpubs/mac/QuickDraw/QuickDraw-75.html),
[color modes](https://dev.os9.ca/techpubs/mac/QuickDraw/QuickDraw-199.html)):

| Mode | Drawn as |
|---|---|
| Copy, or, bic and their opposites | Pixels alone: the foreground or background color as far as the source is black (or white), clear elsewhere. |
| Xor and its opposite, and the invert verbs | White with `Difference`, over white paper: a white item of the same shape below all others. |
| Inverting after `HiliteMode`, and `hilite`, in a picture that sets a highlight color | That color with `Multiply`. Counted when the background color is not white. |
| `blend` | Alpha from `OpColor`, 50% without one. Unequal channels are averaged and counted. |
| `addPin`, `subPin` | `Screen`, and `Multiply` by the inverse, then `Darken` or `Lighten` to an `OpColor` that limits them. Counted when a source channel is neither 0 nor full. |
| `addOver`, `subOver` | The source, and its inverse, with black left out. Always counted. |
| `transparent`, `addMax`, `adMin`, `grayishTextOr` | The background color left out; `Lighten`; `Darken`; half the foreground color. |

`unplayed_raster_ops` counts the drawings named as counted, the ones in a mode QuickDraw does not
have (drawn as a copy), and text whose mode also changes the cells behind the glyphs, other than a
copy. Text of only spaces is kept where its cells or its underline show. A pattern of colors is
drawn as it is in every pen mode. Lines and frames take a pattern's average color. `parse_pict`
leaves the invert verbs out (`skipped_records`) and draws the other modes that need a blend opaque
(`unplayed_raster_ops`).

`CompressedQuickTime` images in JPEG, PNG, GIF, TIFF, `raw `, `rle `, `rpza`, `smc `, `8BPS`
(Planar RGB) and `cvid` (Cinepak) are read, with their transfer mode and mask region; other formats
are counted in `dropped_images`. `rle ` of 1 bit is not read. The alpha channel of a `raw `, `rle `
or `8BPS` image of 32 bits a pixel is not used: QuickTime's
[alpha modes](https://developer.apple.com/documentation/quicktime-file-format/graphics_modes) are
drawn as a copy and counted in `unplayed_raster_ops`. A `cvid` image without color parts holds
palette indexes at 8 bits a pixel and gray levels at other depths, and one whose vectors do not code
every block once is not read. So each of its strips ends on a whole block of four rows, except the
last, which can end with the image. `UncompressedQuickTime` draws the pixel map inside it, placed by
its matrix.

A matte weighs the image against what is below it: black shows the image, white hides it, and the
levels between are the item's alpha
([CopyDeepMask](https://dev.os9.ca/techpubs/mac/QuickDraw/QuickDraw-168.html)). A colored pixel
weighs by the mean of its channels, and the drawing is counted in `unplayed_raster_ops`. So is an
`addPin` or `subPin` drawing that the matte hides in part, which is not held to `OpColor`. A matte that
cannot be read, does not cover the image's source rectangle, has clear pixels over it, or names a
part of another size than that rectangle is not applied and is counted in `ignored_clips`.

## CGM

`parse_cgm` reads the first picture of a Computer Graphics Metafile in the binary encoding of
ISO/IEC 8632-3, the encoding [WebCGM 2.1](https://www.w3.org/TR/webcgm21/) profiles, into a
`Picture` in points, y down. `is_cgm` recognizes the file by BEGIN METAFILE followed by METAFILE
VERSION.

- The frame is the VDC extent, its first corner at the bottom left: at the picture's metric scale,
  or scaled so its longer side is `abstract_side` points.
- Polylines, disjoint polylines, polybeziers and open arcs are stroked with the line attributes;
  line types 2 to 5 repeat at multiples of the line's width or of the nominal width, whichever is
  larger, and LINE AND EDGE TYPE DEFINITION defines others (one whose repeat length is shorter than
  1/100,000 of the picture's longer side is drawn solid).
- Polygons, polygon sets (without their hidden edges), rectangles, circles, ellipses, closed arcs
  and figures are filled by the interior style with the odd-even rule and outlined with the edge
  attributes while edges are visible.
- A figure's lines and closed shapes are outlined with the edge attributes at END FIGURE, and the
  visible edges of a polygon set in it with those at the polygon set. A gap between two lines of a
  region, or from the last one back to the first, is joined by a straight line that bounds the fill.
  It is outlined only after CONNECTING EDGE, with the edge attributes at that element. With a hollow
  interior the whole boundary shows in the fill color, below the edges, unless all of it is outlined.
- Markers are small paths, text, restricted text and appended text are `Text` items (the
  character height is the cap height, 0.7 of the type size, and the characters widen by the ratio
  of the base vector's length to the up vector's), and cell arrays are bitmaps, clear where a cell
  has the TRANSPARENT CELL COLOUR while it is on.
- Font names are ISO 8859-1, or UTF-8 or UTF-16 when BEGIN METAFILE's string designates one.
- The clip rectangle is each item's `region` while the clip indicator is on.

Where the file leaves a value to the device, the reader uses its own: a nominal line or edge is
1/1000 of the picture's longer side, a nominal marker and the character height when none is set
1/100 of it, and colors 0 to 7 of the default table are white (the background color when the file
sets one), black, red, green, blue, yellow, cyan and magenta.

`Cgm::notes` reports hatch, pattern and interpolated fills drawn in their fill color, a second
picture that was not read, CIE colors read as RGB, text paths other than right, restricted text
not fitted to its box, character spacing not applied, continuous text alignment drawn as left and
baseline (`text_alignment`), markers of a type the reader does not know drawn as plus signs
(`marker_types`), text cut at the character limit (`text_cut`), APPEND TEXT that followed a change
of the text's attributes and was set in the attributes its text began with (`append_attributes`),
font names past the first 256 of the font list (`fonts_cut`), text in a character set other than
ASCII, Latin-1, UTF-8 and UTF-16, or with SHIFT OUT or an escape sequence, read as Latin-1
(`unsupported_char_set`), elements of the bundled attributes model, which WebCGM prohibits and the
reader does not apply (`bundled_attributes`), and the drawing elements left out because their parameters are cut
short, describe no shape, or overflow a stroke width or dash length, and the descriptor, control
and attribute elements cut short or out of range (`damaged_elements`).
`Picture::skipped_records` counts the primitives not played (connecting edges that follow no line
of a figure, B-splines, hyperbolic and parabolic arcs, symbols, tiles, GDPs and segment copies), `truncated` a file cut
short or past a limit, and `dropped_images` the cell arrays not read. A frame whose size in points does not fit an `f32` stops
the parse with `truncated` and `TruncationReason::OpcodeLimitExceeded`. Clear text and character
encoded files are refused with `CgmError::NotBinary`.
The specifications the reader follows are listed in [PROVENANCE.md](PROVENANCE.md).

| Limit | Value | Past it |
|---|---|---|
| Elements in a file | 2^24 | The parse stops. |
| Bytes in one element, partitions joined | 256 MiB | The parse stops. |
| Items in a picture; path segments, a figure's boundary and its outline included | 2^20; 2^23 | The parse stops. |
| Bytes of items kept (segments, pixels, text, and the items, dashes and clip regions that hold them), and of a figure being read | 256 MiB | The parse stops; a cell array that would pass it is left out. |
| Cells in one cell array; cells along one side | 2^24; 30,000 | The cell array is left out, and counted in `dropped_images`. |
| Bytes that run-length cell arrays decode to in one file | 16 MiB, and 4096 for each byte of the file | The cell array is left out before it is decoded, and counted in `dropped_images`. |
| Colors in the color table; defined line types; dashes in one | 65,536; 256; 64 | Further ones are dropped. |
| Names in the font list; entries in the character set list | 256 | Further names are not read (`fonts_cut`), and text in those fonts uses the default font; further sets are read as unsupported. |
| Characters in one string of text | 16,384 | The string is cut and `Cgm::notes.text_cut` is set, including for appended text. |

## Limits

Every size, count and offset from a file is checked before it is used, with `get` and checked
arithmetic. Past a limit the reader keeps what it has (a shorter picture) or leaves the item out;
it never panics and never allocates from an unchecked count. Each limit has a test.

| Limit | Value | Past it |
|---|---|---|
| Items in a picture (CGM: 2^20, see its table) | 200,000 | The parse stops. |
| Bytes of path points and pixels kept (pattern brushes, clip paths, EMF+ objects with the nested pictures they hold, and EMF+ clips included) | 256 MiB | The parse stops; an EMF+ object past it is not stored. |
| Operations in one path bracket | 2,000,000 | The bracket stops growing and sets `truncated` when an operation is discarded. |
| Points in one record | 2,000,000 | An oversized record is left out. |
| Object table slots | 4,096 | The object is not stored. |
| `SAVEDC` depth, and EMF+ `Save` and container depth | 1,024 each | The parse stops. |
| Clip paths nested in one clip (the device context's clip, its metaregion and the EMF+ clip each have their own) | 32 | They are merged into one. When they cannot be, the clip stays as it was and the change is counted in `ignored_clips`. |
| Rectangles in one region record | 4,096 | The region is not read. It is counted in `ignored_clips` when a clip uses it and in `skipped_records` when a record paints it. |
| Strokes of one region frame, in each direction | 32,768 | The frame is counted in `skipped_records`. |
| Rectangles in the clip region an item carries (PICT: rectangles in any region) | 64 | The region is a clip path instead (PICT: further rectangles are dropped, which can only hide drawing). |
| Path operations merged in one clip combination | 4,096 | The clip change is counted in `ignored_clips`. |
| Thinnest part kept when clip outlines are merged | 2.5e-6 of the longer side of the shapes together, or an eighth of a unit when that is less (2^-23 of the farthest coordinate past 1,048,576, up to half a unit; at least 2.5e-10 of that side) | A thinner part is left out of the merged clip. |
| Work in one file: pixels of brush tiles, gradients, masks and raster operations, rectangles of regions, points and path segments read for clips, what each draw of a stored EMF+ path or image copies (a nested picture's points and pixels included), and cutting items to an EMF+ clip polygon | 2^28 steps | The parse stops; a clip change is counted in `ignored_clips`. |
| Pen style entries | 16 | Further entries are dropped. |
| Pixels in one bitmap, with a GIF's first frame when it is wider or taller than the image | 40,000,000 | The bitmap is left out. |
| Pixels of a `MASKBLT` that only fills with the brush | 4,000,000 | The mask is drawn coarser. |
| Bitmap side drawn | 30,000 | The bitmap is left out before it is decoded. |
| JPEG or PNG side | 32,768 | The image is left out before it is decoded. |
| Pixels of compressed images (QuickTime images included) decoded in one file, counting a GIF's first frame when it is wider or taller than the image, the full width of a TIFF's tiles, one pixel for every byte of an LZW or deflated TIFF and 4096 for each of its strips or tiles, what a TIFF with fax or JPEG compression costs (see the next row), and a JPEG's pixels again for every 8 scans after its first | 2^28 | Further images are left out before they are decoded. An image that costs more than this alone takes nothing from the budget. |
| Pixels a TIFF with fax or JPEG compression costs: those of the image, 4096 for each strip or tile, and for each its own pixels. Fax adds 4 for each byte of code. JPEG takes the size in the JPEG's own header, counts it again for every 8 scans after the first, and adds 1 for each byte and 64 for each byte of a Huffman table | 2^28 | The image is left out before it is decoded. |
| Memory the decoder of one JPEG strip or tile of a TIFF may take, about 27 bytes a pixel with full color and 15 with halved color | 512 MiB | The image is left out before it is decoded. |
| Bytes the decoder of a TIFF with another compression reads | four times the file, 65,536, and 512 for each strip or tile | The image is left out. |
| TIFF with the uncompressed mode of fax compression, old-style JPEG compression (6), shared JPEG tables of more than 65,536 bytes, JPEG samples that are not 8 bits, are in separate planes or are inks other than CMYK, a JPEG that does not cover its strip or tile, fax or JPEG data that is damaged or cut short (left out once it is decoded), 64-bit offsets, more than 8 samples a pixel, tiles with samples that are neither color nor alpha, a tile side over 32,768, strips or tiles of more bytes than the file, or one of the fields that give these twice | none | The image is left out before it is decoded. |
| Pixels of all images and pixel patterns in one QuickDraw picture | 40,000,000 | Further images are left out before they are decoded. A QuickTime image that fails to decode takes nothing from this limit. |
| Pattern tile side | 256 | The brush is not made. |
| Cells of a `GRADIENTFILL` shape, across and down | 128 | The colors between cells come from smoothing the tile. A diagonal triangle thinner than a cell does not keep the colors across it apart. |
| Characters in one string | 16,384 (EMF+: 32,768) | The string is cut. |
| EMF+ objects | 64 | Ignored. |
| EMF+ points in one record; region nodes | 100,000 | The list is cut; the region is not made. |
| EMF+ region depth | 32 | The region is not made. |
| EMF+ gradient stops | 256 | The count is cut. |
| EMF+ continued object | 64 MiB | The size is cut; nothing is reserved ahead. |
| Nested metafiles | 3 levels | The inner picture is not read. |
| Clipping work per item, and per clip area | 1,000,000 and 4,000,000 steps | The item is left out, except a turned image that has its clip path by then: its bounds are the overlap of its box and the clip's. The clip takes the second area as a clip path. |
| Masking a bitmap to a clip that is not a rectangle | 5,000,000 point tests | The bitmap is left out. |
| Placed path elements, clip regions included (`Picture::place`) | 500,000 | Placing stops. |
| Placed coordinates (`Picture::place`) | ±1,000,000 | The item is left out. |
| Placed pen width (`Picture::place`) | Twice the diagonal of the frame and the path together | The width is held there. |
| Writers: dashes cut from one stroke | 100,000 | The stroke is written solid. |
| Writers: segments from one curve | about 4,096 | The tolerance is raised. |

A limit that stops the parse sets `Picture::truncated`, and a bitmap, metafile image or pattern
brush whose pixels were not read is counted in `Picture::dropped_images`. These are not reported:
oversized path records discarded at the per-record point limit, and the limits that cut a string, a clip region, a pen style or an EMF+ point list or gradient
short, items left out by the clipping and masking limits, and an EMF+ continued object whose pieces
never complete.

The tests parse every prefix of sample files, files with each byte replaced, and random bytes.

### Files of several chunks

`parse` and the other functions apply these limits to the whole file. `Limits::for_chunks(chunks)`
multiplies the limits on a whole file by a number of chunks, which the caller works out from the
length of the file:

- items, and the bytes of path points and pixels kept;
- the operations that the records of a file add to one path bracket;
- the work, and the pixels of compressed images;
- in a QuickDraw picture, the opcodes (2^22), the steps its regions take to read (2^28), the
  unpacked rows of its images (2^30 bytes) and the pixels of its images and patterns;
- in a CGM, the elements, the items, the path segments and the bytes of items kept.

Every other limit stays as it is, such as those on one record, bitmap, cell array, string or clip,
on the object, font and color tables, on nesting, and on `Picture::place`.

`Limits::with_room(room)` checks the memory. The reader calls `room(bytes)` each time the picture
grows past another 256 MiB, an image about to be decoded included, and `bytes` is 512 MiB for each of
them. A list of items or path points counts with the room it has allocated. When `room` returns false, the
parse gives an `io::Error` of the kind `OutOfMemory` and no picture. The exception is an EMF inside a WMF
that draws something itself: the WMF's own drawing is given. Without `with_room`, no memory is checked. The methods of `Limits` return what those of `PartReader` do: an `io::Result` around the
result of the function of the same name.

## What stays in the apps

- Mapping a `Picture` onto the app's document: VectorCraft builds paths, clipping groups, images
  and point type from the items (joining consecutive lines into one path, dropping a clip that
  covers the whole frame, turning skipped records and hatch and pattern fills into its warnings);
  WordCraft and DeckCraft keep a picture as a picture.
- Drawing: rasterising and PDF output of placed items, font lookup, shaping and glyph drawing
  (`Text` only names a font), caching of parsed pictures.
- For the writers: walking the document into `write::Op`s. Gradients, pattern fills, type as
  outlines, stroke alignment, width profiles, arrowheads, effects and opacity are decided there,
  as is scaling an image down before it is written and the wording of any warning.

## Origin

| Part | From |
|---|---|
| The reader (`canvas`, `emf`, `wmf`, `geom`, `place`, `bytes`) | DeckCraft `crates/metafile` at `cf0d7fbb`, itself ported from WordCraft at `05679497`. |
| EMF+ (`emfplus`), clip regions (`clip`, `cliprect`), text (`text`), pattern and hatch brushes | DeckCraft. |
| The cropped, depth-once DIB decoder (`dib`), the bitmap side cap, `size`, `crop_window`, the free-slot object table, capacity-based budget charging, the exact reservation for poly-polygon groups | WordCraft `crates/metafile` at `639b8133`, merged three ways over the common ancestor. |
| `LineStyle`, clip paths, `Item::Bitmap::transform`, `skipped_records`, the records behind them (`EXTCREATEPEN` entries, `SETMITERLIMIT`, `SETARCDIRECTION`, `SCALEVIEWPORTEXTEX`, `SCALEWINDOWEXTEX`, `SELECTCLIPPATH`, `ABORTPATH`), closing figures in `STROKEANDFILLPATH`, the micrometre device size, core-header, JPEG and PNG bitmaps, the per-file decode budget | VectorCraft `crates/metafile` at `3deafc24` (its reader's behaviour, written anew on this model). |
| The CGM reader (`cgm`) | Written anew for this crate from the specifications listed in [PROVENANCE.md](PROVENANCE.md). |
| The EMF and WMF writers (`write::emf`, `write::wmf`) | VectorCraft `crates/metafile` (`emf.rs`, `wmf.rs`, the encoding half of `dib.rs`, `vectorcraft_geom::flatten`). |
| The PICT writer (`write::PictWriter`, `write/pict.rs`) | Written for this crate from the opcodes and data layouts of *Imaging With QuickDraw*, appendix A. |

The three code sources (DeckCraft, WordCraft and VectorCraft) are MIT OR Apache-2.0. The tests build every file they read in code; the crate
bundles no sample files.

## Migration

### DeckCraft (`deckcraft-metafile`)

| Before | After |
|---|---|
| `deckcraft_metafile::{parse, is_metafile, Picture, Item, Seg, Tile, Text, Font, HAlign, VAlign, SYMBOL_CHARSET, PlacedItem, MAX_BITMAP_SIDE, Error}` | The same names in `craft_metafile`. |
| `Item::Path { segs, fill, stroke, even_odd, region }` | Adds `line` and `clips`. Draw `line` when stroking; clip to each of `clips` as to `region`. |
| `Item::Bitmap { rect, .. }`, `Item::Pattern { .. }`, `Text` | Add `clips`; `Item::Bitmap` adds `transform` (equal to `rect` unless the bitmap is turned). |
| `PlacedItem::*` | Add `clips` (`PlacedClip`: a path and its fill rule); `Path` adds `line`; `Bitmap` adds `transform`. |
| `Picture { width, height, items }` | Adds `skipped_records`. |
| `Picture::fit` with crops clamped to 95% a side | `crop_window`: each axis keeps at least 0.5%. |

### WordCraft (`wordcraft-metafile`)

| Before | After |
|---|---|
| `parse`, `size`, `is_metafile`, `Picture`, `Seg`, `Error`, `MAX_BITMAP_SIDE`, `crop_window`, `Picture::{has_size, fit, place}`, `Item::take_pixels` | The same names in `craft_metafile`. |
| `Item::Path`, `Item::Bitmap` | Add `region`, `clips`, `line`, `transform` as above; new `Item::Pattern` (hatch and pattern brushes now draw). |
| `Text { text, x, y, size, cell, font, bold, italic, color, angle, halign, valign, dx }` | `Text { transform, text, dx, font: Font { family, height, weight, italic, .. }, color, background, h_align, v_align, clip, region, clips }`. The reference point and angle are in `transform`; `size` is `font.height.abs()` in text units and `cell` is `font.height > 0`; `bold` is `font.weight >= 600`. A height of 0 and an empty family are the file's "default font": WordCraft's 16-unit Arial default moves to WordCraft. |
| `Text::layout`, `TextLayout` | Stay in WordCraft, over the shared `Text`. |
| `PlacedItem::Text { index, tf }` | `PlacedItem::Text { index, transform, clip, region, clips }`. |
| Text from `EXTTEXTOUTW` only | Also `EXTTEXTOUTA`, `SMALLTEXTOUT`, WMF text, opaque backgrounds, EMF+ strings. |

### VectorCraft (`vectorcraft-metafile`)

| Before | After |
|---|---|
| `sniff`, `Kind` | `craft_metafile::{sniff, Kind}`. |
| `import(bytes) -> Imported { document, kind, warnings }` | `craft_metafile::parse(bytes)`, then VectorCraft's own mapping of `Picture` to a `Document`: `Item::Path` to a path node (`line` to cap, join, miter limit and dash), `clips` to clipping groups (`Arc::ptr_eq` groups items), `region` to a rectangle clip, `Item::Bitmap` to an image placed by `transform`, `Item::Text` to point type, `Item::Pattern` to its tile or a flat colour, `skipped_records` to the warning. |
| `export(doc, region, kind) -> Output` | VectorCraft's `scene` walk produces `craft_metafile::write::Op`s, then `write::emf(&ops, region, "VectorCraft", &doc.title)` or `write::wmf(&ops, region)`; `Wmf`'s flags become the two WMF warnings. |
| `scene::Pen { cap: LineCap, join: LineJoin, dash: Option<Dash> }` | `write::Pen { cap: Cap, join: Join, dash: Option<write::Dash> }` (`Cap::Flat` is `LineCap::Butt`). A dash with `align_corners`, or one `Dash::emf_pen_draws` refuses, is cut by VectorCraft and passed as the path with no dash, to keep its own dash cutting. |
| `dib::Rgba::fitted`, `to_png` | Stay in VectorCraft. |
| EMF+ only files: a warning and nothing imported | They are read. |
