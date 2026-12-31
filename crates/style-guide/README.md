# Craft Style Guide

A guide gives document and presentation editors a shared set of named styles. It pairs a
`style-guide.json` manifest with a sibling `.thmx` theme package. Load it offline to get role
mappings, font references, point sizes, and colors that retain their theme links.

## Run the example

```sh
cargo run --locked -p craft-style-guide --example load_guide
```

The example writes the original Orchard Studio sample into a temporary folder and reads both
files through that folder. Pass an existing guide folder after `--` to load your own pair.

## Version 1

The [example manifest](fixtures/style-guide.json) shows the format. Use `schemaVersion: 1`, a
display `name`, a sibling `theme` filename, and a `styles` object. Conventionally named roles
include `title`, `subtitle`, `heading1` through `heading3`, `body`, `caption` and `quote`. You can
also define custom roles. Applications decide how to map those roles to elements in a document.

- Write each style role, its `font`, `color`, `page` and `slide` settings, and each font source
  as JSON objects with named fields. Each role must be unique.
- Use JSON strings for `font.themeRole` and `color.slot`, such as `"major"` and `"accent1"`.
  Omit optional settings you do not use. Known fields reject explicit `null` values.
- Page and slide sizes are independent, positive point
  values that must remain finite and positive at single precision.
- A font role is `major` or `minor`. The default weight is 400. For page styles, weights other
  than 400 and 700 require an exact `faceName`. Optional `fontSources` entries for `major` and
  `minor` carry `publisherUrl`, `installNotes`, and `fallback` as informational strings.
- Colors name one of the twelve physical theme slots. Optional `lumMod` and `lumOff` values
  are integers from 0 through 100000, applied in that order.
- Readers ignore optional fields they do not recognize. A new incompatible format needs a new
  schema version. An unknown schema version fails before any companion file is opened.

The library accepts the manifest as a stream and opens the companion through a callback.
Use a directory capability or the caller's equivalent authorization when opening that sibling.
The manifest is limited to 1 MiB and the theme file to 16 MiB. The OPC reader indexes up to
50,000 entries to accommodate themes with multiple layout variants. The loader reads only the
linked parts, with limits of 8 MiB per part and 12 MiB in total after decompression.
Theme and theme manager XML must declare any namespace prefixes they use, except for
the built-in `xml` prefix. An undeclared prefix causes a theme error.
The color scheme must define each of the twelve DrawingML slots exactly once.
Extension elements and qualified attributes cannot supply a font setting.
The loader returns the theme's color and font schemes. Applying the guide to a document or presentation
is the consuming application's responsibility.

The Orchard Studio name, manifest, and theme palette are original fixtures created for
[craft-libs #8211](https://github.com/storytold/craft-libs/issues/8211). The theme names fonts as
metadata and contains no fonts or external assets. The theme part and color references follow
ECMA-376 Part 1, chapter 20, and the package follows Part 2.
