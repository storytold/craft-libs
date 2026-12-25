# craft-avid-media-composer

Reads Media Composer files. The [`bin`](src/bin.rs) module indexes a bin (`.avb`) and decodes its supported objects. [`import`](src/import.rs) maps a bin's master clips and subclips onto craft-timeline's shared `interchange::Project`, the model the other interchange readers fill, so every app imports a bin the same way. Finding and binding media, and what a project does with what it imports, stay the application's.

The reader moved unchanged from FilmCraft's Avid bin import (storytold/filmcraft#1056), and the import is ported from it. Project (`.avp`) and settings (`.avs`) files belong in this crate too, but are not implemented yet (storytold/craft-libs#4724).

## Structural inspection

`bin::index` reads the document header and object table, borrowing opaque object payloads from the input. `Bin::membership` reads the observed `ABIN` version `0x0e` membership table, bin UID, view reference and placement flags. References are serialization-local indexes, not persistent mob identities, and a user-placed entry may be a sequence rather than a master clip. Unknown object classes remain raw. Root settings, placement bytes and header save fields also remain raw, so successful indexing does not establish that their contents are valid or supported.

Evidence: document version 4 and `ABIN` `0x0e`, observed in 25 private bins saved by Media Composer 25.12.1.58982. No complete public specification edition is claimed. The code was implemented from the supplied binary layouts. pyavb 1.4.0 was run externally as a black-box comparison oracle for object counts, bin UIDs, placement counts and every membership reference. No pyavb source was read or adapted, and there is no runtime decoder dependency.

All 25 observed files are little-endian. Big-endian framing has synthetic coverage only, which does not establish compatibility with legacy Mac files or another platform or version. Future document and root variants are explicit errors.

## Limits

- Native input is capped at 512 MiB and two million objects.
- Lengths and references are checked before allocation or access, and unindexed trailing bytes are rejected.

Tests cover:
- both byte orders and non-ASCII raw strings;
- truncations, corrupt lengths and counts, and dangling references;
- unknown classes and versions;
- exhaustive single-bit mutations of a small fixture, and arbitrary input.

## Semantic decoding

`Bin::decode` decodes the observed versions of CMPO, ATTR, SEQU, SCLP, FILL, TCCP, FILE, MSML, MCBR, empty URLL, MDES, PCMA, CDCI, TKFX, SPED, MASK, ECCP, TRKR and SLCT.
- **What it keeps:** raw strings and identifiers, alongside typed references, decimal rate fields, descriptors and effect parameters.
- **Exact consumption:** each object must be consumed exactly. Unknown semantic classes and extensions fail explicitly, while unknown objects stay borrowed raw payloads in the index.
- **Effects:** decoding an effect's fields does not mean its rendering semantics are supported.

SLCT group selectors keep their ordered alternatives in `tracks`, with per-alternative track properties and raw selection fields. Alternatives are neither sequential edits nor simultaneous effect inputs. The saved active-choice semantics still need paired fixtures. This is evidence preservation, not group-clip playback support. No angle or audio source is inferred from a selector's ordinal.

Text and identifiers:
- MacRoman text is decoded with pinned `encoding_rs`, against Unicode's Apple ROMAN.TXT revision c02 (2005-04-05). UTF-8 locator extensions are validated separately.
- Stored decimal rates stay exact mantissa/exponent rationals.
- UMID material fields are normalized by their encoded byte order. No display URN or shortened ID is used as a join.
- Timecode's high and low words are interpreted independently of host byte order. Synthetic tests cover big-endian IDs, text and timecodes; real-file evidence is little-endian only.

FILE extension 3 is a separately retained UTF-8 location, observed as both UNC and POSIX paths. Its precedence over the other locator fields is unknown, and it does not authorize automatic relinking. The same bounded UTF-8 checks apply to every supported FILE extension.

Comparison against the 25-bin corpus covered 95,990 core objects and 14,269 location, descriptor and effect objects, checking every exported supported property. This validates the supported subset, not the complete format. FXPS, parameter curves and many other object classes remain opaque.

## Import

