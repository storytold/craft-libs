# craft-avid-media-composer

Reads Media Composer files. The [`bin`](src/bin.rs) module indexes a bin (`.avb`) and decodes its supported objects. It does not turn a bin into a project: that is the application's policy.

Moved unchanged from FilmCraft's Avid bin import (storytold/filmcraft#1056). Project (`.avp`) and settings (`.avs`) files belong in this crate too, but are not implemented yet (storytold/craft-libs#4724).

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

## Opt-in corpus tests

The four ignored tests read private corpora outside the repository:
- `CRAFT_AVB_CORPUS_MANIFEST`: an explicit manifest of bins.
- `CRAFT_AVB_SEMANTIC_ORACLE` and `CRAFT_AVB_LOCATION_ORACLE`: pyavb-exported comparison data.
- `CRAFT_AVB_TIMEWARP_BIN`: a timewarp fixture.

Each test's name contains `corpus`, so `cargo test -p craft-avid-media-composer corpus -- --ignored` runs all four.

These variables were named `FILMCRAFT_AVB_*` and `FILMCRAFT_AVID_TIMEWARP_BIN` before the crate moved here; corpus setups that still use those names need the new ones.
