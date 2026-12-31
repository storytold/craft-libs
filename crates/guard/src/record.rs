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

/// Reads one record. Returns `None` if the input ends between records and an error if a record is broken.
pub(crate) fn read_record(input: &mut impl Read) -> io::Result<Option<Record>> {
    let mut kind = [0u8; 1];
    let mut length = [0u8; 4];
    match input.read_exact(&mut kind) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let cut_off = |e: io::Error| {
        if e.kind() == io::ErrorKind::UnexpectedEof { io::Error::new(io::ErrorKind::InvalidData, "The record ended early.") } else { e }
    };
    input.read_exact(&mut length).map_err(cut_off)?;
    let length = usize::try_from(u32::from_le_bytes(length)).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut bytes = vec![0u8; count(length, LONGEST_RECORD).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?];
    input.read_exact(&mut bytes).map_err(cut_off)?;
    let [kind] = kind;
    Ok(Some(Record { kind, bytes }))
}

#[cfg(test)]
mod tests {
    use super::{LONGEST_RECORD, Record, io, read_record, write_record};

    #[test]
    fn a_record_comes_back_and_a_wrong_one_does_not() {
        let mut out = Vec::new();
        write_record(&mut out, 7, b"abc").unwrap();
        write_record(&mut out, 8, b"").unwrap();
        let mut input = out.as_slice();
        assert_eq!(read_record(&mut input).unwrap(), Some(Record { kind: 7, bytes: b"abc".to_vec() }));
        assert_eq!(read_record(&mut input).unwrap(), Some(Record { kind: 8, bytes: Vec::new() }));
        assert_eq!(read_record(&mut input).unwrap(), None);
        for mut broken in [&[7, 1][..], &[7, 2, 0, 0, 0, 1], &[7, 255, 255, 255, 255, 1]] {
            assert_eq!(read_record(&mut broken).unwrap_err().kind(), io::ErrorKind::InvalidData, "{broken:?}");
        }
        assert!(write_record(&mut out, 7, &vec![0; LONGEST_RECORD + 1]).is_err());
    }
}
