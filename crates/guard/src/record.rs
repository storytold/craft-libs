//! What a worker gives its parent: records with a kind and at most 64 KiB, one after the other on the
//! worker's standard output.

use std::io::{self, Read, Write};

use crate::count;

/// The most bytes in one record.
pub const LONGEST_RECORD: usize = 64 << 10;

/// One record. The two programs agree on what the kinds mean.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// What the bytes are.
    pub kind: u8,
    /// At most [`LONGEST_RECORD`].
    pub bytes: Vec<u8>,
}

/// Writes one record. Longer `bytes` than [`LONGEST_RECORD`] are an error.
pub fn write_record(out: &mut impl Write, kind: u8, bytes: &[u8]) -> io::Result<()> {
    let length = count(bytes.len(), LONGEST_RECORD).map_err(io::Error::other)?;
    let length = u32::try_from(length).map_err(io::Error::other)?;
    out.write_all(&[kind])?;
    out.write_all(&length.to_le_bytes())?;
    out.write_all(bytes)?;
    out.flush()
}

/// Reads one record. `None` at the end of the input and at something that is not a record.
pub(crate) fn read_record(input: &mut impl Read) -> Option<Record> {
    let mut kind = [0u8; 1];
    let mut length = [0u8; 4];
    input.read_exact(&mut kind).ok()?;
    input.read_exact(&mut length).ok()?;
    let length = usize::try_from(u32::from_le_bytes(length)).ok()?;
    let mut bytes = vec![0u8; count(length, LONGEST_RECORD).ok()?];
    input.read_exact(&mut bytes).ok()?;
    let [kind] = kind;
    Some(Record { kind, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_comes_back_and_a_wrong_one_does_not() {
        let mut out = Vec::new();
        write_record(&mut out, 7, b"abc").unwrap();
        write_record(&mut out, 8, b"").unwrap();
        let mut input = out.as_slice();
        assert_eq!(read_record(&mut input), Some(Record { kind: 7, bytes: b"abc".to_vec() }));
        assert_eq!(read_record(&mut input), Some(Record { kind: 8, bytes: Vec::new() }));
        assert_eq!(read_record(&mut input), None);
        assert_eq!(read_record(&mut [7, 255, 255, 255, 255, 1].as_slice()), None, "too long");
        assert_eq!(read_record(&mut [7, 2, 0, 0, 0, 1].as_slice()), None, "cut off");
        assert!(write_record(&mut out, 7, &vec![0; LONGEST_RECORD + 1]).is_err());
    }
}
