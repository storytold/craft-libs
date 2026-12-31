mod woff2;

use std::collections::BTreeMap;

use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc};
use skrifa::raw::{FileRef, TableProvider, tables::compute_checksum};
use skrifa::{FontRef, Tag};

const SFNT_CHECKSUM: u32 = 0xb1b0_afba;

/// An error while decoding WOFF 1.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WoffDecodeError {
    #[error("The WOFF font has an invalid header or table directory.")]
    InvalidDirectory,
    #[error("The decoded WOFF font exceeds the size limit.")]
    TooLarge,
    #[error("The WOFF font contains a damaged compressed table.")]
    DamagedTable,
    #[error("The WOFF font contains an invalid checksum.")]
    ChecksumMismatch,
}

/// Decode WOFF 1.0 into an OpenType font. The output limit is the smaller of
/// `max_bytes` and 128 MiB.
pub fn decode_woff(bytes: &[u8], max_bytes: usize) -> Result<Vec<u8>, WoffDecodeError> {
    use WoffDecodeError::{ChecksumMismatch, DamagedTable, InvalidDirectory, TooLarge};

    const HEADER: usize = 44;
    const RECORD: usize = 20;
    let header = bytes.get(..HEADER).ok_or(InvalidDirectory)?;
    let words = header.as_chunks::<4>().0;
    let word = |index| u32::from_be_bytes(words[index]);
    let count = usize::from(u16::from_be_bytes([header[12], header[13]]));
    let sfnt_size = word(4) as usize;
    if sfnt_size > max_bytes.min(128 * 1024 * 1024) {
        return Err(TooLarge);
    }
    if !header.starts_with(b"wOFF")
        || !matches!(&header[4..8], b"OTTO" | b"\0\x01\0\0" | b"true")
        || word(2) as usize != bytes.len()
        || !(1..=4095).contains(&count)
        || header[14..16] != [0, 0]
    {
        return Err(InvalidDirectory);
    }
    let directory_end = HEADER + count * RECORD;
    let directory = bytes.get(HEADER..directory_end).ok_or(InvalidDirectory)?;
    let mut spans = Vec::with_capacity(count);
    let mut previous_tag = None;
    let mut expected_size = 12 + count * 16;
    let records = directory.as_chunks::<RECORD>().0;
    for record in records {
        let fields = record.as_chunks::<4>().0;
        let tag = Tag::new(&fields[0]);
        let offset = u32::from_be_bytes(fields[1]) as usize;
        let stored = u32::from_be_bytes(fields[2]) as usize;
        let original = u32::from_be_bytes(fields[3]) as usize;
        let end = offset.checked_add(stored).ok_or(InvalidDirectory)?;
        if previous_tag.is_some_and(|previous| previous >= tag)
            || offset < directory_end
            || !offset.is_multiple_of(4)
            || end > bytes.len()
            || stored > original
            || original > sfnt_size
        {
            return Err(InvalidDirectory);
        }
        previous_tag = Some(tag);
        expected_size += original.next_multiple_of(4);
        if expected_size > sfnt_size {
            return Err(InvalidDirectory);
        }
        spans.push((offset, end, original.next_multiple_of(4)));
    }
    if expected_size != sfnt_size {
        return Err(InvalidDirectory);
    }
    spans.sort_unstable();
    let mut end = directory_end;
    let mut output_end = 12 + count * 16;
    let mut table_offsets = BTreeMap::new();
    for (start, stored_end, original) in spans {
        if start != end {
            return Err(InvalidDirectory);
        }
        table_offsets.entry(start).or_insert(output_end as u32);
        output_end += original;
        end = padded_end(bytes, stored_end).ok_or(InvalidDirectory)?;
    }
    let metadata = word(6) as usize;
    let private = word(9) as usize;
    if (metadata == 0 && (word(7) != 0 || word(8) != 0)) || (private == 0 && word(10) != 0) {
        return Err(InvalidDirectory);
    }
    for (start, length) in [(metadata, word(7)), (private, word(10))] {
        if start != 0 {
            if Some(start) != padded_end(bytes, end) {
                return Err(InvalidDirectory);
            }
            end = start.checked_add(length as usize).filter(|&next| next <= bytes.len()).ok_or(InvalidDirectory)?;
        }
    }
    if end != bytes.len() && (metadata == 0 || private != 0 || padded_end(bytes, end) != Some(bytes.len())) {
        return Err(InvalidDirectory);
    }

    #[expect(clippy::disallowed_methods, reason = "the tables add up to the font size, which was checked against the limit")]
    let mut font = wuff::decompress_woff1_with_custom_z(bytes, &mut |data, original| {
        let mut decoded = vec![0; original + 1];
        let mut zlib = flate2::Decompress::new(true);
        if zlib.decompress(data, &mut decoded, flate2::FlushDecompress::Finish).ok() != Some(flate2::Status::StreamEnd)
            || zlib.total_in() != data.len() as u64
            || zlib.total_out() != original as u64
        {
            return Err(DamagedTable.into());
        }
        decoded.truncate(original);
        Ok(decoded)
    })
    .map_err(|_| DamagedTable)?;
    for (index, record) in records.iter().enumerate() {
        let fields = record.as_chunks::<4>().0;
        if fields[3] == [0; 4] {
            let start = u32::from_be_bytes(fields[1]) as usize;
            let offset = table_offsets.get(&start).ok_or(InvalidDirectory)?;
            let entry = 12 + index * 16;
            font.get_mut(entry + 8..entry + 12).ok_or(InvalidDirectory)?.copy_from_slice(&offset.to_be_bytes());
        }
    }
    let face = FontRef::new(&font).map_err(|_| InvalidDirectory)?;
    for record in records {
        let fields = record.as_chunks::<4>().0;
        let tag = Tag::new(&fields[0]);
        let checksum = u32::from_be_bytes(fields[4]);
        let table = face.data_for_tag(tag).ok_or(InvalidDirectory)?.as_bytes();
        let actual_checksum = if tag == Tag::new(b"head") && table.len() >= 12 {
            compute_checksum(&table[..8]).wrapping_add(compute_checksum(&table[12..]))
        } else {
            compute_checksum(table)
        };
        if actual_checksum != checksum {
            return Err(ChecksumMismatch);
        }
    }
    if face.data_for_tag(Tag::new(b"head")).is_some() && compute_checksum(&font) != SFNT_CHECKSUM {
        return Err(ChecksumMismatch);
    }
    Ok(font)
}