`import(bytes, &ImportOptions, &mut Report)` returns a project named `opts.name` (the app passes the bin's file stem). The other options are not used. `import_with_checkpoint` takes a cancellation callback, called while indexing and between bin members.

What it imports:

- **Master clips the bin lists** (mob kind 2, usage 0 or 7) become offline media in the project's root, with an empty path. Media Composer finds its managed media by identity, so no path is guessed. Duration comes from the length and edit rate, rounded down to a tick, with one report line when that drops a fraction. Picture size and per-track sample rate, channels and bits come from the source descriptors where the bin has them. The `_USER` bin columns, as numbers and text, become item metadata.
- **Subclips the bin lists** (composition usage 2) become `ItemKind::Subclip` of their master, when every track the reader can follow plays one master from one point, directly or through single-child sequences.
  - The range is read either way the bin records it: `_START`/`_END` attributes over tracks that cover the whole master, or tracks that cover the range.
  - Each track counts in its own edit rate, because sound is often recorded at a multiple of the picture rate. Tracks are compared in ticks.
  - A range past its master's end is shortened to it, with a report line.
  - Anything else (filler in a track, a timewarp, two masters) is reported by name with the reason.
- **A master the bin holds without listing it** is imported only when a listed subclip restricts it. It goes in a sub-bin named `REFERENCED_BIN` ("Referenced Sources"), so the root still lists what the bin lists.

Sequences, effect templates, group clips and motion effect clips are counted in the report and not imported. So are items the reader cannot decode.

What the shared model has no place for is kept as JSON under the `"avid"` key (`EXT_KEY`) of each item's `ext`:

| Field | On | Meaning |
|---|---|---|
| `mob_id` | masters, subclips | The full mob identity as 64 hex digits, material-number fields big-endian |
| `bin_uid` | masters, subclips | The bin's UID, as 16 hex digits |
| `placed` | masters | Whether the bin lists it (`false` in the referenced sub-bin) |
| `usage`, `edit_rate`, `length` | masters, subclips | The mob's usage code, edit rate as `[numerator, denominator]` and length in edit units |
| `tracks` | masters | Per track: `track` number, `kind` (`picture`, `sound`, `timecode`, `edgecode` or a number), the `component` class, and `sources`: each source clip's `mob_id`, `track`, `start` and `length`, with the source mob's `descriptor` and `locator` classes, `managed` (an MSML locator names the same identity) and any `path` a FILE locator records |
| `tracks` | subclips | Per routed track: `track`, `kind`, the `master_track` it plays, its `start` and `length` and its `edit_rate` |
| `start_attribute`, `end_attribute` | subclips | The `_START` and `_END` attributes as recorded |

A FILE locator's path is evidence of where the media came from, not permission to open it.

Limits and known gaps:

- Many bins wrap sound tracks in an Audio Pan Volume object (`PVOL`) that the reader does not decode. A master track wrapped that way keeps its number with no `sources`, and the report counts them. A subclip with such tracks is imported by its other tracks, and its report line says those tracks' routing is not known.
- Duplicate placed master identities, and bins past the reader's limits, are errors. A master of more than 64 tracks is too, as is a master track playing more than 64 sources or nesting past 16 levels. Attributes are capped at one million entries and 64 MiB for the bin.

Run over 5,555 private bins, 5,554 import; the other uses a membership version the reader does not support. Together they give 391,985 master clips and 15,398 of the 18,942 listed subclips. The subclips not imported are reported, most of them because they hold a timewarp or filler.

## Opt-in corpus tests

The four ignored tests read private corpora outside the repository:
- `CRAFT_AVB_CORPUS_MANIFEST`: an explicit manifest of bins.
- `CRAFT_AVB_SEMANTIC_ORACLE` and `CRAFT_AVB_LOCATION_ORACLE`: pyavb-exported comparison data.
- `CRAFT_AVB_TIMEWARP_BIN`: a timewarp fixture.

Each test's name contains `corpus`, so `cargo test -p craft-avid-media-composer corpus -- --ignored` runs all four.

These variables were named `FILMCRAFT_AVB_*` and `FILMCRAFT_AVID_TIMEWARP_BIN` before the crate moved here; corpus setups that still use those names need the new ones.
