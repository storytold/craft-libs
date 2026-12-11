# Olympus and OM System lossless ORF

The compressed decoder in `src/orfc.rs` and its selection in `src/orf.rs` are ported
from [LightCraft #3964](https://github.com/storytold/lightcraft/pull/3964), revision
`225282d856868c4cb9063c72dd331c5bbcdadd1e`.
This is the implementation extracted from [LightCraft #1162](https://github.com/storytold/lightcraft/pull/1162),
not the implementation withdrawn from [LightCraft #3775](https://github.com/storytold/lightcraft/pull/3775).
The original branch records public Olympus patent prose
(US7333035B2 and US7715639B2, Takashi Ishikawa), CC0 raw.pixls.us samples, and
sensor output observed from the LibRaw 0.22.2 `unprocessed_raw` executable as a
black box. Neither patent specifies the ORF bit layout. Exact sensor agreement
validates output; it does not independently prove historical derivation or settle
provenance acceptance. The withdrawal of the other decoder remains recorded in
[orf-compression.md](orf-compression.md).

The stream starts with `00 00 00 00 01 00 00`, then MSB-first signed adaptive Rice
codes without row alignment. Even and odd columns have independent magnitude,
correction and flatness state, reset at each row. Same-colour neighbours two
pixels away predict each sample. Truncated codes and values outside the stream's
12- or 14-bit range return errors. Checked dimensions, the caller's `Limits`, the six-bit
minimum per sample, and fallible sensor-buffer reservation bound allocation.
The bit layout, prediction and reference methodology are recorded in
[LightCraft's implementation record](https://github.com/storytold/lightcraft/blob/225282d856868c4cb9063c72dd331c5bbcdadd1e/docs/orf.md).

The existing uncompressed reader, `WB_GLevel` handling, level provenance and
strip-table checks are preserved. Every matching single-strip stream is fully
validated even during a header probe. Invalid Rice codes retain a valid word or
packed interpretation. If both interpretations fit, decoding returns an explicit
unsupported-layout error: neither Compression=1 nor the prefix distinguishes them.
`.ORI` directory discovery,
colour calibration, lens corrections and library/proxy upgrades belong to apps.

## 14-bit high-resolution streams

The OM System OM-1 Mark II and OM-3 high-resolution captures (10386 × 7792 and 8172 × 6132)
carry 14-bit samples. Their stream prefix is a six-byte big-endian 1 followed by two zero
bytes (`00 00 00 00 00 01 00 00`, ImageProcessing `0x0653` = 6), where the 12-bit streams
have a five-byte 1 (`0x0653` = 5). Every other stream parameter in ImageProcessing
`0x0640`–`0x0652` has the same value on both, so the Rice coding and prediction are unchanged;
only the prefix and the sample range (0–16383) differ. The decoder recognises both prefixes
and reports 14 bits and a 16383 white level for the six-byte one.

This coverage is ported from [LightCraft #3949](https://github.com/storytold/lightcraft/pull/3949)
by bd78, revision `0a20c096bc7654c1c15da5de7bf5227a0d146506`. That PR's decoder was written
from its clean-room specification
([`clean-room/orf/orf-spec.md`](https://github.com/bd78/lightcraft/blob/0a20c096bc7654c1c15da5de7bf5227a0d146506/clean-room/orf/orf-spec.md):
US7333035B2, US7715639B2, TIFF 6.0, Exif 2.3 and black-box measurement of CC0 samples, no
GPL or LGPL source; its audit record is `clean-room/orf/10-code-audit.md` there). What came
from where:

- From #3949's specification (§1 and §2): the stream prefix as an `N`-byte big-endian 1 plus
  two zero bytes with `N` from ImageProcessing `0x0653`, and the parameter table `0x0640`–`0x0653`.
- From #3949's corpus test: the four CC0 files (raw.pixls.us 7267, 7269, 7801, 7803), their
  input SHA-256 values and the SHA-256 of each sensor mosaic its decoder produces.
- Measured here, as a black box on those four files: `0x0653` is 6 and the other parameters
  equal the 12-bit files'; the decoded samples reach 16383; every CFA site bottoms out near
  1016 while ImageProcessing `0x0600` states 254, so that black level is in 12-bit units and is
  scaled by four for these streams. (#3949 leaves it unscaled.)
- No #3949 code was copied. The change to `src/orfc.rs` adds the second prefix and the
  14-bit range to the existing decoder.

`tests/orf_corpus.rs` pins the four files in `CASES_14`. This decoder's output matches
#3949's on all four, bit for bit. LibRaw's `unprocessed_raw` is not their reference, so the
optional reference checker below covers only the 23 files in `CASES`.

## Verification

`tests/orf_corpus.rs` pins the SHA-256 of each input and every unscaled sensor
sample for 23 CC0 files (and the four 14-bit files above), including compressed and uncompressed 80 MP captures.
No media is committed. Download the fixtures with LightCraft's corpus downloader,
then set `CRAFT_RAW_ORF_CORPUS` to its `corpus` directory. With that variable set,
every fixture is required; absence is an error. Without it, the external-corpus
test reports that it is skipped. The synthetic unit tests always run.

```sh
cargo test -p craft-raw --lib orf
CRAFT_RAW_ORF_CORPUS=/path/to/lightcraft/corpus cargo test -p craft-raw --test orf_corpus -- --nocapture
cargo test -p craft-raw --test it vendor_robust::
```

The optional [reference checker](verify_orf_reference.py) reads the same 23-case
manifest in `tests/orf_corpus.rs`. It requires Python 3.11+ and an explicitly
selected, installed `unprocessed_raw` executable; it does not fetch or build one.
It verifies the input hashes, then compares every unscaled sensor sample with the
pinned hashes. PGM output is streamed in bounded blocks from a temporary directory
and removed even on failure. Inputs and expected hashes are never rewritten.

```sh
python3 -m unittest discover -s crates/raw/docs -p 'test_verify_orf_reference.py' -v
python3 crates/raw/docs/verify_orf_reference.py --corpus /path/to/lightcraft/corpus --oracle /path/to/unprocessed_raw
```

The reference check records output agreement, not independent derivation or
provenance acceptance. [LightCraft's pinned acquisition manifest](https://github.com/storytold/lightcraft/blob/225282d856868c4cb9063c72dd331c5bbcdadd1e/xtask/src/raw_samples.rs)
lists the raw.pixls.us source URLs and input SHA-256 values for all 23 files.
