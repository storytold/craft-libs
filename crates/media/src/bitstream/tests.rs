//! Unit and property tests for the bitstream helpers.

use super::*;
use proptest::prelude::*;

#[test]
fn exp_golomb_known() {
    // 1 | 010 | 011 | 00100 | 00101 -> 0,1,2,3,4
    let mut w = BitWriter::new();
    for v in 0..5 {
        w.write_ue(v);
    }
    let b = w.finish();
    let mut r = BitReader::new(&b);
    for v in 0..5 {
        assert_eq!(r.read_ue().unwrap(), v);
    }
    let mut w = BitWriter::new();
    for v in [0, 1, -1, 2, -2, 1000, -1000] {
        w.write_se(v);
    }
    let b = w.finish();
    let mut r = BitReader::new(&b);
    for v in [0, 1, -1, 2, -2, 1000, -1000] {
        assert_eq!(r.read_se().unwrap(), v);
    }
}

proptest! {
    #[test]
    fn roundtrip(vals in proptest::collection::vec((0u32..u32::MAX, 1u32..=32), 0..200), ues in proptest::collection::vec(0u32..u32::MAX - 1, 0..50)) {
        let mut w = BitWriter::new();
        for &(v, n) in &vals { w.write_bits(v, n); }
        for &u in &ues { w.write_ue(u); }
        let b = w.finish();
        let mut r = BitReader::new(&b);
        for &(v, n) in &vals {
            let mask = if n == 32 { u32::MAX } else { (1 << n) - 1 };
            prop_assert_eq!(r.read_bits(n).unwrap(), v & mask);
        }
        for &u in &ues { prop_assert_eq!(r.read_ue().unwrap(), u); }
    }

    #[test]
    fn escape_roundtrip(data in proptest::collection::vec(0u8..4, 0..300)) {
        let e = escape_rbsp(&data);
        prop_assert_eq!(unescape_rbsp(&e), data);
        for w in e.windows(3) { prop_assert!(!(w[0] == 0 && w[1] == 0 && w[2] < 3)); }
    }
}

/// `length_prefixed_nals` as it was before it collected [`length_prefixed_nal_units`], kept here
/// only as the oracle the walker is compared against.
fn listed_nals(data: &[u8], length_size: usize) -> Result<Vec<&[u8]>> {
    if !(1..=4).contains(&length_size) {
        return Err(BitError::InvalidNalLengthSize);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if length_size > data.len() - i {
            return Err(BitError::Eof);
        }
        let mut len = 0usize;
        for k in 0..length_size {
            len = (len << 8) | data[i + k] as usize;
        }
        i += length_size;
        if len > data.len() - i {
            return Err(BitError::Eof);
        }
        out.push(&data[i..i + len]);
        i += len;
    }
    Ok(out)
}

/// `annexb_nals` as it was before it collected [`annexb_nal_units`], the oracle for that walk.
fn listed_annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut e = if k + 1 < starts.len() { starts[k + 1] - 3 } else { data.len() };
        while e > s && data[e - 1] == 0 {
            e -= 1;
        }
        if e > s {
            out.push(&data[s..e]);
        }
    }
    out
}

/// `units`, each behind the low `length_size` bytes of its big-endian length.
fn framed(units: &[Vec<u8>], length_size: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in units {
        out.extend_from_slice(&unit.len().to_be_bytes()[size_of::<usize>() - length_size..]);
        out.extend_from_slice(unit);
    }
    out
}

/// The walk yields every unit before the first framing error, then the error the list returns,
/// then nothing.
fn check_walk(data: &[u8], length_size: usize) -> std::result::Result<(), TestCaseError> {
    let mut walk = length_prefixed_nal_units(data, length_size);
    let items: Vec<Result<&[u8]>> = walk.by_ref().collect();
    prop_assert_eq!(walk.next(), None);
    let units: Vec<&[u8]> = items.iter().map_while(|item| item.ok()).collect();
    prop_assert!(items.len() <= units.len() + 1, "the walk goes on after an error: {:?}", items);
    match items.get(units.len()) {
        Some(&error) => prop_assert_eq!(listed_nals(data, length_size), error.map(|_| Vec::new())),
        None => prop_assert_eq!(listed_nals(data, length_size), Ok(units.clone())),
    }
    if (1..=4).contains(&length_size) {
        let walked: usize = units.iter().map(|unit| length_size + unit.len()).sum();
        prop_assert_eq!(listed_nals(&data[..walked], length_size), Ok(units));
        // The walk stopped at the first unit that is not whole: no longer part of the rest frames.
        let rest = &data[walked..];
        prop_assert!((1..=rest.len()).all(|end| listed_nals(&rest[..end], length_size).is_err()));
    }
    Ok(())
}

proptest! {
    #[test]
    fn nal_unit_walk_agrees_with_the_listed_units(
        length_size in 0usize..=5,
        units in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..24), 0..8),
        random in proptest::collection::vec(any::<u8>(), 0..48),
        cut in any::<prop::sample::Index>(),
        damage in proptest::collection::vec((any::<prop::sample::Index>(), 1u8..=255), 0..3),
    ) {
        let sample = framed(&units, length_size.clamp(1, 4));
        let cut_short = &sample[..cut.index(sample.len() + 1)];
        let mut damaged = sample.clone();
        for (at, flip) in &damage {
            if !damaged.is_empty() {
                let i = at.index(damaged.len());
                damaged[i] ^= flip;
            }
        }
        for data in [&random[..], &sample[..], cut_short, &damaged[..]] {
            prop_assert_eq!(length_prefixed_nals(data, length_size), listed_nals(data, length_size));
            check_walk(data, length_size)?;
        }
    }
}

proptest! {
    /// Bytes of 0 to 2 make a start code every few bytes, with units of none, one and more between.
    #[test]
    fn annexb_walk_agrees_with_the_listed_units(data in proptest::collection::vec(0u8..3, 0..200)) {
        prop_assert_eq!(annexb_nals(&data), listed_annexb_nals(&data));
    }
}

#[test]
fn nal_unit_walk_edge_cases() {
    // An invalid length size comes before any unit, even for empty data.
    for size in [0, 5] {
        assert_eq!(length_prefixed_nal_units(&[], size).collect::<Vec<_>>(), [Err(BitError::InvalidNalLengthSize)]);
    }
    assert_eq!(length_prefixed_nal_units(&[], 4).next(), None);
    // The units before a cut-short one come out before its error: the walk lists nothing ahead.
    let mut walk = length_prefixed_nal_units(&[0, 1, 0x67, 0, 9, 0x68], 2);
    assert_eq!(walk.next(), Some(Ok(&[0x67][..])));
    assert_eq!(walk.next(), Some(Err(BitError::Eof)));
    assert_eq!(walk.next(), None);
}
