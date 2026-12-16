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

`objects.json` holds the header (`version`, `generator`, `source`, `page`, `bounds`), the tables (`profiles`, `swatches`, `fonts`, `char_styles`, `para_styles`, `stories`, `assets`), `roots` (the top-level node ids, bottom first) and `nodes`, a flat list of every node. Groups and fallbacks list their members by id, so the JSON nests no deeper however deeply the groups do.

Geometry is in points, `f64`, y down. Each node has an optional affine transform, written as kurbo's six numbers `[a, b, c, d, e, f]`, and its geometry is in its own space. Paths use craft-geom's subpath form (anchors with `p`, `in`, `out` as `[x, y]`). Other points are `[x, y]` too.

## Text

A story holds the text and its formatting; text nodes are its frames.

- `text` is UTF-8. Paragraphs are separated by `\n`, and the last paragraph has none.
- `paragraphs` has one `{style?, attrs}` per paragraph: one more than the number of `\n`.
- `runs` are `{len, style?, attrs}`, with `len` in UTF-8 bytes. They cover the whole text, separators included, and each ends on a character boundary.
- `frames` lists the text nodes that show the story, in thread order; text flows from one into the next. Each names the story, and each text node is in its story's `frames` once.

A text node's `frame` is `point {origin}`, `area {path}` or `on_path {path, start, end}` (start and end as fractions of the path's length). Area frames also have `columns`, `gutter`, `insets`, `vertical_align` and `first_baseline`. The node's transform places the frame.

Every run and paragraph carries its attributes in full (`CharAttrs`, `ParaAttrs`); `style` names a character or paragraph style, `{name, attrs}`, as a hint for linking it on paste. Sizes, leading, shifts, indents, spacing and tab positions are in points; tracking is in 1/1000 em; scales are 1 for 100 %. `font` indexes the fonts table, fill and stroke are paints, `features` and `variations` map four-character OpenType tags to values, and `language` is a BCP 47 tag. A text node normally carries its outlines as a `{nodes}` fallback for apps without editable text.

## Limits

`craft_objects::bundle::decode` refuses a payload over its limits (`Limits::DEFAULT`: 1,000,000 nodes, nesting depth 64, 10,000,000 anchors, 10,000 assets, 64 MiB of text, 1,000,000 text runs and paragraphs, and craft-document-bundle's default limits, 256 MiB of JSON among them), with an error that names the limit. For the largest payloads the JSON limit is reached before the anchor limit. `encode` refuses infinite and NaN numbers, which JSON cannot hold.

## Versioning

- The major version is in the format's names. A reader asks only for a major version it knows, and a writer can offer two side by side.
- A minor version only adds. Readers skip fields they don't know. A node of a kind they don't know keeps its common fields and its fallback, and an enum value they don't know becomes that enum's `Unknown`.
- A payload of a later minor version of the same major decodes. Another major version is refused.
- `fixtures/v1.0-sample.craftobjects` is the version 1.0 sample as version 1.0 wrote it. A test decodes it to `fixtures::vector()`; that test keeps version 1.0 readable. `CRAFT_BLESS=1` rewrites the file when a sample gains a feature in a later minor version.

## The two-apps rule

A feature enters the format when two apps use it. Until then it stays in the writer's own clipboard flavour, and the writer adds a fallback (simpler nodes or a rendered PNG) to the node that has it.

## Pasting

An app converts the payload into its own objects and fills a `Report` with the features it could not keep, then shows the list as a short notice.