fn padded_end(bytes: &[u8], end: usize) -> Option<usize> {
    let aligned = end.checked_add(3)? & !3;
    bytes.get(end..aligned)?.iter().all(|&byte| byte == 0).then_some(aligned)
}

/// The supplied bytes could not be decoded as WOFF2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("The WOFF2 file could not be decoded.")]
pub struct Woff2DecodeError;

/// An error while decoding WOFF2 under a size limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Woff2BoundedDecodeError {
    #[error("The decoded WOFF2 font exceeds the size limit.")]
    TooLarge,
    #[error(transparent)]
    Invalid(#[from] Woff2DecodeError),
}

/// Decode WOFF2 bytes into an OpenType font or collection of at most 128 MiB.
/// Table data that uses Brotli's large-window extension is an error.
pub fn decode_woff2(bytes: &[u8]) -> Result<Vec<u8>, Woff2DecodeError> {
    decode_woff2_with(bytes, MAX_WOFF2_BYTES, false).map_err(|_| Woff2DecodeError)
}

/// Decode WOFF2 bytes into an OpenType font or collection. The output limit is the smaller of
/// `max_bytes` and 128 MiB. The limit is checked against the decompressed table data before it
/// is decompressed, and against the most bytes the rebuilt font can take before it is rebuilt,
/// so a font whose rebuilt `glyf` table could pass the limit fails with
/// [`Woff2BoundedDecodeError::TooLarge`] even when its glyphs would rebuild to less.
/// Table data that uses Brotli's large-window extension is an error.
pub fn decode_woff2_bounded(bytes: &[u8], max_bytes: usize) -> Result<Vec<u8>, Woff2BoundedDecodeError> {
    decode_woff2_with(bytes, max_bytes.min(MAX_WOFF2_BYTES), true)
}

/// The most bytes a decoded WOFF2 font can take.
const MAX_WOFF2_BYTES: usize = 128 * 1024 * 1024;

fn decode_woff2_with(bytes: &[u8], limit: usize, estimate: bool) -> Result<Vec<u8>, Woff2BoundedDecodeError> {
    let next = woff2_blocks(bytes)?;
    let font = woff2::decode(bytes, next, limit, estimate)?;
    let valid = {
        let file = FileRef::new(&font).map_err(|_| Woff2DecodeError)?;
        let mut faces = file.fonts();
        faces.next().is_some_and(|face| face.is_ok()) && faces.all(|face| face.is_ok())
    };
    if !valid {
        return Err(Woff2DecodeError.into());
    }
    Ok(font)
}

