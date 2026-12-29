//! Which version of the format a file's header (the FIB, [MS-DOC] §2.5) says it has.

use super::{FibSpec, fib_bytes};
use crate::fib::Fib;

/// A header with `nfib` at its start, as many pairs as Word 2000 writes, and `new` for `nFibNew`
/// after them.
fn header(nfib: u16, new: Option<u16>) -> Vec<u8> {
    const PAIRS: u16 = 0x006C;
    let mut v = fib_bytes(&FibSpec { nfib, ..Default::default() });
    v[0x98..0x9A].copy_from_slice(&PAIRS.to_le_bytes());
    v.resize(0x9A + usize::from(PAIRS) * 8, 0);
    match new {
        Some(new) => [2, new, 0].iter().for_each(|x: &u16| v.extend_from_slice(&x.to_le_bytes())),
        None => v.extend_from_slice(&[0, 0]),
    }
    v
}

#[test]
fn the_newer_version_number_counts() {
    // Word 2002 has more pairs than these, Word 2000 has not.
    let (word_2000, word_2002) = (0x00D9, 0x0101);
    assert!(Fib::parse(&header(word_2002, Some(word_2000))).is_ok());
    assert!(Fib::parse(&header(word_2002, None)).is_err());
    assert!(Fib::parse(&header(0x00C1, Some(word_2002))).is_err());
}

#[test]
fn a_newer_version_number_cut_short_is_refused() {
    let whole = header(0x0101, Some(0x00D9));
    // The file ends after the count, and in the middle of the number.
    for cut in [4, 3] {
        assert!(Fib::parse(&whole[..whole.len() - cut]).is_err(), "{cut} bytes short");
    }
}
