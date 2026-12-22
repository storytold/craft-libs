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

## Wrapper provenance assessment

Scope: the transport module, its tests and dependency wiring in #3246.
Compared with the branch base, `src/lib.rs` registers `transport` and documents
its public entry points. No tile decoder or framing test is part of this assessment.

| Component | Evidence and disposition |
| --- | --- |
| gzip | The adapter delegates members to flate2 1.1.10. RFC 1952 describes concatenation. Terminal zero padding and strict hint handling are reader policies. |
| XZ | lzma-rust2 0.23.0 decodes the data. The [independent validator](#independent-xz-validator-2026-12-21) checks ordered Index records directly against Block framing. |
| bzip2 | The bounded borrowed-input adapter uses crabz2 0.7.0. Its retry window is a resource policy. The package identity and licence are verified. The [December 21 review](https://github.com/storytold/craft-libs/pull/3246#pullrequestreview-6443182926) accepted only the pinned, unmodified, std-only 0.7.0 dependency. |

At the earlier audit, the four local registry archives matched their SHA-256 entries in
[`Cargo.lock`](../../Cargo.lock). That identifies the packages without
establishing how they were authored. The available migration record
supports reviewing the wrapper adapters separately. It cannot certify
the original authors' complete reading history or clear tile lineage.

### Decoder origin evidence

The verified crabz2 0.7.0 archive has SHA-256
`2f77ccd2dfd6403f3ff2c5764e49471f390c2a3700777a15bebd88c9606292bd`.
Its `.cargo_vcs_info.json` names revision
`4293f7c99750fba9b2306343e0548a08721d15f2`. The packaged README has
SHA-256 `177a792f3e8330e448928250183f3da5b0483df6e320af3c3367c6d39ec33779`.
The [publisher's version history](https://github.com/jwmurray/crabz2/blob/4293f7c99750fba9b2306343e0548a08721d15f2/README.md#L44)
describes an original streaming decoder from version 0.2 and byte comparisons
against bzip2. The [benchmark account](https://github.com/jwmurray/crabz2/blob/4293f7c99750fba9b2306343e0548a08721d15f2/README.md#L342)
also identifies the decoder as original. The package, licence and publisher
statement support submitting this exact version for acceptance. They do
not independently establish everything the author consulted. No third-party
decoder implementation was opened for this check.

### Pinned decoder and native-link audit

On 2026-12-17 UTC I checked the published manifest, archive metadata,
licence, publisher documentation and Git tree identities. I did not open
the decoder implementation or a reference implementation.

- [The publisher's release history](https://github.com/jwmurray/crabz2/blob/4293f7c99750fba9b2306343e0548a08721d15f2/README.md#L44)
  attributes the streaming decoder to an original implementation and
  describes checking decoded bytes against bzip2. The same publisher
  [explains the optional C binding](https://github.com/jwmurray/crabz2/pull/15)
  as a comparison example and benchmark baseline, with no library use.
  That statement describes the setup before the optional binding was
  removed. The [base of that change](https://github.com/jwmurray/crabz2/tree/6fdefe6ff689c87a37407109399dd96e201ce61e)
  is a direct child of the packaged revision. Both have the same
  `Cargo.toml` blob (`5d445af0a2c7616b1e70bcb7c2f5fe7dc6d40649`).
  Their source trees differ. This is first-party evidence about the
  purpose of the binding, not an assertion of identical source.
- In the verified 0.7.0 package, `LICENSE-MIT` has SHA-256
  `dc54dadef169e9030224c8288c529bc36e5291e114e4a7827e95c7e1e03d1c12`.
  The copyright holder and year match [NOTICE](../../NOTICE).
  MIT is on the [dependency allowlist](https://github.com/storytold/craft-contrib/blob/main/standards/licences.md).
  The manifest disables a build script, has no `links` key and declares
  no build dependencies. The package contains no C files or prebuilt
  objects or libraries with suffixes .o, .obj, .a, .lib, .dll or .so.
- [craft-xcf](Cargo.toml) pins exactly 0.7.0 with defaults disabled and
  only `std` requested. In the package, `std` enables no dependencies.
  The optional bzip2 and rayon edges are inactive. Neither the comparison
  feature `libbz2` nor the parallel, timing or unsafe fast paths are enabled.
  The adapter calls the Rust block decoder. The package's own development
  targets are outside this dependency graph.

Reproduce the feature audit from the workspace root with the locked graph.

```sh
cargo tree --locked -p craft-xcf -e normal,build,features -i crabz2
cargo tree --locked -p crabz2 -e normal,build,features
cargo check --locked -p craft-xcf --message-format=json
cargo check --locked -p craft-xcf --target wasm32-unknown-unknown --message-format=json
```

The inverse tree showed only the std feature from craft-xcf. The forward
tree had no child. Both Cargo artifact streams reported one crabz2 library
with only std and no crabz2 build script. No active native bzip2 link path
was found. Recheck feature unification in any larger consumer graph.

**Decoder decision.** The [maintainer review](https://github.com/storytold/craft-libs/pull/3246#pullrequestreview-6443182926) accepted this exact std-only dependency under
[clean-room sections 1.4 and 1.5](https://github.com/storytold/craft-contrib/blob/main/standards/clean-room.md#1-where-knowledge-comes-from).
The publisher accounts and active graph support retaining the pin.
The decision excludes other versions and feature sets. The separate limitation
on the historical adapter lineage below still applies.

### External wrapper check

The [pinned corpus manifest](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/SHA256SUMS)
verified the four `gimp/precision-u32-nonlinear.xcf` inputs (plain and
three wrappers). These are [original procedural corpus files](https://github.com/storytold/photocraft-corpus/tree/c08e9b5af6d2d222d8c76582e9549b434fd5932c#gimp-gimp-xcf-oracles),
MIT OR Apache-2.0. The corpus wraps the original GIMP document using
Python's standard library. No fixture is copied into this crate.

On Windows, Rust 1.100.0, revision `c7cc38bc7a6d`, call
`transport::probe` with no hint, default limits and a true continuation,
require `Probe::Xcf`, check `Source::wrapper()`, then compare the entire
`Source::read()` result with the plain file. Gzip (637 bytes), bzip2 (711)
and XZ (644) were each recognized correctly and produced the same 2,421
bytes, SHA-256 `67d6f177cf25a05f72424bd79c8e9aa828f29adb7c74699013e939b3cffc8a25`.
This checks wrapper interoperability independently of pixel decoding.

## Independent XZ validator, 2026-12-21

The [review of the migrated validator](https://github.com/storytold/craft-libs/pull/3246#pullrequestreview-6443402334)
identified exposure to external Index and footer implementation code. The
history below remains a record of the superseded validator. The replacement
in [7062dc925faa](https://github.com/storytold/craft-libs/commit/7062dc925faaf0b742b95271b8ab80d5492cbcab)
was written in a fresh session without inherited conversation history, in
a separate directory outside the checkout. The implementer received the
function signature, error and cancellation interfaces, the full-decode
precondition, structural requirements and resource limits. The session
reported no inspection of either prior implementation, repository, PR or
history. The integration session had seen the earlier code and did not
write or edit the replacement validator.

### Format inputs

The isolated implementation used these descriptions of the wire format.
Hashes identify the downloaded bytes, including HTML for the second item.

- [The .xz File Format 1.2.1](https://tukaani.org/xz/xz-file-format-1.2.1.txt),
  sections 1.2, 2-4 and 5.3.1-5.3.3. These define the integer encoding,
  streams, Blocks, Index, padding and filter metadata.
  SHA-256 `acc324b995261e6d9d5793c6a504639a6dfe97f2ccaf3cf8667f20a2486fc85b`.
- [LZMA2 packet format, revision 1375472761](https://en.wikipedia.org/w/index.php?oldid=1375472761#LZMA2_format).
  The control byte determines the big-endian length fields and presence
  of a properties byte. SHA-256 of the HTML retrieved at the article URL
  `d6c02ca1c8ba2f789fc5347b06f9fe7ca3fc4423a1c9226b9346ab5c760d9b00`.

### Integration and verification

The standalone Rust 2024 harness had no dependencies. Its five original
synthetic tests passed on Rust 1.95.0, as did strict Clippy. The production
file was copied unchanged into `src/transport/xz.rs`. The standalone file
and committed blob both have SHA-256
`60944a7a5f0a6ecb2532441f5280f2122c27e33ec7b5df8679090c3a3e8e791e`.
Reproduce this from the repository root, independent of checkout line endings.

```sh
git show 7062dc925faaf0b742b95271b8ab80d5492cbcab:crates/xcf/src/transport/xz.rs | sha256sum
```

After the decoder verifies compressed data and checksums, the first pass
locates the Index by walking Block framing. A second pass compares each
Block's unpadded and uncompressed sizes directly with its ordered Index
record. This uses constant auxiliary space and does not decompress twice.
The old hash comparison is gone, so this crate no longer needs BLAKE3.
The decoder pins, wrapper API and tile reader are unchanged.

The [framing tests](src/transport/xz_tests.rs) adapt the standalone
fixtures to the real cancellation state, also check sticky cancellation,
and locate the two-record Index relative to the footer. Their placeholder
checksums and opaque packet data exercise only the post-decode contract.
The [existing wrapper suite](src/transport/tests.rs) remains unchanged
and exercises full decoding.

On Windows with Rust 1.99.0, the integrated crate passed 58 unit tests,
one doctest, formatting, strict all-target Clippy and checks for
`wasm32-unknown-unknown` and `i686-pc-windows-msvc`. Before and after the
replacement, a local public-API comparison checked the three wrappers
of [the same corpus image](https://github.com/storytold/photocraft-corpus/blob/3b741707c28e4c7d6abfa2e5ddaa53991ff2f131/SHA256SUMS)
described below. All four input hashes matched the manifest. Another
24 cases used Python's lzma encoder with preset 1, the four Check types
(none, CRC32, CRC64, SHA-256), and either no prefilter, Delta distance 3
or x86 BCJ. Each combination used one stream and a pair split at byte 97
with eight padding bytes between streams and four after the pair. All
27 full reads matched the 2,421 original bytes in each run. No corpus
files or generated compressed data are added here.

## Wrapper implementation sources reconstructed on 2026-12-21

This account covers `src/transport.rs` and `src/transport/xz.rs` only.
It pairs dated implementation-session actions with the resulting Git
revisions. The dates below use UTC for session actions. The dates of the
linked commits can differ because some edits were committed later.
This is a reconstruction from retained records, not a new firsthand
declaration or a claim that every source access was recorded.

### PhotoCraft transport

- **2026-10-23, before the first transport edit.** The implementation
  session inspected PhotoCraft's existing [gzip detection and bounded
  gunzip](https://github.com/storytold/photocraft/blob/5369c61256670e5e7cee13301a328bb38eed50c0/crates/io/src/xcf.rs#L71-L80),
  the IO dispatch code and the project's XCF tests. It added synthetic
  transport cases and recorded failures for suffix precedence, concatenated
  gzip members and trailing garbage before changing the reader. The
  [October 24 integration](https://github.com/storytold/photocraft/commit/69a843bab2584f5ff7f19164a5505416d304e19a)
  uses flate2 1.1.10's buffered multi-member decoder.
- **2026-10-23, before adding bzip2 and XZ.** The same session opened the
  [XzReader API](https://docs.rs/lzma-rust2/0.23.0/lzma_rust2/struct.XzReader.html)
  and [XZ format document](https://tukaani.org/xz/xz-file-format.txt).
  It inspected the published [lzma-rust2 0.23.0 package](https://docs.rs/crate/lzma-rust2/0.23.0/source/src/),
  including the XZ reader, LZMA2 memory accounting and dictionary settings.
  It inspected and tested [bzip2-rs 0.1.2](https://docs.rs/crate/bzip2-rs/0.1.2/source/)
  and rejected it after a checksum probe. It then consulted the crabz2
  documentation and inspected the [0.7.0 manifest and Rust package](https://docs.rs/crate/crabz2/0.7.0/source/),
  including the reader and encoder interfaces. The session recorded
  checksum, truncation, concatenation and trailing-data checks before
  integrating the replacement. The resulting [transport tests](https://github.com/storytold/photocraft/blob/69a843bab2584f5ff7f19164a5505416d304e19a/crates/io/tests/it/xcf_native_transport.rs)
  accompany the adapter. The XZ document URL was unversioned, so the
  exact bytes served that day are unknown.
- **2026-11-03, stack split.** The [last #7098 transport file](https://github.com/storytold/photocraft/blob/d344d3610aac2d34f45250ff58ca65d27ef2259b/crates/io/src/xcf/transport.rs)
  and the [split version](https://github.com/storytold/photocraft/blob/8305f72d7f27f7e767b432c26aaf1baef3c2525c/crates/io/src/xcf/transport.rs)
  have the same Git blob `d5ac77eca58a0bf84f2a97daffcceda9aa22a878`.
  The split did not originate this file.
- **2026-11-13.** The [gzip change and synthetic padding tests](https://github.com/storytold/photocraft/commit/a7fde406edb50ace3c63d64d738abc047c0ae5d8)
  replaced the multi-member adapter with a buffered single-member loop
  for terminal zero padding. The change itself cites RFC 1952 for members.
  The session records the padding requirement and checks. I found no
  contemporaneous lookup proving that the RFC was opened for that edit.
  Accepting terminal zeroes is a compatibility policy.

### XZ envelope validation and extraction

- **2026-11-21.** Before [creating the separate validator](https://github.com/storytold/photocraft/commit/1006ed7fb40d0dab1078157d1c6a1856960f9e17),
  the session examined [lzma-rust2 0.23.0's XZ reader](https://docs.rs/crate/lzma-rust2/0.23.0/source/src/xz/reader.rs)
  and [XZ module](https://docs.rs/crate/lzma-rust2/0.23.0/source/src/xz.rs)
  for Index parsing, footer validation, Backward Size and exposed sizes.
  The first validator checked the footer and declared output size.
- **2026-11-21, later in the day.** The session inspected that pinned
  reader again and opened the [LZMA2 chunk format description](https://raw.githubusercontent.com/tukaani-project/xz/master/doc/lzma2-format.txt)
  before [adding the block walk and ordered Index comparison](https://github.com/storytold/photocraft/commit/42c2d79f7b313798d61629e431a722add195fe0d).
  The recorded URL used a moving branch. The implementation itself cites
  XZ section 4.3 for comparing size pairs with bounded memory. Subsequent
  changes checked [optional Block Header sizes](https://github.com/storytold/photocraft/commit/a1bf15b9e580d96e46c64bcd67acc9977adbfb37)
  and [filter property lengths](https://github.com/storytold/photocraft/commit/282f919054bf8a4344d7ff8aba991c937d605d24).
- **2026-11-24.** Comparing [PhotoCraft's validator](https://github.com/storytold/photocraft/blob/4b9913bb0d653882c8f37bf31f55b6f40afc890e/crates/io/src/xcf/transport/xz.rs)
  to the [shared validator](https://github.com/storytold/craft-libs/blob/f9a63fc4b70d02ce7a04bf8a9059ccaa6783df74/crates/xcf/src/transport/xz.rs)
  shows only imports, cancellation state and error propagation changed.
  The shared validator has Git blob `5289c02e0e617b273497b1089e1723e76f6372aa`
  both at extraction and at `e8cf2f33`. The outer transport module was
  adapted to the shared API and is not byte-identical.

## Historical wrapper references and dependency notices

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
constant-memory Index comparison. The superseded validator carried the same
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

The wrapper change set excludes the proposed boundary change for tiles stored
before their level table and the test specific to that change. It adds transport
handling and leaves the tile decoder and its existing tests as on the base branch.
The precision visitor in #3247 drops the historical framing change as well.
It takes the wrapper-only revision from [#3246](https://github.com/storytold/craft-libs/pull/3246)
and depends on the independent [#7169](https://github.com/storytold/craft-libs/pull/7169)
reader at `4128a394ff57`. The existing pixel decoder and the visitor both use
that reader's validated ranges. The visitor handles the empty-level sentinel
before requesting ranges. It has no separate pre-table boundary calculation.

This is an author decision to withdraw the disputed implementation. The exposure
record above remains part of the history. Review and acceptance of the independent
replacement belong to #7169. No maintainer approval is implied.

The independent tile framing and zlib work [merged in #7169](https://github.com/storytold/craft-libs/pull/7169).
See the [implementation record](clean-room/tile-decoding.md) for its scope.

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

The December 11, 2026 boundary and attachment checks use the same public
description of color, floating selections, hierarchies and levels. A grayscale
selection with alpha can target a channel or mask in an RGB image. The hierarchy
pointer list includes a zero terminator even when dummy levels are unused.
The 32-level scan limit is a reader policy. These checks use original synthetic
fixtures and do not rely on another reader's implementation.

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
Only `Xcf::parse_with_source_precision` accepts that version and code pair. It rejects the
unverified codes 175, 275, 375, 575 and 775, and rejects 675 in other
precision-bearing versions. It does not infer transfer from a numeric suffix.
The synthetic tests check this support boundary and do not establish file-format facts.

`SourceDrawable.precision` currently reports the image header's storage and
transfer metadata for every drawable, including masks and channels. The visitor
returns stored samples without applying a curve. Consumers must distinguish
image colour from mask/channel coverage by drawable context; the reported image
transfer is not evidence that a mask or channel needs that colour transform.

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
