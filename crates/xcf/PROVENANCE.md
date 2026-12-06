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
establish the XCF numeric mapping or its version boundary.

The [PhotoCraft XCF corpus](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/README.md#gimp-gimp-xcf-oracles)
attributes its original procedural assets to PhotoCraft contributors under
MIT OR Apache-2.0. At that revision, reading the big-endian precision word
at byte 26 of the XCF header gives:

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

The public XCF description documents binary property/parasite framing, path
records and the presence of text parasites. In the attributed corpus revision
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
