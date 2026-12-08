# XCF reader provenance

## Migration history

The enhanced reader began in PhotoCraft. The original
[#7098](https://github.com/storytold/photocraft/pull/7098) was closed and
[superseded by a six-part stack](https://github.com/storytold/photocraft/pull/7098#issuecomment-6603177553):
[#11009](https://github.com/storytold/photocraft/pull/11009) and
[#11029](https://github.com/storytold/photocraft/pull/11029) through
[#11033](https://github.com/storytold/photocraft/pull/11033). Part 2 held the
enhanced decoder before the split between shared parsing and app conversion.
The original shared reader itself had already landed separately in
[craft-libs #960](https://github.com/storytold/craft-libs/pull/960).

## Wrapper references and dependency notices

The wrapper code in `src/transport.rs` and `src/transport/xz.rs` can be reviewed
against these public format descriptions:

- [RFC 1952, gzip format version 4.3 (May 1996)](https://www.rfc-editor.org/rfc/rfc1952),
  sections 2.2 and 2.3: members, header fields and trailers.
- [XZ format version 1.2.1 (2024-04-08)](https://tukaani.org/xz/xz-file-format-1.2.1.txt),
  sections 2.1.2 and 2.2: footer and stream padding; sections 3.1.3 and 3.1.4:
  compressed and uncompressed data sizes; section 4.3: comparing the decoded
  block size pairs with the Index using constant memory; section 5.3.1: LZMA2.

Retained review records show that XZ format 1.2.1 was opened while reviewing
PhotoCraft #11029, including the block header, LZMA2 framing and the
constant-memory Index comparison. The shared validator carries the same
block walk and Index comparison forward from the
[PhotoCraft validator](https://github.com/storytold/photocraft/blob/4b9913bb0d653882c8f37bf31f55b6f40afc890e/crates/io/src/xcf/transport/xz.rs)
into [the transport extraction](https://github.com/storytold/craft-libs/commit/f9a63fc4b70d02ce7a04bf8a9059ccaa6783df74).
The earlier dependency qualification also checked the pinned Rust decoder
packages and their APIs. RFC 1952 is a public review reference for gzip.
The retained records establish those sources and checks. They are incomplete
as a record of all sources consulted during the original implementation.

The PhotoCraft review records also contain an excerpt from GIMP 3.2.0
`app/xcf/xcf-load.c` from a lookup about tile-offset comparisons. That is
implementation source and falls outside the project's clean-room standard.
The lookup records source exposure. It does not establish that code was
copied or which parts of the shared tile logic were influenced. The
affected tile-framing lineage requires maintainer review against the public
XCF specification and independently sourced fixtures.

The existing transport test module records its small framing fixtures as original
work from public format descriptions and identifies its minimal XCF compressed
with liblzma as generated test data. This follow-up preserves those declarations
without claiming to have witnessed the original generation.

The pinned published packages were inspected for licence and notice files:

- `crabz2` 0.7.0: `Cargo.toml` declares MIT; `LICENSE-MIT` contains the
  copyright notice for John Murray (2026).
- `lzma-rust2` 0.23.0: `Cargo.toml` declares Apache-2.0; `LICENSE` contains
  that licence.

Neither package contains a separate NOTICE file. `ATTRIBUTION.md` and `NOTICE`
record both unmodified dependencies. The existing root `LICENSE-MIT` and
`LICENSE-APACHE` retain the applicable licence terms; the dependency-specific MIT
copyright is retained in `NOTICE`. This package licence check is not an audit of
third-party implementation provenance.

## Precision visitor: evidence and compatibility policies

The precision visitor was extracted from the PhotoCraft part 2 work. The
[pre-migration sample reader](https://github.com/storytold/photocraft/blob/4b9913bb0d653882c8f37bf31f55b6f40afc890e/crates/io/src/xcf/samples.rs)
and the [shared visitor commit](https://github.com/storytold/craft-libs/commit/5c3fa27eee15210f55ac4863cd396aea13622042)
document that lineage. The migration research cites the public XCF format
description and the existing project readers. The retained records do not
identify an original source for the full perceptual precision mapping.

The public [XCF format description](https://developer.gimp.org/core/standards/xcf/)
provides the baseline precision table and documents the high-depth sample-order
warning for versions 7 through 11 in its Tile data organization section.

The visitor also exposes a caller choice for versions 4 through 6. This is this
reader's conservative compatibility policy for development formats, not a claim
that the public spec documents a byte-order defect in those versions. The
default remains big-endian; only an explicit option changes it, and
`RequireExplicit` asks the caller to decide. Structural words remain big-endian.

The public [Gimp.Precision API documentation (API 3.0)](https://developer.gimp.org/api/3.0/libgimp/enum.Precision.html)
names perceptual integer, half, float and double representations. It does not
establish the XCF numeric mapping or its version boundary.

The [PhotoCraft XCF corpus](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/README.md#gimp-gimp-xcf-oracles)
attributes its original procedural assets to PhotoCraft contributors under
MIT OR Apache-2.0. The files below were added by
[photocraft-corpus #9](https://github.com/storytold/photocraft-corpus/pull/9).
At the pinned revision, the big-endian precision word at byte 26 gives:

| GIMP 3.2.6 corpus fixtures | XCF version | Precision word |
| --- | --- | --- |
| `profile-original-rgb-perceptual.xcf`, `profile-original-gray-perceptual.xcf` | 12 | 675 |
| `profile-original-rgb-linear.xcf`, `profile-original-gray-linear.xcf` | 12 | 600 |

The corpus describes these as float samples and records native-byte checks
before save and after reopen. This supports 675 for perceptual F32 in XCF 12.
The other five codes (175, 275, 375, 575 and 775) and the earliest supported
version remain unverified. The synthetic tests encode the broader mapping
without independently establishing those facts.

At the precision-only stage (#3247), `SourceDrawable.precision` reports the image
header's storage and transfer metadata for every drawable. The records stage
(#3248) adds role-based transfer labels, discussed below. Neither visitor applies
a transfer curve to the stored samples.

The wrapper suffixes in `Wrapper::from_name` are optional reader hints, not
recognition evidence or a claim that they are specified by the XCF layout:
`.xcf.gz`/`.xcfgz`, `.xcf.bz2`/`.xcfbz2`, and `.xcf.xz`/`.xcfxz`. Recognition
checks the wrapper bytes and decoded XCF signature. RFC 1952 section 2.2
describes concatenated gzip members. This reader additionally accepts terminal
zero padding for gzip and rejects other trailing data; that is an explicit
compatibility policy, not a requirement attributed to the XCF specification.
XZ concatenation and stream padding are described in XZ format sections 2.1
and 2.2. The bzip2 and XZ complete-read policies and bounded provisional probes
are part of the reader API, separate from filename hints.

Earlier crate documentation claimed evidence from files written by GIMP 3.2.
This follow-up has no retained record identifying those files, their maker,
ownership, release licence or the observations supporting the precision facts
above. It therefore does not repeat that claim as verified. The original-file
provenance and original-author reading declaration remain outstanding.

## Text records and sample-transfer evidence still required

The text parser follows the PhotoCraft part 2 work. Compare the
[pre-migration text reader](https://github.com/storytold/photocraft/blob/4b9913bb0d653882c8f37bf31f55b6f40afc890e/crates/io/src/xcf/text.rs)
and the [shared text-record commit](https://github.com/storytold/craft-libs/commit/56d22d8b470eff1b639d254977894bc236a372c1).
The public XCF description documents binary property/parasite framing, path
records and the presence of text parasites. The public
[GIMP parasite registry, section 5](https://developer.gimp.org/core/specifications/parasites/#5-known-layerdrawable-parasites)
identifies `gimp-text-layer` as a serialized string with a trailing NUL.
The public [Pango markup reference](https://docs.gtk.org/Pango/pango_markup.html)
and [automatic direction API](https://docs.gtk.org/Pango/method.Layout.set_auto_dir.html)
were consulted in the PhotoCraft reviews. They describe Pango behavior.

The retained PhotoCraft review outputs also contain excerpts from GIMP's
`app/text/gimptext.c` and `app/text/gimptextlayout.c` in a lookup about
`base-dir-auto` and direction handling. Other returned excerpts covered
GIMP's text layout and rendering for unequal DPI and Pango's `pango/fonts.c`
for font-weight names. The record also contains requests for GIMP's resolution
limits header and Pango's markup implementation. The retrieved excerpts are
distinct from requests for which the response evidence is incomplete.
The excerpts establish implementation-source exposure. They do not establish
which lines of the shared parser were influenced or whether any code was copied.
The inherited text-direction handling needs an independent clean-room review.

In the attributed corpus revision
above, the GIMP 3.2.6 file `gimp/text-unicode-fixed-markup.xcf` contains a
`gimp-text-layer` payload with `markup`, `box-width`, `box-height` and
`base-direction ltr`. The checked-in generator applies styled text and sets
the fixed box to 120 × 60 via public APIs. The GIMP 2.99.18 file
`gimp/historical-2-99-18-text-path-u8.xcf` contains a plain `text` field and the
same direction token. These files show specific field spellings and one
direction form. The following parts are still unverified:

- The wider `gimp-text-layer` configuration grammar, including `base-dir-auto`
  and `transformation`.
- The numeric text direction mapping and accepted `GIMP_TEXT_DIRECTION_*` names.
- The GScanner-style lexical choices for numeric bases and escaped strings as
  the actual text-parasite wire grammar.
- The GDyntext `GDT10{...}` eight-field grammar, XLFD interpretation and
  `iso8859-1`-dependent Latin-1 recovery.
- The role-based transfer labels for masks, saved/current-selection channels
  and floating gray layers, including the nonlinear-U8 distinctions.

The current implementation and synthetic tests express those choices, but
tests constructed from the same assumptions are not independent conformance
evidence. Their framing/budget/cancellation checks do not establish the source
of the underlying grammar or transfer facts. The earlier review's statement
that GIMP 3.2.8 drawable formats were checked does not identify a permitted
observation record or public reference and is not treated as proof here.

A permitted public document or an attributed original-file observation is
still needed for each group above. The generic record, path and metadata APIs
can be reviewed separately. Maintainers need to decide the scope of an
independent reimplementation or whether to defer the affected behavior until
its source evidence is sufficient. The existing documentation and corpus
records do not resolve that decision.

The source visitor delivers stored bytes without applying transfer curves. Its
`transfer_is_assumed` flag discloses assumptions for some drawable roles; it is
not conformance evidence for the roles labelled as confirmed. Consumers must
not treat the synthetic tests or this documentation as independent proof of
the file-producing application's sample-transfer behaviour.

## Effect envelope evidence and admission limits

The public XCF description's Effect structure (since XCF 20), Effect properties
and `PROP_FILTER_ARGUMENT` sections document the envelope fields, properties
44 and 45, argument type numbers and GeglColor payload/null forms. Those
references do not establish every interpretation exposed by this stage.

The following evidence remains missing from the retained repository record:

- Property 46 being a clip flag in `effects/envelope.rs`. The previous head
  interpreted it as a boolean; no public format reference or original-file
  observation record establishing that meaning was identified. This follow-up
  preserves property 46 as an ordered opaque property, without changing the
  legacy `clip` field's false default or claiming it is source evidence.
- The GimpConfig colour tuple shape previously used by `effects/config.rs` to
  distinguish binary sample/profile bytes from text. The prior comment referred to an
  archived producer but did not identify its file, hash, maker or observation
  record. The synthetic tuple test cannot independently establish this shape.
  Tuple-position role inference is now withheld: quoted values follow the same
  generic decoding in every list, preserving `Config.raw` and all decoded
  octets. Valid UTF-8 without NUL is a `String`; other values remain `Bytes`.
- The historical pinned-GIMP-mask validation claim in the PR description.
  No corresponding retained file identity, licence, hash or run receipt was
  established; that claim is withdrawn rather than presented as reproducible
  validation.

The earlier precision/text/transfer evidence limits above also apply to this
cumulative stage. No historical firsthand provenance is inferred from a test
passing, an older clean-room assertion or a dependency licence declaration.

The XZ size-pair comparison follows XZ format 1.2.1 section 4.3's documented
constant-memory comparison approach. Hashing the actual and indexed ordered
size pairs avoids retaining a list proportional to the number of blocks. A
separate direct-comparison design could instead retain the pairs or repeat a
block walk; the current implementation keeps its existing allocation-free pass
and unmodified blake3 dependency. This is independent of the effect grammar.

The crabz2 package's MIT licence and copyright notice have been checked and
retained as documented above. That check does not establish whether its author
derived any implementation from libbzip2. No such derivation audit was performed
in this follow-up, and no absence-of-derivation claim is made. Maintainer
admission of this pinned decoder remains a separate decision.

## Graph syntax: documented subset and recorded corpus scope

The public [GEGL operation chain guide](https://www.gegl.org/gegl-chain.html)
(last updated 2025-04-18) describes operation/property assignments, auxiliary
chains in brackets, `id`/`ref` references and the `rel` numeric suffix. This
reader retains relative coefficients as `Value::RelativeNumber`; consumers
resolve a dimension later. It does not execute a chain or open resources.

A retained, publicly inspectable observation record exists for exactly two graph
forms in Storytold's corpus, pinned at
[`c08e9b5af6d2d222d8c76582e9549b434fd5932c`](https://github.com/storytold/photocraft-corpus/tree/c08e9b5af6d2d222d8c76582e9549b434fd5932c/tools/gimp-xcf):

- `invert-linear`
- `id=original over aux=[ ref=original invert-linear ]`

`graph_filters.provenance.json` identifies stock Windows x86_64 GIMP 3.2.6,
its official installer URL and SHA-256, the public-API author/save/delete/reopen
procedure, and the disclosed experimental graph-effect opt-in.
`graph_filters.source-facts.json` records the authored pixels, graph strings and
XCF/PNG hashes. [`tools/gimp-xcf/ATTRIBUTION.md`](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/tools/gimp-xcf/ATTRIBUTION.md)
records the original procedural inputs and helpers by PhotoCraft contributors
under MIT OR Apache-2.0. The archived
`graph_filters.py` SHA-256 was checked against its provenance record:
`95a1cb1a586466980dd471798ba1d7d00bf332e8cd3063e7c9e0dde0274fb894`.
No corpus assets were imported by this follow-up and no producer was rerun.
This is verification of the retained record, not a new observation of GIMP.

That two-form record does not establish these finer compatibility rules:

- The exact true-token set attributed to GEGL 0.4.62, including `on` versus `ON`.
- Reading non-integral integer spellings through a double then truncating.
- Case-insensitive colour function names and whitespace before parentheses.
- Namespace aliases, whole quoted assignments, empty quote fragments and the
  other exact shell-like lexical boundary rules.

No permitted public source or retained isolated GEGL input/output receipt for
those details was established. Source comments and test names now describe
reader policy rather than asserting independent GEGL conformance. The historical
no-GEGL/GIMP-source-reading declaration is still not established by the retained
record; no implementation source was consulted in this follow-up. Graph
provenance remains blocked on those facts and the inherited requirements above.

The earlier 57-file sample-comparison claim is withdrawn: the record checked
here does not identify that exact comparison's complete input/hash set and run
receipt. The two recorded graph forms must not be expanded into a claim of
unrestricted graph compatibility, sample-transfer proof or compositor equivalence.
