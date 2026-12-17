# craft-objects

The clipboard payload for copying objects from one Craft app and pasting them into another: vector paths, groups, images, editable text, and the colours, swatches, profiles, fonts and text styles they use. An app that pastes a payload keeps every feature it shares with the app that copied it, and reports what it had to drop.

The payload rides beside the other clipboard flavours (SVG, PDF, PNG). An app that reads it prefers it to those; an app that does not know it reads them instead.

## Names

| Where | Name |
| --- | --- |
| MIME type | `application/x-craft-objects-v1` (`craft_objects::MIME`) |
| Windows clipboard format | `Craft Objects v1` |
| macOS pasteboard type | `com.storytold.craft-objects.v1` |

The Windows and macOS names belong to craft-platform's clipboard formats.

## The bundle

A ZIP archive written through `craft-document-bundle`:

- `mimetype`: the MIME type, stored first
- `meta.json`: the bundle's metadata (format name, major version, generator)
- `objects.json`: the payload
- `assets/<id>.<ext>`: embedded files (images, ICC profiles) as given, each distinct file once

`objects.json` holds the header (`version`, `requires`, `generator`, `source`, `page`, `bounds`), the tables (`profiles`, `swatches`, `fonts`, `char_styles`, `para_styles`, `stories`, `assets`), `roots` (the top-level node ids, bottom first) and `nodes`, a flat list of every node. Groups and fallbacks list their members by id, so the JSON nests no deeper however deeply the groups do.

Geometry is in points, `f64`, y down. Each node has an optional affine transform, written as kurbo's six numbers `[a, b, c, d, e, f]`, and its geometry is in its own space. Paths use the crate's own subpath form (`model::SubPath`: anchors with `p`, `in`, `out` as `[x, y]` and `kind`), which writes the JSON craft-geom's `PathData` writes; `From` conversions and `SubPath::from_geom` and `SubPath::to_geom` convert to and from craft-geom's types. Other points are `[x, y]` too. kurbo's `Affine`, `Rect` and `Size` forms are pinned by the golden fixture.

The meanings the format fixes for every 1.x version (opacity, clipping, gradient space, colour defaults, profiles, image pixels, stroke alignment, arrowhead size, auto leading, bounds) are stated on the types and fields they concern in `model`.

## Text

A story holds the text and its formatting; text nodes are its frames.

- `text` is UTF-8. Paragraphs are separated by `\n`, and the last paragraph has none.
- `paragraphs` has one `{style?, attrs}` per paragraph: one more than the number of `\n`.
- `runs` are `{len, style?, attrs}`, with `len` in UTF-8 bytes. They cover the whole text, separators included, and each ends on a character boundary.
- `frames` lists the text nodes that show the story, in thread order; text flows from one into the next. Each names the story, and each text node is in its story's `frames` once.

A text node's `frame` is `point {origin}`, `area {path}` or `on_path {path, start, end}` (start and end as fractions of the path's length). Area frames also have `columns`, `gutter`, `insets`, `vertical_align` and `first_baseline`. The node's transform places the frame.

Every run and paragraph carries its attributes in full (`CharAttrs`, `ParaAttrs`); `style` names a character or paragraph style, `{name, attrs}`, as a hint for linking it on paste. Sizes, leading, shifts, indents, spacing and tab positions are in points; tracking is in 1/1000 em; scales are 1 for 100 %. `font` indexes the fonts table, fill and stroke are paints, `features` and `variations` map four-character OpenType tags to values, and `language` is a BCP 47 tag. A text node normally carries its outlines as a `{nodes}` fallback for apps without editable text.

## Limits