/// Checks the WOFF2 header's lengths and the metadata and private blocks, and returns the offset
/// of the block after the compressed data.
fn woff2_blocks(bytes: &[u8]) -> Result<usize, Woff2DecodeError> {
    let (header, payload) = bytes.split_at_checked(48).ok_or(Woff2DecodeError)?;
    let words = header.as_chunks::<4>().0;
    let word = |index| u32::from_be_bytes(words[index]) as usize;
    let compressed_size = word(5);
    if !header.starts_with(b"wOF2") || word(2) != bytes.len() || compressed_size > payload.len() || bytes.len().checked_add(compressed_size).is_none()
    {
        return Err(Woff2DecodeError);
    }
    let metadata = word(7);
    let private = word(10);
    if (metadata == 0 && (word(8) != 0 || word(9) != 0)) || (private == 0 && word(11) != 0) {
        return Err(Woff2DecodeError);
    }
    // Both blocks start on a four-byte boundary (<https://www.w3.org/TR/WOFF2/#conform-metadata-padalign>,
    // <https://www.w3.org/TR/WOFF2/#conform-private-padalign>).
    if !metadata.is_multiple_of(4) || !private.is_multiple_of(4) {
        return Err(Woff2DecodeError);
    }
    // A block that is present starts inside the file.
    if [metadata, private].iter().any(|&offset| offset != 0 && offset >= bytes.len()) {
        return Err(Woff2DecodeError);
    }
    if metadata != 0 {
        let end = metadata.checked_add(word(8)).ok_or(Woff2DecodeError)?;
        let next = if private == 0 { bytes.len() } else { private };
        if end != next && padded_end(bytes, end) != Some(next) {
            return Err(Woff2DecodeError);
        }
    }
    if private != 0 && private.checked_add(word(11)) != Some(bytes.len()) {
        return Err(Woff2DecodeError);
    }
    Ok([metadata, private].into_iter().find(|&offset| offset != 0).unwrap_or(bytes.len()))
}

