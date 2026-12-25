# Craft Font Info

`craft-font-info` reads what one font face offers for fine typography, for type panels: variable
font controls, OpenType feature toggles and their previews:

- **Variation axes** (`fvar`): tag, the font's own name ("Parametric Thick Stroke"), range,
  default, and whether the font asks to hide it.
- **Named instances**: name ("Bold Condensed"), PostScript name and coordinates. An instance keeps its coordinates even if its display name is empty.
- **What naming variable instances takes** (PostScript names for instances, Adobe Tech Note
  #5902): the Variations PostScript Name Prefix (name ID 25) and the `STAT` design axes with the
  face's value on each axis `fvar` lacks (Inter Variable's `ital`; its upright and italic are two files).
- **OpenType layout features** (`GSUB` and `GPOS`): every tag once, sorted; the font's UI name for
  stylistic sets (`ss01`–`ss20`) and character variants (`cv01`–`cv99`); and the characters each
  substitution changes (for a ligature, its first character), for a preview that shows exactly those: how many in all, and a sample of
  up to 24 taking a few of each kind in turn (`012ABCabc345…`), so even a short preview shows
  that a set changes letters as well as figures. The read is bounded, so a feature too large to
  read whole is marked `partial`: its count is then a lower bound. Separately, `features_partial`
  means more feature records existed than were read, or a layout table's feature list couldn't be
  read: an unlisted feature may still be present.

Use `read_axes` or `read_named_instances` when that is all you need. They read `fvar` and the referenced names without scanning layout features or building samples; `read_axes` skips instances too. Each call budgets only the names it needs. Use `read` for all metadata and the `names_partial` flag.

Tags read from the font are four bytes (`[u8; 4]`), including any trailing spaces.
The lookup helpers accept these bytes directly (`feature_name(f.tag)`) or a string literal (`details.axis("wght")`).

```rust
let bytes = std::fs::read("Inter.ttf")?;
let details = craft_font_info::read(&bytes, 0)?; // face 0; the face index in a .ttc
if let Some(f) = details.feature("cv11") {
    println!("{:?} changes {}", f.name, f.sample); // Some("Single-story a") changes a
}
```

## What stays in each app

Finding the face for a text style (family, weight, italic), caching, localization, and fallback labels. Identify an instance by its position in the face's instance list, not by its display name: names can be empty or repeated.
`FEATURE_NAMES` (`feature_name`) gives the OpenType registry's English names of feature tags as
source strings: each app translates them in its own catalogs, as it does the names the font gives
(`FeatureDetail::name`).

## Guarantees

Fonts are untrusted input. Data that isn't a font (or has no face at the index) is an error; any
malformed table is left out of the result, never a panic. Features, lookups per feature and
glyphs per coverage table are capped, and the `GSUB` read has a budget per face. Names are decoded
only when something refers to them, each is cut at 256 characters, and all the names a face hands
out share one budget; `names_partial` says when a name was cut or left out. Takes bytes, so callers don't share a `skrifa` version with
it. Pure Rust, no `unsafe`, builds for `wasm32-unknown-unknown`.

Tests build their font with `write-fonts` in code; no font file is committed.
