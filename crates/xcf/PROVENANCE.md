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
| XZ | The documented PhotoCraft migration and XZ references below support the header, padding and Index checks. The validator compares ordered size pairs with blake3 1.8.7. lzma-rust2 0.23.0 decodes the data. |
| bzip2 | The bounded borrowed-input adapter uses crabz2 0.7.0. Its retry window is a resource policy. The package identity and licence are verified. Independent admission of the decoder's implementation history is still required. |

The four local registry archives matched their SHA-256 entries in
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

**Decision requested.** Review this exact std-only dependency under
[clean-room sections 1.4 and 1.5](https://github.com/storytold/craft-contrib/blob/main/standards/clean-room.md#1-where-knowledge-comes-from).
The publisher accounts and active graph support retaining the pin.
Independent admission remains with the maintainer. The separate limitation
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

The wrapper change set excludes the proposed boundary change for tiles stored
before their level table and the test specific to that change. It adds transport
handling and leaves the tile decoder and its existing tests as on the base branch.
This scope decision leaves the inherited tile-framing provenance question open.
Separately review that lineage under the repository clean-room standard using the
[public XCF format document](https://developer.gimp.org/core/standards/xcf/) and
independently sourced fixtures. See the
[format migration tracking issue](https://github.com/storytold/craft-libs/issues/778).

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
