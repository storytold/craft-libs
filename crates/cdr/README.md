# craft-cdr

A bounded Rust reader for `.cdr` drawings of versions 1 to 27 (and `.cdt` templates), and a
writer of version 15 drawings.
It reads the `WL` files of versions 1 and 2, the RIFF chunk tree of versions 3 and later with its
compressed lists, the ZIP packages that versions 14 and later save (with the data streams of
versions 16 and later) and the records listed below, and hands the engine a drawing in points,
with each object's transform. `write` writes a drawing back out as a `.cdr` file of version 15
(see [Writing](#writing)).

## What is read

| In the `.cdr` file | Read as |
|---|---|
| ZIP packages: `content/riffData.cdr` (versions 14 and 15), `content/root.dat` with the data streams `content/dataFileList.dat` names (16 on) | the RIFF chunk tree; a data stream is inflated only when a chunk the reader reads, or a list it splits, points into it |
| Pages, the page size in `mcfg` or a page's own size | pages, laid out by the engine as artboards side by side |
| The document setting that shows the fills of open curves (`pref`; the sample files hold it from version 15) | `Drawing::open_curves_filled`, `None` for a file without the setting. An open curve keeps its fill whatever the setting is, and the application decides whether to draw it |
| Layers (drawing, desktop, guides and grid layers), the master page's among them | layers by name and kind |
| The hidden and locked flags of layers, groups and objects | flags |
| Guidelines (object type 0x16, and the version 7 `guid` chunk) | guidelines at their point and angle |
| Groups (`LIST grp `) | groups |
| Linked groups that hold objects (`LIST lnkg`: the steps of a contour, the strokes of a brush), with the matrix that places them | groups of those objects; the link to the contoured object or the brushed path is not read |
| Blends from version 9 (a `LIST lnkg` of type 7 without objects, and the link table `lnkt` that names what it links) | with `read_with_blends`, chains that identify neighboring objects in the drawing and give the step count, the path the steps follow, and from version 23 the rotation, accelerations and color settings. Blends that share an object form one chain |
| Live drop shadows from version 13 (a `LIST lnkg` of type 23 without objects) | with `read_with_effects`, the object that casts each shadow, the shadow's offset, opacity, feather, color and blend mode, and from version 23 the edge, turn and reach of one that falls away from its object |
| Live extrusions from version 16 (a `LIST lnkg` of type 8 without objects, and an entry of type 4 in the extruded object's `trfd`) | with `read_with_effects`, the extruded object, the vanishing point in its own space, how far the far face lies towards it, and the colour of the faces or the two colours they shade from and to |
| Clipping containers and the groups of `LIST clpt` they clip | the container with the objects it clips |
| Curves (point lists of moves, lines and cubic curves) and paths (object type 0x25, version 10 on) | paths |
| Rectangles (one corner radius, four from version 9) | rectangles with each corner's radius |
| Ellipses, arcs and pies | ellipses, and paths for arcs and pies |
| Polygons and stars (a base side copied for each side) | paths |
| Uniform fills: CMYK, CMY, RGB, gray, registration, library colors | colors, spot colors with their tints |
| Linear and radial fountain fills of shapes from version 13 | fountain fills: the stops with their colors, offsets and opacity, the midpoint, and the center and size as shares of the shape's box. A linear fill also gives the points of its first and last colors on the shape. A fill that several shapes use is read once |
| Two-color pattern, color bitmap and texture fills of shapes from version 6 | tiles: the pattern's 1-bit picture with its two colors, or the `bmp ` bitmap, and the matrix that places the first tile, from the bottom left corner of the shape's box in the drawing. A picture that several shapes use is read once |
| Vector pattern fills of shapes from version 6, whose drawing is a `.cmx` file in a `vpat` chunk | vector tiles: the drawing's objects as `read_cmx` reads them, the part of the drawing that one tile shows, and the matrix that places it on the first tile. A drawing that several shapes use is read once |
| The fill's winding flag | the nonzero fill rule, or even-odd |
| Outlines: width, caps, joins, dashes, the no-outline and behind-the-fill flags, and from version 13 a library color named in their property list | outlines |
| The arrowheads that outlines name, from version 3 | arrowheads at the ends of the shape's open subpaths: each head's shape in outline widths, with the end of the line at the origin, and how far from its end the line stops. A head that several shapes use is read once. Shapes without an open subpath, bitmaps and text take none |
| Uniform transparency (version 7 on) and its merge mode | the shape's opacity and blend mode |
| Linear graded transparency of shapes in versions 13 to 15 | an opacity mask: a grayscale fountain fill and the points of its opaque and its clear end on the shape |
| Transparency of shapes from version 13 that a grayscale bitmap grades, as that of a drop shadow turned into art | with `read_with_effects`, the picture, its place on the shape, and the opacity of its black and of its white (`Shape::opacity_picture`) |
| Styles (`LIST stlt`, versions 7 to 15) that objects name | the fill and outline of an object that has none of its own |
| Bitmaps from version 6 (object type 5 and the `bmp ` chunk it names): RGB, CMYK, grayscale, 1-bit, indexed and L\*a\*b\* pixels, and the transparency mask | images: the pixels from the top row down (1-bit pixels as stored, one bit each), the mask as alpha, the box the object places them in, its transform, and the object's fill and outline; on a 1-bit bitmap the outline's color shows the black pixels and the fill the white ones. From version 9 the outline a bitmap is cropped to is a path in the space of its pixels, and the pixels outside it are kept. A bitmap that several objects show is read once |
| Artistic and paragraph text of versions 7 to 15 (`txsm`), with the fonts (`font`) and the font, size and alignment each paragraph's style gives | text from a point, or in a frame of its width and height; paragraphs with their alignment; runs of characters with their font name, size, weight, italic, fill and outline |
| Artistic and paragraph text of version 16 and later (`txsm`, whose paragraph and character styles are JSON texts) | the same text, from the font, size, weight, italic, fill and outline of each character's style entry over its paragraph's, the paragraph's alignment, and its line spacing as a fraction of the font's line height (`Paragraph::line_spacing`) |
| Text set along a path, from version 7, with the link (`lnkt`) that names the path | the text, with the path as its object places it, how far along it and from it the text lies, and whether that place is the text's start or its middle (`Text::on_path`) |

In text, a byte reads in the code page of its font's character set, and a carriage return becomes
a line break. The symbol set (2) reads its bytes from 0x80 as the private-use characters U+F080 to
U+F0FF. The multibyte sets (Japanese, Korean and Chinese) are not decoded: their bytes from 0x80
read as Windows-1252, with the unsupported-objects warning, also in a font name before version 12.
In versions 7 to 15, a size that is not above 0 in a character or paragraph style is damage.
Paragraph spacing and the case (all capitals, small capitals) are not read or reported in those
versions. Tabs, bullets, hyphenation, drop caps, indents, underlines, overlines, strikethrough,
superscript and subscript are not read and give the unsupported-objects warning. Characters that
their style turns or shifts are read in place with that warning. A text object whose list holds
no `txsm` chunk is left out with the same warning.

Text set along a path keeps the matrix it has without the path, and an application that does not use
`Text::on_path` draws it straight. The reader leaves `on_path` empty, with the unsupported-objects
warning, when it does not find or cannot read the path, and when the path is placed as one point or
past what a number holds. The same warning comes with an `on_path` whose place is not certain: on a rectangle, a polygon, an arc or a path of several parts, for text that is
centered, aligned right or justified, and for fields that hold values no sample file shows.

The scale of a paragraph text's transform sizes its frame without stretching the letters. A scale
that flattens a side stays in the matrix. Paragraph text of versions 7 to 15 in several columns reads
as one column from the top of its frame, with the unsupported-objects warning. A paragraph that
flows inside a shape reads as editable text in a rectangular frame and gives the same warning.

In text of version 16 and later, spacing between characters and words, indents, bullets, drop caps,
hyphenation, tab characters, dashed text outlines, underlines, shifted or turned characters and colors
with a palette or a tint are not read and give the unsupported-objects warning. A color in a model
that is not read shows black with the unknown-colors warning. Text in more than one frame
or with a nonzero value after its paragraphs is left out and counted. A size that is not above 0 is
passed over. The reader returns percentage line spacing as a fraction (1.0 is 100 %). The
application applies it to the line height of the run's font. A frame of several columns, or one that
does not set its text from the top, reads as one column from the top with the unsupported-objects
warning.

In that text, Hebrew and Arabic letters take the font, size, weight and italic that the style names
for right-to-left text, and Chinese, Japanese and Korean ones the font, weight and italic it names for
East Asian text. In a Chinese, Japanese or Korean language Latin and East Asian letters take the East
Asian size, in any other the Latin one. An East Asian letter gives the unsupported-objects warning
when the two sizes differ and the language is another one.

In text of versions 7 to 15, the same letters take the font, size, weight and italic that the
paragraph's style names for their script, whatever the language. A script whose font has no record in
the drawing takes the Latin one. A font, size or style flags set on characters apply to every script.
A Hebrew or Arabic letter stored as one byte, as every letter is before version 12, takes the font for
right-to-left text only when that font is of the character set that reads the byte.

The midpoint of a fountain fill is given and not applied to its stops. When a stop
holds a midpoint other than the fill's, 50 and 0, or the stops hold different ones, those are left out
with the unsupported-fills warning. Conical and square fountain
fills, fills that sweep the hue, radial fills whose axes are not square to each other, and fountain
fills on text and bitmaps are left out with the unsupported-fills warning. Graded transparency of
other kinds and versions, and on text and bitmaps, is not applied, with the lenses warning, apart from
what `read_with_effects` reads. The
`.cdr` writer refuses a drawing with a fountain fill or a graded transparency, and the `.cmx` writer
leaves them out and reports it.

Tiles keep their size and stay upright on a shape that is turned or scaled. A fill whose tiles
start elsewhere, whose next row or column is moved along, that is mirrored, or that is set to
change with its shape on one that is turned or scaled, reads as plain tiles with the
unsupported-fills warning. So does a vector pattern on a shape whose `ftil` chunk moves, turns or
scales it. The matrix of a linked group places the shape, and the tiles then start
at the corner of its box there. A texture whose bitmap or a vector pattern whose drawing the file
does not hold, a vector pattern's drawing with 16-bit coordinates or in big-endian byte order, tiles
on text or on a bitmap, and tiles whose place is past what a 64-bit float holds are left out with
that warning. A vector pattern whose drawing is empty paints nothing. What `read_cmx` does not read
in a pattern's drawing is missing from its tiles, with the warning that names it.
The `.cdr` writer refuses a drawing with tiles, and the `.cmx` writer leaves them out and reports
it.

The reader looks up an arrowhead only for a shape with an outline and an open subpath. When the file
does not hold it, the shape is read without it, with the arrowheads warning. The `.cdr` writer
refuses a drawing with arrowheads, and the `.cmx` writer leaves them out and reports it.

`read` returns the blend's end objects in their usual lists and counts the blend in
`left_out.linked_groups` with the unsupported-objects warning. Call `read_with_blends` for the
drawing and its blend chains. Use `BlendChain::objects` to find the end objects in the drawing.
The file stores only the settings for the steps, which an app can use to generate them.

With `read_with_blends`, a blend is left out with the unsupported-objects warning if either end
object was left out, the link table names a different pair, or the step count falls outside 1 to
999. It is also left out when the link table does not name it and part of the table, or of the list
that holds it, can't be read, since its end objects are then not known. A blend whose own number is
there and can't be read is left out as well. A live drop shadow beside a blend does not change which
objects the blend joins, though `read_with_blends` leaves the shadow out. The same warning covers unsupported settings, including settings outside the defaults in
versions 9 to 22, unknown flags, and spacing or turning along a path. A missing path or one used by
a blend inside a linked group also gives this warning. A blend whose steps are read is excluded
from the linked group count. Both writers take the drawing and write its objects.

`read_with_effects` gives what `read_with_blends` does, the live drop shadows, the live extrusions,
and the pictures that grade the transparency of shapes. These pictures count toward
`Limits::tile_bytes`, as fills do. The other two functions count each shadow and extrusion in
`left_out.linked_groups` with the unsupported-objects warning, and return a shape whose
transparency a picture grades opaque with the lenses warning.
Use `DropShadow::caster` to find the object of a shadow in the drawing. A shadow is still left out,
counted and with the warning when its kind, layout or opacity is not one the reader knows, when its
object was left out or its matrix can't be read, when the link table names another object than the
one before it, and in a linked group with a matrix. So is one that the table does not name when part
of the table, or an object of the list, can't be read. How a shadow that falls away fades, and a merge mode without a blend mode, give the same warning. The feather is the number the file
stores, whose unit the file does not name.

An extrusion is read from the shape or text object's own `trfd` and the linked group of type 8 after
it, which the link table names as kind 0x30. Its vanishing point is in the object's own space before
its matrix (for paragraph text, the matrix after the scale moves into its frame); each point of the
near face moves `Extrusion::depth` of the way towards it for the far face. The faces take one colour, or shade from two when the record's flags say so. Use
`Extrusion::extruded` to find the object in the drawing. An extrusion is left out, counted and with
the unsupported-objects warning when its record is not laid out as read, when its entry or record is
cut short or its matrices flatten the object, when it is before version 16 or on an object that is
not a shape or text, or when it is in a linked group with a matrix. The extrusion linked group's own matrix repeats the matrices after the entry in both files seen; the reader applies those from the object's `trfd` and does not apply the group's matrix again. The other fields of the record
(the turn in space, lights and bevel) are not read, and the layout is assumed from two version 27
files (R120).

Text before version 7, bitmaps before version 6 and in other color models,
linked groups that hold no objects (extrusions before version 16, and the blends, drop shadows and
extrusions that a read leaves out), B-spline curves, fountain
fills before version 13, PostScript fills, pattern and texture fills before version 6, lenses,
transparency other than uniform transparency of version 7 and later, the linear graded
transparency of versions 13 to 15 and the pictures above, merge modes without a
VectorCraft blend mode, and groups that a bitmap or a text object would clip are not read; the
drawing's `warnings` name each kind it held.
Its `left_out` counts the text, bitmaps, linked groups without objects and objects of other types
left out, and the clipping containers, bitmaps and text objects that lost what they clip: a bitmap
or text object counts there when it names a group to clip that holds objects, whether the object
itself is read or left out. A group to clip that lost lists to damage or a limit counts as one that
held objects. A container that lost objects counts even when it keeps text without characters or
1-bit bitmaps whose pixels are all clear and bitmaps cropped to nothing. The objects left out of a vector pattern's drawing count
once, however many shapes it fills. Drawings of versions after 27 are refused, and so are packages
that are encrypted, ZIP64 archives or split across files.

VectorCraft reads a uniform transparency's stored value as the transparency in percent (0 opaque,
100 clear), and a winding flag other than 0 as the nonzero fill rule. These are VectorCraft's own
readings: no public source states either direction.

## Versions 1 to 4

Public specifications cover only parts of these versions, such as the version 3 fill and page
settings. For the rest, the reader follows the layouts of public sample files that
`PROVENANCE.md` lists (rows R31 to R44 and R105), and its tests read the synthetic files that
`src/synth.rs` builds from those rows.

| Version | Read | Left out or refused |
|---|---|---|
| 1 and 2 (`WL` files) | the page size; rectangles with one corner radius, whole ellipses and curves, each with its matrix; uniform fills and outlines with their width and color, in CMYK percent and the inks black and white. The objects come in on one page and one layer, front to back | text and objects of other types, and ellipses whose two angles differ (arcs and pies), with the unsupported-objects warning; fills of other types, with the unsupported-fills warning; inks of a numbered library, which read as spot colors without a look; groups and layers, whose records are passed over; dashes, caps, joins and arrowheads, which the reader does not look for; the records after a drawn object of another type, with the unsupported-objects warning |
| 3 (RIFF, form type `CDR `) | the page size from the page's corners; pages, layers and groups; rectangles, ellipses, arcs and curves with the matrices of the object and of the groups around it; uniform fills; outlines with their width, color, caps, joins, dashes and arrowheads | text and bitmaps; envelopes, with the envelopes warning (the objects and groups under one keep their outlines and matrices); fountain, pattern and texture fills |
| 4 (RIFF, form type `CDR4`) | as version 5, with the colors and the fixed-point transforms of version 4 | as version 5 |

A file is taken for version 1 or 2 by its content only when, after `WL`, its marker byte is one of
`e`, `l` and `m`, the next byte is zero, and the offsets of its header fit the file. The reader
reports version 1 for the marker `e` and version 2 for the other two. A RIFF file that names
a version before 3 is refused, and so is the version 4 template form type `CDST`, which reads as
not a `.cdr` drawing.

## Previews

`preview` returns the picture a `.cdr` file keeps of its drawing without reading the drawing (rows
R75 and R76). In versions 4 to 13 the picture is the `DISP` chunk, returned as a BMP file. In versions
14 to 16 it is the package member `metadata/thumbnails/thumbnail.bmp`, and from version 17 on it
is `previews/thumbnail.png`. The package's drawing stream is not read, so a package that holds
both members gives the PNG. Files of versions 1 and 3 keep no picture. A version 2 file keeps a
1-bit picture (R40) that `preview` does not read, so it refuses the file. `preview` does not check
the drawing's version, so a RIFF file that `read` refuses for its version, such as one that names a
version before 3, still gives its `DISP` picture.

A `DISP` bitmap must start with the 4 bytes `08 00 00 00`, have a 40-byte info header and be
uncompressed (compression 0, or 3 with color masks at 16 or 32 bits). A `DISP` chunk of another
kind, or a bitmap with another header length or compression, is passed over without checking the
rest of its bytes, and a file with no other `DISP` chunk is refused. A RIFF file without a `DISP` bitmap is refused as damaged when its last chunk does not end
where the form's length says the form ends, which includes a file cut short. The bytes are returned
still encoded, so the caller decodes them within its own image limits.

## `.cmx` files

`read_cmx` reads `.cmx` exchange files with 32-bit coordinates (rows R53 to R63 and R106) into the same
drawing model, with a version of 0. It reads the color, pen, line type, dash, outline and
arrowhead tables, then each page's instructions in drawing order:

| In the `.cmx` file | Read as |
|---|---|
| Pages, with the size the page gives, or else the size of the drawing's bounds that the page stores | pages; a page sized to the bounds is centered on them |
| Layers, by their UTF-16 or 8-bit name | drawing layers, unnamed when the file gives no name; a layer that holds nothing is left out |
| Groups | groups |
| Curves (moves, lines and cubic curves, as `.cdr` point lists) | paths |
| Uniform fills: CMYK in percent or 0 to 255, CMY, RGB, gray, and library colors with their names | colors, spot colors |
| Outlines: width, color, caps, joins, dashes, the no-outline, behind-the-fill and scaled-with flags | outlines |
| The arrowheads that outlines name | arrowheads at the ends of a curve's open subpaths, as for a `.cdr` drawing |

Text, images, rectangles, ellipses, clipping paths, fills other than uniform ones and lenses are
not read; the drawing's `warnings` name each kind it held. A clipping
path is left out and the objects it clips are read without it. Files in big-endian byte order and
files with 16-bit coordinates are refused.

`write_cmx` writes a drawing as a `.cmx` file with 32-bit coordinates in the layouts `read_cmx`
reads, so that `read_cmx` leaves nothing out because of the `Limits` given: pages with their
sizes, layers with their names, groups, and curves with uniform fills and outlines. What the file
holds differently from the drawing is reported, as below. Rectangles and ellipses are
written as curves, and a clipping container as a group of its fill, the objects it clips
(unclipped) and its outline. A rounded rectangle scaled differently along its two sides gets round
corners, not stretched ones. Hidden layers, groups and shapes, guide and grid layers, guidelines,
master layers and text are left out; opacity, blend modes, fill rules and locked states are not
written, desktop layers are written as drawing layers, and a spot color with no name opens as a
process color; every use of a named spot color takes the look of its use at the strongest tint
among the uses whose look is known. Each color entry holds the color twice: as the property list
`read_cmx` reads, and as the model and value fields that other readers, such as libcdr, read. In
those fields a spot color is written as its look at its tint, and the registration color as 100
percent cyan, magenta, yellow and black.

`write_cmx` returns an error, and writes nothing, for a coordinate, page side or outline width
past the 32-bit range, a negative or NaN outline width, a page side that rounds to 0, more than
65,535 pages, layers on a page or different colors, pens, line types, dash patterns or outlines, a
dash pattern of more than 32,765 lengths, groups nested deeper than the limits allow, a depth limit
of 0 (at which `read_cmx` leaves out the index list), more than 65,535 groups directly inside one
group, more chunks,
objects, coordinates or dashes than a read within the limits takes, a file longer than their input
size, and a chunk past its 32-bit size. Otherwise the returned `Written` reports paths split or cut into several curves, dashes
rounded to whole outline widths, nonzero fills that may fill differently, names that open
shortened, spot colors at a tint too low to keep their look, with no name or with no known look
(written black), uses of one ink with different looks, and what was left out or written opaque,
unclipped or unlocked. A `.cmx` file has no setting for the fills of open curves, so a filled open
curve of a drawing that does not show them is written with its fill and reported.

The file holds an index, so that a reader that finds the tables and pages through it, rather than
by their chunk ids, opens it: the header gives where the master index starts, the index list
(`LIST indx`) gives where each table, page, page reference list and layer starts, and the page,
layer and group records give their instruction counts. A page's record also gives where its
end-page instruction starts, and a group's record gives where the instruction after its end-group
instruction starts and the edges of its curves. The record of a page with a size holds the edges of its curves, or
of the page when it has none. The header repeats the first page's edges and instruction count.
`PROVENANCE.md`'s "Written fields" table lists every field the `.cmx` writer sets.

## Writing

`write` writes a drawing as a `.cdr` file of version 15: a ZIP package whose first member,
`mimetype`, names the format and whose member `content/riffData.cdr` holds the RIFF file. Each
record is laid out as the reader reads it, by the `PROVENANCE.md` rows it cites. The reader reads
the written file back as the drawing it was written from, to the precision the file stores
(1/254000 inch for coordinates, 1/255 for color components), with the changes listed below the
table.

| In the drawing | Written as |
|---|---|
| Pages and their sizes; the drawing's page size | pages with a page size argument; `mcfg` |
| The setting that shows the fills of open curves | `pref`, with that setting alone |
| The master page's layers and the drawing's guidelines | the master page, with a guides, a desktop and a grid layer |
| Layers: name, kind, hidden and locked | layers with their flags and their kind as the object type |
| Guidelines of a layer | guideline objects in that layer |
| Groups, and clipping containers with the objects they clip | `LIST grp ` lists; containers naming groups of the document's `LIST clpt` |
| Paths, rectangles with each corner's radius, ellipses | curves, rectangles of the version 15 layout, ellipses |
| Uniform fills and outlines (width, color, caps, joins, dashes, behind the fill, scaled with the shape) | fill and outline records, one for each different fill or outline |
| RGB, CMYK, gray, registration and spot colors | color models 5, 3, 9 and 20; a spot color as its look with its tint and its name |
| The nonzero fill rule, opacity and blend modes | the winding argument and the uniform transparency argument |

Opacity is written as the reader reads argument 8000 (R47), and the fill rule as the reader reads
argument 14001 (R52). The uniform transparency of every public sample R47 cites is 50%, and the
specifications R52 cites do not say which fill rule each winding value means, so the direction of
the opacity value and the value written for nonzero rest on the reader's own reading. Each layer
gets an id (argument 40050), and every other page names the master page's guides, desktop and grid
layers by those ids (R70); the master page's drawing layers are not named from the other pages.

The drawing's version and warnings are not written. A group that holds no shape or container is
left out, a clipping container whose objects hold none is written as a plain shape, a subpath
without segments is left out, as the reader leaves it out, and a drawing without pages gets one
empty page. A closed subpath whose last segment ends away from its start gets a closing line to
its start, as the file closes subpaths with an explicit point. A drawing without a page size of
its own is written without `mcfg`, and one without the setting for open curves without `pref`. Guidelines on the master page's layers read back as the
drawing's guidelines. An empty layer of a page other than a drawing layer, and an empty layer of
the master page, are written and read back left out, as the reader leaves out such layers in any
file. A guideline on a hidden layer reads back hidden, and a guideline angle past the field's
range is written as the same angle within one turn. Hidden groups and objects carry the same hide
bit as hidden layers (R19); the specification's notes date that bit on groups and objects to a
later program release than version 15 files, so a program of that version may show them. A spot
color without a look is written with a black look. Dash lengths are written to whole outline
widths and spot color tints to whole percent, as the file stores them.

Writing refuses a drawing that the reader would not read whole within the same `Limits`
(objects, coordinates, dashes, arguments, chunks, clipped chunks, nesting depth, clip nesting,
members and sizes), and groups nested deeper than the nesting depth, groups that hold nothing
included. It also refuses what the file cannot hold or the reader would read back otherwise
changed: a coordinate past 32 bits of 1/254000 inch, a number that is not finite, a page width or
height that rounds to less than one coordinate unit, a negative outline width or a positive one
that rounds to 0, a corner radius below 0 or more than a billionth past half the rectangle's
shorter side (a radius within that is written as half), a color value, tint or opacity outside 0
to 1, more than 10 dash lengths, a negative one or one that rounds past 65,535, a pattern whose
lengths all round to 0, a name longer than 256 UTF-16 units or holding a NUL, a spot color without
a name, at a tint that rounds to 0 percent or at a tint too low for its look to read back within
one step of 1/255, objects on the master page's grid layer, a guideline at the edge of the
coordinate range with no room for a second point on it whose rounded coordinates lie within 1
degree of its angle, and text.

## Provenance

`PROVENANCE.md` lists every record layout the reader relies on, and the rows only the writers
need, with their public sources and status.
Code cites the rows by id (`R1` ...), and `tests/it/provenance.rs` fails when a cited id has no row.
The test inputs are synthetic drawings built by `src/synth.rs` and `src/synth_cmx.rs` (the
`synth` feature); no third-party file is committed.

## Files that stay on disk

`read_from`, `read_with_blends_from`, `read_with_effects_from` and `read_cmx_from` take a `ReadAt`,
which gives the length of a file and the bytes at an offset. They return the drawing that `read`,
`read_with_blends`, `read_with_effects` and `read_cmx` return for the same bytes in memory. The first
error of the `ReadAt` ends the read and is returned as `ReadError::Source`.

The reader calls `ReadAt::check_memory` before it allocates a range of the file, what a compressed
list or package member inflates to, or a decoded picture. An error from it ends the read the same way.
By default it lets every allocation go ahead. The tables of chunks and objects, which `Limits` bounds,
and the decoders' working buffers of a fixed size are not announced.

| File | Bytes read |
|---|---|
| RIFF files | chunk headers and record IDs used for lookups, and the chunks that the drawing needs, in blocks of 16 KiB or, for a longer chunk, its own range |
| ZIP packages | the last 64 KiB, the directory, the header of each member, and the whole of each member that the drawing needs |
| `.cmx` files | chunk headers, the selected header and tables, and whole pages including their images, in the same blocks and ranges as RIFF files |
| Version 1 and 2 (`WL`) files | the whole file |

The blocks and ranges of RIFF and `.cmx` files and the bytes of stored package members stay in
memory until the read ends. The raw package directory and headers are temporary. For compressed
lists and deflated package members, the inflated bytes stay. A damaged RIFF or `.cmx` file with
overlapping chunks may be read whole, with up to three times its size held. `is_cdr_from` recognizes
a drawing, zipped ones included, from the same source. `is_cdr_within` and `is_cdr_from_within` take
`Limits`, so that a package with more members than the default is recognized too. `is_cmx` needs the
first 12 bytes only.

## Limits

`Limits` bounds the input size, the bytes inflated from compressed lists and package members, the
size of one package member, the number of members, the nesting depth, the chunk count, the
objects, the coordinates, the outline dashes, the bytes that one bitmap decodes to, the bytes
that all bitmap objects' bitmaps of one read decode to, masks included, the bytes that the pictures
of its tile fills decode to, and the paragraphs, characters and character styles of text of one
read. Pictures decoded for tile fills are counted apart from the bitmap objects' bitmaps, but may take
no more bytes than `bitmap_bytes` allows those. The chunks, objects and coordinates of a vector
pattern's drawing count toward the limits of the read, once however many shapes it fills. A bitmap's sizes are checked against its record's
bytes and these limits before its pixels are decoded. Past a limit the reader stops with an error or
leaves the rest out with a warning; it does not recurse and does not panic. Each record
of a version 1 or 2 file counts toward the chunk count, and the transform entries of a version 3
object are held to the arguments one record may have. A package's
data stream is read once however many lines of `content/dataFileList.dat` name it. A redirected
list whose bytes overlap those of an earlier redirected list is left out with the damage warning.
Each other redirected record is compared with earlier records that took their bytes from the same
package member without sharing them. If it shares any byte with those records, its full length
counts toward `Limits::shared_bytes`.
Records past the limit are left out with a warning. Bytes inflated from package members needed only
for blends, live drop shadows and live extrusions count separately toward `Limits::blend_bytes`. Stored members
count nothing toward this limit. A lower `Limits::inflated` applies to those inflated bytes too.
`Limits::input` holds for the file, and the RIFF stream inside a package is held to the member limit.
