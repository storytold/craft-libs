// Synthetic framing fixtures only. The decoding stage owns checksum verification.
use super::{Error, State, xz::validate_envelope};
use std::cell::Cell;

fn state(keep_going: &dyn Fn() -> bool) -> State<'_> {
    State { keep_going, cancelled: Cell::new(false), consumed: Cell::new(0) }
}

fn valid(bytes: &[u8], len: usize) -> bool {
    validate_envelope(bytes, len, &state(&|| true)).is_ok()
}

fn stream(blocks: &[(&[u8], &[u8], u8)]) -> Vec<u8> {
    let mut bytes = b"\xfd7zXZ\0\0\0\0\0\0\0".to_vec();
    let mut index = vec![0, blocks.len() as u8];
    for &(header, data, len) in blocks {
        let start = bytes.len();
        let header_size = (header.len() + 5).next_multiple_of(4);
        bytes.push((header_size / 4 - 1) as u8);
        bytes.extend(header);
        bytes.resize(start + header_size, 0);
        bytes.extend(data);
        index.extend([(bytes.len() - start) as u8, len]);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    index.resize(index.len().next_multiple_of(4), 0);
    let backward = (index.len() / 4) as u32;
    bytes.extend(index);
    bytes.extend([0; 8]);
    bytes.extend(backward.to_le_bytes());
    bytes.extend(b"\0\0YZ");
    bytes
}

const HEADER: &[u8] = &[0, 33, 1, 12];
const ONE: &[u8] = &[1, 0, 0, 42, 0];
const TWO: &[u8] = &[1, 0, 1, 42, 43, 0];

#[test]
fn ordered_sizes() {
    let bytes = stream(&[(HEADER, ONE, 1), (HEADER, TWO, 2)]);
    assert!(valid(&bytes, 3));
    // Swap one column of the two records while preserving its sum.
    let footer = bytes.len() - 12;
    let index = footer - 12; // two single-byte size pairs, padding and CRC
    for (a, b) in [(2, 4), (3, 5)] {
        let mut other = bytes.clone();
        other.swap(index + a, index + b);
        assert!(!valid(&other, 3));
    }
    for (pos, value) in [(index + 1, 1), (index + 1, 3), (index + 6, 1), (footer + 4, 3), (footer + 8, 1)] {
        let mut other = bytes.clone();
        other[pos] = value;
        assert!(!valid(&other, 3));
    }
}

#[test]
fn optional_sizes() {
    for (packed, plain) in [(5, 1), (6, 1), (5, 2)] {
        let bytes = stream(&[(&[192, packed, plain, 33, 1, 0], ONE, 1)]);
        assert_eq!(valid(&bytes, 1), packed == 5 && plain == 1);
    }
}

#[test]
fn concatenation_and_truncation() {
    let bytes = stream(&[(HEADER, ONE, 1)]);
    for n in 0..bytes.len() {
        assert!(!valid(&bytes[..n], 1));
    }
    let mut joined = stream(&[]);
    joined.extend([0; 8]);
    joined.extend(&bytes);
    joined.extend([0; 4]);
    assert!(valid(&joined, 1));
    assert!(!valid(&joined, 0));
    assert!(!valid(&joined, 2));
    joined.push(0);
    assert!(!valid(&joined, 1));
}

#[test]
fn filter_properties() {
    for id in 4..=11 {
        let bytes = stream(&[(&[2, 3, 1, 255, id, 4, 16, 0, 0, 0, 33, 1, 40], ONE, 1)]);
        assert!(valid(&bytes, 1));
    }
    for header in
        [&[0, 33, 1, 41][..], &[1, 6, 4, 4, 0, 0, 0, 33, 1, 1], &[1, 3, 0, 33, 1, 0], &[0, 161, 0, 1, 0], &[0, 33, 1, 12, 1], &[4, 33, 1, 12]]
    {
        assert!(!valid(&stream(&[(header, ONE, 1)]), 1));
    }
}

#[test]
fn packet_lengths_and_cancellation() {
    let data = [224, 0, 2, 0, 4, 93, 0, 0, 0, 0, 0, 128, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0];
    let bytes = stream(&[(HEADER, &data, 4)]);
    assert!(valid(&bytes, 4));
    assert!(!valid(&stream(&[(HEADER, &data, 5)]), 5));
    let calls = Cell::new(0);
    let keep_going = || {
        calls.set(calls.get() + 1);
        calls.get() != 3
    };
    let ctl = state(&keep_going);
    assert!(matches!(validate_envelope(&bytes, 4, &ctl), Err(Error::Cancelled)));
    assert!(matches!(validate_envelope(&bytes, 4, &ctl), Err(Error::Cancelled)));
}
