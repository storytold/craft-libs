//! One face of a font file as a font of its own, read from only the face's table directory and tables, so a face of
//! a collection hundreds of megabytes large costs the size of its own tables.

use std::io::{Read, Seek, SeekFrom};

use crate::catalog::FontFileError;

/// The versions of a face's table directory: TrueType (`0x00010000`, and Apple's `true`) and CFF (`OTTO`).
const SFNT_VERSIONS: [[u8; 4]; 3] = [[0, 1, 0, 0], *b"true", *b"OTTO"];

/// Face `index` of the font file `file`, `len` bytes long, as a single font: the face's table directory with each
/// table's offset moved to where the table lands, then the tables in the directory's order, each padded to four bytes.
/// Records that share or overlap data get a copy each. Every count, offset and length is checked against `len`, and
/// the font against `max` bytes, before a table is read; an error then, never a part of a font.
pub(crate) fn read<R: Read + Seek>(file: &mut R, len: u64, index: u32, max: u64) -> Result<Vec<u8>, FontFileError> {
    let mut at = |offset: u64, buf: &mut [u8]| -> Result<(), FontFileError> {
        let size = u64::try_from(buf.len()).map_err(|_| FontFileError::NotAFont)?;
        if offset.checked_add(size).is_none_or(|end| end > len) {
            return Err(FontFileError::NotAFont);
        }
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(buf)?;
        Ok(())
    };
    let mut head = [0; 12];
    at(0, &mut head)?;
    let start = if head.starts_with(b"ttcf") {
        if index >= be32(&head, 8) {
            return Err(FontFileError::NotAFont);
        }
        let mut offset = [0; 4];
        at(12 + 4 * u64::from(index), &mut offset)?;
        u64::from(u32::from_be_bytes(offset))
    } else if index == 0 {
        0
    } else {
        return Err(FontFileError::NotAFont);
    };
    let mut dir = [0; 12];
    at(start, &mut dir)?;
    let [v0, v1, v2, v3, n0, n1, ..] = dir;
    let tables = u16::from_be_bytes([n0, n1]);
    if tables == 0 || !SFNT_VERSIONS.contains(&[v0, v1, v2, v3]) {
        return Err(FontFileError::NotAFont);
    }
    let mut records = vec![0; 16 * usize::from(tables)];
    at(start + 12, &mut records)?;
    let (records, _) = records.as_chunks::<16>();
    // Where each table lands, after checking every record against the file and the total against `max`.
    let mut placed = Vec::with_capacity(records.len());
    let mut end = 12 + 16 * u64::from(tables);
    for record in records {
        let (offset, size) = (u64::from(be32(record, 8)), u64::from(be32(record, 12)));
        if offset + size > len {
            return Err(FontFileError::NotAFont);
        }
        placed.push((offset, end, size));
        end = end.checked_add(size.next_multiple_of(4)).ok_or(FontFileError::NotAFont)?;
        if end > max {
            return Err(FontFileError::TooLarge { size: end, max });
        }
    }
    let mut font = vec![0; usize::try_from(end).map_err(|_| FontFileError::TooLarge { size: end, max })?];
    let (header, body) = font.split_at_mut_checked(12).ok_or(FontFileError::NotAFont)?;
    header.copy_from_slice(&directory_header([v0, v1, v2, v3], tables));
    let (directory, _) = body.as_chunks_mut::<16>();
    for ((record, out), (_, to, size)) in records.iter().zip(directory.iter_mut()).zip(&placed) {
        *out = *record;
        let (to, size) = (u32::try_from(*to).map_err(|_| FontFileError::NotAFont)?, u32::try_from(*size).map_err(|_| FontFileError::NotAFont)?);
        out[8..12].copy_from_slice(&to.to_be_bytes());
        out[12..].copy_from_slice(&size.to_be_bytes());
    }
    for &(from, to, size) in &placed {
        let range = usize::try_from(to).ok().zip(usize::try_from(to + size).ok()).ok_or(FontFileError::NotAFont)?;
        let table = font.get_mut(range.0..range.1).ok_or(FontFileError::NotAFont)?;
        at(from, table)?;
    }
    let head = records.iter().zip(&placed).find(|(record, (_, _, size))| record.starts_with(b"head") && *size >= 12).map(|(_, (_, to, _))| *to);
    adjust_checksum(&mut font, head);
    Ok(font)
}

/// Sets `head.checkSumAdjustment` of `font`, whose `head` table starts at `head`, for the font as laid out: 0xB1B0AFBA
/// less the wrapping sum of the font's big-endian 32-bit words with the adjustment zeroed (OpenType, "Calculating
/// checksums"). Each table's own checksum stays: `head`'s is taken with the adjustment zeroed.
fn adjust_checksum(font: &mut [u8], head: Option<u64>) {
    let Some(range) = head.and_then(|to| usize::try_from(to).ok()).and_then(|to| Some(to.checked_add(8)?..to.checked_add(12)?)) else { return };
    let Some(adjustment) = font.get_mut(range.clone()) else { return };
    adjustment.fill(0);
    let sum = font.as_chunks::<4>().0.iter().fold(0u32, |sum, word| sum.wrapping_add(u32::from_be_bytes(*word)));
    if let Some(adjustment) = font.get_mut(range) {
        adjustment.copy_from_slice(&0xB1B0_AFBAu32.wrapping_sub(sum).to_be_bytes());
    }
}

/// The first 12 bytes of a table directory of `tables` tables, with its binary search fields.
fn directory_header(version: [u8; 4], tables: u16) -> [u8; 12] {
    let entry_selector = tables.checked_ilog2().and_then(|e| u16::try_from(e).ok()).unwrap_or(0);
    let search_range = (1u16 << entry_selector).saturating_mul(16);
    let range_shift = tables.saturating_mul(16).saturating_sub(search_range);
    let mut header = [0; 12];
    for (out, part) in header.as_chunks_mut::<2>().0.iter_mut().skip(2).zip([tables, search_range, entry_selector, range_shift]) {
        *out = part.to_be_bytes();
    }
    header[..4].copy_from_slice(&version);
    header
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(0, u32::from_be_bytes)
}
