# craft-metadata

Photo metadata: EXIF, IPTC-IIM, XMP packets and GPX track logs, the blocks that carry them in image
files, and one `Metadata` model they all read into. From LightCraft (`lightcraft-meta`). TIFF
structure comes from `craft-tiff`.

One module per format; they share `Metadata`, `DateTime`, `Gps` and `Orientation`, which is why they
are one crate.

| Function | Purpose |
|---|---|
| `read_exif(&[u8]) -> Metadata` | A TIFF-structured Exif block: a whole TIFF/DNG/raw file, or a JPEG APP1 payload with or without `Exif\0\0`. `try_read_exif` reports header errors, `try_read_exif_with` takes `craft_tiff::ParseOptions`. |
| `from_tiff(&Tiff) -> Metadata` | The same from an already parsed stream. |
| `write_exif(&Metadata) -> Vec<u8>` | An Exif block for an exported file. |
| `tags::tag_rows`, `tags::file_tag_rows` | Every tag with its name and value as text, maker notes included. |
| `focus::read`, `focus::read_header` | Where the camera focused, from the maker note (Sony), on the upright photo. `read_header` reads only the first kilobytes of a file through a callback. |
| `recipe_from_exif`, `recipe_from_bytes`, `read_recipe_file` | The Fujifilm in-camera recipe (film simulation, grain, colour chrome, tone, white balance shift and the rest) from the maker note of an Exif block, a whole TIFF, JPEG or RAF, or a file read only as far as its metadata. |
| `parse_iptc(&[u8]) -> Metadata` | IIM record 2: title (2:5), keywords (2:25), by-line (2:80), credit (2:110), copyright (2:116), caption (2:120), date and time created (2:55, 2:60). |
| `parse_xmp(&str) -> Result<XmpData>` | `Metadata`, every property (`prefix:name`, structs flattened as `a:b/c:d`) and the structured values. `parse_xmp_with` also canonicalises the caller's own namespaces. |
| `write_xmp(&Metadata) -> String` | A complete `<?xpacket?>` packet. `write_xmp_with` sets the toolkit name and adds simple properties in the caller's namespace. |
| `XmpData::has_location_metadata`, `XmpData::properties_truncated` | Whether a packet names GPS or a place anywhere (array items and repeated structs included), and whether the flattened map is complete, for a caller that must prove a file carries no location. `parse_gps_position` reads an XMP coordinate pair. |
| `embedded_xmp(&Embedded)`, `parse_xmp_pair` | A JPEG's standard XMP with the Extended XMP it links (`xmpNote:HasExtendedXMP`) read as one packet; an `EmbeddedXmpError` (keeping the standard packet) when the link or the extension cannot be read whole. `extract` and `from_embedded` use it best-effort. Extended XMP: 16 MiB, 4096 chunks, only the linked GUID's chunks counted. |
| `merge_xmp(existing, fresh, MergeRules)` | Updates a packet another program wrote: owned properties are replaced, everything else stays byte for byte. |
| `parse_gpx(&str) -> Result<Tracklog>` | GPX track points with their track and segment; `Tracklog::locate` gives the position at a capture time, `Tracklog::only_track` one track. |
| `embedded(&[u8]) -> Embedded` | Sniffs JPEG, PNG, WebP, TIFF-based files, Fujifilm RAF, Canon CR3 and JPEG XL containers and returns the Exif, XMP (and extended XMP), ICC and IPTC blocks. `jpeg_segments`, `png_chunks`, `webp_chunks` are the walkers. |
| `embedded_ref(&[u8]) -> EmbeddedRef<'_>` | Locates the same blocks and borrows the Exif bytes of a TIFF-based file directly from the input. |
| `cr3::parse_cr3` | The Canon CR3 container: `CMT1`…`CMT4`, the XMP `uuid` box, the thumbnail, the tracks. |
| `jxl::metadata` | The `Exif` and `xml ` boxes of a JPEG XL container, plain or Brotli-wrapped in `brob`. |
| `edit::upright_exif`, `edit::upright_xmp`, `edit::exif_with_resolution`, `edit::xmp_with_resolution`, `edit::export_exif`, `edit::export_xmp` | Byte-preserving edits for export: Orientation set to 1, the resolution set (in place, malformed entries removed, or appended when missing), the source thumbnail dropped. Every other byte stays. `edit::exif_orientation`, `edit::exif_resolution`, `edit::xmp_resolution`, `edit::photoshop_resolution` and `edit::exif_color_space` read the same values with the editors' strict rules. |
| `mpf::images`, `mpf::write` | The Multi-Picture Format index (CIPA DC-007) of a JPEG: the images stored after the primary one (a gain map, a preview), and writing an index plus appending the images. `mpf::markers` lists the marker segments before the first scan. |
| `extract(&[u8]) -> Metadata` | All of it for a whole file. Precedence: EXIF, then IPTC fills gaps, then XMP overrides the user fields (rating, label, title, caption, artist, the rights fields, keywords, GPS) and fills the rest. `from_embedded` does the same for blocks already located. |