#[cfg(test)]
thread_local! {
    /// How many times this thread has called `decode_brotli`.
    static BROTLI_STREAMS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Decompresses a stream of exactly `size` bytes, which the caller has checked against its limit.
#[expect(clippy::disallowed_methods, reason = "the output buffer has the size that the caller checked, and it does not grow")]
fn decode_brotli(bytes: &[u8], size: usize) -> Result<Vec<u8>, Woff2DecodeError> {
    #[cfg(test)]
    BROTLI_STREAMS.set(BROTLI_STREAMS.get() + 1);
    let mut output = vec![0; size];
    let mut input_remaining = bytes.len();
    let mut output_remaining = output.len();
    let mut input_offset = 0;
    let mut output_offset = 0;
    let mut output_total = 0;
    let mut state = BrotliState::new_strict(StandardAlloc::default(), StandardAlloc::default(), StandardAlloc::default());
    let result = BrotliDecompressStream(
        &mut input_remaining,
        &mut input_offset,
        bytes,
        &mut output_remaining,
        &mut output_offset,
        &mut output,
        &mut output_total,
        &mut state,
    );
    if matches!(result, BrotliResult::ResultSuccess) && input_offset == bytes.len() && output_offset == size {
        Ok(output)
    } else {
        Err(Woff2DecodeError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn wrap(table: &[u8], stored: &[u8]) -> Vec<u8> {
        let mut container = vec![0; 64];
        container[..4].copy_from_slice(b"wOFF");
        container[4..8].copy_from_slice(&[0, 1, 0, 0]);
        let size = (container.len() + stored.len()).next_multiple_of(4);
        container[8..12].copy_from_slice(&(size as u32).to_be_bytes());
        container[12..14].copy_from_slice(&1_u16.to_be_bytes());
        container[16..20].copy_from_slice(&(28 + table.len().next_multiple_of(4) as u32).to_be_bytes());
        container[44..48].copy_from_slice(b"TEST");
        container[48..52].copy_from_slice(&64_u32.to_be_bytes());
        container[52..56].copy_from_slice(&(stored.len() as u32).to_be_bytes());
        container[56..60].copy_from_slice(&(table.len() as u32).to_be_bytes());
        container[60..64].copy_from_slice(&compute_checksum(table).to_be_bytes());
        container.extend_from_slice(stored);
        container.resize(size, 0);
        container
    }

    #[test]
    fn woff_checks_raw_and_compressed_tables() -> Result<(), Box<dyn std::error::Error>> {
        let table = [23; 100];
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&table)?;
        let compressed = encoder.finish()?;
        assert!(compressed.len() < table.len());
        for stored in [table.as_slice(), &compressed] {
            let wrapped = wrap(&table, stored);
            assert_eq!(decode_woff(&wrapped, 127), Err(WoffDecodeError::TooLarge));
            let font = decode_woff(&wrapped, 128)?;
            assert_eq!(&font[28..], table.as_slice());
        }
        let mut damaged = wrap(&table, &table);
        damaged[65] ^= 1;
        assert_eq!(decode_woff(&damaged, 128), Err(WoffDecodeError::ChecksumMismatch));
        let mut damaged = wrap(&table, &compressed);
        damaged[63 + compressed.len()] ^= 1;
        assert_eq!(decode_woff(&damaged, 128), Err(WoffDecodeError::DamagedTable));
        let mut trailing = wrap(&table, &table);
        trailing.extend_from_slice(&[0; 4]);
        let length = trailing.len() as u32;
        trailing[8..12].copy_from_slice(&length.to_be_bytes());
        assert_eq!(decode_woff(&trailing, 128), Err(WoffDecodeError::InvalidDirectory));
        for offset in [28, 32, 40] {
            let mut inconsistent = wrap(&table, &table);
            inconsistent[offset..offset + 4].copy_from_slice(&1_u32.to_be_bytes());
            assert_eq!(decode_woff(&inconsistent, 128), Err(WoffDecodeError::InvalidDirectory));
        }
        Ok(())
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "the test wrote the 56-byte table it decodes")]
    fn woff_checks_the_font_adjustment() -> Result<(), Box<dyn std::error::Error>> {
        let table = [0; 56];
        let mut wrapped = wrap(&table, &table);
        wrapped[44..48].copy_from_slice(b"head");
        let sfnt = wuff::decompress_woff1_with_custom_z(&wrapped, &mut |_, _| Err(WoffDecodeError::DamagedTable.into()))?;
        let adjustment = SFNT_CHECKSUM.wrapping_sub(compute_checksum(&sfnt));
        wrapped[72..76].copy_from_slice(&adjustment.to_be_bytes());
        assert_eq!(compute_checksum(&decode_woff(&wrapped, 84)?), SFNT_CHECKSUM);
        wrapped[75] ^= 1;
        assert_eq!(decode_woff(&wrapped, 84), Err(WoffDecodeError::ChecksumMismatch));
        Ok(())
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "the test wrote the 56-byte table it decodes")]
    fn woff_preserves_an_empty_tables_shared_offset() -> Result<(), Box<dyn std::error::Error>> {
        let table = [0; 56];
        let single = wrap(&table, &table);
        let mut wrapped = single[..64].to_vec();
        wrapped[8..12].copy_from_slice(&140_u32.to_be_bytes());
        wrapped[12..14].copy_from_slice(&2_u16.to_be_bytes());
        wrapped[16..20].copy_from_slice(&100_u32.to_be_bytes());
        wrapped[44..48].copy_from_slice(b"head");
        wrapped[48..52].copy_from_slice(&84_u32.to_be_bytes());
        wrapped.extend_from_slice(b"zzzz");
        wrapped.extend_from_slice(&84_u32.to_be_bytes());
        wrapped.extend_from_slice(&[0; 12]);
        wrapped.extend_from_slice(&table);
        let mut sfnt = wuff::decompress_woff1_with_custom_z(&wrapped, &mut |_, _| Err(WoffDecodeError::DamagedTable.into()))?;
        sfnt[36..40].copy_from_slice(&44_u32.to_be_bytes());
        let adjustment = SFNT_CHECKSUM.wrapping_sub(compute_checksum(&sfnt));
        wrapped[92..96].copy_from_slice(&adjustment.to_be_bytes());
        let decoded = decode_woff(&wrapped, 100)?;
        assert_eq!(&decoded[36..40], &44_u32.to_be_bytes());
        assert_eq!(compute_checksum(&decoded), SFNT_CHECKSUM);
        Ok(())
    }
}
