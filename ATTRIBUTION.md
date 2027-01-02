# Attribution

## Scanner acquisition

The scanner originates in [PdfCraft's network-scan crate](https://github.com/storytold/pdfcraft/tree/f5dd690224a26786bbde196d8f03739c4460efca/crates/network-scan),
written by LevyBytes. The code is taken under MIT OR Apache-2.0, the same licence as this repository. Both licence texts are in [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE), which apply to the moved code, and the notice is retained in [NOTICE](NOTICE).

## Apple event handlers

`crates/appkit/src/apple_events.rs` and its `tests.rs` follow the structure of `fmv-macos-events` 0.2.0
(https://github.com/Quetzalcohuatl/fastmarkdownviewer), licensed MIT OR Apache-2.0 like this repository: the handler
class, its registration and removal, the descriptor walk and the descriptor helpers of the tests. The bookmark record
parser and the GetURL registration of that crate are not carried over. The crate is no longer a dependency of craft-platform.

## In-app agent window

`crates/agent` (`craft-agent`) is copied from FigCraft's in-app agent, storytold/figcraft
`crates/agent/src/{bridge,cli,lib,mcp_http,neutral,readonly,session,skills}.rs` and
`crates/ui-egui/src/chat.rs` at commit `f533b99c4247a59361053dc99c989ff48f6e2281`, by BFlat
(@bflatastic), Mochamad Aufa (@mad-af) and NetterSilver (@Silvertree2010), licensed MIT OR
Apache-2.0 like this repository. It was made generic over the app (the `AgentTools` and
`AgentContext` traits) and its panel rebuilt on craft-ui components.

## Font library data

`crates/font-marks` (`craft-font-marks`) takes the stored types, face identity and marks index from
FontCraft's library crate, storytold/fontcraft `crates/library/src/id.rs` and
`crates/library/src/marks/{data,ids,index}.rs` at commit
`edb80a5e25f00508b16aca0c1eed45003dd118c2`, by @aiongg and @bornmedia, licensed MIT OR Apache-2.0
like this repository. The reader and the matching to installed fonts are new.

## Barcode symbols

`crates/barcode` (`craft-barcode`) uses the unmodified
[`qrcodegen` 1.8.0](https://crates.io/crates/qrcodegen/1.8.0) dependency by Project Nayuki, licensed MIT, to build
QR Code symbols. Its Code 128 encoder is new code. The table of bar and space widths in
`crates/barcode/src/code128.rs` holds the symbology's published values (ISO/IEC 15417), taken from
Wikipedia's [Code 128 article](https://en.wikipedia.org/w/index.php?title=Code_128&oldid=1380899430).

## UFO filename comparison

`craft-font-source` uses the unmodified [`caseless` 0.2.2](https://crates.io/crates/caseless/0.2.2)
dependency by Simon Sapin, licensed MIT, including its Unicode 16.0 case-folding tables
(Unicode, Inc., Unicode-3.0). The [source and licence](https://github.com/unicode-rs/rust-caseless/tree/f77d542c5439252f75d8da2f0cb4a13d3a13c5ea)
and Unicode [terms of use](https://www.unicode.org/terms_of_use.html) accompany it.

## Open font file paths

`craft-font-catalog` uses the unmodified [`rustix` 1.1.6](https://crates.io/crates/rustix/1.1.6)
(Unix; Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT) and
[`winx` 0.36.4](https://crates.io/crates/winx/0.36.4) (Windows; Apache-2.0 WITH LLVM-exception)
dependencies by Dan Gohman and Jakub Konka.

## PPTX aspect-lock regression input

`crates/pptx/tests/fixtures/aspect-locks.pptx` is an original synthetic
fixture prepared for [DeckCraft #2385](https://github.com/storytold/deckcraft/issues/2385)
using DeckCraft Web 0.20.0, with two rectangles, two pictures sharing one
generated JPEG, and test-authored lock attributes. It is licensed MIT OR
Apache-2.0 with this repository. The fixture SHA-256 is
`eb76b6c2c6edb741e34e5709998d1d14f7d1efadf67ca741b1124ab1d606d165`.

## Vendored bzip2 decoder

`vendor/bzip2-rs` contains the production Rust modules and licence texts of
crates.io `bzip2-rs` 0.1.2, by Paolo Barbolini, licensed MIT OR Apache-2.0.
The source hashes, scope and local borrowed-slice adapter are recorded in
`vendor/bzip2-rs/upstream-source.json` and `vendor/bzip2-rs/README.craft.md`.

## Vendored bzip2 test inputs

`vendor/bzip2-rs/tests/fixtures/` contains original deterministic text, periodic
byte and repeated-byte streams, licensed MIT OR Apache-2.0. The directory README
records the complete Python standard-library generation recipe; `receipt.json`
records plaintext and compressed hashes. They replace references to upstream
sample files that are not bundled. No upstream samples were copied or fetched.

## Full-block bzip2 regression inputs

`crates/zip/tests/fixtures/bzip2/full-block-{1,9}.bz2` are original synthetic
byte streams, licensed MIT OR Apache-2.0 with this repository. The committed
`generate_fixtures.py` creates deterministic xorshift bytes from seed `0x2721`
and compresses them with Python's standard-library `bz2` at levels 1 and 9.
`reference-receipt.json` records compressed and plaintext SHA-256 hashes.
The input contains no documents, third-party assets or personal data.

Third-party assets bundled in this repository (fonts, icons, images, test data), each with its
author, source and license. Library code and original assets are under the repository license
(MIT OR Apache-2.0, see [NOTICE](NOTICE)).

| File | Author | Source | License |
|---|---|---|---|
| [XCF precision observations](crates/xcf/PROVENANCE.md) | PhotoCraft contributors | [GIMP 3.2.6 RGB and gray float fixtures in the PhotoCraft corpus](https://github.com/storytold/photocraft-corpus/blob/c08e9b5af6d2d222d8c76582e9549b434fd5932c/README.md#gimp-gimp-xcf-oracles) | MIT OR Apache-2.0 |
| `craft-xcf` dependency `crabz2` 0.7.0 (unmodified) | John Murray | [crates.io release](https://crates.io/crates/crabz2/0.7.0), [upstream](https://github.com/jwmurray/crabz2); package `LICENSE-MIT` checked | MIT; copyright notice in `NOTICE`, terms in `LICENSE-MIT` |
| `craft-xcf` and `craft-sbs` dependency `lzma-rust2` 0.23.0 (unmodified) | lzma-rust2 contributors | [crates.io release](https://crates.io/crates/lzma-rust2/0.23.0), [upstream](https://github.com/hasenbanck/lzma-rust2); package `LICENSE` checked | Apache-2.0; terms in `LICENSE-APACHE` |
| `crates/sbs/tests/data/` | craft-libs contributors; `solid.sbsar` and `separate.sbsar` are packed from the hand-written files in `package/` | this repository; made by `generate.sh` with 7-Zip 26.06 | MIT OR Apache-2.0 |
| `crates/gpu-wgpu/src/filters/*.wgsl` | MaterialCraft contributors | [MaterialCraft normalized grayscale kernels](https://github.com/storytold/materialcraft/tree/9f7f9f90359ac9ada68c570eee6f4a22ee81028f/crates/render/src/compute) | MIT OR Apache-2.0 |
| `licenses/jpeg-encoder-0.6.1/`, `crates/image-codecs/NOTICE` | jpeg-encoder contributors and the IJG, libjpeg-turbo and SIMD authors named in the retained notices | [jpeg-encoder 0.6.1](https://crates.io/crates/jpeg-encoder/0.6.1), used unmodified; source checksums in `SOURCE.json` | (MIT OR Apache-2.0) AND IJG |
| `crates/develop/src/sensor/spectral_table.rs` | LightCraft contributors, derived from rawtoaces-data (Academy Software Foundation): camera spectral sensitivities, training reflectances, model alias list and the CIE 1931 colour-matching functions it ships | [rawtoaces-data](https://github.com/AcademySoftwareFoundation/rawtoaces-data) v1.1.0, commit `5cfa53707b053594b2d0d48e8019fb56e6582d6c`; generated by [LightCraft](https://github.com/storytold/lightcraft/tree/61807a81bad3e06ee1cc67a71227599968e72b46/tools) `tools/spectral_camera_table.py` and moved from its `crates/raw/src/spectral_table.rs` | Apache-2.0; the colour-matching functions CC-BY-4.0 |
| `crates/smime/testdata/` | MailCraft contributors; RFC 9216 example certificates | [MailCraft at 240d1d42](https://github.com/UCS-Care-Group/mailcraft/tree/240d1d42fe394cf3274402b180663ba9b43ca180/crates/smime/testdata), restored unmodified; provenance in the directory README | MIT OR Apache-2.0 (source repository) |
| `licenses/dwg/acadrust-MPL-2.0.txt`, `licenses/dwg/acadrust-THIRD_PARTY_NOTICES.md` | `acadrust` contributors; ACadSharp authors for the noted ported routines | [acadrust 0.6.9](https://github.com/hakanaktt/acadrust), built unmodified from the [storytold fork at 468b9d8e](https://github.com/storytold/acadrust/tree/468b9d8e317755209020d5d3f2f1c8a76210c47f) as `craft-dwg`'s optional native dependency | MPL-2.0; embedded ACadSharp notice is MIT; see both retained files |
| `crates/cms/profiles/photocraft-coated-cmyk.icc` | PhotoCraft contributors; generated by `craft_cms::synth::coated_cmyk` | [PhotoCraft `crates/cms`](https://github.com/storytold/photocraft/tree/b3222ee8e7e6bcb4799c37f904c595f20f9baf5e/crates/cms) | CC0-1.0 |
| `crates/cms/profiles/craft-coated-fogra39.icc` | craft-libs contributors; generated by `crates/cms/tests/fogra39.rs` from the FOGRA39 data below | this repository | CC0-1.0 |
| `crates/ppt-binary/tests/fixtures/old-talk.pps` | DeckCraft contributors; a one-slide PowerPoint 97-2003 show built from records by `crates/ppt-binary/src/tests.rs` (`the_pps_fixture_is_a_built_presentation`, with `CRAFT_WRITE_PPT_FIXTURE=1`); no PowerPoint involved | [storytold/deckcraft#1137](https://github.com/storytold/deckcraft/pull/1137) | CC0-1.0 |
| `crates/font-store/index/sources.json` (unmodified) | craft-font-index contributors | [storytold/craft-font-index@96acbe2](https://github.com/storytold/craft-font-index/tree/96acbe21fe22804645b33ffeeb7e86f97a2d905a) | Apache-2.0 |
| `crates/font-store/index/indexes/google-fonts.json.gz` (unmodified) | craft-font-index contributors; generated from the METADATA.pb files of [google/fonts](https://github.com/google/fonts) at `45e3d5269e4a17d823f6d84470bc084dc5ae46f6` | [storytold/craft-font-index@96acbe2](https://github.com/storytold/craft-font-index/tree/96acbe21fe22804645b33ffeeb7e86f97a2d905a) | Apache-2.0 |
| `crates/font-store/index/indexes/noto.json.gz` (unmodified) | craft-font-index contributors; generated from [notofonts/notofonts.github.io](https://github.com/notofonts/notofonts.github.io) at `93fac8abebe6c7fed0c5b7d2456d8fa484fa146c` and [noto-cjk](https://github.com/notofonts/noto-cjk) releases | [storytold/craft-font-index@96acbe2](https://github.com/storytold/craft-font-index/tree/96acbe21fe22804645b33ffeeb7e86f97a2d905a) | Apache-2.0 |
| `crates/font-store/index/indexes/artcraft-fonts.json.gz` (unmodified) | craft-font-index contributors; generated from the family manifests of [storytold/craft-font-mirror](https://github.com/storytold/craft-font-mirror) at `fbb6cdb3a8f5a3fddc55c8dacdf0ff2a343ca5dd` | [storytold/craft-font-index@96acbe2](https://github.com/storytold/craft-font-index/tree/96acbe21fe22804645b33ffeeb7e86f97a2d905a) | Apache-2.0 |
| `crates/font-store/assets/font-index-ci-slh-dsa-sha2-128s.pub.pem`, `crates/font-store/assets/font-index-root-slh-dsa-sha2-128s.pub.pem` | craft-font-index maintainers; public keys made with OpenSSL 3.5.5 (`openssl genpkey -algorithm SLH-DSA-SHA2-128s`), the same files as `keys/` in storytold/craft-font-index | [storytold/craft-font-index#10](https://github.com/storytold/craft-font-index/pull/10) at `141666494ab32eeff6ca889c2b475e932e3f1b90` | Apache-2.0 |
| `crates/font-store/tests/it/vectors/slh-dsa-sha2-128s/` (`index-pin.json`, `index-pin.json.sig`, `test-key.pub.pem`; unmodified) | craft-font-index maintainers; a record signed by OpenSSL 3.5.5 with a published test key, as its README there describes | [storytold/craft-font-index `tests/vectors/slh-dsa-sha2-128s`](https://github.com/storytold/craft-font-index/tree/141666494ab32eeff6ca889c2b475e932e3f1b90/tests/vectors/slh-dsa-sha2-128s) | Apache-2.0 |
| `crates/font-store/tests/it/signed/` (records, envelopes, key list and public test keys) | craft-libs contributors; made by `make-fixtures.sh` in that folder with OpenSSL, from fresh test keys whose private halves are not kept | this repository | MIT OR Apache-2.0 |
| `crates/font-manager/tests/data/preview-vectors.json` (sample sentences) | Google Fonts `lang/` contributors; texts from the Universal Declaration of Human Rights via Eric Muller's UDHR in Unicode (translations' own terms not checked); the Iroha poem is public domain | [google/fonts `lang/`](https://github.com/google/fonts/tree/45e3d5269e4a17d823f6d84470bc084dc5ae46f6/lang) at `45e3d52` | Apache-2.0 |
| `crates/font-manager/src/panel/samples.rs` (the Gujarati `gu` sample sentence) | craft-libs contributors; an original sentence written for this table and chosen by a native Gujarati speaker, not taken from another text | this repository | MIT OR Apache-2.0 |
| `crates/cms/tests/data/FOGRA39.txt` (unmodified) | Fogra | [Fogra characterisation data](https://fogra.org/en/downloads/work-tools/characterisation-data), `FOGRA39_to_FOGRA60_v2.zip` | Fogra terms: free use and redistribution, unmodified, with Fogra identified as the source; "FOGRA39" identifies the reference data only and implies no certification, approval or endorsement by Fogra (full text in [NOTICE](NOTICE)) |
| `crates/cms/data/FOGRA51.txt`, `crates/cms/data/FOGRA52.txt` (unmodified) | Fogra | [Fogra characterisation data](https://fogra.org/en/downloads/work-tools/characterisation-data), `F51-52.zip` | Fogra terms: free use and redistribution, unmodified, with Fogra identified as the source; "FOGRA51" and "FOGRA52" identify the reference data only and imply no certification, approval or endorsement by Fogra (full text in [NOTICE](NOTICE)) |
| `vendor/linesweeper/tests/regression/`, `vendor/linesweeper/proptest-regressions/`, the `.snap` files under `vendor/linesweeper/src/` and the path data in `vendor/linesweeper/benches/painted_dreams.rs` (all unmodified; hashes in `vendor/linesweeper/SOURCE.json`) | As published in the package, whose manifest names Joe Neeman as author and records no other source | [linesweeper 0.5.0](https://crates.io/crates/linesweeper/0.5.0) | MIT OR Apache-2.0 (the package's `license` field) |
| `crates/i18n/data/collation.postcard` | Unicode, Inc. (ICU 78.1 collation data, CLDR 48.2.1); generated by `crates/i18n/data/generate-collation.sh` | [ICU](https://github.com/unicode-org/icu/releases/tag/release-78.1rc) | Unicode-3.0 |
| `crates/i18n/data/numbers.postcard` | Unicode, Inc. (CLDR 48.2.1 decimal symbols, digits and plural rules); generated by `crates/i18n/data/generate.sh` with `icu4x-datagen` 2.3.0 | [CLDR 48.2.1](https://cldr.unicode.org/) | Unicode-3.0 |
| `crates/i18n/data/dates.postcard` | Unicode, Inc. (CLDR 48.2.1 Gregorian date and time patterns, month and weekday names, week data); generated by `crates/i18n/data/generate.sh` with `icu4x-datagen` 2.3.0 | [CLDR 48.2.1](https://cldr.unicode.org/) | Unicode-3.0 |
| `crates/proof/data/en-words.dic` | Grady Ward (Moby Hyphenator II word list); break points dropped by craft-proof contributors with `crates/proof/examples/en_words.rs` | [Project Gutenberg eBook #3204](https://www.gutenberg.org/ebooks/3204), via craft-i18n `language-data/en-us/en-us.dic` | Public domain |
| `crates/proof/data/en-extra.txt` | WordCraft contributors (original list, no other dictionary copied) | craft-i18n `language-data/en-us/en-extra.txt` | MIT OR Apache-2.0 |
| Word-break dictionaries and LSTM models embedded through `icu_segmenter_data` (optional `craft-text` features `thai`, `lao`, `khmer`, `burmese`) | Unicode, Inc. and ICU4X contributors | [ICU4X](https://github.com/unicode-org/icu4x) | Unicode-3.0 |
| MikkTSpace tangent generation compiled in through `mikktspace` (`craft-mesh-ops`) | Benjamin Wasty, David Harvey-Macaulay and Layl Bongers; translated from the C original by Morten S. Mikkelsen | [mikktspace 0.3.0](https://crates.io/crates/mikktspace/0.3.0), [gltf-rs/mikktspace](https://github.com/gltf-rs/mikktspace) | MIT OR Apache-2.0 (the package's `license` field); its `src/generated.rs` also carries the C original's 2011 notice, reproduced in [`crates/mesh-ops/ATTRIBUTION.md`](crates/mesh-ops/ATTRIBUTION.md) |
| Windows Job Object process cleanup compiled in through `process-wrap` (`craft-testkit`, Windows only) | Félix Saparelli and the process-wrap contributors | [process-wrap 11.0.0](https://crates.io/crates/process-wrap/11.0.0), [watchexec/process-wrap](https://github.com/watchexec/process-wrap), used unmodified; notice in [NOTICE](NOTICE) | Apache-2.0 OR MIT (the package's `license` field) |
| `crates/ui/tests/fonts/NotoSansArabic-test.ttf` (subset to the test strings, default weight set to 100, width axis dropped) | The Noto Project Authors | [google/fonts@7085eb8 `ofl/notosansarabic`](https://github.com/google/fonts/tree/7085eb89a950e85db5b166b7a58d414544b4140c/ofl/notosansarabic), via craft-fonts | OFL-1.1 (`licenses/ui-test-fonts/OFL-NotoSansArabic.txt`) |
| `crates/ui/tests/fonts/NotoSansCJKsc-test.otf` (subset to the test strings) | The Noto Project Authors (Adobe, Google) | [notofonts/noto-cjk@f8d1575 `Sans/OTF/SimplifiedChinese`](https://github.com/notofonts/noto-cjk/tree/f8d157532fbfaeda587e826d4cd5b21a49186f7c/Sans/OTF/SimplifiedChinese), via craft-fonts | OFL-1.1 (`licenses/ui-test-fonts/OFL-NotoSansCJK.txt`) |
| `crates/imaging/tests/fonts/NotoSansArabic-digits.ttf` (instance at weight 400 and width 100, subset to the Arabic-Indic digits and separators U+0660–U+066C) | The Noto Project Authors | [google/fonts@7085eb8 `ofl/notosansarabic`](https://github.com/google/fonts/tree/7085eb89a950e85db5b166b7a58d414544b4140c/ofl/notosansarabic), via craft-fonts | OFL-1.1 (`licenses/ui-test-fonts/OFL-NotoSansArabic.txt`) |
| `crates/crw/tests/samples.json` (manifest only; the 11 raw files are not bundled, `scripts/fetch-crw-samples.py` downloads them outside the checkout) | The photographers who contributed each file to raw.pixls.us (Canon EOS D30, D60, 10D ×3, 300D ×2, Digital Rebel, PowerShot G1, G5, G6) | [raw.pixls.us](https://raw.pixls.us/), each file's `getfile.php` URL and SHA-256 in the manifest | CC0-1.0 (as published by raw.pixls.us for each file) |
| `crates/crw/src/tables.rs`, `crates/crw/clean-room/logs/table_sel*.json` | craft-crw contributors (derived in LightCraft, 2026-10, by known-plaintext alignment of the sample files' entropy streams; `crates/crw/clean-room/02-crw-format.md`) | this repository | MIT OR Apache-2.0 |
| `crates/crw/clean-room/logs/private-corpus.tsv` (file names, sizes and SHA-256 of the maintainer's own EOS D60 files; no image content) | craft-crw contributors (LightCraft derivation record) | this repository | MIT OR Apache-2.0 |
| `crates/prc/src/acof/table.rs` (the rows of the PRC `Double` prefix-code table, reformatted as Rust tuples) | Kristof Ralovich (prc-rs); the table is defined by ISO 14739-1 | [ralovich/prc-rs@287b671](https://github.com/ralovich/prc-rs/blob/287b671bb5b31b05efb5ec1b98f7c359b9e4dd7d/src/double.rs), through [PdfCraft `crates/prc`](https://github.com/storytold/pdfcraft/tree/80e26e674d1aa33078e83c8139875047f3289eb6/crates/prc) | MIT (`licenses/prc-rs/LICENSE.txt`; the notice is also in the file header) |
| `crates/math/tests/corpus/equations.tsv`, `crates/math/tests/corpus/latex.tsv` (unmodified) | shuff57 (equaSHion) | [storytold/craft-libs#29](https://github.com/storytold/craft-libs/pull/29) at `7a6ef6b9`, `corpus/` | MIT OR Apache-2.0 |
| `crates/math/tests/corpus/omml/*.xml` (unmodified) | WordCraft and DeckCraft contributors, collected by shuff57 (equaSHion) | [storytold/craft-libs#29](https://github.com/storytold/craft-libs/pull/29) at `7a6ef6b9`, `corpus/omml/` | MIT OR Apache-2.0 |
| `crates/font-subset/tests/data/{abeezee,abel,bbhbartle,librefranklin,orbitron,sarabun}/` (unmodified; each with its `OFL.txt`) | The ABeeZee, Abel, BBH, Libre Franklin, Orbitron and Sarabun Project Authors | [google/fonts@e7db6ca `ofl/`](https://github.com/google/fonts/tree/e7db6ca/ofl) | OFL-1.1 |
| `crates/font-subset/tests/data/ubuntu/Ubuntu-Regular.ttf` (unmodified; with `LICENCE.txt`) | Canonical Ltd. (Dalton Maag) | [google/fonts@e7db6ca `ufl/ubuntu`](https://github.com/google/fonts/tree/e7db6ca/ufl/ubuntu) | Ubuntu-font-1.0 |
| `crates/font-subset/tests/data/notosanscjk/NotoSansCJKsc-test.otf` (subset to the test strings; with `OFL.txt`) | The Noto Project Authors (Adobe, Google) | [notofonts/noto-cjk@f8d1575 `Sans/OTF/SimplifiedChinese`](https://github.com/notofonts/noto-cjk/tree/f8d157532fbfaeda587e826d4cd5b21a49186f7c/Sans/OTF/SimplifiedChinese), via storytold/font-preview-service | OFL-1.1 |
| `crates/ui-contract/fonts/inter/Inter-Regular.ttf`, `crates/ui-contract/fonts/inter/Inter-SemiBold.ttf` (subset to 1,298 Latin, Greek, and Cyrillic codepoints with `fontTools` 4.62.1: `hinting=True`, `notdef_outline=True`, `layout_features=["*"]`, `name_IDs=["*"]`, `glyph_names=False`) | The Inter Project Authors | `storytold/craft-fonts` (`fonts/inter/Inter-Regular.ttf` sha256 `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82`, `fonts/inter/Inter-SemiBold.ttf` sha256 `78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3`, Inter 4.001 `git-9221beed3`) | OFL-1.1 (`crates/ui-contract/fonts/inter/OFL.txt`) |
| `crates/theme/themes/solarized-light.json` (Solarized Light; the palette's hex values, assigned to theme seeds and pins by craft-libs contributors: base3 and base2 backgrounds, base02 text, base1 control edges, the accent colours as seeds; light mode only; no other file content taken) | Ethan Schoonover | [altercation/solarized@62f656a `README.md`](https://github.com/altercation/solarized/blob/62f656a02f93c5190a8753159e34b385588d5ff3/README.md), the palette table | MIT (`LICENSE` at that commit, "Copyright (c) 2011 Ethan Schoonover", retained in `licenses/solarized/LICENSE.txt`) |
| `crates/theme/themes/tokyo-night.json` (Tokyo Night; the palette's hex values, assigned to theme seeds and pins by craft-libs contributors; dark mode from Tokyo Night (the darker "Night" background, not Storm), light mode from Tokyo Night Light; no other file content taken) | Enkia | [enkia/tokyo-night-vscode-theme@7c0f11e](https://github.com/enkia/tokyo-night-vscode-theme/tree/7c0f11eaef322f293621ca7befe462214b7ea468): the `README.md` "Color Palette" tables, and for the UI backgrounds, borders and placeholder grey the `colors` of `themes/tokyo-night-color-theme.json` and `themes/tokyo-night-light-color-theme.json` | MIT (`LICENSE.txt` at that commit, "Copyright (c) 2018-present Enkia", retained in `licenses/tokyo-night/LICENSE.txt`) |
| `crates/theme/themes/nord.json` (Nord; the palette's hex values, assigned to theme seeds and pins by craft-libs contributors: Polar Night backgrounds, fills and lines (nord0 to nord3, nord1 also the neutral seed), nord6 for the close button's text, Frost nord8 as the accent seed and pin (its soft and border pins are nord8 with alpha `2e` and `78` added), Frost nord9 as the info seed, Aurora nord11, nord13 and nord14 as the bad, warn and good seeds (nord11 also the close button's hover); dark mode only; no other file content taken. Not palette values: the three text pins, `text.normal` `#f8f9fb` (a step brighter than nord6, which is only 6.40:1 on the pressed fill nord3), `text.muted` `#dfe2e6` and `text.faint` `#c7cbd2`, chosen by craft-libs contributors so faint text keeps 4.5:1 on every fill and muted text 1.25 times faint's contrast) | Sven Greb | [nordtheme/nord@1cef716 `src/nord.css`](https://github.com/nordtheme/nord/blob/1cef71605416a222e57225b544540ce0fcec18d4/src/nord.css), `--nord0` to `--nord15` | MIT (`license` at that commit, "Copyright (c) 2016-present Sven Greb", retained in `licenses/nord/LICENSE.txt`) |
| `crates/theme/themes/one-dark.json` (One Dark; colours assigned to theme seeds and pins by craft-libs contributors; upstream defines them as `hsl()` values and LESS `lighten`/`darken` steps, which we evaluated to hex: the syntax hues and the syntax background as written; the UI colours from the One Dark syntax background (`@syntax-background-color` is `@syntax-bg`, `hsl(220, 13%, 18%)`, per `syntax-variables.less`), so hue 220 and saturation 13 % with lightness 15 %, 22 %, 24 %, 26 % and 12 %, the border at 10.8 %, text 66 % and 86 %; three pins are not upstream values: `accent.soft` and `accent.border` are the blue syntax hue `#61afef` with alpha added (`2e` and `78`), and `text.muted` `#b2b9c5` was chosen by craft-libs contributors between mono-1 (`#abb2bf`) and `text.normal` (`#d7dae0`) so faint, muted and normal text stay three distinct levels; dark mode only; no other file content taken) | GitHub Inc. (Atom) | [atom/atom@1c3bd35](https://github.com/atom/atom/tree/1c3bd35ce238dc0491def9e1780d04748d8e18af/packages): `packages/one-dark-syntax/styles/colors.less`, `syntax-variables.less` and `packages/one-dark-ui/styles/ui-variables.less`, `ui-variables-custom.less` | MIT (`packages/one-dark-ui/LICENSE.md` and `packages/one-dark-syntax/LICENSE.md` at that commit, "Copyright (c) 2014 GitHub Inc." and "Copyright (c) 2016 GitHub Inc.", retained in `licenses/one-dark/one-dark-ui-LICENSE.txt` and `licenses/one-dark/one-dark-syntax-LICENSE.txt`) |
| `crates/theme/themes/gruvbox.json` (Gruvbox; the palette's hex values, assigned to theme seeds and pins by craft-libs contributors; every opaque seed and pin is a palette value: dark mode from the tones and bright accents Gruvbox uses on a dark background, with the neutral red (#cc241d) for the close-button hover, light mode from the tones and faded accents it uses on a light background; `accent.border` and `accent.soft` are the accent blue with an alpha added by craft-libs (0x78 and 0x2e); no other file content taken) | Pavel Pertsev (morhetz) | [morhetz/gruvbox@ef8864b `colors/gruvbox.vim`](https://github.com/morhetz/gruvbox/blob/ef8864bb42bf244f0295d1c5a403b27e3d139695/colors/gruvbox.vim), the palette table (`s:gb`) | MIT, as declared in the README ("MIT/X11") and `package.json` (`"license": "MIT"`) at that commit; upstream ships no LICENSE file, so `licenses/gruvbox/LICENSE.txt` holds the standard MIT text with "Copyright (c) Pavel Pertsev" (author per `package.json`) and no year, as upstream gives none |

Original assets are covered by the repository licence.

The generated craft-print acceptance PDFs are original work by craft-libs contributors, under
MIT OR Apache-2.0. [The generator](crates/print/examples/print_acceptance/fixture.rs) draws
numbered sheets and a synthetic checkerboard without bundling an image or font.

## Assets embedded by the optional PDF writer

Krilla 0.8.2 bundles the following Compact ICC Profiles by Clinton Ingram, under CC0-1.0.
The immutable source revision is `3ffdf0588cf98050aad6edba51ca70162e1fb5b5`, recorded by the
registry package's `.cargo_vcs_info.json`. These are the same dependency profiles already
used by the apps' Krilla exporters. The local backend snapshot retains these four profiles; the optional writer adds no font binaries.
The profile licence is retained in `licenses/pdf-writer/LICENSE-ICC.txt`.

| Crate / file | Author | Source | Licence | SHA-256 | Use |
| --- | --- | --- | --- | --- | --- |
| `krilla 0.8.2 / icc/sGrey-v2-magic.icc` | Clinton Ingram | https://github.com/LaurenzV/krilla/blob/3ffdf0588cf98050aad6edba51ca70162e1fb5b5/crates/krilla/icc/sGrey-v2-magic.icc | CC0-1.0 | `4110169287e5f1b5149ca9f1da1814d32943905bba8030e849d1a3b729a19481` | PDF writer colour profiles |
| `krilla 0.8.2 / icc/sGrey-v4.icc` | Clinton Ingram | https://github.com/LaurenzV/krilla/blob/3ffdf0588cf98050aad6edba51ca70162e1fb5b5/crates/krilla/icc/sGrey-v4.icc | CC0-1.0 | `00c0f94e09127520a17dc0e1d9264b5702081d96dbdb1549ee88e3631ce42a9d` | PDF writer colour profiles |
| `krilla 0.8.2 / icc/sRGB-v2-magic.icc` | Clinton Ingram | https://github.com/LaurenzV/krilla/blob/3ffdf0588cf98050aad6edba51ca70162e1fb5b5/crates/krilla/icc/sRGB-v2-magic.icc | CC0-1.0 | `af4efe28f6d311799865f325ba39184a2e978b113ca74124d60af7de22b105f4` | PDF writer colour profiles |
| `krilla 0.8.2 / icc/sRGB-v4.icc` | Clinton Ingram | https://github.com/LaurenzV/krilla/blob/3ffdf0588cf98050aad6edba51ca70162e1fb5b5/crates/krilla/icc/sRGB-v4.icc | CC0-1.0 | `c56e1685d888f5edb92fe07f2750f387f8fe8e91b32ff8fb0b56bfbbb9458353` | PDF writer colour profiles |

The four Krilla ICC entries above are also stored unchanged in `vendor/krilla/icc`.
The vendored source patches are in `vendor/krilla/patches`, described in `vendor/krilla/README.craft.md`; per-file hashes are in `vendor/krilla/SOURCE.json`.

## Assets retained with the optional PDF reader

The shared reader centralizes the five patched Hayro source trees from PdfCraft and the
patched crates.io `hayro-postscript` 0.1.0 scanner, which bundles no assets.
The standard-14 fonts, CMYK profile and generated metrics listed below remain byte-identical
in `vendor/hayro-interpret`, and the CMaps in `vendor/hayro-cmap/assets`; no application
document fonts are added. The removed upstream LAB.icc profile is not restored. Source hashes
and the exact transfer revision are recorded in each vendored crate's SOURCE.json.

| Crate / file | Author | Source | Licence | SHA-256 | Use |
| --- | --- | --- | --- | --- | --- |
| `hayro-interpret 0.7.0 / assets/FoxitDingbats.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitDingbats.pfb | BSD-3-Clause | `845c752392b6c914fb989c75a08b7792b88f542d2499042ef2889f8c814a16ed` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitFixed.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitFixed.pfb | BSD-3-Clause | `b6c8fe53f134b8b6d4578cd2d544df4cee9624c4efa8d51a560fb40ea296101b` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitFixedBold.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitFixedBold.pfb | BSD-3-Clause | `f1b7159702973f54fc86254ea38bcf3712b2a736eb3a0995751e9f4bb45ad603` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitFixedBoldItalic.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitFixedBoldItalic.pfb | BSD-3-Clause | `8a000945843bd31add06aee63bf9fd41b7578b4f3242a4b7cd46349ad9d24d4d` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitFixedItalic.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitFixedItalic.pfb | BSD-3-Clause | `5007faf8320fa1fcc08b8894b356ad976f60b992ba29ee5272578bbdebaf3876` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSans.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSans.pfb | BSD-3-Clause | `a02339e95d20db14cbdfc1c6baf359cd36a091d5434925c3a4040f60e1a1af9e` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSansBold.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSansBold.pfb | BSD-3-Clause | `7bdfa36de1d5757dcfaf8b8a4be95c6e41c40fa70dbed9d78bf979a7b9959054` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSansBoldItalic.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSansBoldItalic.pfb | BSD-3-Clause | `555ce45924338e2e4b32821910221ce85da691fd59a9723c4c971a7c5627fc8b` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSansItalic.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSansItalic.pfb | BSD-3-Clause | `7751cbefeda351708dae8c4a88db043411bc39ab2ae2097685da845d4d16f307` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSerif.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSerif.pfb | BSD-3-Clause | `4f57d2b9d884af8f907bf22df6019b52d86cbf6214fdbd02b1ae05472a543f35` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSerifBold.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSerifBold.pfb | BSD-3-Clause | `0bdf4b04e964139818d51eda03d566ba999fc3ba2421b1c6c51f9dc969022e80` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSerifBoldItalic.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSerifBoldItalic.pfb | BSD-3-Clause | `a406cac82583bf98175cb62c87ed5e95c45fbb34eece63a10b0a13e793cb2e10` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSerifItalic.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSerifItalic.pfb | BSD-3-Clause | `610ae0687198045c4db5d1a6650fd5e92536631706382eb8b72e38df578d0ae9` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/FoxitSymbol.pfb` | Foxit Software Inc. / PDFium Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/FoxitSymbol.pfb | BSD-3-Clause | `47967d055530e7357088a08403115425643ec2cdfd6201ba8af0fbd7116c1539` | Renders non-embedded standard-14 fonts (pinned hayro-interpret) |
| `hayro-interpret 0.7.0 / assets/CGATS001Compat-v2-micro.icc` | Clinton Ingram (saucecontrol/Compact-ICC-Profiles) | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/assets/CGATS001Compat-v2-micro.icc | CC0-1.0 | `73e1ba37d2bad5bab2a964f40a9eed96209666efc067c3322626214bbef234a0` | Default CMYK colour conversion (pinned hayro-interpret) |
| `hayro-cmap 0.1.0 / assets/cmaps.brotli` | Adobe | https://github.com/storytold/pdfcraft/blob/a2ec27b4775f53c40cad3456936d9406611e3a8d/vendor/hayro-cmap/assets/cmaps.brotli | BSD-3-Clause | `ddf37af521d904d5646c2fc37b2b7e912dc1b56f0d210190b61f598154758e46` | Character-code mapping tables required to read CJK PDFs. Non-visual dependency data; existing embedding unchanged |
| `hayro-interpret 0.7.0 / src/font/generated/metrics.rs` | Adobe (Core 14 AFM metrics, PDF specification encodings); tables by The Hayro Authors | https://github.com/storytold/pdfcraft/blob/7437bde378f43856eada40af25b983812e615e8a/vendor/hayro-interpret/src/font/generated/metrics.rs | MIT OR Apache-2.0 | `2ec9e608573eda459de1e1d9bda3bb494315e36bee885acc88912a11fe0caa41` | Glyph widths and encodings for non-embedded standard fonts. Non-visual dependency data; existing embedding unchanged |
| `crates/audio/src/ac3/golden_frames.bin` | FilmCraft contributors (original work: 12 AC-3 and E-AC-3 syncframes that ffmpeg's `ac3` and `eac3` encoders made from tones and seeded noise synthesised by ffmpeg's lavfi generators; no third-party or recorded audio) | [FilmCraft `crates/ac3`](https://github.com/storytold/filmcraft/tree/1c9c2e82/crates/ac3/src) | MIT OR Apache-2.0 |
| `crates/audio/tests/fixtures/` (except `speech-guitar.flac` and `speech-guitar.py`, next row) | SoundCraft and craft-libs contributors (original work: 0.1 s test tones from ffmpeg's `sine` generator and hand-built silent MPEG frames; no third-party or recorded audio; commands in `crates/audio/tests/fixtures/README.md`) | [SoundCraft `crates/audio-io/tests/fixtures`](https://github.com/storytold/soundcraft/tree/e86d09a/crates/audio-io/tests/fixtures); `tone.mov`, `tone.mka`, `tone.opus`, `tone.ac3` and `tone.eac3` made in this repository | MIT OR Apache-2.0 |
| `crates/audio/tests/fixtures/speech-guitar.flac` and `crates/audio/tests/fixtures/speech-guitar.py` | craft-libs contributors (original work: the script, and two seconds of a formant-synthesised voice over a Karplus-Strong guitar, 44.1 kHz 16-bit stereo, generated by the script with no recording and no third-party audio, then compressed with the reference `flac` 1.5.0 tool; commands in `crates/audio/tests/fixtures/README.md`) | this repository | MIT OR Apache-2.0 |
| `crates/image-codecs/src/codecs/xpm/x11_colors.rs` | X.Org Foundation and X11 contributors (X11 `rgb.txt` colour names and values, normalised into a lookup table) | <https://cgit.freedesktop.org/xorg/app/rgb/tree/rgb.txt>, via [PhotoCraft `crates/codecs`](https://github.com/storytold/photocraft/tree/5000240c6/crates/codecs/src/codecs/xpm) | MIT (X.Org app/rgb) |
| `crates/raster-codecs/src/xpm/x11_colors.rs` | X.Org Foundation and X11 contributors (X11 `rgb.txt` colour names and values, normalised into a lookup table) | <https://cgit.freedesktop.org/xorg/app/rgb/tree/rgb.txt>, via [PhotoCraft `crates/codecs`](https://github.com/storytold/photocraft/tree/63b641b55e54bf8f5c83efd977fdb16a2c255431/crates/codecs/src/codecs/xpm) | MIT (X.Org app/rgb) |
| `crates/psd/tests/fixtures/atn/*.atn` (seven synthetic action sets, encoded field by field; `crates/psd/tests/fixtures/atn/README.md`) | PhotoCraft contributors | [PhotoCraft `crates/psd/tests/fixtures/atn`](https://github.com/storytold/photocraft/tree/63b641b55e54bf8f5c83efd977fdb16a2c255431/crates/psd/tests/fixtures/atn) | MIT OR Apache-2.0 |
| `crates/lottie/tests/fixtures/` | EffectCraft contributors (original work: four hand-written Lottie JSON documents, written from the public Lottie format description; not exported from any Adobe product or third-party file) | [EffectCraft `crates/lottie/tests/fixtures`](https://github.com/storytold/effectcraft/tree/e18f48fb/crates/lottie/tests/fixtures) | MIT OR Apache-2.0 |
| `crates/i18n-build/tests/fixture/` | craft-libs contributors (original work: nine hand-written catalogs of a few common interface words, in craft-i18n's catalog format; not copied from craft-i18n or any app) | this repository | MIT OR Apache-2.0 |
| `crates/pkcs7/tests/data/` | PdfCraft contributors (original work: throw-away test keys and certificates made with OpenSSL 3 for these tests, as seven PKCS #12 files with the password `test` and two PEM certificates; they protect nothing; commands in `crates/pkcs7/tests/data/README.md`) | [PdfCraft `crates/sign/tests/data`](https://github.com/storytold/pdfcraft/tree/1d7a9f9f/crates/sign/tests/data) | MIT OR Apache-2.0 |
| `crates/affinity/tests/support/corpus.tsv`, `crates/affinity/tests/support/affinity3-signatures.txt` (manifest and measured signatures only; the 113 files, 90 of them documents, are not bundled, `scripts/fetch-affinity-corpus.sh` downloads them outside the checkout) | The authors of each document: samuel-etver (vector-art), satoshoe-dev (affinity-samples), Seth A. Robinson (Patchy fixtures), Nick Beeuwsaert (AFDesignLoad), Jeremy Cantu (Branding), eviltwo (AssetStoreTemplate), Square (leakcanary) | each file's pinned upstream URL and SHA-256 in the manifest; every name from [VectorCraft `xtask/src/affinity_corpus.rs`](https://github.com/storytold/vectorcraft/blob/bada8e17103db9917de44e40a1cead5a7fc71c3c/xtask/src/affinity_corpus.rs) and [PhotoCraft `xtask/affinity-corpus.sha256`](https://github.com/storytold/photocraft/blob/629751503165118d5fec5f70e64fe2d6592f7b53/xtask/affinity-corpus.sha256) | CC0-1.0, MIT or Apache-2.0 (per file, in the manifest) |
| `crates/raw/docs/coverage/adobe-cameras.tsv` | Facts (maker, model, extension, profile, minimum Camera Raw version) parsed by LightCraft contributors from Adobe's published list | [Adobe Camera Raw supported cameras](https://helpx.adobe.com/camera-raw/desktop/dng-and-file-formats/camera-raw-plug-supported-cameras.html), Wayback capture 20261003133011; moved from [LightCraft `docs/raw`](https://github.com/storytold/lightcraft/tree/5ff567a4a2e067bef1b6bce152c11e7f727ccbaf/docs/raw) | Facts, not copyrightable expression; the file is MIT OR Apache-2.0 |
| `crates/raw/docs/coverage/{coverage,coverage-sweep,evidence,usage-weights}.tsv`, `coverage.py` | LightCraft contributors | [LightCraft `docs/raw`](https://github.com/storytold/lightcraft/tree/5ff567a4a2e067bef1b6bce152c11e7f727ccbaf/docs/raw); lossless ORF evidence and classification from [LightCraft #3964](https://github.com/storytold/lightcraft/pull/3964), revision `225282d856868c4cb9063c72dd331c5bbcdadd1e` | MIT OR Apache-2.0 |
| `crates/raw/tests/orf_corpus.rs` (input hashes and sensor references for 27 external samples) | The photographers who contributed each file to raw.pixls.us. LightCraft contributors recorded the hashes; bd78 recorded the four 14-bit ones in LightCraft #3949. | LightCraft's corpus downloader retrieves and verifies each file outside this repository. Source URLs and hashes are in [LightCraft's pinned raw sample manifest](https://github.com/storytold/lightcraft/blob/225282d856868c4cb9063c72dd331c5bbcdadd1e/xtask/src/raw_samples.rs) and, for the four 14-bit files, [LightCraft #3949's manifest](https://github.com/bd78/lightcraft/blob/0a20c096bc7654c1c15da5de7bf5227a0d146506/xtask/src/raw_samples.rs). | CC0-1.0 (sample files, as recorded in the pinned manifest) |
| `crates/raw/docs/raf-corpus.sha256` (hashes only; the files are not bundled) | The photographers who contributed each file to raw.pixls.us | [raw.pixls.us](https://raw.pixls.us/) | CC0-1.0 |
| `crates/drawingml/src/preset_text.txt` | DeckCraft contributors (Nikita Rakitin); generated by `crates/drawingml/tests/fixtures/make_preset_guides.py` from the guide formulas of ECMA-376 Part 1 `presetShapeDefinitions.xml` | [storytold/deckcraft#650](https://github.com/storytold/deckcraft/pull/650) | MIT OR Apache-2.0 (the formulas are the format's definition in ECMA-376) |
| `crates/drawingml/tests/fixtures/preset_table.txt` | DeckCraft contributors (Nikita Rakitin); generated by `crates/drawingml/tests/fixtures/make_preset_table.py` from ECMA-376 Part 1 `presetShapeDefinitions.xml` | [storytold/deckcraft#650](https://github.com/storytold/deckcraft/pull/650) | MIT OR Apache-2.0 (the formulas are the format's definition in ECMA-376) |
| `crates/tablet/src/xi.rs`, `crates/tablet/src/x11.rs` (adapted: reduced to pressure, events keyed by `sourceid`) | PhotoCraft contributors; TextureCraft contributors | [PhotoCraft `crates/tablet`](https://github.com/storytold/photocraft/tree/b609bc7d3c6bae486d80a21bfb32d25c990bd954/crates/tablet/src) at `b609bc7`, via [storytold/texturecraft#818](https://github.com/storytold/texturecraft/pull/818) | MIT OR Apache-2.0 |
| `crates/wayland/src/tablet.rs` (the fallback crosshair cursor, rewritten: drawn straight into `wl_shm` ARGB8888) | PhotoCraft contributors (mqf080-bit) | [storytold/photocraft#12133](https://github.com/storytold/photocraft/pull/12133) at `7583f7d77994c5c19e1912317c1054ed3e5c0bab`, `crates/tablet/src/wl.rs` `crosshair` | MIT OR Apache-2.0 |

### Hungarian proofing regression data

`crates/proof/tests/data/hu/` contains 69 small test rows for the synthetic
pack defined in `crates/proof/tests/hungarian.rs`, not bundled dictionaries.
Commit `07011ab66cac4563eddc04dab390a85ee21548e5` replaced the larger recorded
corpus from DesignCraft #1484, prepared by Veress Róbert (macrobi) with AI
assistance and human DTP review. Eight current word/value pairs also appear in
that earlier corpus; the [fixture README](crates/proof/tests/data/hu/README.md)
and [source record](crates/proof/tests/data/hu/sources.json) describe the
overlap and the test inputs.

The larger external corpus is not part of the current test inputs. Its
proposed oracle validation is pending policy approval. The adjacent source
credits and MPL-2.0 (Magyar Ispell) and MPL-1.1 (Huhyphn) texts are retained
for that historical/proposed work. Production Hungarian data comes separately
from the pinned hu Language pack in craft-i18n, with that pack's own source and
licence notices.

## Test program and oracle helpers

The `craft-testkit` oracle lookup and probe adapt source from FilmCraft's
`crates/testkit/src/oracle.rs` and `crates/testkit/src/lib.rs` at
`e4ab3c6a99c355290ad536d012421e06ed33e11b`, PdfCraft's
`crates/oracle/src/lib.rs` at `eead45410575e6bc69e887d744387af6a1555f35`,
and this repository's PDF and media test helpers at
`75a654f4f83d0aa0a825c767fc498d43dde1b840`.

The binary lookup and its integration tests draw on source from SoundCraft,
VectorCraft, TextureCraft and FilmCraft. The [Testkit origin tables](crates/testkit/README.md#origin)
identify the source files, immutable revisions and which behavior or tests came
from each. The source workspaces declare MIT OR Apache-2.0. Testkit locates
external oracle executables at runtime.

## Binary Apple property lists

`crates/plist` is extracted from `storytold/craft-anything` (`crates/formats/src/plist.rs` and checked byte reads), at source main `88d1d9cac852aec1c7fd97886db451e005e49d2a`. MIT OR Apache-2.0; source license texts are retained in the crate. Primary import Git authors preserve Brandon Thomas, BFlat, RRFZ and Afloat. Regression imports preserve BFlat. XML, JSON projection, calendar formatting and app policy were not imported into the public API.

`crates/tga/src/metadata_tests.rs` and metadata-boundary helpers in `crates/tga/src/lib.rs` are adapted from nuclearspike's FilmCraft #1932 at `e7842f76f887005c460c64a8ab51d59d086e6f27` (MIT OR Apache-2.0). Synthetic fixtures are original contributor test data; primary Git author retained.
The XML reader in `crates/plist/src/xml.rs` and its base64 compatibility helper are ported from Craft Anything `8f3b775157d331dd31cfa4da911e26d8856b8c77` (same MIT OR Apache-2.0 source licenses). Brandon Thomas is the primary import author; retained hardening credits include Afloat, BFlat, Rahul, RRFZ and NetterSilver. The finite-real fix preserves gmrmad1 as author from Craft Anything #1905 (`d85e104f`); quoted-attribute/line-ending regressions preserve RRFZ. Bounds/adaptation and bounded entity scanning are subsequent Dylan M. Taylor changes. App-specific JSON projections and keyed-archive interpretation remain outside this crate.

## Score serializers

`crates/score` extracts SoundCraft MusicXML and SVG score writing from `crates/engine/src/score.rs` at main `648ed9db9a0e98cc55643babffac381521a556c8`, with per-pitch ties adapted from [SoundCraft #182](https://github.com/storytold/soundcraft/pull/182) at `21cb618d93ec0e8d4771ac534994de8d5996ff10`. Source is MIT OR Apache-2.0. Import commits preserve Brandon Thomas, NetterSilver, Samuel Bacaro and Vikram Bhaskaran as primary authors of their respective changes. The consumer retains session mapping and layout. Shared API wiring, validation and focused tests are subsequent Dylan M. Taylor changes.

## Source-timed MIDI compatibility

`crates/midi/src/source_timed.rs` is extracted from LoopCraft `crates/midi/src/lib.rs` at `884e67c24b9b68badf6a4a4f7d62492f3673d354` (MIT OR Apache-2.0). The recorded source history for the extracted file is Dylan M. Taylor (`0d150c1f`, `440bc7ed`, `9e50523d`); Git authorship is preserved. It includes the original hostile-file, SMPTE, timing and round-trip tests. UTF-8 truncation and event-budget suffix repairs are subsequent changes. The module is an application-independent source-timed model; it does not depend on LoopCraft.
## Non-seeking WAV primitives

`crates/audio/src/wav_stream.rs` is extracted from AniCraft `crates/audio/src/wav.rs` at `d875a7feb250e6ab06aa28a37fb78a0699e88330` (MIT OR Apache-2.0). Tanish Manku is retained as the primary import author, from original commit `30c121d269a49d9abe54a3834ed4aa0201542535`. Odd-data padding accounting, shared API documentation and regression tests are subsequent Dylan M. Taylor changes.

## Audio DSP

`crates/audio-dsp` combines FilmCraft `crates/audio-dsp` at `3f137a7ed420cac79b32145f5243b7f98b31f71c` and SoundCraft `crates/dsp` at `648ed9db9a0e98cc55643babffac381521a556c8` (both MIT OR Apache-2.0). `crates/audio-dsp/NOTICE` keeps the copyright notices of both projects.

`crates/audio-dsp/src/effects/voice.rs` adapts the two crossfaded read taps of SoundCraft `crates/dsp/src/plugins/pitch.rs` and the YIN pitch tracker of `crates/dsp/src/pitch_detect.rs` at `915481be1b49d7e0502e07b059d0c0198c61911a` (MIT OR Apache-2.0). The taps are centered on a fixed 10 ms latency and spaced by whole periods of the tracked pitch, and the tracker runs on a decimated copy of the input in buffers sized at creation.

## GIMP palette reader

`crates/palette` extracts the GPL text parser from AniCraft `crates/doc/src/swatch.rs` at `d875a7feb250e6ab06aa28a37fb78a0699e88330` (MIT OR Apache-2.0), introduced by Tanish Manku in `a64130a9da9bdde545463b852d95d6a6774b1dfd` (AniCraft #270). The import preserves Tanish as primary author. Neutral RGB/name adaptation separates application display-name sanitization and the `Untitled` policy; validation tests and integration are subsequent Dylan M. Taylor changes.

The legacy ZIP Zstandard method-20 mapping and bounded-read regression in `crates/zip/src/lenient` are ported from RRFZ's Craft Anything commit `29badae7c9280fdf4c24795927bf3a91f51694c6` (MIT OR Apache-2.0). RRFZ remains the primary Git author. Firmware scanner detection remains app-owned and is not part of this port.
## TAR/CPIO compatibility updates

The old GNU sparse-extension traversal, GNU CRC-symlink compatibility and PAX-size precedence fixes and their regression tests in `crates/tar` are ported from RRFZ's Craft Anything PRs #1973 (`8ea2ec66a1bc80f0420f3695baac877a0cb9b9a5`), #1984 (`b226a475f7dce9710e3af7a069386fe7a9720df7`) and #2007 (`d29465c20b0d570ea4973be512a0cb4e212bb60f`). Source is MIT OR Apache-2.0; RRFZ remains the primary Git author of each port. The PAX update adapts to the shared parser's existing `PaxOverrides` structure without changing the source policy.

## Aligned stored ZIP entries

The USDZ alignment requirement and compatibility fixture for `Writer::add_stored_aligned` come from TextureCraft `crates/formats/src/mesh_export/usd.rs`, introduced by bflatastic in `bdbb52c9` and maintained through `9eb20086` (MIT OR Apache-2.0). The shared API and alignment validation are subsequent Dylan M. Taylor work. Scene/material mapping remains in TextureCraft.

The raw gradient wire ordering in `craft-lottie::Gradient::flat_values` follows
AniCraft's Lottie exporter by Tanish Manku (`63b39355`, `b9258b7b`), MIT OR Apache-2.0.
Sanitization, animation fitting and numeric output policy remain caller-owned.

## Screen Video key frames

`crates/video/src/screen_video.rs` extracts AniCraft `crates/xfl/src/video.rs` codec-3 decoding and its synthetic partial-block fixture, introduced by Tanish Manku in `1f3e603b7ff53a3da364e41ec4da8d43dc83aab0` with pixel-loop cleanup `2b7571363b4b647266df758f95b6e397021cfd4d` (MIT OR Apache-2.0). Import commits preserve Tanish as primary author. Caller-owned bounds and neutral RGBA output separate codec work from the consuming app's FLV first-frame/report policy. Boundary tests and integration are subsequent Dylan M. Taylor changes.

## Source Map v3 parser and lookup

`crates/sourcemap` extracts the bounded parser, source inventory and generated-position lookup from Craft Anything `crates/formats/src/sourcemap.rs` at `e5c9c94106747ed44b9a3fb0decce867c2285f93` (MIT OR Apache-2.0). Core-history ports preserve Brandon Thomas, BFlat, Afloat, RRFZ, Nicolas Bohn and Alex Joaquim Pereira as primary authors, with exact source revisions in each commit. Six regression files preserve their source authors; nine core unit tests retain the original tests. App annotation scanning, data URLs, base64 and file I/O are intentionally not imported. Workspace wiring is a subsequent change; existing limits and errors are unchanged.
## JSONC span-preserving editing

`crates/jsonc` is extracted from Craft Anything `crates/formats/src/jsonc.rs` at `e5c9c94106747ed44b9a3fb0decce867c2285f93` (MIT OR Apache-2.0). The original implementation and hardening by BFlat, newline preservation by NetterSilver, and subsequent RRFZ/Afloat correctness fixes retain separate primary-author port commits with immutable source revisions. Shared API wiring and optional input-byte admission are subsequent changes. Compatibility parsing and all existing formatting/editing tests are retained; application file I/O and policy are not imported.

## XFA XML DOM

`crates/xfa/src/xml.rs` is extracted from PDFCraft at `271e479c53723b1b294c866d5cb2f27604601b29`, originally by Dylan M. Taylor (`eead4541`, `7d44e654`), MIT OR Apache-2.0. The initial extraction changes visibility and module boundaries; subsequent namespace-retention budget hardening intentionally tightens resource admission. PDF/layout/form policy remains in the app.

## Java class inspection

`crates/java-class` extracts Craft Anything `java_class.rs` and `java_ops.rs` at `5979f9b13f16dcf1df3c7ae7f8e7735f452866f2` (MIT OR Apache-2.0), preserving separate primary-author source-history ports by Brandon Thomas, BFlat, Afloat and RRFZ. The checked byte-reader, modified UTF-8 unit decoder, descriptor display helper and synthetic class fixtures come from the same source snapshot. Seven regression files retain their source authors. Neutral error wiring and shared crate integration are subsequent changes. No JAR archive, application I/O or bytecode execution is imported.

## WebAssembly inspection

`crates/wasm` extracts Craft Anything `crates/formats/src/wasm.rs` at `5979f9b13f16dcf1df3c7ae7f8e7735f452866f2`, with its checked byte-reader subset and original synthetic WASM/testkit fixtures (MIT OR Apache-2.0). Eight core-history ports preserve Brandon Thomas, Afloat and RRFZ as primary authors; component, repeated-custom-section and referenced-string regression imports retain source authors and commit references. Fixtures come from `crates/testkit/src/formats.rs` and deterministic mutation helpers from `crates/testkit/src/lib.rs`; no third-party binaries. Shared error naming and workspace wiring are subsequent changes. Existing inspection limits and report behavior are unchanged; this crate validates/inspects/renders, never executes modules.

## Packet capture and protocol inspection

`crates/pcap` extracts Craft Anything `crates/formats/src/pcap.rs`, its checked byte reader primitives and synthetic packet fixtures/regressions at `5979f9b13f16dcf1df3c7ae7f8e7735f452866f2` (MIT OR Apache-2.0). Brandon Thomas introduced the implementation, byte reader and fixtures in `f64ae3bf3c8863a982af1304e06de20653803968`. Subsequent fixes by phatloi0010, GGWA, BFlat, Afloat, NetterSilver, Max Mittelstädt and RRFZ retain separate primary-author source-history commits with immutable source revisions. Shared error/API wiring and chrono-based timestamp formatting with exhaustive day-boundary parity tests are subsequent Dylan M. Taylor changes. No packet reassembly, decryption, live capture or app analysis policy is imported.
## HTTP Archive reader

`crates/har` preserves Craft Anything `crates/formats/src/har.rs` from `5979f9b13f16dcf1df3c7ae7f8e7735f452866f2` (MIT OR Apache-2.0). Brandon Thomas introduced the typed reader in `f64ae3bf3c8863a982af1304e06de20653803968`; BFlat added UTF-8 BOM compatibility in `cb0bb9d8fa4536ba44ef2c86f5ed759b879cc2d3`. Both source snapshots retain primary author attribution. Shared wiring, explicit byte admission and its tests are subsequent Dylan M. Taylor changes. Redaction and analysis remain app-owned.

## GPU device selection

`crates/gpu-device`'s adapter rule and driver corrections come from FilmCraft `crates/gpu/src/adapter.rs` at `93a88a839aae370740b09434fdec410abb8c24ca`, and its device health from PhotoCraft `crates/gpu/src/health.rs` at `01a5b5a389acc93f081e5ce6a8d0580d6438774a`, both MIT OR Apache-2.0; `crates/gpu-device/NOTICE` names both.

## Dalvik DEX inspection

`crates/dex` extracts Craft Anything `crates/formats/src/dex.rs` and `dex_ops.rs` at `5979f9b13f16dcf1df3c7ae7f8e7735f452866f2` (MIT OR Apache-2.0). Five source-history ports preserve Brandon Thomas, BFlat and Afloat as primary authors. Five regression imports retain BFlat/Afloat authors and exact source revisions. The checked byte-reader/MUTF-8 subset and synthetic DEX fixture come from that app's `bytes.rs` and `testkit/src/android.rs`; deterministic noise/mutations come from its testkit. No application file I/O, APK logic or execution is imported. Shared neutral errors and workspace wiring are subsequent changes; existing per-file strings, member/handler and bytecode payload budgets are retained.

## EVM bytecode inspection

`crates/evm` extracts Craft Anything `crates/formats/src/evm.rs` at `a31e995858f4312e0f1d59a007112da191ef2d26` (MIT OR Apache-2.0). Eight separate source-history ports preserve Brandon Thomas, Afloat, RRFZ and NetterSilver as primary authors with immutable source references. Synthetic EVM fixtures and deterministic mutation helpers come from the same app source; regression files retain their source provenance. Neutral errors and workspace integration are subsequent changes. No code execution or transaction behavior is imported.

## XFDF field reader

`crates/xfdf` extracts PDFCraft field reading from #5937 refresh `cb564fd827f572818e9ddb0ea5989a432b1f39fd` (MIT OR Apache-2.0). App-side annotation and form policy remains local; source history is retained in the original repository.

Retained XFDF source contributors (move-aware blame): Brandon Thomas, Marco Arnulfo, pkibiego and storybored379; module split by aiongg. Subsequent budget/integration work by Dylan M. Taylor.

## Y4M range-backed playback

`crates/media-source/src/y4m.rs` adapts the in-house [FilmCraft Y4mSource at 3f137a7e](https://github.com/storytold/filmcraft/blob/3f137a7ed420cac79b32145f5243b7f98b31f71c/crates/codecs/src/y4m.rs), MIT OR Apache-2.0. Original playback by Lloyd Nicholson ([FilmCraft #1303](https://github.com/storytold/filmcraft/pull/1303)); shared-parser integration by Dylan M. Taylor ([FilmCraft #4862](https://github.com/storytold/filmcraft/pull/4862)). The adaptation changes source/frame types and declines payloads above the shared media allocation ceiling before playback. The parser and its previous header-safety work remain in `craft-y4m` ([craft-libs #933](https://github.com/storytold/craft-libs/pull/933)).

`crates/media-source/tests/it/y4m.rs` contains original repository-authored synthetic test data under MIT OR Apache-2.0: literal YUV samples and a sparse reader that reports only the length of an oversized frame. It does not use external media or decoder output.

## Material graph runtime

`crates/material-graph` moves the graph text format, parser, evaluator, pixel-program compiler, and tests from
[TextureCraft's SPP importer at 22a37c29](https://github.com/vangel76/texturecraft/tree/22a37c29e98d8e6fc8c5e611e22f0ab95b83243d/crates/graph)
(MIT OR Apache-2.0). [xilefenko introduced this runtime in TextureCraft](https://github.com/vangel76/texturecraft/commit/af862722be61bd7050ac782ec57a5e8938a5b017),
adapting code from [PiJellyPin's MaterialCraft](https://github.com/PiJellyPin/MaterialCraft). See the crate's
`NOTICE` for the original attribution. This extraction retains vangel76's subsequent evaluator and GPU work.
The format reference and tests are from the same TextureCraft source. The tests' numerical rule tables document
their provenance in their headers.

The media catalog tests generate their OP-Atom files and Broadcast Wave recordings at runtime with Craft-Libs writers and synthetic samples, under MIT OR Apache-2.0. The catalog uses [rusqlite](https://github.com/rusqlite/rusqlite) and libsqlite3-sys (MIT), which bundles [SQLite](https://sqlite.org/copyright.html) (public domain). File digests use the existing [BLAKE3](https://github.com/BLAKE3-team/BLAKE3) dependency. Versions are pinned in Cargo.lock and the SQLite dependency notices are in NOTICE.

The OP-Atom rename regression in `crates/aaf/src/aaf/tests.rs` generates its AAF edits and both mono MXFs at runtime from literal identifiers and synthetic PCM samples. The fixture generator and inputs are original Craft-Libs test material under MIT OR Apache-2.0.

The Samsung SRW tests in `crates/raw/tests/it/srw_corpus.rs` use external CC0-1.0 photographs contributed to [raw.pixls.us](https://raw.pixls.us/). The test lists their repository IDs and sensor hashes. The files were downloaded from the site's repository and verified against its published SHA-256 checksums. No photographs are bundled.

## DVD subtitles (VobSub)

The subpicture unit encoder, decoder and run-length coding in `crates/captions/src/vobsub/spu.rs` are ported from [DiscCraft's `crates/spu` at d0105806](https://github.com/mOqOm/DiscCraft/tree/d0105806eec19fa5d4973753f653d2c286e63a52/crates/spu) (MIT OR Apache-2.0), a clean-room implementation by the same author written from public descriptions of the format. The port reads the start delay, accepts the run-length codes DiscCraft's own encoder does not write, cuts runs at the line end instead of refusing them, and checks the 12-bit area fields instead of DiscCraft's 720 × 576 frame. The `.idx` reader and writer, the `.sub` program stream reader and writer and the bitmap cue model are new in this repository. The tests generate their pictures in code; no subtitle files are committed.

## Blu-ray subtitles (PGS)

The segment encoder (`encode_subtitles`, `to_sup` and the `pcs`, `wds`, `pds`, `ods` and `end` builders) and the run-length codec in `crates/captions/src/pgs` are ported from [DiscCraft's `crates/pgs` at d0105806](https://github.com/mOqOm/DiscCraft/tree/d0105806eec19fa5d4973753f653d2c286e63a52/crates/pgs) (MIT OR Apache-2.0), a clean-room implementation by the same author written from public descriptions of the format. The port takes times as ticks, lets the last subtitle go without an end, numbers compositions one per display set, writes and reads the crop rectangle, and splits an object so that every segment body fits 65,519 bytes. The segment parser, the display set decoder and the colour conversion are new in this repository; DiscCraft's interactive graphics (menu) code was not ported. The tests generate their pictures in code; no subtitle files are committed.
