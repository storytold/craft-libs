# craft-objects

The clipboard payload for copying objects from one Craft app and pasting them into another: vector paths, groups, images, editable text, tables, and the colours, swatches, profiles, fonts and text styles they use. An app that pastes a payload keeps every feature it shares with the app that copied it, and reports what it had to drop.

The payload rides beside the other clipboard flavours (SVG, PDF, PNG). An app that reads it prefers it to those; an app that does not know it reads them instead.

## Names

| Where | Name |
| --- | --- |
| MIME type | `application/x-craft-objects-v1` (`craft_objects::MIME`) |
| Windows clipboard format | `Craft Objects v1` |
| macOS pasteboard type | `com.storytold.craft-objects.v1` |

The Windows and macOS names belong to craft-platform's clipboard formats.

For an app copying one raster image, `single_image::payload` builds the same bundle model as the
general writer, with the encoded PNG, pixel dimensions, and a transform into source-page points.
After decoding, `single_image::exact_png` exposes those fields for an unmodified embedded PNG.
Receivers check the actual decoded dimensions and whether they can represent the transform. If the
payload requires a richer conversion, the app can continue with its other clipboard flavours.

## The bundle

A ZIP archive written through `craft-document-bundle`:

- `mimetype`: the MIME type, stored first
- `meta.json`: the bundle's metadata (format name, major version, generator)
- `objects.json`: the payload
- `assets/<id>.<ext>`: embedded files (images, ICC profiles) as given, each distinct file once

`objects.json` holds the header (`version`, `requires`, `generator`, `source`, `page`, `bounds`), the resource lists (`profiles`, `swatches`, `fonts`, `char_styles`, `para_styles`, `stories`, `assets`), `roots` (the top-level node ids, bottom first) and `nodes`, a flat list of every node. Groups and fallbacks list their members by id, and paragraphs name the tables they hold, so the JSON nests no deeper however deeply the groups do.

Geometry is in points, `f64`, y down. Each node has an optional affine transform, written as kurbo's six numbers `[a, b, c, d, e, f]`, and its geometry is in its own space. Paths use the crate's own subpath form (`model::SubPath`: anchors with `p`, `in`, `out` as `[x, y]` and `kind`), which has the shape of craft-geom's `PathData` with the format's own names; `From` conversions and `SubPath::from_geom` and `SubPath::to_geom` convert to and from craft-geom's types. Other points are `[x, y]` too. kurbo's `Affine`, `Rect` and `Size` forms are pinned by the golden fixture.

Every name the format writes is snake_case: keys, node kinds, enum values (`smooth`, `even_odd`, `at_least`) and report features.

A field at its default is left out of the JSON, and a missing field reads as its default. Each default is stated on its field in `model`, and like every other meaning it is fixed for every 1.x version: a 1.0 reader reads what a later writer leaves out the same way.

The meanings the format fixes for every 1.x version (opacity, clipping, gradient space, colour defaults, profiles, image pixels, stroke alignment, arrowhead size, auto leading, table cell text fit, bounds) are stated on the types and fields they concern in `model`.

## Text

A story holds the text and its formatting; text nodes are its frames.

- `text` is UTF-8. Paragraphs are separated by `\n`, and the last paragraph has none.
- `paragraphs` has one `{style?, attrs, table?}` per paragraph: one more than the number of `\n`. A paragraph with `table` holds a table in the text flow (see Tables).
- `runs` are `{len, style?, attrs}`, with `len` in UTF-8 bytes. They cover the whole text, separators included, and each ends on a character boundary.
- `frames` lists the text nodes that show the story, in thread order; text flows from one into the next. Each names the story, and each text node is in its story's `frames` once. A story that a table cell holds has no frames.

A text node's `frame` is `point {origin}`, `area {path}` or `on_path {path, start, end}` (start and end as fractions of the path's length). Area frames also have `columns`, `gutter`, `insets`, `vertical_align` and `first_baseline`. The node's transform places the frame.