HEIF, PSD and MRW files are read by `craft-heif`, `craft-psd` and `craft-raw`. Put the blocks they
return into an `Embedded` and call `from_embedded`.

## Validation

Only well-formed values become typed metadata; the raw property stays in `XmpData::properties`. XMP orientation must be an integral code 1 to 8; ISO and pixel dimensions exact whole numbers in range (compared as decimal digits); GPS minutes and seconds under 60, the sign from the axis letter. IPTC Time Created counts only as a whole `HHMMSS` or `HHMMSS±HHMM`. A carriage return in written text is `&#13;`.

## Capture time

EXIF candidates are tried in order: DateTimeOriginal, DateTimeDigitized, then IFD0 DateTime. A clock
with more than three colon-separated components is rejected as a whole, so the next candidate or the
XMP supplies the time. ISO 8601 times in XMP need a complete clock. Calendar checks go through
`jiff`. Invalid GPX point times count as untimed.

## XMP namespaces

Written: `dc`, `xmp`, `xmpRights`, `photoshop`, `exif`, `exifEX`, `tiff`, `aux`, `lr`,
`Iptc4xmpCore`, and the one namespace the caller passes. Read as well: `crs`, `mwg-rs` regions
(`stArea`, `stDim`). Reading canonicalises prefixes by namespace URI and handles attribute and element
forms, `rdf:Seq`/`Bag`/`Alt` (x-default first), `rdf:parseType="Resource"` and nested-description
structs, predefined and numeric entities.

A foreign namespace that uses a recognised prefix cannot supply recognised properties. Its keys are
`Q{hex-encoded namespace URI}local`. Merging keeps the original foreign XML.

### Editing a language alternative

