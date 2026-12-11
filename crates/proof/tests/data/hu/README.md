# Hungarian proofing regression fixtures

## Checked-in tests

Five TSVs contain 69 word/value pairs used with the synthetic Hungarian pack
defined in `crates/proof/tests/hungarian.rs`. The harness writes that pack into
a temporary directory and compares its spelling, suggestions, and hyphenation
against the TSVs. Compound, suffix, ban, case, and Unicode-normalization cases
use that pack's test rules, not a production dictionary or an external oracle.

The current small set replaced the larger recorded #1484 corpus in commit
`07011ab66cac4563eddc04dab390a85ee21548e5`. Compared across all five files
with the prior corpus at `88aab31cb43e1bdc487c39bb178d846fc24c45dd`, eight
current pairs are identical: five spelling verdicts (`ház`, `házban`,
`asszony`, `Ház`, `HÁZ`) and three hyphenation examples (`asszony`,
`hosszú`, `könnyen`). This is a literal overlap, not evidence that the rows
were independently authored or copied. The tests do not load the older corpus.

Run with `cargo test -p craft-proof --test hungarian`; no download is needed.

## External oracle validation (proposed)

The earlier recorded corpus is not included as a corpus in the current tree.
Validation against it is pending policy approval and is not fetched or run by
the TSV tests. `sources.json` records the proposed oracle versions. The earlier
source credits are Németh László / László Németh and Godó Ferenc for Magyar
Ispell (MPL-2.0); Bence Nagy / Nagy Bence and László Németh for Huhyphn
(MPL-1.1). Both licence texts are retained here.

## Production pack data (separate)

The pinned hu Language pack from craft-i18n has its own manifest, checksums
and licence notices. These TSV tests don't validate a real pack archive.
`real_hungarian_archive_preserves_upstream_bytes_and_install_contract` is a
separate opt-in installer test requiring verified pack build artifacts. Release
the compatible shared reader and installer before publishing a new versioned
archive and index; keep existing archives and indexes unchanged.
