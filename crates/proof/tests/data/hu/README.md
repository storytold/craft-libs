# Hungarian reference data

The TSV files here are small original synthetic test data, written for craft-libs'
own tests. Each row is a word and the value the invented test pack in
`tests/hungarian.rs` must give for it: a spelling verdict (`1` accepted, `0`
rejected), the expected suggestion, or the expected hyphenation with `=` at each
break and any display letters added before it. They exercise compounds, suffixes,
bans, case, Unicode normalization, suggestions and nonstandard (Libhyphen
replacement) hyphenation against that invented pack. They are not production
dictionaries, are never used for runtime spelling, and contain no rows recorded
from or derived from a third-party dictionary, pattern set or oracle.

The third-party Hungarian corpus proposed for this change (Magyar Ispell-derived
words, MPL-2.0; Huhyphn-derived breaks, MPL-1.1) is not tracked in the repository.
Validation of the hu Language pack against that external corpus is pending policy
approval; it is not fetched or published here. The original contributions record
Németh László / László Németh and Godó Ferenc for Magyar Ispell; Bence Nagy / Nagy
Bence and László Németh for Huhyphn. The licence texts named above remain adjacent.
sources.json records the oracle versions an approved external validation would use.

Run with `cargo test -p craft-proof --test hungarian`; no download is needed.