`craft_objects::bundle::decode` refuses a payload over its limits (`Limits::DEFAULT`: 1,000,000 nodes, nesting depth 64, 10,000,000 anchors, 10,000 assets, 64 MiB of text, 1,000,000 text runs and paragraphs, and bundle limits sized to a clipboard payload: 128 MiB of JSON, 1 GiB expanded for one compressed asset, and the archive's own size plus 1 GiB read from all its members together), with an error that names the limit. A stored (uncompressed) asset is bounded by the archive's size instead of the per-asset limit. At about 60 bytes per anchor the JSON limit holds some 2,000,000 anchors, so for the largest payloads it is reached before the anchor limit. `encode` refuses infinite and NaN numbers, which JSON cannot hold.

## Requirements and fallbacks

- **Fallback.** Any node may carry a fallback: `{nodes}`, nodes of version 1.0 kinds and fields only (no text, no `requires`, no fallback of their own), or `{asset, transform}`, a rendered PNG. Both sit in the node's own space and replace only its kind: the node's transform, opacity, blend, visibility and name apply to the fallback as to a group. A writer adds one wherever it knows the core loses something. A fallback of a form a reader doesn't know counts as none.
- **Node requirements.** `requires: [name]` on a node covers the node and its subtree. A reader that doesn't know a name draws the node's fallback, so `encode` refuses a node with requirements and no fallback.
- **Payload requirements.** `requires` in the header covers rules outside nodes (tables, profiles, stories). A reader that doesn't know a name refuses the payload, and the paste falls through to the next flavour.
- **Unknown values are implicit requirements.** A node with a value from a later minor version (a kind, paint, blend mode, gradient shape, clip mode, colour space, fill rule, text frame, cap, join, stroke alignment, arrowhead shape, leading or another text value of its story) or an image asset other than PNG and JPEG is drawn as its fallback. Without one, the value's documented default applies; a node of an unknown kind, requirement or image format is left out, and leaves its story's frames (a story left with no frames is dropped). A story's unknown values apply to the whole story: when any of its frames has a usable fallback, each frame with one becomes its fallback and each frame without one is left out, so its text never starts over in a later frame.
- **Decoding applies the rule**, so apps never see an unknown value or name. `bundle::decode` returns `Decoded { payload, report }`: a node replaced by its fallback keeps its id, name, transform, opacity, blend, visibility and lock, and becomes a group of the fallback nodes or an image of the rendered PNG. `report` lists each replaced or defaulted feature; the app adds what its own conversion drops.
- **Names** are snake_case, in the same list as the report's features (`model::Feature`), and only for features that change what is drawn, never for hints. `KNOWN_REQUIREMENTS` lists the names this crate understands. Version 1.0 defines none: every 1.0 feature is understood without being listed.

## Versioning

- The major version is in the format's names. A reader asks only for a major version it knows, and a writer can offer two side by side.
- A minor version only adds. Readers skip fields they don't know, and apply the fallback rule above to kinds and values they don't know.
- A payload of a later minor version of the same major decodes. Another major version is refused.
- In Rust, a later minor version adds enum variants and struct fields. The enums are `#[non_exhaustive]`, so a `match` needs a wildcard arm. Apps build the structs with their constructors (`Payload::new`, `Node::new`, `Stroke::new`, `Text::new`, `CharAttrs::new` and the others) and then set the fields they need, or, for the structs that implement `Default`, with `..Default::default()`, so an added field doesn't break them.
- `fixtures/v1.0-sample.craftobjects` is the version 1.0 sample as version 1.0 wrote it. A test decodes it to `fixtures::vector_decoded()` (the sample with its one node that lists an unknown requirement drawn as its fallback); that test keeps version 1.0 readable, and the file is never rewritten. `CRAFT_BLESS=1` writes the sample as the current version encodes it to `fixtures/v<major>.<minor>-sample.craftobjects`, so a later minor version adds its own file beside the 1.0 one, with a test that decodes it.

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

An app decodes the payload, converts it into its own objects, and adds the features it could not keep to the `Report` decoding returned, then shows the list as a short notice. A report keeps at most 64 names of features it doesn't know (`Feature::Other`, `Report::MAX_OTHER`).