The [public XMP data model](https://developer.adobe.com/xmp/docs/xmp-namespaces/xmp-data-types/#language-alternative)
identifies each alternative with a unique `xml:lang` and gives `x-default` an
explicit meaning. Updating that default need not overwrite any translation.

`xmp_default_text` and `edit_xmp_default_text` address an existing `rdf:Alt` by an
`XmpAltStep` path: a namespace URI/local-name `Field`, optionally followed by
zero-based Bag/Seq `Item` and structure `Field` steps. This also addresses, for
example, the title of one item in IPTC Extension's Artwork or Object structure.
Prefix aliases and foreign properties with the same local name stay distinct.

Reading returns only the explicit `x-default`, never a translation as a fallback.
Writing `Some(text)` changes that default or inserts it first if absent. `None`
removes only the default; `Some("")` keeps an empty default. Other languages are
not synchronized. An unchanged value returns the original packet, and an edit
keeps every byte outside its text/item span, including translations, qualifiers,
comments, namespace declarations and packet padding. A qualified default with one
simple `rdf:value` is supported, including attribute-form values and one nested
`rdf:Description`. Attribute-form edits preserve the original quotes and replace
only the value span. Other attribute-form structures are refused. Existing default
ordering is preserved. The editor requires one document element and valid comments;
packet processing instructions and XML whitespace outside that element survive.

Duplicate properties or languages, missing paths, unsupported compound defaults
and invalid XML are errors, leaving the caller's packet untouched. Creating a
missing property/container remains the typed writer/merge caller's responsibility.
These edits allow packets up to 8 MiB, replacement text up to 1 MiB, paths up to 32
steps, 64 XML levels, 200,000 elements and 512 namespace declarations in scope.
Namespace expansion has a separate 8 MiB budget. No existing reader or merge API
changes its behavior or limits.

These edit APIs receive an already-decoded Unicode `&str`, not arbitrary encoded
file bytes. Changed packets support absent/UTF-8 declarations, plus ASCII-only
source packets declaring US-ASCII or ISO-8859-1. New non-ASCII text in those two
forms uses numeric character references, retaining the declaration and all other
bytes. Other declared encodings (including UTF-16/UTF-32), or literal non-ASCII
bytes under a supported non-UTF-8 declaration, require caller normalization to
UTF-8 before editing. A byte-identical semantic no-op retains the original packet.
Packet-level BOM handling is separate from literal U+FEFF in a text value.

## Editing existing structure arrays

`edit_xmp_struct_array` applies a typed batch to an existing Bag or Seq selected
by an `XmpAltStep` path. `XmpStructEdit` sets one field, inserts a row before an
original index, or removes an original row. Every index belongs to the input
packet: inserting or removing a row does not retarget later operations. Multiple
inserts at one position retain their order. Repeated field edits, repeated removals,
edits of a removed row, out-of-range indices and ambiguous target shapes fail
without returning a partially edited packet.

Field names are namespace URI/local-name pairs built with `XmpName::new`.
`XmpFieldData` supports text, a sequence of text, an explicit language default,
or removal of the whole field. `DefaultText(None)` removes only x-default;
`Remove` deliberately removes the complete field. Clearing an absent field is a
no-op. Existing language translations, supported qualifiers, unknown fields and
untouched rows retain their bytes. Changed sequence members preserve their own
supported qualifiers; removed members are removed in full. New fields and rows
use validated typed data with local namespace bindings, never caller-supplied
XML. Creating a missing top-level property still uses the ordinary typed writer
and merge APIs.

`XmpRead::new` validates and retains one immutable packet's spans. Its
`default_text` method resolves several independent language-default paths without
repeating the XML scan. The view borrows its packet, so it cannot become a view of
a different edited packet. The existing single-read convenience function remains
available.

Structure batches allow at most 1,024 operations, 128 fields in an inserted row,
and a 4 MiB aggregate input budget that also charges field/item overhead. All
existing packet, namespace and nesting bounds apply; the output cannot exceed
8 MiB after the complete edit plan is counted. Encoding classification is shared
once per invocation and remains lazy for byte-identical no-ops. Selected array
paths use the same role-specific guards as direct array edits; an ordinary nested
`rdf:Description` may retain its node identifier, and unrelated RDF stays opaque.
None of these APIs implements a general RDF graph editor or resolves
external resources and blank-node references.

## Limits

XMP: 64 levels, 200 000 nodes, 512 namespace declarations in scope, 1 MiB of flattened keys and 8 MiB of opaque names per packet
(`XmpError::TooComplex`). GPX: 64 levels, 5 000 000 points. MPF: 16 index entries. CR3 and JPEG XL: 4096 boxes; a `brob` box inflates to at most 32 MiB. JPEG ICC is returned only when its APP2 chunks form a
complete, consistent, uniquely numbered sequence. TIFF limits are `craft-tiff`'s. No input panics:
proptests feed random bytes to every container walker and random text to the XMP parser, and a sample
JPEG is cut at every byte.

## Sources

CIPA DC-008 (Exif 2.32), TIFF 6.0, Adobe DNG 1.7 (tag numbers), ISO 16684-1 and the Adobe XMP
Specification Parts 1 to 3, IPTC-IIM 4.2 and the IPTC Photo Metadata Standard, the MWG Region
Guidelines, ITU-T T.81 (JPEG markers), ICC.1 (APP2 embedding), the PNG Specification 3rd ed. (`eXIf`,
`iTXt`), the WebP RIFF container specification, ISO/IEC 14496-12 (box structure), GPX 1.1. XML parsing:
`quick-xml` (MIT). No third-party metadata code was consulted.
