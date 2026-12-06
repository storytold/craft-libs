# XCF transport references and dependency notices

The wrapper code in `src/transport.rs` and `src/transport/xz.rs` can be reviewed
against these public format descriptions:

- [RFC 1952, gzip format version 4.3 (May 1996)](https://www.rfc-editor.org/rfc/rfc1952),
  sections 2.2 and 2.3: members, header fields and trailers.
- [XZ format version 1.2.1 (2024-04-08)](https://tukaani.org/xz/xz-file-format-1.2.1.txt),
  sections 2.1.2 and 2.2: footer and stream padding; sections 3.1.3 and 3.1.4:
  compressed and uncompressed data sizes; section 4.3: comparing the decoded
  block size pairs with the Index using constant memory; section 5.3.1: LZMA2.

These references document the current review basis. They do not establish which
materials the original author read while writing the code. No retained firsthand
record was available for this follow-up to substantiate a historical claim that
no other implementation was read. That author declaration remains outstanding.
No implementation code or new fixtures were copied or added in this follow-up.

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
establish the XCF numeric mapping used here: 175, 275, 375, 575, 675 and 775,
or the version boundary used by `source_precision`. The existing synthetic
tests encode this mapping but cannot independently establish its provenance.
A public format reference or an owned, attributed original-file record is still
needed for those facts. No such record was established by this follow-up.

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

The public XCF description documents binary property/parasite framing, path
records and the presence of text parasites. It does not establish the complete
configuration grammar implemented by `records/text.rs`. This follow-up found no
retained permitted-source record establishing:

- The `gimp-text-layer` configuration field names and interpretation, including
  `markup`, `base-direction`, `base-dir-auto` and `transformation`.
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

A permitted public document/conformance source with edition and section, or an
owned original-file observation record satisfying the fixture rules, is needed
for each group above. No GIMP/GDyntext implementation source was consulted in
this follow-up. The historical author's materials and original-file provenance
remain unknown, so the text/GDyntext and transfer provenance review is still
blocked. This follow-up neither removes those APIs nor claims their provenance
is established. A decision to separate them requires a scope decision for this
stack; the generic record/path/metadata APIs remain separately identifiable.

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
XCF/PNG hashes. `ATTRIBUTION.md` records the original procedural inputs and
helpers by PhotoCraft contributors under MIT OR Apache-2.0. The archived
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