Every run and paragraph carries its attributes in full (`CharAttrs`, `ParaAttrs`): the writer resolves them, so a reader needs no style to get the look. Attributes at their default are left out; a run always has `font` and `size`. `style` names a character style, `{name, attrs}`, or a paragraph style, `{name, attrs, char?}`, as a hint for linking it on paste. A paragraph style's `char` is the character formatting it gives, as paragraph styles in page layout apps do. A run's attributes that differ from its character style's, or with none from its paragraph style's `char`, are the run's overrides, so the destination can link the styles and keep only the overrides as local formatting. Sizes, leading, shifts, indents, spacing and tab positions are in points; tracking is in 1/1000 em; scales are 1 for 100 %. `font` indexes the fonts table, fill and stroke are paints, `features` and `variations` map four-character OpenType tags to values, and `language` is a BCP 47 tag. A text node normally carries its outlines as a `{nodes}` fallback for apps without editable text; they draw the inline tables in the frame too.

## Tables

A `table` node is a grid in its own space: origin at the top-left, y down, points, placed by the node's transform. It is the sum of its column widths wide and the sum of its row heights high.

- `columns` are the column widths, left to right as drawn.
- `rows` are `{height, height_rule?, header?}`, top to bottom. `height` is the height the source shows with its text; `height_rule` (`at_least`, the default, or `exact`) says whether the row grows when its text changes; `header` marks a header row.
- `direction` (`ltr`, the default, or `rtl`) is the order the table reads in. It does not change what is drawn: with `rtl` the rightmost column is the first, and an app that stores columns in reading order reverses the columns, their cells and the left and right borders.
- `formats` are the cell formats cells share by index: `{fills?, borders?, insets?, vertical_align?}`, every attribute resolved (table and cell styles, banding and alternating fills applied by the writer). `fills` paint the cell's rectangle, bottom first. `borders` are `{top?, right?, bottom?, left?}` strokes, each a straight line along the edge of the cell's rectangle, centred on it; a stroke's `align` and arrowheads do not apply. Two cells that share an edge carry the same stroke for it; where they differ, the cell below or to the right wins.
- `cells` holds every grid position row by row: `{format?, story?, row_span?, col_span?, covered?}`. A cell without `format` has the default format (no fill, borders or insets, top alignment). A merged cell sits at its top-left position with its spans, and each position it spans holds `{"covered": true}`: no story, no span, its format not used.
- A cell's `story` is a story with no frames that no other cell holds. Its text is set like an area frame of the cell's rectangle (every row and column it spans) with one column, the format's insets and vertical alignment, and the first baseline at the ascent, except for how its lines fit: a line fits when its baseline is inside the rectangle less the insets, and its descenders may reach into the bottom inset (but not past the cell's edge). Centre, bottom and justified alignment measure the lines the same way: down to the last line's descent less the bottom inset, or to its baseline when the descent is no deeper than the bottom inset. A row's `height` holds its cells' text by this rule.

Decoding and encoding refuse a table whose cells don't fill its grid once each: the wrong number of cells, a span past the last row or column, overlapping cells (a position inside a span not marked covered, a covered position inside no span, two spans over one position), a missing format, or a cell's story that has frames or that another cell holds. A table can't be a fallback node.

A writer may add a rendered PNG as the table's fallback. An app without tables calls `Payload::explode_tables` (or `Table::explode` for one table), which turns each table into a group of editable objects that draw it: a filled rectangle per cell with fills, one stroked path per border stroke, and an area text node per cell with text that shows the cell's story. Each text node has the format's insets except a bottom inset of 0, so an app whose area frames keep each line's whole descent inside the insets shows the lines the cell shows. A centred, bottom-aligned or justified cell's text can then sit lower than in the cell, by at most the bottom inset less the font's descent (half that when centred), when the descent is shallower than the bottom inset. A table in a group's clip shape becomes a filled rectangle of its bounds, its clip region.

Cell text rotation, diagonal borders and images in cells are not in the format; a writer that has them adds a fallback.

### Tables in the text flow

A story can hold a table in its text, as page layout apps and word processors do. A paragraph whose text is exactly U+FFFC names a `table` node with `table`, and the story's layout places the table there, in the flow, in place of the paragraph's line:

- The paragraph's `align` places the table across the space between the indents (a justified alignment as its last line), `direction` says which side is the start, and `start_indent`, `end_indent`, `space_before` and `space_after` apply as they do to text. Its other attributes, and those of the run that holds the U+FFFC, do not apply.
- The table node is in `nodes` but not in `roots`, in any group's children or in any fallback; in Rust it is in `Payload::inline_tables`. Exactly one paragraph of one story names it. It has no transform, since the layout places it. Its cells' stories are as for any table, and hold no inline tables of their own.

