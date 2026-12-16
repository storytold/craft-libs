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
copied or which parts of the shared tile logic were influenced.

The records stage now takes the independent first-level range reader from
[#7169](https://github.com/storytold/craft-libs/pull/7169) via #3247. Both
pixel APIs use those ranges. [The framing and precision record](clean-room/framing-and-precision.md)
identifies the baseline, public specification sections, owner and unused-level
checks, synthetic tests and remaining limits. This change preserves the
exposure history above. Maintainer review is still required.

### Tile reader review history

The repository dates establish the order of the changes. They do not date
the earlier source lookup or establish who saw the returned excerpt.

| Date | Evidence |
| --- | --- |
| 2026-11-24 | [Tile-table and zlib validation](https://github.com/storytold/craft-libs/commit/ec10899f3b063b24d4c2813eba042df3e684ed0f) and the [separate pre-table limit](https://github.com/storytold/craft-libs/commit/ab58852f39afa7a2054f9b893dfe368bcef634e2) were committed separately. |
| 2026-12-06 | [The individual merge of #3196](https://github.com/storytold/craft-libs/commit/ae5f0476f929560e3296caaa65b631e9125f9e31) carried the validation change. It did not add the pre-table limit. |
| 2026-12-07 | [The source history was recorded](https://github.com/storytold/craft-libs/commit/9ff47662029730ac5fa6528f188308030190bdfb). This date describes the disclosure only. |
| 2026-12-09 | [The wrapper branch withdrew the pre-table limit](https://github.com/storytold/craft-libs/commit/b47e7d18265e3dcc38da7d2cc7b4ffeeca4fe6c5). [The replacement framing proposal](https://github.com/storytold/craft-libs/commit/4128a394ff575aa9c68f7fa5b9038a391fcdecaa) is a separate review. |

For [reader acceptance](https://github.com/storytold/craft-libs/issues/7416),
record any available dates and authorship evidence for the lookup and later
work on the same logic. If that evidence is unavailable, assess the
replacement independently of the old implementation. A successful test
does not establish independent authorship. No maintainer ruling is recorded
here.

See the [independent zlib implementation and framing review](clean-room/tile-decoding.md)
for the replacement decoder, its bounds and the scope of the review.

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

### Transfer disposition and public API replay

The supported extension is **only XCF 12, code 675**. Do not generalize
to another precision or version. The legacy `Precision` record cannot
distinguish that perceptual format from code 650. Both yield normalized
F32 samples without a colour conversion. Use `Xcf::source_precision().transfer`
for image colour. Treat mask and channel interpretation separately.

To cross-check the original GIMP 3.2.6 files, we verified the seven inputs
below against the [pinned SHA-256 manifest](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/SHA256SUMS)
and reopened each with the stock Windows GIMP 3.2.4 console, SHA-256
`8dbb5502c69d63456ab53dc43b5c9baa8e435808a9fcad47d44c44a5e82fa3d4`.
The [corpus](https://github.com/storytold/photocraft-corpus/tree/c08e9b5af6d2d222d8c76582e9549b434fd5932c#gimp-gimp-xcf-oracles)
credits original procedural inputs under MIT OR Apache-2.0. No assets were
imported. These are finite black-box observations, outside the test fixtures.

In an isolated profile, run `python-fu-eval` with
`-n -i -s --no-data --no-fonts --quit`. For each `gimp/<stem>.xcf` call
`Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, Gio.File.new_for_path(path))`.
Record `image.get_precision().value_nick` and
`Babl.get_name(drawable.get_format())` for each layer, its non-null mask,
saved channels and the selection. Delete the image without saving.
Two initial attempts failed on the first gray file because the buffer
lacked `get_format` and the format object lacked a bound `get_name`.
The corrected run and its repeat agreed. Profile suffixes are omitted.

| Stem | Image precision | Observed drawable formats |
| --- | --- | --- |
| profile-original-gray-linear | float-linear | YA float |
| profile-original-gray-perceptual | float-perceptual | Y~A float |
| profile-original-rgb-linear | float-linear | RGBA float |
| profile-original-rgb-perceptual | float-perceptual | R~G~B~A float |
| channel | u8-non-linear | saved channel and selection Y' u8 |
| mask | u8-non-linear | both layer masks and selection Y u8 |
| effect-brightness-contrast-owner | u8-non-linear | layer R'G'B'A u8, selection Y' u8 |

For the first four files the 9 by 5 layers decoded with matching Rust
`source_precision` labels and unchanged initial sample values. The
selection format varied even between U8 files with the same precision
word 150. The public filter object exposed no mask getter in this run.
Neither selection nor layer-mask observations establish effect-mask
transfer. No role-based conversion follows from this check. Historical
authorship remains a separate question from this corroboration.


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
The reader accepts the exact pair (12, 675). It rejects the unverified codes
175, 275, 375, 575 and 775 as well as 675 in other precision-bearing versions.
No earliest version is inferred.

The records stage follows #3247 and reports image-header storage and transfer
for every drawable. It marks transfer as assumed on masks, channels and
floating selections. The visitor never applies a transfer curve.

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

## Legacy path point codes

The public [XCF PROP_PATHS table](https://developer.gimp.org/core/standards/xcf/#image-properties)
describes anchor code 0 and control-point code 1 for record versions 1 through 3.
The repository's hand-authored tests cover both point roles, open and closed
paths, and a following path in the same property.

The original [PhotoCraft corpus fixture](https://github.com/storytold/photocraft-corpus/blob/eb8d6b8991366507f2261da062d4bcb0b0096a07/gimp/historical-2-10-32-legacy-text-path.xcf)
was saved and reopened with stock GIMP 2.10.32. Its [generation receipt](https://github.com/storytold/photocraft-corpus/blob/eb8d6b8991366507f2261da062d4bcb0b0096a07/tools/gimp-xcf/historical_2_10_32.provenance.json)
records the authoring and readback steps. At XCF byte offset 75, the original
file (SHA-256 `5521681dc818c95de8dade800812a57306a680ebc661e3179521221f64953626`)
contains property 23 with a 132-byte payload. Its single closed version-3
record has two anchor/control/control triples with codes 1/2/2. This is
evidence for the alternate numeric mapping in that producer and record version.

Each path record selects its mapping at its first anchor and uses it for
the entire record. A mixed record is rejected without dropping paths
already decoded. The previous 1/2 mapping remains available for all
three record layouts. The kind-3 stroke delimiter remains accepted only
in that alternate mapping as an existing compatibility policy. The
fixture does not verify that delimiter or the earlier record layouts.
No corpus binary is added to this crate.

## Text records and sample-transfer evidence still required

The [text evidence review](clean-room/text-evidence.md) describes the permitted
references and why the reader preserves the payload without interpreting it.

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
The retained records do not establish who wrote the direction branches or
what material the author had seen. This PR defers the modern and legacy typed
text readers, including direction and markup interpretation. Callers can
retrieve the unchanged payloads through the generic layer property and
parasite scans. A future typed reader needs an independently reviewed source
record and implementation before it is exposed.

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

Synthetic tests from the deferred text reader did not establish format
conformance. The remaining sample-transfer tests cover reader behavior and
limits, but do not establish the underlying transfer facts. The earlier
statement that GIMP 3.2.8 drawable formats were checked does not identify a
permitted observation record or public reference.

The text and sample-transfer evidence gaps listed above remain part of the
historical record. The generic record, path and metadata APIs are independent
of the deferred text grammar. The reader no longer infers transfer from a
drawable's role, a selection marker or a floating target. Consumers must
distinguish the image transfer from the semantics of coverage samples.

## Effect envelope evidence and admission limits

The public XCF description's Effect structure (since XCF 20), Effect properties
and `PROP_FILTER_ARGUMENT` sections document the envelope fields, properties
44 and 45, argument type numbers and GeglColor payload/null forms. Those
references do not establish every interpretation exposed by this stage.

The following evidence remains missing from the retained repository record:

- Property 46 being a clip flag in `effects/envelope.rs`. The previous head
  interpreted it as a boolean; no public format reference or original-file
  observation record establishing that meaning was identified. This follow-up
  preserves property 46 as an ordered opaque property. The reader returns
  `None` for `StoredEffect::clip` even when the payload resembles a boolean.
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

### Decoder admission evidence

The [wrapper assessment](https://github.com/storytold/craft-libs/blob/f1e2ab6640dd3679c7e3fd31ca15f983a6b34c97/crates/xcf/PROVENANCE.md#wrapper-provenance-assessment)
identifies the dependencies and records a complete corpus decode. For
crabz2 0.7.0 the published package's `.cargo_vcs_info.json` identifies
`4293f7c99750fba9b2306343e0548a08721d15f2`. Its
[README history](https://github.com/jwmurray/crabz2/blob/4293f7c99750fba9b2306343e0548a08721d15f2/README.md#L44)
attributes the streaming decoder to an original implementation beginning
in 0.2 and describes comparison with bzip2. The [benchmark discussion](https://github.com/jwmurray/crabz2/blob/4293f7c99750fba9b2306343e0548a08721d15f2/README.md#L342)
repeats the origin claim. This is a publisher statement, separate from the
MIT notice and our own behavioral checks. It supports submitting the pinned
decoder for admission. It does not independently establish source isolation.

## Graph text

The [GEGL chain guide](https://gegl.org/gegl-chain.html) and
[graph operation documentation](https://gegl.org/operations/gegl-gegl.html)
describe the basic notation. The [independent graph reader record](clean-room/graph.md)
maps each additional reader policy to its scope and evidence. The
[standalone probe](clean-room/graph-probe.py) and
[130 invocation records](clean-room/graph-probes.jsonl) pair original
arguments with selected tool-derived measurements. The
[observation log classification](clean-room/graph.md#classification-of-the-observation-log)
explains its retention outside the fixtures. They do not depend on a corpus image or execute saved
user operations. All 130 records were reproduced with
[GEGL 0.4.70 from the official GIMP 3.2.4 Windows package](clean-room/graph.md#versioned-replay).
The replay supersedes the unidentified build as evidence for these inputs.
It cannot establish the origin of that earlier executable.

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
The graph reader change did not rerun that producer or import any corpus assets.

The earlier 57-file sample-comparison claim is withdrawn. The supporting
record lacks a complete input and hash list and an execution receipt for
that comparison. The two recorded graph forms establish neither wider
graph compatibility nor sample-transfer or compositing equivalence.
