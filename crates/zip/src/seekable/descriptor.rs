//! The data descriptor: the checksum and lengths a streaming writer puts after an entry's data,
//! because it did not know them when it wrote the local header (APPNOTE 4.3.9).
//!
//! `zip` takes these values from the central directory and does not compare the descriptor. Its own
//! reader for them (`by_index_with_data_descriptor`) knows the signed forms only and takes the width
//! from the central directory, where a writer that streams in the ZIP64 form need not say so.

use std::io::{Read, Seek};

use super::shared::SharedReader;

const SIGNATURE: [u8; 4] = *b"PK\x07\x08";
/// Signature, checksum and two eight-byte lengths.
const LONGEST: usize = 24;
/// The part of a local header before the name and the extra fields.
const LOCAL_HEADER_LEN: usize = 30;
const ZIP64_EXTRA: [u8; 2] = [1, 0];

/// What the central directory says about a streamed entry, and where its parts are.
pub(super) struct Streamed {
    pub(super) crc32: u32,
    pub(super) compressed: u64,
    pub(super) uncompressed: u64,
    pub(super) header_start: u64,
    pub(super) data_start: u64,
    /// Where the next local header or the central directory starts.
    pub(super) next_start: u64,
}

impl Streamed {
    /// Refuse the entry unless a descriptor that agrees with the central directory follows its data
    /// and ends before the next header. All four forms are known: with and without the signature, and
    /// with lengths of four or eight bytes. Bytes after the descriptor are not compared: some writers
    /// align the next header, and a signature block can stand before the central directory. But when
    /// those bytes may be the rest of a longer form, the entry is refused, whatever they are.
    pub(super) fn check_descriptor<R: Read + Seek>(&self, reader: &SharedReader<R>) -> Result<(), String> {
        let data_end = self.data_start.checked_add(self.compressed).ok_or("the entry's data ends past the largest offset")?;
        let gap = usize::try_from(self.next_start.saturating_sub(data_end)).unwrap_or(usize::MAX);
        let room = gap.min(LONGEST);
        let mut found = [0; LONGEST];
        let found = &mut found[..room];
        reader.read_exact_at(data_end, found).map_err(|e| e.to_string())?;

        // A local header with a ZIP64 field promises eight-byte lengths (APPNOTE 4.3.9.2). Without that
        // rule, a damaged high half in an empty entry's descriptor would read as the short form. A header
        // without the field promises nothing: writers that find out late use eight bytes all the same.
        let long = self.form(&self.compressed.to_le_bytes(), &self.uncompressed.to_le_bytes());
        let short = match (u32::try_from(self.compressed), u32::try_from(self.uncompressed)) {
            (Ok(compressed), Ok(uncompressed)) if !self.local_header_is_zip64(reader)? => {
                Some(self.form(&compressed.to_le_bytes(), &uncompressed.to_le_bytes()))
            }
            _ => None,
        };
        // The signature is optional, so what follows the data may start with it or without it.
        let signed: Vec<Vec<u8>> = [Some(long), short].into_iter().flatten().collect();
        let forms: Vec<&[u8]> = signed.iter().flat_map(|form| [&form[..], &form[SIGNATURE.len()..]]).collect();
        let Some(descriptor) = forms.iter().filter(|form| found.starts_with(form)).min_by_key(|form| form.len()) else {
            return Err("the data descriptor is missing or disagrees with the central directory".into());
        };
        // The short form of an entry that unpacks to nothing is also the start of its long form. Nothing tells
        // a short one with other bytes after it from a long one, damaged or not, so only the length of the gap
        // may decide and not what is in it.
        let may_go_on = forms.iter().any(|form| form.len() > descriptor.len() && form.starts_with(descriptor));
        if may_go_on && gap > descriptor.len() {
            return Err("the data descriptor is ambiguous: the bytes after it may belong to a longer one".into());
        }
        Ok(())
    }

    /// The signed descriptor with these lengths.
    fn form(&self, compressed: &[u8], uncompressed: &[u8]) -> Vec<u8> {
        [&SIGNATURE, &self.crc32.to_le_bytes()[..], compressed, uncompressed].concat()
    }

    /// Whether the local header has the ZIP64 extra field.
    fn local_header_is_zip64<R: Read + Seek>(&self, reader: &SharedReader<R>) -> Result<bool, String> {
        // At most 30 bytes and two lengths of 16 bits, or `data_start` would not be where it is.
        let length = usize::try_from(self.data_start.saturating_sub(self.header_start)).map_err(|e| e.to_string())?;
        let mut header = vec![0; length];
        reader.read_exact_at(self.header_start, &mut header).map_err(|e| e.to_string())?;
        let name_len = header.get(26..28).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
        let mut extra = header.get(LOCAL_HEADER_LEN + name_len..).unwrap_or_default();
        while let [id_low, id_high, len_low, len_high, rest @ ..] = extra {
            if [*id_low, *id_high] == ZIP64_EXTRA {
                return Ok(true);
            }
            extra = rest.get(usize::from(u16::from_le_bytes([*len_low, *len_high]))..).unwrap_or_default();
        }
        Ok(false)
    }
}