```json
"stories": [{"text": "Before.\n\uFFFC\nAfter.", "paragraphs": [{}, {"table": 21, "attrs": {"align": "centre", "space_before": 4}}, {}], "runs": [{"len": 18, "attrs": {"font": 0, "size": 10}}], "frames": [19]}],
"roots": [19],
"nodes": [{"id": 19, "kind": {"type": "text", "story": 0, "frame": {"type": "point", "origin": [0, 12]}}}, {"id": 21, "kind": {"type": "table", "columns": [60, 60], "rows": [{"height": 16}], "cells": [{}, {}]}}]
```

Decoding and encoding refuse an inline table that breaks these rules: a paragraph that names a missing node or one that is not a table, a table that two paragraphs name, a table that a paragraph names and that is also placed outside it, a paragraph with `table` whose text is not U+FFFC, an inline table with a transform, and a cell's story with an inline table. Encoding also refuses an inline table that no paragraph names.

An app that keeps tables only as objects calls `Payload::lift_inline_tables`. It takes each table out of its story (the paragraph that held it goes, U+FFFC and one separator) and returns it with its story and the paragraph it came after. Only the app can lay out the text, so it places each table: the recommended place is just below that paragraph, with the table's start side at the frame's start edge, or at the top of the story's first frame when it came first. The app adds the table to `nodes`; an app without tables then explodes it as any other.

## Limits

`craft_objects::bundle::decode` refuses a payload over its limits (`Limits::DEFAULT`: 1,000,000 nodes, nesting depth 64, 10,000,000 anchors, 10,000 assets, 64 MiB of text, 1,000,000 text runs and paragraphs, 1,000,000 table cells, 1 GiB of decoded lists and maps, and bundle limits sized to a clipboard payload: 128 MiB of JSON, 1 GiB expanded for one compressed asset, and the archive's own size plus 1 GiB read from all its members together), with an error that names the limit. `craft_objects::bundle::encode` takes the same `Limits` and refuses a payload that `decode` would refuse within them, so a copying app passes `Limits::DEFAULT` and leaves the craft-objects flavour out (offering its others) when encoding fails. A stored (uncompressed) asset is bounded by the archive's size instead of the per-asset limit. At about 60 bytes per anchor the JSON limit holds some 2,000,000 anchors, so for the largest payloads it is reached before the anchor limit. Table cells' stories count against the text limits like other stories, and inline tables count as nodes, with their cells as table cells, like other tables. `encode` refuses infinite and NaN numbers, which JSON cannot hold.

The decoded limit bounds every list in the payload, whatever it holds, and is checked as the JSON is read, so a payload over it is refused before the list that goes over is built. A list counts the room it has as it grows from empty: four elements at its first, then twice as many each time it fills. A map counts a B-tree node (eleven entries and the node's links) for its first entry and every fifth after it, at least what it takes. A part of the JSON read into a buffer and then converted (an object whose `type` is not its first key, a fallback) counts until it is converted. Decoding's peak memory stays within about twice the JSON's size and twice the decoded limit together. A path with one subpath, fill and stroke takes about 2.3 KB and a table cell with a story of one short paragraph about 2.4 KB, so the default holds about 450,000 of either; the JSON limit holds about as many such paths.

`Limits` is `#[non_exhaustive]`, since later versions add limits: copy `Limits::DEFAULT` and set the fields to change.

## Requirements and fallbacks

- **Fallback.** Any node may carry a fallback: `{nodes}`, nodes of version 1.0 kinds and fields only (no text, no tables, no `requires`, no fallback of their own), or `{asset, transform}`, a rendered PNG. Both sit in the node's own space and replace only its kind: the node's transform, opacity, blend, visibility and name apply to the fallback as to a group. A writer adds one wherever it knows the core loses something. A fallback of a form a reader doesn't know counts as none.
- **Node requirements.** `requires: [name]` on a node covers the node and its subtree. A reader that doesn't know a name draws the node's fallback, so `encode` refuses a node with requirements and no fallback.
- **Payload requirements.** `requires` in the header covers rules outside nodes (the resource lists, profiles, stories). A reader that doesn't know a name refuses the payload, and the paste falls through to the next flavour.
- **Unknown values are implicit requirements.** A node with a value from a later minor version (a kind, paint, blend mode, gradient shape, clip mode, colour space, fill rule, text frame, cap, join, stroke alignment, arrowhead shape, row height rule, leading or another text value of its story or of its cells' stories) or an image asset other than PNG and JPEG is drawn as its fallback. Without one, the value's documented default applies; a node of an unknown kind, requirement or image format is left out. A story's frames go together, so its text never starts over in a later frame: when any of them is replaced by its fallback or left out (for its own values, which include its story's, or with a group or a node of an unknown kind that holds it), each frame with a usable fallback becomes its fallback, each other frame is left out, and the story is dropped. A table whose node is replaced or left out takes its cells' stories with it. An inline table's unknown values and requirements count as its story's: when a frame of the story has a usable fallback, the frames become their fallbacks (which draw the table too) and the story goes, with its inline tables. When the story keeps its text, a fallback has no place in the flow, so an inline table that would be replaced by its fallback or left out goes, with its cells' stories and the paragraph that held it, and the report notes `inline_table`.
- **Decoding applies the rule**, so apps never see an unknown value or name. `bundle::decode` returns `Decoded { payload, report }`: a node replaced by its fallback keeps its id, name, transform, opacity, blend, visibility and lock, and becomes a group of the fallback nodes or an image of the rendered PNG. `report` lists each replaced or defaulted feature; the app adds what its own conversion drops.
- **Names** are snake_case, in the same list as the report's features (`model::Feature`), and only for features that change what is drawn, never for hints. `KNOWN_REQUIREMENTS` lists the names this crate understands. Version 1.0 defines none: every 1.0 feature is understood without being listed.

## Versioning

- The major version is in the format's names. A reader asks only for a major version it knows, and a writer can offer two side by side.
- A minor version only adds. Readers skip fields they don't know, and apply the fallback rule above to kinds and values they don't know.
- A payload of a later minor version of the same major decodes. Another major version is refused.
- In Rust, a later minor version adds enum variants and struct fields. The enums are `#[non_exhaustive]`, so a `match` needs a wildcard arm. Apps build the structs with their constructors (`Payload::new`, `Node::new`, `Stroke::new`, `Text::new`, `CharAttrs::new`, `ParaStyle::new`, `Table::new`, `TableRow::new`, `TableCell::new` and the others) and then set the fields they need, or, for the structs that implement `Default`, with `..Default::default()`, so an added field doesn't break them.
- `fixtures/v1.0-sample.craftobjects` is the version 1.0 sample as version 1.0 wrote it, so it also pins the names and the defaults left out. A test decodes it to `fixtures::vector_decoded()` (the sample with its one node that lists an unknown requirement drawn as its fallback); that test keeps version 1.0 readable, and the file is never rewritten. `CRAFT_BLESS=1` writes the sample as the current version encodes it to `fixtures/v<major>.<minor>-sample.craftobjects`, so a later minor version adds its own file beside the 1.0 one, with a test that decodes it.

## What is breaking

A change that needs a new major version:

- changing an existing field's meaning, unit, type or default
- removing or renaming a field or an enum variant that readers rely on
- making an optional field required
- changing the encoding (container, JSON, entry names) or how geometry composes (units, axes, transform order)

Everything else is a minor addition: a new optional field, a new variant of an enum that has a catch-all, a new table, a new `requires` name. A plain added field that a reader may ignore is not listed in `requires`.

## The two-apps rule

A feature enters the format when two apps use it. Until then it stays in the writer's own clipboard flavour, and the writer adds a fallback (simpler nodes or a rendered PNG) to the node that has it.

## Pasting

An app decodes the payload, converts it into its own objects, and adds the features it could not keep to the `Report` decoding returned, then shows the list as a short notice. An app that keeps tables only as objects lifts inline tables out of their stories first (`Payload::lift_inline_tables`), which notes `inline_table` in the report. An app without tables then explodes them (`Payload::explode_tables`), which notes `table`. A report keeps at most 64 names of features it doesn't know (`Feature::Other`, `Report::MAX_OTHER`).
